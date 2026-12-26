#![forbid(unsafe_code)]
#![warn(missing_docs)]

//! Shared contract types and traits for RTT recording, playback, session storage,
//! microphone capture/attribution, and engine gating (`session-plan` section 3, `mic-plan` section 3.2).

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::{Deserialize, Serialize};

pub use rtt_core::{
    ActionItem, BriefOutput, BriefRequest, CaptionLocale, CliAgentKind, CliSessionCandidate,
    CliSessionLister, CliSessionPage, CliToolMode, CoachTab, Destination, DestinationLister,
    ExportState, KeyOrigin, Keynote, KeynoteOutput, KeynoteRequest, Lang, ModelInfo, ModelPurpose,
    NoteEvent, NoteId, NoteLine, NoteSink, NoteTaker, NotesExport, NotesSettings, NotesView,
    NullNoteSink, NullNoteTaker, NullReviewTrigger, Provider, ReplyBackend, ReviewDatabase,
    ReviewDbLister, ReviewState, ReviewStatus, ReviewTrigger, SecretText, SharedNotesSettings,
    SharedReplyBackend, Speaker, SummaryOutput, SummaryRequest, SummaryState,
    NOTES_MAX_TRANSCRIPT_CHARS,
};

/// Monotonically incremented contract version for `rtt-session-core`.
pub const SESSION_CONTRACT_VERSION: u32 = 12;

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

/// Microphone handling selected with F9.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MicMode {
    /// Microphone is neither recorded nor captioned.
    #[default]
    Off,
    /// Microphone is recorded as a separate track but not captioned.
    Record,
    /// Microphone is recorded and captioned; caption lines get a speaker.
    Transcribe,
    /// Microphone is recorded and captioned with several local speakers told apart.
    Room,
}

impl MicMode {
    /// Returns `true` for `Record | Transcribe | Room`.
    #[must_use]
    pub const fn records(self) -> bool {
        matches!(self, Self::Record | Self::Transcribe | Self::Room)
    }

    /// Returns `true` for `Transcribe | Room`.
    #[must_use]
    pub const fn captions(self) -> bool {
        matches!(self, Self::Transcribe | Self::Room)
    }

    /// Returns `true` for `Room`.
    #[must_use]
    pub const fn is_room(self) -> bool {
        matches!(self, Self::Room)
    }

    /// Cycles through microphone modes: `Off -> Record -> Transcribe -> Room -> Off`.
    #[must_use]
    pub const fn next(self) -> Self {
        match self {
            Self::Off => Self::Record,
            Self::Record => Self::Transcribe,
            Self::Transcribe => Self::Room,
            Self::Room => Self::Off,
        }
    }

    /// Returns `"off" | "record" | "transcribe" | "room"`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Record => "record",
            Self::Transcribe => "transcribe",
            Self::Room => "room",
        }
    }

    /// Inverse of [`MicMode::as_str`].
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "off" => Some(Self::Off),
            "record" => Some(Self::Record),
            "transcribe" => Some(Self::Transcribe),
            "room" => Some(Self::Room),
            _ => None,
        }
    }
}

/// Microphone captioning requested from the caption engine.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[repr(u8)]
pub enum MicCaptionMode {
    /// Microphone is not captioned.
    #[default]
    Off = 0,
    /// Microphone carries one speaker, the user.
    Solo = 1,
    /// Microphone carries several local speakers.
    Room = 2,
}

impl MicCaptionMode {
    /// Decodes the `repr(u8)` value; unknown values map to `Off`.
    #[must_use]
    pub const fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Solo,
            2 => Self::Room,
            _ => Self::Off,
        }
    }

    /// Caption mode for `mode`, or `Off` when mic captions are not `allowed` right now.
    #[must_use]
    pub const fn from_mic(mode: MicMode, allowed: bool) -> Self {
        if !allowed {
            return Self::Off;
        }
        match mode {
            MicMode::Transcribe => Self::Solo,
            MicMode::Room => Self::Room,
            MicMode::Off | MicMode::Record => Self::Off,
        }
    }
}

// ---- Speaker attribution & activity metering

/// Tuning for voice-activity metering (`rtt-audio`) and speaker attribution (`rtt-pipeline`).
/// Defaults are provisional until P-3 fixes them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeakerParams {
    /// A frame is voiced when its RMS is at least this many dB above the source's noise floor.
    pub floor_margin_db: f32,
    /// ...and at least this loud, in dBFS.
    pub abs_floor_db: f32,
    /// Caption text appears at least this long after the speech (ms).
    pub lag_min_ms: u64,
    /// ...and at most this long (ms). Must be greater than `lag_min_ms`.
    pub lag_max_ms: u64,
    /// Minimum voiced time for a side to win (ms).
    pub min_voiced_ms: u64,
    /// The winner needs at least this multiple of the other side's voiced time.
    pub dominance: f32,
    /// Translate lines attributed to `Me`.
    pub translate_me: bool,
}

impl Default for SpeakerParams {
    fn default() -> Self {
        Self {
            floor_margin_db: 12.0,
            abs_floor_db: -50.0,
            lag_min_ms: 300,
            lag_max_ms: 1_800,
            min_voiced_ms: 300,
            dominance: 2.0,
            translate_me: false,
        }
    }
}

/// Voice activity of one capture source over a time window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Activity {
    /// Milliseconds of the window judged as voiced.
    pub voiced_ms: u64,
    /// Milliseconds of the window covered while metering was running.
    pub covered_ms: u64,
}

/// One 20 ms frame of 16 kHz mono audio for streaming transcription.
#[derive(Debug, Clone, PartialEq)]
pub struct SttAudioFrame {
    /// UTC timestamp at the start of the frame.
    pub at: rtt_core::Timestamp,
    /// Normalized mono samples in capture order.
    pub samples_16k: [f32; 320],
    /// Whether any contributing source reported voice activity.
    pub voiced: bool,
}

/// Continuous voice-activity metering of system output and microphone, independent of recording.
pub trait ActivityMeter: Send + Sync {
    /// Starts metering both sources (idempotent). Errors only if neither source opens;
    /// a source that failed reports `is_running(source) == false`.
    fn start(&self) -> Result<(), AudioError>;

    /// Stops metering and releases both devices (idempotent).
    fn stop(&self);

    /// Whether `source` is being metered right now.
    fn is_running(&self, source: CaptureSource) -> bool;

    /// Activity of `source` in the half-open window `[from, to)`. Never blocks for long.
    fn activity(
        &self,
        source: CaptureSource,
        from: rtt_core::Timestamp,
        to: rtt_core::Timestamp,
    ) -> Activity;

    /// Asynchronous failure (for example, device removed), reported once.
    fn take_failure(&self) -> Option<AudioError>;

    /// Starts metering the system output only, leaving the microphone closed (idempotent).
    ///
    /// # Errors
    /// Returns an error when the system output cannot be opened.
    fn start_system_only(&self) -> Result<(), AudioError> {
        self.start()
    }

    /// Subscribes to live 20 ms 16 kHz mono frames from system output, mixed with
    /// the microphone while full mode is running.
    fn subscribe_stt_audio(&self) -> Option<std::sync::mpsc::Receiver<SttAudioFrame>> {
        None
    }

    /// Subscribes to live 20 ms 16 kHz mono frames of one `source`, unmixed where supported.
    fn subscribe_stt_audio_for(
        &self,
        source: CaptureSource,
    ) -> Option<std::sync::mpsc::Receiver<SttAudioFrame>> {
        match source {
            CaptureSource::SystemOutput => self.subscribe_stt_audio(),
            CaptureSource::Microphone => None,
        }
    }

    /// 16 kHz mono PCM of the system output in `[from, to)`, trimmed to voiced audio and
    /// capped at `max_ms`; empty when too little voiced audio is buffered.
    fn system_pcm_16k(
        &self,
        _from: rtt_core::Timestamp,
        _to: rtt_core::Timestamp,
        _max_ms: u64,
    ) -> Vec<f32> {
        Vec::new()
    }

    /// Like [`ActivityMeter::system_pcm_16k`], for the given `source`.
    fn pcm_16k(
        &self,
        source: CaptureSource,
        from: rtt_core::Timestamp,
        to: rtt_core::Timestamp,
        max_ms: u64,
    ) -> Vec<f32> {
        match source {
            CaptureSource::SystemOutput => self.system_pcm_16k(from, to, max_ms),
            CaptureSource::Microphone => Vec::new(),
        }
    }
}

/// One track of a multi-track playback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackSpec {
    /// Audio file path.
    pub path: PathBuf,
    /// Start of this track relative to the primary track's start, in ms (negative = earlier).
    pub offset_ms: i64,
}

/// Applied state of the Live Captions microphone option.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MicCaptionsState {
    /// Not requested.
    #[default]
    Off,
    /// Requested but not applied yet (Live Captions not ready, or applying).
    Pending,
    /// Applied: Live Captions includes microphone audio.
    On,
    /// Could not be applied. User-facing Korean reason.
    Failed(String),
}

/// Request and applied state of the Live Captions microphone option, shared by the engine
/// gate (writes the request), the caption source (applies it, writes the state) and the
/// pipeline (reads both). Never panics, including on a poisoned lock.
#[derive(Debug, Default)]
pub struct MicCaptionsSwitch {
    desired: AtomicBool,
    state: Mutex<MicCaptionsState>,
}

impl MicCaptionsSwitch {
    /// Creates a new [`MicCaptionsSwitch`] with `desired = false` and `state = Off`.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the requested microphone captioning value, written by the gate.
    pub fn set_desired(&self, on: bool) {
        self.desired.store(on, Ordering::SeqCst);
    }

    /// Returns whether microphone captioning is currently requested.
    #[must_use]
    pub fn desired(&self) -> bool {
        self.desired.load(Ordering::SeqCst)
    }

    /// Sets the applied state of the Live Captions microphone option, written by the caption source.
    pub fn set_state(&self, state: MicCaptionsState) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = state;
    }

    /// Returns the most recently reported applied state.
    #[must_use]
    pub fn state(&self) -> MicCaptionsState {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.clone()
    }
}

/// Applied state of the Live Captions recognition language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptionLocaleState {
    /// Not read yet.
    Unknown,
    /// Live Captions uses (or will use on its next start) this language.
    Set(CaptionLocale),
    /// Restarting Live Captions to switch to `to`.
    Applying {
        /// Target caption locale being applied.
        to: CaptionLocale,
    },
    /// Saved, but the running Live Captions was not started by RTT; applies when the user restarts it.
    NeedsRestart {
        /// Target caption locale waiting for a manual Live Captions restart.
        to: CaptionLocale,
    },
    /// Switching failed; `reason` is user-facing Korean.
    Failed {
        /// Target caption locale that failed to apply.
        to: CaptionLocale,
        /// User-facing Korean error reason.
        reason: String,
    },
}

/// Shared desired/applied caption language, used like [`MicCaptionsSwitch`]:
/// the gate writes `desired`, the caption source writes `state`.
#[derive(Debug)]
pub struct CaptionLocaleSwitch {
    desired: Mutex<Option<CaptionLocale>>,
    state: Mutex<CaptionLocaleState>,
}

impl CaptionLocaleSwitch {
    /// Creates a new [`CaptionLocaleSwitch`] with `desired = None` and the given `initial` state.
    #[must_use]
    pub fn new(initial: CaptionLocaleState) -> Self {
        Self {
            desired: Mutex::new(None),
            state: Mutex::new(initial),
        }
    }

    /// Requests switching Live Captions to `locale`, written by the gate.
    pub fn request(&self, locale: CaptionLocale) {
        let mut guard = self
            .desired
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = Some(locale);
    }

    /// Returns the most recently requested caption locale, if any.
    #[must_use]
    pub fn desired(&self) -> Option<CaptionLocale> {
        let guard = self
            .desired
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard
    }

    /// Takes and clears the most recently requested caption locale, if any.
    #[must_use]
    pub fn take_desired(&self) -> Option<CaptionLocale> {
        let mut guard = self
            .desired
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.take()
    }

    /// Sets the applied caption locale state, written by the caption source.
    pub fn set_state(&self, state: CaptionLocaleState) {
        let mut guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = state;
    }

    /// Returns the most recently reported applied state.
    #[must_use]
    pub fn state(&self) -> CaptionLocaleState {
        let guard = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        guard.clone()
    }
}

/// Language status pushed to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageStatus {
    /// Applied state of the Live Captions recognition language.
    pub caption: CaptionLocaleState,
    /// Caption locales with an installed speech pack, in `CaptionLocale::ALL` order.
    pub installed: Vec<CaptionLocale>,
    /// Translation and reply-gloss language.
    pub target: Lang,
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

    /// Loads `tracks` to play together, paused. `tracks[0]` is primary: `MediaInfo`, position,
    /// seek targets and end detection follow it. A track is silent outside its own span.
    /// Fails (leaving nothing loaded) if any track fails to open.
    fn load_tracks(&mut self, tracks: &[TrackSpec]) -> Result<MediaInfo, AudioError>;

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

/// Thread-safe control gate for toggling live captions, LLM translation, and mic captioning at runtime.
pub trait EngineGate: Send + Sync {
    /// Enables or disables live caption capture.
    fn set_captions(&self, on: bool);

    /// Enables or disables LLM translation.
    fn set_translation(&self, on: bool);

    /// Returns whether live caption capture is currently enabled.
    fn captions(&self) -> bool;

    /// Returns whether LLM translation is currently enabled.
    fn translation(&self) -> bool;

    /// Requests microphone captioning and speaker attribution on or off.
    fn set_mic_captions(&self, on: bool);

    /// Whether microphone captioning is requested.
    fn mic_captions(&self) -> bool;

    /// Requests a microphone caption mode.
    fn set_mic_caption_mode(&self, mode: MicCaptionMode) {
        self.set_mic_captions(mode != MicCaptionMode::Off);
    }

    /// Returns the requested microphone caption mode.
    fn mic_caption_mode(&self) -> MicCaptionMode {
        if self.mic_captions() {
            MicCaptionMode::Solo
        } else {
            MicCaptionMode::Off
        }
    }

    /// Applied state of the Live Captions microphone option.
    fn mic_captions_state(&self) -> MicCaptionsState;

    /// Requests switching the Live Captions recognition locale.
    fn request_caption_locale(&self, locale: CaptionLocale);

    /// Returns the applied state of the Live Captions recognition language.
    fn caption_locale_state(&self) -> CaptionLocaleState;

    /// Sets the translation and reply-gloss language.
    fn set_target_language(&self, lang: Lang);

    /// Returns the currently selected translation and reply-gloss language.
    fn target_language(&self) -> Lang;

    /// Enables or disables translating lines attributed to `Speaker::Me`.
    fn set_translate_me(&self, _on: bool) {}

    /// Returns whether lines attributed to `Speaker::Me` are translated.
    fn translate_me(&self) -> bool {
        false
    }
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
    /// Original caption text.
    pub source: String,
    /// Translated text, if translation was enabled and succeeded.
    pub translation: Option<String>,
    /// Speaker copied from `LogEntry.speaker`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<Speaker>,
    /// Language copied from `LogEntry.lang`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<Lang>,
    /// Speaker label copied from `LogEntry.speaker_label`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker_label: Option<String>,
}

/// User commands processed by a [`SessionBackend`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionCommand {
    /// Explicitly sets the operating mode.
    SetMode(WorkMode),
    /// Cycles to the next operating mode.
    CycleMode,
    /// Sets the microphone mode.
    SetMic(MicMode),
    /// Cycles to the next microphone mode.
    CycleMic,
    /// Requests switching the Live Captions recognition locale.
    SetCaptionLocale(CaptionLocale),
    /// Sets the translation and reply-gloss language.
    SetTarget(Lang),
    /// Enables or disables translating lines attributed to `Speaker::Me`.
    SetTranslateMe(bool),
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
        /// Microphone level while the microphone track is being recorded.
        mic_level: Option<Level>,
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
    /// Microphone mode and the applied Live Captions microphone state.
    Mic {
        /// Selected mode.
        mode: MicMode,
        /// Applied state (`Off` unless microphone captioning is requested).
        captions: MicCaptionsState,
    },
    /// Caption recognition language and translation target language status.
    Languages(LanguageStatus),
    /// Whether lines attributed to `Speaker::Me` are translated.
    TranslateMe(bool),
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

    /// Returns an initial snapshot of `Mode`, `Mic`, `Languages`, `Recording`, `List`, and `Player`.
    fn snapshot(&self) -> Vec<SessionUpdate>;

    /// Gracefully stops any active recording or playback and flushes outputs.
    fn shutdown(&mut self) -> Vec<SessionUpdate>;
}

// ---- Settings (`onboard-plan` section 3.3)

/// Commands sent from the UI to the settings backend.
///
/// Intentionally omits `Serialize`/`Deserialize`; [`fmt::Debug`] is hand-written and never
/// prints secret key material.
#[derive(Clone, PartialEq)]
pub enum SettingsCommand {
    /// Discover one page of local reply sessions for a picker tab.
    ListCliSessions {
        /// Tab to load.
        tab: CoachTab,
        /// Starting index within the tab's snapshot (`0` when `refresh` is `true`).
        offset: usize,
        /// Maximum sessions to return in this page.
        limit: usize,
        /// Discard any cached snapshot for `tab` before scanning.
        refresh: bool,
    },
    /// Save and activate the chosen reply coach.
    SetReplyBackend(ReplyBackend),
    /// Validate the key and list its models. `provider: None` uses [`Provider::detect`].
    SubmitKey {
        /// Secret API key pasted or entered by the user.
        key: SecretText,
        /// Explicit provider override, or `None` to auto-detect from prefix.
        provider: Option<Provider>,
        /// Custom endpoint base URL when `provider == Some(Provider::Custom)`.
        base_url: Option<String>,
    },
    /// Probe `model` for `purpose` with the pending key (or the active key when none is pending).
    ///
    /// For [`ModelPurpose::Notes`], an empty `model` means "Same as translation" and skips probing.
    Choose {
        /// Whether this model is being selected for translation, reply suggestions, or notes.
        purpose: ModelPurpose,
        /// Provider model identifier to probe (empty string resets `Notes` to same-as-translation).
        model: String,
    },
    /// Persist: `config.json`, then key store, then swap the live client. All or nothing.
    Apply,
    /// Drop the pending key and model choices.
    Cancel,
    /// Delete the stored key and fall back to `OPENAI_API_KEY` if present.
    RemoveKey,
    /// List models again with the active key.
    Refresh,
    /// Enable or disable automatic live keynotes (`notes_enabled`).
    SetNotesEnabled(bool),
    /// Discover available Obsidian and Notion export destinations off the UI thread.
    ListDestinations,
    /// Set the notes export destination (`notes_export`).
    SetExport(NotesExport),
    /// Enable or disable automatic meeting brief review (`notes_review`, `review-plan` 4.3).
    SetReview(bool),
    /// Select a Notion review database and persist it inside `notes_export` (`review-plan` 4.3).
    SetReviewDatabase {
        /// Notion database identifier.
        id: String,
        /// Human-readable Notion database title.
        title: String,
    },
    /// Discover available Notion review databases off the UI thread (`review-plan` 4.3, R-19).
    ListReviewDatabases,
    /// Trigger an immediate background check of pending brief reviews (`review-plan` 4.3, R-10).
    CheckReviews,
    /// Save the Soniox API key and reconnect with it.
    SetSonioxKey(SecretText),
    /// Delete the stored Soniox key and fall back to `SONIOX_API_KEY` if present.
    RemoveSonioxKey,
    /// Translate captions with Soniox (`true`) or the LLM provider (`soniox_native_translate`).
    SetSonioxNativeTranslate(bool),
}

impl fmt::Debug for SettingsCommand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::ListCliSessions {
                tab,
                offset,
                limit,
                refresh,
            } => f
                .debug_struct("ListCliSessions")
                .field("tab", tab)
                .field("offset", offset)
                .field("limit", limit)
                .field("refresh", refresh)
                .finish(),
            Self::SetReplyBackend(target) => {
                f.debug_tuple("SetReplyBackend").field(target).finish()
            }
            Self::SubmitKey {
                key: _,
                provider,
                base_url,
            } => f
                .debug_struct("SubmitKey")
                .field("key", &"[REDACTED]")
                .field("provider", provider)
                .field("base_url", base_url)
                .finish(),
            Self::Choose { purpose, model } => f
                .debug_struct("Choose")
                .field("purpose", purpose)
                .field("model", model)
                .finish(),
            Self::Apply => f.write_str("Apply"),
            Self::Cancel => f.write_str("Cancel"),
            Self::RemoveKey => f.write_str("RemoveKey"),
            Self::Refresh => f.write_str("Refresh"),
            Self::SetNotesEnabled(on) => f.debug_tuple("SetNotesEnabled").field(on).finish(),
            Self::ListDestinations => f.write_str("ListDestinations"),
            Self::SetExport(export) => f.debug_tuple("SetExport").field(export).finish(),
            Self::SetReview(on) => f.debug_tuple("SetReview").field(on).finish(),
            Self::SetReviewDatabase { id, title } => f
                .debug_struct("SetReviewDatabase")
                .field("id", id)
                .field("title", title)
                .finish(),
            Self::ListReviewDatabases => f.write_str("ListReviewDatabases"),
            Self::CheckReviews => f.write_str("CheckReviews"),
            Self::SetSonioxKey(_) => f.write_str("SetSonioxKey([REDACTED])"),
            Self::RemoveSonioxKey => f.write_str("RemoveSonioxKey"),
            Self::SetSonioxNativeTranslate(on) => {
                f.debug_tuple("SetSonioxNativeTranslate").field(on).finish()
            }
        }
    }
}

/// Asynchronous settings operation currently in progress.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SettingsTask {
    /// Discovering local reply sessions.
    ListingCliSessions,
    /// Persisting the selected reply coach.
    SavingReplyBackend,
    /// Listing available models from the selected provider.
    Listing,
    /// Probing a candidate model for a specific purpose.
    Probing(ModelPurpose),
    /// Persisting configuration/credentials and hot-swapping the live client.
    Applying,
    /// Removing the stored API key.
    Removing,
    /// Listing available notes export destinations via external CLIs.
    ListingDestinations,
    /// Listing available Notion review databases via external CLIs (`review-plan` 4.3).
    ListingReviewDatabases,
    /// Saving notes configuration (`notes_enabled`, `notes_export`, or `notes_review`).
    SavingNotes,
    /// Saving the Soniox key or translation preference.
    SavingSoniox,
}

const fn default_true() -> bool {
    true
}

/// Non-secret summary of the active API key shown in the Settings tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyHint {
    /// Provider associated with this key.
    pub provider: Provider,
    /// Last 4 characters of the key (or `"****"` for short keys).
    pub last4: String,
    /// Where the active key was loaded from.
    pub origin: KeyOrigin,
}

/// Non-secret summary of the active Soniox key shown in the Settings tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SonioxKeyHint {
    /// Last 4 characters of the key (or `"****"` for short keys).
    pub last4: String,
    /// Where the active key was loaded from.
    pub origin: KeyOrigin,
}

/// Persistent storage for the Soniox API key. Errors are user-facing and never contain the key.
pub trait SonioxKeyStore: Send + Sync {
    /// Loads the stored key, or `None` when nothing is stored.
    ///
    /// # Errors
    /// Returns a message when the store cannot be read.
    fn load(&self) -> Result<Option<SecretText>, String>;

    /// Stores `key`, replacing any previous one.
    ///
    /// # Errors
    /// Returns a message when the store cannot be written.
    fn save(&self, key: &SecretText) -> Result<(), String>;

    /// Deletes the stored key.
    ///
    /// # Errors
    /// Returns a message when the store cannot be changed.
    fn delete(&self) -> Result<(), String>;
}

/// Soniox key shared with running caption streams. Every [`SharedSonioxKey::set`] raises the
/// generation so a waiting stream can tell that the key changed.
#[derive(Clone, Default)]
pub struct SharedSonioxKey(Arc<Mutex<(u64, Option<SecretText>)>>);

impl SharedSonioxKey {
    /// Creates a shared key at generation 0.
    #[must_use]
    pub fn new(key: Option<SecretText>) -> Self {
        Self(Arc::new(Mutex::new((0, key))))
    }

    /// Returns the current generation and key.
    #[must_use]
    pub fn get(&self) -> (u64, Option<SecretText>) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// Replaces the key and returns the new generation.
    pub fn set(&self, key: Option<SecretText>) -> u64 {
        let mut inner = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        inner.0 += 1;
        inner.1 = key;
        inner.0
    }

    /// Whether a key is available.
    #[must_use]
    pub fn has_key(&self) -> bool {
        self.get().1.is_some()
    }

    /// Returns the current generation.
    #[must_use]
    pub fn generation(&self) -> u64 {
        self.get().0
    }
}

impl fmt::Debug for SharedSonioxKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SharedSonioxKey([REDACTED])")
    }
}

/// Snapshot of active API provider, key hint, selected models, and notes preferences.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsStatus {
    /// Active provider.
    pub provider: Provider,
    /// Effective API base URL.
    pub base_url: String,
    /// Active key summary, if any key is available.
    pub key: Option<KeyHint>,
    /// Active translation model identifier.
    pub translate_model: String,
    /// Active reply suggestion model identifier.
    pub reply_model: String,
    /// Active reply coach, independent of the API model.
    #[serde(default)]
    pub reply_backend: ReplyBackend,
    /// Whether automatic live keynotes are enabled.
    pub notes_enabled: bool,
    /// Active notes model identifier (`""` = same as translation).
    pub notes_model: String,
    /// Active notes export destination.
    pub notes_export: NotesExport,
    /// Whether automatic meeting brief review is enabled (`review-plan` 4.1, R-19).
    #[serde(default = "default_true")]
    pub notes_review: bool,
    /// Active Soniox key summary, if any key is available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub soniox_key: Option<SonioxKeyHint>,
    /// Whether Soniox translates captions itself instead of the LLM provider.
    #[serde(default = "default_true")]
    pub soniox_native_translate: bool,
}

/// Asynchronous updates produced by [`SettingsBackend`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SettingsUpdate {
    /// One page of discovered sessions for a coach tab.
    CliSessions(CliSessionPage),
    /// Current settings status snapshot.
    Status(SettingsStatus),
    /// A background settings task has started.
    Busy(SettingsTask),
    /// Result of `SubmitKey` or `Refresh`. `pending` is `true` when the key is not applied yet.
    Models {
        /// Resolved provider for this model list.
        provider: Provider,
        /// Last 4 characters of the key used to list models.
        last4: String,
        /// `true` when the listed key has not been persisted via `Apply` yet.
        pending: bool,
        /// Chat models usable for translation and reply suggestions.
        chat: Vec<ModelInfo>,
        /// Speech recognition/synthesis models (shown as a count for future multilingual phase).
        speech: Vec<ModelInfo>,
    },
    /// Model probe succeeded.
    Probed {
        /// Purpose that was probed.
        purpose: ModelPurpose,
        /// Model identifier that passed the probe.
        model: String,
        /// End-to-end probe latency in milliseconds.
        latency_ms: u64,
    },
    /// Background settings task failed; `reason` is user-facing and never contains the key.
    Failed {
        /// Task that failed.
        task: SettingsTask,
        /// User-facing error explanation.
        reason: String,
    },
    /// Settings were persisted and applied to the live runtime.
    Applied(SettingsStatus),
    /// Result of [`SettingsCommand::ListDestinations`].
    Destinations {
        /// Discovered export destinations.
        items: Vec<Destination>,
        /// Short user-facing problems reported while discovering destinations (N-C12).
        problems: Vec<String>,
    },
    /// Result of [`SettingsCommand::ListReviewDatabases`] (`review-plan` 4.3, R-19).
    ReviewDatabases {
        /// Discovered Notion database candidates.
        items: Vec<ReviewDatabase>,
        /// Short user-facing problems reported while discovering databases.
        problems: Vec<String>,
    },
}

/// Non-blocking settings backend. Network work runs off the caller's thread.
pub trait SettingsBackend: Send {
    /// Enqueues a settings command without blocking.
    fn send(&mut self, cmd: SettingsCommand);
    /// Drains all completed updates available since the last poll.
    fn poll(&mut self) -> Vec<SettingsUpdate>;
    /// Returns the latest known settings status snapshot.
    fn status(&self) -> SettingsStatus;
}

#[cfg(test)]
mod tests {
    use std::thread;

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
    fn mic_mode_cycle_parse_as_str_and_capability_table() {
        assert_eq!(MicMode::default(), MicMode::Off);
        assert_eq!(MicMode::Off.next(), MicMode::Record);
        assert_eq!(MicMode::Record.next(), MicMode::Transcribe);
        assert_eq!(MicMode::Transcribe.next(), MicMode::Room);
        assert_eq!(MicMode::Room.next(), MicMode::Off);

        let rows = [
            (MicMode::Off, "off", false, false),
            (MicMode::Record, "record", true, false),
            (MicMode::Transcribe, "transcribe", true, true),
            (MicMode::Room, "room", true, true),
        ];
        for (mode, text, records, captions) in rows {
            assert_eq!(mode.as_str(), text);
            assert_eq!(MicMode::parse(text), Some(mode));
            assert_eq!(mode.records(), records);
            assert_eq!(mode.captions(), captions);
            assert_eq!(mode.is_room(), mode == MicMode::Room);
            let serialized = serde_json::to_string(&mode).unwrap();
            assert_eq!(serialized, format!("\"{text}\""));
            assert_eq!(serde_json::from_str::<MicMode>(&serialized).unwrap(), mode);
        }
        assert_eq!(MicMode::parse(""), None);
        assert_eq!(MicMode::parse("Off"), None);
    }

    #[test]
    fn mic_caption_mode_from_u8_and_from_mic() {
        for (mic, expected) in [
            (MicMode::Off, MicCaptionMode::Off),
            (MicMode::Record, MicCaptionMode::Off),
            (MicMode::Transcribe, MicCaptionMode::Solo),
            (MicMode::Room, MicCaptionMode::Room),
        ] {
            assert_eq!(MicCaptionMode::from_mic(mic, true), expected);
            assert_eq!(MicCaptionMode::from_mic(mic, false), MicCaptionMode::Off);
            assert_eq!(MicCaptionMode::from_u8(expected as u8), expected);
        }
        assert_eq!(MicCaptionMode::from_u8(9), MicCaptionMode::Off);
    }

    #[test]
    fn shared_soniox_key_clones_see_changes_and_debug_is_redacted() {
        let shared = SharedSonioxKey::new(None);
        let reader = shared.clone();
        assert_eq!(reader.get(), (0, None));
        assert!(!reader.has_key());

        let key = SecretText::new("soniox-topsecret-9876");
        assert_eq!(shared.set(key.clone()), 1);
        assert_eq!(reader.get(), (1, key));
        assert!(reader.has_key());
        assert_eq!(format!("{reader:?}"), "SharedSonioxKey([REDACTED])");

        assert_eq!(shared.set(None), 2);
        assert_eq!(reader.generation(), 2);
        assert!(!reader.has_key());
    }

    #[test]
    fn speaker_and_transcript_line_serialization() {
        for (speaker, expected) in [
            (Speaker::Them, "\"them\""),
            (Speaker::Me, "\"me\""),
            (Speaker::Unknown, "\"unknown\""),
        ] {
            assert_eq!(serde_json::to_string(&speaker).unwrap(), expected);
            assert_eq!(serde_json::from_str::<Speaker>(expected).unwrap(), speaker);
        }

        let line_none = TranscriptLine {
            sentence: 1,
            pos: AudioPos {
                part: 1,
                offset_ms: 500,
            },
            end_ms: Some(1_000),
            at: rtt_core::Timestamp::from_millis(42),
            source: "hi".to_string(),
            translation: None,
            speaker: None,
            lang: None,
            speaker_label: None,
        };
        let json_none = serde_json::to_string(&line_none).unwrap();
        assert!(!json_none.contains("speaker"));
        assert!(!json_none.contains("lang"));
        assert_eq!(
            serde_json::from_str::<TranscriptLine>(&json_none).unwrap(),
            line_none
        );

        let line_them = TranscriptLine {
            speaker: Some(Speaker::Them),
            ..line_none
        };
        let json_them = serde_json::to_string(&line_them).unwrap();
        assert!(json_them.contains("\"speaker\":\"them\""));
        assert_eq!(
            serde_json::from_str::<TranscriptLine>(&json_them).unwrap(),
            line_them
        );
    }

    #[test]
    fn k2_transcript_line_reads_legacy_json_without_lang_and_roundtrips_with_lang() {
        let legacy_json = r#"{"sentence":1,"pos":{"part":1,"offset_ms":500},"end_ms":1000,"at":42,"source":"hi","translation":"안녕"}"#;
        let parsed: TranscriptLine = serde_json::from_str(legacy_json).unwrap();
        assert_eq!(parsed.lang, None);
        assert_eq!(parsed.speaker, None);

        let with_lang = TranscriptLine {
            lang: Some(Lang::Ja),
            ..parsed
        };
        let json = serde_json::to_string(&with_lang).unwrap();
        assert!(json.contains("\"lang\":\"ja\""));
        assert_eq!(
            serde_json::from_str::<TranscriptLine>(&json).unwrap(),
            with_lang
        );
    }

    #[test]
    fn caption_locale_switch_roundtrip() {
        let sw = CaptionLocaleSwitch::new(CaptionLocaleState::Unknown);
        assert_eq!(sw.desired(), None);
        assert_eq!(sw.state(), CaptionLocaleState::Unknown);

        sw.request(CaptionLocale::KoKr);
        assert_eq!(sw.desired(), Some(CaptionLocale::KoKr));

        sw.set_state(CaptionLocaleState::Applying {
            to: CaptionLocale::KoKr,
        });
        assert_eq!(
            sw.state(),
            CaptionLocaleState::Applying {
                to: CaptionLocale::KoKr
            }
        );

        sw.set_state(CaptionLocaleState::Set(CaptionLocale::KoKr));
        assert_eq!(sw.state(), CaptionLocaleState::Set(CaptionLocale::KoKr));

        assert_eq!(sw.take_desired(), Some(CaptionLocale::KoKr));
        assert_eq!(sw.desired(), None);
        assert_eq!(sw.take_desired(), None);

        // LF-T4: requesting the same locale again makes it takeable again.
        sw.request(CaptionLocale::KoKr);
        assert_eq!(sw.take_desired(), Some(CaptionLocale::KoKr));
    }

    #[test]
    fn speaker_params_defaults_and_partial_deserialization() {
        let d = SpeakerParams::default();
        assert_eq!(d.floor_margin_db, 12.0);
        assert_eq!(d.abs_floor_db, -50.0);
        assert_eq!(d.lag_min_ms, 300);
        assert_eq!(d.lag_max_ms, 1_800);
        assert_eq!(d.min_voiced_ms, 300);
        assert_eq!(d.dominance, 2.0);
        assert!(!d.translate_me);

        let partial: SpeakerParams =
            serde_json::from_str(r#"{"lag_max_ms": 2200, "translate_me": true}"#).unwrap();
        assert_eq!(partial.floor_margin_db, 12.0);
        assert_eq!(partial.abs_floor_db, -50.0);
        assert_eq!(partial.lag_min_ms, 300);
        assert_eq!(partial.lag_max_ms, 2_200);
        assert_eq!(partial.min_voiced_ms, 300);
        assert_eq!(partial.dominance, 2.0);
        assert!(partial.translate_me);

        let empty: SpeakerParams = serde_json::from_str("{}").unwrap();
        assert_eq!(empty, d);
    }

    #[test]
    fn mic_captions_switch_roundtrip_and_multithreaded_access() {
        let sw = Arc::new(MicCaptionsSwitch::new());
        assert!(!sw.desired());
        assert_eq!(sw.state(), MicCaptionsState::Off);

        sw.set_desired(true);
        assert!(sw.desired());
        sw.set_state(MicCaptionsState::Pending);
        assert_eq!(sw.state(), MicCaptionsState::Pending);
        sw.set_state(MicCaptionsState::On);
        assert_eq!(sw.state(), MicCaptionsState::On);
        sw.set_state(MicCaptionsState::Failed("permission denied".to_string()));
        assert_eq!(
            sw.state(),
            MicCaptionsState::Failed("permission denied".to_string())
        );

        let mut handles = Vec::new();
        for i in 0..4 {
            let sw_clone = Arc::clone(&sw);
            handles.push(thread::spawn(move || {
                for step in 0..200 {
                    sw_clone.set_desired((step + i) % 2 == 0);
                    let _ = sw_clone.desired();
                    let next_state = match (step + i) % 4 {
                        0 => MicCaptionsState::Off,
                        1 => MicCaptionsState::Pending,
                        2 => MicCaptionsState::On,
                        _ => MicCaptionsState::Failed("err".to_string()),
                    };
                    sw_clone.set_state(next_state);
                    let _ = sw_clone.state();
                }
            }));
        }
        for h in handles {
            h.join().unwrap();
        }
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
        assert_eq!(SESSION_CONTRACT_VERSION, 12);
        assert_eq!(WorkMode::default(), WorkMode::Translate);
        assert_eq!(MicMode::default(), MicMode::Off);
        assert_eq!(MicCaptionsState::default(), MicCaptionsState::Off);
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
    fn k2_settings_command_debug_never_prints_secret() {
        let secret = SecretText::new("sk-ant-topsecret-9876").expect("secret");
        let cmd = SettingsCommand::SubmitKey {
            key: secret,
            provider: Some(Provider::Anthropic),
            base_url: None,
        };
        let dbg = format!("{cmd:?}");
        assert!(!dbg.contains("sk-ant-topsecret-9876"));
        assert!(!dbg.contains("9876"));
        assert!(dbg.contains("[REDACTED]"));

        let soniox = SecretText::new("soniox-topsecret-9876").expect("secret");
        assert_eq!(
            format!("{:?}", SettingsCommand::SetSonioxKey(soniox)),
            "SetSonioxKey([REDACTED])"
        );
    }

    #[test]
    fn traits_are_object_safe() {
        fn _assert_recorder(_: Box<dyn Recorder>) {}
        fn _assert_player(_: Box<dyn Player>) {}
        fn _assert_gate(_: Arc<dyn EngineGate>) {}
        fn _assert_backend(_: &mut dyn SessionBackend) {}
        fn _assert_activity_meter(_: Arc<dyn ActivityMeter>) {}
        fn _assert_soniox_key_store(_: Arc<dyn SonioxKeyStore>) {}
        fn _assert_settings_backend(_: Box<dyn SettingsBackend>) {}
        fn _assert_note_taker(_: Arc<dyn NoteTaker>) {}
        fn _assert_note_sink(_: Arc<dyn NoteSink>) {}
        fn _assert_destination_lister(_: Arc<dyn DestinationLister>) {}
        fn _assert_review_db_lister(_: Arc<dyn ReviewDbLister>) {}
        fn _assert_review_trigger(_: Arc<dyn ReviewTrigger>) {}
    }

    #[test]
    fn nt1_session_notes_settings_contract_roundtrip() {
        assert_eq!(SESSION_CONTRACT_VERSION, 12);

        let status = SettingsStatus {
            provider: Provider::OpenAi,
            base_url: "https://api.openai.com/v1".to_string(),
            key: None,
            translate_model: "gpt-6-luna".to_string(),
            reply_backend: ReplyBackend::Api,
            reply_model: "gpt-6-luna".to_string(),
            notes_enabled: true,
            notes_model: String::new(),
            notes_export: NotesExport::Obsidian {
                vault: "v1".to_string(),
                vault_name: "Vault".to_string(),
                folder: "RTT".to_string(),
            },
            notes_review: true,
            soniox_key: None,
            soniox_native_translate: true,
        };
        let status_json = serde_json::to_string(&status).unwrap();
        assert!(!status_json.contains("soniox_key"));
        let mut legacy = serde_json::to_value(&status).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("soniox_native_translate");
        assert_eq!(
            serde_json::from_value::<SettingsStatus>(legacy).unwrap(),
            status
        );
        assert_eq!(
            serde_json::from_str::<SettingsStatus>(&status_json).unwrap(),
            status
        );

        let upd = SettingsUpdate::Destinations {
            items: vec![Destination {
                export: NotesExport::Off,
                label: "Off".to_string(),
            }],
            problems: vec!["Obsidian CLI not found".to_string()],
        };
        let upd_json = serde_json::to_string(&upd).unwrap();
        assert_eq!(
            serde_json::from_str::<SettingsUpdate>(&upd_json).unwrap(),
            upd
        );

        let db_upd = SettingsUpdate::ReviewDatabases {
            items: vec![ReviewDatabase {
                id: "db-1".to_string(),
                title: "Reviews".to_string(),
                valid: true,
            }],
            problems: Vec::new(),
        };
        let db_upd_json = serde_json::to_string(&db_upd).unwrap();
        assert_eq!(
            serde_json::from_str::<SettingsUpdate>(&db_upd_json).unwrap(),
            db_upd
        );

        for task in [
            SettingsTask::ListingDestinations,
            SettingsTask::ListingReviewDatabases,
            SettingsTask::SavingNotes,
            SettingsTask::SavingSoniox,
        ] {
            let task_json = serde_json::to_string(&task).unwrap();
            assert_eq!(
                serde_json::from_str::<SettingsTask>(&task_json).unwrap(),
                task
            );
        }

        let cmds = [
            SettingsCommand::SetNotesEnabled(false),
            SettingsCommand::ListDestinations,
            SettingsCommand::SetExport(NotesExport::Off),
            SettingsCommand::SetReview(true),
            SettingsCommand::SetReviewDatabase {
                id: "db-1".to_string(),
                title: "Reviews".to_string(),
            },
            SettingsCommand::ListReviewDatabases,
            SettingsCommand::CheckReviews,
        ];
        assert!(format!("{:?}", cmds[0]).contains("SetNotesEnabled"));
        assert_eq!(format!("{:?}", cmds[1]), "ListDestinations");
        assert!(format!("{:?}", cmds[2]).contains("SetExport"));
        assert!(format!("{:?}", cmds[3]).contains("SetReview"));
        assert!(format!("{:?}", cmds[4]).contains("SetReviewDatabase"));
        assert_eq!(format!("{:?}", cmds[5]), "ListReviewDatabases");
        assert_eq!(format!("{:?}", cmds[6]), "CheckReviews");
    }
}
