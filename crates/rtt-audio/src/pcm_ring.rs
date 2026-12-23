//! Fixed 30-second 16 kHz mono PCM ring of one capture source, one 20ms chunk per
//! activity frame, read back as voiced-trimmed audio for speaker embedding
//! (`docs/m3-diarization-plan.md` Wave 2, `W2-m3-audio`).

use std::collections::VecDeque;

use rtt_core::Timestamp;

use crate::activity::{ActivityFrame, FRAME_MS};

/// Samples in one 20ms chunk at 16 kHz.
pub const PCM_CHUNK_SAMPLES: usize = 320;

/// Ring capacity in 20ms chunks (30 seconds).
pub const PCM_RING_CAPACITY_CHUNKS: usize = 1_500;

/// Minimum voiced audio for a non-empty extraction (M3-P: shorter clips cluster poorly).
pub const MIN_VOICED_MS: u64 = 800;

/// Unvoiced chunks kept on each side of the voiced span (40ms).
const EDGE_PAD_CHUNKS: usize = 2;

const CHUNK_MS: u64 = FRAME_MS as u64;

/// One 20ms chunk of 16 kHz mono audio aligned with the activity frame of the same interval.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PcmChunk {
    /// Start of the chunk (the frame covers `[start, start + 20ms)`).
    pub start: Timestamp,
    /// 16 kHz mono samples in `[-1.0, 1.0]`.
    pub samples: [f32; PCM_CHUNK_SAMPLES],
    /// Voiced flag of the matching activity frame.
    pub voiced: bool,
}

impl PcmChunk {
    /// Builds the chunk for `frame`: `pcm` is the frame's mono source audio, or `None` for
    /// wall-clock silence padding.
    #[must_use]
    pub fn from_frame(frame: ActivityFrame, pcm: Option<&[i16]>) -> Self {
        Self {
            start: frame.at.add_ms(-FRAME_MS),
            samples: pcm.map_or([0.0; PCM_CHUNK_SAMPLES], downsample_frame),
            voiced: frame.voiced,
        }
    }
}

/// Linearly resamples one 20ms mono frame at any device rate to 320 samples at 16 kHz.
///
/// Sample `i` reads source position `i * len / 320`, so consecutive frames join without drift.
/// `frame` must not be empty.
#[must_use]
pub fn downsample_frame(frame: &[i16]) -> [f32; PCM_CHUNK_SAMPLES] {
    let last = frame.len() - 1;
    let mut out = [0.0f32; PCM_CHUNK_SAMPLES];
    for (i, o) in out.iter_mut().enumerate() {
        let pos = i * frame.len();
        let idx = pos / PCM_CHUNK_SAMPLES;
        let frac = (pos % PCM_CHUNK_SAMPLES) as f32 / PCM_CHUNK_SAMPLES as f32;
        let a = f32::from(frame[idx]);
        let b = f32::from(frame[(idx + 1).min(last)]);
        *o = (a + (b - a) * frac) / 32768.0;
    }
    out
}

/// Fixed 30-second ring of [`PcmChunk`]s in time order (about 1.9 MB).
#[derive(Debug)]
pub struct SystemPcmRing {
    chunks: VecDeque<PcmChunk>,
}

impl SystemPcmRing {
    /// Creates an empty ring with its full capacity allocated.
    #[must_use]
    pub fn new() -> Self {
        Self {
            chunks: VecDeque::with_capacity(PCM_RING_CAPACITY_CHUNKS),
        }
    }

    /// Appends `chunk`, evicting the oldest one when full.
    pub fn push(&mut self, chunk: PcmChunk) {
        if self.chunks.len() >= PCM_RING_CAPACITY_CHUNKS {
            let _ = self.chunks.pop_front();
        }
        self.chunks.push_back(chunk);
    }

    /// Discards all buffered audio, keeping the allocation.
    pub fn clear(&mut self) {
        self.chunks.clear();
    }

    /// Audio of chunks starting in `[from, to)`, with unvoiced edges trimmed to 40ms,
    /// empty under [`MIN_VOICED_MS`] of voiced audio, and cut to the centered `max_ms`.
    #[must_use]
    pub fn extract_voiced(&self, from: Timestamp, to: Timestamp, max_ms: u64) -> Vec<f32> {
        let lo = self.chunks.partition_point(|c| c.start < from);
        let hi = self.chunks.partition_point(|c| c.start < to);
        let Some(first) = (lo..hi).find(|&i| self.chunks[i].voiced) else {
            return Vec::new();
        };
        let last = (lo..hi).rfind(|&i| self.chunks[i].voiced).unwrap_or(first);
        let voiced = (first..=last).filter(|&i| self.chunks[i].voiced).count() as u64;
        if voiced * CHUNK_MS < MIN_VOICED_MS {
            return Vec::new();
        }

        let mut start = first.saturating_sub(EDGE_PAD_CHUNKS).max(lo);
        let mut end = (last + 1 + EDGE_PAD_CHUNKS).min(hi);
        let keep = usize::try_from(max_ms / CHUNK_MS).unwrap_or(usize::MAX);
        if end - start > keep {
            start += (end - start - keep) / 2;
            end = start + keep;
        }

        let mut out = Vec::with_capacity((end - start) * PCM_CHUNK_SAMPLES);
        for chunk in self.chunks.range(start..end) {
            out.extend_from_slice(&chunk.samples);
        }
        out
    }
}

impl Default for SystemPcmRing {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::TAU;

    use super::*;

    fn chunk(i: usize, voiced: bool) -> PcmChunk {
        PcmChunk {
            start: Timestamp::from_millis(i as i64 * FRAME_MS),
            samples: [i as f32; PCM_CHUNK_SAMPLES],
            voiced,
        }
    }

    fn ring_of(pattern: &[(usize, bool)]) -> SystemPcmRing {
        let mut ring = SystemPcmRing::new();
        let mut i = 0;
        for &(count, voiced) in pattern {
            for _ in 0..count {
                ring.push(chunk(i, voiced));
                i += 1;
            }
        }
        ring
    }

    fn ts(ms: i64) -> Timestamp {
        Timestamp::from_millis(ms)
    }

    #[test]
    fn m3_downsample_48k_and_44k1_frames_to_continuous_16k_sine() {
        for rate in [48_000usize, 44_100] {
            let frame_len = rate / 50;
            let src: Vec<i16> = (0..frame_len * 5)
                .map(|n| ((TAU * 440.0 * n as f64 / rate as f64).sin() * 16_384.0) as i16)
                .collect();
            let out: Vec<f32> = src.chunks(frame_len).flat_map(downsample_frame).collect();
            assert_eq!(out.len(), 5 * PCM_CHUNK_SAMPLES);
            for (m, &s) in out.iter().enumerate() {
                let expected = 0.5 * (TAU * 440.0 * m as f64 / 16_000.0).sin();
                assert!(
                    (f64::from(s) - expected).abs() < 2e-3,
                    "rate {rate} sample {m}: {s} vs {expected}"
                );
            }
        }
    }

    #[test]
    fn m3_ring_keeps_latest_30_seconds() {
        let ring = ring_of(&[(1_600, true)]);
        assert_eq!(ring.chunks.len(), PCM_RING_CAPACITY_CHUNKS);
        assert_eq!(ring.chunks.front().map(|c| c.start), Some(ts(100 * 20)));
        assert_eq!(ring.chunks.back().map(|c| c.start), Some(ts(1_599 * 20)));
    }

    #[test]
    fn m3_extract_trims_unvoiced_edges_to_40ms() {
        // 500ms silence + 2s voiced (chunks 25..125) + 500ms silence.
        let ring = ring_of(&[(25, false), (100, true), (25, false)]);
        let out = ring.extract_voiced(ts(0), ts(150 * 20), 8_000);
        assert_eq!(out.len(), 104 * PCM_CHUNK_SAMPLES);
        assert_eq!(out.first(), Some(&23.0));
        assert_eq!(out.last(), Some(&126.0));

        // The window bounds win over the margin: nothing before `from` is returned.
        let inner = ring.extract_voiced(ts(30 * 20), ts(150 * 20), 8_000);
        assert_eq!(inner.first(), Some(&30.0));
        assert_eq!(inner.last(), Some(&126.0));
    }

    #[test]
    fn m3_extract_under_800ms_voiced_is_empty() {
        let short = ring_of(&[(25, false), (30, true), (25, false)]);
        assert!(short.extract_voiced(ts(0), ts(80 * 20), 8_000).is_empty());

        // Exactly 800ms (40 chunks) is enough.
        let enough = ring_of(&[(25, false), (40, true), (25, false)]);
        assert_eq!(
            enough.extract_voiced(ts(0), ts(90 * 20), 8_000).len(),
            44 * PCM_CHUNK_SAMPLES
        );

        // An empty or inverted window returns nothing.
        assert!(enough
            .extract_voiced(ts(60 * 20), ts(30 * 20), 8_000)
            .is_empty());
    }

    #[test]
    fn m3_extract_caps_to_centered_max_ms() {
        let ring = ring_of(&[(750, true)]);
        let out = ring.extract_voiced(ts(0), ts(750 * 20), 8_000);
        assert_eq!(out.len(), 128_000);
        assert_eq!(out.first(), Some(&175.0));
        assert_eq!(out.last(), Some(&574.0));
    }
}
