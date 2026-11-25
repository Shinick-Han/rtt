//! Fixed-size lock-free SPSC ring buffer with whole-frame drop accounting (A-4).

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use rtrb::{Consumer, Producer, RingBuffer};

/// Shared overflow accounting between audio callback producer and writer consumer.
#[derive(Debug, Default)]
struct OverflowState {
    /// Dropped PCM frames waiting to be replaced with silence by the writer thread.
    pending_dropped_frames: AtomicU64,
    /// Cumulative dropped PCM frames across the recording.
    total_dropped_frames: AtomicU64,
    /// Ensures overflow warning is logged at most once per recording (A-4).
    warned: AtomicBool,
}

/// Real-time safe producer side of the audio ring buffer.
pub struct AudioRingProducer {
    producer: Producer<i16>,
    channels: usize,
    overflow: Arc<OverflowState>,
}

/// Writer-thread consumer side of the audio ring buffer.
pub struct AudioRingConsumer {
    consumer: Consumer<i16>,
    channels: usize,
    overflow: Arc<OverflowState>,
}

/// Creates a fixed-capacity lock-free SPSC audio ring buffer sized in PCM frames.
#[must_use]
pub fn audio_ring(capacity_frames: usize, channels: u16) -> (AudioRingProducer, AudioRingConsumer) {
    let ch = usize::from(channels.max(1));
    let cap_frames = capacity_frames.max(256);
    let (producer, consumer) = RingBuffer::new(cap_frames.saturating_mul(ch));
    let overflow = Arc::new(OverflowState::default());
    (
        AudioRingProducer {
            producer,
            channels: ch,
            overflow: Arc::clone(&overflow),
        },
        AudioRingConsumer {
            consumer,
            channels: ch,
            overflow,
        },
    )
}

impl AudioRingProducer {
    /// Pushes interleaved PCM frames (`samples.len()` must be a multiple of `channels`).
    ///
    /// Never allocates or locks. Whole frames that cannot fit are counted as dropped
    /// so the consumer replaces them with silence to preserve timeline length (A-4).
    pub fn push_interleaved(&mut self, samples: &[i16]) {
        let total_frames = samples.len() / self.channels;
        if total_frames == 0 {
            return;
        }
        let aligned_len = total_frames * self.channels;
        let slots = self.producer.slots();
        let fit_frames = (slots / self.channels).min(total_frames);
        let fit_samples = fit_frames * self.channels;

        if fit_samples > 0 {
            let (pushed, _rem) = self.producer.push_partial_slice(&samples[..fit_samples]);
            debug_assert_eq!(pushed.len(), fit_samples);
        }

        let dropped = total_frames.saturating_sub(fit_frames);
        if dropped > 0 {
            let dropped_u64 = dropped as u64;
            self.overflow
                .pending_dropped_frames
                .fetch_add(dropped_u64, Ordering::Relaxed);
            self.overflow
                .total_dropped_frames
                .fetch_add(dropped_u64, Ordering::Relaxed);
        }
        let _ = aligned_len;
    }

    /// Pushes a single frame (`&frame[..channels]`) without allocating or locking.
    #[inline]
    pub fn push_one_frame(&mut self, frame: &[i16]) {
        if frame.len() < self.channels {
            return;
        }
        if self.producer.slots() >= self.channels {
            let (pushed, _rem) = self.producer.push_partial_slice(&frame[..self.channels]);
            debug_assert_eq!(pushed.len(), self.channels);
        } else {
            self.overflow
                .pending_dropped_frames
                .fetch_add(1, Ordering::Relaxed);
            self.overflow
                .total_dropped_frames
                .fetch_add(1, Ordering::Relaxed);
        }
    }

    /// Returns cumulative frames dropped due to overflow so far.
    #[must_use]
    pub fn total_dropped_frames(&self) -> u64 {
        self.overflow.total_dropped_frames.load(Ordering::Relaxed)
    }
}

impl AudioRingConsumer {
    /// Pops up to `out.len() / channels` whole PCM frames into `out`.
    /// Returns the number of samples written (always a multiple of `channels`).
    pub fn pop_interleaved(&mut self, out: &mut [i16]) -> usize {
        let max_frames = out.len() / self.channels;
        if max_frames == 0 {
            return 0;
        }
        let avail_frames = self.consumer.slots() / self.channels;
        let take_frames = avail_frames.min(max_frames);
        let take_samples = take_frames * self.channels;
        if take_samples == 0 {
            return 0;
        }
        let (popped, _rem) = self.consumer.pop_partial_slice(&mut out[..take_samples]);
        popped.len()
    }

    /// Returns the number of complete PCM frames currently queued in the ring buffer.
    #[must_use]
    pub fn available_frames(&self) -> usize {
        self.consumer.slots() / self.channels
    }

    /// Takes pending dropped frames since the last call and logs a warning once (A-4).
    pub fn take_dropped_frames(&self) -> u64 {
        let dropped = self
            .overflow
            .pending_dropped_frames
            .swap(0, Ordering::AcqRel);
        if dropped > 0 && !self.overflow.warned.swap(true, Ordering::AcqRel) {
            log::warn!(
                "rtt-audio ring buffer overflow: dropped {dropped} frames (padding with silence to preserve duration)"
            );
        }
        dropped
    }

    /// Returns cumulative frames dropped across the recording.
    #[must_use]
    pub fn total_dropped_frames(&self) -> u64 {
        self.overflow.total_dropped_frames.load(Ordering::Relaxed)
    }

    /// Returns whether the producer half has been dropped.
    #[must_use]
    pub fn is_abandoned(&self) -> bool {
        self.consumer.is_abandoned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a4_ring_overflow_preserves_frame_alignment_and_counts_dropped() {
        let (mut prod, mut cons) = audio_ring(256, 2);
        // Push 300 stereo frames (600 samples) into a 256-frame ring.
        let mut input = Vec::with_capacity(600);
        for i in 0..300i16 {
            input.push(i);
            input.push(-i);
        }
        prod.push_interleaved(&input);

        assert_eq!(prod.total_dropped_frames(), 44);
        assert_eq!(cons.take_dropped_frames(), 44);
        assert_eq!(cons.take_dropped_frames(), 0);

        let mut out = vec![0i16; 600];
        let popped = cons.pop_interleaved(&mut out);
        assert_eq!(popped, 512);
        assert_eq!(out[0], 0);
        assert_eq!(out[1], 0);
        assert_eq!(out[510], 255);
        assert_eq!(out[511], -255);
    }
}
