//! Demo executable exercising every `UiUpdate` and R4-B UI state.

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
    FailedRow,
    NoTrans,
    Alert,
}

struct DemoArgs {
    scene: Scene,
    rows: Option<usize>,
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
            rows: None,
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
                            "idle" | "listen" => Scene::Idle,
                            "streaming" | "generating" => Scene::Streaming,
                            "done" | "replies" => Scene::Done,
                            "raw" | "done-raw" => Scene::Raw,
                            "failed" | "reply-failed" => Scene::Failed,
                            "banners" | "alert" => Scene::Alert,
                            "failed-row" => Scene::FailedRow,
                            "notrans" | "no-translation" => Scene::NoTrans,
                            "stress" => Scene::Stress,
                            _ => Scene::Cycle,
                        };
                        if val == "banners" {
                            args.scene = Scene::Banners;
                        }
                    }
                }
                "--rows" => {
                    if let Some(val) = it.next() {
                        args.rows = val.parse().ok();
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

fn r4_base_lines() -> [(&'static str, &'static str); 9] {
    [
        (
            "So the whole plugin is Rust now?",
            "그럼 플러그인 전체가 이제 Rust야?",
        ),
        (
            "Pretty much, only the UI glue is still Lua.",
            "거의 그래, UI 붙이는 부분만 아직 Lua야.",
        ),
        (
            "I just compile everything on a remote box now, my laptop can't take it.",
            "이제 전부 원격 서버에서 컴파일해. 내 노트북으론 감당이 안 돼.",
        ),
        (
            "Yeah, Rust builds are brutal on sixteen gigs.",
            "맞아, 16GB로 Rust 빌드는 진짜 힘들지.",
        ),
        (
            "I think a lot of people use the biggest model just because they can, right?",
            "다들 그냥 쓸 수 있으니까 제일 큰 모델을 쓰는 것 같아, 그치?",
        ),
        (
            "If we had stopped at Opus 4.6 I would have still been happy.",
            "Opus 4.6에서 멈췄어도 난 충분히 만족했을 거야.",
        ),
        (
            "Most of what I do doesn't need more than that.",
            "내가 하는 일 대부분은 그 이상이 필요 없거든.",
        ),
        (
            "Did you start out with AI, or did you ever write code by hand?",
            "처음부터 AI로 시작했어, 아니면 손으로 코딩해 본 적 있어?",
        ),
        (
            "By hand. I was fifteen, it was HTML, CSS and JavaScript.",
            "손으로 했지. 열다섯 살 때 HTML, CSS, JavaScript였어.",
        ),
    ]
}

fn build_r4_history(total_rows: usize, last_entry: LogEntry) -> Vec<LogEntry> {
    let base_ms: i64 = 1_795_521_600_000;
    let lines = r4_base_lines();
    let past_count = total_rows.saturating_sub(1);
    let mut entries = Vec::with_capacity(total_rows.max(1));

    if past_count <= lines.len() {
        let start = lines.len() - past_count;
        for (i, &(en, ko)) in lines[start..].iter().enumerate() {
            entries.push(LogEntry {
                id: SentenceId((i + 1) as u64),
                at: Timestamp::from_millis(base_ms + (i as i64) * 2_000),
                source: en.to_string(),
                translation: Some(ko.to_string()),
                state: EntryState::Done,
                speaker: None,
            });
        }
    } else {
        for i in 0..past_count {
            let (en, ko) = lines[i % lines.len()];
            entries.push(LogEntry {
                id: SentenceId((i + 1) as u64),
                at: Timestamp::from_millis(base_ms + (i as i64) * 2_000),
                source: en.to_string(),
                translation: Some(ko.to_string()),
                state: EntryState::Done,
                speaker: None,
            });
        }
    }

    let mut final_row = last_entry;
    final_row.id = SentenceId((entries.len() + 1) as u64);
    final_row.at = Timestamp::from_millis(base_ms + (entries.len() as i64) * 2_000);
    entries.push(final_row);
    entries
}

fn live_last_entry() -> LogEntry {
    LogEntry {
        id: SentenceId(10),
        at: Timestamp::from_millis(1_795_521_618_000),
        source: "What about you, how did you get into".to_string(),
        translation: Some("너는 어때, 어떻게 시작하게".to_string()),
        state: EntryState::Translating,
        speaker: None,
    }
}

fn done_last_entry() -> LogEntry {
    LogEntry {
        id: SentenceId(10),
        at: Timestamp::from_millis(1_795_521_618_000),
        source: "What about you, how did you get into this?".to_string(),
        translation: Some("너는 어때, 어떻게 이 일을 시작하게 됐어?".to_string()),
        state: EntryState::Done,
        speaker: None,
    }
}

fn sample_parsed_reply() -> ReplyOutput {
    ReplyOutput {
        raw: "raw".to_string(),
        parsed: Some(ReplySet {
            target_en: "What about you, how did you get into this?".to_string(),
            target_ko: "너는 어때, 어떻게 이 일을 시작하게 됐어?".to_string(),
            replies: vec![
                ReplyPair {
                    en: "Same, by hand first. Mostly C++ back then.".to_string(),
                    ko: "나도 처음엔 손으로 했어. 그땐 거의 C++였지.".to_string(),
                },
                ReplyPair {
                    en: "School, then a lot of side projects.".to_string(),
                    ko: "학교에서 배우고, 그다음엔 사이드 프로젝트를 많이 했어.".to_string(),
                },
                ReplyPair {
                    en: "Honestly? AI is what got me shipping things.".to_string(),
                    ko: "솔직히 말하면 AI 덕분에 뭔가를 끝까지 만들게 됐어.".to_string(),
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

fn send_normal_stats(sink: &SlintUiSink) {
    sink.send(UiUpdate::Stats(StatsSnapshot {
        session_usd: 0.012,
        today_usd: 0.05,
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
    let total_rows = args.rows.unwrap_or(10);
    let exit_after_ms = args.exit_after_ms;
    let log_for_driver = args.log_file.clone();

    let driver = thread::spawn(move || match scene {
        Scene::Idle => {
            driver_sink.send(UiUpdate::HistoryLoaded(build_r4_history(
                total_rows,
                live_last_entry(),
            )));
            driver_sink.send(UiUpdate::Source(SourceStatus::Ready));
            send_normal_stats(&driver_sink);
            driver_sink.send(UiUpdate::Reply(ReplyState::Idle));
        }
        Scene::Streaming => {
            driver_sink.send(UiUpdate::HistoryLoaded(build_r4_history(
                total_rows,
                done_last_entry(),
            )));
            driver_sink.send(UiUpdate::Source(SourceStatus::Ready));
            send_normal_stats(&driver_sink);
            driver_sink.send(UiUpdate::Reply(ReplyState::Generating {
                text: "streaming partial...".to_string(),
            }));
        }
        Scene::Done => {
            driver_sink.send(UiUpdate::HistoryLoaded(build_r4_history(
                total_rows,
                done_last_entry(),
            )));
            driver_sink.send(UiUpdate::Source(SourceStatus::Ready));
            send_normal_stats(&driver_sink);
            driver_sink.send(UiUpdate::Reply(ReplyState::Done(sample_parsed_reply())));
        }
        Scene::Raw => {
            driver_sink.send(UiUpdate::HistoryLoaded(build_r4_history(
                total_rows,
                done_last_entry(),
            )));
            driver_sink.send(UiUpdate::Source(SourceStatus::Ready));
            send_normal_stats(&driver_sink);
            driver_sink.send(UiUpdate::Reply(ReplyState::Done(ReplyOutput {
                raw: "알아들을 수 있는 완전한 문장이 아직 부족해서 정해진 3개 답변 형식으로 정리하지 못했습니다. 조금 더 대화가 이어진 뒤에 다시 답변 추천을 눌러 주시면 최근 문맥을 바탕으로 자연스러운 영어 답변 후보를 만들어 드리겠습니다. 추가 줄이 넘어갈 때는 세 줄까지만 보여주고 말줄임으로 정리됩니다."
                    .to_string(),
                parsed: None,
                usage: Usage::default(),
            })));
        }
        Scene::Failed => {
            driver_sink.send(UiUpdate::HistoryLoaded(build_r4_history(
                total_rows,
                done_last_entry(),
            )));
            driver_sink.send(UiUpdate::Source(SourceStatus::Ready));
            send_normal_stats(&driver_sink);
            driver_sink.send(UiUpdate::Reply(ReplyState::Failed {
                message: "최근 자막이 없습니다.".to_string(),
            }));
        }
        Scene::Alert => {
            driver_sink.send(UiUpdate::HistoryLoaded(build_r4_history(
                total_rows,
                done_last_entry(),
            )));
            driver_sink.send(UiUpdate::Source(SourceStatus::Unavailable {
                reason: "LiveCaptions.exe를 찾을 수 없음".to_string(),
            }));
            send_normal_stats(&driver_sink);
            driver_sink.send(UiUpdate::Reply(ReplyState::Idle));
        }
        Scene::Banners => {
            driver_sink.send(UiUpdate::HistoryLoaded(build_r4_history(
                total_rows,
                done_last_entry(),
            )));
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
        Scene::FailedRow => {
            let mut entries = build_r4_history(total_rows, done_last_entry());
            let len = entries.len();
            if len >= 2 {
                entries[len - 2].translation = None;
                entries[len - 2].state = EntryState::Failed;
            }
            driver_sink.send(UiUpdate::HistoryLoaded(entries));
            driver_sink.send(UiUpdate::Source(SourceStatus::Ready));
            send_normal_stats(&driver_sink);
            driver_sink.send(UiUpdate::Reply(ReplyState::Idle));
        }
        Scene::NoTrans => {
            let mut no_trans = live_last_entry();
            no_trans.translation = None;
            no_trans.state = EntryState::Open;
            driver_sink.send(UiUpdate::HistoryLoaded(build_r4_history(
                total_rows, no_trans,
            )));
            driver_sink.send(UiUpdate::Source(SourceStatus::Ready));
            send_normal_stats(&driver_sink);
            driver_sink.send(UiUpdate::Reply(ReplyState::Idle));
        }
        Scene::Stress => {
            let count = args.rows.unwrap_or(2_000);
            driver_sink.send(UiUpdate::Source(SourceStatus::Ready));
            driver_sink.send(UiUpdate::HistoryLoaded(build_r4_history(
                count,
                done_last_entry(),
            )));
            send_normal_stats(&driver_sink);
            driver_sink.send(UiUpdate::Reply(ReplyState::Done(sample_parsed_reply())));
            log_event(&log_for_driver, &format!("stress_loaded={count}"));

            let mut tick: u64 = 0;
            let mut next_id: u64 = count as u64;
            let base_ms: i64 = 1_795_521_600_000;
            while !driver_stop.load(Ordering::Acquire) {
                tick += 1;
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
                    speaker: None,
                }));
                if tick.is_multiple_of(20) {
                    driver_sink.send(UiUpdate::Stats(StatsSnapshot {
                        session_usd: 0.012 + (tick as f64) * 0.00005,
                        today_usd: 0.05 + (tick as f64) * 0.00005,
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
            driver_sink.send(UiUpdate::HistoryLoaded(build_r4_history(
                total_rows,
                live_last_entry(),
            )));
            send_normal_stats(&driver_sink);
            type CycleStep = (&'static str, fn(&SlintUiSink));
            let steps: Vec<CycleStep> = vec![
                ("ready+listen", |s| {
                    s.send(UiUpdate::Source(SourceStatus::Ready));
                    s.send(UiUpdate::Notice(String::new()));
                    s.send(UiUpdate::Reply(ReplyState::Idle));
                }),
                ("ready+generating", |s| {
                    s.send(UiUpdate::EntryUpsert(done_last_entry()));
                    s.send(UiUpdate::Reply(ReplyState::Generating {
                        text: String::new(),
                    }));
                }),
                ("ready+replies", |s| {
                    s.send(UiUpdate::Reply(ReplyState::Done(sample_parsed_reply())));
                }),
                ("raw", |s| {
                    s.send(UiUpdate::Reply(ReplyState::Done(ReplyOutput {
                        raw: "알아들을 수 있는 완전한 문장이 아직 없어요. 조금 더 들은 뒤에 다시 눌러 주세요."
                            .to_string(),
                        parsed: None,
                        usage: Usage::default(),
                    })));
                }),
                ("unavailable+failed", |s| {
                    s.send(UiUpdate::Source(SourceStatus::Unavailable {
                        reason: "LiveCaptions.exe를 찾을 수 없음".to_string(),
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
