//! Demo executable exercising every `UiUpdate` and UI state defined in section 6.5 (T3.8).

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use rtt_core::{
    EntryState, LogEntry, ReplyOutput, ReplyPair, ReplySet, ReplyState, SentenceId, SourceStatus,
    StatsSnapshot, Timestamp, UiCommand, UiSink, UiUpdate, Usage,
};
use rtt_ui::{create_ui, request_quit, SlintUiSink, UiOptions};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scene {
    Cycle,
    Idle,
    Streaming,
    Done,
    Raw,
    Failed,
    Banners,
    Stress,
}

struct DemoArgs {
    scene: Scene,
    exit_after_ms: Option<u64>,
    window_state_path: Option<PathBuf>,
    hotkey: String,
    enable_hotkey: bool,
    log_file: Option<PathBuf>,
}

impl DemoArgs {
    fn parse() -> Self {
        let mut args = Self {
            scene: Scene::Cycle,
            exit_after_ms: None,
            window_state_path: None,
            hotkey: "ctrl+alt+r".to_string(),
            enable_hotkey: true,
            log_file: None,
        };

        let mut it = std::env::args().skip(1);
        while let Some(flag) = it.next() {
            match flag.as_str() {
                "--scene" => {
                    if let Some(val) = it.next() {
                        args.scene = match val.as_str() {
                            "idle" => Scene::Idle,
                            "streaming" => Scene::Streaming,
                            "done" => Scene::Done,
                            "raw" => Scene::Raw,
                            "failed" => Scene::Failed,
                            "banners" => Scene::Banners,
                            "stress" => Scene::Stress,
                            _ => Scene::Cycle,
                        };
                    }
                }
                "--exit-after-ms" => {
                    if let Some(val) = it.next() {
                        args.exit_after_ms = val.parse().ok();
                    }
                }
                "--window-state" => {
                    if let Some(val) = it.next() {
                        args.window_state_path = Some(PathBuf::from(val));
                    }
                }
                "--hotkey" => {
                    if let Some(val) = it.next() {
                        args.hotkey = val;
                    }
                }
                "--no-hotkey" => {
                    args.enable_hotkey = false;
                }
                "--log-file" => {
                    if let Some(val) = it.next() {
                        args.log_file = Some(PathBuf::from(val));
                    }
                }
                _ => {}
            }
        }
        args
    }
}

fn log_event(path: &Option<PathBuf>, line: &str) {
    if let Some(p) = path {
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(p) {
            let _ = writeln!(f, "{line}");
        }
    }
}

fn sample_history(count: usize) -> Vec<LogEntry> {
    // 2026-11-24T12:00:00Z = 21:00:00 KST
    let base_ms: i64 = 1_795_521_600_000;
    let templates = [
        (
            "Hey everyone, welcome back to the voice channel! Are we starting the raid soon?",
            "다들 보이스 채널에 다시 온 걸 환영해! 레이드 곧 시작하는 거야?",
        ),
        (
            "Wait a second, let me check if my microphone gain is clipping when I laugh.",
            "잠깐만, 내가 웃을 때 마이크 게인이 찢어지는지 한번 확인해 볼게.",
        ),
        (
            "This intentionally longer sentence tests multi-line word wrapping with punctuation, symbols (▶ / ★), and mixed technical terms like WebSocket and UI Automation.",
            "이 의도적으로 긴 문장은 구두점과 기호(▶ / ★), 그리고 WebSocket이나 UI Automation 같은 영문 혼합 텍스트의 여러 줄 줄바꿈을 확인하기 위한 거야.",
        ),
        (
            "Nice, that fixed the stutter completely — frame time looks super smooth now!",
            "좋네, 그거 하니까 끊김이 완전히 잡혔다 — 프레임 타임이 엄청 부드러워!",
        ),
    ];

    (0..count)
        .map(|i| {
            let (src, dst) = templates[i % templates.len()];
            LogEntry {
                id: SentenceId((i + 1) as u64),
                at: Timestamp::from_millis(base_ms + (i as i64) * 2_000),
                source: format!("[#{:04}] {src}", i + 1),
                translation: Some(dst.to_string()),
                state: EntryState::Done,
            }
        })
        .collect()
}

fn sample_parsed_reply() -> ReplyOutput {
    ReplyOutput {
        raw: "raw".to_string(),
        parsed: Some(ReplySet {
            target_en:
                "Did you notice how low memory stayed after switching to software rendering?"
                    .to_string(),
            target_ko: "소프트웨어 렌더링으로 바꾼 뒤에 메모리가 얼마나 낮게 유지되는지 봤어?"
                .to_string(),
            replies: vec![
                ReplyPair {
                    en: "Yeah, it's sitting around 36 MB even with 2,000 lines loaded.".to_string(),
                    ko: "응, 2,000줄 채워 넣어도 36MB 근처에서 유지되더라.".to_string(),
                },
                ReplyPair {
                    en: "Wait, and minimized CPU is basically zero too?".to_string(),
                    ko: "잠깐, 최소화했을 때 CPU도 거의 0%인 거야?".to_string(),
                },
                ReplyPair {
                    en: "Awesome, that's way lighter than the old setup!".to_string(),
                    ko: "대박, 예전 구성보다 훨씬 가볍네!".to_string(),
                },
            ],
        }),
        usage: Usage {
            model: "gpt-5.4-mini".to_string(),
            input_tokens: 314,
            cached_input_tokens: 0,
            output_tokens: 124,
        },
    }
}

fn send_common_entries(sink: &SlintUiSink) {
    let base_ms: i64 = 1_795_521_600_000;
    sink.send(UiUpdate::HistoryLoaded(sample_history(12)));
    // Add one Failed, one Translating (partial), and one Open entry to showcase all EntryStates.
    sink.send(UiUpdate::EntryUpsert(LogEntry {
        id: SentenceId(13),
        at: Timestamp::from_millis(base_ms + 26_000),
        source: "Oops, that request timed out while the router rebooted.".to_string(),
        translation: None,
        state: EntryState::Failed,
    }));
    sink.send(UiUpdate::EntryUpsert(LogEntry {
        id: SentenceId(14),
        at: Timestamp::from_millis(base_ms + 28_000),
        source: "Let's test whether partial translation shows cleanly while talking".to_string(),
        translation: Some("말하는 도중에 중간 번역이 깔끔하게 보이는지".to_string()),
        state: EntryState::Translating,
    }));
    sink.send(UiUpdate::EntryUpsert(LogEntry {
        id: SentenceId(15),
        at: Timestamp::from_millis(base_ms + 30_000),
        source: "And here is an open sentence waiting for its first translation".to_string(),
        translation: None,
        state: EntryState::Open,
    }));
}

fn send_normal_stats(sink: &SlintUiSink) {
    sink.send(UiUpdate::Stats(StatsSnapshot {
        session_usd: 0.012,
        today_usd: 0.048,
        hourly_usd: 0.34,
        unpriced_model_seen: false,
        translate_calls: 312,
        input_tokens: 42_150,
        output_tokens: 11_820,
        errors: 0,
        partial_translation_on: true,
    }));
}

fn main() {
    let args = DemoArgs::parse();
    let stop = Arc::new(AtomicBool::new(false));

    let options = UiOptions {
        always_on_top: true,
        hotkey: args.hotkey.clone(),
        window_state_path: args.window_state_path.clone(),
        enable_hotkey: args.enable_hotkey,
    };

    let log_for_cmd = args.log_file.clone();
    let stop_for_cmd = stop.clone();

    let (sink, app) = create_ui(
        options,
        Box::new(move |cmd| {
            log_event(&log_for_cmd, &format!("command={cmd:?}"));
            if cmd == UiCommand::Quit {
                stop_for_cmd.store(true, Ordering::Release);
            }
        }),
    );

    let driver_sink = sink.clone();
    let driver_stop = stop.clone();
    let scene = args.scene;
    let exit_after_ms = args.exit_after_ms;
    let log_for_driver = args.log_file.clone();

    let driver = thread::spawn(move || {
        match scene {
            Scene::Idle => {
                send_common_entries(&driver_sink);
                driver_sink.send(UiUpdate::Source(SourceStatus::Ready));
                send_normal_stats(&driver_sink);
                driver_sink.send(UiUpdate::Reply(ReplyState::Idle));
            }
            Scene::Streaming => {
                send_common_entries(&driver_sink);
                driver_sink.send(UiUpdate::Source(SourceStatus::Starting));
                send_normal_stats(&driver_sink);
                driver_sink.send(UiUpdate::Reply(ReplyState::Generating {
                    text: "▶ Did you notice how low memory stayed...\n소프트웨어 렌더링으로 바꾼 뒤에 메모리가…".to_string(),
                }));
            }
            Scene::Done => {
                send_common_entries(&driver_sink);
                driver_sink.send(UiUpdate::Source(SourceStatus::Ready));
                send_normal_stats(&driver_sink);
                driver_sink.send(UiUpdate::Reply(ReplyState::Done(sample_parsed_reply())));
            }
            Scene::Raw => {
                send_common_entries(&driver_sink);
                driver_sink.send(UiUpdate::Source(SourceStatus::Lost {
                    reason: "window closed".to_string(),
                }));
                driver_sink.send(UiUpdate::Notice(
                    "시간당 비용 상한($0.80)을 넘어 중간 번역을 잠시 껐습니다.".to_string(),
                ));
                driver_sink.send(UiUpdate::Stats(StatsSnapshot {
                    session_usd: 0.085,
                    today_usd: 0.214,
                    hourly_usd: 0.92,
                    unpriced_model_seen: true,
                    translate_calls: 1_240,
                    input_tokens: 185_320,
                    output_tokens: 49_710,
                    errors: 3,
                    partial_translation_on: false,
                }));
                driver_sink.send(UiUpdate::Reply(ReplyState::Done(ReplyOutput {
                    raw: "알아들을 수 있는 완전한 문장이 아직 없어요. 조금만 더 듣고 다시 눌러 주세요."
                        .to_string(),
                    parsed: None,
                    usage: Usage::default(),
                })));
            }
            Scene::Failed => {
                send_common_entries(&driver_sink);
                driver_sink.send(UiUpdate::Source(SourceStatus::Unavailable {
                    reason: "LiveCaptions.exe를 찾을 수 없음".to_string(),
                }));
                send_normal_stats(&driver_sink);
                driver_sink.send(UiUpdate::Reply(ReplyState::Failed {
                    message: "최근 자막이 없습니다.".to_string(),
                }));
            }
            Scene::Banners => {
                send_common_entries(&driver_sink);
                driver_sink.send(UiUpdate::Source(SourceStatus::Lost {
                    reason: "reconnecting".to_string(),
                }));
                driver_sink.send(UiUpdate::Notice(
                    "config.json의 partial_interval_ms 값이 잘못되어 기본값(2000)을 사용합니다."
                        .to_string(),
                ));
                send_normal_stats(&driver_sink);
                driver_sink.send(UiUpdate::Reply(ReplyState::Done(sample_parsed_reply())));
            }
            Scene::Stress => {
                driver_sink.send(UiUpdate::Source(SourceStatus::Ready));
                driver_sink.send(UiUpdate::HistoryLoaded(sample_history(2_000)));
                send_normal_stats(&driver_sink);
                driver_sink.send(UiUpdate::Reply(ReplyState::Done(sample_parsed_reply())));
                log_event(&log_for_driver, "stress_loaded=2000");

                let mut tick: u64 = 0;
                let mut next_id: u64 = 2_000;
                let base_ms: i64 = 1_795_521_600_000;
                while !driver_stop.load(Ordering::Acquire) {
                    tick += 1;
                    // Update the last row in place 4 times, then append a new row (exercising >2,000 eviction).
                    if tick.is_multiple_of(5) {
                        next_id += 1;
                    }
                    let state = if tick % 5 == 4 {
                        EntryState::Done
                    } else {
                        EntryState::Translating
                    };
                    driver_sink.send(UiUpdate::EntryUpsert(LogEntry {
                        id: SentenceId(next_id),
                        at: Timestamp::from_millis(base_ms + (tick as i64) * 50),
                        source: format!(
                            "[#{next_id:04}] 20Hz live caption stress update tick #{tick} verifying smooth UI."
                        ),
                        translation: Some(format!(
                            "초당 20회 자막 스트레스 갱신 틱 #{tick} — UI 끊김 없음 확인 중."
                        )),
                        state,
                    }));
                    if tick.is_multiple_of(20) {
                        driver_sink.send(UiUpdate::Stats(StatsSnapshot {
                            session_usd: 0.012 + (tick as f64) * 0.00005,
                            today_usd: 0.048 + (tick as f64) * 0.00005,
                            hourly_usd: 0.35,
                            unpriced_model_seen: false,
                            translate_calls: 2_000 + tick / 5,
                            input_tokens: 280_000 + tick * 20,
                            output_tokens: 79_000 + tick * 8,
                            errors: 0,
                            partial_translation_on: true,
                        }));
                    }
                    thread::sleep(Duration::from_millis(50));
                }
            }
            Scene::Cycle => {
                send_common_entries(&driver_sink);
                send_normal_stats(&driver_sink);
                type CycleStep = (&'static str, fn(&SlintUiSink));
                let steps: Vec<CycleStep> = vec![
                    ("starting+idle", |s| {
                        s.send(UiUpdate::Source(SourceStatus::Starting));
                        s.send(UiUpdate::Notice(String::new()));
                        s.send(UiUpdate::Reply(ReplyState::Idle));
                    }),
                    ("ready+generating", |s| {
                        s.send(UiUpdate::Source(SourceStatus::Ready));
                        s.send(UiUpdate::Reply(ReplyState::Generating {
                            text: "▶ Did you notice how low memory stayed...\n소프트웨어 렌더링으로 바꾼 뒤에..."
                                .to_string(),
                        }));
                    }),
                    ("ready+done_parsed", |s| {
                        s.send(UiUpdate::EntryUpsert(LogEntry {
                            id: SentenceId(15),
                            at: Timestamp::from_millis(1_795_521_630_000),
                            source: "And here is an open sentence — now finalized and translated!"
                                .to_string(),
                            translation: Some(
                                "그리고 여기 열린 문장이 이제 완결되고 번역됐어!".to_string(),
                            ),
                            state: EntryState::Done,
                        }));
                        s.send(UiUpdate::Reply(ReplyState::Done(sample_parsed_reply())));
                    }),
                    ("lost+notice+raw+unpriced", |s| {
                        s.send(UiUpdate::Source(SourceStatus::Lost {
                            reason: "disconnected".to_string(),
                        }));
                        s.send(UiUpdate::Notice(
                            "시간당 비용 상한을 넘어 중간 번역을 껐습니다.".to_string(),
                        ));
                        s.send(UiUpdate::Stats(StatsSnapshot {
                            session_usd: 0.085,
                            today_usd: 0.214,
                            hourly_usd: 0.92,
                            unpriced_model_seen: true,
                            translate_calls: 1_240,
                            input_tokens: 185_320,
                            output_tokens: 49_710,
                            errors: 2,
                            partial_translation_on: false,
                        }));
                        s.send(UiUpdate::Reply(ReplyState::Done(ReplyOutput {
                            raw: "알아들을 수 있는 문장이 없어요.".to_string(),
                            parsed: None,
                            usage: Usage::default(),
                        })));
                    }),
                    ("unavailable+failed", |s| {
                        s.send(UiUpdate::Source(SourceStatus::Unavailable {
                            reason: "LiveCaptions.exe 없음".to_string(),
                        }));
                        s.send(UiUpdate::Reply(ReplyState::Failed {
                            message: "최근 자막이 없습니다.".to_string(),
                        }));
                    }),
                ];

                let mut idx = 0usize;
                while !driver_stop.load(Ordering::Acquire) {
                    let (name, apply) = &steps[idx % steps.len()];
                    apply(&driver_sink);
                    log_event(&log_for_driver, &format!("cycle_step={name}"));
                    idx += 1;
                    for _ in 0..30 {
                        if driver_stop.load(Ordering::Acquire) {
                            break;
                        }
                        thread::sleep(Duration::from_millis(100));
                    }
                }
            }
        }
    });

    let exit_handle = exit_after_ms.map(|ms| {
        let stop_exit = stop.clone();
        thread::spawn(move || {
            let mut slept = 0u64;
            while slept < ms && !stop_exit.load(Ordering::Acquire) {
                let chunk = (ms - slept).min(50);
                thread::sleep(Duration::from_millis(chunk));
                slept += chunk;
            }
            request_quit();
        })
    });

    if let Err(err) = app.run() {
        eprintln!("demo UI error: {err}");
    }

    stop.store(true, Ordering::Release);
    let _ = driver.join();
    if let Some(h) = exit_handle {
        let _ = h.join();
    }
}
