use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use rtt_core::{
    CaptionEvent, Config, EntryState, LogEntry, Phase, ReplyState, SentenceId, SentenceUpdate,
    SourceStatus, StopToken, Timestamp, TranslateOutput, UiCommand, UiUpdate, Usage,
};
use rtt_pipeline::{
    spawn_pipeline_gated, InlineSpawner, ManualSpawner, PipelineDeps, PipelineDriver,
    PipelineInput, TranslateKind, TranslationSwitch, WorkerKind,
};
use rtt_store::{load_recent_history, parse_rfc3339_timestamp, DataStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

static SWITCH_TEST_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = SWITCH_TEST_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-pipeline-switch-{prefix}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &std::path::Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).expect("valid +09:00")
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

fn make_deps(
    config: Config,
    clock: ManualClock,
    translator: Arc<FakeTranslator>,
    reply: Arc<FakeReplySuggester>,
    ui: Arc<RecordingUiSink>,
    store: Option<DataStore>,
) -> PipelineDeps {
    PipelineDeps {
        config,
        store,
        translator,
        reply_suggester: reply,
        ui,
        clock: Arc::new(clock),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(rtt_core::FixedAvailability(true)),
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
    }
}

fn final_entries_by_id(ui: &RecordingUiSink) -> BTreeMap<SentenceId, LogEntry> {
    let mut map = BTreeMap::new();
    for entry in ui.entries() {
        map.insert(entry.id, entry);
    }
    map
}

#[test]
fn g1_switch_off_skips_partial_and_closed_translation_emits_done_none_and_saves_history() {
    let dir = TempDir::new("g1-off");
    let base = parse_rfc3339_timestamp("2026-11-25T21:00:00.000+09:00").expect("ts");
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let store = DataStore::with_offset(dir.path(), "sess-g1-off", kst());
    let switch = TranslationSwitch::new(false);

    let cfg = Config {
        partial_translation: true,
        partial_min_chars: 10,
        partial_interval_ms: 1_000,
        ..Default::default()
    };

    let deps = make_deps(
        cfg,
        clock.clone(),
        Arc::clone(&translator),
        reply,
        Arc::clone(&ui),
        Some(store),
    );
    let mut driver = PipelineDriver::new_gated(deps, Arc::new(InlineSpawner), switch);

    assert!(!driver.engine().is_translation_enabled());
    assert!(!driver.engine().is_partial_translation_active());

    driver.send_caption(CaptionEvent::Status(SourceStatus::Ready));
    driver.send_caption(sentence_ev(
        100,
        base,
        1,
        "This open sentence is definitely long enough for partial",
        Phase::Open,
    ));
    clock.advance_ms(2_000);
    driver.send_caption(sentence_ev(
        2_100,
        base,
        1,
        "This open sentence grew even longer while still open",
        Phase::Open,
    ));
    driver.tick();
    assert_eq!(translator.call_count(), 0);

    let open_entry = final_entries_by_id(&ui);
    assert_eq!(open_entry[&SentenceId(1)].state, EntryState::Open);
    assert_eq!(open_entry[&SentenceId(1)].translation, None);

    clock.advance_ms(500);
    driver.send_caption(sentence_ev(
        2_600,
        base,
        1,
        "This open sentence is now closed.",
        Phase::Closed,
    ));
    assert_eq!(translator.call_count(), 0);

    let entries = final_entries_by_id(&ui);
    assert_eq!(entries[&SentenceId(1)].state, EntryState::Done);
    assert_eq!(entries[&SentenceId(1)].translation, None);
    assert_eq!(
        entries[&SentenceId(1)].source,
        "This open sentence is now closed."
    );

    // Unlike has_api_key=false, disabling translation via switch emits no error/missing-key notice.
    assert!(ui.notices().is_empty());

    // History still persists the closed sentence without translation.
    let history = load_recent_history(dir.path(), 10);
    assert_eq!(history.entries.len(), 1);
    assert_eq!(
        history.entries[0].source,
        "This open sentence is now closed."
    );
    assert_eq!(history.entries[0].translation, None);
}

#[test]
fn g1_switch_off_still_allows_request_reply() {
    let base = Timestamp::from_millis(1_795_600_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let switch = TranslationSwitch::new(false);

    let deps = make_deps(
        Config::default(),
        clock,
        Arc::clone(&translator),
        Arc::clone(&reply),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new_gated(deps, Arc::new(InlineSpawner), switch);

    driver.send_caption(sentence_ev(
        0,
        base,
        1,
        "Could you share the meeting notes?",
        Phase::Closed,
    ));
    assert_eq!(translator.call_count(), 0);

    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 1);
    assert_eq!(translator.call_count(), 0);

    let reqs = reply.requests();
    assert_eq!(reqs.len(), 1);
    assert_eq!(reqs[0].lines, vec!["Could you share the meeting notes?"]);
    assert!(ui
        .updates()
        .iter()
        .any(|u| matches!(u, UiUpdate::Reply(ReplyState::Done(_)))));
}

#[test]
fn g2_runtime_disable_cancels_in_flight_and_drops_late_translation_without_overwriting_done() {
    let dir = TempDir::new("g2-disable-inflight");
    let base = parse_rfc3339_timestamp("2026-11-25T21:10:00.000+09:00").expect("ts");
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("첫째 번역");
    translator.push_ok("중간 번역");
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let store = DataStore::with_offset(dir.path(), "sess-g2-inflight", kst());
    let switch = TranslationSwitch::enabled();

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::clone(&translator),
        reply,
        Arc::clone(&ui),
        Some(store),
    );
    let mut driver = PipelineDriver::new_gated(deps, Arc::clone(&spawner), switch.clone());

    // #1 closed -> in_flight_closed (job 1), #2 closed -> queued, #3 open -> in_flight_partial (job 2).
    driver.send_caption(sentence_ev(100, base, 1, "First sentence.", Phase::Closed));
    driver.send_caption(sentence_ev(200, base, 2, "Second sentence.", Phase::Closed));
    driver.send_caption(sentence_ev(
        300,
        base,
        3,
        "Third sentence is open and long enough",
        Phase::Open,
    ));
    assert_eq!(spawner.pending_count(), 2); // 1 closed + 1 partial
    assert_eq!(driver.engine().queued_closed_count(), 1);

    // Turn translation OFF mid-flight and tick.
    switch.set(false);
    driver.tick();

    // #1 and #2 must be finalized as Done with translation=None and persisted to history.
    let entries_after_off = final_entries_by_id(&ui);
    assert_eq!(entries_after_off[&SentenceId(1)].state, EntryState::Done);
    assert_eq!(entries_after_off[&SentenceId(1)].translation, None);
    assert_eq!(entries_after_off[&SentenceId(2)].state, EntryState::Done);
    assert_eq!(entries_after_off[&SentenceId(2)].translation, None);
    assert_eq!(entries_after_off[&SentenceId(3)].state, EntryState::Open);
    assert_eq!(entries_after_off[&SentenceId(3)].translation, None);
    assert_eq!(driver.engine().queued_closed_count(), 0);

    // Run queued worker tasks (their cancel tokens are set -> return Cancelled).
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    assert!(spawner.run_next_of(WorkerKind::TranslatePartial));
    driver.drain_inbox();
    assert_eq!(driver.engine().cost_meter().errors(), 0);

    // Simulate a late Ok HTTP response for job 1 arriving while still OFF -> must NOT overwrite Done.
    driver.send(PipelineInput::TranslateResult {
        job_id: 1,
        sentence_id: SentenceId(1),
        seq: 1,
        kind: TranslateKind::Closed,
        source_text: "First sentence.".to_string(),
        attempt: 0,
        outcome: Ok(TranslateOutput {
            text: "LATE OVERWRITE".to_string(),
            usage: Usage {
                model: "gpt-5.4-mini".to_string(),
                input_tokens: 10,
                cached_input_tokens: 0,
                output_tokens: 5,
            },
            latency_ms: 40,
        }),
    });

    let after_late_off = final_entries_by_id(&ui);
    assert_eq!(after_late_off[&SentenceId(1)].state, EntryState::Done);
    assert_eq!(after_late_off[&SentenceId(1)].translation, None);

    // Even if switch is turned BACK ON before another late result for pre-disable job 1 arrives,
    // it must still be rejected by the disabled epoch watermark!
    switch.set(true);
    driver.send(PipelineInput::TranslateResult {
        job_id: 1,
        sentence_id: SentenceId(1),
        seq: 1,
        kind: TranslateKind::Closed,
        source_text: "First sentence.".to_string(),
        attempt: 0,
        outcome: Ok(TranslateOutput {
            text: "LATE AFTER REENABLE".to_string(),
            usage: Usage::default(),
            latency_ms: 40,
        }),
    });

    let after_late_on = final_entries_by_id(&ui);
    assert_eq!(after_late_on[&SentenceId(1)].state, EntryState::Done);
    assert_eq!(after_late_on[&SentenceId(1)].translation, None);

    // History persisted #1 and #2 without translation.
    let history = load_recent_history(dir.path(), 10);
    assert_eq!(history.entries.len(), 2);
    assert_eq!(history.entries[0].source, "First sentence.");
    assert_eq!(history.entries[0].translation, None);
    assert_eq!(history.entries[1].source, "Second sentence.");
    assert_eq!(history.entries[1].translation, None);
}

#[test]
fn g2_runtime_disable_before_tick_drops_already_completed_worker_result() {
    let base = Timestamp::from_millis(1_795_600_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("이미 끝난 번역");
    let ui = Arc::new(RecordingUiSink::new());
    let spawner = Arc::new(ManualSpawner::new());
    let switch = TranslationSwitch::enabled();

    let deps = make_deps(
        Config::default(),
        clock,
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new_gated(deps, Arc::clone(&spawner), switch.clone());

    driver.send_caption(sentence_ev(0, base, 1, "Closing sentence.", Phase::Closed));
    assert_eq!(spawner.pending_count(), 1);

    // Flip switch OFF without ticking first, then let the worker finish and return Ok.
    switch.set(false);
    assert!(spawner.run_next_of(WorkerKind::TranslateClosed));
    driver.drain_inbox();

    let entries = final_entries_by_id(&ui);
    assert_eq!(entries[&SentenceId(1)].state, EntryState::Done);
    assert_eq!(
        entries[&SentenceId(1)].translation,
        None,
        "late Ok result arriving after switch turned off must not overwrite Done(None)"
    );
}

#[test]
fn g2_runtime_reenable_translates_only_sentences_closed_after_reenable() {
    let base = Timestamp::from_millis(1_795_600_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("둘째 문장 번역.");
    translator.push_ok("셋째 문장 번역.");
    let ui = Arc::new(RecordingUiSink::new());
    let switch = TranslationSwitch::new(false);

    let cfg = Config {
        partial_translation: false,
        ..Default::default()
    };
    let deps = make_deps(
        cfg,
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let mut driver = PipelineDriver::new_gated(deps, Arc::new(InlineSpawner), switch.clone());

    // Closed while OFF -> Done, translation=None, 0 calls.
    driver.send_caption(sentence_ev(100, base, 1, "First while off.", Phase::Closed));
    // Open while OFF -> stays Open, 0 calls.
    driver.send_caption(sentence_ev(200, base, 2, "Second starts open", Phase::Open));
    assert_eq!(translator.call_count(), 0);

    // Turn translation back ON -> #1 is NOT retroactively translated; #2 and #3 translate on close.
    switch.set(true);
    driver.tick();
    assert_eq!(translator.call_count(), 0);

    driver.send_caption(sentence_ev(
        500,
        base,
        2,
        "Second closes after on.",
        Phase::Closed,
    ));
    driver.send_caption(sentence_ev(
        900,
        base,
        3,
        "Third closes after on.",
        Phase::Closed,
    ));

    assert_eq!(translator.call_count(), 2);
    let entries = final_entries_by_id(&ui);
    assert_eq!(entries[&SentenceId(1)].state, EntryState::Done);
    assert_eq!(entries[&SentenceId(1)].translation, None);
    assert_eq!(entries[&SentenceId(2)].state, EntryState::Done);
    assert_eq!(
        entries[&SentenceId(2)].translation.as_deref(),
        Some("둘째 문장 번역.")
    );
    assert_eq!(entries[&SentenceId(3)].state, EntryState::Done);
    assert_eq!(
        entries[&SentenceId(3)].translation.as_deref(),
        Some("셋째 문장 번역.")
    );

    // Sentence #3 receives #2 as context (and not untranslated #1).
    let reqs = translator.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].id, SentenceId(2));
    assert!(reqs[0].context.is_empty());
    assert_eq!(reqs[1].id, SentenceId(3));
    assert_eq!(reqs[1].context.len(), 1);
    assert_eq!(reqs[1].context[0].source, "Second closes after on.");
}

#[test]
fn g1_g2_spawn_pipeline_gated_toggles_live_and_joins_promptly() {
    let base = Timestamp::from_millis(1_795_600_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("켜진 뒤 번역.");
    let ui = Arc::new(RecordingUiSink::new());
    let switch = TranslationSwitch::new(false);

    let cfg = Config {
        partial_translation: false,
        ..Default::default()
    };
    let deps = make_deps(
        cfg,
        clock,
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
    );
    let handle = spawn_pipeline_gated(deps, switch.clone()).expect("spawn pipeline");

    handle.send_caption(sentence_ev(0, base, 1, "Live off sentence.", Phase::Closed));
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if final_entries_by_id(&ui)
            .get(&SentenceId(1))
            .is_some_and(|e| e.state == EntryState::Done)
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(translator.call_count(), 0);
    assert_eq!(final_entries_by_id(&ui)[&SentenceId(1)].translation, None);

    switch.set(true);
    handle.send_caption(sentence_ev(
        100,
        base,
        2,
        "Live on sentence.",
        Phase::Closed,
    ));

    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline {
        if final_entries_by_id(&ui)
            .get(&SentenceId(2))
            .is_some_and(|e| e.state == EntryState::Done && e.translation.is_some())
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let stop_start = Instant::now();
    handle.join();
    assert!(stop_start.elapsed() < Duration::from_millis(500));

    assert_eq!(translator.call_count(), 1);
    assert_eq!(
        final_entries_by_id(&ui)[&SentenceId(2)]
            .translation
            .as_deref(),
        Some("켜진 뒤 번역.")
    );
}
