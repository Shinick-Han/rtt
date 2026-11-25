//! Lock-free ~50ms windowed peak and RMS level metering (A-5).

use std::sync::atomic::{AtomicU64, Ordering};

/// Linear peak and RMS level in `0.0..=1.0`.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LevelSnapshot {
    /// Peak linear amplitude in `0.0..=1.0`.
    pub peak: f32,
    /// Root-mean-square linear amplitude in `0.0..=1.0`.
    pub rms: f32,
}

/// Atomic single-word holder for [`LevelSnapshot`], safe to poll from UI ticks without locks.
#[derive(Debug, Default)]
pub struct AtomicLevel {
    packed: AtomicU64,
}

impl AtomicLevel {
    /// Creates an atomic level initialized to silence (`0.0`, `0.0`).
    #[must_use]
    pub const fn new() -> Self {
        Self {
            packed: AtomicU64::new(0),
        }
    }

    /// Stores a new peak/RMS snapshot atomically.
    pub fn store(&self, level: LevelSnapshot) {
        let peak = if level.peak.is_finite() {
            level.peak.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let rms = if level.rms.is_finite() {
            level.rms.clamp(0.0, 1.0)
        } else {
            0.0
        };
        let bits = (u64::from(peak.to_bits()) << 32) | u64::from(rms.to_bits());
        self.packed.store(bits, Ordering::Relaxed);
    }

    /// Loads the latest peak/RMS snapshot without blocking.
    #[must_use]
    pub fn load(&self) -> LevelSnapshot {
        let bits = self.packed.load(Ordering::Relaxed);
        let peak = f32::from_bits((bits >> 32) as u32);
        let rms = f32::from_bits(bits as u32);
        LevelSnapshot { peak, rms }
    }

    /// Resets the stored level to silence.
    pub fn reset(&self) {
        self.packed.store(0, Ordering::Relaxed);
    }
}

/// Computes peak and RMS levels over ~50ms windows of signed 16-bit interleaved PCM.
#[derive(Debug)]
pub struct LevelMeter {
    window_samples: usize,
    sample_count: usize,
    peak: f32,
    sum_sq: f64,
}

impl LevelMeter {
    /// Window duration in milliseconds (A-5: ~50ms).
    pub const WINDOW_MS: u32 = 50;

    /// Creates a meter sized for a ~50ms window at `sample_rate` and `channels`.
    #[must_use]
    pub fn new(sample_rate: u32, channels: u16) -> Self {
        let frames = ((u64::from(sample_rate) * u64::from(Self::WINDOW_MS)) / 1000).max(1);
        let samples = frames.saturating_mul(u64::from(channels.max(1))) as usize;
        Self {
            window_samples: samples.max(1),
            sample_count: 0,
            peak: 0.0,
            sum_sq: 0.0,
        }
    }

    /// Returns the number of interleaved samples in one 50ms measurement window.
    #[must_use]
    pub const fn window_samples(&self) -> usize {
        self.window_samples
    }

    /// Feeds interleaved `i16` samples and updates `target` whenever a 50ms window completes.
    pub fn push_i16(&mut self, samples: &[i16], target: &AtomicLevel) {
        const SCALE: f32 = 32768.0;
        for &s in samples {
            let norm = (f32::from(s) / SCALE).abs().min(1.0);
            if norm > self.peak {
                self.peak = norm;
            }
            let d = f64::from(norm);
            self.sum_sq += d * d;
            self.sample_count += 1;

            if self.sample_count >= self.window_samples {
                let rms = (self.sum_sq / self.sample_count as f64)
                    .sqrt()
                    .clamp(0.0, 1.0) as f32;
                target.store(LevelSnapshot {
                    peak: self.peak.clamp(0.0, 1.0),
                    rms,
                });
                self.sample_count = 0;
                self.peak = 0.0;
                self.sum_sq = 0.0;
            }
        }
    }

    /// Feeds `sample_count` zero samples without allocating a slice.
    pub fn push_silence(&mut self, mut remaining: usize, target: &AtomicLevel) {
        while remaining > 0 {
            let needed = self.window_samples.saturating_sub(self.sample_count);
            if remaining >= needed {
                self.sample_count += needed;
                remaining -= needed;
                let rms = (self.sum_sq / self.sample_count as f64)
                    .sqrt()
                    .clamp(0.0, 1.0) as f32;
                target.store(LevelSnapshot {
                    peak: self.peak.clamp(0.0, 1.0),
                    rms,
                });
                self.sample_count = 0;
                self.peak = 0.0;
                self.sum_sq = 0.0;
            } else {
                self.sample_count += remaining;
                remaining = 0;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a5_level_meter_50ms_window_dc_and_silence() {
        let atomic = AtomicLevel::new();
        let mut meter = LevelMeter::new(48_000, 1);
        assert_eq!(meter.window_samples(), 2_400);

        // Half-scale DC signal: peak ≈ 0.5, rms ≈ 0.5.
        let half = vec![16_384i16; 2_400];
        meter.push_i16(&half, &atomic);
        let snap = atomic.load();
        assert!((snap.peak - 0.5).abs() < 0.01, "peak={}", snap.peak);
        assert!((snap.rms - 0.5).abs() < 0.01, "rms={}", snap.rms);

        // Subsequent 50ms of silence drops peak and rms back to 0.
        meter.push_silence(2_400, &atomic);
        let silent = atomic.load();
        assert_eq!(silent.peak, 0.0);
        assert_eq!(silent.rms, 0.0);
    }

    #[test]
    fn a5_level_meter_sine_wave_rms_matches_peak_over_sqrt2() {
        let atomic = AtomicLevel::new();
        let sample_rate = 48_000u32;
        let mut meter = LevelMeter::new(sample_rate, 1);
        let mut samples = Vec::with_capacity(2_400);
        for i in 0..2_400 {
            let t = i as f64 / f64::from(sample_rate);
            // 1000 Hz completes exactly 50 cycles in 50ms.
            let v = (2.0 * std::f64::consts::PI * 1000.0 * t).sin() * 0.8;
            samples.push((v * 32767.0).round() as i16);
        }
        meter.push_i16(&samples, &atomic);
        let snap = atomic.load();
        assert!((snap.peak - 0.8).abs() < 0.02, "peak={}", snap.peak);
        let expected_rms = 0.8 / 2.0f32.sqrt();
        assert!(
            (snap.rms - expected_rms).abs() < 0.02,
            "rms={} expected={}",
            snap.rms,
            expected_rms
        );
    }
}
