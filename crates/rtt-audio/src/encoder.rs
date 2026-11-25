//! Streaming 16-bit FLAC (`flacenc 0.5.1`) and WAV (`hound 3.5.1`) encoders (A-2).

use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use flacenc::bitsink::ByteSink;
use flacenc::component::{BitRepr, StreamInfo};
use flacenc::config;
use flacenc::error::{Verified, Verify};
use flacenc::source::{Context, Fill, FrameBuf};

use crate::error::{InternalError, InternalErrorKind};

/// Fixed FLAC block size (RFC 9639 subset compliant for <= 48 kHz and fast streaming).
const FLAC_BLOCK_SIZE: usize = 4096;

/// Output container/codec selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CodecKind {
    /// Lossless streaming FLAC.
    Flac,
    /// Uncompressed 16-bit PCM WAV.
    Wav,
}

/// Summary returned when an audio file has been finalized.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedPartInfo {
    /// Codec used to write the file.
    pub codec: CodecKind,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Channel count (1 or 2).
    pub channels: u16,
    /// Total PCM frames written.
    pub frames_written: u64,
    /// Recorded duration in milliseconds.
    pub duration_ms: u64,
    /// Final file size in bytes.
    pub bytes: u64,
}

/// Constant-memory streaming FLAC writer built on `flacenc 0.5.1` low-level frame encoding.
///
/// Each fixed-size block (`4096` frames) is encoded immediately, serialized into a reused
/// [`ByteSink`], and flushed to disk. Only the 34-byte `STREAMINFO` block at file offset 8
/// is rewritten during [`Self::finalize`], keeping memory strictly O(1) for recordings of
/// any length.
pub struct StreamingFlacWriter<W: Write + Seek> {
    writer: W,
    config: Verified<config::Encoder>,
    stream_info: StreamInfo,
    framebuf: FrameBuf,
    context: Context,
    byte_sink: ByteSink,
    pending: Vec<i32>,
    channels: usize,
    sample_rate: u32,
    frames_written: u64,
    encoded_blocks: u64,
    flushed_blocks: u64,
    finalized: bool,
}

impl<W: Write + Seek> StreamingFlacWriter<W> {
    /// Creates a streaming FLAC writer and emits the placeholder 42-byte header.
    pub fn new(mut writer: W, sample_rate: u32, channels: u16) -> Result<Self, InternalError> {
        let ch = usize::from(channels);
        if ch == 0 || ch > 2 {
            return Err(InternalError::new(
                InternalErrorKind::Unsupported,
                format!("unsupported channel count: {channels}"),
            ));
        }

        let mut enc_cfg = config::Encoder::default();
        enc_cfg.block_size = FLAC_BLOCK_SIZE;
        enc_cfg.multithread = false;
        let config = enc_cfg.into_verified().map_err(|(_, e)| {
            InternalError::new(
                InternalErrorKind::Backend,
                format!("FLAC encoder config verification failed: {e}"),
            )
        })?;

        let mut stream_info = StreamInfo::new(sample_rate as usize, ch, 16).map_err(|e| {
            InternalError::new(
                InternalErrorKind::Unsupported,
                format!("invalid FLAC stream parameters: {e}"),
            )
        })?;
        stream_info
            .set_block_sizes(FLAC_BLOCK_SIZE, FLAC_BLOCK_SIZE)
            .map_err(|e| {
                InternalError::new(
                    InternalErrorKind::Backend,
                    format!("failed to set FLAC block size: {e}"),
                )
            })?;
        // Ensure placeholder min_frame_size/max_frame_size serialize cleanly before any frame.
        stream_info.set_frame_sizes(0, 0).map_err(|e| {
            InternalError::new(
                InternalErrorKind::Backend,
                format!("failed to initialize FLAC frame sizes: {e}"),
            )
        })?;

        let mut byte_sink = ByteSink::with_capacity(FLAC_BLOCK_SIZE * ch * 3);
        // Write 4-byte magic ("fLaC") + 4-byte last-metadata-block header (STREAMINFO, 34 bytes)
        // + 34-byte placeholder STREAMINFO.
        writer
            .write_all(b"fLaC")
            .map_err(|e| InternalError::io(&e))?;
        writer
            .write_all(&[0x80, 0x00, 0x00, 34])
            .map_err(|e| InternalError::io(&e))?;
        stream_info.write(&mut byte_sink).map_err(|e| {
            InternalError::new(
                InternalErrorKind::Backend,
                format!("failed to serialize FLAC STREAMINFO header: {e}"),
            )
        })?;
        writer
            .write_all(byte_sink.as_slice())
            .map_err(|e| InternalError::io(&e))?;
        byte_sink.clear();

        // Reset frame_sizes to StreamInfo's initial min/max tracking state (u32::MAX / 0)
        // by creating a fresh StreamInfo for tracking actual frames.
        let mut tracked_info = StreamInfo::new(sample_rate as usize, ch, 16).map_err(|e| {
            InternalError::new(
                InternalErrorKind::Unsupported,
                format!("invalid FLAC stream parameters: {e}"),
            )
        })?;
        tracked_info
            .set_block_sizes(FLAC_BLOCK_SIZE, FLAC_BLOCK_SIZE)
            .map_err(|e| {
                InternalError::new(
                    InternalErrorKind::Backend,
                    format!("failed to set FLAC block size: {e}"),
                )
            })?;

        let framebuf = FrameBuf::with_size(ch, FLAC_BLOCK_SIZE).map_err(|e| {
            InternalError::new(
                InternalErrorKind::Backend,
                format!("failed to allocate FLAC frame buffer: {e}"),
            )
        })?;

        Ok(Self {
            writer,
            config,
            stream_info: tracked_info,
            framebuf,
            context: Context::new(16, ch),
            byte_sink,
            pending: Vec::with_capacity(FLAC_BLOCK_SIZE * ch),
            channels: ch,
            sample_rate,
            frames_written: 0,
            encoded_blocks: 0,
            flushed_blocks: 0,
            finalized: false,
        })
    }

    /// Writes interleaved 16-bit PCM samples (`samples.len()` must be a multiple of `channels`).
    pub fn write_interleaved_i16(&mut self, samples: &[i16]) -> Result<(), InternalError> {
        let block_samples = FLAC_BLOCK_SIZE * self.channels;
        let aligned_len = (samples.len() / self.channels) * self.channels;
        let mut idx = 0usize;

        while idx < aligned_len {
            let space = block_samples - self.pending.len();
            let take = space.min(aligned_len - idx);
            self.pending
                .extend(samples[idx..idx + take].iter().map(|&s| i32::from(s)));
            idx += take;

            if self.pending.len() == block_samples {
                self.flush_pending_block()?;
            }
        }
        Ok(())
    }

    /// Writes `frame_count` zero PCM frames without allocating large buffers.
    pub fn write_silence_frames(&mut self, mut frame_count: u64) -> Result<(), InternalError> {
        const CHUNK_SAMPLES: usize = 2048;
        let zeros = [0i16; CHUNK_SAMPLES];
        let max_frames_per_chunk = CHUNK_SAMPLES / self.channels;
        while frame_count > 0 {
            let take_frames = (frame_count as usize).min(max_frames_per_chunk);
            self.write_interleaved_i16(&zeros[..take_frames * self.channels])?;
            frame_count -= take_frames as u64;
        }
        Ok(())
    }

    fn flush_pending_block(&mut self) -> Result<(), InternalError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        let frames_in_block = self.pending.len() / self.channels;
        self.framebuf.fill_interleaved(&self.pending).map_err(|e| {
            InternalError::new(
                InternalErrorKind::Backend,
                format!("FLAC framebuf fill error: {e}"),
            )
        })?;
        self.context.fill_interleaved(&self.pending).map_err(|e| {
            InternalError::new(
                InternalErrorKind::Backend,
                format!("FLAC context update error: {e}"),
            )
        })?;

        let frame_number = self.context.current_frame_number().unwrap_or(0);
        let frame = flacenc::encode_fixed_size_frame(
            &self.config,
            &self.framebuf,
            frame_number,
            &self.stream_info,
        )
        .map_err(|e| {
            InternalError::new(
                InternalErrorKind::Backend,
                format!("FLAC frame encode error: {e}"),
            )
        })?;

        self.stream_info.update_frame_info(&frame);
        self.byte_sink.clear();
        frame.write(&mut self.byte_sink).map_err(|e| {
            InternalError::new(
                InternalErrorKind::Backend,
                format!("FLAC frame serialize error: {e}"),
            )
        })?;
        self.writer
            .write_all(self.byte_sink.as_slice())
            .map_err(|e| InternalError::io(&e))?;

        self.pending.clear();
        self.frames_written = self.frames_written.saturating_add(frames_in_block as u64);
        self.encoded_blocks = self.encoded_blocks.saturating_add(1);
        Ok(())
    }

    /// Returns `true` if at least one newly encoded FLAC frame is buffered since the last flush.
    #[must_use]
    pub const fn has_unflushed_blocks(&self) -> bool {
        self.encoded_blocks > self.flushed_blocks
    }

    /// Flushes the underlying writer buffer to the OS without modifying `STREAMINFO` (R2).
    pub fn flush(&mut self) -> Result<(), InternalError> {
        self.writer.flush().map_err(|e| InternalError::io(&e))?;
        self.flushed_blocks = self.encoded_blocks;
        Ok(())
    }

    /// Flushes any partial final block and patches the 34-byte `STREAMINFO` header at offset 8.
    pub fn finalize(mut self) -> Result<u64, InternalError> {
        if self.finalized {
            return Ok(self.frames_written);
        }
        self.finalized = true;

        if !self.pending.is_empty() {
            self.flush_pending_block()?;
        }

        // Preserve fixed-block-size RFC 9639 header invariant even if the final frame was shorter.
        self.stream_info
            .set_block_sizes(FLAC_BLOCK_SIZE, FLAC_BLOCK_SIZE)
            .map_err(|e| {
                InternalError::new(
                    InternalErrorKind::Backend,
                    format!("failed to restore FLAC block sizes: {e}"),
                )
            })?;
        if self.frames_written == 0 {
            self.stream_info.set_frame_sizes(0, 0).map_err(|e| {
                InternalError::new(
                    InternalErrorKind::Backend,
                    format!("failed to finalize empty FLAC frame sizes: {e}"),
                )
            })?;
        }
        self.stream_info.set_md5_digest(&self.context.md5_digest());
        self.stream_info
            .set_total_samples(self.context.total_samples());

        self.byte_sink.clear();
        self.stream_info.write(&mut self.byte_sink).map_err(|e| {
            InternalError::new(
                InternalErrorKind::Backend,
                format!("failed to serialize final FLAC STREAMINFO: {e}"),
            )
        })?;

        self.writer
            .seek(SeekFrom::Start(8))
            .map_err(|e| InternalError::io(&e))?;
        self.writer
            .write_all(self.byte_sink.as_slice())
            .map_err(|e| InternalError::io(&e))?;
        self.writer.flush().map_err(|e| InternalError::io(&e))?;

        Ok(self.frames_written)
    }

    /// Returns total PCM frames written (including buffered pending samples).
    #[must_use]
    pub fn frames_written(&self) -> u64 {
        self.frames_written
            .saturating_add((self.pending.len() / self.channels) as u64)
    }

    /// Returns sample rate in Hz.
    #[must_use]
    pub const fn sample_rate(&self) -> u32 {
        self.sample_rate
    }
}

enum FileEncoderInner {
    Flac(Box<StreamingFlacWriter<BufWriter<File>>>),
    Wav(hound::WavWriter<BufWriter<File>>),
}

/// File-backed streaming audio encoder supporting 16-bit FLAC and WAV (A-2).
pub struct AudioFileWriter {
    path: PathBuf,
    codec: CodecKind,
    sample_rate: u32,
    channels: u16,
    frames_written: u64,
    flushed_frames: u64,
    inner: FileEncoderInner,
}

impl AudioFileWriter {
    /// Opens `path` and initializes a streaming 16-bit FLAC or WAV file writer.
    pub fn create(
        path: &Path,
        codec: CodecKind,
        sample_rate: u32,
        channels: u16,
    ) -> Result<Self, InternalError> {
        if channels == 0 || channels > 2 {
            return Err(InternalError::new(
                InternalErrorKind::Unsupported,
                format!("unsupported channel count: {channels} (expected 1 or 2)"),
            ));
        }
        if sample_rate == 0 {
            return Err(InternalError::new(
                InternalErrorKind::Unsupported,
                "sample_rate must be non-zero",
            ));
        }

        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| InternalError::io(&e))?;
        let buffered = BufWriter::with_capacity(64 * 1024, file);

        let inner = match codec {
            CodecKind::Flac => FileEncoderInner::Flac(Box::new(StreamingFlacWriter::new(
                buffered,
                sample_rate,
                channels,
            )?)),
            CodecKind::Wav => {
                let spec = hound::WavSpec {
                    channels,
                    sample_rate,
                    bits_per_sample: 16,
                    sample_format: hound::SampleFormat::Int,
                };
                let wav = hound::WavWriter::new(buffered, spec).map_err(|e| {
                    InternalError::new(
                        InternalErrorKind::Io,
                        format!("failed to create WAV writer: {e}"),
                    )
                })?;
                FileEncoderInner::Wav(wav)
            }
        };

        Ok(Self {
            path: path.to_path_buf(),
            codec,
            sample_rate,
            channels,
            frames_written: 0,
            flushed_frames: 0,
            inner,
        })
    }

    /// Writes interleaved 16-bit PCM samples (`samples.len()` must be a multiple of `channels`).
    pub fn write_interleaved_i16(&mut self, samples: &[i16]) -> Result<(), InternalError> {
        let ch = usize::from(self.channels);
        let frames = samples.len() / ch;
        if frames == 0 {
            return Ok(());
        }
        let aligned = &samples[..frames * ch];
        match &mut self.inner {
            FileEncoderInner::Flac(w) => w.write_interleaved_i16(aligned)?,
            FileEncoderInner::Wav(w) => {
                for &s in aligned {
                    w.write_sample(s).map_err(|e| {
                        InternalError::new(
                            InternalErrorKind::Io,
                            format!("WAV sample write error: {e}"),
                        )
                    })?;
                }
            }
        }
        self.frames_written = self.frames_written.saturating_add(frames as u64);
        Ok(())
    }

    /// Writes `frame_count` silent (zero) PCM frames.
    pub fn write_silence_frames(&mut self, frame_count: u64) -> Result<(), InternalError> {
        if frame_count == 0 {
            return Ok(());
        }
        match &mut self.inner {
            FileEncoderInner::Flac(w) => w.write_silence_frames(frame_count)?,
            FileEncoderInner::Wav(w) => {
                let total_samples = frame_count.saturating_mul(u64::from(self.channels));
                for _ in 0..total_samples {
                    w.write_sample(0i16).map_err(|e| {
                        InternalError::new(
                            InternalErrorKind::Io,
                            format!("WAV silence write error: {e}"),
                        )
                    })?;
                }
            }
        }
        self.frames_written = self.frames_written.saturating_add(frame_count);
        Ok(())
    }

    /// Returns `true` if encoded audio data is buffered and ready to be flushed to the OS.
    #[must_use]
    pub fn has_unflushed_output(&self) -> bool {
        match &self.inner {
            FileEncoderInner::Flac(w) => w.has_unflushed_blocks(),
            FileEncoderInner::Wav(_) => self.frames_written > self.flushed_frames,
        }
    }

    /// Flushes buffered audio data to the OS without updating FLAC `STREAMINFO` (R2).
    pub fn flush(&mut self) -> Result<(), InternalError> {
        match &mut self.inner {
            FileEncoderInner::Flac(w) => w.flush()?,
            FileEncoderInner::Wav(w) => {
                w.flush().map_err(|e| {
                    InternalError::new(InternalErrorKind::Io, format!("WAV flush error: {e}"))
                })?;
            }
        }
        self.flushed_frames = self.frames_written;
        Ok(())
    }

    /// Finalizes headers, flushes the file to disk, and returns part metadata.
    pub fn finalize(self) -> Result<EncodedPartInfo, InternalError> {
        match self.inner {
            FileEncoderInner::Flac(w) => {
                let _ = w.finalize()?;
            }
            FileEncoderInner::Wav(w) => {
                w.finalize().map_err(|e| {
                    InternalError::new(InternalErrorKind::Io, format!("WAV finalize error: {e}"))
                })?;
            }
        }
        let bytes = std::fs::metadata(&self.path)
            .map(|m| m.len())
            .map_err(|e| InternalError::io(&e))?;
        let duration_ms =
            (self.frames_written.saturating_mul(1000)) / u64::from(self.sample_rate.max(1));

        Ok(EncodedPartInfo {
            codec: self.codec,
            sample_rate: self.sample_rate,
            channels: self.channels,
            frames_written: self.frames_written,
            duration_ms,
            bytes,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io::BufReader;
    use std::time::Duration;

    use rodio::{Decoder, Source};

    use super::*;

    fn temp_path(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "rtt-audio-test-{}-{}-{name}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        p
    }

    fn make_sine_i16(sample_rate: u32, channels: u16, frames: usize, freq_hz: f64) -> Vec<i16> {
        let mut out = Vec::with_capacity(frames * usize::from(channels));
        for i in 0..frames {
            let t = i as f64 / f64::from(sample_rate);
            let s = ((2.0 * std::f64::consts::PI * freq_hz * t).sin() * 12_000.0).round() as i16;
            for ch in 0..channels {
                out.push(if ch == 0 { s } else { s / 2 });
            }
        }
        out
    }

    #[test]
    fn a2_streaming_flac_roundtrip_and_symphonia_seek_mono_and_stereo() {
        for channels in [1u16, 2u16] {
            let path = temp_path(&format!("roundtrip-{channels}ch.flac"));
            let sample_rate = 48_000u32;
            // 3.5 seconds + 13 trailing frames (tests partial final frame < 16 samples!).
            let total_frames = 48_000 * 3 + 24_000 + 13;
            let samples = make_sine_i16(sample_rate, channels, total_frames, 440.0);

            let mut writer = AudioFileWriter::create(&path, CodecKind::Flac, sample_rate, channels)
                .expect("create flac");
            for chunk in samples.chunks(1024 * usize::from(channels)) {
                writer.write_interleaved_i16(chunk).expect("write chunk");
            }
            let info = writer.finalize().expect("finalize flac");
            assert_eq!(info.codec, CodecKind::Flac);
            assert_eq!(info.sample_rate, sample_rate);
            assert_eq!(info.channels, channels);
            assert_eq!(info.frames_written, total_frames as u64);
            assert!(info.bytes > 42);

            // Decode with rodio/symphonia and verify duration + seek!
            let file = File::open(&path).expect("open flac");
            let byte_len = file.metadata().expect("meta").len();
            let mut decoder = Decoder::builder()
                .with_data(BufReader::new(file))
                .with_byte_len(byte_len)
                .with_hint("flac")
                .with_seekable(true)
                .build()
                .expect("decode flac");

            assert_eq!(decoder.sample_rate().get(), sample_rate);
            assert_eq!(decoder.channels().get(), channels);
            let dur = decoder.total_duration().expect("flac duration");
            assert!(
                dur.as_millis().abs_diff(info.duration_ms as u128) <= 5,
                "dur={dur:?}, info={}ms",
                info.duration_ms
            );

            // Seek forward, backward, and past end.
            decoder
                .try_seek(Duration::from_millis(2000))
                .expect("seek forward");
            assert!(decoder.next().is_some());
            decoder
                .try_seek(Duration::from_millis(500))
                .expect("seek backward");
            assert!(decoder.next().is_some());

            let _ = std::fs::remove_file(&path);
        }
    }

    #[test]
    fn a2_streaming_wav_roundtrip_and_symphonia_seek() {
        let path = temp_path("roundtrip.wav");
        let sample_rate = 48_000u32;
        let channels = 1u16;
        let total_frames = 48_000 * 2;
        let samples = make_sine_i16(sample_rate, channels, total_frames, 330.0);

        let mut writer = AudioFileWriter::create(&path, CodecKind::Wav, sample_rate, channels)
            .expect("create wav");
        writer.write_interleaved_i16(&samples).expect("write wav");
        let info = writer.finalize().expect("finalize wav");
        assert_eq!(info.duration_ms, 2_000);

        let file = File::open(&path).expect("open wav");
        let byte_len = file.metadata().expect("meta").len();
        let mut decoder = Decoder::builder()
            .with_data(BufReader::new(file))
            .with_byte_len(byte_len)
            .with_hint("wav")
            .with_seekable(true)
            .build()
            .expect("decode wav");

        assert_eq!(decoder.sample_rate().get(), sample_rate);
        assert_eq!(decoder.total_duration(), Some(Duration::from_secs(2)));
        decoder
            .try_seek(Duration::from_millis(1200))
            .expect("seek wav");
        assert!(decoder.next().is_some());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a2_streaming_flac_handles_empty_zero_samples() {
        let path = temp_path("empty.flac");
        let writer =
            AudioFileWriter::create(&path, CodecKind::Flac, 48_000, 1).expect("create empty flac");
        let info = writer.finalize().expect("finalize empty flac");
        assert_eq!(info.frames_written, 0);
        assert_eq!(info.duration_ms, 0);
        assert_eq!(info.bytes, 42);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn r1_12_audio_file_writer_create_refuses_existing_file() {
        for codec in [CodecKind::Flac, CodecKind::Wav] {
            let ext = match codec {
                CodecKind::Flac => "flac",
                CodecKind::Wav => "wav",
            };
            let path = temp_path(&format!("existing.{ext}"));
            std::fs::write(&path, b"KEEP-EXISTING").expect("seed file");

            let err = match AudioFileWriter::create(&path, codec, 48_000, 1) {
                Ok(_) => panic!("existing {ext} must be refused"),
                Err(e) => e,
            };
            assert_eq!(err.kind, InternalErrorKind::Io);
            assert_eq!(
                std::fs::read(&path).expect("read back"),
                b"KEEP-EXISTING",
                "existing file must not be overwritten"
            );
            let _ = std::fs::remove_file(&path);
        }
    }

    #[test]
    fn r1_q1_unfinalized_crash_flac_behavior_in_symphonia() {
        // (a) Simulate process crash after 12 complete 4096-sample frames (~1.024s at 48kHz)
        // were flushed to disk without calling finalize().
        let path_flushed = temp_path("crash-flushed.flac");
        let sample_rate = 48_000u32;
        let frames = 4096 * 12;
        let samples = make_sine_i16(sample_rate, 1, frames, 440.0);
        {
            let file = File::create(&path_flushed).expect("create");
            let mut w = StreamingFlacWriter::new(file, sample_rate, 1).expect("new flac");
            w.write_interleaved_i16(&samples).expect("write frames");
            // Drop without finalize() -> header retains placeholder STREAMINFO (total_samples=0).
        }

        let raw = std::fs::read(&path_flushed).expect("read crashed flac");
        assert!(raw.len() > 42);
        // RFC 9639 STREAMINFO starts at byte 8; total_samples is 36 bits spanning bytes 21..26.
        let total_samples_header: u64 = (u64::from(raw[21] & 0x0F) << 32)
            | (u64::from(raw[22]) << 24)
            | (u64::from(raw[23]) << 16)
            | (u64::from(raw[24]) << 8)
            | u64::from(raw[25]);
        assert_eq!(
            total_samples_header, 0,
            "unfinalized header total_samples=0"
        );
        assert_eq!(&raw[26..42], &[0u8; 16], "unfinalized header md5=0");

        let (mut dec, info) =
            crate::player::open_decoder(&path_flushed).expect("symphonia opens unfinalized flac");
        assert_eq!(info.sample_rate, sample_rate);
        assert_eq!(info.channels, 1);
        assert_eq!(
            info.duration_ms, None,
            "unfinalized total_samples=0 yields duration_ms=None"
        );
        let seek_res = dec.try_seek(Duration::from_millis(500));
        let decoded_after_seek = dec.count();
        println!(
            "[R1-Q1(a) flushed-no-finalize] bytes={} header_total_samples=0 open=Ok duration_ms={:?} seek_500ms={:?} remaining_samples={}",
            raw.len(),
            info.duration_ms,
            seek_res,
            decoded_after_seek
        );

        // Count full decode without seeking on the same unfinalized file.
        let (dec_full, _) = crate::player::open_decoder(&path_flushed).expect("re-open");
        let full_decoded = dec_full.count();
        assert_eq!(full_decoded, frames, "all flushed frames decode losslessly");

        // (b) Simulate crash mid-frame: truncate last 17 bytes from the unfinalized file.
        let path_trunc = temp_path("crash-truncated.flac");
        std::fs::write(&path_trunc, &raw[..raw.len() - 17]).expect("write truncated");
        let (dec_trunc, info_trunc) =
            crate::player::open_decoder(&path_trunc).expect("symphonia opens truncated flac");
        let trunc_decoded = dec_trunc.count();
        println!(
            "[R1-Q1(b) truncated-tail] bytes={} open=Ok duration_ms={:?} decoded_samples={} (intact_frames={})",
            raw.len() - 17,
            info_trunc.duration_ms,
            trunc_decoded,
            trunc_decoded / 4096
        );
        assert_eq!(
            trunc_decoded,
            4096 * 11,
            "11 intact frames decode cleanly before truncated 12th frame"
        );

        // (c) Simulate crash before BufWriter flushes any audio frame (42-byte header only).
        let path_hdr = temp_path("crash-header-only.flac");
        std::fs::write(&path_hdr, &raw[..42]).expect("write header only");
        let hdr_open = crate::player::open_decoder(&path_hdr);
        println!(
            "[R1-Q1(c) header-only-42B] open_result={:?}",
            hdr_open.as_ref().map(|(_, i)| *i)
        );

        let _ = std::fs::remove_file(&path_flushed);
        let _ = std::fs::remove_file(&path_trunc);
        let _ = std::fs::remove_file(&path_hdr);
    }
}
