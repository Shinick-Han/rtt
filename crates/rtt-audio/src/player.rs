//! Audio file player built on `rodio 0.23.0` + `symphonia 0.5.5` (A-6).

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use rodio::{Decoder, DeviceSinkBuilder, DeviceSinkError, MixerDeviceSink, Source};
use rtt_session_core::{AudioError, AudioErrorKind, MediaInfo, Player};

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

struct LoadedTrack {
    path: PathBuf,
    info: MediaInfo,
    sink: MixerDeviceSink,
    player: rodio::Player,
    stream_error: Arc<Mutex<Option<AudioError>>>,
    /// Tracks whether the user explicitly sought to the end or playback reached EOF.
    finished_at_end: bool,
    /// Last known position (used to keep position stable when finished or right after seek).
    last_pos_ms: u64,
}

/// Non-blocking polling audio player using `rodio` and `symphonia` (A-6).
pub struct RodioPlayer {
    loaded: Option<LoadedTrack>,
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
    /// (used by quiet device tests under A-9).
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

    fn poll_stream_failure(&mut self) {
        let failed = self
            .loaded
            .as_ref()
            .and_then(|t| t.stream_error.lock().ok().and_then(|mut slot| slot.take()));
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
        // Close any previously loaded track first.
        self.unload();

        let (decoder, info) = open_decoder(path)?;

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

        let player = rodio::Player::connect_new(sink.mixer());
        player.set_volume(self.volume);
        player.pause();
        player.append(decoder);

        self.pending_failure = None;
        self.loaded = Some(LoadedTrack {
            path: path.to_path_buf(),
            info,
            sink,
            player,
            stream_error,
            finished_at_end: false,
            last_pos_ms: 0,
        });
        Ok(info)
    }

    fn load_tracks(
        &mut self,
        tracks: &[rtt_session_core::TrackSpec],
    ) -> Result<MediaInfo, AudioError> {
        if let [single] = tracks {
            return self.load(&single.path);
        }
        self.unload();
        Err(AudioError::new(
            AudioErrorKind::Unsupported,
            "multi-track playback requires AU-3",
        ))
    }

    fn play(&mut self) {
        self.poll_stream_failure();
        if let Some(track) = &mut self.loaded {
            if !track.finished_at_end && !track.player.empty() {
                track.player.play();
            }
        }
    }

    fn pause(&mut self) {
        self.poll_stream_failure();
        if let Some(track) = &mut self.loaded {
            track.last_pos_ms = compute_track_pos_ms(track);
            track.player.pause();
        }
    }

    fn is_playing(&self) -> bool {
        self.loaded
            .as_ref()
            .is_some_and(|t| !t.finished_at_end && !t.player.is_paused() && !t.player.empty())
    }

    fn seek_to(&mut self, ms: u64) -> Result<(), AudioError> {
        self.poll_stream_failure();
        let Some(track) = &mut self.loaded else {
            return Err(AudioError::new(
                AudioErrorKind::NotLoaded,
                "no audio file loaded",
            ));
        };

        let clamped_ms = track.info.duration_ms.map_or(ms, |dur| ms.min(dur));

        // Seeking at or beyond the known end positions the track at the end in finished state.
        if let Some(dur) = track.info.duration_ms {
            if clamped_ms >= dur {
                track.player.pause();
                track.player.clear();
                track.finished_at_end = true;
                track.last_pos_ms = dur;
                return Ok(());
            }
        }

        // If the previous source already drained (finished), re-open and queue a fresh decoder
        // in paused state because rodio::Player::try_seek is a no-op when sound_count == 0.
        if track.finished_at_end || track.player.empty() {
            let (decoder, _info) = open_decoder(&track.path)?;
            track.player.pause();
            track.player.clear();
            track.player.append(decoder);
            track.finished_at_end = false;
            if clamped_ms == 0 {
                // Fresh decoder is already at 0ms; best-effort seek syncs rodio's position cache.
                let _ = track.player.try_seek(Duration::ZERO);
            } else {
                track
                    .player
                    .try_seek(Duration::from_millis(clamped_ms))
                    .map_err(|e| {
                        AudioError::new(AudioErrorKind::Backend, format!("audio seek failed: {e}"))
                    })?;
            }
            track.last_pos_ms = clamped_ms;
            return Ok(());
        }

        track
            .player
            .try_seek(Duration::from_millis(clamped_ms))
            .map_err(|e| {
                AudioError::new(AudioErrorKind::Backend, format!("audio seek failed: {e}"))
            })?;
        track.last_pos_ms = clamped_ms;
        track.finished_at_end = false;
        Ok(())
    }

    fn position_ms(&self) -> u64 {
        self.loaded.as_ref().map_or(0, compute_track_pos_ms)
    }

    fn is_finished(&self) -> bool {
        self.loaded
            .as_ref()
            .is_some_and(|t| t.finished_at_end || t.player.empty())
    }

    fn unload(&mut self) {
        if let Some(track) = self.loaded.take() {
            track.player.stop();
            drop(track.player);
            drop(track.sink);
        }
    }

    fn take_failure(&mut self) -> Option<AudioError> {
        self.poll_stream_failure();
        self.pending_failure.take()
    }
}

fn compute_track_pos_ms(track: &LoadedTrack) -> u64 {
    if track.finished_at_end || track.player.empty() {
        return track.info.duration_ms.unwrap_or(track.last_pos_ms);
    }
    let raw = u64::try_from(track.player.get_pos().as_millis()).unwrap_or(u64::MAX);
    track.info.duration_ms.map_or(raw, |dur| raw.min(dur))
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

        // Also create temporary wav & flac to test all 5 extensions uniformly.
        let wav_path = std::env::temp_dir().join(format!("rtt-a6-ext-{}.wav", std::process::id()));
        let flac_path =
            std::env::temp_dir().join(format!("rtt-a6-ext-{}.flac", std::process::id()));
        let samples = vec![0i16; 24_000]; // 1.0s at 24kHz mono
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

            // Verify forward and backward seek on every advertised extension.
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
        let flac_path =
            std::env::temp_dir().join(format!("rtt-a6-silent-player-{}.flac", std::process::id()));
        let samples = vec![0i16; 48_000]; // 1.0s pure silence at 48kHz mono
        {
            let mut w = AudioFileWriter::create(&flac_path, CodecKind::Flac, 48_000, 1)
                .expect("create flac");
            w.write_interleaved_i16(&samples).expect("write flac");
            w.finalize().expect("finalize flac");
        }

        let mut player = RodioPlayer::with_volume(0.0);
        match player.load(&flac_path) {
            Err(e) if e.kind == AudioErrorKind::NoDevice => {
                // Headless machine without output device: skip hardware assertion.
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

        // Starts paused at position 0.
        assert!(!player.is_playing());
        assert!(!player.is_finished());
        assert_eq!(player.position_ms(), 0);

        // Seek while paused.
        player.seek_to(400).expect("seek to 400ms");
        assert!(!player.is_playing());
        assert!(
            player.position_ms().abs_diff(400) <= 50,
            "pos={}",
            player.position_ms()
        );

        // Seeking beyond duration clamps to end and marks finished.
        player.seek_to(5_000).expect("seek past end");
        assert!(player.is_finished());
        assert!(!player.is_playing());
        assert_eq!(player.position_ms(), 1_000);

        // Seeking back after finish re-opens track cleanly.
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
        let flac_path =
            std::env::temp_dir().join(format!("rtt-r1-q2-q3-replay-{}.flac", std::process::id()));
        // 250ms silent FLAC at 48kHz mono (0 audible sound).
        let samples = vec![0i16; 12_000];
        {
            let mut w = AudioFileWriter::create(&flac_path, CodecKind::Flac, 48_000, 1)
                .expect("create flac");
            w.write_interleaved_i16(&samples).expect("write flac");
            w.finalize().expect("finalize flac");
        }

        let mut player = RodioPlayer::with_volume(0.0);
        match player.load(&flac_path) {
            Err(e) if e.kind == AudioErrorKind::NoDevice => {
                let _ = std::fs::remove_file(&flac_path);
                return;
            }
            Err(e) => panic!("unexpected load error: {e}"),
            Ok(info) => assert_eq!(info.duration_ms, Some(250)),
        }

        // First playthrough to natural EOF (Q2).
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

        // Seek back to 0 while finished stays paused at 0ms, then play() replays to EOF (Q3).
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
}
