//! Voice-activity metering internals: 20ms mono RMS (dBFS), 10s 10th-percentile
//! noise floor, voiced classification, wall-clock silence fill, and fixed 120s
//! binary-searched timeline ring (`docs/mic-plan.md` 4.2 AU-2).

use std::collections::VecDeque;

use rtt_core::Timestamp;

/// Duration of one analysis frame in milliseconds (AU-2: 20ms).
pub const FRAME_MS: i64 = 20;

/// Floor clamp for digital silence in dBFS (AU-2: -90 dBFS).
pub const MIN_DB: f32 = -90.0;

/// Number of 20ms frames retained for noise-floor estimation (10 seconds = 500 frames).
pub const FLOOR_WINDOW_FRAMES: usize = 500;

/// Fixed timeline capacity per capture source (120 seconds = 6,000 frames).
pub const TIMELINE_CAPACITY: usize = 6_000;

/// Gap threshold before inserting silence frames ahead of a newly arrived audio packet (ms).
const PACKET_GAP_THRESHOLD_MS: i64 = 60;

/// Idle deficit threshold before emitting silence frames when loopback is quiet (ms).
const IDLE_PAD_THRESHOLD_MS: i64 = 60;

/// Headroom left below wall clock during idle silence padding so incoming packets fit cleanly (ms).
const IDLE_HEADROOM_MS: i64 = 40;

/// Tuning parameters used by the voice-activity detector (mirrors `SpeakerParams` fields).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActivityConfig {
    /// Minimum margin above the estimated noise floor (dB) to judge a frame voiced.
    pub floor_margin_db: f32,
    /// Absolute RMS threshold (dBFS) that a voiced frame must also meet.
    pub abs_floor_db: f32,
}

impl Default for ActivityConfig {
    fn default() -> Self {
        Self {
            floor_margin_db: 12.0,
            abs_floor_db: -50.0,
        }
    }
}

/// One analyzed 20ms frame covering the half-open interval `[at - 20ms, at)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ActivityFrame {
    /// End timestamp of this 20ms frame (UTC milliseconds).
    pub at: Timestamp,
    /// Mono RMS level in dBFS, clamped to `[MIN_DB, 0.0]`.
    pub rms_db: f32,
    /// Estimated 10th-percentile noise floor in dBFS used for this frame.
    pub floor_db: f32,
    /// Whether this frame met both the margin and absolute thresholds.
    pub voiced: bool,
}

/// Aggregated voice-activity totals over a queried half-open window `[from, to)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ActivityWindow {
    /// Milliseconds within `[from, to)` judged as voiced.
    pub voiced_ms: u64,
    /// Milliseconds within `[from, to)` covered while metering was active.
    pub covered_ms: u64,
}

/// Computes mono RMS in dBFS for a slice of signed 16-bit PCM samples,
/// clamping digital silence and sub-floor values to [`MIN_DB`] (`-90.0`).
#[must_use]
pub fn mono_rms_dbfs(samples: &[i16]) -> f32 {
    if samples.is_empty() {
        return MIN_DB;
    }
    const SCALE: f64 = 32768.0;
    let mut sum_sq = 0.0f64;
    for &s in samples {
        let norm = f64::from(s) / SCALE;
        sum_sq += norm * norm;
    }
    let rms = (sum_sq / samples.len() as f64).sqrt();
    if rms <= 0.0 || !rms.is_finite() {
        return MIN_DB;
    }
    let db = (20.0 * rms.log10()) as f32;
    if !db.is_finite() {
        MIN_DB
    } else {
        db.clamp(MIN_DB, 0.0)
    }
}

/// Judges whether a frame with `rms_db` and `floor_db` is voiced under `cfg` (AU-2).
#[inline]
#[must_use]
pub fn is_voiced(rms_db: f32, floor_db: f32, cfg: ActivityConfig) -> bool {
    let threshold = (floor_db + cfg.floor_margin_db).max(cfg.abs_floor_db);
    rms_db >= threshold
}

/// Fixed-memory 10-second sliding noise-floor estimator using the 10th percentile (AU-2).
#[derive(Debug, Clone)]
pub struct NoiseFloorTracker {
    ring: Box<[f32; FLOOR_WINDOW_FRAMES]>,
    scratch: Box<[f32; FLOOR_WINDOW_FRAMES]>,
    len: usize,
    write_idx: usize,
}

impl NoiseFloorTracker {
    /// Creates an empty noise-floor tracker (defaults to [`MIN_DB`] until populated).
    #[must_use]
    pub fn new() -> Self {
        Self {
            ring: Box::new([MIN_DB; FLOOR_WINDOW_FRAMES]),
            scratch: Box::new([MIN_DB; FLOOR_WINDOW_FRAMES]),
            len: 0,
            write_idx: 0,
        }
    }

    /// Returns the current 10th-percentile noise floor in dBFS.
    ///
    /// Returns [`MIN_DB`] when no frames have been observed yet.
    #[must_use]
    pub fn current_floor_db(&mut self) -> f32 {
        if self.len == 0 {
            return MIN_DB;
        }
        let n = self.len;
        let slice = &mut self.scratch[..n];
        slice.copy_from_slice(&self.ring[..n]);
        // Nearest-rank 10th percentile index: 0 for n=1..10, 49 for n=500.
        let idx = (n.saturating_sub(1)) / 10;
        let (_, nth, _) = slice.select_nth_unstable_by(idx, f32::total_cmp);
        *nth
    }

    /// Pushes one frame's `rms_db` into the 10-second ring buffer.
    pub fn push(&mut self, rms_db: f32) {
        let clamped = if rms_db.is_finite() {
            rms_db.clamp(MIN_DB, 0.0)
        } else {
            MIN_DB
        };
        self.ring[self.write_idx] = clamped;
        self.write_idx = (self.write_idx + 1) % FLOOR_WINDOW_FRAMES;
        if self.len < FLOOR_WINDOW_FRAMES {
            self.len += 1;
        }
    }

    /// Clears all accumulated history (called when restarting after a stop).
    pub fn reset(&mut self) {
        self.len = 0;
        self.write_idx = 0;
    }

    /// Returns the number of frames currently held in the window (`0..=500`).
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if no frames have been pushed yet.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl Default for NoiseFloorTracker {
    fn default() -> Self {
        Self::new()
    }
}

/// Fixed-capacity 120-second timeline ring supporting O(log N) binary-search window queries (AU-2).
#[derive(Debug, Clone)]
pub struct ActivityTimeline {
    frames: VecDeque<ActivityFrame>,
    capacity: usize,
}

impl ActivityTimeline {
    /// Creates a pre-allocated timeline ring holding up to [`TIMELINE_CAPACITY`] frames (120s).
    #[must_use]
    pub fn new() -> Self {
        Self::with_capacity(TIMELINE_CAPACITY)
    }

    /// Creates a pre-allocated timeline ring with a custom frame capacity (at least 1).
    #[must_use]
    pub fn with_capacity(capacity: usize) -> Self {
        let cap = capacity.max(1);
        Self {
            frames: VecDeque::with_capacity(cap),
            capacity: cap,
        }
    }

    /// Appends a frame in monotonic `at` order, evicting the oldest frame if at capacity.
    pub fn push(&mut self, frame: ActivityFrame) {
        if self.frames.len() >= self.capacity {
            let _ = self.frames.pop_front();
        }
        self.frames.push_back(frame);
    }

    /// Returns the number of frames currently stored.
    #[must_use]
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    /// Returns `true` if no frames are stored.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Returns the maximum capacity in frames.
    #[must_use]
    pub const fn capacity(&self) -> usize {
        self.capacity
    }

    /// Queries voiced and covered duration in the half-open window `[from, to)` via binary search.
    ///
    /// Each stored frame represents `[frame.at - 20ms, frame.at)`. Partial edge overlaps
    /// are clipped cleanly so `voiced_ms <= covered_ms <= (to - from)`.
    #[must_use]
    pub fn query(&self, from: Timestamp, to: Timestamp) -> ActivityWindow {
        let from_ms = from.as_millis();
        let to_ms = to.as_millis();
        if to_ms <= from_ms || self.frames.is_empty() {
            return ActivityWindow::default();
        }

        // First frame whose end timestamp `at` is strictly greater than `from`.
        let start_idx = self.frames.partition_point(|f| f.at.as_millis() <= from_ms);
        let mut voiced_ms = 0u64;
        let mut covered_ms = 0u64;

        for idx in start_idx..self.frames.len() {
            let Some(frame) = self.frames.get(idx) else {
                break;
            };
            let frame_end = frame.at.as_millis();
            let frame_start = frame_end.saturating_sub(FRAME_MS);
            if frame_start >= to_ms {
                break;
            }
            let overlap_start = frame_start.max(from_ms);
            let overlap_end = frame_end.min(to_ms);
            if overlap_end > overlap_start {
                let overlap = (overlap_end - overlap_start) as u64;
                covered_ms = covered_ms.saturating_add(overlap);
                if frame.voiced {
                    voiced_ms = voiced_ms.saturating_add(overlap);
                }
            }
        }

        ActivityWindow {
            voiced_ms,
            covered_ms,
        }
    }
}

impl Default for ActivityTimeline {
    fn default() -> Self {
        Self::new()
    }
}

/// Per-source stateful 20ms frame framer with wall-clock silence filling and noise-floor tracking.
#[derive(Debug)]
pub struct SourceMeterCore {
    config: ActivityConfig,
    sample_rate: u32,
    /// Exact integer + fractional accumulator so non-multiple-of-50 sample rates never drift.
    samples_per_frame_base: usize,
    samples_per_frame_rem: u32,
    rem_acc: u32,
    pending_mono: Vec<i16>,
    cursor_ms: i64,
    floor: NoiseFloorTracker,
    active: bool,
}

impl SourceMeterCore {
    /// Creates an idle per-source metering core.
    #[must_use]
    pub fn new(config: ActivityConfig) -> Self {
        Self {
            config,
            sample_rate: 48_000,
            samples_per_frame_base: 960,
            samples_per_frame_rem: 0,
            rem_acc: 0,
            pending_mono: Vec::with_capacity(2048),
            cursor_ms: 0,
            floor: NoiseFloorTracker::new(),
            active: false,
        }
    }

    /// Anchors the timeline cursor to `start_at` and configures the sample rate.
    pub fn start(&mut self, start_at: Timestamp, sample_rate: u32) {
        let rate = sample_rate.max(50);
        self.sample_rate = rate;
        // 20ms = 1/50 second: exact frame size = rate / 50 with remainder rate % 50.
        self.samples_per_frame_base = (rate / 50) as usize;
        self.samples_per_frame_rem = rate % 50;
        self.rem_acc = 0;
        self.pending_mono.clear();
        self.cursor_ms = start_at.as_millis();
        self.floor.reset();
        self.active = true;
    }

    /// Marks this source inactive (gaps while inactive do not accumulate `covered_ms`).
    pub fn stop(&mut self) {
        self.active = false;
        self.pending_mono.clear();
    }

    /// Returns whether this source is currently active.
    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.active
    }

    /// Returns the current frame timeline cursor (UTC ms).
    #[must_use]
    pub const fn cursor_ms(&self) -> i64 {
        self.cursor_ms
    }

    /// Ingests newly arrived mono `i16` samples at wall-clock `now`, padding any preceding
    /// silence gap and emitting completed 20ms frames into `timeline` and `on_frame`.
    pub fn ingest_samples(
        &mut self,
        mono_samples: &[i16],
        now: Timestamp,
        timeline: &mut ActivityTimeline,
        mut on_frame: impl FnMut(ActivityFrame),
    ) {
        self.ingest_frames(mono_samples, now, timeline, |frame, _| on_frame(frame));
    }

    /// Same as [`Self::ingest_samples`], also passing each frame's mono source samples
    /// (`None` for silence padding).
    pub fn ingest_frames(
        &mut self,
        mono_samples: &[i16],
        now: Timestamp,
        timeline: &mut ActivityTimeline,
        mut on_frame: impl FnMut(ActivityFrame, Option<&[i16]>),
    ) {
        if !self.active || mono_samples.is_empty() {
            return;
        }

        // Estimate how many ms of audio will be queued once `mono_samples` are appended.
        let total_pending = self.pending_mono.len().saturating_add(mono_samples.len());
        let incoming_ms = ((total_pending as i128 * 1000) / i128::from(self.sample_rate)) as i64;
        let now_ms = now.as_millis();
        let projected_end = self.cursor_ms.saturating_add(incoming_ms);
        let gap_ms = now_ms.saturating_sub(projected_end);

        if gap_ms >= PACKET_GAP_THRESHOLD_MS {
            let silent_frames = gap_ms / FRAME_MS;
            for _ in 0..silent_frames {
                let frame = self.emit_frame(MIN_DB);
                timeline.push(frame);
                on_frame(frame, None);
            }
        }

        self.pending_mono.extend_from_slice(mono_samples);

        let mut consumed = 0usize;
        loop {
            let need = self.next_frame_sample_count_peek();
            if self.pending_mono.len().saturating_sub(consumed) < need {
                break;
            }
            let frame_len = self.consume_next_frame_sample_count();
            let range = consumed..consumed + frame_len;
            let rms_db = mono_rms_dbfs(&self.pending_mono[range.clone()]);
            consumed += frame_len;
            let frame = self.emit_frame(rms_db);
            timeline.push(frame);
            on_frame(frame, Some(&self.pending_mono[range]));
        }

        if consumed > 0 {
            self.pending_mono.drain(..consumed);
        }
    }

    /// Zero-pads and emits any remaining `< 20ms` trailing samples on clean utterance stop so
    /// the final syllable is never discarded (`docs/dictate-plan.md` 2.3 P10).
    pub fn flush_tail(
        &mut self,
        timeline: &mut ActivityTimeline,
        mut on_frame: impl FnMut(ActivityFrame, Option<&[i16]>),
    ) {
        if !self.active || self.pending_mono.is_empty() {
            return;
        }
        let frame_len = self.consume_next_frame_sample_count();
        if self.pending_mono.len() < frame_len {
            self.pending_mono.resize(frame_len, 0);
        }
        let rms_db = mono_rms_dbfs(&self.pending_mono[..frame_len]);
        let frame = self.emit_frame(rms_db);
        timeline.push(frame);
        on_frame(frame, Some(&self.pending_mono[..frame_len]));
        self.pending_mono.clear();
    }

    /// Emits silent 20ms frames during idle periods (e.g., quiet WASAPI loopback)
    /// so `|cursor_ms - now_ms| <= 100ms` (AU-2).
    pub fn tick_idle(
        &mut self,
        now: Timestamp,
        timeline: &mut ActivityTimeline,
        mut on_frame: impl FnMut(ActivityFrame),
    ) {
        if !self.active {
            return;
        }
        let now_ms = now.as_millis();
        let deficit_ms = now_ms.saturating_sub(self.cursor_ms);
        if deficit_ms >= IDLE_PAD_THRESHOLD_MS {
            let pad_ms = deficit_ms.saturating_sub(IDLE_HEADROOM_MS);
            let silent_frames = pad_ms / FRAME_MS;
            for _ in 0..silent_frames {
                let frame = self.emit_frame(MIN_DB);
                timeline.push(frame);
                on_frame(frame);
            }
        }
    }

    #[inline]
    fn next_frame_sample_count_peek(&self) -> usize {
        if self.rem_acc + self.samples_per_frame_rem >= 50 {
            self.samples_per_frame_base + 1
        } else {
            self.samples_per_frame_base
        }
    }

    #[inline]
    fn consume_next_frame_sample_count(&mut self) -> usize {
        self.rem_acc += self.samples_per_frame_rem;
        if self.rem_acc >= 50 {
            self.rem_acc -= 50;
            self.samples_per_frame_base + 1
        } else {
            self.samples_per_frame_base
        }
    }

    fn emit_frame(&mut self, rms_db: f32) -> ActivityFrame {
        self.cursor_ms = self.cursor_ms.saturating_add(FRAME_MS);
        let floor_db = self.floor.current_floor_db();
        let voiced = is_voiced(rms_db, floor_db, self.config);
        self.floor.push(rms_db);
        ActivityFrame {
            at: Timestamp::from_millis(self.cursor_ms),
            rms_db,
            floor_db,
            voiced,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db_to_dc_i16(db: f32) -> i16 {
        let lin = 10.0f64.powf(f64::from(db) / 20.0);
        (lin * 32768.0).round().clamp(0.0, 32767.0) as i16
    }

    #[test]
    fn au2_noise_floor_10th_percentile_and_silence_clamp() {
        assert_eq!(mono_rms_dbfs(&[]), MIN_DB);
        assert_eq!(mono_rms_dbfs(&[0i16; 960]), MIN_DB);

        // Full-scale DC (~0 dBFS) and -20 dBFS check.
        let full = mono_rms_dbfs(&[i16::MAX; 960]);
        assert!(full > -0.1 && full <= 0.0, "full={full}");
        let neg20 = mono_rms_dbfs(&[db_to_dc_i16(-20.0); 960]);
        assert!((neg20 - (-20.0)).abs() < 0.2, "neg20={neg20}");

        let mut tracker = NoiseFloorTracker::new();
        assert_eq!(tracker.current_floor_db(), MIN_DB);

        // Push 500 frames: 50 frames at -70 dB, 450 frames at -40 dB.
        // 10th percentile index = 49 -> 50th smallest is -70.0 dB.
        for _ in 0..50 {
            tracker.push(-70.0);
        }
        for _ in 0..450 {
            tracker.push(-40.0);
        }
        assert_eq!(tracker.len(), FLOOR_WINDOW_FRAMES);
        assert_eq!(tracker.current_floor_db(), -70.0);

        // Push 1 more frame at -40 dB -> evicts one -70 dB frame, leaving 49 at -70 dB.
        // Now index 49 is -40.0 dB!
        tracker.push(-40.0);
        assert_eq!(tracker.current_floor_db(), -40.0);
    }

    #[test]
    fn au2_voiced_threshold_boundary_margin_and_abs_floor() {
        let cfg = ActivityConfig {
            floor_margin_db: 12.0,
            abs_floor_db: -50.0,
        };

        // Low floor (-80 dB): max(-80 + 12, -50) = -50.0 dB (abs_floor dominates).
        assert!(!is_voiced(-50.1, -80.0, cfg));
        assert!(is_voiced(-50.0, -80.0, cfg));

        // High floor (-55 dB): max(-55 + 12, -50) = -43.0 dB (floor + margin dominates).
        assert!(!is_voiced(-43.1, -55.0, cfg));
        assert!(is_voiced(-43.0, -55.0, cfg));
    }

    #[test]
    fn au2_silence_padding_tracks_wall_clock_within_100ms() {
        let mut core = SourceMeterCore::new(ActivityConfig::default());
        let mut timeline = ActivityTimeline::new();
        let start = Timestamp::from_millis(1_000_000);
        core.start(start, 48_000);

        // 1. 30 seconds of total loopback silence (idle ticks every 20ms, no audio packets).
        let mut now_ms = start.as_millis();
        for _ in 0..1_500 {
            now_ms += 20;
            core.tick_idle(Timestamp::from_millis(now_ms), &mut timeline, |_| {});
            let drift = now_ms.abs_diff(core.cursor_ms());
            assert!(
                drift <= 100,
                "idle drift {drift}ms exceeded 100ms at t={now_ms}"
            );
        }

        // 2. Burst of 1 second of voiced speech (-20 dBFS), then 5 seconds silence.
        let speech = vec![db_to_dc_i16(-20.0); 960]; // 20ms at 48kHz
        for _ in 0..50 {
            now_ms += 20;
            core.ingest_samples(
                &speech,
                Timestamp::from_millis(now_ms),
                &mut timeline,
                |_| {},
            );
            let drift = now_ms.abs_diff(core.cursor_ms());
            assert!(
                drift <= 100,
                "active drift {drift}ms exceeded 100ms at t={now_ms}"
            );
        }

        // Speech window [start+30s, start+31s) must report ~1000ms voiced.
        let win = timeline.query(
            Timestamp::from_millis(start.as_millis() + 30_000),
            Timestamp::from_millis(start.as_millis() + 31_000),
        );
        assert!(
            win.covered_ms >= 940 && win.covered_ms <= 1000,
            "covered_ms={}",
            win.covered_ms
        );
        assert!(
            win.voiced_ms >= 900,
            "voiced_ms={} expected >= 900",
            win.voiced_ms
        );
    }

    #[test]
    fn au2_timeline_half_open_window_boundaries_and_binary_search() {
        let mut tl = ActivityTimeline::new();
        // Push 5 frames covering [1000, 1100):
        // [1000,1020) voiced, [1020,1040) unvoiced, [1040,1060) voiced,
        // [1060,1080) unvoiced, [1080,1100) voiced
        for (i, voiced) in [true, false, true, false, true].into_iter().enumerate() {
            tl.push(ActivityFrame {
                at: Timestamp::from_millis(1020 + (i as i64) * 20),
                rms_db: if voiced { -20.0 } else { MIN_DB },
                floor_db: MIN_DB,
                voiced,
            });
        }

        // Exact half-open boundary: [1000, 1020) includes frame 0 ONLY.
        let w = tl.query(Timestamp::from_millis(1000), Timestamp::from_millis(1020));
        assert_eq!(
            w,
            ActivityWindow {
                voiced_ms: 20,
                covered_ms: 20
            }
        );

        // Empty or inverted range returns 0.
        assert_eq!(
            tl.query(Timestamp::from_millis(1020), Timestamp::from_millis(1020)),
            ActivityWindow::default()
        );
        assert_eq!(
            tl.query(Timestamp::from_millis(1060), Timestamp::from_millis(1020)),
            ActivityWindow::default()
        );

        // Sub-frame partial overlap [1010, 1050):
        // [1010,1020)=10ms voiced, [1020,1040)=20ms unvoiced, [1040,1050)=10ms voiced -> 20/40.
        let partial = tl.query(Timestamp::from_millis(1010), Timestamp::from_millis(1050));
        assert_eq!(
            partial,
            ActivityWindow {
                voiced_ms: 20,
                covered_ms: 40
            }
        );

        // Window starting exactly at last frame end [1100, 1200) -> 0/0.
        assert_eq!(
            tl.query(Timestamp::from_millis(1100), Timestamp::from_millis(1200)),
            ActivityWindow::default()
        );
    }

    #[test]
    fn au2_timeline_evicts_beyond_120s_capacity_fixed_size() {
        let mut tl = ActivityTimeline::new();
        assert_eq!(tl.capacity(), TIMELINE_CAPACITY);

        // Push 130 seconds (6,500 frames) starting from t=0 -> first 10s (500 frames) evicted.
        for i in 1..=6_500i64 {
            tl.push(ActivityFrame {
                at: Timestamp::from_millis(i * FRAME_MS),
                rms_db: -25.0,
                floor_db: MIN_DB,
                voiced: true,
            });
        }
        assert_eq!(tl.len(), TIMELINE_CAPACITY);

        // Evicted region [0, 10_000) has 0 covered_ms.
        let old = tl.query(Timestamp::from_millis(0), Timestamp::from_millis(10_000));
        assert_eq!(old.covered_ms, 0);

        // Retained region [10_000, 130_000) has exact 120_000 covered_ms & voiced_ms.
        let kept = tl.query(
            Timestamp::from_millis(10_000),
            Timestamp::from_millis(130_000),
        );
        assert_eq!(
            kept,
            ActivityWindow {
                voiced_ms: 120_000,
                covered_ms: 120_000
            }
        );
    }

    #[test]
    fn au2_timeline_covered_ms_excludes_stopped_gaps() {
        let mut core = SourceMeterCore::new(ActivityConfig::default());
        let mut tl = ActivityTimeline::new();
        let silence = vec![0i16; 960];
        let speech = vec![db_to_dc_i16(-20.0); 960];

        // Run from t=1000 to t=1400 (200ms silence + 200ms speech = 400ms covered, 200ms voiced).
        core.start(Timestamp::from_millis(1000), 48_000);
        for i in 1..=10i64 {
            core.ingest_samples(
                &silence,
                Timestamp::from_millis(1000 + i * 20),
                &mut tl,
                |_| {},
            );
        }
        for i in 11..=20i64 {
            core.ingest_samples(
                &speech,
                Timestamp::from_millis(1000 + i * 20),
                &mut tl,
                |_| {},
            );
        }
        core.stop();

        // Stopped gap [1400, 1800): idle ticks do nothing.
        core.tick_idle(Timestamp::from_millis(1700), &mut tl, |_| {});

        // Restart at t=1800 to t=2200 (200ms silence + 200ms speech = 400ms covered, 200ms voiced).
        core.start(Timestamp::from_millis(1800), 48_000);
        for i in 1..=10i64 {
            core.ingest_samples(
                &silence,
                Timestamp::from_millis(1800 + i * 20),
                &mut tl,
                |_| {},
            );
        }
        for i in 11..=20i64 {
            core.ingest_samples(
                &speech,
                Timestamp::from_millis(1800 + i * 20),
                &mut tl,
                |_| {},
            );
        }

        // Query across [1000, 2200) (1200ms total): 800ms covered (400ms stopped gap excluded),
        // 400ms voiced.
        let win = tl.query(Timestamp::from_millis(1000), Timestamp::from_millis(2200));
        assert_eq!(win.covered_ms, 800);
        assert_eq!(win.voiced_ms, 400);
    }
}
