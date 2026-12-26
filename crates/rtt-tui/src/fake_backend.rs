//! Offline synthetic [`SessionBackend`] implementation for `rtt-tui --example tui-demo` and
//! deterministic S3b/M4 UI tests (docs/session-plan.md 5, docs/mic-plan.md MU-1..MU-9).
//!
//! Performs zero disk I/O, zero audio device access, and zero network calls.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use rtt_core::{
    CaptionLocale, Config, Destination, EntryState, KeyOrigin, Lang, ModelInfo, ModelKind,
    ModelPurpose, NotesExport, Price, Provider, ReviewDatabase, Speaker, Timestamp, UiUpdate,
};
use rtt_runtime::app::{ConsentProgress, LiveCaptionsAvailability};
use rtt_session_core::{
    AudioPos, CaptionLocaleState, KeyHint, LanguageStatus, Level, MicCaptionsState, MicMode,
    PlayerStatus, RecordingStatus, SessionBackend, SessionCommand, SessionId, SessionSummary,
    SessionUpdate, SettingsBackend, SettingsCommand, SettingsStatus, SettingsTask, SettingsUpdate,
    SonioxKeyHint, TranscriptLine, WorkMode,
};

use crate::onboarding::{ConsentSession, FirstRunCaptions};

/// Default simulated time step advanced on each [`SessionBackend::tick`] call (4 Hz = 250ms).
pub const FAKE_TICK_STEP_MS: u64 = 250;

#[derive(Debug, Clone)]
struct FakeSession {
    summary: SessionSummary,
    transcript: Vec<TranscriptLine>,
    external_path: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct FakeRecording {
    session_id: SessionId,
    name: String,
    part: u32,
    elapsed_ms: u64,
    phase: u64,
    with_mic_track: bool,
}

#[derive(Debug, Clone)]
struct FakePlayer {
    session_id: SessionId,
    title: String,
    duration_ms: Option<u64>,
    position_ms: u64,
    playing: bool,
    finished: bool,
    live_transcribing: bool,
}

/// Synthetic in-memory [`SessionBackend`] driving the S3b/M4 demo and UI tests without audio or files.
#[derive(Debug)]
pub struct FakeSessionBackend {
    mode: WorkMode,
    mic_mode: MicMode,
    caption_locale: CaptionLocaleState,
    installed_locales: Vec<CaptionLocale>,
    target_language: Lang,
    translate_me: bool,
    sessions: Vec<FakeSession>,
    active_session_id: Option<SessionId>,
    recording: Option<FakeRecording>,
    player: Option<FakePlayer>,
    next_session_seq: u32,
    tick_step_ms: u64,
}

impl Default for FakeSessionBackend {
    fn default() -> Self {
        Self::new_demo()
    }
}

impl FakeSessionBackend {
    /// Creates a demo backend pre-populated with synthetic recorded, external, and missing-media
    /// sessions (non-dialogue baseline, `mic_mode = Off`) so all S3b screens can be exercised offline.
    #[must_use]
    pub fn new_demo() -> Self {
        let base_ms = 1_795_521_600_000i64; // 2026-11-25T12:00:00Z
                                            // hangul-ok-begin: demo Korean translation samples (B-6, U-5)
        let recorded_lines = vec![
            TranscriptLine {
                sentence: 1,
                pos: AudioPos {
                    part: 1,
                    offset_ms: 0,
                },
                end_ms: Some(4_500),
                at: Timestamp::from_millis(base_ms),
                source: "Welcome everyone, let us review the terminal milestone today.".to_string(),
                translation: Some(
                    "모두 환영합니다, 오늘 터미널 마일스톤을 함께 점검해 보죠.".to_string(),
                ),
                speaker: None,
                lang: None,
                speaker_label: None,
            },
            TranscriptLine {
                sentence: 2,
                pos: AudioPos {
                    part: 1,
                    offset_ms: 5_000,
                },
                end_ms: Some(11_000),
                at: Timestamp::from_millis(base_ms + 5_000),
                source: "Recording and playback now share a single-threaded session state."
                    .to_string(),
                translation: Some(
                    "녹음과 재생이 이제 단일 스레드 세션 상태를 공유합니다.".to_string(),
                ),
                speaker: None,
                lang: None,
                speaker_label: None,
            },
            TranscriptLine {
                sentence: 3,
                pos: AudioPos {
                    part: 1,
                    offset_ms: 12_000,
                },
                end_ms: Some(18_500),
                at: Timestamp::from_millis(base_ms + 12_000),
                source: "You can press Space to pause or Enter on any sentence to jump."
                    .to_string(),
                translation: Some(
                    "Space로 일시정지하거나 문장에서 Enter를 눌러 그 시점으로 이동할 수 있습니다."
                        .to_string(),
                ),
                speaker: None,
                lang: None,
                speaker_label: None,
            },
            TranscriptLine {
                sentence: 4,
                pos: AudioPos {
                    part: 1,
                    offset_ms: 19_000,
                },
                end_ms: Some(26_000),
                at: Timestamp::from_millis(base_ms + 19_000),
                source: "Switch between Translate, Transcribe, and Record-only using F3."
                    .to_string(),
                translation: Some(
                    "F3으로 번역, 전사, 녹음만 모드를 바로 전환할 수 있습니다.".to_string(),
                ),
                speaker: None,
                lang: None,
                speaker_label: None,
            },
            TranscriptLine {
                sentence: 5,
                pos: AudioPos {
                    part: 1,
                    offset_ms: 27_000,
                },
                end_ms: Some(34_000),
                at: Timestamp::from_millis(base_ms + 27_000),
                source: "Everything in this demo runs offline with zero network calls.".to_string(),
                translation: Some(
                    "이 시연의 모든 기능은 네트워크 호출 없이 오프라인으로 동작합니다.".to_string(),
                ),
                speaker: None,
                lang: None,
                speaker_label: None,
            },
        ];
        // hangul-ok-end

        let recorded_id = SessionId("20261125-143000".to_string());
        let external_id = SessionId("20261125-110000".to_string());
        let missing_id = SessionId("20261124-091500".to_string());

        let sessions = vec![
            FakeSession {
                summary: SessionSummary {
                    id: recorded_id,
                    name: "Weekly product meeting".to_string(),
                    created_at: Timestamp::from_millis(base_ms + 9_000_000),
                    total_duration_ms: 35_000,
                    parts: 2,
                    lines: recorded_lines.len() as u32,
                    has_translation: true,
                    external: false,
                    missing_media: false,
                },
                transcript: recorded_lines,
                external_path: None,
            },
            FakeSession {
                summary: SessionSummary {
                    id: external_id,
                    name: "podcast-clip.mp3".to_string(),
                    created_at: Timestamp::from_millis(base_ms - 3_600_000),
                    total_duration_ms: 200_000,
                    parts: 1,
                    lines: 0,
                    has_translation: false,
                    external: true,
                    missing_media: false,
                },
                transcript: Vec::new(),
                external_path: Some(PathBuf::from("C:\\Audio\\podcast-clip.mp3")),
            },
            FakeSession {
                summary: SessionSummary {
                    id: missing_id,
                    name: "deleted-audio.wav".to_string(),
                    created_at: Timestamp::from_millis(base_ms - 90_000_000),
                    total_duration_ms: 105_000,
                    parts: 1,
                    lines: 2,
                    has_translation: true,
                    external: true,
                    missing_media: true,
                },
                transcript: Vec::new(),
                external_path: Some(PathBuf::from("C:\\Audio\\deleted-audio.wav")),
            },
        ];

        Self {
            mode: WorkMode::Translate,
            mic_mode: MicMode::Off,
            caption_locale: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed_locales: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
            target_language: Lang::Ko,
            translate_me: false,
            sessions,
            active_session_id: None,
            recording: None,
            player: None,
            next_session_seq: 1,
            tick_step_ms: FAKE_TICK_STEP_MS,
        }
    }

    /// Creates a demo backend configured with an initial [`MicMode`] and a dialogue session
    /// containing `Them`, `Me`, and `Unknown` lines (ending with a `Me` line) for M4 (MU-9).
    #[must_use]
    pub fn new_dialogue_demo(initial_mic: MicMode) -> Self {
        let mut backend = Self::new_demo();
        backend.mic_mode = initial_mic;

        let base_ms = 1_795_521_600_000i64;
        // hangul-ok-begin: demo Korean translation samples (B-6, U-5)
        let dialogue_lines = vec![
            TranscriptLine {
                sentence: 1,
                pos: AudioPos {
                    part: 1,
                    offset_ms: 0,
                },
                end_ms: Some(3_500),
                at: Timestamp::from_millis(base_ms),
                source: "Hey, welcome back to the stream. How was your weekend?".to_string(),
                translation: Some("안녕, 방송에 다시 온 걸 환영해. 주말은 어땠어?".to_string()),
                speaker: Some(Speaker::Them),
                lang: None,
                speaker_label: None,
            },
            TranscriptLine {
                sentence: 2,
                pos: AudioPos {
                    part: 1,
                    offset_ms: 4_000,
                },
                end_ms: Some(7_500),
                at: Timestamp::from_millis(base_ms + 4_000),
                source: "It was pretty good. I finally finished that new game.".to_string(),
                translation: None,
                speaker: Some(Speaker::Me),
                lang: None,
                speaker_label: None,
            },
            TranscriptLine {
                sentence: 3,
                pos: AudioPos {
                    part: 1,
                    offset_ms: 8_000,
                },
                end_ms: Some(11_500),
                at: Timestamp::from_millis(base_ms + 8_000),
                source: "I heard the ending is kind of controversial. What did you think?"
                    .to_string(),
                translation: Some("엔딩이 좀 호불호가 갈린다던데, 너는 어땠어?".to_string()),
                speaker: Some(Speaker::Unknown),
                lang: None,
                speaker_label: None,
            },
            TranscriptLine {
                sentence: 4,
                pos: AudioPos {
                    part: 1,
                    offset_ms: 12_000,
                },
                end_ms: Some(15_500),
                at: Timestamp::from_millis(base_ms + 12_000),
                source: "Too easy? I died like ten times on that boss.".to_string(),
                translation: Some("너무 쉽다고? 난 그 보스에서 열 번은 죽었는데.".to_string()),
                speaker: Some(Speaker::Them),
                lang: None,
                speaker_label: None,
            },
            TranscriptLine {
                sentence: 5,
                pos: AudioPos {
                    part: 1,
                    offset_ms: 16_000,
                },
                end_ms: Some(19_000),
                at: Timestamp::from_millis(base_ms + 16_000),
                source: "Maybe you just need a better build.".to_string(),
                translation: None,
                speaker: Some(Speaker::Me),
                lang: None,
                speaker_label: None,
            },
        ];
        // hangul-ok-end

        backend.sessions.insert(
            0,
            FakeSession {
                summary: SessionSummary {
                    id: SessionId("20261126-dialogue".to_string()),
                    name: "Interactive demo session".to_string(),
                    created_at: Timestamp::from_millis(base_ms + 18_000_000),
                    total_duration_ms: 20_000,
                    parts: 1,
                    lines: dialogue_lines.len() as u32,
                    has_translation: true,
                    external: false,
                    missing_media: false,
                },
                transcript: dialogue_lines,
                external_path: None,
            },
        );
        backend
    }

    fn summaries(&self) -> Vec<SessionSummary> {
        self.sessions.iter().map(|s| s.summary.clone()).collect()
    }

    fn mic_captions_state(&self) -> MicCaptionsState {
        if self.mic_mode.captions() && self.mode.captions() && self.player.is_none() {
            MicCaptionsState::On
        } else {
            MicCaptionsState::Off
        }
    }

    fn mic_update(&self) -> SessionUpdate {
        SessionUpdate::Mic {
            mode: self.mic_mode,
            captions: self.mic_captions_state(),
        }
    }

    fn languages_update(&self) -> SessionUpdate {
        SessionUpdate::Languages(LanguageStatus {
            caption: self.caption_locale.clone(),
            installed: self.installed_locales.clone(),
            target: self.target_language,
        })
    }

    fn recording_status(&self) -> RecordingStatus {
        match &self.recording {
            None => RecordingStatus::Idle,
            Some(rec) => {
                let level = synthetic_level(rec.phase);
                let mic_level = rec.with_mic_track.then(|| synthetic_mic_level(rec.phase));
                RecordingStatus::Active {
                    session: rec.session_id.clone(),
                    name: rec.name.clone(),
                    part: rec.part,
                    elapsed_ms: rec.elapsed_ms,
                    level,
                    mic_level,
                }
            }
        }
    }

    fn player_status(&self) -> PlayerStatus {
        match &self.player {
            None => PlayerStatus::Closed,
            Some(pl) => {
                let current_line = self
                    .sessions
                    .iter()
                    .find(|s| s.summary.id == pl.session_id)
                    .and_then(|s| compute_current_line(&s.transcript, pl.position_ms));
                PlayerStatus::Open {
                    session: pl.session_id.clone(),
                    title: pl.title.clone(),
                    duration_ms: pl.duration_ms,
                    position_ms: pl.position_ms,
                    playing: pl.playing,
                    finished: pl.finished,
                    current_line,
                    live_transcribing: pl.live_transcribing,
                }
            }
        }
    }

    fn stop_recording_internal(&mut self) -> Vec<SessionUpdate> {
        let Some(rec) = self.recording.take() else {
            return Vec::new();
        };
        if let Some(session) = self
            .sessions
            .iter_mut()
            .find(|s| s.summary.id == rec.session_id)
        {
            session.summary.total_duration_ms = session
                .summary
                .total_duration_ms
                .saturating_add(rec.elapsed_ms);
            session.summary.parts = session.summary.parts.max(rec.part);
        }
        vec![
            SessionUpdate::Recording(RecordingStatus::Idle),
            SessionUpdate::List(self.summaries()),
        ]
    }

    fn start_new_session_recording(&mut self) -> Vec<SessionUpdate> {
        let seq = self.next_session_seq;
        self.next_session_seq = self.next_session_seq.saturating_add(1);
        let id = SessionId(format!("20261125-demo-{seq:02}"));
        let name = format!("Recording-{seq:02}");
        let created = Timestamp::now_utc();
        self.sessions.insert(
            0,
            FakeSession {
                summary: SessionSummary {
                    id: id.clone(),
                    name: name.clone(),
                    created_at: created,
                    total_duration_ms: 0,
                    parts: 1,
                    lines: 0,
                    has_translation: false,
                    external: false,
                    missing_media: false,
                },
                transcript: Vec::new(),
                external_path: None,
            },
        );
        self.active_session_id = Some(id.clone());
        self.recording = Some(FakeRecording {
            session_id: id,
            name,
            part: 1,
            elapsed_ms: 0,
            phase: 0,
            with_mic_track: self.mic_mode.records(),
        });
        vec![
            SessionUpdate::List(self.summaries()),
            SessionUpdate::Recording(self.recording_status()),
        ]
    }

    fn open_session_by_id(&mut self, id: &SessionId) -> Vec<SessionUpdate> {
        if self.recording.is_some() {
            return vec![SessionUpdate::Notice(
                "Cannot play while recording".to_string(),
            )];
        }
        let Some(session) = self.sessions.iter().find(|s| s.summary.id == *id) else {
            return vec![SessionUpdate::Error("Session not found".to_string())];
        };
        if session.summary.missing_media {
            return vec![SessionUpdate::Error(
                "Original audio file not found.".to_string(),
            )];
        }
        let live_transcribing = session.transcript.is_empty() && self.mode.captions();
        let duration_ms = Some(session.summary.total_duration_ms.max(30_000));
        let transcript = session.transcript.clone();
        self.player = Some(FakePlayer {
            session_id: session.summary.id.clone(),
            title: session.summary.name.clone(),
            duration_ms,
            position_ms: 0,
            playing: false,
            finished: false,
            live_transcribing,
        });
        vec![
            self.mic_update(),
            SessionUpdate::Transcript(transcript),
            SessionUpdate::Player(self.player_status()),
        ]
    }

    fn apply_mic_mode(&mut self, next: MicMode) -> Vec<SessionUpdate> {
        let prev_records = self.mic_mode.records();
        self.mic_mode = next;
        let mut out = vec![self.mic_update()];

        // MS-6: when recording and `records()` toggles, roll over to a new part in the same session.
        if let Some(ref mut rec) = self.recording {
            let next_records = self.mic_mode.records();
            if prev_records != next_records {
                if let Some(session) = self
                    .sessions
                    .iter_mut()
                    .find(|s| s.summary.id == rec.session_id)
                {
                    session.summary.total_duration_ms = session
                        .summary
                        .total_duration_ms
                        .saturating_add(rec.elapsed_ms);
                    let next_part = rec.part.saturating_add(1);
                    session.summary.parts = session.summary.parts.max(next_part);
                    rec.part = next_part;
                } else {
                    rec.part = rec.part.saturating_add(1);
                }
                rec.elapsed_ms = 0;
                rec.with_mic_track = next_records;
                out.push(SessionUpdate::List(self.summaries()));
                out.push(SessionUpdate::Recording(self.recording_status()));
                out.push(SessionUpdate::Notice(
                    "Mic settings changed; recording continues in a new part".to_string(),
                ));
            }
        }
        out
    }
}

impl SessionBackend for FakeSessionBackend {
    fn handle(&mut self, cmd: SessionCommand) -> Vec<SessionUpdate> {
        match cmd {
            SessionCommand::SetMode(mode) => {
                self.mode = mode;
                vec![SessionUpdate::Mode(self.mode), self.mic_update()]
            }
            SessionCommand::CycleMode => {
                self.mode = self.mode.next();
                vec![SessionUpdate::Mode(self.mode), self.mic_update()]
            }
            SessionCommand::SetMic(mic) => self.apply_mic_mode(mic),
            SessionCommand::CycleMic => {
                let next = self.mic_mode.next();
                self.apply_mic_mode(next)
            }
            SessionCommand::SetCaptionLocale(loc) => {
                if !self.installed_locales.contains(&loc) {
                    return vec![SessionUpdate::Error(format!(
                        "{} speech language pack is not installed on this PC",
                        loc.label()
                    ))];
                }
                self.caption_locale = CaptionLocaleState::Set(loc);
                vec![self.languages_update()]
            }
            SessionCommand::SetTarget(lang) => {
                self.target_language = lang;
                vec![self.languages_update()]
            }
            SessionCommand::SetTranslateMe(enabled) => {
                self.translate_me = enabled;
                vec![SessionUpdate::TranslateMe(self.translate_me)]
            }
            SessionCommand::ToggleRecording => {
                if self.player.is_some() {
                    return vec![SessionUpdate::Notice(
                        "Cannot record during playback".to_string(),
                    )];
                }
                if self.recording.is_some() {
                    self.stop_recording_internal()
                } else if let Some(active_id) = self.active_session_id.clone() {
                    if let Some(session) = self
                        .sessions
                        .iter_mut()
                        .find(|s| s.summary.id == active_id && !s.summary.external)
                    {
                        let next_part = session.summary.parts.saturating_add(1);
                        session.summary.parts = next_part;
                        self.recording = Some(FakeRecording {
                            session_id: session.summary.id.clone(),
                            name: session.summary.name.clone(),
                            part: next_part,
                            elapsed_ms: 0,
                            phase: 0,
                            with_mic_track: self.mic_mode.records(),
                        });
                        vec![
                            SessionUpdate::List(self.summaries()),
                            SessionUpdate::Recording(self.recording_status()),
                        ]
                    } else {
                        self.start_new_session_recording()
                    }
                } else {
                    self.start_new_session_recording()
                }
            }
            SessionCommand::NewSession => {
                if self.recording.is_some() {
                    let mut out = self.stop_recording_internal();
                    out.extend(self.start_new_session_recording());
                    out
                } else {
                    self.active_session_id = None;
                    vec![SessionUpdate::Notice("New session ready.".to_string())]
                }
            }
            SessionCommand::ContinueSession(id) => {
                if self.player.is_some() {
                    return vec![SessionUpdate::Notice(
                        "Cannot record during playback".to_string(),
                    )];
                }
                let Some(idx) = self.sessions.iter().position(|s| s.summary.id == id) else {
                    return vec![SessionUpdate::Error("Session not found".to_string())];
                };
                if self.sessions[idx].summary.external {
                    return vec![SessionUpdate::Notice(
                        "Cannot continue recording in an external file session.".to_string(),
                    )];
                }
                let mut out = self.stop_recording_internal();
                let session = &mut self.sessions[idx];
                let next_part = session.summary.parts.saturating_add(1);
                session.summary.parts = next_part;
                self.active_session_id = Some(session.summary.id.clone());
                self.recording = Some(FakeRecording {
                    session_id: session.summary.id.clone(),
                    name: session.summary.name.clone(),
                    part: next_part,
                    elapsed_ms: 0,
                    phase: 0,
                    with_mic_track: self.mic_mode.records(),
                });
                out.push(SessionUpdate::List(self.summaries()));
                out.push(SessionUpdate::Recording(self.recording_status()));
                out
            }
            SessionCommand::RefreshList => vec![SessionUpdate::List(self.summaries())],
            SessionCommand::Rename { id, name } => {
                let trimmed = name.trim();
                if trimmed.is_empty() {
                    return Vec::new();
                }
                if let Some(session) = self.sessions.iter_mut().find(|s| s.summary.id == id) {
                    session.summary.name = trimmed.to_string();
                }
                if let Some(ref mut rec) = self.recording {
                    if rec.session_id == id {
                        rec.name = trimmed.to_string();
                    }
                }
                if let Some(ref mut pl) = self.player {
                    if pl.session_id == id {
                        pl.title = trimmed.to_string();
                    }
                }
                let mut out = vec![SessionUpdate::List(self.summaries())];
                if self.recording.is_some() {
                    out.push(SessionUpdate::Recording(self.recording_status()));
                }
                if self.player.is_some() {
                    out.push(SessionUpdate::Player(self.player_status()));
                }
                out
            }
            SessionCommand::Trash(id) => {
                if self.recording.as_ref().is_some_and(|r| r.session_id == id)
                    || self.player.as_ref().is_some_and(|p| p.session_id == id)
                {
                    return vec![SessionUpdate::Notice(
                        "Cannot delete a session while recording or playing.".to_string(),
                    )];
                }
                let before = self.sessions.len();
                self.sessions.retain(|s| s.summary.id != id);
                if self.active_session_id.as_ref() == Some(&id) {
                    self.active_session_id = None;
                }
                if self.sessions.len() != before {
                    vec![
                        SessionUpdate::List(self.summaries()),
                        SessionUpdate::Notice("Session moved to trash.".to_string()),
                    ]
                } else {
                    Vec::new()
                }
            }
            SessionCommand::OpenSession(id) => self.open_session_by_id(&id),
            SessionCommand::OpenFile(path) => {
                if self.recording.is_some() {
                    return vec![SessionUpdate::Notice(
                        "Cannot play while recording".to_string(),
                    )];
                }
                if let Some(existing_id) = self
                    .sessions
                    .iter()
                    .find(|s| s.external_path.as_ref() == Some(&path))
                    .map(|s| s.summary.id.clone())
                {
                    return self.open_session_by_id(&existing_id);
                }

                let seq = self.next_session_seq;
                self.next_session_seq = self.next_session_seq.saturating_add(1);
                let id = SessionId(format!("20261125-ext-{seq:02}"));
                let title = path
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "external-audio".to_string());
                self.sessions.insert(
                    0,
                    FakeSession {
                        summary: SessionSummary {
                            id: id.clone(),
                            name: title,
                            created_at: Timestamp::now_utc(),
                            total_duration_ms: 120_000,
                            parts: 1,
                            lines: 0,
                            has_translation: false,
                            external: true,
                            missing_media: false,
                        },
                        transcript: Vec::new(),
                        external_path: Some(path),
                    },
                );
                let mut out = vec![SessionUpdate::List(self.summaries())];
                out.extend(self.open_session_by_id(&id));
                out
            }
            SessionCommand::ClosePlayer => {
                if self.player.take().is_some() {
                    vec![
                        self.mic_update(),
                        SessionUpdate::Player(PlayerStatus::Closed),
                    ]
                } else {
                    Vec::new()
                }
            }
            SessionCommand::PlayPause => {
                let Some(ref mut pl) = self.player else {
                    return Vec::new();
                };
                if pl.playing {
                    pl.playing = false;
                } else {
                    if pl.finished {
                        pl.position_ms = 0;
                        pl.finished = false;
                    }
                    pl.playing = true;
                }
                vec![SessionUpdate::Player(self.player_status())]
            }
            SessionCommand::SeekBy(delta_ms) => {
                let Some(ref mut pl) = self.player else {
                    return Vec::new();
                };
                let target = if delta_ms >= 0 {
                    pl.position_ms.saturating_add(delta_ms as u64)
                } else {
                    pl.position_ms.saturating_sub(delta_ms.unsigned_abs())
                };
                let clamped = pl.duration_ms.map_or(target, |d| target.min(d));
                pl.position_ms = clamped;
                pl.finished = pl.duration_ms.is_some_and(|d| clamped >= d);
                if pl.finished {
                    pl.playing = false;
                }
                vec![SessionUpdate::Player(self.player_status())]
            }
            SessionCommand::SeekTo(target_ms) => {
                let Some(ref mut pl) = self.player else {
                    return Vec::new();
                };
                let clamped = pl.duration_ms.map_or(target_ms, |d| target_ms.min(d));
                pl.position_ms = clamped;
                pl.finished = pl.duration_ms.is_some_and(|d| clamped >= d);
                if pl.finished {
                    pl.playing = false;
                }
                vec![SessionUpdate::Player(self.player_status())]
            }
            SessionCommand::SeekToLine(idx) => {
                let Some(session_id) = self.player.as_ref().map(|p| p.session_id.clone()) else {
                    return Vec::new();
                };
                let target_ms = self
                    .sessions
                    .iter()
                    .find(|s| s.summary.id == session_id)
                    .and_then(|s| s.transcript.get(idx))
                    .map(|line| line.pos.offset_ms);
                let Some(ms) = target_ms else {
                    return Vec::new();
                };
                if let Some(ref mut pl) = self.player {
                    let clamped = pl.duration_ms.map_or(ms, |d| ms.min(d));
                    pl.position_ms = clamped;
                    pl.finished = false;
                }
                vec![SessionUpdate::Player(self.player_status())]
            }
        }
    }

    fn on_ui_update(&mut self, update: &UiUpdate) -> Vec<SessionUpdate> {
        let UiUpdate::EntryUpsert(entry) = update else {
            return Vec::new();
        };
        if !matches!(entry.state, EntryState::Done | EntryState::Failed) {
            return Vec::new();
        }

        // Timeline exists only while recording OR while player is live_transcribing (C-6).
        let (target_session_id, pos, emit_upsert) = if let Some(ref rec) = self.recording {
            (
                rec.session_id.clone(),
                AudioPos {
                    part: rec.part,
                    offset_ms: rec.elapsed_ms,
                },
                false,
            )
        } else if let Some(ref pl) = self.player {
            if !pl.live_transcribing {
                return Vec::new();
            }
            (
                pl.session_id.clone(),
                AudioPos {
                    part: 1,
                    offset_ms: pl.position_ms,
                },
                true,
            )
        } else {
            return Vec::new();
        };

        let line = TranscriptLine {
            sentence: entry.id.0,
            pos,
            end_ms: Some(pos.offset_ms),
            at: entry.at,
            source: entry.source.clone(),
            translation: if entry.state == EntryState::Done && self.mode.translation() {
                entry.translation.clone()
            } else {
                None
            },
            speaker: entry.speaker,
            lang: entry.lang,
            speaker_label: None,
        };

        if let Some(session) = self
            .sessions
            .iter_mut()
            .find(|s| s.summary.id == target_session_id)
        {
            if let Some(existing) = session
                .transcript
                .iter_mut()
                .find(|t| t.sentence == line.sentence)
            {
                *existing = line.clone();
            } else {
                session.transcript.push(line.clone());
                session
                    .transcript
                    .sort_by_key(|t| (t.pos.part, t.pos.offset_ms, t.sentence));
            }
            session.summary.lines = session.transcript.len() as u32;
            session.summary.has_translation =
                session.transcript.iter().any(|t| t.translation.is_some());
        }

        let mut out = vec![SessionUpdate::List(self.summaries())];
        if emit_upsert {
            out.push(SessionUpdate::TranscriptUpsert(line));
            out.push(SessionUpdate::Player(self.player_status()));
        }
        out
    }

    fn tick(&mut self) -> Vec<SessionUpdate> {
        let step = self.tick_step_ms;
        if let Some(ref mut rec) = self.recording {
            rec.elapsed_ms = rec.elapsed_ms.saturating_add(step);
            rec.phase = rec.phase.wrapping_add(1);
            return vec![SessionUpdate::Recording(self.recording_status())];
        }
        if let Some(ref mut pl) = self.player {
            if !pl.playing {
                return Vec::new();
            }
            let next_pos = pl.position_ms.saturating_add(step);
            if let Some(dur) = pl.duration_ms {
                if next_pos >= dur {
                    pl.position_ms = dur;
                    pl.playing = false;
                    pl.finished = true;
                } else {
                    pl.position_ms = next_pos;
                }
            } else {
                pl.position_ms = next_pos;
            }
            return vec![SessionUpdate::Player(self.player_status())];
        }
        Vec::new()
    }

    fn wants_tick(&self) -> bool {
        self.recording.is_some() || self.player.as_ref().is_some_and(|p| p.playing)
    }

    fn snapshot(&self) -> Vec<SessionUpdate> {
        vec![
            SessionUpdate::Mode(self.mode),
            self.mic_update(),
            self.languages_update(),
            SessionUpdate::TranslateMe(self.translate_me),
            SessionUpdate::Recording(self.recording_status()),
            SessionUpdate::List(self.summaries()),
            SessionUpdate::Player(self.player_status()),
        ]
    }

    fn shutdown(&mut self) -> Vec<SessionUpdate> {
        let mut out = self.stop_recording_internal();
        if self.player.take().is_some() {
            out.push(SessionUpdate::Player(PlayerStatus::Closed));
        }
        out
    }
}

fn synthetic_level(phase: u64) -> Level {
    // Linear RMS values spanning roughly -50 to -20 dBFS for the dBFS bar meter.
    const WAVE: [f32; 8] = [0.004, 0.010, 0.032, 0.018, 0.100, 0.045, 0.008, 0.016];
    let rms = WAVE[(phase as usize) % WAVE.len()];
    let peak = (rms * 1.6).min(1.0);
    Level { peak, rms }
}

fn synthetic_mic_level(phase: u64) -> Level {
    // Linear RMS values spanning roughly -50 to -20 dBFS, out of phase with system audio.
    const WAVE: [f32; 8] = [0.0032, 0.025, 0.007, 0.0035, 0.016, 0.070, 0.006, 0.0045];
    let rms = WAVE[(phase as usize) % WAVE.len()];
    let peak = (rms * 1.6).min(1.0);
    Level { peak, rms }
}

fn compute_current_line(lines: &[TranscriptLine], position_ms: u64) -> Option<usize> {
    lines.iter().rposition(|l| l.pos.offset_ms <= position_ms)
}

/// Synthetic in-memory [`SettingsBackend`] for deterministic T-1..T-5 tests and offline demos
/// (`W6-onboard.md`). Never performs network, disk, or credential-store I/O.
#[derive(Debug)]
pub struct FakeSettingsBackend {
    status: SettingsStatus,
    cli_sessions: Vec<rtt_core::CliSessionCandidate>,
    chat_models: Vec<ModelInfo>,
    speech_models: Vec<ModelInfo>,
    probe_latency_ms: u64,
    list_error: Option<String>,
    probe_error: Option<String>,
    apply_error: Option<String>,
    save_notes_error: Option<String>,
    env_fallback_key: Option<KeyHint>,
    destinations: Vec<Destination>,
    destination_problems: Vec<String>,
    review_databases: Vec<ReviewDatabase>,
    review_db_problems: Vec<String>,
    review_db_error: Option<String>,
    pending_provider: Option<Provider>,
    pending_base_url: Option<String>,
    pending_last4: Option<String>,
    pending_translate: Option<String>,
    pending_reply: Option<String>,
    pending_notes: Option<String>,
    commands: Vec<SettingsCommand>,
    queue: Vec<SettingsUpdate>,
}

impl FakeSettingsBackend {
    /// Populate the deterministic offline session list.
    pub fn set_cli_sessions(&mut self, sessions: Vec<rtt_core::CliSessionCandidate>) {
        self.cli_sessions = sessions;
    }

    /// Creates a synthetic settings backend with a default sample OpenAI model catalog.
    #[must_use]
    pub fn with_status(status: SettingsStatus) -> Self {
        let chat_models = vec![
            ModelInfo {
                id: "gpt-5.4-mini".to_string(),
                kind: ModelKind::Chat,
                price: Some(Price {
                    input: 0.75,
                    cached_input: 0.075,
                    output: 4.50,
                }),
                suggested: true,
            },
            ModelInfo {
                id: "gpt-5.4-nano".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
            ModelInfo {
                id: "gpt-5-mini".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
            ModelInfo {
                id: "gpt-4.1-mini".to_string(),
                kind: ModelKind::Chat,
                price: None,
                suggested: false,
            },
        ];
        let speech_models = vec![ModelInfo {
            id: "whisper-1".to_string(),
            kind: ModelKind::Speech,
            price: None,
            suggested: false,
        }];
        Self {
            status,
            chat_models,
            speech_models,
            probe_latency_ms: 800,
            list_error: None,
            probe_error: None,
            apply_error: None,
            save_notes_error: None,
            env_fallback_key: None,
            destinations: Vec::new(),
            destination_problems: Vec::new(),
            cli_sessions: Vec::new(),
            review_databases: Vec::new(),
            review_db_problems: Vec::new(),
            review_db_error: None,
            pending_provider: None,
            pending_base_url: None,
            pending_last4: None,
            pending_translate: None,
            pending_reply: None,
            pending_notes: None,
            commands: Vec::new(),
            queue: Vec::new(),
        }
    }

    /// Creates a synthetic settings backend with no configured key (triggers Step 2 in first-run).
    #[must_use]
    pub fn without_key() -> Self {
        let cfg = Config::default();
        Self::with_status(SettingsStatus {
            provider: Provider::OpenAi,
            base_url: cfg.effective_api_base(),
            key: None,
            translate_model: cfg.translate_model,
            reply_backend: rtt_core::ReplyBackend::Api,
            reply_model: cfg.reply_model,
            notes_enabled: cfg.notes_enabled,
            notes_model: cfg.notes_model,
            notes_export: cfg.notes_export,
            notes_review: cfg.notes_review,
            soniox_key: None,
            soniox_native_translate: cfg.soniox_native_translate,
        })
    }

    /// Creates a synthetic settings backend with a stored OpenAI key (`…f2a9`).
    #[must_use]
    pub fn with_stored_key() -> Self {
        let cfg = Config::default();
        Self::with_status(SettingsStatus {
            provider: Provider::OpenAi,
            base_url: cfg.effective_api_base(),
            key: Some(KeyHint {
                provider: Provider::OpenAi,
                last4: "f2a9".to_string(),
                origin: KeyOrigin::Stored,
            }),
            translate_model: cfg.translate_model,
            reply_backend: rtt_core::ReplyBackend::Api,
            reply_model: cfg.reply_model,
            notes_enabled: cfg.notes_enabled,
            notes_model: cfg.notes_model,
            notes_export: cfg.notes_export,
            notes_review: cfg.notes_review,
            soniox_key: None,
            soniox_native_translate: cfg.soniox_native_translate,
        })
    }

    /// Overrides the simulated probe latency in milliseconds.
    #[must_use]
    pub fn with_probe_latency_ms(mut self, ms: u64) -> Self {
        self.probe_latency_ms = ms;
        self
    }

    /// Configures an environment-variable key fallback used after `RemoveKey`.
    pub fn set_env_fallback_key(&mut self, fallback: Option<KeyHint>) {
        self.env_fallback_key = fallback;
    }

    /// Configures synthetic export destinations and non-selectable problem lines returned by
    /// `SettingsCommand::ListDestinations` (`notes-plan` N-U5).
    #[must_use]
    pub fn with_destinations(
        mut self,
        destinations: Vec<Destination>,
        problems: Vec<String>,
    ) -> Self {
        self.destinations = destinations;
        self.destination_problems = problems;
        self
    }

    /// Configures synthetic Notion review databases and problem lines returned by
    /// `SettingsCommand::ListReviewDatabases` (`review-plan` R-19, RT-7).
    #[must_use]
    pub fn with_review_databases(
        mut self,
        databases: Vec<ReviewDatabase>,
        problems: Vec<String>,
    ) -> Self {
        self.review_databases = databases;
        self.review_db_problems = problems;
        self
    }

    /// Returns all [`SettingsCommand`]s received so far.
    #[must_use]
    pub fn commands(&self) -> &[SettingsCommand] {
        &self.commands
    }
}

impl SettingsBackend for FakeSettingsBackend {
    fn send(&mut self, cmd: SettingsCommand) {
        self.commands.push(cmd.clone());
        match cmd {
            SettingsCommand::SubmitKey {
                key,
                provider,
                base_url,
            } => {
                self.queue.push(SettingsUpdate::Busy(SettingsTask::Listing));
                if let Some(ref reason) = self.list_error {
                    self.queue.push(SettingsUpdate::Failed {
                        task: SettingsTask::Listing,
                        reason: reason.clone(),
                    });
                    return;
                }
                let resolved = provider
                    .or_else(|| Provider::detect(key.expose()))
                    .unwrap_or(Provider::OpenAi);
                let resolved_base = if resolved == Provider::Custom {
                    base_url.unwrap_or_default()
                } else {
                    resolved.base_url().unwrap_or_default().to_string()
                };
                let last4 = key.last4();
                self.pending_provider = Some(resolved);
                self.pending_base_url = Some(resolved_base);
                self.pending_last4 = Some(last4.clone());
                self.pending_translate = None;
                self.pending_reply = None;
                self.pending_notes = None;
                self.queue.push(SettingsUpdate::Models {
                    provider: resolved,
                    last4,
                    pending: true,
                    chat: self.chat_models.clone(),
                    speech: self.speech_models.clone(),
                });
            }
            SettingsCommand::ListCliSessions {
                tab,
                offset,
                limit,
                refresh,
            } => {
                let offset = if refresh { 0 } else { offset };
                let rows: Vec<_> = self
                    .cli_sessions
                    .iter()
                    .filter(|s| match tab.agent() {
                        Some(agent) => s.agent == agent,
                        None => s.stackbite_seat.is_some(),
                    })
                    .collect();
                let seat_tags = (tab.agent().is_none() && offset == 0).then(|| {
                    rows.iter()
                        .filter_map(|s| {
                            Some((s.agent, s.session_id.clone(), s.stackbite_seat.clone()?))
                        })
                        .collect()
                });
                let total = rows.len();
                let start = offset.min(total);
                let end = start.saturating_add(limit).min(total);
                self.queue
                    .push(SettingsUpdate::Busy(SettingsTask::ListingCliSessions));
                self.queue
                    .push(SettingsUpdate::CliSessions(rtt_core::CliSessionPage {
                        tab,
                        offset,
                        next_offset: end,
                        items: rows[start..end].iter().copied().cloned().collect(),
                        total,
                        has_more: end < total,
                        problems: vec![],
                        seat_tags,
                    }));
            }
            SettingsCommand::SetReplyBackend(backend) => {
                self.status.reply_backend = backend;
                self.queue.push(SettingsUpdate::Status(self.status.clone()));
            }
            SettingsCommand::Refresh => {
                self.queue.push(SettingsUpdate::Busy(SettingsTask::Listing));
                if let Some(ref reason) = self.list_error {
                    self.queue.push(SettingsUpdate::Failed {
                        task: SettingsTask::Listing,
                        reason: reason.clone(),
                    });
                    return;
                }
                let last4 = self
                    .status
                    .key
                    .as_ref()
                    .map(|k| k.last4.clone())
                    .unwrap_or_else(|| "****".to_string());
                self.queue.push(SettingsUpdate::Models {
                    provider: self.status.provider,
                    last4,
                    pending: false,
                    chat: self.chat_models.clone(),
                    speech: self.speech_models.clone(),
                });
            }
            SettingsCommand::Choose { purpose, model } => {
                if purpose == ModelPurpose::Notes && model.trim().is_empty() {
                    self.pending_notes = Some(String::new());
                    self.queue.push(SettingsUpdate::Probed {
                        purpose,
                        model: String::new(),
                        latency_ms: 0,
                    });
                    return;
                }
                self.queue
                    .push(SettingsUpdate::Busy(SettingsTask::Probing(purpose)));
                if let Some(ref reason) = self.probe_error {
                    self.queue.push(SettingsUpdate::Failed {
                        task: SettingsTask::Probing(purpose),
                        reason: reason.clone(),
                    });
                    return;
                }
                match purpose {
                    ModelPurpose::Translate => self.pending_translate = Some(model.clone()),
                    ModelPurpose::Reply => self.pending_reply = Some(model.clone()),
                    ModelPurpose::Notes => self.pending_notes = Some(model.clone()),
                }
                self.queue.push(SettingsUpdate::Probed {
                    purpose,
                    model,
                    latency_ms: self.probe_latency_ms,
                });
            }
            SettingsCommand::Apply => {
                self.queue
                    .push(SettingsUpdate::Busy(SettingsTask::Applying));
                if let Some(ref reason) = self.apply_error {
                    self.queue.push(SettingsUpdate::Failed {
                        task: SettingsTask::Applying,
                        reason: reason.clone(),
                    });
                    return;
                }
                if let Some(p) = self.pending_provider.take() {
                    self.status.provider = p;
                }
                if let Some(b) = self.pending_base_url.take() {
                    self.status.base_url = b;
                }
                if let Some(l4) = self.pending_last4.take() {
                    self.status.key = Some(KeyHint {
                        provider: self.status.provider,
                        last4: l4,
                        origin: KeyOrigin::Stored,
                    });
                }
                if let Some(tm) = self.pending_translate.take() {
                    self.status.translate_model = tm;
                }
                if let Some(rm) = self.pending_reply.take() {
                    self.status.reply_model = rm;
                }
                if let Some(nm) = self.pending_notes.take() {
                    self.status.notes_model = nm;
                }
                self.queue
                    .push(SettingsUpdate::Applied(self.status.clone()));
            }
            SettingsCommand::Cancel => {
                self.pending_provider = None;
                self.pending_base_url = None;
                self.pending_last4 = None;
                self.pending_translate = None;
                self.pending_reply = None;
                self.pending_notes = None;
            }
            SettingsCommand::RemoveKey => {
                self.queue
                    .push(SettingsUpdate::Busy(SettingsTask::Removing));
                self.status.key = self.env_fallback_key.clone();
                self.queue.push(SettingsUpdate::Status(self.status.clone()));
            }
            SettingsCommand::SetNotesEnabled(on) => {
                if let Some(ref reason) = self.save_notes_error {
                    self.queue.push(SettingsUpdate::Failed {
                        task: SettingsTask::SavingNotes,
                        reason: reason.clone(),
                    });
                    return;
                }
                self.status.notes_enabled = on;
                self.queue.push(SettingsUpdate::Status(self.status.clone()));
            }
            SettingsCommand::ListDestinations => {
                self.queue
                    .push(SettingsUpdate::Busy(SettingsTask::ListingDestinations));
                self.queue.push(SettingsUpdate::Destinations {
                    items: self.destinations.clone(),
                    problems: self.destination_problems.clone(),
                });
            }
            SettingsCommand::SetExport(export) => {
                if let Some(ref reason) = self.save_notes_error {
                    self.queue.push(SettingsUpdate::Failed {
                        task: SettingsTask::SavingNotes,
                        reason: reason.clone(),
                    });
                    return;
                }
                let export = match export {
                    NotesExport::Notion {
                        parent,
                        parent_title,
                        review_db: None,
                        review_db_title: None,
                    } => {
                        if let NotesExport::Notion {
                            parent: ref cur_parent,
                            review_db: ref cur_db,
                            review_db_title: ref cur_db_title,
                            ..
                        } = self.status.notes_export
                        {
                            if cur_parent == &parent {
                                NotesExport::Notion {
                                    parent,
                                    parent_title,
                                    review_db: cur_db.clone(),
                                    review_db_title: cur_db_title.clone(),
                                }
                            } else {
                                NotesExport::Notion {
                                    parent,
                                    parent_title,
                                    review_db: None,
                                    review_db_title: None,
                                }
                            }
                        } else {
                            NotesExport::Notion {
                                parent,
                                parent_title,
                                review_db: None,
                                review_db_title: None,
                            }
                        }
                    }
                    other => other,
                };
                self.status.notes_export = export;
                self.queue.push(SettingsUpdate::Status(self.status.clone()));
            }
            SettingsCommand::SetReview(on) => {
                if let Some(ref reason) = self.save_notes_error {
                    self.queue.push(SettingsUpdate::Failed {
                        task: SettingsTask::SavingNotes,
                        reason: reason.clone(),
                    });
                    return;
                }
                self.status.notes_review = on;
                self.queue.push(SettingsUpdate::Status(self.status.clone()));
            }
            SettingsCommand::SetReviewDatabase { id, title } => {
                if let Some(ref reason) = self.save_notes_error {
                    self.queue.push(SettingsUpdate::Failed {
                        task: SettingsTask::SavingNotes,
                        reason: reason.clone(),
                    });
                    return;
                }
                match &mut self.status.notes_export {
                    NotesExport::Notion {
                        review_db,
                        review_db_title,
                        ..
                    } => {
                        *review_db = Some(id);
                        *review_db_title = Some(title);
                        self.queue.push(SettingsUpdate::Status(self.status.clone()));
                    }
                    _ => {
                        self.queue.push(SettingsUpdate::Failed {
                            task: SettingsTask::SavingNotes,
                            reason: "Select a Notion export destination first.".to_string(),
                        });
                    }
                }
            }
            SettingsCommand::ListReviewDatabases => {
                self.queue
                    .push(SettingsUpdate::Busy(SettingsTask::ListingReviewDatabases));
                if let Some(ref reason) = self.review_db_error {
                    self.queue.push(SettingsUpdate::Failed {
                        task: SettingsTask::ListingReviewDatabases,
                        reason: reason.clone(),
                    });
                    return;
                }
                self.queue.push(SettingsUpdate::ReviewDatabases {
                    items: self.review_databases.clone(),
                    problems: self.review_db_problems.clone(),
                });
            }
            SettingsCommand::CheckReviews => {}
            SettingsCommand::SetSonioxKey(key) => {
                self.status.soniox_key = Some(SonioxKeyHint {
                    last4: key.last4(),
                    origin: KeyOrigin::Stored,
                });
                self.queue.push(SettingsUpdate::Status(self.status.clone()));
            }
            SettingsCommand::RemoveSonioxKey => {
                self.status.soniox_key = None;
                self.queue.push(SettingsUpdate::Status(self.status.clone()));
            }
            SettingsCommand::SetSonioxNativeTranslate(on) => {
                self.status.soniox_native_translate = on;
                self.queue.push(SettingsUpdate::Status(self.status.clone()));
            }
        }
    }

    fn poll(&mut self) -> Vec<SettingsUpdate> {
        std::mem::take(&mut self.queue)
    }

    fn status(&self) -> SettingsStatus {
        self.status.clone()
    }
}

/// Synthetic [`ConsentSession`] returning scripted [`ConsentProgress`] values for tests.
#[derive(Debug)]
pub struct FakeConsentSession {
    steps: VecDeque<ConsentProgress>,
    last: ConsentProgress,
    finish_count: Arc<AtomicUsize>,
}

impl ConsentSession for FakeConsentSession {
    fn poll(&mut self) -> ConsentProgress {
        if let Some(next) = self.steps.pop_front() {
            self.last = next;
        }
        self.last
    }

    fn finish(self: Box<Self>) {
        self.finish_count.fetch_add(1, Ordering::SeqCst);
    }
}

/// Injectable synthetic [`FirstRunCaptions`] allowing tests to simulate all three
/// [`LiveCaptionsAvailability`] states without touching Windows Live Captions (`W6-onboard.md`).
#[derive(Debug)]
pub struct FakeFirstRunCaptions {
    availability: LiveCaptionsAvailability,
    consent_steps: Vec<ConsentProgress>,
    start_error: Option<String>,
    start_count: Arc<AtomicUsize>,
    finish_count: Arc<AtomicUsize>,
}

impl FakeFirstRunCaptions {
    /// Creates a fake first-run captions provider returning `availability`.
    #[must_use]
    pub fn new(availability: LiveCaptionsAvailability) -> Self {
        Self {
            availability,
            consent_steps: vec![ConsentProgress::Ready],
            start_error: None,
            start_count: Arc::new(AtomicUsize::new(0)),
            finish_count: Arc::new(AtomicUsize::new(0)),
        }
    }

    /// Configures the sequence of [`ConsentProgress`] values returned by [`ConsentSession::poll`].
    #[must_use]
    pub fn with_consent_steps(mut self, steps: Vec<ConsentProgress>) -> Self {
        self.consent_steps = steps;
        self
    }

    /// Configures `start_consent` to fail with `reason`.
    #[must_use]
    pub fn with_start_error(mut self, reason: impl Into<String>) -> Self {
        self.start_error = Some(reason.into());
        self
    }

    /// Returns a shared counter incremented whenever `ConsentSession::finish` is called.
    #[must_use]
    pub fn finish_counter(&self) -> Arc<AtomicUsize> {
        Arc::clone(&self.finish_count)
    }
}

impl FirstRunCaptions for FakeFirstRunCaptions {
    fn availability(&mut self) -> LiveCaptionsAvailability {
        self.availability
    }

    fn start_consent(&mut self) -> Result<Box<dyn ConsentSession>, String> {
        self.start_count.fetch_add(1, Ordering::SeqCst);
        if let Some(ref err) = self.start_error {
            return Err(err.clone());
        }
        Ok(Box::new(FakeConsentSession {
            steps: VecDeque::from(self.consent_steps.clone()),
            last: ConsentProgress::Ready,
            finish_count: Arc::clone(&self.finish_count),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtt_core::{LogEntry, SentenceId};

    #[test]
    fn fake_backend_wants_tick_only_when_recording_or_playing() {
        let mut backend = FakeSessionBackend::new_demo();
        assert!(!backend.wants_tick());

        // Start recording -> wants_tick = true
        let _ = backend.handle(SessionCommand::ToggleRecording);
        assert!(backend.wants_tick());
        let ticks = backend.tick();
        assert_eq!(ticks.len(), 1);
        assert!(matches!(ticks[0], SessionUpdate::Recording(_)));

        // Stop recording -> wants_tick = false
        let _ = backend.handle(SessionCommand::ToggleRecording);
        assert!(!backend.wants_tick());

        // Open session (paused) -> wants_tick = false
        let first_id = SessionId("20261125-143000".to_string());
        let _ = backend.handle(SessionCommand::OpenSession(first_id));
        assert!(!backend.wants_tick());

        // Play -> wants_tick = true; Pause -> wants_tick = false
        let _ = backend.handle(SessionCommand::PlayPause);
        assert!(backend.wants_tick());
        let _ = backend.handle(SessionCommand::PlayPause);
        assert!(!backend.wants_tick());
    }

    #[test]
    fn fake_backend_enforces_exclusivity_seek_and_live_transcribe_upsert() {
        let mut backend = FakeSessionBackend::new_demo();

        // Missing media returns Error
        let err = backend.handle(SessionCommand::OpenSession(SessionId(
            "20261124-091500".to_string(),
        )));
        assert!(err.iter().any(|u| matches!(u, SessionUpdate::Error(_))));

        // Open external clip with no transcript -> live_transcribing = true
        let opened = backend.handle(SessionCommand::OpenSession(SessionId(
            "20261125-110000".to_string(),
        )));
        assert!(opened.iter().any(|u| matches!(
            u,
            SessionUpdate::Player(PlayerStatus::Open {
                live_transcribing: true,
                ..
            })
        )));

        // Recording while player open -> Notice
        let denied = backend.handle(SessionCommand::ToggleRecording);
        assert!(denied.iter().any(|u| matches!(u, SessionUpdate::Notice(_))));

        // UiUpdate during live_transcribing -> emits TranscriptUpsert
        let up = backend.on_ui_update(&UiUpdate::EntryUpsert(LogEntry {
            id: SentenceId(99),
            at: Timestamp::from_millis(1_795_521_600_000),
            source: "External clip sentence.".to_string(),
            translation: Some("외부 클립 문장.".to_string()),
            state: EntryState::Done,
            speaker: None,
            lang: None,
            speaker_label: None,
        }));
        assert!(up
            .iter()
            .any(|u| matches!(u, SessionUpdate::TranscriptUpsert(_))));

        // Shutdown closes player cleanly
        let closed = backend.shutdown();
        assert!(closed
            .iter()
            .any(|u| matches!(u, SessionUpdate::Player(PlayerStatus::Closed))));
        assert!(!backend.wants_tick());
    }

    #[test]
    fn fake_backend_cycles_mic_and_emits_mic_level_when_recording() {
        let mut backend = FakeSessionBackend::new_demo();
        let u1 = backend.handle(SessionCommand::CycleMic);
        assert!(u1.contains(&SessionUpdate::Mic {
            mode: MicMode::Record,
            captions: MicCaptionsState::Off,
        }));
        let rec = backend.handle(SessionCommand::ToggleRecording);
        assert!(rec.iter().any(|u| matches!(
            u,
            SessionUpdate::Recording(RecordingStatus::Active {
                mic_level: Some(_),
                ..
            })
        )));
        let u2 = backend.handle(SessionCommand::CycleMic);
        assert!(u2.contains(&SessionUpdate::Mic {
            mode: MicMode::Transcribe,
            captions: MicCaptionsState::On,
        }));
        let u3 = backend.handle(SessionCommand::CycleMic);
        assert!(u3.contains(&SessionUpdate::Mic {
            mode: MicMode::Room,
            captions: MicCaptionsState::On,
        }));
        let u4 = backend.handle(SessionCommand::CycleMic);
        assert!(u4.contains(&SessionUpdate::Mic {
            mode: MicMode::Off,
            captions: MicCaptionsState::Off,
        }));
    }

    #[test]
    fn fake_backend_handles_set_caption_locale_set_target_and_languages_snapshot() {
        let mut backend = FakeSessionBackend::new_demo();
        let snap = backend.snapshot();
        assert!(snap.contains(&SessionUpdate::Languages(LanguageStatus {
            caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
            installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
            target: Lang::Ko,
        })));

        // Installed locale switches cleanly.
        let u_loc = backend.handle(SessionCommand::SetCaptionLocale(CaptionLocale::KoKr));
        assert_eq!(
            u_loc,
            vec![SessionUpdate::Languages(LanguageStatus {
                caption: CaptionLocaleState::Set(CaptionLocale::KoKr),
                installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
                target: Lang::Ko,
            })]
        );

        // Uninstalled locale returns Error without mutating state.
        let u_missing = backend.handle(SessionCommand::SetCaptionLocale(CaptionLocale::JaJp));
        assert_eq!(
            u_missing,
            vec![SessionUpdate::Error(format!(
                "{} speech language pack is not installed on this PC",
                CaptionLocale::JaJp.label()
            ))]
        );

        // SetTarget updates target language and emits Languages.
        let u_target = backend.handle(SessionCommand::SetTarget(Lang::En));
        assert_eq!(
            u_target,
            vec![SessionUpdate::Languages(LanguageStatus {
                caption: CaptionLocaleState::Set(CaptionLocale::KoKr),
                installed: vec![CaptionLocale::EnUs, CaptionLocale::KoKr],
                target: Lang::En,
            })]
        );
    }
}
