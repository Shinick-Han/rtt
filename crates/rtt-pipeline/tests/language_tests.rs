//! Tests for pipeline language handling (E-T1..E-T7, `lang-plan` section 4.5 & 5).

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{
    CaptionEvent, Config, ContextPair, EntryState, Lang, LanguageSettings, LanguageView, LogEntry,
    Phase, SentenceId, SentenceUpdate, StopToken, Timestamp, UiCommand,
};
use rtt_pipeline::{InlineSpawner, PipelineDeps, PipelineDriver};
use rtt_store::{load_recent_history, parse_rfc3339_timestamp, DataStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

static LANG_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = LANG_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-pipeline-lang-{tag}-{}-{seq}",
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

struct MutableLanguages {
    inner: Mutex<LanguageSettings>,
}

impl MutableLanguages {
    fn new(heard: Option<Lang>, target: Lang) -> Self {
        Self {
            inner: Mutex::new(LanguageSettings { heard, target }),
        }
    }

    fn set(&self, heard: Option<Lang>, target: Lang) {
        *self.inner.lock().unwrap() = LanguageSettings { heard, target };
    }
}

impl LanguageView for MutableLanguages {
    fn current(&self) -> LanguageSettings {
        *self.inner.lock().unwrap()
    }
}

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).expect("valid +09:00")
}

fn make_deps(
    config: Config,
    clock: ManualClock,
    translator: Arc<FakeTranslator>,
    reply: Arc<FakeReplySuggester>,
    ui: Arc<RecordingUiSink>,
    store: Option<DataStore>,
    languages: Arc<dyn LanguageView>,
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
        languages,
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

fn sentence_ev(id: u64, text: &str, phase: Phase, at: Timestamp) -> CaptionEvent {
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
        at,
    })
}

fn latest_entries(ui: &RecordingUiSink) -> BTreeMap<SentenceId, LogEntry> {
    let mut map = BTreeMap::new();
    for e in ui.entries() {
        map.insert(e.id, e);
    }
    map
}

#[test]
fn e_t1_language_change_between_sentences_applies_only_to_second_request() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("첫 문장 한국어.");
    translator.push_ok("二番目の文.");
    let ui = Arc::new(RecordingUiSink::new());
    let langs = Arc::new(MutableLanguages::new(Some(Lang::En), Lang::Ko));

    let deps = make_deps(
        Config::default(),
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
        Arc::clone(&langs) as Arc<dyn LanguageView>,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(sentence_ev(1, "First sentence.", Phase::Closed, base));
    langs.set(Some(Lang::En), Lang::Ja);
    driver.send_caption(sentence_ev(
        2,
        "Second sentence.",
        Phase::Closed,
        base.add_ms(1_000),
    ));

    let reqs = translator.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].source, Some(Lang::En));
    assert_eq!(reqs[0].target, Lang::Ko);
    assert_eq!(reqs[1].source, Some(Lang::En));
    assert_eq!(reqs[1].target, Lang::Ja);

    // First sentence is NOT re-translated.
    let entries = latest_entries(&ui);
    assert_eq!(
        entries[&SentenceId(1)].translation.as_deref(),
        Some("첫 문장 한국어.")
    );
    assert_eq!(
        entries[&SentenceId(2)].translation.as_deref(),
        Some("二番目の文.")
    );
}

#[test]
fn e_t2_same_language_skips_partial_and_closed_translation_and_completes_with_none() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    let langs = Arc::new(MutableLanguages::new(Some(Lang::Ko), Lang::Ko));

    let deps = make_deps(
        Config {
            partial_translation: true,
            partial_min_chars: 10,
            ..Default::default()
        },
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
        Arc::clone(&langs) as Arc<dyn LanguageView>,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(sentence_ev(
        1,
        "안녕하세요 오늘 회의 시작하겠습니다",
        Phase::Open,
        base,
    ));
    clock.advance_ms(3_000);
    driver.send_caption(sentence_ev(
        1,
        "안녕하세요 오늘 회의 시작하겠습니다.",
        Phase::Closed,
        base.add_ms(3_000),
    ));

    assert_eq!(translator.call_count(), 0);
    let entries = latest_entries(&ui);
    assert_eq!(entries[&SentenceId(1)].state, EntryState::Done);
    assert_eq!(entries[&SentenceId(1)].translation, None);
    assert_eq!(entries[&SentenceId(1)].lang, Some(Lang::Ko));
}

#[test]
fn e_t3_closed_context_filters_to_matching_source_and_target_pairs() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("하나.");
    translator.push_ok("いち.");
    translator.push_ok("に.");
    translator.push_ok("둘.");
    translator.push_ok("미상.");
    let ui = Arc::new(RecordingUiSink::new());
    let langs = Arc::new(MutableLanguages::new(Some(Lang::En), Lang::Ko));

    let deps = make_deps(
        Config {
            context_pairs: 4,
            ..Default::default()
        },
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        ui,
        None,
        Arc::clone(&langs) as Arc<dyn LanguageView>,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // #1: (Some(En), Ko)
    driver.send_caption(sentence_ev(1, "One.", Phase::Closed, base));
    // #2: (Some(En), Ja) -> must NOT receive #1 in context
    langs.set(Some(Lang::En), Lang::Ja);
    driver.send_caption(sentence_ev(2, "Two.", Phase::Closed, base.add_ms(100)));
    // #3: (Some(En), Ja) -> must receive ONLY #2
    driver.send_caption(sentence_ev(3, "Three.", Phase::Closed, base.add_ms(200)));
    // #4: (Some(En), Ko) -> must receive ONLY #1
    langs.set(Some(Lang::En), Lang::Ko);
    driver.send_caption(sentence_ev(4, "Four.", Phase::Closed, base.add_ms(300)));
    // #5: (None, Ko) -> must receive [] (None != Some(En))
    langs.set(None, Lang::Ko);
    driver.send_caption(sentence_ev(5, "Five.", Phase::Closed, base.add_ms(400)));

    let reqs = translator.requests();
    assert_eq!(reqs.len(), 5);
    assert!(reqs[0].context.is_empty());
    assert!(reqs[1].context.is_empty());
    assert_eq!(
        reqs[2].context,
        vec![ContextPair {
            source: "Two.".to_string(),
            translation: "いち.".to_string(),
        }]
    );
    assert_eq!(
        reqs[3].context,
        vec![ContextPair {
            source: "One.".to_string(),
            translation: "하나.".to_string(),
        }]
    );
    assert!(reqs[4].context.is_empty());
}

#[test]
fn e_t4_reply_request_uses_current_heard_and_target_languages() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let langs = Arc::new(MutableLanguages::new(Some(Lang::Ja), Lang::En));

    let deps = make_deps(
        Config::default(),
        clock,
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply),
        ui,
        None,
        Arc::clone(&langs) as Arc<dyn LanguageView>,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(sentence_ev(1, "こんにちは。", Phase::Closed, base));
    driver.send_command(UiCommand::RequestReply);

    // Switch to unknown heard + Ko target and ask again.
    langs.set(None, Lang::Ko);
    driver.send_command(UiCommand::RequestReply);

    let reqs = reply.requests();
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0].conversation, Some(Lang::Ja));
    assert_eq!(reqs[0].gloss, Lang::En);
    assert_eq!(reqs[1].conversation, None);
    assert_eq!(reqs[1].gloss, Lang::Ko);
}

#[test]
fn e_t5_log_entry_lang_stays_at_initial_heard_value() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let ui = Arc::new(RecordingUiSink::new());
    let langs = Arc::new(MutableLanguages::new(Some(Lang::En), Lang::Ko));

    let deps = make_deps(
        Config::default(),
        clock,
        Arc::new(FakeTranslator::new()),
        Arc::new(FakeReplySuggester::new()),
        Arc::clone(&ui),
        None,
        Arc::clone(&langs) as Arc<dyn LanguageView>,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // Sentence #1 appears while heard = En.
    driver.send_caption(sentence_ev(1, "Hello there", Phase::Open, base));
    // Now heard changes to Ja before #1 closes.
    langs.set(Some(Lang::Ja), Lang::Ko);
    driver.send_caption(sentence_ev(
        1,
        "Hello there everyone.",
        Phase::Closed,
        base.add_ms(500),
    ));

    // Every emitted LogEntry for #1 must retain Some(Lang::En).
    let s1_entries: Vec<LogEntry> = ui
        .entries()
        .into_iter()
        .filter(|e| e.id == SentenceId(1))
        .collect();
    assert!(!s1_entries.is_empty());
    for entry in s1_entries {
        assert_eq!(entry.lang, Some(Lang::En));
    }
}

#[test]
fn e_t6_dense_heard_language_uses_ceil_half_partial_min_chars() {
    let base = Timestamp::from_millis(1_795_500_000_000);
    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    let ui = Arc::new(RecordingUiSink::new());
    // partial_min_chars = 15 => dense threshold = ceil(15 / 2) = 8.
    let langs = Arc::new(MutableLanguages::new(Some(Lang::Ja), Lang::Ko));

    let deps = make_deps(
        Config {
            partial_translation: true,
            partial_min_chars: 15,
            partial_interval_ms: 2_000,
            ..Default::default()
        },
        clock.clone(),
        Arc::clone(&translator),
        Arc::new(FakeReplySuggester::new()),
        ui,
        None,
        Arc::clone(&langs) as Arc<dyn LanguageView>,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // 7 Japanese chars (< 8): must NOT trigger partial.
    driver.send_caption(sentence_ev(1, "今日はいい天気", Phase::Open, base));
    assert_eq!(translator.call_count(), 0);

    // 8 Japanese chars (== 8): MUST trigger partial!
    driver.send_caption(sentence_ev(
        1,
        "今日はいい天気だ",
        Phase::Open,
        base.add_ms(100),
    ));
    assert_eq!(translator.call_count(), 1);
    assert_eq!(translator.requests()[0].source, Some(Lang::Ja));

    // Switch to non-dense En -> threshold back to 15.
    langs.set(Some(Lang::En), Lang::Ko);
    clock.advance_ms(3_000);
    // 14 ASCII chars (< 15): must NOT trigger partial.
    driver.send_caption(sentence_ev(
        2,
        "Fourteen chars",
        Phase::Open,
        base.add_ms(3_000),
    ));
    assert_eq!(translator.call_count(), 1);

    // 15 ASCII chars (== 15): triggers partial.
    driver.send_caption(sentence_ev(
        2,
        "Fifteen chars!!",
        Phase::Open,
        base.add_ms(3_100),
    ));
    assert_eq!(translator.call_count(), 2);
}

#[test]
fn e_t7_history_persists_lang_and_reads_legacy_lines_without_lang() {
    let dir = TempDir::new("e-t7-history-lang");
    let base = parse_rfc3339_timestamp("2026-11-26T10:00:00.000+09:00").expect("ts");

    // Pre-seed a legacy history line without `lang`.
    let hist_dir = dir.path().join("history");
    fs::create_dir_all(&hist_dir).expect("mkdir");
    fs::write(
        hist_dir.join("2026-11-26.jsonl"),
        "{\"id\":99,\"session\":\"legacy\",\"at\":\"2026-11-26T09:59:00.000+09:00\",\"source\":\"Legacy line.\",\"translation\":\"옛 번역.\",\"model\":\"gpt-5.4-mini\"}\n",
    )
    .expect("write legacy");

    let clock = ManualClock::new(base);
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("새 일본어 번역.");
    let ui = Arc::new(RecordingUiSink::new());
    let store = DataStore::with_offset(dir.path(), "sess-e-t7", kst());
    let langs = Arc::new(MutableLanguages::new(Some(Lang::Ja), Lang::Ko));

    let deps = make_deps(
        Config::default(),
        clock,
        translator,
        Arc::new(FakeReplySuggester::new()),
        ui,
        Some(store),
        Arc::clone(&langs) as Arc<dyn LanguageView>,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // Sentence #1 translated (Ja -> Ko)
    driver.send_caption(sentence_ev(1, "おはようございます。", Phase::Closed, base));
    // Sentence #2 same-language (Ko -> Ko) still saved with lang: Some(Ko)
    langs.set(Some(Lang::Ko), Lang::Ko);
    driver.send_caption(sentence_ev(
        2,
        "한국어 문장입니다.",
        Phase::Closed,
        base.add_ms(1_000),
    ));

    let raw = fs::read_to_string(hist_dir.join("2026-11-26.jsonl")).expect("read jsonl");
    assert!(raw.contains("\"lang\":\"ja\""));
    assert!(raw.contains("\"lang\":\"ko\""));

    let loaded = load_recent_history(dir.path(), 10);
    assert!(loaded.notices.is_empty());
    assert_eq!(loaded.entries.len(), 3);
    assert_eq!(loaded.entries[0].source, "Legacy line.");
    assert_eq!(loaded.entries[0].lang, None);
    assert_eq!(loaded.entries[1].source, "おはようございます。");
    assert_eq!(loaded.entries[1].lang, Some(Lang::Ja));
    assert_eq!(loaded.entries[2].source, "한국어 문장입니다.");
    assert_eq!(loaded.entries[2].lang, Some(Lang::Ko));
    assert_eq!(loaded.entries[2].translation, None);
}
