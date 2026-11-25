//! Background writer thread driving ring-buffer drain, silence padding, metering,
//! and streaming file encoding (A-2, A-3, A-4, A-5).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use crate::encoder::{AudioFileWriter, EncodedPartInfo};
use crate::error::{InternalError, InternalErrorKind};
use crate::level::{AtomicLevel, LevelMeter};
use crate::ring::AudioRingConsumer;
use crate::timing::{MonoClock, SilencePadder};

/// Delay before the first periodic `BufWriter` flush after recording starts (R2: within 1s).
const FIRST_FLUSH_DELAY_NS: u64 = 500_000_000;
/// Interval between subsequent periodic `BufWriter` flushes during recording (R2: every 5s).
const PERIODIC_FLUSH_INTERVAL_NS: u64 = 5_000_000_000;

/// Shared recording runtime telemetry polled lock-free by the UI/controller.
#[derive(Debug, Default)]
pub struct WriterSharedState {
    /// Latest 50ms windowed peak and RMS level.
    pub level: AtomicLevel,
    /// Recorded duration in milliseconds (wall-clock aligned).
    pub elapsed_ms: AtomicU64,
    /// Number of periodic `BufWriter` flushes completed during the recording (R2).
    pub flush_count: AtomicU64,
    /// Set to `true` once the writer has stopped and finalized the file.
    pub finished: AtomicBool,
    /// Set by caller or fatal capture error to request clean finalization.
    pub stop_requested: AtomicBool,
    /// Pending fatal error (captured either from audio callback or encoder I/O).
    fatal_error: Mutex<Option<InternalError>>,
}

impl WriterSharedState {
    /// Creates fresh shared state for a recording session.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records a fatal error (keeps the first error) and signals the writer to finalize.
    pub fn signal_fatal(&self, err: InternalError) {
        if let Ok(mut slot) = self.fatal_error.lock() {
            if slot.is_none() {
                *slot = Some(err);
            }
        }
        self.stop_requested.store(true, Ordering::Release);
    }

    /// Takes the fatal error once, returning `None` on subsequent calls.
    #[must_use]
    pub fn take_fatal(&self) -> Option<InternalError> {
        self.fatal_error
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
    }

    /// Returns `true` if a fatal error is currently stored.
    #[must_use]
    pub fn has_fatal(&self) -> bool {
        self.fatal_error
            .lock()
            .map(|slot| slot.is_some())
            .unwrap_or(false)
    }
}

/// Handle to the running writer thread.
pub struct WriterHandle {
    join: Option<JoinHandle<Result<EncodedPartInfo, InternalError>>>,
    shared: Arc<WriterSharedState>,
}

impl WriterHandle {
    /// Spawns the background writer thread with the given consumer, encoder, and clock.
    pub fn spawn<C: MonoClock + 'static>(
        consumer: AudioRingConsumer,
        writer: AudioFileWriter,
        sample_rate: u32,
        channels: u16,
        clock: C,
        shared: Arc<WriterSharedState>,
    ) -> Result<Self, InternalError> {
        // Anchor wall-clock origin synchronously on the caller thread before the writer thread starts.
        let start_ns = clock.now_ns();
        let shared_thread = Arc::clone(&shared);
        let join = thread::Builder::new()
            .name("rtt-audio-writer".to_owned())
            .spawn(move || {
                run_writer_loop(
                    consumer,
                    writer,
                    sample_rate,
                    channels,
                    clock,
                    start_ns,
                    shared_thread,
                )
            })
            .map_err(|e| {
                InternalError::new(
                    InternalErrorKind::Backend,
                    format!("failed to spawn audio writer thread: {e}"),
                )
            })?;

        Ok(Self {
            join: Some(join),
            shared,
        })
    }

    /// Signals stop, waits for the writer thread to finalize the file, and returns metadata.
    pub fn stop_and_join(mut self) -> Result<EncodedPartInfo, InternalError> {
        self.shared.stop_requested.store(true, Ordering::Release);
        self.join_inner()
    }

    fn join_inner(&mut self) -> Result<EncodedPartInfo, InternalError> {
        let Some(handle) = self.join.take() else {
            return Err(InternalError::new(
                InternalErrorKind::NotLoaded,
                "writer thread already joined",
            ));
        };
        match handle.join() {
            Ok(res) => res,
            Err(_) => Err(InternalError::new(
                InternalErrorKind::Backend,
                "audio writer thread terminated unexpectedly",
            )),
        }
    }
}

impl Drop for WriterHandle {
    fn drop(&mut self) {
        self.shared.stop_requested.store(true, Ordering::Release);
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

fn run_writer_loop<C: MonoClock>(
    mut consumer: AudioRingConsumer,
    mut writer: AudioFileWriter,
    sample_rate: u32,
    channels: u16,
    clock: C,
    start_ns: u64,
    shared: Arc<WriterSharedState>,
) -> Result<EncodedPartInfo, InternalError> {
    let ch = usize::from(channels.max(1));
    let mut scratch = vec![0i16; 4096 * ch];
    let mut padder = SilencePadder::new(sample_rate, start_ns);
    let mut meter = LevelMeter::new(sample_rate, channels);
    let mut next_flush_ns = start_ns.saturating_add(FIRST_FLUSH_DELAY_NS);

    let mut write_err: Option<InternalError> = None;

    loop {
        let stop_now = shared.stop_requested.load(Ordering::Acquire);
        let mut made_progress = false;

        // 1. Account for any ring-buffer overflow frames by emitting matching silence (A-4).
        let dropped = consumer.take_dropped_frames();
        if dropped > 0 {
            made_progress = true;
            if let Err(e) = writer.write_silence_frames(dropped) {
                write_err = Some(e);
                break;
            }
            padder.record_written(dropped);
            meter.push_silence((dropped as usize).saturating_mul(ch), &shared.level);
        }

        // 2. Drain available frames from the ring buffer.
        let popped = consumer.pop_interleaved(&mut scratch);
        if popped > 0 {
            let frames = (popped / ch) as u64;
            let total_queued_frames = frames.saturating_add(consumer.available_frames() as u64);
            let now_ns = clock.now_ns();
            let pre_pad = padder.silence_before_packet(now_ns, total_queued_frames);
            if pre_pad > 0 {
                if let Err(e) = writer.write_silence_frames(pre_pad) {
                    write_err = Some(e);
                    break;
                }
                padder.record_written(pre_pad);
                meter.push_silence((pre_pad as usize).saturating_mul(ch), &shared.level);
            }

            if let Err(e) = writer.write_interleaved_i16(&scratch[..popped]) {
                write_err = Some(e);
                break;
            }
            padder.record_written(frames);
            meter.push_i16(&scratch[..popped], &shared.level);
            shared
                .elapsed_ms
                .store(padder.elapsed_ms(), Ordering::Relaxed);
            if let Err(e) = maybe_periodic_flush(&mut writer, now_ns, &mut next_flush_ns, &shared) {
                write_err = Some(e);
                break;
            }
            continue;
        }

        if stop_now {
            break;
        }

        // 3. Idle tick: fill silence gaps so silent WASAPI loopback stays wall-clock aligned (A-3).
        let now_ns = clock.now_ns();
        let idle_pad = padder.silence_on_idle(now_ns);
        if idle_pad > 0 {
            made_progress = true;
            if let Err(e) = writer.write_silence_frames(idle_pad) {
                write_err = Some(e);
                break;
            }
            padder.record_written(idle_pad);
            meter.push_silence((idle_pad as usize).saturating_mul(ch), &shared.level);
            shared
                .elapsed_ms
                .store(padder.elapsed_ms(), Ordering::Relaxed);
        }

        if let Err(e) = maybe_periodic_flush(&mut writer, now_ns, &mut next_flush_ns, &shared) {
            write_err = Some(e);
            break;
        }

        if !made_progress {
            thread::sleep(Duration::from_millis(10));
        }
    }

    // Drain any final samples queued before stop, then pad trailing silence up to stop wall time.
    if write_err.is_none() {
        loop {
            let dropped = consumer.take_dropped_frames();
            if dropped > 0 {
                if let Err(e) = writer.write_silence_frames(dropped) {
                    write_err = Some(e);
                    break;
                }
                padder.record_written(dropped);
            }
            let popped = consumer.pop_interleaved(&mut scratch);
            if popped == 0 {
                break;
            }
            if let Err(e) = writer.write_interleaved_i16(&scratch[..popped]) {
                write_err = Some(e);
                break;
            }
            padder.record_written((popped / ch) as u64);
        }
    }

    if write_err.is_none() {
        let final_pad = padder.silence_on_finalize(clock.now_ns());
        if final_pad > 0 {
            if let Err(e) = writer.write_silence_frames(final_pad) {
                write_err = Some(e);
            } else {
                padder.record_written(final_pad);
            }
        }
    }

    shared
        .elapsed_ms
        .store(padder.elapsed_ms(), Ordering::Relaxed);
    shared.level.reset();

    let result = match write_err {
        Some(err) => {
            // Still attempt to finalize the file cleanly so recorded audio up to failure is usable.
            let _ = writer.finalize();
            shared.signal_fatal(err.clone());
            Err(err)
        }
        None => match writer.finalize() {
            Ok(info) => Ok(info),
            Err(err) => {
                shared.signal_fatal(err.clone());
                Err(err)
            }
        },
    };

    shared.finished.store(true, Ordering::Release);
    result
}

/// Flushes `BufWriter` to the OS when the next periodic flush deadline is reached and
/// at least one encoded block/sample is pending, without modifying FLAC `STREAMINFO` (R2).
fn maybe_periodic_flush(
    writer: &mut AudioFileWriter,
    now_ns: u64,
    next_flush_ns: &mut u64,
    shared: &WriterSharedState,
) -> Result<(), InternalError> {
    if now_ns >= *next_flush_ns && writer.has_unflushed_output() {
        writer.flush()?;
        shared.flush_count.fetch_add(1, Ordering::Release);
        *next_flush_ns = now_ns.saturating_add(PERIODIC_FLUSH_INTERVAL_NS);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::AtomicU64;

    use super::*;
    use crate::encoder::CodecKind;
    use crate::ring::audio_ring;

    #[derive(Clone)]
    struct FakeClock(Arc<AtomicU64>);

    impl FakeClock {
        fn new() -> Self {
            Self(Arc::new(AtomicU64::new(0)))
        }

        fn advance_ms(&self, ms: u64) {
            self.0.fetch_add(ms * 1_000_000, Ordering::SeqCst);
        }
    }

    impl MonoClock for FakeClock {
        fn now_ns(&self) -> u64 {
            self.0.load(Ordering::SeqCst)
        }
    }

    fn temp_path(name: &str) -> PathBuf {
        let mut p = std::env::temp_dir();
        p.push(format!(
            "rtt-writer-test-{}-{}-{name}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        p
    }

    #[test]
    fn a3_a4_a5_writer_pipeline_pads_silence_and_overflow_with_fake_clock() {
        let path = temp_path("pipeline.flac");
        let sample_rate = 48_000u32;
        let channels = 1u16;
        // Intentionally small ring (256 frames) to exercise overflow accounting too.
        let (mut prod, cons) = audio_ring(256, channels);
        let file_writer =
            AudioFileWriter::create(&path, CodecKind::Flac, sample_rate, channels).expect("create");
        let clock = FakeClock::new();
        let shared = Arc::new(WriterSharedState::new());

        let handle = WriterHandle::spawn(
            cons,
            file_writer,
            sample_rate,
            channels,
            clock.clone(),
            Arc::clone(&shared),
        )
        .expect("spawn");

        // 1. Simulate 500ms of loopback silence (no callbacks).
        clock.advance_ms(500);
        thread::sleep(Duration::from_millis(30));

        // 2. Push 100ms of audio (4800 frames) in chunks so ring stays healthy, then a burst that overflows.
        let loud = vec![16_384i16; 240]; // 5ms
        for _ in 0..20 {
            clock.advance_ms(5);
            prod.push_interleaved(&loud);
            thread::sleep(Duration::from_millis(2));
        }

        // Wait briefly for meter to publish non-zero level from the 100ms loud segment.
        thread::sleep(Duration::from_millis(25));
        let snap = shared.level.load();
        assert!(snap.peak > 0.4, "expected peak > 0.4, got {}", snap.peak);

        // 3. Simulate another 400ms of trailing silence (total wall time = 1000ms).
        clock.advance_ms(400);
        let info = handle.stop_and_join().expect("finalize");

        assert_eq!(info.codec, CodecKind::Flac);
        assert_eq!(info.sample_rate, sample_rate);
        assert_eq!(info.channels, channels);
        assert!(
            info.duration_ms.abs_diff(1000) <= 50,
            "duration_ms={} expected ~1000ms",
            info.duration_ms
        );
        assert!(shared.finished.load(Ordering::Acquire));

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a1_writer_fatal_error_finalizes_file_and_reports_once() {
        let path = temp_path("device-lost.flac");
        let sample_rate = 48_000u32;
        let channels = 1u16;
        let (mut prod, cons) = audio_ring(4096, channels);
        let file_writer =
            AudioFileWriter::create(&path, CodecKind::Flac, sample_rate, channels).expect("create");
        let clock = FakeClock::new();
        let shared = Arc::new(WriterSharedState::new());

        let handle = WriterHandle::spawn(
            cons,
            file_writer,
            sample_rate,
            channels,
            clock.clone(),
            Arc::clone(&shared),
        )
        .expect("spawn");

        prod.push_interleaved(&vec![1000i16; 4800]);
        clock.advance_ms(100);
        thread::sleep(Duration::from_millis(25));

        // Simulate device disappearing mid-recording.
        shared.signal_fatal(InternalError::new(
            InternalErrorKind::NoDevice,
            "capture device disconnected",
        ));
        let info = handle.stop_and_join().expect("file should still finalize");
        assert!(info.bytes > 42);
        assert!(info.duration_ms >= 90);

        let err = shared.take_fatal().expect("first take returns error");
        assert_eq!(err.kind, InternalErrorKind::NoDevice);
        assert!(shared.take_fatal().is_none(), "second take must be None");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn r2_periodic_flush_within_1s_then_every_5s_survives_unfinalized_open() {
        let path = temp_path("r2-periodic-flush.flac");
        let sample_rate = 48_000u32;
        let channels = 1u16;
        let (mut prod, cons) = audio_ring(96_000, channels);
        let file_writer =
            AudioFileWriter::create(&path, CodecKind::Flac, sample_rate, channels).expect("create");
        let clock = FakeClock::new();
        let shared = Arc::new(WriterSharedState::new());

        let handle = WriterHandle::spawn(
            cons,
            file_writer,
            sample_rate,
            channels,
            clock.clone(),
            Arc::clone(&shared),
        )
        .expect("spawn");

        // Helper to push `frames` of non-trivial tone so FLAC frames exceed minimal constant size.
        let make_tone = |frames: usize, offset: usize| -> Vec<i16> {
            (0..frames)
                .map(|i| {
                    let t = (i + offset) as f64 / f64::from(sample_rate);
                    ((2.0 * std::f64::consts::PI * 440.0 * t).sin() * 12_000.0).round() as i16
                })
                .collect()
        };

        // 1. Before 500ms (first flush delay): push 200ms (9600 frames = 2 full FLAC blocks) at t=200ms.
        clock.advance_ms(200);
        prod.push_interleaved(&make_tone(9_600, 0));
        thread::sleep(Duration::from_millis(30));
        assert_eq!(
            shared.flush_count.load(Ordering::Acquire),
            0,
            "should not flush before first flush delay (500ms)"
        );

        // 2. Advance to t=600ms (strictly within 1s) and push 400ms more -> first flush must fire!
        clock.advance_ms(400);
        prod.push_interleaved(&make_tone(19_200, 9_600));
        let deadline = std::time::Instant::now() + Duration::from_secs(2);
        while shared.flush_count.load(Ordering::Acquire) < 1 && std::time::Instant::now() < deadline
        {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            shared.flush_count.load(Ordering::Acquire),
            1,
            "first flush must happen within 1s of start"
        );

        // Verify file on disk while still recording (unfinalized!) is > 42B and opens in symphonia
        // with STREAMINFO untouched (duration_ms == None).
        let size_after_flush1 = std::fs::metadata(&path).expect("meta1").len();
        assert!(
            size_after_flush1 > 42,
            "file must contain flushed audio frames (>42B), got {size_after_flush1}B"
        );
        let (dec1, info1) = crate::player::open_decoder(&path)
            .expect("unfinalized flushed FLAC must open in symphonia");
        assert_eq!(
            info1.duration_ms, None,
            "R2: STREAMINFO must not be updated during periodic flush"
        );
        assert!(
            dec1.count() >= 4096,
            "flushed FLAC must yield decoded audio frames"
        );

        // 3. Advance to t=4600ms (4s after first flush, < 5s interval) -> still only 1 flush.
        clock.advance_ms(4_000);
        prod.push_interleaved(&make_tone(9_600, 28_800));
        thread::sleep(Duration::from_millis(40));
        assert_eq!(
            shared.flush_count.load(Ordering::Acquire),
            1,
            "must not flush again before 5s interval elapses"
        );

        // 4. Advance to t=5700ms (> 5s after first flush) -> second flush must fire and file grows!
        clock.advance_ms(1_100);
        prod.push_interleaved(&make_tone(9_600, 38_400));
        let deadline2 = std::time::Instant::now() + Duration::from_secs(2);
        while shared.flush_count.load(Ordering::Acquire) < 2
            && std::time::Instant::now() < deadline2
        {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            shared.flush_count.load(Ordering::Acquire),
            2,
            "second flush must fire after 5s interval"
        );
        let size_after_flush2 = std::fs::metadata(&path).expect("meta2").len();
        assert!(
            size_after_flush2 > size_after_flush1,
            "file size on disk must grow after 5s flush ({size_after_flush1} -> {size_after_flush2})"
        );

        // 5. Advance another 5s of pure silence (t=10_800ms) -> third flush fires on idle tick too!
        clock.advance_ms(5_100);
        let deadline3 = std::time::Instant::now() + Duration::from_secs(2);
        while shared.flush_count.load(Ordering::Acquire) < 3
            && std::time::Instant::now() < deadline3
        {
            thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            shared.flush_count.load(Ordering::Acquire),
            3,
            "third flush must fire after another 5s during idle silence"
        );
        let size_after_flush3 = std::fs::metadata(&path).expect("meta3").len();
        assert!(
            size_after_flush3 > size_after_flush2,
            "silent frames must also flush to disk ({size_after_flush2} -> {size_after_flush3})"
        );

        // Finalize cleanly and verify finalized file has exact STREAMINFO duration.
        let info = handle.stop_and_join().expect("finalize");
        assert!(info.duration_ms.abs_diff(10_800) <= 50);
        let (_dec_final, media_final) =
            crate::player::open_decoder(&path).expect("finalized flac opens");
        assert!(media_final.duration_ms.is_some());

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn au1_dual_writers_match_wall_clock_with_fake_clock() {
        let sys_path = temp_path("au1-dual-sys.flac");
        let mic_path = temp_path("au1-dual-mic.flac");

        // Different hardware sample rates (44.1 kHz loopback + 48 kHz microphone) sharing one clock.
        let sys_sr = 44_100u32;
        let mic_sr = 48_000u32;
        let (mut sys_prod, sys_cons) = audio_ring(44_100 * 2, 1);
        let (mut mic_prod, mic_cons) = audio_ring(48_000 * 2, 1);

        let sys_writer =
            AudioFileWriter::create(&sys_path, CodecKind::Flac, sys_sr, 1).expect("sys flac");
        let mic_writer =
            AudioFileWriter::create(&mic_path, CodecKind::Flac, mic_sr, 1).expect("mic flac");

        let clock = FakeClock::new();
        let sys_shared = Arc::new(WriterSharedState::new());
        let mic_shared = Arc::new(WriterSharedState::new());

        let sys_handle = WriterHandle::spawn(
            sys_cons,
            sys_writer,
            sys_sr,
            1,
            clock.clone(),
            Arc::clone(&sys_shared),
        )
        .expect("spawn sys");
        let mic_handle = WriterHandle::spawn(
            mic_cons,
            mic_writer,
            mic_sr,
            1,
            clock.clone(),
            Arc::clone(&mic_shared),
        )
        .expect("spawn mic");

        // Simulate 3 seconds: mic delivers steady 20ms packets; system loopback is silent for 2s
        // then delivers 1s of audio.
        let mic_pkt = vec![2000i16; 960]; // 20ms @ 48kHz
        let sys_pkt = vec![4000i16; 882]; // 20ms @ 44.1kHz
        for step in 1..=150u64 {
            clock.advance_ms(20);
            mic_prod.push_interleaved(&mic_pkt);
            if step > 100 {
                sys_prod.push_interleaved(&sys_pkt);
            }
            if step % 10 == 0 {
                thread::sleep(Duration::from_millis(5));
            }
        }
        thread::sleep(Duration::from_millis(30));

        let sys_info = sys_handle.stop_and_join().expect("stop sys");
        let mic_info = mic_handle.stop_and_join().expect("stop mic");

        assert!(
            sys_info.duration_ms.abs_diff(3_000) <= 200,
            "sys duration={}ms vs 3000ms",
            sys_info.duration_ms
        );
        assert!(
            mic_info.duration_ms.abs_diff(3_000) <= 200,
            "mic duration={}ms vs 3000ms",
            mic_info.duration_ms
        );
        assert!(
            sys_info.duration_ms.abs_diff(mic_info.duration_ms) <= 50,
            "dual track drift {}ms vs {}ms",
            sys_info.duration_ms,
            mic_info.duration_ms
        );

        let _ = std::fs::remove_file(&sys_path);
        let _ = std::fs::remove_file(&mic_path);
    }
}
