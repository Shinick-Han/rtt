//! Tests for reply context seeded from persisted history (`docs/resume-plan.md` 3.2 & 6).

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{
    CaptionEvent, Config, FixedAvailability, FixedLanguages, LanguageSettings, NotesExport,
    NotesSettings, NullNoteSink, NullNoteTaker, Phase, ReplyState, SentenceId, SentenceUpdate,
    SharedNotesSettings, Speaker, StopToken, Timestamp, UiCommand, UiUpdate,
};
use rtt_pipeline::{
    InlineSpawner, PipelineDeps, PipelineDriver, SpeakerAttribution, TranslationSwitch,
    NO_CAPTIONS_MESSAGE, REPLY_SEED_LIMIT,
};
use rtt_session_core::{
    Activity, ActivityMeter, AudioError, CaptureSource, MicCaptionsState, MicCaptionsSwitch,
    SpeakerParams,
};
use rtt_store::{local_date_string, parse_rfc3339_timestamp, DataStore, UtcOffset};
use rtt_testkit::{FakeReplySuggester, FakeTranslator, ManualClock, RecordingUiSink};

static SEQ: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(prefix: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-pipeline-resume-reply-{prefix}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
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

fn ts_kst(year: i32, month: u8, day: u8, hour: u8, min: u8, sec: u8, ms: u16) -> Timestamp {
    let raw = format!("{year:04}-{month:02}-{day:02}T{hour:02}:{min:02}:{sec:02}.{ms:03}+09:00");
    parse_rfc3339_timestamp(&raw).expect("valid RFC 3339 timestamp")
}

fn build_deps(
    config: Config,
    store: Option<DataStore>,
    clock: ManualClock,
    translator: Arc<FakeTranslator>,
    reply_suggester: Arc<FakeReplySuggester>,
    ui: Arc<RecordingUiSink>,
    history_load_limit: usize,
) -> PipelineDeps {
    PipelineDeps {
        config,
        store,
        translator,
        reply_suggester,
        ui,
        clock: Arc::new(clock),
        utc_offset: kst(),
        stop: StopToken::new(),
        llm_available: Arc::new(FixedAvailability(true)),
        startup_notices: Vec::new(),
        history_load_limit,
        languages: Arc::new(FixedLanguages(LanguageSettings::default())),
        note_taker: Arc::new(NullNoteTaker),
        note_sink: Arc::new(NullNoteSink),
        notes: SharedNotesSettings::new(NotesSettings {
            enabled: false,
            auto_summary: false,
            export: NotesExport::Off,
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

struct ActiveMeter {
    running: AtomicBool,
    activity: Mutex<Activity>,
}

impl ActiveMeter {
    fn new() -> Self {
        Self {
            running: AtomicBool::new(true),
            activity: Mutex::new(Activity::default()),
        }
    }
}

impl ActivityMeter for ActiveMeter {
    fn start(&self) -> Result<(), AudioError> {
        Ok(())
    }

    fn stop(&self) {}

    fn activity(&self, _source: CaptureSource, _from: Timestamp, _to: Timestamp) -> Activity {
        *self.activity.lock().expect("activity lock")
    }

    fn is_running(&self, _source: CaptureSource) -> bool {
        self.running.load(Ordering::Acquire)
    }

    fn take_failure(&self) -> Option<AudioError> {
        None
    }
}

fn active_speaker_attribution() -> SpeakerAttribution {
    let mic_switch = Arc::new(MicCaptionsSwitch::new());
    mic_switch.set_desired(true);
    mic_switch.set_state(MicCaptionsState::On);
    SpeakerAttribution {
        meter: Arc::new(ActiveMeter::new()),
        params: SpeakerParams::default(),
        mic_switch,
    }
}

#[test]
fn reply_from_history_only_uses_last_six_source_lines_in_order_and_calls_llm_once() {
    let dir = TempDir::new("history_only");
    let seed_store = DataStore::with_offset(dir.path(), "prior", kst());
    let old_base = ts_kst(2026, 11, 29, 13, 0, 0, 0);

    for i in 1..=10u64 {
        seed_store
            .append_history(
                SentenceId(i),
                old_base.add_ms((i as i64) * 1_000),
                format!("Old source {i}"),
                format!("옛 번역 {i}"),
                "m",
            )
            .unwrap();
    }
    // Also append a blank-source line and a corrupted JSONL line to verify empty filtering
    // and that reply-seed loading emits no extra notices.
    seed_store
        .append_history(SentenceId(11), old_base.add_ms(11_000), "   ", "빈줄", "m")
        .unwrap();
    let date_key = local_date_string(old_base, kst());
    let history_file = dir.path().join("history").join(format!("{date_key}.jsonl"));
    let mut f = OpenOptions::new().append(true).open(&history_file).unwrap();
    writeln!(f, "{{not valid json").unwrap();

    let now = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let deps = build_deps(
        Config {
            history_enabled: true,
            ..Config::default()
        },
        Some(DataStore::with_offset(dir.path(), "run", kst())),
        ManualClock::new(now),
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply),
        Arc::clone(&ui),
        0,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // history_load_limit = 0 stays unchanged: HistoryLoaded is empty and no notice is emitted.
    let history_loaded = ui
        .updates()
        .into_iter()
        .find_map(|u| match u {
            UiUpdate::HistoryLoaded(entries) => Some(entries),
            _ => None,
        })
        .expect("HistoryLoaded emitted");
    assert!(history_loaded.is_empty());
    assert!(ui.notices().is_empty());

    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 1);
    let req = reply.requests().pop().expect("reply request");
    assert_eq!(
        req.lines,
        vec![
            "Old source 5",
            "Old source 6",
            "Old source 7",
            "Old source 8",
            "Old source 9",
            "Old source 10",
        ]
    );
}

#[test]
fn reply_with_recent_current_run_captions_excludes_stale_history_and_keeps_translation_context_clean(
) {
    let dir = TempDir::new("recent_current");
    let seed_store = DataStore::with_offset(dir.path(), "prior", kst());
    let old_base = ts_kst(2026, 11, 29, 13, 0, 0, 0);
    for i in 1..=8u64 {
        seed_store
            .append_history(
                SentenceId(i),
                old_base.add_ms((i as i64) * 1_000),
                format!("Old line {i}"),
                format!("옛 번역 {i}"),
                "m",
            )
            .unwrap();
    }

    let now = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let clock = ManualClock::new(now);
    let translator = Arc::new(FakeTranslator::new());
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let deps = build_deps(
        Config {
            history_enabled: true,
            partial_translation: false,
            ..Config::default()
        },
        Some(DataStore::with_offset(dir.path(), "run", kst())),
        clock.clone(),
        Arc::clone(&translator),
        Arc::clone(&reply),
        Arc::clone(&ui),
        0,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
        id: SentenceId(1),
        text: "Current one.".to_string(),
        phase: Phase::Closed,
        at: now.add_ms(1_000),
    }));
    driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
        id: SentenceId(2),
        text: "Current two.".to_string(),
        phase: Phase::Closed,
        at: now.add_ms(2_000),
    }));
    clock.set(now.add_ms(3_000));

    // Translation context must never include reply_seed entries.
    let tr_reqs = translator.requests();
    assert_eq!(tr_reqs.len(), 2);
    assert!(tr_reqs[0].context.is_empty());
    assert_eq!(tr_reqs[1].context.len(), 1);
    assert_eq!(tr_reqs[1].context[0].source, "Current one.");

    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 1);
    let req = reply.requests().pop().expect("reply request");
    assert_eq!(req.lines, vec!["Current one.", "Current two."]);
}

#[test]
fn reply_with_only_stale_current_run_captions_combines_history_and_current_last_six() {
    let dir = TempDir::new("stale_current");
    let seed_store = DataStore::with_offset(dir.path(), "prior", kst());
    let old_base = ts_kst(2026, 11, 29, 13, 0, 0, 0);
    for i in 1..=8u64 {
        seed_store
            .append_history(
                SentenceId(i),
                old_base.add_ms((i as i64) * 1_000),
                format!("Old {i}"),
                format!("옛 {i}"),
                "m",
            )
            .unwrap();
    }

    let start = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let clock = ManualClock::new(start);
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let deps = build_deps(
        Config {
            history_enabled: true,
            partial_translation: false,
            reply_context_seconds: 180,
            ..Config::default()
        },
        Some(DataStore::with_offset(dir.path(), "run", kst())),
        clock.clone(),
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply),
        Arc::clone(&ui),
        0,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
        id: SentenceId(1),
        text: "Run stale A.".to_string(),
        phase: Phase::Closed,
        at: start.add_ms(1_000),
    }));
    driver.send_caption(CaptionEvent::Sentence(SentenceUpdate {
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
        id: SentenceId(2),
        text: "Run stale B.".to_string(),
        phase: Phase::Closed,
        at: start.add_ms(2_000),
    }));

    // Advance well past reply_context_seconds (180s) so both history and current lines are stale.
    clock.set(start.add_ms(600_000));
    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 1);
    let req = reply.requests().pop().expect("reply request");
    assert_eq!(
        req.lines,
        vec![
            "Old 5",
            "Old 6",
            "Old 7",
            "Old 8",
            "Run stale A.",
            "Run stale B.",
        ]
    );
}

#[test]
fn reply_clear_live_clears_history_seed_regardless_of_keep_from() {
    let dir = TempDir::new("clear_live");
    let seed_store = DataStore::with_offset(dir.path(), "prior", kst());
    let old_base = ts_kst(2026, 11, 29, 13, 0, 0, 0);
    for i in 1..=6u64 {
        seed_store
            .append_history(
                SentenceId(i),
                old_base.add_ms((i as i64) * 1_000),
                format!("Old {i}"),
                format!("옛 {i}"),
                "m",
            )
            .unwrap();
    }

    let now = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let deps = build_deps(
        Config {
            history_enabled: true,
            ..Config::default()
        },
        Some(DataStore::with_offset(dir.path(), "run", kst())),
        ManualClock::new(now),
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply),
        Arc::clone(&ui),
        0,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    // Even keep_from = 0 must clear reply_seed and never refill it.
    driver.send_command(UiCommand::ClearLive {
        keep_from: SentenceId(0),
    });
    driver.send_command(UiCommand::RequestReply);

    assert_eq!(reply.call_count(), 0);
    assert!(ui.updates().into_iter().any(|u| matches!(
        u,
        UiUpdate::Reply(ReplyState::Failed { message }) if message == NO_CAPTIONS_MESSAGE
    )));
}

#[test]
fn reply_history_disabled_does_not_seed_from_disk() {
    let dir = TempDir::new("history_disabled");
    let seed_store = DataStore::with_offset(dir.path(), "prior", kst());
    let old_base = ts_kst(2026, 11, 29, 13, 0, 0, 0);
    seed_store
        .append_history(SentenceId(1), old_base, "Old line", "옛 번역", "m")
        .unwrap();

    let now = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let deps = build_deps(
        Config {
            history_enabled: false,
            ..Config::default()
        },
        Some(DataStore::with_offset(dir.path(), "run", kst())),
        ManualClock::new(now),
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply),
        Arc::clone(&ui),
        0,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 0);
    assert!(ui.updates().into_iter().any(|u| matches!(
        u,
        UiUpdate::Reply(ReplyState::Failed { message }) if message == NO_CAPTIONS_MESSAGE
    )));
}

#[test]
fn reply_speaker_attribution_trims_trailing_me_lines_from_history_seed() {
    let dir = TempDir::new("speaker_sp7");
    let seed_store = DataStore::with_offset(dir.path(), "prior", kst());
    let old_base = ts_kst(2026, 11, 29, 13, 0, 0, 0);
    let rows = [
        (1u64, Some(Speaker::Them), "Can you share the ETA?"),
        (2u64, Some(Speaker::Me), "Sure, let me check."),
        (3u64, Some(Speaker::Unknown), "Friday works?"),
        (4u64, Some(Speaker::Me), "Yes, Friday."),
        (5u64, Some(Speaker::Me), "I will send a note."),
    ];
    for (id, spk, src) in rows {
        seed_store
            .append_history_with_speaker(
                SentenceId(id),
                old_base.add_ms((id as i64) * 1_000),
                src,
                "",
                "m",
                spk,
            )
            .unwrap();
    }

    let now = ts_kst(2026, 11, 29, 15, 0, 0, 0);
    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let deps = build_deps(
        Config {
            history_enabled: true,
            ..Config::default()
        },
        Some(DataStore::with_offset(dir.path(), "run", kst())),
        ManualClock::new(now),
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply),
        Arc::clone(&ui),
        0,
    );
    let mut driver = PipelineDriver::new_with_speaker(
        deps,
        Arc::new(InlineSpawner),
        TranslationSwitch::enabled(),
        Some(active_speaker_attribution()),
    );

    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 1);
    let req = reply.requests().pop().expect("reply request");
    assert_eq!(
        req.lines,
        vec![
            "Them: Can you share the ETA?",
            "Me: Sure, let me check.",
            "Them: Friday works?",
        ]
    );

    // If all selected history lines are Me, SP-7 fails with NO_CAPTIONS_MESSAGE and 0 LLM calls.
    let dir_me = TempDir::new("speaker_sp7_all_me");
    let me_store = DataStore::with_offset(dir_me.path(), "prior", kst());
    for i in 1..=6u64 {
        me_store
            .append_history_with_speaker(
                SentenceId(i),
                old_base.add_ms((i as i64) * 1_000),
                format!("Only me {i}"),
                "",
                "m",
                Some(Speaker::Me),
            )
            .unwrap();
    }
    let reply_me = Arc::new(FakeReplySuggester::new());
    let ui_me = Arc::new(RecordingUiSink::new());
    let deps_me = build_deps(
        Config {
            history_enabled: true,
            ..Config::default()
        },
        Some(DataStore::with_offset(dir_me.path(), "run", kst())),
        ManualClock::new(now),
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply_me),
        Arc::clone(&ui_me),
        0,
    );
    let mut driver_me = PipelineDriver::new_with_speaker(
        deps_me,
        Arc::new(InlineSpawner),
        TranslationSwitch::enabled(),
        Some(active_speaker_attribution()),
    );
    driver_me.send_command(UiCommand::RequestReply);
    assert_eq!(reply_me.call_count(), 0);
    assert!(ui_me.updates().into_iter().any(|u| matches!(
        u,
        UiUpdate::Reply(ReplyState::Failed { message }) if message == NO_CAPTIONS_MESSAGE
    )));
}

#[test]
fn reply_fresh_history_uses_actual_timestamps_and_respects_seed_limit() {
    let dir = TempDir::new("fresh_history");
    let seed_store = DataStore::with_offset(dir.path(), "prior", kst());
    let now = ts_kst(2026, 11, 29, 15, 0, 0, 0);

    // Seed 50 lines ending 10 seconds before `now` so the newest 10 are within 180s.
    let total = (REPLY_SEED_LIMIT + 10) as u64;
    for i in 1..=total {
        let offset_ms = if i <= total - 10 {
            -600_000 + (i as i64) * 1_000
        } else {
            -100_000 + ((i - (total - 10)) as i64) * 5_000
        };
        seed_store
            .append_history(
                SentenceId(i),
                now.add_ms(offset_ms),
                format!("Line {i}"),
                "",
                "m",
            )
            .unwrap();
    }

    let reply = Arc::new(FakeReplySuggester::new());
    let ui = Arc::new(RecordingUiSink::new());
    let deps = build_deps(
        Config {
            history_enabled: true,
            reply_context_seconds: 180,
            reply_context_lines: 8,
            ..Config::default()
        },
        Some(DataStore::with_offset(dir.path(), "run", kst())),
        ManualClock::new(now),
        Arc::new(FakeTranslator::new()),
        Arc::clone(&reply),
        Arc::clone(&ui),
        0,
    );
    let mut driver = PipelineDriver::new(deps, Arc::new(InlineSpawner));

    driver.send_command(UiCommand::RequestReply);
    assert_eq!(reply.call_count(), 1);
    let req = reply.requests().pop().expect("reply request");
    assert_eq!(
        req.lines,
        (total - 7..=total)
            .map(|i| format!("Line {i}"))
            .collect::<Vec<_>>()
    );
}
