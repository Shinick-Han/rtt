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
