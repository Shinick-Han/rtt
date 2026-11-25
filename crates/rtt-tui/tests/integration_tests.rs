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
                id: SentenceId(1),
                text: "Let us grab coffee after the meeting.".to_string(),
                phase: Phase::Closed,
                at: base_ts.add_ms(10),
            }),
        },
        ReplayRecord {
            t_ms: 20,
            event: CaptionEvent::Sentence(SentenceUpdate {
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

    let (runtime, cmd_sink) = AssembledRuntime::start(
        AssemblyConfig {
            data_dir: data_dir.clone(),
            config,
            startup_notices: Vec::new(),
            translator: translator.clone(),
            reply_suggester: suggester.clone(),
            has_api_key: true,
            clock,
            utc_offset: UtcOffset::UTC,
            session_id: Some("tui-s2-6".to_string()),
        },
        Box::new(ReplaySource::new(records, ReplayMode::Immediate)),
        shared_sink,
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
                .all(|r| !r.translation.is_empty() && r.translation != "번역 실패");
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
        screen.contains("1-3 복사 · Enter 다시 · Esc 닫기"),
        "expected open reply key hints on screen:\n{screen}"
    );

    assert_eq!(translator.call_count(), 2);
    assert_eq!(suggester.call_count(), 1);

    let _ = fs::remove_dir_all(&data_dir);
}

#[test]
fn non_tty_stdout_exits_with_code_one_without_entering_tui() {
    let bin = env!("CARGO_BIN_EXE_rtt-tui");
    let output = Command::new(bin)
        .output()
        .expect("spawn rtt-tui with piped stdout");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.lines().count() == 1 && !stderr.trim().is_empty(),
        "expected one-line error on stderr, got: {stderr:?}"
    );
}

#[test]
fn invalid_theme_flag_exits_with_code_one_and_error_line() {
    let bin = env!("CARGO_BIN_EXE_rtt-tui");
    let output = Command::new(bin)
        .args(["--theme", "invalid-palette"])
        .output()
        .expect("spawn rtt-tui with invalid --theme");
    assert_eq!(output.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.lines().count() == 1 && stderr.contains("--theme"),
        "expected one-line --theme error on stderr, got: {stderr:?}"
    );
}

#[test]
fn u10_invalid_mode_and_missing_play_file_exit_with_code_one() {
    let bin = env!("CARGO_BIN_EXE_rtt-tui");

    let bad_mode = Command::new(bin)
        .args(["--mode", "unsupported"])
        .output()
        .expect("spawn rtt-tui with invalid --mode");
    assert_eq!(bad_mode.status.code(), Some(1));
    let stderr_mode = String::from_utf8_lossy(&bad_mode.stderr);
    assert!(
        stderr_mode.lines().count() == 1 && stderr_mode.contains("--mode"),
        "expected one-line --mode error on stderr, got: {stderr_mode:?}"
    );

    let missing_play = Command::new(bin)
        .args(["play"])
        .output()
        .expect("spawn rtt-tui with missing play arg");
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
            has_api_key: true,
            clock,
            utc_offset: UtcOffset::UTC,
            session_id: Some("s4-record-only".to_string()),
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
            has_api_key: true,
            clock: clock.clone(),
            utc_offset: UtcOffset::UTC,
            session_id: Some("s4-transcribe".to_string()),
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
            has_api_key: false,
            clock: Arc::new(SystemClock),
            utc_offset: UtcOffset::UTC,
            session_id: Some("s4-bench-record".to_string()),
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
