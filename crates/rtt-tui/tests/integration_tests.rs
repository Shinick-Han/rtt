//! Integration tests wiring `rtt-testkit` fakes into `rtt-runtime::AssembledRuntime` and
//! verifying the final `ratatui::TestBackend` frame (docs/tui-plan.md S2-6).

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ratatui::backend::TestBackend;
use ratatui::Terminal;
use rtt_core::{
    CaptionEvent, Config, Phase, SentenceId, SentenceUpdate, SourceStatus, Timestamp, UiCommand,
    UiSink,
};
use rtt_runtime::assembly::{AssembledRuntime, AssemblyConfig};
use rtt_runtime::panic_guard::ThreadExit;
use rtt_runtime::SharedEngineGate;
use rtt_testkit::{
    FakeReplySuggester, FakeTranslator, ManualClock, ReplayMode, ReplayRecord, ReplaySource,
};
use rtt_tui::{display_width, render_tui, BoldCurrentRenderer, TuiSink, TuiState};
use time::UtcOffset;

fn unique_temp_dir(tag: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "rtt_tui_s2_6_{tag}_{}_{}",
        std::process::id(),
        nanos
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn render_text(state: &mut TuiState, width: u16, height: u16) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test terminal");
    let renderer = BoldCurrentRenderer;
    terminal
        .draw(|frame| render_tui(frame, state, &renderer))
        .expect("draw");
    let buf = terminal.backend().buffer();
    let mut lines = Vec::new();
    for y in 0..buf.area.height {
        let mut row = String::new();
        let mut x = 0u16;
        while x < buf.area.width {
            let sym = buf[(x, y)].symbol();
            let w = display_width(sym).max(1) as u16;
            row.push_str(sym);
            x = x.saturating_add(w);
        }
        lines.push(row.trim_end().to_string());
    }
    lines.join("\n")
}

#[test]
fn replay_source_and_fake_translator_through_assembled_runtime_render_expected_tui_screen() {
    let data_dir = unique_temp_dir("replay");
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
                text: "Let us grab coffee after the meeting.".to_string(),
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
                text: "Sounds good, I will meet you downstairs.".to_string(),
                phase: Phase::Closed,
                at: base_ts.add_ms(20),
            }),
        },
    ];

    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("회의 끝나고 커피 한잔하자.");
    translator.push_ok("좋아, 아래층에서 만나자.");

    let suggester = Arc::new(FakeReplySuggester::new());
    let (tui_sink, updates_rx) = TuiSink::channel();
    let shared_sink: Arc<dyn UiSink> = Arc::new(tui_sink);

    let config = Config {
        partial_translation: false,
        ..Config::default()
    };

    let records_slot = Arc::new(std::sync::Mutex::new(Some(records)));
    let (runtime, cmd_sink) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config,
            startup_notices: Vec::new(),
            translator: translator.clone(),
            reply_suggester: suggester.clone(),
            note_taker: Arc::new(rtt_core::NullNoteTaker),
            notes_settings: rtt_core::SharedNotesSettings::new(Config::default().notes_settings()),
            llm_available: Arc::new(rtt_core::FixedAvailability(true)),
            clock,
            utc_offset: UtcOffset::UTC,
            session_id: Some("tui-s2-6".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
            soniox_key: Default::default(),
            soniox_native_translate: Default::default(),
        },
        Box::new(move || {
            let batch = records_slot
                .lock()
                .ok()
                .and_then(|mut g| g.take())
                .unwrap_or_default();
            Box::new(ReplaySource::new(batch, ReplayMode::Immediate))
        }),
        shared_sink,
        Arc::new(SharedEngineGate::default()),
    )
    .expect("start assembled runtime");

    let mut state = TuiState::new(UtcOffset::UTC);
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        while let Ok(update) = updates_rx.try_recv() {
            state.apply_update(update);
        }
        let all_translated = state.rows().len() >= 2
            && state
                .rows()
                .iter()
                .all(|r| !r.translation.is_empty() && r.translation != "Translation failed");
        if all_translated {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    // Also exercise reply suggestion flow through AssembledRuntime -> TuiState.
    cmd_sink(UiCommand::RequestReply);
    let reply_deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < reply_deadline {
        while let Ok(update) = updates_rx.try_recv() {
            state.apply_update(update);
        }
        if state.is_reply_open() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);

    let screen = render_text(&mut state, 80, 24);
    assert!(
        screen.contains("회의 끝나고 커피 한잔하자."),
        "expected first translation on screen:\n{screen}"
    );
    assert!(
        screen.contains("Let us grab coffee after the meeting."),
        "expected first source on screen:\n{screen}"
    );
    assert!(
        screen.contains("좋아, 아래층에서 만나자."),
        "expected second translation on screen:\n{screen}"
    );
    assert!(
        screen.contains("Sounds good, I will meet you downstairs."),
        "expected second source on screen:\n{screen}"
    );
    assert!(
        screen.contains("1-3 Copy · Enter Retry · Esc Close"),
        "expected open reply key hints on screen:\n{screen}"
    );

    assert_eq!(translator.call_count(), 2);
    assert_eq!(suggester.call_count(), 1);

    let _ = fs::remove_dir_all(&data_dir);
}

#[test]
fn non_tty_stdout_exits_with_code_one_without_entering_tui() {
    let bin = env!("CARGO_BIN_EXE_rtt");
    let output = Command::new(bin)
        .output()
        .expect("spawn rtt with piped stdout");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.lines().count() == 1 && !stderr.trim().is_empty(),
        "expected one-line error on stderr, got: {stderr:?}"
    );
}

#[test]
fn dictate_refuses_a_non_tty_stdout_with_or_without_remote() {
    let data_dir = unique_temp_dir("dictate_non_tty");
    for (flags, expected) in [
        (
            &["dictate"][..],
            "rtt dictate requires an interactive terminal",
        ),
        (
            &["dictate", "--remote"][..],
            "rtt dictate --remote requires an interactive terminal",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_rtt"))
            .args(flags)
            .env("RTT_DATA_DIR", &data_dir)
            .output()
            .expect("spawn rtt dictate with piped stdout");
        assert_eq!(output.status.code(), Some(1), "{flags:?}");
        assert!(output.stdout.is_empty(), "{flags:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(stderr.trim(), expected);
    }
    assert!(!data_dir.join("dictate.json").exists());
    let _ = fs::remove_dir_all(&data_dir);
}

#[test]
fn dictate_help_exits_zero_within_80_columns_without_tty() {
    let output = Command::new(env!("CARGO_BIN_EXE_rtt"))
        .args(["dictate", "--help"])
        .output()
        .expect("spawn rtt dictate --help");
    assert_eq!(output.status.code(), Some(0));
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("rtt dictate [options]"));
    for line in stdout.lines() {
        assert!(display_width(line) <= 80, "over 80 columns: {line}");
    }
}

#[test]
fn invalid_theme_flag_exits_with_code_one_and_error_line() {
    let bin = env!("CARGO_BIN_EXE_rtt");
    let output = Command::new(bin)
        .args(["--theme", "invalid-palette"])
        .output()
        .expect("spawn rtt with invalid --theme");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.lines().count() == 1 && stderr.contains("--theme"),
        "expected one-line --theme error on stderr, got: {stderr:?}"
    );
}

#[test]
fn u10_invalid_mode_and_missing_play_file_exit_with_code_one() {
    let bin = env!("CARGO_BIN_EXE_rtt");

    let bad_mode = Command::new(bin)
        .args(["--mode", "unsupported"])
        .output()
        .expect("spawn rtt with invalid --mode");
    assert_eq!(bad_mode.status.code(), Some(1));
    let stderr_mode = String::from_utf8_lossy(&bad_mode.stderr);
    assert!(
        stderr_mode.lines().count() == 1 && stderr_mode.contains("--mode"),
        "expected one-line --mode error on stderr, got: {stderr_mode:?}"
    );

    let missing_play = Command::new(bin)
        .args(["play"])
        .output()
        .expect("spawn rtt with missing play arg");
    assert_eq!(missing_play.status.code(), Some(1));
    let stderr_play = String::from_utf8_lossy(&missing_play.stderr);
    assert!(
        stderr_play.lines().count() == 1 && stderr_play.contains("play"),
        "expected one-line play error on stderr, got: {stderr_play:?}"
    );
}

#[test]
fn s4_record_only_mode_never_starts_captions_and_makes_zero_translation_calls() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use rtt_session::testing::{FakePlayer, FakeRecorder};
    use rtt_session_core::{EngineGate, SessionBackend, WorkMode};
    use rtt_tui::prepare_tui_session;

    let data_dir = unique_temp_dir("s4_record_only");
    let sessions_dir = data_dir.join("sessions");
    fs::write(
        data_dir.join("tui.json"),
        serde_json::json!({ "sessions_dir": sessions_dir }).to_string(),
    )
    .expect("write tui.json");

    let base_ts = Timestamp::from_millis(1_795_521_600_000);
    let clock = Arc::new(ManualClock::new(base_ts));

    let prepared = prepare_tui_session(
        &data_dir,
        Some(WorkMode::RecordOnly),
        None,
        Box::new(FakeRecorder::new()),
        Box::new(FakePlayer::new()),
        clock.clone(),
    );

    assert!(!prepared.gate.captions());
    assert!(!prepared.gate.translation());

    let source_created = Arc::new(AtomicUsize::new(0));
    let created_clone = Arc::clone(&source_created);
    let make_source: Box<dyn Fn() -> Box<dyn rtt_core::CaptionSource> + Send> =
        Box::new(move || {
            created_clone.fetch_add(1, Ordering::SeqCst);
            Box::new(ReplaySource::new(Vec::new(), ReplayMode::Immediate))
        });

    let translator = Arc::new(FakeTranslator::new());
    let suggester = Arc::new(FakeReplySuggester::new());
    let (tui_sink, _rx) = TuiSink::channel();

    let (runtime, cmd_sink) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config: Config::default(),
            startup_notices: prepared.config_notices,
            translator: translator.clone(),
            reply_suggester: suggester,
            note_taker: Arc::new(rtt_core::NullNoteTaker),
            notes_settings: rtt_core::SharedNotesSettings::new(Config::default().notes_settings()),
            llm_available: Arc::new(rtt_core::FixedAvailability(true)),
            clock,
            utc_offset: UtcOffset::UTC,
            session_id: Some("s4-record-only".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
            soniox_key: Default::default(),
            soniox_native_translate: Default::default(),
        },
        make_source,
        Arc::new(tui_sink),
        Arc::clone(&prepared.gate),
    )
    .expect("start gated runtime");

    std::thread::sleep(Duration::from_millis(120));

    // Shutdown order: session first, then engine.
    let mut ctrl = prepared.controller;
    let _ = ctrl.shutdown();
    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);

    assert_eq!(
        source_created.load(Ordering::SeqCst),
        0,
        "RecordOnly mode must never launch CaptionSource"
    );
    assert_eq!(translator.call_count(), 0);

    let _ = fs::remove_dir_all(&data_dir);
}

#[test]
fn s4_transcribe_mode_play_file_and_shutdown_order_session_before_engine() {
    use std::sync::Mutex;

    use rtt_session::testing::{FakePlayer, FakeRecorder};
    use rtt_session_core::{EngineGate, PlayerStatus, SessionBackend, SessionCommand, WorkMode};
    use rtt_tui::{prepare_tui_session, ActiveTab};

    let data_dir = unique_temp_dir("s4_transcribe_and_shutdown");
    let sessions_dir = data_dir.join("sessions");
    fs::write(
        data_dir.join("tui.json"),
        serde_json::json!({
            "sessions_dir": sessions_dir,
            "default_mode": "transcribe"
        })
        .to_string(),
    )
    .expect("write tui.json");

    let base_ts = Timestamp::from_millis(1_795_521_600_000);
    let clock = Arc::new(ManualClock::new(base_ts));

    // 1. Verify default_mode from tui.json is picked up when mode_override is None,
    //    and recording + live transcript tapping + shutdown order (session -> engine) works.
    let mut prepared = prepare_tui_session(
        &data_dir,
        None,
        None,
        Box::new(FakeRecorder::new()),
        Box::new(FakePlayer::new()),
        clock.clone(),
    );
    assert!(prepared.gate.captions());
    assert!(!prepared.gate.translation());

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
                text: "Testing transcribe mode with zero API calls.".to_string(),
                phase: Phase::Closed,
                at: base_ts.add_ms(10),
            }),
        },
    ];

    let translator = Arc::new(FakeTranslator::new());
    let suggester = Arc::new(FakeReplySuggester::new());
    let (tui_sink, updates_rx) = TuiSink::channel();
    let records_shared = Arc::new(Mutex::new(Some(records)));
    let rec_factory_ref = Arc::clone(&records_shared);

    let (runtime, cmd_sink) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config: Config {
                partial_translation: false,
                ..Config::default()
            },
            startup_notices: prepared.config_notices,
            translator: translator.clone(),
            reply_suggester: suggester,
            note_taker: Arc::new(rtt_core::NullNoteTaker),
            notes_settings: rtt_core::SharedNotesSettings::new(Config::default().notes_settings()),
            llm_available: Arc::new(rtt_core::FixedAvailability(true)),
            clock: clock.clone(),
            utc_offset: UtcOffset::UTC,
            session_id: Some("s4-transcribe".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
            soniox_key: Default::default(),
            soniox_native_translate: Default::default(),
        },
        Box::new(move || {
            let batch = rec_factory_ref
                .lock()
                .ok()
                .and_then(|mut g| g.take())
                .unwrap_or_default();
            Box::new(ReplaySource::new(batch, ReplayMode::Immediate))
        }),
        Arc::new(tui_sink),
        Arc::clone(&prepared.gate),
    )
    .expect("start gated runtime");

    let mut state = TuiState::new(UtcOffset::UTC);
    let _ = state.apply_session_updates(prepared.controller.snapshot());
    // Start recording before captions arrive so the closed sentence is tapped into the session.
    let _ =
        state.apply_session_updates(prepared.controller.handle(SessionCommand::ToggleRecording));

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        while let Ok(update) = updates_rx.try_recv() {
            let su = prepared.controller.on_ui_update(&update);
            state.apply_update(update);
            let _ = state.apply_session_updates(su);
        }
        if !state.rows().is_empty() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    // Shutdown order: session FIRST (finalizes recording & writes transcript.txt), engine SECOND.
    let shutdown_updates = prepared.controller.shutdown();
    let _ = state.apply_session_updates(shutdown_updates);
    assert!(
        state.recording_badge().is_none(),
        "recording must be finalized during session shutdown before engine shutdown"
    );

    // Verify transcript.txt was flushed to disk before engine shutdown.
    let txt_found = fs::read_dir(&sessions_dir)
        .expect("read sessions_dir")
        .filter_map(Result::ok)
        .any(|entry| entry.path().join("transcript.txt").is_file());
    assert!(
        txt_found,
        "SessionController::shutdown must flush transcript.txt before engine shutdown"
    );

    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
    assert_eq!(
        translator.call_count(),
        0,
        "Transcribe mode must make 0 translation API calls"
    );

    // 2. Verify `play <file>` startup opens Player tab immediately (U-10).
    let ext_audio = data_dir.join("clip.wav");
    fs::write(&ext_audio, b"RIFFfakewav").expect("write dummy wav");
    let fake_player = FakePlayer::new();
    fake_player.set_file_duration(&ext_audio, Some(15_000));

    let play_prepared = prepare_tui_session(
        &data_dir,
        Some(WorkMode::Translate),
        Some(ext_audio.clone()),
        Box::new(FakeRecorder::new()),
        Box::new(fake_player),
        clock,
    );
    let mut play_state = TuiState::new(UtcOffset::UTC);
    let _ = play_state.apply_session_updates(play_prepared.controller.snapshot());
    let _ = play_state.apply_session_updates(play_prepared.initial_session_updates);

    assert_eq!(play_state.active_tab(), ActiveTab::Player);
    assert!(
        matches!(
            play_state.player_status(),
            PlayerStatus::Open { title, .. } if title.contains("clip")
        ),
        "unexpected player status: {:?}",
        play_state.player_status()
    );

    let _ = fs::remove_dir_all(&data_dir);
}

/// Ignored manual benchmark helper for S4 CPU/memory measurement under real `WasapiRecorder`,
/// `SessionController`, and `AssembledRuntime::start_gated` in `RecordOnly` mode
/// (0 LiveCaptions, 0 OpenAI calls, temp dir deleted before exit).
#[test]
#[ignore = "runs real WASAPI loopback recording for 25s in temp dir for S4 CPU/memory measurement"]
fn s4_measure_real_recording_session_25s() {
    use rtt_audio::{RodioPlayer, WasapiRecorder};
    use rtt_core::SystemClock;
    use rtt_session_core::{SessionBackend, SessionCommand, WorkMode};
    use rtt_tui::{prepare_tui_session, SessionTickScheduler};

    let data_dir = unique_temp_dir("s4_bench_record");
    let sessions_dir = data_dir.join("sessions");
    fs::write(
        data_dir.join("tui.json"),
        serde_json::json!({ "sessions_dir": sessions_dir }).to_string(),
    )
    .expect("write tui.json");

    let mut prepared = prepare_tui_session(
        &data_dir,
        Some(WorkMode::RecordOnly),
        None,
        Box::new(WasapiRecorder::new()),
        Box::new(RodioPlayer::new()),
        Arc::new(SystemClock),
    );

    let (tui_sink, updates_rx) = TuiSink::channel();
    let (runtime, cmd_sink) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config: Config::default(),
            startup_notices: prepared.config_notices,
            translator: Arc::new(FakeTranslator::new()),
            reply_suggester: Arc::new(FakeReplySuggester::new()),
            note_taker: Arc::new(rtt_core::NullNoteTaker),
            notes_settings: rtt_core::SharedNotesSettings::new(Config::default().notes_settings()),
            llm_available: Arc::new(rtt_core::FixedAvailability(false)),
            clock: Arc::new(SystemClock),
            utc_offset: UtcOffset::UTC,
            session_id: Some("s4-bench-record".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
            soniox_key: Default::default(),
            soniox_native_translate: Default::default(),
        },
        Box::new(|| Box::new(ReplaySource::new(Vec::new(), ReplayMode::Immediate))),
        Arc::new(tui_sink),
        Arc::clone(&prepared.gate),
    )
    .expect("start gated runtime");

    let mut state = TuiState::new(UtcOffset::UTC);
    let _ = state.apply_session_updates(prepared.controller.snapshot());
    let start_updates = prepared.controller.handle(SessionCommand::ToggleRecording);
    let _ = state.apply_session_updates(start_updates);
    assert!(
        prepared.controller.wants_tick(),
        "real WASAPI recording should be active"
    );

    let mut scheduler = SessionTickScheduler::new();
    let end_at = Instant::now() + Duration::from_secs(25);
    while Instant::now() < end_at {
        while let Ok(u) = updates_rx.try_recv() {
            let su = prepared.controller.on_ui_update(&u);
            state.apply_update(u);
            let _ = state.apply_session_updates(su);
        }
        let now = Instant::now();
        let _ = state.tick(now);
        let _ = scheduler.poll(&mut prepared.controller, &mut state, now);
        std::thread::sleep(Duration::from_millis(33));
    }

    let _ = prepared.controller.shutdown();
    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let _ = runtime.shutdown();
    // Delete all temporary recorded audio immediately (session-plan.md section 8).
    let _ = fs::remove_dir_all(&data_dir);
}

// ---- M5 (MU-7) assembly integration tests ----

struct CountingActivityMeter {
    running: std::sync::atomic::AtomicBool,
    start_count: std::sync::atomic::AtomicUsize,
    stop_count: std::sync::atomic::AtomicUsize,
    activity_queries: std::sync::atomic::AtomicUsize,
    me_after: Option<Timestamp>,
}

impl CountingActivityMeter {
    fn new(me_after: Option<Timestamp>) -> Self {
        Self {
            running: std::sync::atomic::AtomicBool::new(false),
            start_count: std::sync::atomic::AtomicUsize::new(0),
            stop_count: std::sync::atomic::AtomicUsize::new(0),
            activity_queries: std::sync::atomic::AtomicUsize::new(0),
            me_after,
        }
    }

    fn start_count(&self) -> usize {
        self.start_count.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn stop_count(&self) -> usize {
        self.stop_count.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn activity_queries(&self) -> usize {
        self.activity_queries
            .load(std::sync::atomic::Ordering::SeqCst)
    }
}

impl rtt_session_core::ActivityMeter for CountingActivityMeter {
    fn start(&self) -> Result<(), rtt_session_core::AudioError> {
        self.start_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.running
            .store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }

    fn stop(&self) {
        self.stop_count
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.running
            .store(false, std::sync::atomic::Ordering::SeqCst);
    }

    fn is_running(&self, _source: rtt_session_core::CaptureSource) -> bool {
        self.running.load(std::sync::atomic::Ordering::SeqCst)
    }

    fn activity(
        &self,
        source: rtt_session_core::CaptureSource,
        from: Timestamp,
        to: Timestamp,
    ) -> rtt_session_core::Activity {
        self.activity_queries
            .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if !self.running.load(std::sync::atomic::Ordering::SeqCst) {
            return rtt_session_core::Activity::default();
        }
        let covered_ms = to.as_millis().saturating_sub(from.as_millis()).max(0) as u64;
        let is_me_window = self.me_after.is_some_and(|cutoff| from >= cutoff);
        let voiced = match (source, is_me_window) {
            (rtt_session_core::CaptureSource::Microphone, true)
            | (rtt_session_core::CaptureSource::SystemOutput, false) => covered_ms.min(900),
            _ => 0,
        };
        rtt_session_core::Activity {
            voiced_ms: voiced,
            covered_ms,
        }
    }

    fn take_failure(&self) -> Option<rtt_session_core::AudioError> {
        None
    }
}

struct MicAwareReplaySource {
    records: Vec<ReplayRecord>,
    mic_switch: Arc<rtt_session_core::MicCaptionsSwitch>,
    mic_setting_accesses: Arc<std::sync::atomic::AtomicUsize>,
    apply_state: rtt_session_core::MicCaptionsState,
}

impl rtt_core::CaptionSource for MicAwareReplaySource {
    fn run(self: Box<Self>, sink: rtt_core::CaptionSink, stop: rtt_core::StopToken) {
        // Mirror LiveCaptionsSource (CAP-2 / CAP-5): touch the Live Captions mic setting
        // ONLY when `mic_switch.desired()` is true.
        if self.mic_switch.desired() {
            self.mic_setting_accesses
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.mic_switch.set_state(self.apply_state);
        }
        Box::new(ReplaySource::new(self.records, ReplayMode::Immediate)).run(sink, stop);
    }
}

#[test]
fn mu7_mic_off_default_starts_zero_meter_zero_mic_recorder_and_zero_mic_switch_access() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use rtt_session::testing::{FakePlayer, FakeRecorder};
    use rtt_session_core::{
        EngineGate, MicCaptionsState, MicMode, SessionBackend, SessionCommand, WorkMode,
    };
    use rtt_tui::{prepare_tui_session_with_deps, TuiSessionDeps};

    let data_dir = unique_temp_dir("mu7_mic_off");
    let sessions_dir = data_dir.join("sessions");
    fs::write(
        data_dir.join("tui.json"),
        serde_json::json!({ "sessions_dir": sessions_dir }).to_string(),
    )
    .expect("write tui.json");

    let base_ts = Timestamp::from_millis(1_795_521_600_000);
    let clock: Arc<dyn rtt_core::Clock> = Arc::new(ManualClock::new(base_ts));
    let sys_recorder = FakeRecorder::new();
    let mic_recorder = FakeRecorder::new();
    let meter = Arc::new(CountingActivityMeter::new(None));
    let meter_for_factory = Arc::clone(&meter);

    let mut prepared = prepare_tui_session_with_deps(
        &data_dir,
        Some(WorkMode::Translate),
        None, // no --mic override; default_mic is Off
        None,
        TuiSessionDeps {
            recorder: Box::new(sys_recorder.clone()),
            mic_recorder: Some(Box::new(mic_recorder.clone())),
            player: Box::new(FakePlayer::new()),
            make_meter: Some(Box::new(move |_params, _clock| meter_for_factory)),
            clock: Arc::clone(&clock),
        },
    );

    assert_eq!(prepared.controller.mic_mode(), MicMode::Off);
    assert!(!prepared.gate.mic_captions());
    assert!(!prepared.gate.mic_switch().desired());
    assert_eq!(prepared.gate.mic_captions_state(), MicCaptionsState::Off);
    assert_eq!(
        meter.start_count(),
        0,
        "RT-1: meter must never start when mic is Off"
    );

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
                text: "Hello without microphone.".to_string(),
                phase: Phase::Closed,
                at: base_ts.add_ms(5_000),
            }),
        },
    ];
    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("마이크 없이 안녕하세요.");
    let suggester = Arc::new(FakeReplySuggester::new());
    let (tui_sink, updates_rx) = TuiSink::channel();
    let records_slot = Arc::new(Mutex::new(Some(records)));
    let mic_switch = prepared.gate.mic_switch();
    let mic_setting_accesses = Arc::new(AtomicUsize::new(0));
    let accesses_ref = Arc::clone(&mic_setting_accesses);

    let (runtime, cmd_sink) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config: Config {
                partial_translation: false,
                ..Config::default()
            },
            startup_notices: prepared.config_notices,
            translator: translator.clone(),
            reply_suggester: suggester,
            note_taker: Arc::new(rtt_core::NullNoteTaker),
            notes_settings: rtt_core::SharedNotesSettings::new(Config::default().notes_settings()),
            llm_available: Arc::new(rtt_core::FixedAvailability(true)),
            clock: Arc::clone(&clock),
            utc_offset: UtcOffset::UTC,
            session_id: Some("mu7-mic-off".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
            soniox_key: Default::default(),
            soniox_native_translate: Default::default(),
        },
        Box::new(move || {
            let batch = records_slot
                .lock()
                .ok()
                .and_then(|mut g| g.take())
                .unwrap_or_default();
            Box::new(MicAwareReplaySource {
                records: batch,
                mic_switch: Arc::clone(&mic_switch),
                mic_setting_accesses: Arc::clone(&accesses_ref),
                apply_state: MicCaptionsState::On,
            })
        }),
        Arc::new(tui_sink),
        Arc::clone(&prepared.gate),
    )
    .expect("start gated runtime");

    let mut state = TuiState::new(UtcOffset::UTC);
    let _ = state.apply_session_updates(prepared.controller.snapshot());
    let _ =
        state.apply_session_updates(prepared.controller.handle(SessionCommand::ToggleRecording));

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        while let Ok(update) = updates_rx.try_recv() {
            let su = prepared.controller.on_ui_update(&update);
            state.apply_update(update);
            let _ = state.apply_session_updates(su);
        }
        if state
            .rows()
            .iter()
            .any(|r| r.translation == "마이크 없이 안녕하세요.")
        {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    let _ = prepared.controller.shutdown();
    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);

    // RT-1: zero meter starts and zero activity queries.
    assert_eq!(meter.start_count(), 0);
    assert_eq!(meter.activity_queries(), 0);
    // CAP-5: zero Live Captions microphone setting reads/writes.
    assert_eq!(mic_setting_accesses.load(Ordering::SeqCst), 0);
    assert!(!prepared.gate.mic_switch().desired());
    // Mic recorder never started even during recording.
    assert_eq!(sys_recorder.start_count(), 1);
    assert_eq!(mic_recorder.start_count(), 0);
    assert!(mic_recorder.started_paths().is_empty());
    // Pipeline & translation identical to pre-mic behavior.
    assert_eq!(translator.call_count(), 1);
    assert_eq!(state.rows().len(), 1);
    assert_eq!(state.rows()[0].speaker, None);

    // Persisted session.json has no "mic" key, transcript.jsonl has no "speaker" key.
    let session_dir = fs::read_dir(&sessions_dir)
        .expect("read sessions_dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.join("session.json").is_file())
        .expect("session dir");
    let session_json = fs::read_to_string(session_dir.join("session.json")).expect("session.json");
    assert!(
        !session_json.contains("\"mic\""),
        "mic-off session.json must omit mic key: {session_json}"
    );
    let transcript_jsonl =
        fs::read_to_string(session_dir.join("transcript.jsonl")).expect("transcript.jsonl");
    assert!(
        !transcript_jsonl.contains("\"speaker\""),
        "mic-off transcript.jsonl must omit speaker key: {transcript_jsonl}"
    );

    let _ = fs::remove_dir_all(&data_dir);
}

#[test]
fn mu7_initial_mic_uses_cli_override_over_tui_json_and_record_mode_starts_dual_recorders() {
    use std::sync::Mutex;

    use rtt_session::testing::{FakePlayer, FakeRecorder};
    use rtt_session_core::{EngineGate, MicMode, SessionBackend, SessionCommand, WorkMode};
    use rtt_tui::{prepare_tui_session_with_deps, TuiSessionDeps};

    let data_dir = unique_temp_dir("mu7_initial_mic");
    let sessions_dir = data_dir.join("sessions");
    fs::write(
        data_dir.join("tui.json"),
        serde_json::json!({
            "sessions_dir": sessions_dir,
            "default_mic": "transcribe",
            "speaker": { "min_voiced_ms": 420 }
        })
        .to_string(),
    )
    .expect("write tui.json");

    let base_ts = Timestamp::from_millis(1_795_521_600_000);
    let shared_clock: Arc<dyn rtt_core::Clock> = Arc::new(ManualClock::new(base_ts));

    // Case A: mic_override = None -> uses tui.json default_mic ("transcribe"), passes tui.json
    // SpeakerParams and the exact same Clock Arc into the meter factory.
    let seen_params = Arc::new(Mutex::new(None));
    let seen_params_ref = Arc::clone(&seen_params);
    let clock_same_ptr = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let clock_same_ref = Arc::clone(&clock_same_ptr);
    let expected_clock = Arc::clone(&shared_clock);
    let meter_a = Arc::new(CountingActivityMeter::new(None));
    let meter_a_ref = Arc::clone(&meter_a);

    let mut prep_a = prepare_tui_session_with_deps(
        &data_dir,
        Some(WorkMode::Translate),
        None,
        None,
        TuiSessionDeps {
            recorder: Box::new(FakeRecorder::new()),
            mic_recorder: Some(Box::new(FakeRecorder::new())),
            player: Box::new(FakePlayer::new()),
            make_meter: Some(Box::new(move |params, meter_clock| {
                *seen_params_ref.lock().expect("lock params") = Some(params);
                clock_same_ref.store(
                    Arc::ptr_eq(&meter_clock, &expected_clock),
                    std::sync::atomic::Ordering::SeqCst,
                );
                meter_a_ref
            })),
            clock: Arc::clone(&shared_clock),
        },
    );
    assert_eq!(prep_a.controller.mic_mode(), MicMode::Transcribe);
    assert!(prep_a.gate.mic_captions());
    assert!(prep_a.gate.mic_switch().desired());
    assert_eq!(meter_a.start_count(), 1);
    assert_eq!(
        seen_params
            .lock()
            .expect("lock")
            .expect("params recorded")
            .min_voiced_ms,
        420
    );
    assert!(
        clock_same_ptr.load(std::sync::atomic::Ordering::SeqCst),
        "MU-7: activity meter must receive the exact shared Clock instance"
    );
    let _ = prep_a.controller.shutdown();

    // Case B: mic_override = Some(MicMode::Record) beats tui.json's default_mic ("transcribe"),
    // starts BOTH system and mic recorders on ToggleRecording, and keeps meter start count == 0.
    let sys_rec = FakeRecorder::new();
    let mic_rec = FakeRecorder::new();
    let meter_b = Arc::new(CountingActivityMeter::new(None));
    let meter_b_ref = Arc::clone(&meter_b);

    let mut prep_b = prepare_tui_session_with_deps(
        &data_dir,
        Some(WorkMode::Translate),
        Some(MicMode::Record),
        None,
        TuiSessionDeps {
            recorder: Box::new(sys_rec.clone()),
            mic_recorder: Some(Box::new(mic_rec.clone())),
            player: Box::new(FakePlayer::new()),
            make_meter: Some(Box::new(move |_params, _clock| meter_b_ref)),
            clock: Arc::clone(&shared_clock),
        },
    );

    assert_eq!(prep_b.controller.mic_mode(), MicMode::Record);
    assert!(!prep_b.gate.mic_captions());
    assert!(!prep_b.gate.mic_switch().desired());
    assert_eq!(meter_b.start_count(), 0);

    let _ = prep_b.controller.handle(SessionCommand::ToggleRecording);
    assert_eq!(sys_rec.start_count(), 1);
    assert_eq!(mic_rec.start_count(), 1);
    assert_eq!(meter_b.start_count(), 0);

    let _ = prep_b.controller.shutdown();

    let session_dir = fs::read_dir(&sessions_dir)
        .expect("read sessions_dir")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .find(|p| p.join("session.json").is_file())
        .expect("session dir");
    let session_json = fs::read_to_string(session_dir.join("session.json")).expect("session.json");
    assert!(
        session_json.contains("\"mic\""),
        "Record mode must persist mic track in session.json: {session_json}"
    );

    let _ = fs::remove_dir_all(&data_dir);
}

#[test]
fn mu7_transcribe_mode_starts_meter_attributes_speakers_and_renders_dialogue() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    use rtt_core::Speaker;
    use rtt_session::testing::{FakePlayer, FakeRecorder};
    use rtt_session_core::{EngineGate, MicCaptionsState, MicMode, SessionBackend, WorkMode};
    use rtt_tui::{prepare_tui_session_with_deps, TuiSessionDeps};

    let data_dir = unique_temp_dir("mu7_transcribe");
    let sessions_dir = data_dir.join("sessions");
    fs::write(
        data_dir.join("tui.json"),
        serde_json::json!({ "sessions_dir": sessions_dir }).to_string(),
    )
    .expect("write tui.json");

    let base_ts = Timestamp::from_millis(1_795_521_600_000);
    let clock: Arc<dyn rtt_core::Clock> = Arc::new(ManualClock::new(base_ts));
    // Window before base_ts + 7_000 -> SystemOutput voiced (Them); at/after -> Microphone voiced (Me).
    let meter = Arc::new(CountingActivityMeter::new(Some(base_ts.add_ms(7_000))));
    let meter_ref = Arc::clone(&meter);

    let mut prepared = prepare_tui_session_with_deps(
        &data_dir,
        Some(WorkMode::Translate),
        Some(MicMode::Transcribe),
        None,
        TuiSessionDeps {
            recorder: Box::new(FakeRecorder::new()),
            mic_recorder: Some(Box::new(FakeRecorder::new())),
            player: Box::new(FakePlayer::new()),
            make_meter: Some(Box::new(move |_params, _clock| meter_ref)),
            clock: Arc::clone(&clock),
        },
    );

    assert_eq!(prepared.controller.mic_mode(), MicMode::Transcribe);
    assert!(prepared.gate.mic_captions());
    assert!(prepared.gate.mic_switch().desired());
    assert!(meter.start_count() >= 1);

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
                text: "Can you share the schedule?".to_string(),
                phase: Phase::Closed,
                at: base_ts.add_ms(5_000),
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
                text: "Sure, sending it right now.".to_string(),
                phase: Phase::Closed,
                at: base_ts.add_ms(10_000),
            }),
        },
    ];

    let translator = Arc::new(FakeTranslator::new());
    translator.push_ok("일정을 공유해 주실 수 있나요?");
    let suggester = Arc::new(FakeReplySuggester::new());
    let (tui_sink, updates_rx) = TuiSink::channel();
    let records_slot = Arc::new(Mutex::new(Some(records)));
    let mic_switch = prepared.gate.mic_switch();
    let mic_setting_accesses = Arc::new(AtomicUsize::new(0));
    let accesses_ref = Arc::clone(&mic_setting_accesses);

    let (runtime, cmd_sink) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config: Config {
                partial_translation: false,
                ..Config::default()
            },
            startup_notices: prepared.config_notices,
            translator: translator.clone(),
            reply_suggester: suggester,
            note_taker: Arc::new(rtt_core::NullNoteTaker),
            notes_settings: rtt_core::SharedNotesSettings::new(Config::default().notes_settings()),
            llm_available: Arc::new(rtt_core::FixedAvailability(true)),
            clock: Arc::clone(&clock),
            utc_offset: UtcOffset::UTC,
            session_id: Some("mu7-transcribe".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
            soniox_key: Default::default(),
            soniox_native_translate: Default::default(),
        },
        Box::new(move || {
            let batch = records_slot
                .lock()
                .ok()
                .and_then(|mut g| g.take())
                .unwrap_or_default();
            Box::new(MicAwareReplaySource {
                records: batch,
                mic_switch: Arc::clone(&mic_switch),
                mic_setting_accesses: Arc::clone(&accesses_ref),
                apply_state: MicCaptionsState::On,
            })
        }),
        Arc::new(tui_sink),
        Arc::clone(&prepared.gate),
    )
    .expect("start gated runtime");

    let mut state = TuiState::new(UtcOffset::UTC);
    let _ = state.apply_session_updates(prepared.controller.snapshot());

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        while let Ok(update) = updates_rx.try_recv() {
            let su = prepared.controller.on_ui_update(&update);
            state.apply_update(update);
            let _ = state.apply_session_updates(su);
        }
        let tick_updates = prepared.controller.tick();
        let _ = state.apply_session_updates(tick_updates);

        let ready = state.rows().len() >= 2
            && state.rows()[0].translation == "일정을 공유해 주실 수 있나요?"
            && state.mic_captions_state() == &MicCaptionsState::On;
        if ready {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(mic_setting_accesses.load(Ordering::SeqCst), 1);
    assert_eq!(state.mic_mode(), MicMode::Transcribe);
    assert_eq!(state.mic_captions_state(), &MicCaptionsState::On);
    assert_eq!(state.rows().len(), 2);
    assert_eq!(state.rows()[0].speaker, Some(Speaker::Them));
    assert_eq!(state.rows()[0].translation, "일정을 공유해 주실 수 있나요?");
    assert_eq!(state.rows()[1].speaker, Some(Speaker::Me));
    assert!(
        state.rows()[1].translation.is_empty(),
        "SP-6: Me line must not be translated when translate_me=false"
    );
    assert_eq!(
        translator.call_count(),
        1,
        "SP-6: only Them line should invoke translator"
    );

    let screen = render_text(&mut state, 80, 24);
    assert!(
        screen.contains("Mic transcribe"),
        "status bar must display mic transcribe indicator:\n{screen}"
    );
    let me_line = screen
        .lines()
        .find(|line| line.contains("Sure, sending it right now."))
        .expect("Me sentence rendered on screen");
    assert!(
        me_line.starts_with("│          "),
        "Me sentence must be right-aligned inside the frame:\n{me_line}"
    );

    let _ = prepared.controller.shutdown();
    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
    assert!(
        meter.stop_count() >= 1,
        "shutdown must stop the activity meter"
    );
    assert!(!prepared.gate.mic_switch().desired());

    let _ = fs::remove_dir_all(&data_dir);
}

#[test]
fn mu7_cap1_unavailable_surfaces_mic_captions_failed_without_hiding() {
    use std::sync::atomic::AtomicUsize;

    use rtt_session::testing::{FakePlayer, FakeRecorder};
    use rtt_session_core::{MicCaptionsState, MicMode, SessionBackend, WorkMode};
    use rtt_tui::{prepare_tui_session_with_deps, TuiSessionDeps};

    let data_dir = unique_temp_dir("mu7_cap1_failed");
    let sessions_dir = data_dir.join("sessions");
    fs::write(
        data_dir.join("tui.json"),
        serde_json::json!({ "sessions_dir": sessions_dir }).to_string(),
    )
    .expect("write tui.json");

    let base_ts = Timestamp::from_millis(1_795_521_600_000);
    let clock: Arc<dyn rtt_core::Clock> = Arc::new(ManualClock::new(base_ts));
    let meter = Arc::new(CountingActivityMeter::new(None));
    let meter_ref = Arc::clone(&meter);

    let mut prepared = prepare_tui_session_with_deps(
        &data_dir,
        Some(WorkMode::Translate),
        Some(MicMode::Transcribe),
        None,
        TuiSessionDeps {
            recorder: Box::new(FakeRecorder::new()),
            mic_recorder: Some(Box::new(FakeRecorder::new())),
            player: Box::new(FakePlayer::new()),
            make_meter: Some(Box::new(move |_params, _clock| meter_ref)),
            clock: Arc::clone(&clock),
        },
    );

    let mic_switch = prepared.gate.mic_switch();
    let accesses = Arc::new(AtomicUsize::new(0));
    let accesses_ref = Arc::clone(&accesses);
    let (tui_sink, updates_rx) = TuiSink::channel();

    let (runtime, cmd_sink) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config: Config::default(),
            startup_notices: prepared.config_notices,
            translator: Arc::new(FakeTranslator::new()),
            reply_suggester: Arc::new(FakeReplySuggester::new()),
            note_taker: Arc::new(rtt_core::NullNoteTaker),
            notes_settings: rtt_core::SharedNotesSettings::new(Config::default().notes_settings()),
            llm_available: Arc::new(rtt_core::FixedAvailability(false)),
            clock: Arc::clone(&clock),
            utc_offset: UtcOffset::UTC,
            session_id: Some("mu7-cap1-failed".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
            soniox_key: Default::default(),
            soniox_native_translate: Default::default(),
        },
        Box::new(move || {
            Box::new(MicAwareReplaySource {
                records: vec![ReplayRecord {
                    t_ms: 0,
                    event: CaptionEvent::Status(SourceStatus::Ready),
                }],
                mic_switch: Arc::clone(&mic_switch),
                mic_setting_accesses: Arc::clone(&accesses_ref),
                apply_state: MicCaptionsState::Failed(
                    "Could not control Live Captions microphone option".to_string(),
                ),
            })
        }),
        Arc::new(tui_sink),
        Arc::clone(&prepared.gate),
    )
    .expect("start gated runtime");

    let mut state = TuiState::new(UtcOffset::UTC);
    let _ = state.apply_session_updates(prepared.controller.snapshot());

    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        while let Ok(update) = updates_rx.try_recv() {
            let su = prepared.controller.on_ui_update(&update);
            state.apply_update(update);
            let _ = state.apply_session_updates(su);
        }
        let _ = state.apply_session_updates(prepared.controller.tick());
        if matches!(state.mic_captions_state(), MicCaptionsState::Failed(_)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }

    assert_eq!(state.mic_mode(), MicMode::Transcribe);
    assert!(
        matches!(state.mic_captions_state(), MicCaptionsState::Failed(_)),
        "CAP-1 failure must propagate to TuiState without hiding: {:?}",
        state.mic_captions_state()
    );
    let screen = render_text(&mut state, 80, 24);
    assert!(
        screen.contains("Mic transcribe failed"),
        "status bar must display 'Mic transcribe failed' when CAP-1 returns Unavailable:\n{screen}"
    );

    let _ = prepared.controller.shutdown();
    cmd_sink(UiCommand::Quit);
    drop(cmd_sink);
    let report = runtime.shutdown();
    assert_eq!(report.captions, ThreadExit::Completed);
    assert!(meter.stop_count() >= 1);

    let _ = fs::remove_dir_all(&data_dir);
}

#[test]
fn a1_start_gated_loads_zero_history_while_start_loads_existing_history() {
    use rtt_core::UiUpdate;
    use rtt_runtime::SharedEngineGate;
    use rtt_session_core::WorkMode;

    let seed_history = |dir: &std::path::Path| -> (PathBuf, PathBuf) {
        let history_dir = dir.join("history");
        fs::create_dir_all(&history_dir).expect("create history dir");
        let old_file = history_dir.join("2020-01-01.jsonl");
        let recent_file = history_dir.join("2026-11-26.jsonl");
        fs::write(
            &old_file,
            "{\"id\":1,\"session\":\"old\",\"at\":\"2020-01-01T00:00:00.000Z\",\"source\":\"Old\",\"translation\":\"옛날\",\"model\":\"m\"}\n",
        )
        .expect("write old history");
        fs::write(
            &recent_file,
            concat!(
                "{\"id\":1,\"session\":\"s1\",\"at\":\"2026-11-26T00:00:01.000Z\",\"source\":\"One.\",\"translation\":\"하나.\",\"model\":\"m\"}\n",
                "{\"id\":2,\"session\":\"s1\",\"at\":\"2026-11-26T00:00:02.000Z\",\"source\":\"Two.\",\"translation\":\"둘.\",\"model\":\"m\"}\n",
                "{\"id\":3,\"session\":\"s1\",\"at\":\"2026-11-26T00:00:03.000Z\",\"source\":\"Three.\",\"translation\":\"셋.\",\"model\":\"m\"}\n",
            ),
        )
        .expect("write recent history");
        (old_file, recent_file)
    };

    let now = Timestamp::from_millis(1_795_662_000_000); // 2026-11-26 UTC

    // 1. TUI path (`AssembledRuntime::start_gated`): history_load_limit = 0 -> HistoryLoaded([]),
    //    old history file still pruned, recent history file untouched.
    let tui_dir = unique_temp_dir("a1_tui_gated");
    let (tui_old, tui_recent) = seed_history(&tui_dir);
    let (tui_sink, tui_rx) = TuiSink::channel();
    let gate = Arc::new(SharedEngineGate::from_mode(WorkMode::RecordOnly));

    let (tui_rt, tui_cmd) = AssembledRuntime::start_gated(
        AssemblyConfig {
            data_dir: tui_dir.clone(),
            config: Config {
                history_enabled: true,
                history_retention_days: 7,
                ..Config::default()
            },
            startup_notices: Vec::new(),
            translator: Arc::new(FakeTranslator::new()),
            reply_suggester: Arc::new(FakeReplySuggester::new()),
            note_taker: Arc::new(rtt_core::NullNoteTaker),
            notes_settings: rtt_core::SharedNotesSettings::new(Config::default().notes_settings()),
            llm_available: Arc::new(rtt_core::FixedAvailability(true)),
            clock: Arc::new(ManualClock::new(now)),
            utc_offset: UtcOffset::UTC,
            session_id: Some("a1-tui".to_string()),
            glossary: Vec::new(),
            vault_context: None,
            speaker_embedder: None,
            speaker_profiles: None,
            soniox_key: Default::default(),
            soniox_native_translate: Default::default(),
        },
        Box::new(|| Box::new(ReplaySource::new(Vec::new(), ReplayMode::Immediate))),
        Arc::new(tui_sink),
        gate,
    )
    .expect("start_gated");

    let mut tui_loaded = None;
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline && tui_loaded.is_none() {
        while let Ok(u) = tui_rx.try_recv() {
            if let UiUpdate::HistoryLoaded(entries) = u {
                tui_loaded = Some(entries);
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    tui_cmd(UiCommand::Quit);
    drop(tui_cmd);
    let _ = tui_rt.shutdown();

    let tui_entries = tui_loaded.expect("start_gated must emit HistoryLoaded");
    assert!(
        tui_entries.is_empty(),
        "A-1: TUI start_gated must load 0 history entries, got {}",
        tui_entries.len()
    );
    assert!(
        !tui_old.exists(),
        "A-1: start_gated must still prune expired history files"
    );
    assert!(tui_recent.exists());
    let _ = fs::remove_dir_all(&tui_dir);
}

#[test]
fn lang_t7_cli_to_and_from_exit_codes_and_to_does_not_write_tui_json() {
    use rtt_core::{CaptionLocale, Lang};
    use rtt_session::testing::{FakePlayer, FakeRecorder};
    use rtt_session_core::{EngineGate, SessionBackend, SessionUpdate, WorkMode};
    use rtt_tui::{prepare_tui_session_with_overrides, TuiSessionDeps, TuiSessionOverrides};

    let bin = env!("CARGO_BIN_EXE_rtt");

    // 1. Invalid --to exits with code 1 and prints one-line error listing allowed values.
    let bad_to = Command::new(bin)
        .args(["--to", "zz"])
        .output()
        .expect("spawn rtt with invalid --to");
    assert_eq!(bad_to.status.code(), Some(1));
    let stderr_to = String::from_utf8_lossy(&bad_to.stderr);
    assert!(
        stderr_to.lines().count() == 1
            && stderr_to.contains("--to")
            && stderr_to.contains("ko")
            && stderr_to.contains("zh-Hans"),
        "expected one-line --to error listing allowed values, got: {stderr_to:?}"
    );

    // 2. Invalid --from exits with code 1 and prints one-line error listing allowed tags.
    let bad_from = Command::new(bin)
        .args(["--from", "zz-ZZ"])
        .output()
        .expect("spawn rtt with invalid --from");
    assert_eq!(bad_from.status.code(), Some(1));
    let stderr_from = String::from_utf8_lossy(&bad_from.stderr);
    assert!(
        stderr_from.lines().count() == 1
            && stderr_from.contains("--from")
            && stderr_from.contains("en-US")
            && stderr_from.contains("ko-KR"),
        "expected one-line --from error listing allowed tags, got: {stderr_from:?}"
    );

    // 3. --to applies for this run only and does NOT modify tui.json on disk (T-7).
    let data_dir = unique_temp_dir("lang_t7_cli_to");
    let tui_json_path = data_dir.join("tui.json");
    let initial_json = serde_json::json!({
        "sessions_dir": data_dir.join("sessions"),
        "target_language": "ko"
    })
    .to_string();
    fs::write(&tui_json_path, &initial_json).expect("write tui.json");

    let clock = Arc::new(ManualClock::new(Timestamp::from_millis(1_795_662_000_000)));
    let prepared = prepare_tui_session_with_overrides(
        &data_dir,
        TuiSessionOverrides {
            mode: Some(WorkMode::Translate),
            mic: None,
            to: Some(Lang::Ja),
            from: Some(CaptionLocale::EnUs),
            play_file: None,
        },
        TuiSessionDeps {
            recorder: Box::new(FakeRecorder::new()),
            mic_recorder: None,
            player: Box::new(FakePlayer::new()),
            make_meter: None,
            clock,
        },
    );

    assert_eq!(prepared.gate.target_language(), Lang::Ja);
    assert_eq!(
        prepared.gate.locale_switch().desired(),
        Some(CaptionLocale::EnUs),
        "--from must dispatch SetCaptionLocale to the engine gate on startup"
    );
    assert!(
        prepared
            .initial_session_updates
            .iter()
            .any(|u| matches!(u, SessionUpdate::Languages(_))),
        "--from must produce an initial Languages update"
    );
    assert!(prepared.controller.snapshot().iter().any(|u| matches!(
        u,
        SessionUpdate::Languages(ls) if ls.target == Lang::Ja
    )));

    let after_json = fs::read_to_string(&tui_json_path).expect("read tui.json after startup");
    assert_eq!(
        after_json, initial_json,
        "--to must never overwrite tui.json"
    );

    let _ = fs::remove_dir_all(&data_dir);
}

#[test]
fn b2_version_flag_prints_version_and_exits_zero_without_tty() {
    let bin = env!("CARGO_BIN_EXE_rtt");
    let output = Command::new(bin)
        .arg("--version")
        .output()
        .expect("spawn rtt --version");
    assert_eq!(output.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert_eq!(stdout.trim(), format!("rtt {}", rtt_runtime::APP_VERSION));
    assert_eq!(stdout.lines().count(), 1);
    assert!(
        output.stderr.is_empty(),
        "expected empty stderr, got: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn h6_help_flags_print_help_text_and_exit_zero_without_tty() {
    let bin = env!("CARGO_BIN_EXE_rtt");
    let expected = rtt_tui::cli::help_text();

    for flag in ["--help", "-h"] {
        let output = Command::new(bin)
            .arg(flag)
            .output()
            .unwrap_or_else(|e| panic!("spawn rtt {flag}: {e}"));
        assert_eq!(
            output.status.code(),
            Some(0),
            "expected exit 0 for {flag}, stderr={}",
            String::from_utf8_lossy(&output.stderr)
        );
        let stdout = String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n");
        assert_eq!(stdout, expected, "stdout mismatch for {flag}");
        assert!(
            output.stderr.is_empty(),
            "expected empty stderr for {flag}, got: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

fn run_usage(data_dir: &std::path::Path, args: &[&str]) -> (Option<i32>, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_rtt"))
        .arg("usage")
        .args(args)
        .env("RTT_DATA_DIR", data_dir)
        .output()
        .expect("spawn rtt usage");
    (
        output.status.code(),
        String::from_utf8_lossy(&output.stdout).into_owned(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    )
}

#[test]
fn usage_prints_totals_and_skipped_entries_without_tty() {
    let data_dir = unique_temp_dir("usage_ok");
    let (code, stdout, stderr) = run_usage(&data_dir, &[]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert!(stdout.starts_with("RTT Usage (local estimate)\n"));
    assert!(stdout.ends_with("\nNo usage recorded yet.\n"));
    assert_eq!(fs::read_dir(&data_dir).unwrap().count(), 0);

    // `config.json` is never read, so a broken one does not matter.
    fs::write(data_dir.join("config.json"), "{broken").unwrap();
    let usage_json = r#"{"2020-01-02": 1.5, "2020-01-03": 0.75, "9999-12-31": 9.0}"#;
    fs::write(data_dir.join("usage.json"), usage_json).unwrap();
    let (code, stdout, stderr) = run_usage(&data_dir, &[]);
    assert_eq!(code, Some(0));
    assert_eq!(
        stderr,
        "Warning: Skipped 1 future date entries in usage.json.\n"
    );
    assert!(stdout.contains("  All time (2 days)       $2.2500\n"));
    assert!(stdout.ends_with(
        "  2020-01-02              $1.5000  ################\n  \
         2020-01-03              $0.7500  ########\n"
    ));
    assert!(stdout.lines().all(|line| line.len() <= 80));
    let _ = fs::remove_dir_all(&data_dir);
}

#[test]
fn usage_fails_with_the_file_path_when_usage_json_is_broken() {
    let data_dir = unique_temp_dir("usage_broken");
    for broken in ["", "{\"2020-01-02\": 1.5"] {
        fs::write(data_dir.join("usage.json"), broken).unwrap();
        let (code, stdout, stderr) = run_usage(&data_dir, &[]);
        assert_eq!(code, Some(1), "{broken:?}");
        assert_eq!(stdout, "");
        assert!(stderr.contains("usage.json"), "{broken:?}: {stderr}");
    }

    // Help needs no usage file.
    let (code, stdout, stderr) = run_usage(&data_dir, &["--help"]);
    assert_eq!((code, stderr.as_str()), (Some(0), ""));
    assert_eq!(stdout, rtt_tui::usage_help_text());
    let _ = fs::remove_dir_all(&data_dir);
}
