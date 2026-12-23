//! Integration tests for dynamic `LlmAvailability` (E-1, E-T1) and provider-neutral
//! missing-key wording (I-2, E-2, E-T2).

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use rtt_core::{
    CaptionEvent, Config, EntryState, LlmAvailability, LogEntry, Phase, ReplyState, SentenceId,
    SentenceUpdate, StopToken, Timestamp, UiCommand, UiUpdate,
};
use rtt_pipeline::{
    InlineSpawner, PipelineDeps, PipelineDriver, MISSING_KEY_NOTICE, MISSING_KEY_REPLY_MESSAGE,
};
use rtt_store::UtcOffset;
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

struct ToggleAvailability(AtomicBool);

impl ToggleAvailability {
    fn new(initial: bool) -> Self {
        Self(AtomicBool::new(initial))
    }

    fn set(&self, available: bool) {
        self.0.store(available, Ordering::Release);
    }
}

impl LlmAvailability for ToggleAvailability {
    fn available(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
}

fn sentence_ev(t_ms: i64, base: Timestamp, id: u64, text: &str, phase: Phase) -> CaptionEvent {
    CaptionEvent::Sentence(SentenceUpdate {
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
        id: SentenceId(id),
        text: text.to_string(),
        phase,
        at: base.add_ms(t_ms),
    })
}

fn final_entries_by_id(ui: &RecordingUiSink) -> BTreeMap<SentenceId, LogEntry> {
    let mut map = BTreeMap::new();
    for entry in ui.entries() {
        map.insert(entry.id, entry);
    }
    map
}

#[test]
fn e_t1_starts_without_key_then_translates_only_subsequent_sentences_when_available() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("키를 넣은 뒤 첫 문장.");
    translator.push_ok("키를 넣은 뒤 둘째 문장.");
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let availability = Arc::new(ToggleAvailability::new(false));

    let cfg = Config {
        partial_translation: false,
        ..Default::default()
    };
    let deps = PipelineDeps {
        config: cfg,
        store: None,
        translator: translator.clone(),
        reply_suggester: reply.clone(),
        ui: ui.clone(),
        clock: Arc::new(clock.clone()),
        utc_offset: UtcOffset::UTC,
        stop: StopToken::new(),
        llm_available: availability.clone(),
        startup_notices: Vec::new(),
        history_load_limit: 300,
        languages: Arc::new(rtt_core::FixedLanguages(
            rtt_core::LanguageSettings::default(),
        )),
        note_taker: Arc::new(rtt_core::NullNoteTaker),
        note_sink: Arc::new(rtt_core::NullNoteSink),
        notes: rtt_core::SharedNotesSettings::new(rtt_core::NotesSettings {
            enabled: false,
            auto_summary: false,
            export: rtt_core::NotesExport::Off,
            review: false,
        }),
        translate_me: None,
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: None,
        speaker_profiles: None,
        mic_caption_mode: Default::default(),
        soniox_native_translate: Default::default(),
        soniox_key: Default::default(),
    };

    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // Startup notice emitted once when initially unavailable.
    assert_eq!(ui.notices(), vec![MISSING_KEY_NOTICE.to_string()]);

    // Sentence #1 arrives while unavailable -> recorded caption-only, no LLM call, no extra notice.
    driver.send_caption(sentence_ev(
        100,
        base,
        1,
        "Before key was added.",
        Phase::Closed,
    ));
    driver.send_command(UiCommand::RequestReply);
    assert_eq!(translator.call_count(), 0);
    assert_eq!(reply.call_count(), 0);
    assert_eq!(ui.notices().len(), 1);

    let entries_before = final_entries_by_id(&ui);
    assert_eq!(entries_before[&SentenceId(1)].state, EntryState::Done);
    assert_eq!(entries_before[&SentenceId(1)].translation, None);

    // Key becomes available dynamically (false -> true).
    availability.set(true);
    driver.tick();
    // Past sentence #1 must NOT be retroactively translated.
    assert_eq!(translator.call_count(), 0);

    // Subsequent sentences #2 and #3 are translated immediately.
    driver.send_caption(sentence_ev(
        200,
        base,
        2,
        "First sentence after key.",
        Phase::Closed,
    ));
    driver.send_caption(sentence_ev(
        300,
        base,
        3,
        "Second sentence after key.",
        Phase::Closed,
    ));
    assert_eq!(translator.call_count(), 2);

    let entries_after = final_entries_by_id(&ui);
    assert_eq!(entries_after[&SentenceId(1)].translation, None);
    assert_eq!(
        entries_after[&SentenceId(2)].translation.as_deref(),
        Some("키를 넣은 뒤 첫 문장.")
    );
    assert_eq!(
        entries_after[&SentenceId(3)].translation.as_deref(),
        Some("키를 넣은 뒤 둘째 문장.")
    );

    // Reply suggestion now works as well.
    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 1);

    // Removing the key later (true -> false) stops further calls without spamming duplicate notices.
    availability.set(false);
    driver.send_caption(sentence_ev(
        400,
        base,
        4,
        "After key removed.",
        Phase::Closed,
    ));
    driver.send_command(UiCommand::RequestReply);
    assert_eq!(translator.call_count(), 2);
    assert_eq!(reply.call_count(), 1);
    assert_eq!(ui.notices().len(), 1);
    let entries_removed = final_entries_by_id(&ui);
    assert_eq!(entries_removed[&SentenceId(4)].state, EntryState::Done);
    assert_eq!(entries_removed[&SentenceId(4)].translation, None);
}

#[test]
fn e_t2_missing_key_notices_and_reply_failures_are_provider_neutral() {
    let base = Timestamp::from_millis(1_795_700_000_000);
    let clock = ManualClock::new(base);
    let ui = Arc::new(RecordingUiSink::new());
    let deps = PipelineDeps {
        config: Config::default(),
        store: None,
        translator: Arc::new(FakeTranslator::new()),
        reply_suggester: Arc::new(FakeReplySuggester::new()),
        ui: ui.clone(),
        clock: Arc::new(clock),
        utc_offset: UtcOffset::UTC,
        stop: StopToken::new(),
        llm_available: Arc::new(rtt_core::FixedAvailability(false)),
        startup_notices: Vec::new(),
        history_load_limit: 300,
        languages: Arc::new(rtt_core::FixedLanguages(
            rtt_core::LanguageSettings::default(),
        )),
        note_taker: Arc::new(rtt_core::NullNoteTaker),
        note_sink: Arc::new(rtt_core::NullNoteSink),
        notes: rtt_core::SharedNotesSettings::new(rtt_core::NotesSettings {
            enabled: false,
            auto_summary: false,
            export: rtt_core::NotesExport::Off,
            review: false,
        }),
        translate_me: None,
        glossary: Vec::new(),
        vault_context: None,
        speaker_embedder: None,
        speaker_profiles: None,
        mic_caption_mode: Default::default(),
        soniox_native_translate: Default::default(),
        soniox_key: Default::default(),
    };

    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));
    driver.send_caption(sentence_ev(0, base, 1, "Hello.", Phase::Closed));
    driver.send_command(UiCommand::RequestReply);

    let notices = ui.notices();
    assert_eq!(
        notices,
        vec![
            "No API key. Add one in the Settings tab to turn on translation and reply suggestions. Transcription only for now."
                .to_string()
        ]
    );
    assert!(notices.iter().all(|n| !n.contains("OPENAI_API_KEY")));

    let reply_failures: Vec<String> = ui
        .updates()
        .into_iter()
        .filter_map(|u| match u {
            UiUpdate::Reply(ReplyState::Failed { message }) => Some(message),
            _ => None,
        })
        .collect();
    assert_eq!(reply_failures, vec![MISSING_KEY_REPLY_MESSAGE.to_string()]);
    assert!(reply_failures.iter().all(|m| !m.contains("OPENAI_API_KEY")));
}
