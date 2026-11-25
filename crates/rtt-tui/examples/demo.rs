#![forbid(unsafe_code)]

//! Offline interactive demo for `rtt-tui` (docs/tui-plan.md 3.8).
//!
//! Runs without Live Captions, network access, or data directory writes.
//! Uses synthetic sentences that open, receive partial translations, close, include one
//! translation failure, and respond to `r` with three synthetic reply suggestions.

use std::process::ExitCode;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rtt_core::{
    EntryState, LogEntry, ReplyOutput, ReplyPair, ReplySet, ReplyState, SentenceId, SourceStatus,
    StatsSnapshot, StopToken, Timestamp, UiCommand, UiSink, UiUpdate, Usage,
};
use rtt_tui::{
    is_stdout_terminal, parse_theme_from_args, resolve_theme, run_tui_loop_with_backend,
    FakeSessionBackend, TuiOptions, TuiSink,
};

struct ScriptStep {
    source_partial: &'static str,
    ko_partial: &'static str,
    source_final: &'static str,
    ko_final: Option<&'static str>,
}

const SYNTHETIC_SCRIPT: &[ScriptStep] = &[
    ScriptStep {
        source_partial: "Are we still testing the new terminal",
        ko_partial: "새 터미널 화면을 아직 테스트하는",
        source_final: "Are we still testing the new terminal interface today?",
        ko_final: Some("오늘 새 터미널 화면을 계속 테스트할 예정이야?"),
    },
    ScriptStep {
        source_partial: "Yes, the text wrapping handles Korean and",
        ko_partial: "응, 줄바꿈이 한글이랑 영어를",
        source_final: "Yes, the text wrapping handles Korean and English smoothly.",
        ko_final: Some("응, 줄바꿈이 한글이랑 영어를 자연스럽게 처리해."),
    },
    ScriptStep {
        source_partial: "This line simulates a temporary translation",
        ko_partial: "이 줄은 일시적인 번역 오류를",
        source_final: "This line simulates a temporary translation failure.",
        ko_final: None,
    },
    ScriptStep {
        source_partial: "Good thing the next sentence recovers right",
        ko_partial: "다행히 다음 문장은 바로 다시",
        source_final: "Good thing the next sentence recovers right away.",
        ko_final: Some("다행히 다음 문장은 바로 정상으로 돌아오네."),
    },
    ScriptStep {
        source_partial: "Press r anytime if you want three quick",
        ko_partial: "빠른 답변 세 개가 필요하면 언제든 r을",
        source_final: "Press r anytime if you want three quick reply ideas.",
        ko_final: Some("빠른 답변 세 개가 필요하면 언제든 r을 눌러 봐."),
    },
];

fn initial_entries(base_ms: i64) -> Vec<LogEntry> {
    vec![
        LogEntry {
            id: SentenceId(1),
            at: Timestamp::from_millis(base_ms),
            source: "Good afternoon, thanks for joining the demo.".to_string(),
            translation: Some("안녕하세요, 시연에 참여해 주셔서 감사합니다.".to_string()),
            state: EntryState::Done,
            speaker: None,
        },
        LogEntry {
            id: SentenceId(2),
            at: Timestamp::from_millis(base_ms + 2_000),
            source: "Everything here runs locally with synthetic captions.".to_string(),
            translation: Some(
                "여기 표시되는 내용은 모두 합성 자막으로 로컬에서 동작합니다.".to_string(),
            ),
            state: EntryState::Done,
            speaker: None,
        },
        LogEntry {
            id: SentenceId(3),
            at: Timestamp::from_millis(base_ms + 4_000),
            source: "No network calls or Live Captions windows are used.".to_string(),
            translation: Some("네트워크 호출이나 라이브 캡션 창은 사용하지 않습니다.".to_string()),
            state: EntryState::Done,
            speaker: None,
        },
    ]
}

fn synthetic_replies() -> ReplyOutput {
    ReplyOutput {
        raw: "raw".to_string(),
        parsed: Some(ReplySet {
            target_en: "Press r anytime if you want three quick reply ideas.".to_string(),
            target_ko: "빠른 답변 세 개가 필요하면 언제든 r을 눌러 봐.".to_string(),
            replies: vec![
                ReplyPair {
                    en: "Looks clean and easy to read in the terminal.".to_string(),
                    ko: "터미널에서 깔끔하고 읽기 편하네.".to_string(),
                },
                ReplyPair {
                    en: "Nice, I will test copying a reply with the number keys.".to_string(),
                    ko: "좋아, 숫자 키로 답변 복사하는 것도 확인해 볼게.".to_string(),
                },
                ReplyPair {
                    en: "Let us check the scroll behavior while new lines come in.".to_string(),
                    ko: "새 줄이 들어오는 동안 스크롤 동작도 확인해 보자.".to_string(),
                },
            ],
        }),
        usage: Usage {
            model: "synthetic-demo".to_string(),
            input_tokens: 180,
            cached_input_tokens: 0,
            output_tokens: 95,
        },
    }
}

fn parse_exit_after_ms() -> Option<u64> {
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        if arg == "--exit-after-ms" {
            return it.next().and_then(|v| v.parse::<u64>().ok());
        }
    }
    None
}

fn sleep_interruptible(stop: &StopToken, total_ms: u64) -> bool {
    let mut elapsed = 0u64;
    while elapsed < total_ms {
        if stop.is_stopped() {
            return false;
        }
        let step = (total_ms - elapsed).min(50);
        thread::sleep(Duration::from_millis(step));
        elapsed = elapsed.saturating_add(step);
    }
    !stop.is_stopped()
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let theme_choice = match parse_theme_from_args(&args, true) {
        Ok(choice) => choice,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::FAILURE;
        }
    };

    if !is_stdout_terminal() {
        eprintln!("표준 출력이 터미널이 아닙니다. 터미널에서 실행해 주세요.");
        return ExitCode::FAILURE;
    }

    let resolution = resolve_theme(theme_choice);
    resolution.log_info();

    let exit_after_ms = parse_exit_after_ms();
    let stop = StopToken::new();
    let (sink, updates_rx) = TuiSink::channel();
    let (cmd_tx, cmd_rx) = mpsc::channel::<UiCommand>();

    // Optional timed exit thread for automated console benchmarks.
    let timer_handle = exit_after_ms.map(|ms| {
        let timer_stop = stop.clone();
        thread::spawn(move || {
            if sleep_interruptible(&timer_stop, ms) {
                timer_stop.stop();
            }
        })
    });

    // Reply responder thread: responds to `r` with Generating -> 3 synthetic replies.
    let reply_sink = sink.clone();
    let reply_stop = stop.clone();
    let reply_handle = thread::spawn(move || {
        while !reply_stop.is_stopped() {
            match cmd_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(UiCommand::RequestReply) => {
                    reply_sink.send(UiUpdate::Reply(ReplyState::Generating {
                        text: String::new(),
                    }));
                    if !sleep_interruptible(&reply_stop, 350) {
                        break;
                    }
                    reply_sink.send(UiUpdate::Reply(ReplyState::Done(synthetic_replies())));
                }
                Ok(UiCommand::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    reply_stop.stop();
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    });

    // Synthetic caption feeder thread.
    let feed_sink = sink.clone();
    let feed_stop = stop.clone();
    let feed_handle = thread::spawn(move || {
        let base_ms = Timestamp::now_utc().as_millis();
        feed_sink.send(UiUpdate::Source(SourceStatus::Ready));
        feed_sink.send(UiUpdate::HistoryLoaded(initial_entries(base_ms)));

        let mut stats = StatsSnapshot {
            session_usd: 0.004,
            today_usd: 0.03,
            hourly_usd: 0.18,
            unpriced_model_seen: false,
            translate_calls: 3,
            input_tokens: 420,
            output_tokens: 160,
            errors: 0,
            partial_translation_on: true,
        };
        feed_sink.send(UiUpdate::Stats(stats.clone()));

        let mut next_id = 4u64;
        let mut step_idx = 0usize;

        while !feed_stop.is_stopped() {
            let step = &SYNTHETIC_SCRIPT[step_idx % SYNTHETIC_SCRIPT.len()];
            let id = SentenceId(next_id);
            let ts = Timestamp::now_utc();

            // 1. Open (no translation yet)
            feed_sink.send(UiUpdate::EntryUpsert(LogEntry {
                id,
                at: ts,
                source: step.source_partial.to_string(),
                translation: None,
                state: EntryState::Open,
                speaker: None,
            }));
            if !sleep_interruptible(&feed_stop, 800) {
                break;
            }

            // 2. Translating (partial translation)
            feed_sink.send(UiUpdate::EntryUpsert(LogEntry {
                id,
                at: ts,
                source: step.source_partial.to_string(),
                translation: Some(step.ko_partial.to_string()),
                state: EntryState::Translating,
                speaker: None,
            }));
            if !sleep_interruptible(&feed_stop, 900) {
                break;
            }

            // 3. Closed (Done or Failed)
            let (final_state, final_ko) = match step.ko_final {
                Some(ko) => {
                    stats.translate_calls = stats.translate_calls.saturating_add(1);
                    stats.today_usd += 0.001;
                    stats.session_usd += 0.001;
                    (EntryState::Done, Some(ko.to_string()))
                }
                None => {
                    stats.errors = stats.errors.saturating_add(1);
                    (EntryState::Failed, None)
                }
            };
            feed_sink.send(UiUpdate::EntryUpsert(LogEntry {
                id,
                at: ts,
                source: step.source_final.to_string(),
                translation: final_ko,
                state: final_state,
                speaker: None,
            }));
            feed_sink.send(UiUpdate::Stats(stats.clone()));

            next_id = next_id.saturating_add(1);
            step_idx = step_idx.wrapping_add(1);

            if !sleep_interruptible(&feed_stop, 1_500) {
                break;
            }
        }
    });

    let cmd_stop = stop.clone();
    let options = TuiOptions {
        hotkey: "ctrl+alt+r".to_string(),
        enable_hotkey: false,
        stop_token: Some(stop.clone()),
        theme: resolution.theme,
        sessions_dir_display: "C:\\Users\\demo\\Documents\\RTT (시연)".to_string(),
        last_open_dir: None,
        initial_session_updates: Vec::new(),
    };

    let result = run_tui_loop_with_backend(
        options,
        updates_rx,
        Box::new(move |cmd| {
            if cmd == UiCommand::Quit {
                cmd_stop.stop();
            }
            let _ = cmd_tx.send(cmd);
        }),
        Box::new(FakeSessionBackend::new_demo()),
    );

    stop.stop();
    let _ = feed_handle.join();
    let _ = reply_handle.join();
    if let Some(h) = timer_handle {
        let _ = h.join();
    }

    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("demo TUI error: {err}");
            ExitCode::FAILURE
        }
    }
}
