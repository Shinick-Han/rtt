#![forbid(unsafe_code)]

//! Offline interactive demo for `rtt` (docs/tui-plan.md 3.8, docs/mic-plan.md MU-9,
//! docs/lang-plan.md U-L7).
//!
//! Runs without Live Captions, microphone, speaker, network access, or data directory writes.
//! Supports `--theme auto|dark|light|plain`, `--mic off|record|transcribe|room` (default `transcribe`
//! so dialogue left/right layout is immediately visible), `--from <tag>`, `--to <code>`,
//! `--recording` (starts with dual-track recording status bar active), and `--exit-after-ms <ms>`.

use std::process::ExitCode;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use rtt_core::{
    CaptionLocale, EntryState, Lang, LogEntry, ReplyOutput, ReplyPair, ReplySet, ReplyState,
    SentenceId, SourceStatus, Speaker, StatsSnapshot, StopToken, Timestamp, UiCommand, UiSink,
    UiUpdate, Usage,
};
use rtt_session_core::{MicMode, SessionBackend, SessionCommand};
use rtt_tui::{
    is_stdout_terminal, parse_theme_from_args, resolve_theme, run_tui_loop_with_backend,
    FakeSessionBackend, TuiOptions, TuiSink,
};

struct ScriptStep {
    source_partial: &'static str,
    ko_partial: &'static str,
    source_final: &'static str,
    ko_final: Option<&'static str>,
    speaker: Option<Speaker>,
}

// hangul-ok-begin: B-6 synthetic Korean translation and reply gloss demo data
const DIALOGUE_SCRIPT: &[ScriptStep] = &[
    ScriptStep {
        source_partial: "Anyway, are you joining the tournament",
        ko_partial: "아무튼 다음 주 금요일 대회에",
        source_final: "Anyway, are you joining the tournament next Friday?",
        ko_final: Some("아무튼 다음 주 금요일 대회에 참가할 거야?"),
        speaker: Some(Speaker::Them),
    },
    ScriptStep {
        source_partial: "I want to, but I need to check",
        ko_partial: "",
        source_final: "I want to, but I need to check my work schedule first.",
        ko_final: None,
        speaker: Some(Speaker::Me),
    },
    ScriptStep {
        source_partial: "No pressure, we can always find another",
        ko_partial: "부담 갖지 마, 안 되면 다른 사람",
        source_final: "No pressure, we can always find another player if you can't make it.",
        ko_final: Some("부담 갖지 마, 안 되면 다른 사람을 찾으면 되니까."),
        speaker: Some(Speaker::Unknown),
    },
    ScriptStep {
        source_partial: "Let me get back to you by",
        ko_partial: "",
        source_final: "Let me get back to you by Wednesday.",
        ko_final: None,
        speaker: Some(Speaker::Me),
    },
];

const CLASSIC_SCRIPT: &[ScriptStep] = &[
    ScriptStep {
        source_partial: "Are we still testing the new terminal",
        ko_partial: "새 터미널 화면을 아직 테스트하는",
        source_final: "Are we still testing the new terminal interface today?",
        ko_final: Some("오늘 새 터미널 화면을 계속 테스트할 예정이야?"),
        speaker: None,
    },
    ScriptStep {
        source_partial: "Yes, the text wrapping handles Korean and",
        ko_partial: "응, 줄바꿈이 한글이랑 영어를",
        source_final: "Yes, the text wrapping handles Korean and English smoothly.",
        ko_final: Some("응, 줄바꿈이 한글이랑 영어를 자연스럽게 처리해."),
        speaker: None,
    },
    ScriptStep {
        source_partial: "This line simulates a temporary translation",
        ko_partial: "이 줄은 일시적인 번역 오류를",
        source_final: "This line simulates a temporary translation failure.",
        ko_final: None,
        speaker: None,
    },
    ScriptStep {
        source_partial: "Good thing the next sentence recovers right",
        ko_partial: "다행히 다음 문장은 바로 다시",
        source_final: "Good thing the next sentence recovers right away.",
        ko_final: Some("다행히 다음 문장은 바로 정상으로 돌아오네."),
        speaker: None,
    },
];

/// Dialogue initial entries mixing Them, Me, and Unknown, with Me as the newest entry (MU-9).
fn initial_dialogue_entries(base_ms: i64) -> Vec<LogEntry> {
    vec![
        LogEntry {
            id: SentenceId(1),
            at: Timestamp::from_millis(base_ms),
            source: "Hey, welcome back to the stream. How was your weekend?".to_string(),
            translation: Some("안녕, 방송에 다시 온 걸 환영해. 주말은 어땠어?".to_string()),
            state: EntryState::Done,
            speaker: Some(Speaker::Them),
            lang: None,
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(2),
            at: Timestamp::from_millis(base_ms + 2_000),
            source: "It was pretty good. I finally finished that new game.".to_string(),
            translation: None,
            state: EntryState::Done,
            speaker: Some(Speaker::Me),
            lang: None,
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(3),
            at: Timestamp::from_millis(base_ms + 4_000),
            source: "I heard the ending is kind of controversial. What did you think?".to_string(),
            translation: Some("엔딩이 좀 호불호가 갈린다던데, 너는 어땠어?".to_string()),
            state: EntryState::Done,
            speaker: Some(Speaker::Unknown),
            lang: None,
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(4),
            at: Timestamp::from_millis(base_ms + 6_000),
            source: "Too easy? I died like ten times on that boss.".to_string(),
            translation: Some("너무 쉽다고? 난 그 보스에서 열 번은 죽었는데.".to_string()),
            state: EntryState::Done,
            speaker: Some(Speaker::Them),
            lang: None,
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(5),
            at: Timestamp::from_millis(base_ms + 8_000),
            source: "Maybe you just need a better build.".to_string(),
            translation: None,
            state: EntryState::Done,
            speaker: Some(Speaker::Me),
            lang: None,
            speaker_label: None,
        },
    ]
}

fn initial_classic_entries(base_ms: i64) -> Vec<LogEntry> {
    vec![
        LogEntry {
            id: SentenceId(1),
            at: Timestamp::from_millis(base_ms),
            source: "Good afternoon, thanks for joining the demo.".to_string(),
            translation: Some("안녕하세요, 시연에 참여해 주셔서 감사합니다.".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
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
            lang: None,
            speaker_label: None,
        },
        LogEntry {
            id: SentenceId(3),
            at: Timestamp::from_millis(base_ms + 4_000),
            source: "No network calls or Live Captions windows are used.".to_string(),
            translation: Some("네트워크 호출이나 라이브 캡션 창은 사용하지 않습니다.".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        },
    ]
}

fn synthetic_replies() -> ReplyOutput {
    ReplyOutput {
        raw: "raw".to_string(),
        parsed: Some(ReplySet {
            target_text: "Too easy? I died like ten times on that boss.".to_string(),
            target_gloss: Some("너무 쉽다고? 난 그 보스에서 열 번은 죽었는데.".to_string()),
            replies: vec![
                ReplyPair {
                    text: "Try upgrading your shield before phase two.".to_string(),
                    gloss: Some("2페이즈 들어가기 전에 방패부터 강화해 봐.".to_string()),
                },
                ReplyPair {
                    text: "Happy to co-op if you want to run it again tonight.".to_string(),
                    gloss: Some("오늘 밤에 다시 도전할 거면 같이 해 줄 수 있어.".to_string()),
                },
                ReplyPair {
                    text: "Honestly that boss caught me off guard the first time too.".to_string(),
                    gloss: Some("솔직히 나도 처음엔 그 보스한테 꽤 당황했어.".to_string()),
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
// hangul-ok-end

struct DemoFlags {
    exit_after_ms: Option<u64>,
    mic_mode: MicMode,
    from: Option<CaptionLocale>,
    to: Option<Lang>,
    start_recording: bool,
    static_scene: bool,
}

fn parse_demo_flags(args: &[String]) -> Result<DemoFlags, String> {
    let mut flags = DemoFlags {
        exit_after_ms: None,
        mic_mode: MicMode::Transcribe,
        from: None,
        to: None,
        start_recording: false,
        static_scene: false,
    };
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--exit-after-ms" {
            if let Some(v) = args.get(i + 1) {
                flags.exit_after_ms = v.parse::<u64>().ok();
                i += 1;
            }
        } else if arg == "--mic" {
            let Some(v) = args.get(i + 1) else {
                return Err(
                    "Missing value for --mic (allowed: off, record, transcribe, room)".to_string(),
                );
            };
            flags.mic_mode =
                MicMode::parse(v.trim()).ok_or_else(|| format!("Unknown --mic value: {v}"))?;
            i += 1;
        } else if let Some(v) = arg.strip_prefix("--mic=") {
            flags.mic_mode =
                MicMode::parse(v.trim()).ok_or_else(|| format!("Unknown --mic value: {v}"))?;
        } else if arg == "--from" {
            let Some(v) = args.get(i + 1) else {
                return Err("Missing value for --from".to_string());
            };
            flags.from = Some(
                CaptionLocale::from_tag(v.trim())
                    .ok_or_else(|| format!("Unknown --from value: {v}"))?,
            );
            i += 1;
        } else if let Some(v) = arg.strip_prefix("--from=") {
            flags.from = Some(
                CaptionLocale::from_tag(v.trim())
                    .ok_or_else(|| format!("Unknown --from value: {v}"))?,
            );
        } else if arg == "--to" {
            let Some(v) = args.get(i + 1) else {
                return Err("Missing value for --to".to_string());
            };
            flags.to =
                Some(Lang::from_code(v.trim()).ok_or_else(|| format!("Unknown --to value: {v}"))?);
            i += 1;
        } else if let Some(v) = arg.strip_prefix("--to=") {
            flags.to =
                Some(Lang::from_code(v.trim()).ok_or_else(|| format!("Unknown --to value: {v}"))?);
        } else if arg == "--recording" {
            flags.start_recording = true;
        } else if arg == "--static" {
            flags.static_scene = true;
        }
        i += 1;
    }
    Ok(flags)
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
    let flags = match parse_demo_flags(&args) {
        Ok(f) => f,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::FAILURE;
        }
    };

    if !is_stdout_terminal() {
        eprintln!("Standard output is not a terminal. Run rtt in a terminal.");
        return ExitCode::FAILURE;
    }

    let resolution = resolve_theme(theme_choice);
    resolution.log_info();

    let stop = StopToken::new();
    let (sink, updates_rx) = TuiSink::channel();
    let (cmd_tx, cmd_rx) = mpsc::channel::<UiCommand>();

    let timer_handle = flags.exit_after_ms.map(|ms| {
        let timer_stop = stop.clone();
        thread::spawn(move || {
            if sleep_interruptible(&timer_stop, ms) {
                timer_stop.stop();
            }
        })
    });

    let reply_sink = sink.clone();
    let reply_stop = stop.clone();
    let reply_handle = thread::spawn(move || {
        while !reply_stop.is_stopped() {
            match cmd_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(UiCommand::CancelReply) => {}
                Ok(UiCommand::RequestReply) => {
                    reply_sink.send(UiUpdate::Reply(ReplyState::Generating {
                        text: String::new(),
                    }));
                    let mut cancelled = false;
                    let mut elapsed = 0u64;
                    while elapsed < 350 && !reply_stop.is_stopped() {
                        match cmd_rx.recv_timeout(Duration::from_millis(50)) {
                            Ok(UiCommand::ClearLive { .. }) => {
                                reply_sink.send(UiUpdate::Reply(ReplyState::Idle));
                                cancelled = true;
                                break;
                            }
                            Ok(UiCommand::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                                reply_stop.stop();
                                cancelled = true;
                                break;
                            }
                            Ok(
                                UiCommand::CancelReply
                                | UiCommand::RequestReply
                                | UiCommand::RequestSummary
                                | UiCommand::Compose { .. }
                                | UiCommand::LoadOlderHistory { .. }
                                | UiCommand::SaveLive { .. }
                                | UiCommand::RequestRangeSummary { .. }
                                | UiCommand::SaveRangeSummary
                                | UiCommand::AddMemo { .. }
                                | UiCommand::PinKeynote { .. }
                                | UiCommand::RemoveNoteItem { .. }
                                | UiCommand::EditNoteItem { .. }
                                | UiCommand::LoadAnnotations { .. }
                                | UiCommand::RenameSpeaker { .. },
                            )
                            | Err(mpsc::RecvTimeoutError::Timeout) => {
                                elapsed = elapsed.saturating_add(50);
                            }
                        }
                    }
                    if !cancelled && !reply_stop.is_stopped() {
                        reply_sink.send(UiUpdate::Reply(ReplyState::Done(synthetic_replies())));
                    }
                }
                Ok(UiCommand::RequestSummary) => {}
                Ok(UiCommand::Compose { .. }) => {}
                Ok(
                    UiCommand::LoadOlderHistory { .. }
                    | UiCommand::SaveLive { .. }
                    | UiCommand::RequestRangeSummary { .. }
                    | UiCommand::SaveRangeSummary
                    | UiCommand::AddMemo { .. }
                    | UiCommand::PinKeynote { .. }
                    | UiCommand::RemoveNoteItem { .. }
                    | UiCommand::EditNoteItem { .. }
                    | UiCommand::LoadAnnotations { .. }
                    | UiCommand::RenameSpeaker { .. },
                ) => {}
                Ok(UiCommand::ClearLive { .. }) => {
                    reply_sink.send(UiUpdate::Reply(ReplyState::Idle));
                }
                Ok(UiCommand::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    reply_stop.stop();
                    break;
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    });

    let dialogue_scene = flags.mic_mode.captions();
    let static_scene = flags.static_scene;
    let feed_sink = sink.clone();
    let feed_stop = stop.clone();
    let feed_handle = thread::spawn(move || {
        let base_ms = Timestamp::now_utc().as_millis();
        feed_sink.send(UiUpdate::Source(SourceStatus::Ready));
        let initial = if dialogue_scene {
            initial_dialogue_entries(base_ms)
        } else {
            initial_classic_entries(base_ms)
        };
        let mut next_id = (initial.len() as u64) + 1;
        feed_sink.send(UiUpdate::HistoryLoaded(initial));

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

        if static_scene {
            return;
        }

        let script = if dialogue_scene {
            DIALOGUE_SCRIPT
        } else {
            CLASSIC_SCRIPT
        };
        let mut step_idx = 0usize;

        // Pause briefly so the initial dialogue scene (with Me as newest) is clearly visible.
        if !sleep_interruptible(&feed_stop, 2_500) {
            return;
        }

        while !feed_stop.is_stopped() {
            let step = &script[step_idx % script.len()];
            let id = SentenceId(next_id);
            let ts = Timestamp::now_utc();

            feed_sink.send(UiUpdate::EntryUpsert(LogEntry {
                id,
                at: ts,
                source: step.source_partial.to_string(),
                translation: None,
                state: EntryState::Open,
                speaker: step.speaker,
                lang: None,
                speaker_label: None,
            }));
            if !sleep_interruptible(&feed_stop, 800) {
                break;
            }

            if !step.ko_partial.is_empty() {
                feed_sink.send(UiUpdate::EntryUpsert(LogEntry {
                    id,
                    at: ts,
                    source: step.source_partial.to_string(),
                    translation: Some(step.ko_partial.to_string()),
                    state: EntryState::Translating,
                    speaker: step.speaker,
                    lang: None,
                    speaker_label: None,
                }));
                if !sleep_interruptible(&feed_stop, 900) {
                    break;
                }
            }

            let (final_state, final_ko) = match (step.speaker, step.ko_final) {
                (Some(Speaker::Me), None) => (EntryState::Done, None),
                (_, Some(ko)) => {
                    stats.translate_calls = stats.translate_calls.saturating_add(1);
                    stats.today_usd += 0.001;
                    stats.session_usd += 0.001;
                    (EntryState::Done, Some(ko.to_string()))
                }
                (_, None) => {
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
                speaker: step.speaker,
                lang: None,
                speaker_label: None,
            }));
            feed_sink.send(UiUpdate::Stats(stats.clone()));

            next_id = next_id.saturating_add(1);
            step_idx = step_idx.wrapping_add(1);

            if !sleep_interruptible(&feed_stop, 1_800) {
                break;
            }
        }
    });

    let mut backend = if dialogue_scene {
        FakeSessionBackend::new_dialogue_demo(flags.mic_mode)
    } else {
        let mut b = FakeSessionBackend::new_demo();
        if flags.mic_mode != MicMode::Off {
            let _ = b.handle(SessionCommand::SetMic(flags.mic_mode));
        }
        b
    };
    let mut initial_session_updates = Vec::new();
    if let Some(target) = flags.to {
        initial_session_updates.extend(backend.handle(SessionCommand::SetTarget(target)));
    }
    if let Some(locale) = flags.from {
        initial_session_updates.extend(backend.handle(SessionCommand::SetCaptionLocale(locale)));
    }
    if flags.start_recording {
        initial_session_updates.extend(backend.handle(SessionCommand::ToggleRecording));
        initial_session_updates.extend(backend.tick());
        initial_session_updates.extend(backend.tick());
    }

    let cmd_stop = stop.clone();
    let options = TuiOptions {
        hotkey: "ctrl+alt+r".to_string(),
        enable_hotkey: false,
        stop_token: Some(stop.clone()),
        theme: resolution.theme,
        sessions_dir_display: "C:\\Users\\demo\\Documents\\RTT (demo)".to_string(),
        last_open_dir: None,
        initial_session_updates,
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
        Box::new(backend),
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
