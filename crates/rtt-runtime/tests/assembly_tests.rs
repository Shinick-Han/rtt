//! End-to-end gated assembly integration tests wiring real `rtt-store`, `rtt-pipeline`,
//! `rtt-llm` (`KeySource::Missing`), `rtt-runtime` supervision, and `rtt-testkit` fakes.

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, EntryState, Phase, ReplyState, SentenceId,
    SentenceUpdate, SourceStatus, StopToken, Timestamp, UiCommand, UiUpdate,
};
use rtt_llm::{KeySource, OpenAiClient};
use rtt_runtime::assembly::{AssembledRuntime, AssemblyConfig};
use rtt_runtime::panic_guard::ThreadExit;
use rtt_runtime::SharedEngineGate;
use rtt_store::{load_config, load_recent_history, load_usage, UtcOffset, HISTORY_ID_BASE};
use rtt_testkit::{
    FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink, ReplayMode, ReplayRecord,
    ReplaySource,
};

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir =
        std::env::temp_dir().join(format!("rtt_app_m2_{tag}_{}_{}", std::process::id(), nanos));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn wait_until(timeout: Duration, mut pred: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        if pred() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    pred()
}

fn once_replay_factory(
    records: Vec<ReplayRecord>,
) -> Box<dyn Fn() -> Box<dyn CaptionSource> + Send> {
    let slot = Arc::new(Mutex::new(Some(records)));
    Box::new(move || {
        let batch = slot
            .lock()
            .ok()
            .and_then(|mut g| g.take())
            .unwrap_or_default();
        Box::new(ReplaySource::new(batch, ReplayMode::Immediate))
    })
}

struct PanickingCaptionSource;

impl CaptionSource for PanickingCaptionSource {
    fn run(self: Box<Self>, _sink: CaptionSink, _stop: StopToken) {
        panic!("injected caption source panic");
    }
}

#[test]
fn full_assembly_persists_history_and_usage_and_reloads_with_synthetic_ids() {
    let data_dir = unique_temp_dir("full_roundtrip");
    // Write a config with one invalid field to verify config notice propagation,
    // plus partial_translation disabled for deterministic closed-only translation.
    fs::write(
        data_dir.join("config.json"),
        r#"{"partial_translation": false, "context_pairs": "not-a-number"}"#,
    )
    .expect("write config.json");

    let kst = UtcOffset::from_hms(9, 0, 0).expect("KST offset");
    // 2026-11-24T12:00:00Z = 2026-11-24T21:00:00+09:00
    let base_ts = Timestamp::from_millis(1_795_521_600_000);
    let clock = Arc::new(ManualClock::new(base_ts));

    let records = vec![
        ReplayRecord {
            t_ms: 0,
            event: CaptionEvent::Status(SourceStatus::Ready),
        },
        ReplayRecord {
            t_ms: 10,
            event: CaptionEvent::Sentence(SentenceUpdate {
                speech_window: None,
                detected_lang: None,
                translation: None,
                native_translation: false,
                speaker: None,
                source_speaker: None,
                audio_origin: None,
                id: SentenceId(1),
                text: "Well, that was fast.".to_string(),
                phase: Phase::Closed,
                at: base_ts.add_ms(10),
            }),
        },
        ReplayRecord {
            t_ms: 20,
            event: CaptionEvent::Sentence(SentenceUpdate {
                speech_window: None,
                detected_lang: None,
                translation: None,
                native_translation: false,
                speaker: None,
                source_speaker: None,
                audio_origin: None,
                id: SentenceId(2),
                text: "Want to queue another match?".to_string(),
                phase: Phase::Closed,
                at: base_ts.add_ms(20),
            }),
        },
    ];

    let loaded = load_config(&data_dir);
    assert!(!loaded.config.partial_translation);
    assert_eq!(loaded.config.context_pairs, 3);
    assert!(!loaded.notices.is_empty());

    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("와, 빠르네.");
    translator.push_ok("한 판 더 돌릴래?");
    let suggester = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());

    let notes_settings = rtt_core::SharedNotesSettings::new(loaded.config.notes_settings());
    let (runtime, cmd_sink) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config: loaded.config,
            startup_notices: loaded.notices,
            translator: translator.clone(),
            reply_suggester: suggester.clone(),
            note_taker: Arc::new(rtt_core::NullNoteTaker),
            notes_settings,
            llm_available: Arc::new(rtt_core::FixedAvailability(true)),
            clock: clock.clone(),
            utc_offset: kst,
            session_id: Some("session-1".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
        },
        once_replay_factory(records),
        ui.clone(),
        Arc::new(SharedEngineGate::default()),
    )
    .expect("start assembled runtime");

    // Wait for both closed sentences to finish translating.
    assert!(wait_until(Duration::from_secs(3), || {
        ui.entries()
            .iter()
            .filter(|e| e.state == EntryState::Done)
            .count()
            >= 2
    }));

    // Trigger reply suggestion and wait for ReplyState::Done.
    cmd_sink(UiCommand::RequestReply);
    assert!(wait_until(Duration::from_secs(3), || {
        ui.updates()
            .iter()
            .any(|u| matches!(u, UiUpdate::Reply(ReplyState::Done(_))))
    }));

    // Verify Quit triggers prompt shutdown (< 500ms) and flushes usage + history.
    let stop_started = Instant::now();
    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
    assert!(
        stop_started.elapsed() < Duration::from_millis(500),
        "shutdown took {:?}",
        stop_started.elapsed()
    );

    assert_eq!(translator.call_count(), 2);
    assert_eq!(suggester.call_count(), 1);
    assert!(!ui.notices().is_empty(), "config warning notice expected");

    let saved_usage = load_usage(&data_dir);
    let today_cost = saved_usage.days.get("2026-11-24").copied().unwrap_or(0.0);
    assert!(today_cost > 0.0, "expected persisted usage > 0");

    // Verify persisted history on disk loads with synthetic IDs >= HISTORY_ID_BASE.
    let history = load_recent_history(&data_dir, 300).entries;
    assert_eq!(history.len(), 2);
    assert!(history[0].id.0 >= HISTORY_ID_BASE);
    assert!(history[1].id.0 >= HISTORY_ID_BASE);
    assert_eq!(history[0].source, "Well, that was fast.");
    assert_eq!(history[0].translation.as_deref(), Some("와, 빠르네."));
    assert_eq!(history[1].source, "Want to queue another match?");
    assert_eq!(history[1].translation.as_deref(), Some("한 판 더 돌릴래?"));

    // Session 2: start_gated begins with an empty live view (L-1).
    let ui2 = Arc::new(RecordingUiSink::new());
    let loaded2 = load_config(&data_dir);
    let notes_settings2 = rtt_core::SharedNotesSettings::new(loaded2.config.notes_settings());
    let (runtime2, cmd_sink2) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config: loaded2.config,
            startup_notices: Vec::new(),
            translator: Arc::new(FakeTranslator::new()),
            reply_suggester: Arc::new(FakeReplySuggester::new()),
            note_taker: Arc::new(rtt_core::NullNoteTaker),
            notes_settings: notes_settings2,
            llm_available: Arc::new(rtt_core::FixedAvailability(true)),
            clock,
            utc_offset: kst,
            session_id: Some("session-2".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
        },
        once_replay_factory(Vec::new()),
        ui2.clone(),
        Arc::new(SharedEngineGate::default()),
    )
    .expect("start second session");

    assert!(wait_until(Duration::from_secs(2), || {
        ui2.updates()
            .iter()
            .any(|u| matches!(u, UiUpdate::HistoryLoaded(_)))
    }));

    cmd_sink2(UiCommand::Quit);
    drop(cmd_sink2);
    let report2 = runtime2.shutdown();
    assert_eq!(report2.captions, ThreadExit::Completed);

    let loaded_live = ui2
        .updates()
        .into_iter()
        .find_map(|u| match u {
            UiUpdate::HistoryLoaded(entries) => Some(entries),
            _ => None,
        })
        .expect("HistoryLoaded emitted");
    assert!(loaded_live.is_empty());

    let _ = fs::remove_dir_all(&data_dir);
}

#[test]
fn full_assembly_missing_key_emits_notice_and_keeps_recording_captions() {
    let data_dir = unique_temp_dir("missing_key");
    let loaded = load_config(&data_dir);
    let client = Arc::new(OpenAiClient::new(&loaded.config, KeySource::Missing));
    assert!(!client.has_key());

    let ui = Arc::new(RecordingUiSink::new());
    let records = vec![
        ReplayRecord {
            t_ms: 0,
            event: CaptionEvent::Status(SourceStatus::Ready),
        },
        ReplayRecord {
            t_ms: 10,
            event: CaptionEvent::Sentence(SentenceUpdate {
                speech_window: None,
                detected_lang: None,
                translation: None,
                native_translation: false,
                speaker: None,
                source_speaker: None,
                audio_origin: None,
                id: SentenceId(1),
                text: "Caption recorded without API key.".to_string(),
                phase: Phase::Closed,
                at: Timestamp::from_millis(1_795_521_600_010),
            }),
        },
    ];

    let notes_settings = rtt_core::SharedNotesSettings::new(loaded.config.notes_settings());
    let (runtime, cmd_sink) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config: loaded.config,
            startup_notices: loaded.notices,
            translator: client.clone(),
            reply_suggester: client.clone(),
            note_taker: client,
            notes_settings,
            llm_available: Arc::new(rtt_core::FixedAvailability(false)),
            clock: Arc::new(ManualClock::from_millis(1_795_521_600_000)),
            utc_offset: UtcOffset::UTC,
            session_id: Some("session-nokey".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
        },
        once_replay_factory(records),
        ui.clone(),
        Arc::new(SharedEngineGate::default()),
    )
    .expect("start assembled runtime");

    assert!(wait_until(Duration::from_secs(2), || {
        !ui.entries().is_empty() && !ui.notices().is_empty()
    }));

    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);

    assert!(
        ui.notices()
            .iter()
            .any(|n| n == rtt_runtime::startup::MISSING_KEY_NOTICE),
        "expected provider-neutral missing-key notice, got {:?}",
        ui.notices()
    );
    assert!(
        ui.notices().iter().all(|n| !n.contains("OPENAI_API_KEY")),
        "missing-key notice must be provider-neutral, got {:?}",
        ui.notices()
    );
    let entries = ui.entries();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].source, "Caption recorded without API key.");
    assert_eq!(entries[0].translation, None);

    let _ = fs::remove_dir_all(&data_dir);
}

#[test]
fn full_assembly_caption_panic_is_caught_and_reported_as_notice() {
    let data_dir = unique_temp_dir("caption_panic");
    let loaded = load_config(&data_dir);
    let ui = Arc::new(RecordingUiSink::new());

    let notes_settings = rtt_core::SharedNotesSettings::new(loaded.config.notes_settings());
    let (runtime, cmd_sink) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config: loaded.config,
            startup_notices: Vec::new(),
            translator: Arc::new(FakeTranslator::new()),
            reply_suggester: Arc::new(FakeReplySuggester::new()),
            note_taker: Arc::new(rtt_core::NullNoteTaker),
            notes_settings,
            llm_available: Arc::new(rtt_core::FixedAvailability(false)),
            clock: Arc::new(ManualClock::from_millis(1_795_521_600_000)),
            utc_offset: UtcOffset::UTC,
            session_id: Some("session-panic".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
        },
        Box::new(|| Box::new(PanickingCaptionSource)),
        ui.clone(),
        Arc::new(SharedEngineGate::default()),
    )
    .expect("start assembled runtime");

    assert!(wait_until(Duration::from_secs(2), || {
        ui.notices()
            .iter()
            .any(|n| n.contains("injected caption source panic"))
    }));

    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);

    let _ = fs::remove_dir_all(&data_dir);
}
