//! Wall-clock time alignment and silence-gap padding calculator (A-3).

use std::time::Instant;

/// Monotonic nanosecond clock abstraction for deterministic unit testing of A-3.
pub trait MonoClock: Send {
    /// Returns monotonic nanoseconds since an arbitrary fixed epoch.
    fn now_ns(&self) -> u64;
}

/// Real monotonic clock backed by [`Instant`].
#[derive(Debug, Clone)]
pub struct SystemMonoClock {
    origin: Instant,
}

impl SystemMonoClock {
    /// Creates a monotonic clock anchored at the current instant.
    #[must_use]
    pub fn new() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl Default for SystemMonoClock {
    fn default() -> Self {
        Self::new()
    }
}

impl MonoClock for SystemMonoClock {
    fn now_ns(&self) -> u64 {
        u64::try_from(self.origin.elapsed().as_nanos()).unwrap_or(u64::MAX)
    }
}

/// Tracks written PCM frames against wall-clock elapsed time so silence gaps in
/// WASAPI loopback streams are filled with zero samples (A-3).
#[derive(Debug, Clone)]
pub struct SilencePadder {
    sample_rate: u32,
    start_ns: u64,
    written_frames: u64,
    /// Minimum deficit (in frames) before inserting silence prior to a new audio packet.
    packet_gap_threshold_frames: u64,
    /// Minimum deficit (in frames) before streaming silence during an idle period.
    idle_pad_threshold_frames: u64,
    /// Safety headroom left unpadded during idle ticks so arriving audio packets do not overshoot.
    idle_headroom_frames: u64,
}

impl SilencePadder {
    /// Gap threshold before padding ahead of an incoming audio packet (60 ms).
    const PACKET_GAP_THRESHOLD_MS: u64 = 60;
    /// Idle deficit threshold before emitting silence frames while waiting (100 ms).
    const IDLE_PAD_THRESHOLD_MS: u64 = 100;
    /// Headroom kept below wall clock during idle padding (40 ms).
    const IDLE_HEADROOM_MS: u64 = 40;

    /// Creates a new padder anchored at `start_ns`.
    #[must_use]
    pub fn new(sample_rate: u32, start_ns: u64) -> Self {
        let rate = sample_rate.max(1);
        Self {
            sample_rate: rate,
            start_ns,
            written_frames: 0,
            packet_gap_threshold_frames: Self::ms_to_frames(rate, Self::PACKET_GAP_THRESHOLD_MS),
            idle_pad_threshold_frames: Self::ms_to_frames(rate, Self::IDLE_PAD_THRESHOLD_MS),
            idle_headroom_frames: Self::ms_to_frames(rate, Self::IDLE_HEADROOM_MS),
        }
    }

    #[inline]
    const fn ms_to_frames(sample_rate: u32, ms: u64) -> u64 {
        (sample_rate as u64 * ms) / 1000
    }

    /// Expected total PCM frames at monotonic timestamp `now_ns`.
    #[must_use]
    pub fn expected_frames(&self, now_ns: u64) -> u64 {
        let elapsed_ns = now_ns.saturating_sub(self.start_ns);
        ((u128::from(elapsed_ns) * u128::from(self.sample_rate)) / 1_000_000_000) as u64
    }

    /// Returns how many silence frames to insert before writing a newly arrived packet
    /// of `incoming_frames` frames at `now_ns`.
    #[must_use]
    pub fn silence_before_packet(&self, now_ns: u64, incoming_frames: u64) -> u64 {
        let target = self.expected_frames(now_ns);
        let projected = self.written_frames.saturating_add(incoming_frames);
        let deficit = target.saturating_sub(projected);
        if deficit >= self.packet_gap_threshold_frames {
            deficit
        } else {
            0
        }
    }

    /// Returns how many silence frames to emit during an idle poll tick when no audio arrived.
    #[must_use]
    pub fn silence_on_idle(&self, now_ns: u64) -> u64 {
        let target = self.expected_frames(now_ns);
        let deficit = target.saturating_sub(self.written_frames);
        if deficit >= self.idle_pad_threshold_frames {
            deficit.saturating_sub(self.idle_headroom_frames)
        } else {
            0
        }
    }

    /// Returns trailing silence frames needed at recording stop so file length matches wall clock.
    #[must_use]
    pub fn silence_on_finalize(&self, now_ns: u64) -> u64 {
        let target = self.expected_frames(now_ns);
        target.saturating_sub(self.written_frames)
    }

    /// Records that `frames` PCM frames (audio or silence) have been written to the encoder.
    pub fn record_written(&mut self, frames: u64) {
        self.written_frames = self.written_frames.saturating_add(frames);
    }

    /// Total PCM frames written so far.
    #[must_use]
    pub const fn written_frames(&self) -> u64 {
        self.written_frames
    }

    /// Recorded audio duration in milliseconds.
    #[must_use]
    pub const fn elapsed_ms(&self) -> u64 {
        (self.written_frames.saturating_mul(1000)) / (self.sample_rate as u64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a3_ten_minute_silence_matches_wall_clock_within_200ms() {
        let sample_rate = 48_000u32;
        let mut padder = SilencePadder::new(sample_rate, 0);
        let total_ms = 10 * 60 * 1000u64; // 10 minutes
        let step_ms = 25u64;

        let mut now_ms = 0u64;
        while now_ms < total_ms {
            now_ms += step_ms;
            let pad = padder.silence_on_idle(now_ms * 1_000_000);
            padder.record_written(pad);
        }
        let final_pad = padder.silence_on_finalize(total_ms * 1_000_000);
        padder.record_written(final_pad);

        let recorded_ms = padder.elapsed_ms();
        let diff = recorded_ms.abs_diff(total_ms);
        assert!(
            diff <= 200,
            "10min silence drift {diff}ms exceeded 200ms (recorded={recorded_ms}ms)"
        );
        assert!(diff <= 5, "expected near-exact alignment, got {diff}ms");
    }

    #[test]
    fn a3_ten_minute_mixed_bursts_and_silence_stays_within_200ms() {
        let sample_rate = 48_000u32;
        let mut padder = SilencePadder::new(sample_rate, 0);
        let total_ms = 10 * 60 * 1000u64; // 600,000 ms
        let mut now_ms = 0u64;

        // Alternate 15s of 10ms audio packets and 45s of total loopback silence.
        while now_ms < total_ms {
            let phase_ms = now_ms % 60_000;
            if phase_ms < 15_000 {
                // Active audio: 10ms packet = 480 frames.
                now_ms += 10;
                let incoming = 480u64;
                let pre_pad = padder.silence_before_packet(now_ms * 1_000_000, incoming);
                padder.record_written(pre_pad);
                padder.record_written(incoming);
            } else {
                // Silent loopback: idle ticks every 25ms, no callbacks.
                now_ms += 25;
                let pad = padder.silence_on_idle(now_ms * 1_000_000);
                padder.record_written(pad);
            }
        }
        let final_pad = padder.silence_on_finalize(now_ms * 1_000_000);
        padder.record_written(final_pad);

        let recorded_ms = padder.elapsed_ms();
        let diff = recorded_ms.abs_diff(now_ms);
        assert!(
            diff <= 200,
            "10min mixed drift {diff}ms exceeded 200ms (recorded={recorded_ms}ms, wall={now_ms}ms)"
        );
    }

    #[test]
    fn a3_continuous_audio_inserts_zero_spurious_silence() {
        let sample_rate = 48_000u32;
        let mut padder = SilencePadder::new(sample_rate, 0);
        let mut total_padded = 0u64;
        for step in 1..=1000u64 {
            // 10ms packets with +-5ms jitter.
            let jitter_ms = if step % 2 == 0 { 5 } else { 0 };
            let now_ns = (step * 10 + jitter_ms) * 1_000_000;
            let pre_pad = padder.silence_before_packet(now_ns, 480);
            total_padded += pre_pad;
            padder.record_written(pre_pad + 480);
        }
        assert_eq!(total_padded, 0);
    }
}
