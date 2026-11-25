#![forbid(unsafe_code)]

//! P-2 scripted dialogue drill recorder (`docs/mic-plan.md` 3.4, 4.1 P-2, 4.2 AU-4).
//!
//! Records synchronized `script.json`, `turns.jsonl`, `activity.jsonl`, `captions.jsonl`,
//! and `meta.json` into `%TEMP%\rtt-mic-drill-<YYYYMMDD-HHMMSS>\` without saving audio files.
//!
//! Modes:
//! - Default (live): interactive 16-turn English drill using Windows `System.Speech` TTS
//!   via `RodioPlayer` (volume 0.5), `WasapiActivityMeter`, and `LiveCaptionsSource`.
//! - `--fake`: synthetic offline run (no LiveCaptions, no audio devices, no TTS) for verifying
//!   the 3.4 output schema deterministically.

use std::fs::{self, File};
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use crossterm::cursor;
use crossterm::event::{self, Event, KeyCode, KeyEventKind};
use crossterm::execute;
use crossterm::terminal::{self, ClearType};
use rtt_audio::activity::{ActivityFrame, FRAME_MS, MIN_DB};
use rtt_audio::{RodioPlayer, WasapiActivityMeter};
use rtt_captions::{LiveCaptionsConfig, LiveCaptionsSource};
use rtt_core::{
    CaptionEvent, CaptionSink, CaptionSource, Clock, Phase, SentenceId, SentenceUpdate, StopToken,
    SystemClock, Timestamp,
};
use rtt_session_core::{ActivityMeter, CaptureSource, Player, SpeakerParams};
use serde::{Deserialize, Serialize};

/// Scripted turn kind matching `docs/mic-plan.md` 4.1 P-2.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum TurnKind {
    Normal,
    Quick,
    Backchannel,
    Overlap,
}

/// Scripted speaker role in `script.json` and `turns.jsonl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum DrillSpeaker {
    Them,
    Me,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ScriptTurn {
    turn: u32,
    speaker: DrillSpeaker,
    kind: TurnKind,
    text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct TurnRecord {
    turn: u32,
    speaker: DrillSpeaker,
    start: i64,
    end: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ActivityRecord {
    source: CaptureSource,
    at: i64,
    rms_db: f32,
    floor_db: f32,
    voiced: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SourceFormatMeta {
    sample_rate: Option<u32>,
    channels: Option<u16>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SourcesMeta {
    system_output: SourceFormatMeta,
    microphone: SourceFormatMeta,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct DrillMeta {
    started_at: i64,
    mode: String,
    sources: SourcesMeta,
    speaker_params: SpeakerParams,
    live_captions_mic_option: String,
    tool_commit: String,
}

#[derive(Debug)]
struct CliOptions {
    fake: bool,
    tts_check: bool,
    out_dir: Option<PathBuf>,
    lc_mic_state: String,
}

fn default_script() -> Vec<ScriptTurn> {
    let raw: [(u32, DrillSpeaker, TurnKind, &str); 16] = [
        (
            1,
            DrillSpeaker::Them,
            TurnKind::Normal,
            "Hey, welcome back to the stream. How was your weekend?",
        ),
        (
            2,
            DrillSpeaker::Me,
            TurnKind::Normal,
            "It was pretty good. I finally finished that new game.",
        ),
        (
            3,
            DrillSpeaker::Them,
            TurnKind::Normal,
            "Oh nice, which one did you end up playing?",
        ),
        (
            4,
            DrillSpeaker::Me,
            TurnKind::Normal,
            "The space exploration one everyone keeps talking about.",
        ),
        (
            5,
            DrillSpeaker::Them,
            TurnKind::Normal,
            "I heard the ending is kind of controversial. What did you think?",
        ),
        (
            6,
            DrillSpeaker::Me,
            TurnKind::Normal,
            "Honestly I liked it, but the last boss was way too easy.",
        ),
        (
            7,
            DrillSpeaker::Them,
            TurnKind::Quick,
            "Too easy? I died like ten times on that boss.",
        ),
        (
            8,
            DrillSpeaker::Me,
            TurnKind::Quick,
            "Maybe you just need a better build.",
        ),
        (
            9,
            DrillSpeaker::Them,
            TurnKind::Normal,
            "Fair enough, I was mostly using the starter weapons.",
        ),
        (10, DrillSpeaker::Me, TurnKind::Backchannel, "Yeah."),
        (
            11,
            DrillSpeaker::Them,
            TurnKind::Normal,
            "Anyway, are you joining the tournament next Friday?",
        ),
        (
            12,
            DrillSpeaker::Me,
            TurnKind::Normal,
            "I want to, but I need to check my work schedule first.",
        ),
        (
            13,
            DrillSpeaker::Them,
            TurnKind::Overlap,
            "No pressure, we can always find another player if you can't make it.",
        ),
        (
            14,
            DrillSpeaker::Me,
            TurnKind::Overlap,
            "Let me get back to you by Wednesday.",
        ),
        (
            15,
            DrillSpeaker::Them,
            TurnKind::Normal,
            "Sounds good, just send me a message on Discord.",
        ),
        (
            16,
            DrillSpeaker::Me,
            TurnKind::Backchannel,
            "Right, will do.",
        ),
    ];

    raw.into_iter()
        .map(|(turn, speaker, kind, text)| ScriptTurn {
            turn,
            speaker,
            kind,
            text: text.to_owned(),
        })
        .collect()
}

fn parse_args() -> Result<CliOptions, String> {
    let mut opts = CliOptions {
        fake: false,
        tts_check: false,
        out_dir: None,
        lc_mic_state: "unknown".to_owned(),
    };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--fake" => opts.fake = true,
            "--tts-check" => opts.tts_check = true,
            "--out-dir" => {
                let Some(val) = args.next() else {
                    return Err("--out-dir requires a directory path".to_owned());
                };
                opts.out_dir = Some(PathBuf::from(val));
            }
            "--lc-mic-state" => {
                let Some(val) = args.next() else {
                    return Err("--lc-mic-state requires a value (e.g. on|off|unknown)".to_owned());
                };
                opts.lc_mic_state = val;
            }
            "--help" | "-h" => {
                println!(
                    "사용법: mic-drill [--fake] [--tts-check] [--out-dir <경로>] [--lc-mic-state <on|off|unknown>]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("알 수 없는 인자: {other}")),
        }
    }
    Ok(opts)
}

fn default_out_dir() -> PathBuf {
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    let fmt =
        time::format_description::parse_borrowed::<2>("[year][month][day]-[hour][minute][second]");
    let stamp = fmt
        .ok()
        .and_then(|f| now.format(&f).ok())
        .unwrap_or_else(|| format!("{}", now.unix_timestamp()));
    std::env::temp_dir().join(format!("rtt-mic-drill-{stamp}"))
}

fn main() -> ExitCode {
    let opts = match parse_args() {
        Ok(o) => o,
        Err(msg) => {
            eprintln!("오류: {msg}");
            return ExitCode::from(2);
        }
    };

    if opts.tts_check {
        return match run_tts_dry_check() {
            Ok(bytes) => {
                println!("tts-check ok: synthesized {bytes}B WAV and deleted");
                ExitCode::SUCCESS
            }
            Err(e) => {
                eprintln!("tts-check failed: {e}");
                ExitCode::from(1)
            }
        };
    }

    let out_dir = opts.out_dir.unwrap_or_else(default_out_dir);
    let result = if opts.fake {
        run_fake_drill(&out_dir, &opts.lc_mic_state)
    } else {
        run_live_drill(&out_dir, &opts.lc_mic_state)
    };

    match result {
        Ok(()) => {
            // Print only the output directory path at completion (mic-plan 4.1 P-2).
            println!("{}", out_dir.display());
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("mic-drill 오류: {err}");
            ExitCode::from(1)
        }
    }
}

/// Synthesizes one English TTS WAV using PowerShell `System.Speech` without playing audio.
fn synthesize_tts_wav(text: &str, out_path: &Path) -> Result<(), String> {
    let escaped_text = text.replace('\'', "''");
    let escaped_path = out_path.to_string_lossy().replace('\'', "''");
    let ps_script = format!(
        "Add-Type -AssemblyName System.Speech; \
         $s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
         $en = $s.GetInstalledVoices() | Where-Object {{ $_.Enabled -and $_.VoiceInfo.Culture.TwoLetterISOLanguageName -eq 'en' }} | Select-Object -First 1; \
         if ($en) {{ $s.SelectVoice($en.VoiceInfo.Name) }}; \
         $s.Rate = 0; \
         $s.SetOutputToWaveFile('{escaped_path}'); \
         $s.Speak('{escaped_text}'); \
         $s.Dispose()"
    );

    let output = Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-Command", &ps_script])
        .output()
        .map_err(|e| format!("PowerShell 실행 실패: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("TTS 합성 실패: {}", stderr.trim()));
    }
    let len = fs::metadata(out_path)
        .map(|m| m.len())
        .map_err(|e| format!("생성된 WAV 확인 실패: {e}"))?;
    if len <= 44 {
        return Err(format!("생성된 WAV가 너무 작습니다 ({len}B)"));
    }
    Ok(())
}

fn run_tts_dry_check() -> Result<u64, String> {
    let tmp =
        std::env::temp_dir().join(format!("rtt-mic-drill-ttscheck-{}.wav", std::process::id()));
    struct Guard(PathBuf);
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = fs::remove_file(&self.0);
        }
    }
    let guard = Guard(tmp);
    synthesize_tts_wav("Hello, testing speech synthesis.", &guard.0)?;
    let len = fs::metadata(&guard.0)
        .map(|m| m.len())
        .map_err(|e| format!("메타데이터 오류: {e}"))?;
    Ok(len)
}

fn write_json_pretty<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    let data = serde_json::to_string_pretty(value).map_err(|e| format!("JSON 직렬화 오류: {e}"))?;
    fs::write(path, data).map_err(|e| format!("파일 쓰기 오류: {e}"))
}

fn write_jsonl_line<T: Serialize>(writer: &mut BufWriter<File>, value: &T) -> Result<(), String> {
    let line = serde_json::to_string(value).map_err(|e| format!("JSONL 직렬화 오류: {e}"))?;
    writeln!(writer, "{line}").map_err(|e| format!("JSONL 쓰기 오류: {e}"))?;
    writer.flush().map_err(|e| format!("JSONL flush 오류: {e}"))
}

/// Offline synthetic mode (`--fake`): generates all 3.4 files deterministically with zero
/// LiveCaptions/device/TTS interaction.
fn run_fake_drill(out_dir: &Path, lc_mic_state: &str) -> Result<(), String> {
    fs::create_dir_all(out_dir).map_err(|e| format!("출력 폴더 생성 실패: {e}"))?;
    let script = default_script();
    let params = SpeakerParams::default();
    let base_ms: i64 = Timestamp::now_utc().as_millis();

    write_json_pretty(&out_dir.join("script.json"), &script)?;

    let mut turns_w = BufWriter::new(
        File::create(out_dir.join("turns.jsonl"))
            .map_err(|e| format!("turns.jsonl 열기 실패: {e}"))?,
    );
    let mut act_w = BufWriter::new(
        File::create(out_dir.join("activity.jsonl"))
            .map_err(|e| format!("activity.jsonl 열기 실패: {e}"))?,
    );
    let mut cap_w = BufWriter::new(
        File::create(out_dir.join("captions.jsonl"))
            .map_err(|e| format!("captions.jsonl 열기 실패: {e}"))?,
    );

    let mut cursor_ms = base_ms;
    let mut turn_spans: Vec<(TurnRecord, &ScriptTurn)> = Vec::with_capacity(script.len());

    for turn in &script {
        let gap_ms = match turn.kind {
            TurnKind::Normal | TurnKind::Backchannel => 1_500,
            TurnKind::Quick => 300,
            TurnKind::Overlap => {
                if turn.turn == 14 {
                    -1_000
                } else {
                    1_500
                }
            }
        };
        let start = cursor_ms + gap_ms;
        let duration_ms = match turn.kind {
            TurnKind::Backchannel => 500,
            TurnKind::Quick => 1_400,
            _ => 2_200,
        };
        let end = start + duration_ms;
        cursor_ms = cursor_ms.max(end);

        let rec = TurnRecord {
            turn: turn.turn,
            speaker: turn.speaker,
            start,
            end,
        };
        write_jsonl_line(&mut turns_w, &rec)?;
        turn_spans.push((rec, turn));
    }

    let timeline_end = cursor_ms + 2_000;
    let mut t = base_ms + FRAME_MS;
    while t <= timeline_end {
        for source in [CaptureSource::SystemOutput, CaptureSource::Microphone] {
            let expected_speaker = match source {
                CaptureSource::SystemOutput => DrillSpeaker::Them,
                CaptureSource::Microphone => DrillSpeaker::Me,
            };
            let active = turn_spans.iter().any(|(rec, _)| {
                rec.speaker == expected_speaker && t > rec.start && (t - FRAME_MS) < rec.end
            });
            let floor_db = -72.0f32;
            let rms_db = if active { -28.0f32 } else { MIN_DB };
            let voiced = active;
            let row = ActivityRecord {
                source,
                at: t,
                rms_db,
                floor_db,
                voiced,
            };
            write_jsonl_line(&mut act_w, &row)?;
        }
        t += FRAME_MS;
    }

    // Emit synthetic SentenceUpdate records with ~600ms caption lag.
    for (idx, (rec, st)) in turn_spans.iter().enumerate() {
        let sid = SentenceId((idx + 1) as u64);
        let words: Vec<&str> = st.text.split_whitespace().collect();
        let half = (words.len() / 2).max(1);
        let partial_text = words[..half].join(" ");
        let partial = SentenceUpdate {
            id: sid,
            phase: Phase::Open,
            text: partial_text,
            at: Timestamp::from_millis(rec.start + 600),
        };
        write_jsonl_line(&mut cap_w, &partial)?;

        let closed = SentenceUpdate {
            id: sid,
            phase: Phase::Closed,
            text: st.text.clone(),
            at: Timestamp::from_millis(rec.end + 500),
        };
        write_jsonl_line(&mut cap_w, &closed)?;
    }

    let meta = DrillMeta {
        started_at: base_ms,
        mode: "fake".to_owned(),
        sources: SourcesMeta {
            system_output: SourceFormatMeta {
                sample_rate: Some(48_000),
                channels: Some(2),
            },
            microphone: SourceFormatMeta {
                sample_rate: Some(48_000),
                channels: Some(1),
            },
        },
        speaker_params: params,
        live_captions_mic_option: lc_mic_state.to_owned(),
        tool_commit: env!("MIC_DRILL_GIT_COMMIT").to_owned(),
    };
    write_json_pretty(&out_dir.join("meta.json"), &meta)?;
    Ok(())
}

/// Drop guard that cleans up temporary TTS WAV directory on exit (never keeps audio files).
struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Drop guard that restores terminal raw mode and exits alternate screen cleanly.
struct TerminalGuard;

impl TerminalGuard {
    fn enter() -> Result<Self, String> {
        terminal::enable_raw_mode().map_err(|e| format!("터미널 raw 모드 실패: {e}"))?;
        let mut stdout = io::stdout();
        execute!(stdout, terminal::EnterAlternateScreen, cursor::Hide)
            .map_err(|e| format!("화면 전환 실패: {e}"))?;
        Ok(Self)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        let mut stdout = io::stdout();
        let _ = execute!(stdout, cursor::Show, terminal::LeaveAlternateScreen);
        let _ = terminal::disable_raw_mode();
    }
}

struct LiveMicTracker {
    first_voiced_ms: AtomicI64,
    last_voiced_ms: AtomicI64,
}

impl LiveMicTracker {
    fn new() -> Self {
        Self {
            first_voiced_ms: AtomicI64::new(0),
            last_voiced_ms: AtomicI64::new(0),
        }
    }

    fn reset(&self) {
        self.first_voiced_ms.store(0, Ordering::SeqCst);
        self.last_voiced_ms.store(0, Ordering::SeqCst);
    }

    fn on_frame(&self, frame: ActivityFrame) {
        if frame.voiced {
            let at = frame.at.as_millis();
            let _ =
                self.first_voiced_ms
                    .compare_exchange(0, at, Ordering::SeqCst, Ordering::SeqCst);
            self.last_voiced_ms.store(at, Ordering::SeqCst);
        }
    }
}

fn draw_screen(
    turn_idx: usize,
    total: usize,
    heading: &str,
    prompt: &str,
    sub_note: &str,
    next_me_preview: Option<&str>,
) -> Result<(), String> {
    let mut out = io::stdout();
    execute!(out, terminal::Clear(ClearType::All), cursor::MoveTo(0, 0))
        .map_err(|e| format!("화면 그리기 오류: {e}"))?;

    write!(
        out,
        "RTT 마이크 화자 구분 대화 연습 (P-2)\r\n\
         진행: {turn_idx}/{total}   (Enter: 다음/건너뛰기 · q/Esc: 중단)\r\n\
         ------------------------------------------------------------\r\n\r\n\
         [{heading}]\r\n\r\n\
         {prompt}\r\n\r\n\
         {sub_note}\r\n"
    )
    .map_err(|e| format!("출력 오류: {e}"))?;

    if let Some(next_text) = next_me_preview {
        write!(
            out,
            "\r\n------------------------------------------------------------\r\n\
             다음 내 문장 미리 보기:\r\n\
             {next_text}\r\n"
        )
        .map_err(|e| format!("출력 오류: {e}"))?;
    }

    out.flush().map_err(|e| format!("flush 오류: {e}"))
}

enum UserKey {
    None,
    Skip,
    Abort,
}

fn poll_user_key(wait: Duration) -> UserKey {
    if event::poll(wait).unwrap_or(false) {
        if let Ok(Event::Key(ev)) = event::read() {
            if ev.kind == KeyEventKind::Press {
                return match ev.code {
                    KeyCode::Enter => UserKey::Skip,
                    KeyCode::Char('q') | KeyCode::Char('Q') | KeyCode::Esc => UserKey::Abort,
                    _ => UserKey::None,
                };
            }
        }
    }
    UserKey::None
}

fn run_live_drill(out_dir: &Path, lc_mic_state: &str) -> Result<(), String> {
    fs::create_dir_all(out_dir).map_err(|e| format!("출력 폴더 생성 실패: {e}"))?;
    let script = default_script();
    let params = SpeakerParams::default();
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);

    // Pre-synthesize TTS WAVs into a separate temp directory that is deleted on Drop.
    let tts_dir = TempDirGuard(
        std::env::temp_dir().join(format!("rtt-mic-drill-tts-{}", std::process::id())),
    );
    fs::create_dir_all(&tts_dir.0).map_err(|e| format!("TTS 임시 폴더 생성 실패: {e}"))?;
    let mut tts_paths: std::collections::HashMap<u32, PathBuf> = std::collections::HashMap::new();
    for turn in &script {
        if turn.speaker == DrillSpeaker::Them {
            let wav = tts_dir.0.join(format!("turn-{:02}.wav", turn.turn));
            synthesize_tts_wav(&turn.text, &wav)?;
            tts_paths.insert(turn.turn, wav);
        }
    }

    write_json_pretty(&out_dir.join("script.json"), &script)?;
    let mut turns_w = BufWriter::new(
        File::create(out_dir.join("turns.jsonl"))
            .map_err(|e| format!("turns.jsonl 열기 실패: {e}"))?,
    );
    let act_writer = Arc::new(Mutex::new(BufWriter::new(
        File::create(out_dir.join("activity.jsonl"))
            .map_err(|e| format!("activity.jsonl 열기 실패: {e}"))?,
    )));
    let cap_writer = Mutex::new(BufWriter::new(
        File::create(out_dir.join("captions.jsonl"))
            .map_err(|e| format!("captions.jsonl 열기 실패: {e}"))?,
    ));
    let cap_sink: CaptionSink = Box::new(move |event: CaptionEvent| {
        if let CaptionEvent::Sentence(update) = event {
            let mut guard = cap_writer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = write_jsonl_line(&mut guard, &update);
        }
    });

    let mic_tracker = Arc::new(LiveMicTracker::new());
    let obs_writer = Arc::clone(&act_writer);
    let obs_mic = Arc::clone(&mic_tracker);
    let meter = WasapiActivityMeter::new(params, Arc::clone(&clock)).with_frame_observer(Arc::new(
        move |source, frame| {
            if source == CaptureSource::Microphone {
                obs_mic.on_frame(frame);
            }
            let row = ActivityRecord {
                source,
                at: frame.at.as_millis(),
                rms_db: frame.rms_db,
                floor_db: frame.floor_db,
                voiced: frame.voiced,
            };
            let mut guard = obs_writer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            let _ = write_jsonl_line(&mut guard, &row);
        },
    ));

    let started_at = clock.now().as_millis();
    meter
        .start()
        .map_err(|e| format!("활동 계측기 시작 실패: {e}"))?;

    let stop_token = StopToken::new();
    let cap_cfg = LiveCaptionsConfig {
        hide_live_captions: false,
        ..LiveCaptionsConfig::default()
    };
    let cap_source: Box<dyn CaptionSource> = Box::new(LiveCaptionsSource::new(cap_cfg));
    let cap_stop = stop_token.clone();
    let cap_handle = thread::Builder::new()
        .name("mic-drill-captions".to_owned())
        .spawn(move || {
            cap_source.run(cap_sink, cap_stop);
        })
        .map_err(|e| format!("자막 스레드 시작 실패: {e}"))?;

    let meta = DrillMeta {
        started_at,
        mode: "live".to_owned(),
        sources: SourcesMeta {
            system_output: SourceFormatMeta {
                sample_rate: meter
                    .device_format(CaptureSource::SystemOutput)
                    .map(|v| v.0),
                channels: meter
                    .device_format(CaptureSource::SystemOutput)
                    .map(|v| v.1),
            },
            microphone: SourceFormatMeta {
                sample_rate: meter.device_format(CaptureSource::Microphone).map(|v| v.0),
                channels: meter.device_format(CaptureSource::Microphone).map(|v| v.1),
            },
        },
        speaker_params: params,
        live_captions_mic_option: lc_mic_state.to_owned(),
        tool_commit: env!("MIC_DRILL_GIT_COMMIT").to_owned(),
    };
    write_json_pretty(&out_dir.join("meta.json"), &meta)?;

    // User-participating drill uses volume 0.5 (mic-plan 4.2 AU-4).
    let mut player = RodioPlayer::with_volume(0.5);
    let _term_guard = TerminalGuard::enter()?;

    let mut aborted = false;
    let mut i = 0usize;
    while i < script.len() && !aborted {
        let turn = &script[i];
        let next_me = script[i + 1..]
            .iter()
            .find(|t| t.speaker == DrillSpeaker::Me)
            .map(|t| t.text.as_str());

        if i > 0 && turn.turn != 14 {
            let gap = match turn.kind {
                TurnKind::Quick => Duration::from_millis(300),
                _ => Duration::from_millis(1_500),
            };
            let wait_start = Instant::now();
            while wait_start.elapsed() < gap {
                match poll_user_key(Duration::from_millis(25)) {
                    UserKey::Abort => {
                        aborted = true;
                        break;
                    }
                    UserKey::Skip => break,
                    UserKey::None => {}
                }
            }
            if aborted {
                break;
            }
        }

        match turn.speaker {
            DrillSpeaker::Them => {
                let Some(wav_path) = tts_paths.get(&turn.turn) else {
                    return Err(format!("턴 {} TTS 파일 없음", turn.turn));
                };
                let media = player
                    .load(wav_path)
                    .map_err(|e| format!("TTS 로드 실패: {e}"))?;
                let dur_ms = media.duration_ms.unwrap_or(2_500);
                let is_overlap_setup = turn.turn == 13 && i + 1 < script.len();
                let mut overlap_prompted = false;

                draw_screen(
                    turn.turn as usize,
                    script.len(),
                    "상대 차례 (음성 재생 중)",
                    &turn.text,
                    "상대 음성을 듣고 다음 문장을 준비하세요.",
                    next_me,
                )?;

                let start_ms = clock.now().as_millis();
                player.play();

                while !player.is_finished() {
                    if is_overlap_setup && !overlap_prompted {
                        let rem = dur_ms.saturating_sub(player.position_ms());
                        if rem <= 1_000 {
                            overlap_prompted = true;
                            mic_tracker.reset();
                            let t14 = &script[i + 1];
                            draw_screen(
                                t14.turn as usize,
                                script.len(),
                                "내 차례 — 지금 읽으세요! (겹침 턴)",
                                &t14.text,
                                "지금 바로 영어로 읽어 주세요!",
                                None,
                            )?;
                        }
                    }
                    match poll_user_key(Duration::from_millis(25)) {
                        UserKey::Abort => {
                            aborted = true;
                            break;
                        }
                        UserKey::Skip => break,
                        UserKey::None => {}
                    }
                }
                let end_ms = clock.now().as_millis();
                player.unload();
                write_jsonl_line(
                    &mut turns_w,
                    &TurnRecord {
                        turn: turn.turn,
                        speaker: DrillSpeaker::Them,
                        start: start_ms,
                        end: end_ms,
                    },
                )?;
            }
            DrillSpeaker::Me => {
                if turn.turn != 14 {
                    mic_tracker.reset();
                    draw_screen(
                        turn.turn as usize,
                        script.len(),
                        "내 차례 — 영어로 읽어 주세요",
                        &turn.text,
                        "말이 끝나고 1초 조용하면 자동으로 넘어갑니다. (Enter: 건너뛰기)",
                        None,
                    )?;
                }
                let prompt_start_ms = clock.now().as_millis();
                loop {
                    let first = mic_tracker.first_voiced_ms.load(Ordering::SeqCst);
                    let last = mic_tracker.last_voiced_ms.load(Ordering::SeqCst);
                    let now_ms = clock.now().as_millis();
                    if first > 0 && now_ms.saturating_sub(last) >= 1_000 {
                        break;
                    }
                    match poll_user_key(Duration::from_millis(25)) {
                        UserKey::Abort => {
                            aborted = true;
                            break;
                        }
                        UserKey::Skip => break,
                        UserKey::None => {}
                    }
                }
                let first = mic_tracker.first_voiced_ms.load(Ordering::SeqCst);
                let last = mic_tracker.last_voiced_ms.load(Ordering::SeqCst);
                let now_ms = clock.now().as_millis();
                let (rec_start, rec_end) = if first > 0 && last >= first {
                    (first, last)
                } else {
                    (prompt_start_ms, now_ms)
                };
                write_jsonl_line(
                    &mut turns_w,
                    &TurnRecord {
                        turn: turn.turn,
                        speaker: DrillSpeaker::Me,
                        start: rec_start,
                        end: rec_end,
                    },
                )?;
            }
        }
        i += 1;
    }

    // Brief tail capture so final LiveCaptions sentence closes into captions.jsonl.
    if !aborted {
        thread::sleep(Duration::from_millis(1_500));
    }

    stop_token.stop();
    meter.stop();
    let _ = cap_handle.join();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn au4_fake_drill_writes_exact_3_4_schema_with_no_audio_files() {
        let dir = std::env::temp_dir().join(format!("rtt-mic-drill-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        run_fake_drill(&dir, "on").expect("fake drill succeeds");

        // Verify exact 5 files exist and NO audio files (.wav/.flac) were saved.
        let mut names: Vec<String> = fs::read_dir(&dir)
            .expect("read_dir")
            .filter_map(|e| e.ok())
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec![
                "activity.jsonl",
                "captions.jsonl",
                "meta.json",
                "script.json",
                "turns.jsonl",
            ]
        );

        // 1. script.json has all 16 turns.
        let script: Vec<ScriptTurn> = serde_json::from_str(
            &fs::read_to_string(dir.join("script.json")).expect("read script"),
        )
        .expect("parse script");
        assert_eq!(script.len(), 16);
        assert_eq!(script[0].speaker, DrillSpeaker::Them);
        assert_eq!(script[13].kind, TurnKind::Overlap);

        // 2. turns.jsonl has 16 lines with valid start < end.
        let turns: Vec<TurnRecord> = fs::read_to_string(dir.join("turns.jsonl"))
            .expect("read turns")
            .lines()
            .map(|l| serde_json::from_str(l).expect("parse turn"))
            .collect();
        assert_eq!(turns.len(), 16);
        for t in &turns {
            assert!(t.end > t.start);
        }
        // Turn 14 overlaps turn 13 (starts 1s before turn 13 ends).
        assert!(turns[13].start < turns[12].end);

        // 3. activity.jsonl has both sources at 20ms steps.
        let act_text = fs::read_to_string(dir.join("activity.jsonl")).expect("read activity");
        let acts: Vec<ActivityRecord> = act_text
            .lines()
            .map(|l| serde_json::from_str(l).expect("parse activity"))
            .collect();
        assert!(acts.len() > 200);
        assert!(acts
            .iter()
            .any(|a| a.source == CaptureSource::SystemOutput && a.voiced));
        assert!(acts
            .iter()
            .any(|a| a.source == CaptureSource::Microphone && a.voiced));

        // 4. captions.jsonl parses directly as rtt_core::SentenceUpdate.
        let caps: Vec<SentenceUpdate> = fs::read_to_string(dir.join("captions.jsonl"))
            .expect("read captions")
            .lines()
            .map(|l| serde_json::from_str(l).expect("parse SentenceUpdate"))
            .collect();
        assert_eq!(caps.len(), 32);

        // 5. meta.json parses cleanly and has no device/user name fields.
        let meta_raw = fs::read_to_string(dir.join("meta.json")).expect("read meta");
        let meta: DrillMeta = serde_json::from_str(&meta_raw).expect("parse meta");
        assert_eq!(meta.mode, "fake");
        assert_eq!(meta.live_captions_mic_option, "on");
        assert!(!meta_raw.contains("device_name"));
        assert!(!meta_raw.contains("username"));

        let _ = fs::remove_dir_all(&dir);
    }
}
