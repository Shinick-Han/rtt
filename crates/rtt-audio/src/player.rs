//! Audio file player built on `rodio 0.23.0` + `symphonia 0.5.5` (A-6, AU-3).

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rodio::{Decoder, DeviceSinkBuilder, DeviceSinkError, MixerDeviceSink, Source};
use rtt_session_core::{AudioError, AudioErrorKind, MediaInfo, Player, TrackSpec};

/// Lowercase file extensions verified for decoding and seeking by `rtt-audio` (A-6).
pub const SUPPORTED_EXTENSIONS: &[&str] = &["wav", "flac", "mp3", "m4a", "ogg"];

/// Returns `true` if `path` has an extension listed in [`SUPPORTED_EXTENSIONS`] (case-insensitive).
#[must_use]
pub fn is_supported_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            SUPPORTED_EXTENSIONS
                .iter()
                .any(|&s| s.eq_ignore_ascii_case(ext))
        })
}

struct SecondaryTrack {
    path: PathBuf,
    offset_ms: i64,
    info: MediaInfo,
    player: rodio::Player,
    /// True if the currently queued source has a leading `Delay` filter (cannot be seeked directly).
    has_delay_prefix: bool,
    /// True when the secondary track is currently outside its span (silent / cleared).
    silent_outside_span: bool,
    /// Effective timeline offset (ms) when `has_delay_prefix` is true: `raw_pos_ms + timeline_base_ms`.
    timeline_base_ms: u64,
}

struct LoadedSession {
    primary_path: PathBuf,
    primary_info: MediaInfo,
    sink: MixerDeviceSink,
    primary_player: rodio::Player,
    secondaries: Vec<SecondaryTrack>,
    stream_error: Arc<Mutex<Option<AudioError>>>,
    /// Tracks whether the user explicitly sought to the end or primary playback reached EOF.
    finished_at_end: bool,
    /// Last known primary position (used when finished or right after seek).
    last_pos_ms: u64,
}

impl LoadedSession {
    fn is_primary_finished(&self) -> bool {
        self.finished_at_end || self.primary_player.empty()
    }

    /// Ensures all secondary tracks are paused once the primary track has reached EOF (AU-3).
    fn pause_secondaries_if_primary_finished(&self) {
        if self.is_primary_finished() {
            for sec in &self.secondaries {
                sec.player.pause();
            }
        }
    }
}

/// Non-blocking polling audio player using `rodio` and `symphonia` (A-6, AU-3).
pub struct RodioPlayer {
    loaded: Option<LoadedSession>,
    pending_failure: Option<AudioError>,
    volume: f32,
}

impl RodioPlayer {
    /// Creates an unloaded [`RodioPlayer`] with unity volume (`1.0`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            loaded: None,
            pending_failure: None,
            volume: 1.0,
        }
    }

    /// Creates a [`RodioPlayer`] with a custom linear gain in `0.0..=1.0`
    /// (used by quiet device tests under A-9 and `probes/mic-drill`).
    #[must_use]
    pub fn with_volume(volume: f32) -> Self {
        Self {
            loaded: None,
            pending_failure: None,
            volume: if volume.is_finite() {
                volume.clamp(0.0, 1.0)
            } else {
                1.0
            },
        }
    }

    /// Returns the current timeline position (in primary-track ms) for every loaded track
    /// (`[primary, secondary_1, ...]`), useful for verifying multi-track sync (AU-3).
    #[must_use]
    pub fn track_positions_ms(&self) -> Vec<u64> {
        let Some(session) = &self.loaded else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(1 + session.secondaries.len());
        out.push(compute_primary_pos_ms(session));
        for sec in &session.secondaries {
            if sec.silent_outside_span || sec.player.empty() {
                out.push(compute_primary_pos_ms(session));
            } else if sec.has_delay_prefix {
                let raw = u64::try_from(sec.player.get_pos().as_millis()).unwrap_or(u64::MAX);
                out.push(sec.timeline_base_ms.saturating_add(raw));
            } else {
                let raw = i64::try_from(sec.player.get_pos().as_millis()).unwrap_or(i64::MAX);
                let timeline = raw.saturating_add(sec.offset_ms).max(0) as u64;
                out.push(timeline);
            }
        }
        out
    }

    fn poll_stream_failure(&mut self) {
        let failed = self
            .loaded
            .as_ref()
            .and_then(|s| s.stream_error.lock().ok().and_then(|mut slot| slot.take()));
        if let Some(err) = failed {
            if self.pending_failure.is_none() {
                self.pending_failure = Some(err);
            }
            self.loaded = None;
        }
    }
}

impl Default for RodioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl Player for RodioPlayer {
    fn load(&mut self, path: &Path) -> Result<MediaInfo, AudioError> {
        let single = [TrackSpec {
            path: path.to_path_buf(),
            offset_ms: 0,
        }];
        self.load_tracks(&single)
    }

    fn load_tracks(&mut self, tracks: &[TrackSpec]) -> Result<MediaInfo, AudioError> {
        // Always unload any previously loaded session first so failures leave nothing loaded.
        self.unload();

        let Some((primary_spec, secondary_specs)) = tracks.split_first() else {
            return Err(AudioError::new(
                AudioErrorKind::Unsupported,
                "load_tracks requires at least one track",
            ));
        };

        // Open and validate ALL decoders before opening the output sink so any decode/IO failure
        // leaves the player cleanly unloaded.
        let (primary_decoder, primary_info) = open_decoder(&primary_spec.path)?;
        let mut opened_secondaries = Vec::with_capacity(secondary_specs.len());
        for spec in secondary_specs {
            let (dec, info) = open_decoder(&spec.path)?;
            opened_secondaries.push((spec.clone(), dec, info));
        }

        let stream_error: Arc<Mutex<Option<AudioError>>> = Arc::new(Mutex::new(None));
        let err_slot = Arc::clone(&stream_error);
        let builder = DeviceSinkBuilder::from_default_device()
            .map_err(map_sink_error)?
            .with_error_callback(move |err| {
                if err.kind() == cpal::ErrorKind::Xrun {
                    return;
                }
                log::warn!("rtt-audio playback stream error: {err}");
                if let Ok(mut slot) = err_slot.lock() {
                    if slot.is_none() {
                        *slot = Some(AudioError::new(
                            map_cpal_kind(err.kind()),
                            format!("playback backend error: {err}"),
                        ));
                    }
                }
            });

        let mut sink = builder.open_stream().map_err(map_sink_error)?;
        // Never print rodio's drop notice to stderr (would corrupt the TUI terminal).
        sink.log_on_drop(false);

        let primary_player = rodio::Player::connect_new(sink.mixer());
        primary_player.set_volume(self.volume);
        primary_player.pause();
        primary_player.append(primary_decoder);

        let mut secondaries = Vec::with_capacity(opened_secondaries.len());
        for (spec, decoder, info) in opened_secondaries {
            let player = rodio::Player::connect_new(sink.mixer());
            player.set_volume(self.volume);
            player.pause();

            let mut sec = SecondaryTrack {
                path: spec.path,
                offset_ms: spec.offset_ms,
                info,
                player,
                has_delay_prefix: false,
                silent_outside_span: false,
                timeline_base_ms: 0,
            };
            queue_secondary_at_timeline(&mut sec, 0, Some(decoder))?;
            secondaries.push(sec);
        }

        self.pending_failure = None;
        self.loaded = Some(LoadedSession {
            primary_path: primary_spec.path.clone(),
            primary_info,
            sink,
            primary_player,
            secondaries,
            stream_error,
            finished_at_end: false,
            last_pos_ms: 0,
        });
        Ok(primary_info)
    }

    fn play(&mut self) {
        self.poll_stream_failure();
        if let Some(session) = &mut self.loaded {
            if !session.is_primary_finished() {
                session.primary_player.play();
                for sec in &session.secondaries {
                    if !sec.silent_outside_span && !sec.player.empty() {
                        sec.player.play();
                    }
                }
            }
        }
    }

    fn pause(&mut self) {
        self.poll_stream_failure();
        if let Some(session) = &mut self.loaded {
            session.last_pos_ms = compute_primary_pos_ms(session);
            session.primary_player.pause();
            for sec in &session.secondaries {
                sec.player.pause();
            }
        }
    }

    fn is_playing(&self) -> bool {
        let Some(session) = &self.loaded else {
            return false;
        };
        if session.is_primary_finished() {
            session.pause_secondaries_if_primary_finished();
            return false;
        }
        !session.primary_player.is_paused()
    }

    fn seek_to(&mut self, ms: u64) -> Result<(), AudioError> {
        self.poll_stream_failure();
        let Some(session) = &mut self.loaded else {
            return Err(AudioError::new(
                AudioErrorKind::NotLoaded,
                "no audio file loaded",
            ));
        };

        let was_playing = !session.is_primary_finished() && !session.primary_player.is_paused();
        let clamped_ms = session
            .primary_info
            .duration_ms
            .map_or(ms, |dur| ms.min(dur));

        // Pause all tracks before seeking so they remain tightly aligned (AU-3).
        session.primary_player.pause();
        for sec in &session.secondaries {
            sec.player.pause();
        }

        // Seeking at or beyond the known primary end positions all tracks at the end (finished).
        if let Some(dur) = session.primary_info.duration_ms {
            if clamped_ms >= dur {
                session.primary_player.clear();
                for sec in &mut session.secondaries {
                    sec.player.clear();
                    sec.silent_outside_span = true;
                    sec.has_delay_prefix = false;
                }
                session.finished_at_end = true;
                session.last_pos_ms = dur;
                return Ok(());
            }
        }

        // Align primary track.
        if session.finished_at_end || session.primary_player.empty() {
            let (decoder, _info) = open_decoder(&session.primary_path)?;
            session.primary_player.clear();
            session.primary_player.append(decoder);
            session.finished_at_end = false;
            if clamped_ms == 0 {
                // Fresh decoder is already at 0ms; best-effort seek syncs rodio's position cache.
                let _ = session.primary_player.try_seek(Duration::ZERO);
            } else {
                session
                    .primary_player
                    .try_seek(Duration::from_millis(clamped_ms))
                    .map_err(|e| {
                        AudioError::new(AudioErrorKind::Backend, format!("audio seek failed: {e}"))
                    })?;
            }
        } else {
            session
                .primary_player
                .try_seek(Duration::from_millis(clamped_ms))
                .map_err(|e| {
                    AudioError::new(AudioErrorKind::Backend, format!("audio seek failed: {e}"))
                })?;
        }
        session.last_pos_ms = clamped_ms;
        session.finished_at_end = false;

        // Align every secondary track to the same primary timeline position `clamped_ms`.
        for sec in &mut session.secondaries {
            align_secondary_track(sec, clamped_ms)?;
        }

        // Resume all active tracks back-to-back if playback was active prior to seek.
        if was_playing {
            session.primary_player.play();
            for sec in &session.secondaries {
                if !sec.silent_outside_span && !sec.player.empty() {
                    sec.player.play();
                }
            }
        }
        Ok(())
    }

    fn position_ms(&self) -> u64 {
        let Some(session) = &self.loaded else {
            return 0;
        };
        session.pause_secondaries_if_primary_finished();
        compute_primary_pos_ms(session)
    }

    fn is_finished(&self) -> bool {
        let Some(session) = &self.loaded else {
            return false;
        };
        let finished = session.is_primary_finished();
        if finished {
            session.pause_secondaries_if_primary_finished();
        }
        finished
    }

    fn unload(&mut self) {
        if let Some(session) = self.loaded.take() {
            session.primary_player.stop();
            for sec in &session.secondaries {
                sec.player.stop();
            }
            drop(session.secondaries);
            drop(session.primary_player);
            drop(session.sink);
        }
    }

    fn take_failure(&mut self) -> Option<AudioError> {
        self.poll_stream_failure();
        self.pending_failure.take()
    }
}

/// Positions a paused secondary track at `timeline_ms` using its `offset_ms`.
fn align_secondary_track(sec: &mut SecondaryTrack, timeline_ms: u64) -> Result<(), AudioError> {
    let local_ms = (timeline_ms as i64).saturating_sub(sec.offset_ms);

    // Past the secondary track's own end -> silent.
    if let Some(dur) = sec.info.duration_ms {
        if local_ms >= dur as i64 {
            sec.player.clear();
            sec.silent_outside_span = true;
            sec.has_delay_prefix = false;
            return Ok(());
        }
    }

    // Fast path: already queued directly (no delay wrapper, not empty) and target is within track.
    if local_ms >= 0 && !sec.has_delay_prefix && !sec.silent_outside_span && !sec.player.empty() {
        let target = local_ms as u64;
        sec.player
            .try_seek(Duration::from_millis(target))
            .map_err(|e| {
                AudioError::new(
                    AudioErrorKind::Backend,
                    format!("secondary track seek failed: {e}"),
                )
            })?;
        return Ok(());
    }

    // Re-open decoder for delay changes or recovery from silent/finished state.
    queue_secondary_at_timeline(sec, timeline_ms, None)
}

/// Queues a freshly opened (or pre-opened) decoder onto a paused secondary `rodio::Player`
/// aligned to `timeline_ms`.
fn queue_secondary_at_timeline(
    sec: &mut SecondaryTrack,
    timeline_ms: u64,
    preopened: Option<Decoder<BufReader<File>>>,
) -> Result<(), AudioError> {
    let local_ms = (timeline_ms as i64).saturating_sub(sec.offset_ms);

    if let Some(dur) = sec.info.duration_ms {
        if local_ms >= dur as i64 {
            sec.player.clear();
            sec.silent_outside_span = true;
            sec.has_delay_prefix = false;
            return Ok(());
        }
    }

    let decoder = match preopened {
        Some(d) => d,
        None => open_decoder(&sec.path)?.0,
    };

    sec.player.clear();
    sec.silent_outside_span = false;

    if local_ms < 0 {
        let wait_ms = (-local_ms) as u64;
        sec.has_delay_prefix = true;
        sec.timeline_base_ms = timeline_ms;
        sec.player
            .append(decoder.delay(Duration::from_millis(wait_ms)));
    } else {
        sec.has_delay_prefix = false;
        sec.timeline_base_ms = 0;
        sec.player.append(decoder);
        let seek_ms = local_ms as u64;
        if seek_ms == 0 {
            let _ = sec.player.try_seek(Duration::ZERO);
        } else {
            sec.player
                .try_seek(Duration::from_millis(seek_ms))
                .map_err(|e| {
                    AudioError::new(
                        AudioErrorKind::Backend,
                        format!("secondary track initial seek failed: {e}"),
                    )
                })?;
        }
    }
    Ok(())
}

fn compute_primary_pos_ms(session: &LoadedSession) -> u64 {
    if session.is_primary_finished() {
        return session
            .primary_info
            .duration_ms
            .unwrap_or(session.last_pos_ms);
    }
    let raw = u64::try_from(session.primary_player.get_pos().as_millis()).unwrap_or(u64::MAX);
    session
        .primary_info
        .duration_ms
        .map_or(raw, |dur| raw.min(dur))
}

/// Opens `path` with `rodio::Decoder` (Symphonia backend) and extracts [`MediaInfo`].
pub(crate) fn open_decoder(
    path: &Path,
) -> Result<(Decoder<BufReader<File>>, MediaInfo), AudioError> {
    let file = File::open(path).map_err(|e| {
        AudioError::new(
            AudioErrorKind::Io,
            format!("failed to open audio file: {e}"),
        )
    })?;
    let byte_len = file.metadata().map(|m| m.len()).map_err(|e| {
        AudioError::new(
            AudioErrorKind::Io,
            format!("failed to read audio file metadata: {e}"),
        )
    })?;

    let mut builder = Decoder::builder()
        .with_data(BufReader::new(file))
        .with_byte_len(byte_len)
        .with_seekable(true);

    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        builder = builder.with_hint(&ext.to_ascii_lowercase());
    }

    let decoder = builder.build().map_err(|e| {
        AudioError::new(
            AudioErrorKind::Unsupported,
            format!("failed to decode audio file: {e}"),
        )
    })?;

    let duration_ms = decoder
        .total_duration()
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let sample_rate = decoder.sample_rate().get();
    let channels = decoder.channels().get();

    Ok((
        decoder,
        MediaInfo {
            duration_ms,
            sample_rate,
            channels,
        },
    ))
}

fn map_cpal_kind(kind: cpal::ErrorKind) -> AudioErrorKind {
    match kind {
        cpal::ErrorKind::DeviceNotAvailable => AudioErrorKind::NoDevice,
        cpal::ErrorKind::UnsupportedConfig | cpal::ErrorKind::UnsupportedOperation => {
            AudioErrorKind::Unsupported
        }
        cpal::ErrorKind::DeviceBusy => AudioErrorKind::Busy,
        _ => AudioErrorKind::Backend,
    }
}

fn map_sink_error(err: DeviceSinkError) -> AudioError {
    let kind = match &err {
        DeviceSinkError::NoDevice => AudioErrorKind::NoDevice,
        DeviceSinkError::UnsupportedSampleFormat => AudioErrorKind::Unsupported,
        DeviceSinkError::PlayError(e)
        | DeviceSinkError::DefaultSinkConfigError(e)
        | DeviceSinkError::BuildError(e)
        | DeviceSinkError::SupportedConfigsError(e) => map_cpal_kind(e.kind()),
    };
    AudioError::new(kind, format!("playback device error: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encoder::{AudioFileWriter, CodecKind};

    fn assert_send<T: Send>() {}

    fn write_silent_flac(name: &str, sample_rate: u32, duration_ms: u64) -> PathBuf {
        let path = std::env::temp_dir().join(format!(
            "rtt-player-test-{}-{name}.flac",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&path);
        let frames = ((u64::from(sample_rate) * duration_ms) / 1000) as usize;
        let samples = vec![0i16; frames];
        let mut w =
            AudioFileWriter::create(&path, CodecKind::Flac, sample_rate, 1).expect("create flac");
        w.write_interleaved_i16(&samples).expect("write flac");
        w.finalize().expect("finalize flac");
        path
    }

    #[test]
    fn a6_rodio_player_is_send_and_idle_errors_correctly() {
        assert_send::<RodioPlayer>();
        let mut player = RodioPlayer::new();
        assert!(!player.is_playing());
        assert!(!player.is_finished());
        assert_eq!(player.position_ms(), 0);
        assert!(player.take_failure().is_none());

        let err = player
            .seek_to(100)
            .expect_err("seek without load must fail");
        assert_eq!(err.kind, AudioErrorKind::NotLoaded);
    }

    #[test]
    fn a6_supported_extensions_decode_and_seek_verified() {
        let fixtures_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures");

        let wav_path = std::env::temp_dir().join(format!("rtt-a6-ext-{}.wav", std::process::id()));
        let flac_path =
            std::env::temp_dir().join(format!("rtt-a6-ext-{}.flac", std::process::id()));
        let _ = std::fs::remove_file(&wav_path);
        let _ = std::fs::remove_file(&flac_path);
        let samples = vec![0i16; 24_000];
        {
            let mut w =
                AudioFileWriter::create(&wav_path, CodecKind::Wav, 24_000, 1).expect("create wav");
            w.write_interleaved_i16(&samples).expect("write wav");
            w.finalize().expect("finalize wav");
        }
        {
            let mut w = AudioFileWriter::create(&flac_path, CodecKind::Flac, 24_000, 1)
                .expect("create flac");
            w.write_interleaved_i16(&samples).expect("write flac");
            w.finalize().expect("finalize flac");
        }

        let cases: [(&str, PathBuf); 5] = [
            ("wav", wav_path.clone()),
            ("flac", flac_path.clone()),
            ("mp3", fixtures_dir.join("tone.mp3")),
            ("m4a", fixtures_dir.join("tone.m4a")),
            ("ogg", fixtures_dir.join("tone.ogg")),
        ];

        for (ext, path) in &cases {
            assert!(
                SUPPORTED_EXTENSIONS.contains(ext),
                "{ext} must be in SUPPORTED_EXTENSIONS"
            );
            assert!(is_supported_extension(path));

            let (mut decoder, info) =
                open_decoder(path).unwrap_or_else(|e| panic!("failed to decode {ext}: {e}"));
            assert!(info.sample_rate > 0, "{ext}: sample_rate=0");
            assert!(info.channels > 0, "{ext}: channels=0");
            assert!(
                info.duration_ms.unwrap_or(0) >= 400,
                "{ext}: unexpected duration {:?}",
                info.duration_ms
            );

            decoder
                .try_seek(Duration::from_millis(250))
                .unwrap_or_else(|e| panic!("{ext}: forward seek failed: {e}"));
            assert!(
                decoder.next().is_some(),
                "{ext}: no sample after forward seek"
            );

            decoder
                .try_seek(Duration::from_millis(50))
                .unwrap_or_else(|e| panic!("{ext}: backward seek failed: {e}"));
            assert!(
                decoder.next().is_some(),
                "{ext}: no sample after backward seek"
            );
        }

        let _ = std::fs::remove_file(&wav_path);
        let _ = std::fs::remove_file(&flac_path);
    }

    #[test]
    fn a6_rodio_player_load_seek_clamp_and_unload_silent() {
        let flac_path = write_silent_flac("a6-silent", 48_000, 1_000);

        let mut player = RodioPlayer::with_volume(0.0);
        match player.load(&flac_path) {
            Err(e) if e.kind == AudioErrorKind::NoDevice => {
                let _ = std::fs::remove_file(&flac_path);
                return;
            }
            Err(e) => panic!("unexpected load error: {e}"),
            Ok(info) => {
                assert_eq!(info.sample_rate, 48_000);
                assert_eq!(info.channels, 1);
                assert_eq!(info.duration_ms, Some(1_000));
            }
        }

        assert!(!player.is_playing());
        assert!(!player.is_finished());
        assert_eq!(player.position_ms(), 0);

        player.seek_to(400).expect("seek to 400ms");
        assert!(!player.is_playing());
        assert!(
            player.position_ms().abs_diff(400) <= 50,
            "pos={}",
            player.position_ms()
        );

        player.seek_to(5_000).expect("seek past end");
        assert!(player.is_finished());
        assert!(!player.is_playing());
        assert_eq!(player.position_ms(), 1_000);

        player.seek_to(200).expect("seek after finish");
        assert!(!player.is_finished());
        assert!(
            player.position_ms().abs_diff(200) <= 50,
            "pos={}",
            player.position_ms()
        );

        player.unload();
        assert!(!player.is_playing());
        assert!(!player.is_finished());
        assert_eq!(player.position_ms(), 0);
        assert!(player.take_failure().is_none());

        let _ = std::fs::remove_file(&flac_path);
    }

    #[test]
    fn r1_q2_q3_player_finished_is_not_playing_and_replays_after_seek_zero_and_play() {
        let flac_path = write_silent_flac("r1-q2-q3-replay", 48_000, 250);

        let mut player = RodioPlayer::with_volume(0.0);
        match player.load(&flac_path) {
            Err(e) if e.kind == AudioErrorKind::NoDevice => {
                let _ = std::fs::remove_file(&flac_path);
                return;
            }
            Err(e) => panic!("unexpected load error: {e}"),
            Ok(info) => assert_eq!(info.duration_ms, Some(250)),
        }

        player.play();
        assert!(player.is_playing());
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        while !player.is_finished() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(player.is_finished(), "first playback must reach EOF");
        assert!(
            !player.is_playing(),
            "Q2: is_playing() must be false after playback finishes"
        );
        assert_eq!(player.position_ms(), 250);

        player.seek_to(0).expect("Q3: seek_to(0) after finish");
        assert!(!player.is_finished(), "seek_to(0) must clear finished");
        assert!(
            !player.is_playing(),
            "seek_to(0) from finished must stay paused until play()"
        );
        assert_eq!(player.position_ms(), 0);

        player.play();
        assert!(player.is_playing(), "Q3: play() after seek_to(0) must play");
        let deadline2 = std::time::Instant::now() + Duration::from_secs(3);
        while !player.is_finished() && std::time::Instant::now() < deadline2 {
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(player.is_finished(), "Q3: replay must reach EOF again");
        assert!(
            !player.is_playing(),
            "Q2/Q3: is_playing() must return false again after replay finishes"
        );
        assert_eq!(player.position_ms(), 250);

        player.unload();
        let _ = std::fs::remove_file(&flac_path);
    }

    #[test]
    fn au3_load_tracks_empty_and_missing_secondary_leaves_unloaded() {
        let p1 = write_silent_flac("au3-err-primary", 48_000, 500);
        let missing = std::env::temp_dir().join("rtt-au3-does-not-exist-99999.flac");
        let _ = std::fs::remove_file(&missing);

        let mut player = RodioPlayer::with_volume(0.0);
        let err = player.load_tracks(&[]).expect_err("empty tracks must fail");
        assert_eq!(err.kind, AudioErrorKind::Unsupported);

        let err2 = player
            .load_tracks(&[
                TrackSpec {
                    path: p1.clone(),
                    offset_ms: 0,
                },
                TrackSpec {
                    path: missing,
                    offset_ms: 0,
                },
            ])
            .expect_err("missing secondary must fail");
        assert_eq!(err2.kind, AudioErrorKind::Io);
        assert!(!player.is_playing());
        assert!(!player.is_finished());
        assert!(player.track_positions_ms().is_empty());

        let _ = std::fs::remove_file(&p1);
    }

    #[test]
    fn au3_load_tracks_dual_sync_within_30ms_offsets_and_primary_end_stops_secondary() {
        // Primary: 800ms, Secondary: 1600ms (longer than primary so we verify primary EOF stops it).
        let primary = write_silent_flac("au3-primary-800", 48_000, 800);
        let secondary = write_silent_flac("au3-secondary-1600", 48_000, 1_600);

        let mut player = RodioPlayer::with_volume(0.0);

        // 1. Zero offset + positive offset (+150ms) + negative offset (-150ms).
        for offset_ms in [0i64, 150, -150] {
            let specs = [
                TrackSpec {
                    path: primary.clone(),
                    offset_ms: 0,
                },
                TrackSpec {
                    path: secondary.clone(),
                    offset_ms,
                },
            ];
            match player.load_tracks(&specs) {
                Err(e) if e.kind == AudioErrorKind::NoDevice => {
                    let _ = std::fs::remove_file(&primary);
                    let _ = std::fs::remove_file(&secondary);
                    return;
                }
                Err(e) => panic!("load_tracks(offset={offset_ms}) failed: {e}"),
                Ok(info) => assert_eq!(info.duration_ms, Some(800)),
            }

            assert!(!player.is_playing());
            player.play();
            assert!(player.is_playing());
            std::thread::sleep(Duration::from_millis(250));

            let pos = player.track_positions_ms();
            assert_eq!(pos.len(), 2);
            let diff_play = pos[0].abs_diff(pos[1]);
            assert!(
                diff_play <= 30,
                "offset={offset_ms}: playing track diff {diff_play}ms > 30ms (pos={pos:?})"
            );

            // Seek both tracks together while playing.
            player.seek_to(450).expect("seek dual tracks to 450ms");
            assert!(player.is_playing());
            std::thread::sleep(Duration::from_millis(120));
            let pos2 = player.track_positions_ms();
            let diff_seek = pos2[0].abs_diff(pos2[1]);
            assert!(
                diff_seek <= 30,
                "offset={offset_ms}: post-seek track diff {diff_seek}ms > 30ms (pos={pos2:?})"
            );

            // Wait for primary (800ms) to finish -> secondary (1600ms) must also pause/stop.
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            while !player.is_finished() && std::time::Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(20));
            }
            assert!(player.is_finished());
            assert!(!player.is_playing());
            assert_eq!(player.position_ms(), 800);
            if let Some(session) = &player.loaded {
                assert!(
                    session.secondaries[0].player.is_paused(),
                    "secondary track must be paused when primary finishes"
                );
            }
            player.unload();
        }

        let _ = std::fs::remove_file(&primary);
        let _ = std::fs::remove_file(&secondary);
    }
}
