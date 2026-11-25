//! WASAPI loopback and microphone recorder implementing `rtt_session_core::Recorder` (A-1..A-5).

use std::path::Path;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{Sample, SampleFormat, Stream, StreamConfig};
use rtt_session_core::{
    AudioCodec, AudioError, AudioErrorKind, CaptureSource, Level, PartInfo, Recorder,
    RecorderConfig,
};

use crate::convert::{
    convert_frame_f32, convert_frame_f64, convert_frame_i16, convert_frame_i32, convert_frame_u16,
    convert_frame_u8,
};
use crate::encoder::{AudioFileWriter, CodecKind, EncodedPartInfo};
use crate::error::{InternalError, InternalErrorKind};
use crate::ring::{audio_ring, AudioRingProducer};
use crate::timing::SystemMonoClock;
use crate::writer::{WriterHandle, WriterSharedState};

struct ActiveRecording {
    // Field order matters: `_stream` is dropped explicitly before joining the writer on stop,
    // and Rust also drops fields in declaration order during Drop.
    _stream: Stream,
    writer: WriterHandle,
    shared: Arc<WriterSharedState>,
}

/// Non-blocking WASAPI recorder supporting system output loopback and microphone capture (A-1).
pub struct WasapiRecorder {
    active: Option<ActiveRecording>,
    pending_failure: Option<AudioError>,
}

impl WasapiRecorder {
    /// Creates an idle [`WasapiRecorder`].
    #[must_use]
    pub const fn new() -> Self {
        Self {
            active: None,
            pending_failure: None,
        }
    }

    /// Reaps a recording that already terminated due to an asynchronous backend failure,
    /// guaranteeing the output file is finalized before surfacing the error (A-1).
    fn reap_failed_recording(&mut self) {
        let should_reap = self
            .active
            .as_ref()
            .is_some_and(|a| a.shared.has_fatal() || a.shared.finished.load(Ordering::Acquire));

        if should_reap {
            if let Some(active) = self.active.take() {
                drop(active._stream);
                let _ = active.writer.stop_and_join();
                if let Some(err) = active.shared.take_fatal() {
                    if self.pending_failure.is_none() {
                        self.pending_failure = Some(err.into());
                    }
                }
            }
        }
    }
}

impl Default for WasapiRecorder {
    fn default() -> Self {
        Self::new()
    }
}

impl Recorder for WasapiRecorder {
    fn start(&mut self, out_path: &Path, cfg: &RecorderConfig) -> Result<(), AudioError> {
        self.reap_failed_recording();

        if self.active.is_some() {
            return Err(AudioError::new(
                AudioErrorKind::Busy,
                "recorder is already active",
            ));
        }
        if cfg.channels != 1 && cfg.channels != 2 {
            return Err(AudioError::new(
                AudioErrorKind::Unsupported,
                format!("unsupported recorder channel count: {}", cfg.channels),
            ));
        }
        // R1-12: refuse existing destination file without overwriting.
        if out_path.exists() {
            return Err(AudioError::new(
                AudioErrorKind::Io,
                "output file already exists",
            ));
        }

        let host = cpal::default_host();
        let (device, supported_config) = match cfg.source {
            CaptureSource::SystemOutput => {
                let device = host.default_output_device().ok_or_else(|| {
                    AudioError::new(
                        AudioErrorKind::NoDevice,
                        "no default system output device available for WASAPI loopback",
                    )
                })?;
                let config = device.default_output_config().map_err(map_cpal_error)?;
                (device, config)
            }
            CaptureSource::Microphone => {
                let device = host.default_input_device().ok_or_else(|| {
                    AudioError::new(
                        AudioErrorKind::NoDevice,
                        "no default microphone input device available",
                    )
                })?;
                let config = device.default_input_config().map_err(map_cpal_error)?;
                (device, config)
            }
        };

        let sample_rate = supported_config.sample_rate();
        let in_channels = usize::from(supported_config.channels().max(1));
        let sample_format = supported_config.sample_format();
        let stream_config: StreamConfig = supported_config.into();

        let codec_kind = match cfg.codec {
            AudioCodec::Flac => CodecKind::Flac,
            AudioCodec::Wav => CodecKind::Wav,
        };

        let file_writer = AudioFileWriter::create(out_path, codec_kind, sample_rate, cfg.channels)
            .map_err(AudioError::from)?;

        // 2-second lock-free SPSC ring buffer (~192 KiB mono / ~384 KiB stereo at 48 kHz).
        let capacity_frames = (sample_rate as usize).saturating_mul(2).max(65_536);
        let (producer, consumer) = audio_ring(capacity_frames, cfg.channels);
        let shared = Arc::new(WriterSharedState::new());

        let stream = build_capture_stream(
            &device,
            stream_config,
            sample_format,
            in_channels,
            cfg.channels,
            producer,
            Arc::clone(&shared),
        )?;

        let writer = WriterHandle::spawn(
            consumer,
            file_writer,
            sample_rate,
            cfg.channels,
            SystemMonoClock::new(),
            Arc::clone(&shared),
        )
        .map_err(AudioError::from)?;

        if let Err(err) = stream.play() {
            drop(stream);
            let _ = writer.stop_and_join();
            return Err(map_cpal_error(err));
        }

        // Clear any stale error from a prior recording once a new recording succeeds.
        self.pending_failure = None;
        self.active = Some(ActiveRecording {
            _stream: stream,
            writer,
            shared,
        });
        Ok(())
    }

    fn is_recording(&self) -> bool {
        self.active
            .as_ref()
            .is_some_and(|a| !a.shared.finished.load(Ordering::Acquire) && !a.shared.has_fatal())
    }

    fn elapsed_ms(&self) -> u64 {
        self.active
            .as_ref()
            .map_or(0, |a| a.shared.elapsed_ms.load(Ordering::Relaxed))
    }

    fn level(&self) -> Level {
        self.active.as_ref().map_or_else(Level::default, |a| {
            let snap = a.shared.level.load();
            Level {
                peak: snap.peak,
                rms: snap.rms,
            }
        })
    }

    fn stop(&mut self) -> Result<PartInfo, AudioError> {
        let Some(active) = self.active.take() else {
            return Err(AudioError::new(
                AudioErrorKind::NotLoaded,
                "recorder is not active",
            ));
        };

        // Drop the cpal stream first so callbacks stop cleanly before finalizing the file.
        drop(active._stream);
        let info = active.writer.stop_and_join().map_err(AudioError::from)?;
        if let Some(err) = active.shared.take_fatal() {
            if self.pending_failure.is_none() {
                self.pending_failure = Some(err.into());
            }
        }
        Ok(part_info_from_encoded(info))
    }

    fn take_failure(&mut self) -> Option<AudioError> {
        self.reap_failed_recording();
        self.pending_failure.take()
    }
}

fn part_info_from_encoded(info: EncodedPartInfo) -> PartInfo {
    let codec = match info.codec {
        CodecKind::Flac => AudioCodec::Flac,
        CodecKind::Wav => AudioCodec::Wav,
    };
    PartInfo {
        codec,
        sample_rate: info.sample_rate,
        channels: info.channels,
        duration_ms: info.duration_ms,
        bytes: info.bytes,
    }
}

fn build_capture_stream(
    device: &cpal::Device,
    stream_config: StreamConfig,
    sample_format: SampleFormat,
    in_channels: usize,
    out_channels: u16,
    mut producer: AudioRingProducer,
    shared: Arc<WriterSharedState>,
) -> Result<Stream, AudioError> {
    let out_ch = usize::from(out_channels);
    let err_callback = move |err: cpal::Error| {
        if err.kind() == cpal::ErrorKind::Xrun {
            log::debug!("rtt-audio capture discontinuity (xrun)");
            return;
        }
        log::warn!("rtt-audio capture stream terminated: {err}");
        shared.signal_fatal(map_cpal_internal_error(&err));
    };

    let result = match sample_format {
        SampleFormat::F32 => device.build_input_stream(
            stream_config,
            move |data: &[f32], _| {
                let mut frame_out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    let n = convert_frame_f32(frame, out_channels, &mut frame_out);
                    if n == out_ch {
                        producer.push_one_frame(&frame_out[..out_ch]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::I16 => device.build_input_stream(
            stream_config,
            move |data: &[i16], _| {
                let mut frame_out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    let n = convert_frame_i16(frame, out_channels, &mut frame_out);
                    if n == out_ch {
                        producer.push_one_frame(&frame_out[..out_ch]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::I32 => device.build_input_stream(
            stream_config,
            move |data: &[i32], _| {
                let mut frame_out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    let n = convert_frame_i32(frame, out_channels, &mut frame_out);
                    if n == out_ch {
                        producer.push_one_frame(&frame_out[..out_ch]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::I24 => device.build_input_stream(
            stream_config,
            move |data: &[cpal::I24], _| {
                let mut frame_out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    if out_channels == 1 {
                        let mut sum = 0i64;
                        for &s in frame {
                            sum += i64::from(s.to_sample::<i16>());
                        }
                        frame_out[0] = (sum / (frame.len() as i64))
                            .clamp(i64::from(i16::MIN), i64::from(i16::MAX))
                            as i16;
                    } else {
                        let left = frame[0].to_sample::<i16>();
                        let right = frame.get(1).map_or(left, |s| s.to_sample::<i16>());
                        frame_out[0] = left;
                        frame_out[1] = right;
                    }
                    producer.push_one_frame(&frame_out[..out_ch]);
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::U16 => device.build_input_stream(
            stream_config,
            move |data: &[u16], _| {
                let mut frame_out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    let n = convert_frame_u16(frame, out_channels, &mut frame_out);
                    if n == out_ch {
                        producer.push_one_frame(&frame_out[..out_ch]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::F64 => device.build_input_stream(
            stream_config,
            move |data: &[f64], _| {
                let mut frame_out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    let n = convert_frame_f64(frame, out_channels, &mut frame_out);
                    if n == out_ch {
                        producer.push_one_frame(&frame_out[..out_ch]);
                    }
                }
            },
            err_callback,
            None,
        ),
        SampleFormat::U8 => device.build_input_stream(
            stream_config,
            move |data: &[u8], _| {
                let mut frame_out = [0i16; 2];
                for frame in data.chunks_exact(in_channels) {
                    let n = convert_frame_u8(frame, out_channels, &mut frame_out);
                    if n == out_ch {
                        producer.push_one_frame(&frame_out[..out_ch]);
                    }
                }
            },
            err_callback,
            None,
        ),
        other => {
            return Err(AudioError::new(
                AudioErrorKind::Unsupported,
                format!("unsupported capture sample format: {other:?}"),
            ));
        }
    };

    result.map_err(map_cpal_error)
}

fn map_cpal_internal_error(err: &cpal::Error) -> InternalError {
    let kind = match err.kind() {
        cpal::ErrorKind::DeviceNotAvailable => InternalErrorKind::NoDevice,
        cpal::ErrorKind::UnsupportedConfig | cpal::ErrorKind::UnsupportedOperation => {
            InternalErrorKind::Unsupported
        }
        cpal::ErrorKind::DeviceBusy => InternalErrorKind::Busy,
        _ => InternalErrorKind::Backend,
    };
    InternalError::new(kind, format!("capture backend error: {err}"))
}

fn map_cpal_error(err: cpal::Error) -> AudioError {
    map_cpal_internal_error(&err).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send<T: Send>() {}

    #[test]
    fn a1_wasapi_recorder_is_send_and_rejects_stop_when_idle() {
        assert_send::<WasapiRecorder>();
        let mut rec = WasapiRecorder::new();
        assert!(!rec.is_recording());
        assert_eq!(rec.elapsed_ms(), 0);
        assert_eq!(rec.level(), Level::default());
        assert!(rec.take_failure().is_none());

        let err = rec.stop().expect_err("stop while idle must fail");
        assert_eq!(err.kind, AudioErrorKind::NotLoaded);
    }

    #[test]
    fn a2_wasapi_recorder_rejects_invalid_channel_count() {
        let mut rec = WasapiRecorder::new();
        let cfg = RecorderConfig {
            source: CaptureSource::SystemOutput,
            channels: 3,
            codec: AudioCodec::Flac,
        };
        let path = std::env::temp_dir().join("rtt-audio-invalid-ch.flac");
        let _ = std::fs::remove_file(&path);
        let err = rec
            .start(&path, &cfg)
            .expect_err("3 channels must be rejected");
        assert_eq!(err.kind, AudioErrorKind::Unsupported);
        assert!(!path.exists());
    }

    #[test]
    fn r1_12_recorder_start_refuses_existing_file_without_overwriting() {
        let mut rec = WasapiRecorder::new();
        for codec in [AudioCodec::Flac, AudioCodec::Wav] {
            let ext = match codec {
                AudioCodec::Flac => "flac",
                AudioCodec::Wav => "wav",
            };
            let path = std::env::temp_dir().join(format!(
                "rtt-r1-12-existing-{}-{ext}.{ext}",
                std::process::id()
            ));
            std::fs::write(&path, b"DO-NOT-OVERWRITE").expect("seed existing file");

            let cfg = RecorderConfig {
                source: CaptureSource::SystemOutput,
                channels: 1,
                codec,
            };
            let err = rec
                .start(&path, &cfg)
                .expect_err("existing out_path must be rejected");
            assert_eq!(err.kind, AudioErrorKind::Io);
            assert!(!rec.is_recording());
            assert_eq!(
                std::fs::read(&path).expect("read existing file"),
                b"DO-NOT-OVERWRITE"
            );
            let _ = std::fs::remove_file(&path);
        }
    }

    #[test]
    fn r1_q4_recorder_restarts_after_async_failure_without_stop() {
        let path1 =
            std::env::temp_dir().join(format!("rtt-r1-q4-part1-{}.flac", std::process::id()));
        let path2 =
            std::env::temp_dir().join(format!("rtt-r1-q4-part2-{}.flac", std::process::id()));
        let _ = std::fs::remove_file(&path1);
        let _ = std::fs::remove_file(&path2);

        let mut rec = WasapiRecorder::new();
        let cfg = RecorderConfig {
            source: CaptureSource::SystemOutput,
            channels: 1,
            codec: AudioCodec::Flac,
        };

        match rec.start(&path1, &cfg) {
            Err(e) if e.kind == AudioErrorKind::NoDevice => return,
            Err(e) => panic!("unexpected start error: {e}"),
            Ok(()) => {}
        }
        assert!(rec.is_recording());
        std::thread::sleep(std::time::Duration::from_millis(150));

        // Simulate asynchronous capture device death (as cpal error callback does).
        if let Some(active) = &rec.active {
            active.shared.signal_fatal(InternalError::new(
                InternalErrorKind::NoDevice,
                "simulated capture device disconnect",
            ));
        }
        assert!(!rec.is_recording());

        // Case A: call start() directly WITHOUT calling stop() or take_failure().
        rec.start(&path2, &cfg)
            .expect("Q4: start() must succeed after async capture failure without stop()");
        assert!(rec.is_recording());
        assert!(
            rec.take_failure().is_none(),
            "stale failure cleared once new recording starts"
        );

        // Verify part1 was cleanly finalized before part2 started.
        let (_dec, info1) =
            crate::player::open_decoder(&path1).expect("part1 must be finalized and decodable");
        assert!(info1.duration_ms.unwrap_or(0) >= 80);

        std::thread::sleep(std::time::Duration::from_millis(120));
        let part2 = rec.stop().expect("stop part2");
        assert!(part2.duration_ms >= 80);

        let _ = std::fs::remove_file(&path1);
        let _ = std::fs::remove_file(&path2);
    }
}
