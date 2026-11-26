//! Public fake implementations of [`Recorder`], [`Player`], and [`EngineGate`] for tests
//! and TUI demo harnesses.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use rtt_core::{CaptionLocale, Lang};
use rtt_session_core::{
    AudioCodec, AudioError, AudioErrorKind, CaptionLocaleState, EngineGate, Level, MediaInfo,
    MicCaptionsState, PartInfo, Player, Recorder, RecorderConfig, TrackSpec,
};

use crate::media_probe::probe_audio_file;

/// Default sample rate reported by [`FakeRecorder`] and [`FakePlayer`].
pub const DEFAULT_FAKE_SAMPLE_RATE: u32 = 48_000;

/// Default media duration reported by [`FakePlayer`] when no override or file header is found.
pub const DEFAULT_FAKE_DURATION_MS: u64 = 60_000;

#[derive(Debug)]
struct FakeRecorderInner {
    recording: bool,
    current_path: Option<PathBuf>,
    current_cfg: Option<RecorderConfig>,
    elapsed_ms: u64,
    level: Level,
    sample_rate: u32,
    create_stub_files: bool,
    started_paths: Vec<PathBuf>,
    start_count: usize,
    stop_count: usize,
    next_start_error: Option<AudioError>,
    next_stop_error: Option<AudioError>,
    pending_failure: Option<AudioError>,
    unsupported_codecs: Vec<AudioCodec>,
}

/// Controllable fake [`Recorder`] backed by shared state so callers can clone and inspect it.
#[derive(Debug, Clone)]
pub struct FakeRecorder {
    inner: Arc<Mutex<FakeRecorderInner>>,
}

impl Default for FakeRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeRecorder {
    /// Creates a new [`FakeRecorder`] that writes minimal stub audio files on `start`.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(FakeRecorderInner {
                recording: false,
                current_path: None,
                current_cfg: None,
                elapsed_ms: 0,
                level: Level::default(),
                sample_rate: DEFAULT_FAKE_SAMPLE_RATE,
                create_stub_files: true,
                started_paths: Vec::new(),
                start_count: 0,
                stop_count: 0,
                next_start_error: None,
                next_stop_error: None,
                pending_failure: None,
                unsupported_codecs: Vec::new(),
            })),
        }
    }

    /// Configures whether `start` creates a stub file at `out_path` (default `true`).
    pub fn set_create_stub_files(&self, enabled: bool) {
        self.lock().create_stub_files = enabled;
    }

    /// Marks `codec` as unsupported so `start` returns `AudioErrorKind::Unsupported`.
    pub fn set_unsupported_codec(&self, codec: AudioCodec) {
        let mut g = self.lock();
        if !g.unsupported_codecs.contains(&codec) {
            g.unsupported_codecs.push(codec);
        }
    }

    /// Sets the reported elapsed recording duration in milliseconds.
    pub fn set_elapsed_ms(&self, ms: u64) {
        self.lock().elapsed_ms = ms;
    }

    /// Advances the reported elapsed recording duration by `delta_ms`.
    pub fn advance_elapsed_ms(&self, delta_ms: u64) {
        let mut g = self.lock();
        g.elapsed_ms = g.elapsed_ms.saturating_add(delta_ms);
    }

    /// Sets the reported live audio input level.
    pub fn set_level(&self, level: Level) {
        self.lock().level = level;
    }

    /// Sets the sample rate reported in [`PartInfo`].
    pub fn set_sample_rate(&self, hz: u32) {
        self.lock().sample_rate = hz;
    }

    /// Forces the next `start` call to return `err`.
    pub fn fail_next_start(&self, err: AudioError) {
        self.lock().next_start_error = Some(err);
    }

    /// Forces the next `stop` call to return `err`.
    pub fn fail_next_stop(&self, err: AudioError) {
        self.lock().next_stop_error = Some(err);
    }

    /// Simulates an asynchronous capture failure (e.g. device unplugged).
    ///
    /// Finalizes the stub file, stops recording, and queues `err` for [`Recorder::take_failure`].
    pub fn inject_failure(&self, err: AudioError) {
        let mut g = self.lock();
        if g.create_stub_files {
            if let (Some(path), Some(cfg)) = (&g.current_path, g.current_cfg) {
                let _ = write_stub_audio_file(
                    path,
                    cfg.codec,
                    g.sample_rate,
                    cfg.channels,
                    g.elapsed_ms,
                );
            }
        }
        g.recording = false;
        g.pending_failure = Some(err);
    }

    /// Returns all output paths passed to successful `start` calls.
    #[must_use]
    pub fn started_paths(&self) -> Vec<PathBuf> {
        self.lock().started_paths.clone()
    }

    /// Returns the number of successful `start` calls.
    #[must_use]
    pub fn start_count(&self) -> usize {
        self.lock().start_count
    }

    /// Returns the number of successful `stop` calls.
    #[must_use]
    pub fn stop_count(&self) -> usize {
        self.lock().stop_count
    }

    /// Returns the [`RecorderConfig`] from the most recent `start` call.
    #[must_use]
    pub fn last_config(&self) -> Option<RecorderConfig> {
        self.lock().current_cfg
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeRecorderInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

impl Recorder for FakeRecorder {
    fn start(&mut self, out_path: &Path, cfg: &RecorderConfig) -> Result<(), AudioError> {
        let mut g = self.lock();
        if let Some(err) = g.next_start_error.take() {
            return Err(err);
        }
        if g.unsupported_codecs.contains(&cfg.codec) {
            return Err(AudioError::new(
                AudioErrorKind::Unsupported,
                format!("codec {:?} unsupported by fake recorder", cfg.codec),
            ));
        }
        if g.recording {
            return Err(AudioError::new(
                AudioErrorKind::Busy,
                "recorder already active",
            ));
        }
        if out_path.exists() {
            return Err(AudioError::new(
                AudioErrorKind::Io,
                "output path already exists",
            ));
        }
        if g.create_stub_files {
            write_stub_audio_file(out_path, cfg.codec, g.sample_rate, cfg.channels, 0).map_err(
                |e| AudioError::new(AudioErrorKind::Io, format!("stub write failed: {e}")),
            )?;
        }
        g.recording = true;
        g.current_path = Some(out_path.to_path_buf());
        g.current_cfg = Some(*cfg);
        g.elapsed_ms = 0;
        g.started_paths.push(out_path.to_path_buf());
        g.start_count += 1;
        Ok(())
    }

    fn is_recording(&self) -> bool {
        self.lock().recording
    }

    fn elapsed_ms(&self) -> u64 {
        self.lock().elapsed_ms
    }

    fn level(&self) -> Level {
        self.lock().level
    }

    fn stop(&mut self) -> Result<PartInfo, AudioError> {
        let mut g = self.lock();
        if let Some(err) = g.next_stop_error.take() {
            g.recording = false;
            return Err(err);
        }
        if !g.recording {
            return Err(AudioError::new(
                AudioErrorKind::NotLoaded,
                "recorder is not active",
            ));
        }
        let cfg = g.current_cfg.unwrap_or_default();
        let duration_ms = g.elapsed_ms;
        let sample_rate = g.sample_rate;
        let bytes = if g.create_stub_files {
            if let Some(path) = &g.current_path {
                let _ =
                    write_stub_audio_file(path, cfg.codec, sample_rate, cfg.channels, duration_ms);
                fs::metadata(path).map(|m| m.len()).unwrap_or(0)
            } else {
                0
            }
        } else {
            0
        };
        g.recording = false;
        g.stop_count += 1;
        Ok(PartInfo {
            codec: cfg.codec,
            sample_rate,
            channels: cfg.channels,
            duration_ms,
            bytes,
        })
    }

    fn take_failure(&mut self) -> Option<AudioError> {
        self.lock().pending_failure.take()
    }
}

#[derive(Debug)]
struct FakePlayerInner {
    loaded_path: Option<PathBuf>,
    duration_ms: Option<u64>,
    default_duration_ms: Option<u64>,
    file_durations: HashMap<PathBuf, Option<u64>>,
    position_ms: u64,
    playing: bool,
    finished: bool,
    loaded_paths: Vec<PathBuf>,
    loaded_tracks_calls: Vec<Vec<TrackSpec>>,
    next_load_error: Option<AudioError>,
    next_load_tracks_error: Option<AudioError>,
    next_seek_error: Option<AudioError>,
    pending_failure: Option<AudioError>,
}

/// Controllable fake [`Player`] backed by shared state so callers can clone and inspect it.
#[derive(Debug, Clone)]
pub struct FakePlayer {
    inner: Arc<Mutex<FakePlayerInner>>,
}

impl Default for FakePlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl FakePlayer {
    /// Creates a new [`FakePlayer`] with a default media duration of 60 seconds.
    #[must_use]
    pub fn new() -> Self {
        Self {
            inner: Arc::new(Mutex::new(FakePlayerInner {
                loaded_path: None,
                duration_ms: None,
                default_duration_ms: Some(DEFAULT_FAKE_DURATION_MS),
                file_durations: HashMap::new(),
                position_ms: 0,
                playing: false,
                finished: false,
                loaded_paths: Vec::new(),
                loaded_tracks_calls: Vec::new(),
                next_load_error: None,
                next_load_tracks_error: None,
                next_seek_error: None,
                pending_failure: None,
            })),
        }
    }

    /// Sets the fallback duration returned by `load` when no per-file override or header exists.
    pub fn set_default_duration_ms(&self, duration_ms: Option<u64>) {
        self.lock().default_duration_ms = duration_ms;
    }

    /// Overrides the duration reported when `path` is loaded.
    pub fn set_file_duration(&self, path: impl Into<PathBuf>, duration_ms: Option<u64>) {
        self.lock().file_durations.insert(path.into(), duration_ms);
    }

    /// Directly sets the current playback position in milliseconds.
    pub fn set_position_ms(&self, ms: u64) {
        let mut g = self.lock();
        if let Some(dur) = g.duration_ms {
            if ms >= dur {
                g.position_ms = dur;
                g.playing = false;
                g.finished = true;
                return;
            }
        }
        g.position_ms = ms;
        g.finished = false;
    }

    /// Advances playback position by `delta_ms` while marking finished if the end is reached.
    pub fn advance_position_ms(&self, delta_ms: u64) {
        let mut g = self.lock();
        let next = g.position_ms.saturating_add(delta_ms);
        if let Some(dur) = g.duration_ms {
            if next >= dur {
                g.position_ms = dur;
                g.playing = false;
                g.finished = true;
                return;
            }
        }
        g.position_ms = next;
    }

    /// Immediately marks the currently loaded track as finished at its end position.
    pub fn mark_finished(&self) {
        let mut g = self.lock();
        if let Some(dur) = g.duration_ms {
            g.position_ms = dur;
        }
        g.playing = false;
        g.finished = true;
    }

    /// Forces the next `load` call to return `err`.
    pub fn fail_next_load(&self, err: AudioError) {
        self.lock().next_load_error = Some(err);
    }

    /// Forces the next `load_tracks` call to return `err`.
    pub fn fail_next_load_tracks(&self, err: AudioError) {
        self.lock().next_load_tracks_error = Some(err);
    }

    /// Forces the next `seek_to` call to return `err`.
    pub fn fail_next_seek(&self, err: AudioError) {
        self.lock().next_seek_error = Some(err);
    }

    /// Queues an asynchronous playback failure returned once by [`Player::take_failure`].
    pub fn inject_failure(&self, err: AudioError) {
        let mut g = self.lock();
        g.playing = false;
        g.pending_failure = Some(err);
    }

    /// Returns all paths passed to successful `load` (or primary track of `load_tracks`) calls.
    #[must_use]
    pub fn loaded_paths(&self) -> Vec<PathBuf> {
        self.lock().loaded_paths.clone()
    }

    /// Returns all track slices passed to successful `load_tracks` calls.
    #[must_use]
    pub fn loaded_tracks_calls(&self) -> Vec<Vec<TrackSpec>> {
        self.lock().loaded_tracks_calls.clone()
    }

    /// Returns the currently loaded primary path, if any.
    #[must_use]
    pub fn current_path(&self) -> Option<PathBuf> {
        self.lock().loaded_path.clone()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakePlayerInner> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn load_primary_locked(g: &mut FakePlayerInner, path: &Path) -> Result<MediaInfo, AudioError> {
        if !path.is_file() {
            return Err(AudioError::new(
                AudioErrorKind::Io,
                "media file does not exist",
            ));
        }
        let probed = probe_audio_file(path);
        let duration_ms = if let Some(&override_dur) = g.file_durations.get(path) {
            override_dur
        } else if let Some(p) = probed {
            Some(p.duration_ms)
        } else {
            g.default_duration_ms
        };
        let sample_rate = probed.map_or(DEFAULT_FAKE_SAMPLE_RATE, |p| p.sample_rate);
        let channels = probed.map_or(1, |p| p.channels);

        g.loaded_path = Some(path.to_path_buf());
        g.duration_ms = duration_ms;
        g.position_ms = 0;
        g.playing = false;
        g.finished = false;
        g.loaded_paths.push(path.to_path_buf());

        Ok(MediaInfo {
            duration_ms,
            sample_rate,
            channels,
        })
    }
}

impl Player for FakePlayer {
    fn load(&mut self, path: &Path) -> Result<MediaInfo, AudioError> {
        let mut g = self.lock();
        if let Some(err) = g.next_load_error.take() {
            g.loaded_path = None;
            g.duration_ms = None;
            g.position_ms = 0;
            g.playing = false;
            g.finished = false;
            return Err(err);
        }
        Self::load_primary_locked(&mut g, path)
    }

    fn load_tracks(&mut self, tracks: &[TrackSpec]) -> Result<MediaInfo, AudioError> {
        let mut g = self.lock();
        if let Some(err) = g.next_load_tracks_error.take() {
            g.loaded_path = None;
            g.duration_ms = None;
            g.position_ms = 0;
            g.playing = false;
            g.finished = false;
            return Err(err);
        }
        let Some(primary) = tracks.first() else {
            g.loaded_path = None;
            g.duration_ms = None;
            g.position_ms = 0;
            g.playing = false;
            g.finished = false;
            return Err(AudioError::new(
                AudioErrorKind::NotLoaded,
                "no tracks provided",
            ));
        };
        for track in tracks {
            if !track.path.is_file() {
                g.loaded_path = None;
                g.duration_ms = None;
                g.position_ms = 0;
                g.playing = false;
                g.finished = false;
                return Err(AudioError::new(
                    AudioErrorKind::Io,
                    "track file does not exist",
                ));
            }
        }
        let info = Self::load_primary_locked(&mut g, &primary.path)?;
        g.loaded_tracks_calls.push(tracks.to_vec());
        Ok(info)
    }

    fn play(&mut self) {
        let mut g = self.lock();
        if g.loaded_path.is_some() && !g.finished {
            g.playing = true;
        }
    }

    fn pause(&mut self) {
        self.lock().playing = false;
    }

    fn is_playing(&self) -> bool {
        self.lock().playing
    }

    fn seek_to(&mut self, ms: u64) -> Result<(), AudioError> {
        let mut g = self.lock();
        if let Some(err) = g.next_seek_error.take() {
            return Err(err);
        }
        if g.loaded_path.is_none() {
            return Err(AudioError::new(
                AudioErrorKind::NotLoaded,
                "no media loaded",
            ));
        }
        let clamped = match g.duration_ms {
            Some(dur) => ms.min(dur),
            None => ms,
        };
        g.position_ms = clamped;
        g.finished = g.duration_ms.is_some_and(|dur| dur > 0 && clamped >= dur);
        if g.finished {
            g.playing = false;
        }
        Ok(())
    }

    fn position_ms(&self) -> u64 {
        self.lock().position_ms
    }

    fn is_finished(&self) -> bool {
        self.lock().finished
    }

    fn unload(&mut self) {
        let mut g = self.lock();
        g.loaded_path = None;
        g.duration_ms = None;
        g.position_ms = 0;
        g.playing = false;
        g.finished = false;
    }

    fn take_failure(&mut self) -> Option<AudioError> {
        self.lock().pending_failure.take()
    }
}

/// Controllable fake [`EngineGate`] recording all state transitions.
#[derive(Debug, Clone)]
pub struct FakeEngineGate {
    captions: Arc<AtomicBool>,
    translation: Arc<AtomicBool>,
    mic_captions: Arc<AtomicBool>,
    mic_state: Arc<Mutex<MicCaptionsState>>,
    caption_locale_state: Arc<Mutex<CaptionLocaleState>>,
    requested_locales: Arc<Mutex<Vec<CaptionLocale>>>,
    target_language: Arc<Mutex<Lang>>,
    history: Arc<Mutex<Vec<(bool, bool)>>>,
    mic_history: Arc<Mutex<Vec<bool>>>,
}

impl Default for FakeEngineGate {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeEngineGate {
    /// Creates a new [`FakeEngineGate`] with both captions and translation initially enabled.
    #[must_use]
    pub fn new() -> Self {
        Self {
            captions: Arc::new(AtomicBool::new(true)),
            translation: Arc::new(AtomicBool::new(true)),
            mic_captions: Arc::new(AtomicBool::new(false)),
            mic_state: Arc::new(Mutex::new(MicCaptionsState::Off)),
            caption_locale_state: Arc::new(Mutex::new(CaptionLocaleState::Set(
                CaptionLocale::EnUs,
            ))),
            requested_locales: Arc::new(Mutex::new(Vec::new())),
            target_language: Arc::new(Mutex::new(Lang::Ko)),
            history: Arc::new(Mutex::new(Vec::new())),
            mic_history: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Sets the simulated applied [`MicCaptionsState`] returned by [`EngineGate::mic_captions_state`].
    pub fn set_mic_captions_state(&self, state: MicCaptionsState) {
        let mut guard = self
            .mic_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = state;
    }

    /// Sets the simulated applied [`CaptionLocaleState`] returned by
    /// [`EngineGate::caption_locale_state`].
    pub fn set_caption_locale_state(&self, state: CaptionLocaleState) {
        let mut guard = self
            .caption_locale_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        *guard = state;
    }

    /// Returns recorded locales requested via [`EngineGate::request_caption_locale`].
    #[must_use]
    pub fn requested_caption_locales(&self) -> Vec<CaptionLocale> {
        self.requested_locales
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Returns recorded `(captions, translation)` pairs after each setter call.
    #[must_use]
    pub fn history(&self) -> Vec<(bool, bool)> {
        self.history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Returns recorded `mic_captions` values written via [`EngineGate::set_mic_captions`].
    #[must_use]
    pub fn mic_captions_history(&self) -> Vec<bool> {
        self.mic_history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

impl EngineGate for FakeEngineGate {
    fn set_captions(&self, on: bool) {
        self.captions.store(on, Ordering::SeqCst);
        let tr = self.translation.load(Ordering::SeqCst);
        self.history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((on, tr));
    }

    fn set_translation(&self, on: bool) {
        self.translation.store(on, Ordering::SeqCst);
        let cap = self.captions.load(Ordering::SeqCst);
        self.history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((cap, on));
    }

    fn captions(&self) -> bool {
        self.captions.load(Ordering::SeqCst)
    }

    fn translation(&self) -> bool {
        self.translation.load(Ordering::SeqCst)
    }

    fn set_mic_captions(&self, on: bool) {
        let prev = self.mic_captions.swap(on, Ordering::SeqCst);
        self.mic_history
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(on);
        let mut st = self
            .mic_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if !on {
            *st = MicCaptionsState::Off;
        } else if !prev && *st == MicCaptionsState::Off {
            *st = MicCaptionsState::Pending;
        }
    }

    fn mic_captions(&self) -> bool {
        self.mic_captions.load(Ordering::SeqCst)
    }

    fn mic_captions_state(&self) -> MicCaptionsState {
        self.mic_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn request_caption_locale(&self, locale: CaptionLocale) {
        self.requested_locales
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(locale);
    }

    fn caption_locale_state(&self) -> CaptionLocaleState {
        self.caption_locale_state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    fn set_target_language(&self, lang: Lang) {
        *self
            .target_language
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = lang;
    }

    fn target_language(&self) -> Lang {
        *self
            .target_language
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

/// Writes a minimal valid FLAC or WAV header stub so tests and S-8 probes can inspect it.
pub fn write_stub_audio_file(
    path: &Path,
    codec: AudioCodec,
    sample_rate: u32,
    channels: u16,
    duration_ms: u64,
) -> std::io::Result<()> {
    let bytes = match codec {
        AudioCodec::Flac => build_minimal_flac_header(sample_rate, channels, duration_ms),
        AudioCodec::Wav => build_minimal_wav_header(sample_rate, channels, duration_ms),
    };
    fs::write(path, bytes)
}

/// Builds a 42-byte FLAC `fLaC` + `STREAMINFO` header encoding `sample_rate`, `channels`,
/// and `total_samples` corresponding to `duration_ms`.
#[must_use]
pub fn build_minimal_flac_header(sample_rate: u32, channels: u16, duration_ms: u64) -> Vec<u8> {
    let sr = sample_rate.clamp(1, 0xF_FFFF);
    let ch_minus_1 = channels.clamp(1, 8) - 1;
    let bps_minus_1: u8 = 15; // 16-bit PCM
    let total_samples = ((u128::from(sr) * u128::from(duration_ms)) / 1_000) as u64;

    let mut buf = vec![0u8; 42];
    buf[0..4].copy_from_slice(b"fLaC");
    // Last metadata block (0x80) | STREAMINFO (0x00), length = 34
    buf[4] = 0x80;
    buf[5] = 0x00;
    buf[6] = 0x00;
    buf[7] = 34;

    // STREAMINFO bytes 10..18 -> file bytes 18..26
    buf[18] = ((sr >> 12) & 0xFF) as u8;
    buf[19] = ((sr >> 4) & 0xFF) as u8;
    buf[20] = (((sr & 0x0F) << 4) as u8) | ((ch_minus_1 as u8) << 1) | ((bps_minus_1 >> 4) & 0x01);
    buf[21] = ((bps_minus_1 & 0x0F) << 4) | (((total_samples >> 32) & 0x0F) as u8);
    buf[22] = ((total_samples >> 24) & 0xFF) as u8;
    buf[23] = ((total_samples >> 16) & 0xFF) as u8;
    buf[24] = ((total_samples >> 8) & 0xFF) as u8;
    buf[25] = (total_samples & 0xFF) as u8;
    buf
}

/// Builds a minimal 16-bit PCM RIFF/WAVE file with enough zero bytes for `duration_ms`
/// (capped to keep stub files small; exact length when `duration_ms <= 5_000`).
#[must_use]
pub fn build_minimal_wav_header(sample_rate: u32, channels: u16, duration_ms: u64) -> Vec<u8> {
    let sr = sample_rate.max(1);
    let ch = channels.max(1);
    let bits_per_sample: u16 = 16;
    let block_align = ch.saturating_mul(bits_per_sample / 8);
    let byte_rate = sr.saturating_mul(u32::from(block_align));
    let exact_bytes = ((u128::from(byte_rate) * u128::from(duration_ms)) / 1_000) as usize;
    let aligned_bytes = (exact_bytes / usize::from(block_align)) * usize::from(block_align);
    let payload_len = aligned_bytes.min(1_000_000);
    let data_size = u32::try_from(payload_len).unwrap_or(u32::MAX);
    let riff_size = 36u32.saturating_add(data_size);

    let mut buf = Vec::with_capacity(44 + payload_len);
    buf.extend_from_slice(b"RIFF");
    buf.extend_from_slice(&riff_size.to_le_bytes());
    buf.extend_from_slice(b"WAVE");
    buf.extend_from_slice(b"fmt ");
    buf.extend_from_slice(&16u32.to_le_bytes());
    buf.extend_from_slice(&1u16.to_le_bytes()); // PCM
    buf.extend_from_slice(&ch.to_le_bytes());
    buf.extend_from_slice(&sr.to_le_bytes());
    buf.extend_from_slice(&byte_rate.to_le_bytes());
    buf.extend_from_slice(&block_align.to_le_bytes());
    buf.extend_from_slice(&bits_per_sample.to_le_bytes());
    buf.extend_from_slice(b"data");
    buf.extend_from_slice(&data_size.to_le_bytes());
    buf.resize(44 + payload_len, 0);
    buf
}
