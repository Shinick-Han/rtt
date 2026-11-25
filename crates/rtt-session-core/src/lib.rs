#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Shared contract types and traits for RTT recording, playback, session storage,
//! and engine gating (`session-plan` section 3).

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Monotonically incremented contract version for `rtt-session-core`.
pub const SESSION_CONTRACT_VERSION: u32 = 1;

// ---- Mode

/// Operating mode controlling whether captions and translation are active.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WorkMode {
    /// Recording only: captions and translation are both disabled.
    RecordOnly,
    /// Transcription only: captions are enabled, translation is disabled.
    Transcribe,
    /// Full translation mode: both captions and translation are enabled.
    #[default]
    Translate,
}

impl WorkMode {
    /// Returns `true` when live caption capture should be active in this mode.
    #[must_use]
    pub const fn captions(self) -> bool {
        !matches!(self, Self::RecordOnly)
    }

    /// Returns `true` when LLM translation should be active in this mode.
    #[must_use]
    pub const fn translation(self) -> bool {
        matches!(self, Self::Translate)
    }

    /// Cycles through modes in order: `Translate -> Transcribe -> RecordOnly -> Translate`.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Translate => Self::Transcribe,
            Self::Transcribe => Self::RecordOnly,
            Self::RecordOnly => Self::Translate,
        }
    }

    /// Returns the canonical kebab-case string representation of this mode.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RecordOnly => "record-only",
            Self::Transcribe => "transcribe",
            Self::Translate => "translate",
        }
    }

    /// Parses a kebab-case mode string into a [`WorkMode`].
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "record-only" => Some(Self::RecordOnly),
            "transcribe" => Some(Self::Transcribe),
            "translate" => Some(Self::Translate),
            _ => None,
        }
    }
}

// ---- Audio common

/// Position within a multi-part session recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct AudioPos {
    /// 1-based recording part index.
    pub part: u32,
    /// Offset from the start of `part` in milliseconds.
    pub offset_ms: u64,
}

/// Audio input source for recording.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CaptureSource {
    /// Default system output loopback (WASAPI loopback).
    #[default]
    SystemOutput,
    /// Default microphone input device.
    Microphone,
}

/// Lossless file codec used for recorded audio parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AudioCodec {
    /// Free Lossless Audio Codec (`.flac`).
    #[default]
    Flac,
    /// Uncompressed PCM WAV (`.wav`).
    Wav,
}

/// Configuration passed to [`Recorder::start`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct RecorderConfig {
    /// Audio capture source (system loopback or microphone).
    pub source: CaptureSource,
    /// Channel count (`1` for mono, `2` for stereo).
    pub channels: u16,
    /// Output audio file codec.
    pub codec: AudioCodec,
}

impl Default for RecorderConfig {
    fn default() -> Self {
        Self {
            source: CaptureSource::SystemOutput,
            channels: 1,
            codec: AudioCodec::Flac,
        }
    }
}

/// Metadata describing a finalized recorded audio part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PartInfo {
    /// Codec written to the part file.
    pub codec: AudioCodec,
    /// Audio sample rate in Hz.
    pub sample_rate: u32,
    /// Number of audio channels.
    pub channels: u16,
    /// Total duration of the part in milliseconds.
    pub duration_ms: u64,
    /// Final file size in bytes.
    pub bytes: u64,
}

/// Metadata describing a media file loaded into a [`Player`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct MediaInfo {
    /// Total media duration in milliseconds, if known by the decoder.
    pub duration_ms: Option<u64>,
    /// Audio sample rate in Hz.
    pub sample_rate: u32,
    /// Number of audio channels.
    pub channels: u16,
}

/// Linear audio amplitude meter reading in the range `0.0..=1.0`.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize)]
pub struct Level {
    /// Peak amplitude in the recent analysis window (`0.0..=1.0`).
    pub peak: f32,
    /// Root-mean-square amplitude in the recent analysis window (`0.0..=1.0`).
    pub rms: f32,
}

/// Categorized audio subsystem error kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AudioErrorKind {
    /// Requested capture or playback device is unavailable.
    NoDevice,
    /// Requested format, codec, or operation is not supported.
    Unsupported,
    /// Filesystem or stream I/O error.
    Io,
    /// Underlying audio backend failure.
    Backend,
    /// Recorder or player is already active/busy.
    Busy,
    /// Operation requires an active recording or loaded media file.
    NotLoaded,
}

/// Error returned by [`Recorder`] and [`Player`] operations.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioError {
    /// High-level error classification.
    pub kind: AudioErrorKind,
    /// Human-readable error description.
    pub message: String,
}

impl AudioError {
    /// Constructs a new [`AudioError`] with the given kind and message.
    #[must_use]
    pub fn new(kind: AudioErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for AudioError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}: {}", self.kind, self.message)
    }
}

impl std::error::Error for AudioError {}

/// Non-blocking polling audio recorder interface implemented by `rtt-audio`.
pub trait Recorder: Send {
    /// Creates a new audio file at `out_path` and starts capturing without blocking.
    ///
    /// The caller is responsible for ensuring the parent directory exists.
    fn start(&mut self, out_path: &Path, cfg: &RecorderConfig) -> Result<(), AudioError>;

    /// Returns `true` if a recording is currently active.
    fn is_recording(&self) -> bool;

    /// Returns the audio duration recorded so far in the current part (ms), aligned to wall clock.
    fn elapsed_ms(&self) -> u64;

    /// Returns the most recent audio level reading without blocking or locking.
    fn level(&self) -> Level;

    /// Finalizes the active recording file and returns its metadata.
    ///
    /// Returns `Err(AudioError { kind: AudioErrorKind::NotLoaded, .. })` if not recording.
    fn stop(&mut self) -> Result<PartInfo, AudioError>;

    /// Returns an asynchronous capture failure once if recording stopped unexpectedly.
    ///
    /// Even when a failure occurs, the output file must already be finalized.
    fn take_failure(&mut self) -> Option<AudioError>;
}

/// Non-blocking polling audio player interface implemented by `rtt-audio`.
pub trait Player: Send {
    /// Opens an audio file in paused state, unloading any previously loaded file.
    fn load(&mut self, path: &Path) -> Result<MediaInfo, AudioError>;

    /// Starts or resumes playback of the loaded file.
    fn play(&mut self);

    /// Pauses playback while retaining the current position.
    fn pause(&mut self);

    /// Returns `true` while audio is actively playing.
    fn is_playing(&self) -> bool;

    /// Seeks to `ms` milliseconds from the start of the loaded file, clamping to its end.
    fn seek_to(&mut self, ms: u64) -> Result<(), AudioError>;

    /// Returns the current playback position in milliseconds.
    fn position_ms(&self) -> u64;

    /// Returns `true` once playback has reached the end of the loaded file.
    fn is_finished(&self) -> bool;

    /// Stops playback and releases the currently loaded file.
    fn unload(&mut self);

    /// Returns an asynchronous playback failure once if playback aborted unexpectedly.
    fn take_failure(&mut self) -> Option<AudioError>;
}

// ---- Engine gate

/// Thread-safe control gate for toggling live captions and LLM translation at runtime.
pub trait EngineGate: Send + Sync {
    /// Enables or disables live caption capture.
    fn set_captions(&self, on: bool);

    /// Enables or disables LLM translation.
    fn set_translation(&self, on: bool);

    /// Returns whether live caption capture is currently enabled.
    fn captions(&self) -> bool;

    /// Returns whether LLM translation is currently enabled.
    fn translation(&self) -> bool;
}

// ---- Session

/// Identifier of a session, matching its folder name inside `sessions_dir`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SessionId(pub String);

impl fmt::Display for SessionId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Origin of an audio part referenced by a session manifest.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PartOrigin {
    /// Audio file recorded directly by RTT inside the session folder.
    Recorded,
    /// Existing external audio file referenced without copying.
    External {
        /// Absolute path to the external media file.
        path: PathBuf,
    },
}

/// Summary row for displaying a session in the session list view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionSummary {
    /// Session folder identifier.
    pub id: SessionId,
    /// User-visible session title.
    pub name: String,
    /// Session creation timestamp (UTC).
    pub created_at: rtt_core::Timestamp,
    /// Sum of durations across all parts in milliseconds.
    pub total_duration_ms: u64,
    /// Number of parts in the session.
    pub parts: u32,
    /// Number of deduplicated transcript lines.
    pub lines: u32,
    /// Whether any transcript line has a translation.
    pub has_translation: bool,
    /// Whether this session references an external audio file.
    pub external: bool,
    /// Whether the referenced media file(s) are missing on disk.
    pub missing_media: bool,
}

/// One persisted transcript sentence tied to a position in a session recording.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TranscriptLine {
    /// Session-unique transcript line number (assigned monotonically per session, starting from 1).
    pub sentence: u64,
    /// Start position of the sentence within the session audio.
    pub pos: AudioPos,
    /// End offset within `pos.part` in milliseconds, if known.
    pub end_ms: Option<u64>,
    /// UTC wall-clock timestamp associated with the sentence.
    pub at: rtt_core::Timestamp,
    /// Original English caption text.
    pub source: String,
    /// Translated text, if translation was enabled and succeeded.
    pub translation: Option<String>,
}

/// User commands processed by a [`SessionBackend`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionCommand {
    /// Explicitly sets the operating mode.
    SetMode(WorkMode),
    /// Cycles to the next operating mode.
    CycleMode,
    /// Starts or stops recording.
    ToggleRecording,
    /// Starts a new session (continuing recording immediately if currently recording).
    NewSession,
    /// Resumes recording into an existing recorded session as a new part.
    ContinueSession(SessionId),
    /// Rescans the sessions directory and emits an updated list.
    RefreshList,
    /// Renames an existing session.
    Rename {
        /// Target session identifier.
        id: SessionId,
        /// New display name.
        name: String,
    },
    /// Moves an existing session folder into `.trash`.
    Trash(SessionId),
    /// Opens an existing session in the audio player.
    OpenSession(SessionId),
    /// Opens an external audio file in the audio player, reusing or creating its session.
    OpenFile(PathBuf),
    /// Closes the audio player and returns to normal gating.
    ClosePlayer,
    /// Toggles playback between playing and paused.
    PlayPause,
    /// Seeks relative to the current playback position by signed milliseconds.
    SeekBy(i64),
    /// Seeks to an absolute cumulative playback position in milliseconds.
    SeekTo(u64),
    /// Seeks to the start position of the transcript line at the given index.
    SeekToLine(usize),
}

/// Current recording state pushed to the UI.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub enum RecordingStatus {
    /// Not currently recording.
    #[default]
    Idle,
    /// Actively recording into a session part.
    Active {
        /// Active session identifier.
        session: SessionId,
        /// Active session display name.
        name: String,
        /// Active 1-based part number.
        part: u32,
        /// Elapsed duration of the active part in milliseconds.
        elapsed_ms: u64,
        /// Recent audio input level.
        level: Level,
    },
}

/// Current audio player state pushed to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum PlayerStatus {
    /// No session is currently loaded in the player.
    #[default]
    Closed,
    /// A session is loaded in the player.
    Open {
        /// Loaded session identifier.
        session: SessionId,
        /// Display title of the loaded session.
        title: String,
        /// Total session duration in milliseconds, if known.
        duration_ms: Option<u64>,
        /// Current cumulative playback position in milliseconds.
        position_ms: u64,
        /// Whether playback is currently advancing.
        playing: bool,
        /// Whether playback has reached the end of the session.
        finished: bool,
        /// Index of the transcript line active at `position_ms`, if any.
        current_line: Option<usize>,
        /// Whether live transcription is currently recording lines for this playback.
        live_transcribing: bool,
    },
}

/// Incremental state update emitted by [`SessionBackend`] to the UI.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SessionUpdate {
    /// Current operating mode changed.
    Mode(WorkMode),
    /// Recording status changed.
    Recording(RecordingStatus),
    /// Full session list sorted newest-first.
    List(Vec<SessionSummary>),
    /// Audio player status changed.
    Player(PlayerStatus),
    /// Full transcript list for the open session, ordered by start position.
    Transcript(Vec<TranscriptLine>),
    /// Single transcript line to replace (by `sentence`) or insert in position order.
    TranscriptUpsert(TranscriptLine),
    /// Non-fatal informational notice for the user.
    Notice(String),
    /// Error message for the user.
    Error(String),
}

/// Single-threaded backend driving session storage, recording, playback, and gating.
pub trait SessionBackend {
    /// Handles a user command and returns resulting UI updates.
    fn handle(&mut self, cmd: SessionCommand) -> Vec<SessionUpdate>;

    /// Processes a pipeline [`rtt_core::UiUpdate`] (for live transcript tapping).
    fn on_ui_update(&mut self, update: &rtt_core::UiUpdate) -> Vec<SessionUpdate>;

    /// Polls active recording/playback progress and async failures.
    fn tick(&mut self) -> Vec<SessionUpdate>;

    /// Returns `true` only while recording or while the player is open and playing.
    fn wants_tick(&self) -> bool;

    /// Returns an initial snapshot of `Mode`, `Recording`, `List`, and `Player`.
    fn snapshot(&self) -> Vec<SessionUpdate>;

    /// Gracefully stops any active recording or playback and flushes outputs.
    fn shutdown(&mut self) -> Vec<SessionUpdate>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn work_mode_next_cycle() {
        assert_eq!(WorkMode::default(), WorkMode::Translate);
        assert_eq!(WorkMode::Translate.next(), WorkMode::Transcribe);
        assert_eq!(WorkMode::Transcribe.next(), WorkMode::RecordOnly);
        assert_eq!(WorkMode::RecordOnly.next(), WorkMode::Translate);
    }

    #[test]
    fn work_mode_parse_and_as_str_roundtrip() {
        let modes = [
            (WorkMode::RecordOnly, "record-only"),
            (WorkMode::Transcribe, "transcribe"),
            (WorkMode::Translate, "translate"),
        ];
        for (mode, expected) in modes {
            assert_eq!(mode.as_str(), expected);
            assert_eq!(WorkMode::parse(expected), Some(mode));
        }
        assert_eq!(WorkMode::parse(""), None);
        assert_eq!(WorkMode::parse("RecordOnly"), None);
        assert_eq!(WorkMode::parse("unknown"), None);
    }

    #[test]
    fn work_mode_captions_and_translation_table() {
        assert!(!WorkMode::RecordOnly.captions());
        assert!(!WorkMode::RecordOnly.translation());

        assert!(WorkMode::Transcribe.captions());
        assert!(!WorkMode::Transcribe.translation());

        assert!(WorkMode::Translate.captions());
        assert!(WorkMode::Translate.translation());
    }

    #[test]
    fn serde_kebab_case_and_part_origin_tag_roundtrip() {
        assert_eq!(
            serde_json::to_string(&WorkMode::RecordOnly).unwrap(),
            "\"record-only\""
        );
        assert_eq!(
            serde_json::from_str::<WorkMode>("\"record-only\"").unwrap(),
            WorkMode::RecordOnly
        );
        assert_eq!(
            serde_json::to_string(&WorkMode::Transcribe).unwrap(),
            "\"transcribe\""
        );
        assert_eq!(
            serde_json::to_string(&WorkMode::Translate).unwrap(),
            "\"translate\""
        );

        assert_eq!(
            serde_json::to_string(&CaptureSource::SystemOutput).unwrap(),
            "\"system-output\""
        );
        assert_eq!(
            serde_json::from_str::<CaptureSource>("\"system-output\"").unwrap(),
            CaptureSource::SystemOutput
        );
        assert_eq!(
            serde_json::to_string(&CaptureSource::Microphone).unwrap(),
            "\"microphone\""
        );

        assert_eq!(
            serde_json::to_string(&AudioCodec::Flac).unwrap(),
            "\"flac\""
        );
        assert_eq!(serde_json::to_string(&AudioCodec::Wav).unwrap(), "\"wav\"");

        let recorded_json = serde_json::to_string(&PartOrigin::Recorded).unwrap();
        assert_eq!(recorded_json, "{\"kind\":\"recorded\"}");
        assert_eq!(
            serde_json::from_str::<PartOrigin>(&recorded_json).unwrap(),
            PartOrigin::Recorded
        );

        let external = PartOrigin::External {
            path: PathBuf::from("C:/audio/sample.wav"),
        };
        let external_json = serde_json::to_string(&external).unwrap();
        assert!(external_json.contains("\"kind\":\"external\""));
        assert!(external_json.contains("\"path\":\"C:/audio/sample.wav\""));
        assert_eq!(
            serde_json::from_str::<PartOrigin>(&external_json).unwrap(),
            external
        );
    }

    #[test]
    fn audio_error_display_and_error_trait() {
        let err = AudioError::new(AudioErrorKind::NoDevice, "no loopback device");
        assert!(err.to_string().contains("NoDevice"));
        assert!(err.to_string().contains("no loopback device"));
        let dyn_err: &dyn std::error::Error = &err;
        assert!(!dyn_err.to_string().is_empty());
    }

    #[test]
    fn defaults_match_contract() {
        assert_eq!(SESSION_CONTRACT_VERSION, 1);
        assert_eq!(WorkMode::default(), WorkMode::Translate);
        assert_eq!(CaptureSource::default(), CaptureSource::SystemOutput);
        assert_eq!(
            Level::default(),
            Level {
                peak: 0.0,
                rms: 0.0
            }
        );
        assert_eq!(RecordingStatus::default(), RecordingStatus::Idle);
        assert_eq!(PlayerStatus::default(), PlayerStatus::Closed);
    }

    #[test]
    fn traits_are_object_safe() {
        fn _assert_recorder(_: Box<dyn Recorder>) {}
        fn _assert_player(_: Box<dyn Player>) {}
        fn _assert_gate(_: std::sync::Arc<dyn EngineGate>) {}
        fn _assert_backend(_: &mut dyn SessionBackend) {}
    }
}
