//! Voice gating, PCM conversion and streaming audio prices.

use rtt_session_core::SttAudioFrame;
use std::collections::VecDeque;

const SILENCE_GATE_FRAMES: usize = 150;
const PRE_ROLL_FRAMES: usize = 15;
const CHUNK: usize = 1600;

/// Batches 20 ms capture frames and suppresses long stretches of silence.
#[derive(Default)]
pub struct AudioGate {
    pre_roll: VecDeque<[f32; 320]>,
    partial: Vec<f32>,
    quiet_frames: Option<usize>,
}

impl AudioGate {
    /// Returns true before speech and after three consecutive seconds of silence.
    pub fn idle(&self) -> bool {
        self.quiet_frames.is_none()
    }

    /// Returns complete 100 ms chunks of 16 kHz signed PCM in capture order.
    pub fn push(&mut self, frame: SttAudioFrame) -> Vec<Vec<i16>> {
        self.push_with(frame, f32_to_i16)
    }

    pub(crate) fn push_with<T>(
        &mut self,
        frame: SttAudioFrame,
        encode: impl Fn(&[f32]) -> T,
    ) -> Vec<T> {
        if self.idle() && !frame.voiced {
            if self.pre_roll.len() == PRE_ROLL_FRAMES {
                self.pre_roll.pop_front();
            }
            self.pre_roll.push_back(frame.samples_16k);
            return Vec::new();
        }
        let quiet = if frame.voiced {
            0
        } else {
            self.quiet_frames.unwrap_or(0) + 1
        };
        self.quiet_frames = Some(quiet);
        let mut chunks = Vec::new();
        for samples in self.pre_roll.drain(..).chain([frame.samples_16k]) {
            self.partial.extend_from_slice(&samples);
            if self.partial.len() == CHUNK {
                chunks.push(encode(&self.partial));
                self.partial.clear();
            }
        }
        if quiet == SILENCE_GATE_FRAMES {
            self.quiet_frames = None;
            self.partial.clear(); // Only trailing silence can remain at this boundary.
        }
        chunks
    }
}

fn pcm(sample: f32) -> i16 {
    (sample.clamp(-1.0, 1.0) * 32768.0).round() as i16
}

/// Converts normalized capture samples to signed 16-bit PCM.
pub fn f32_to_i16(samples: &[f32]) -> Vec<i16> {
    samples.iter().copied().map(pcm).collect()
}

/// Linearly interpolates 16 kHz mono to 24 kHz, holding the last sample at the edge.
pub fn upsample_16k_to_24k(samples: &[f32]) -> Vec<i16> {
    (0..samples.len() * 3 / 2)
        .map(|i| {
            let pos = i * 2;
            let a = samples[pos / 3];
            let b = samples.get(pos / 3 + 1).copied().unwrap_or(a);
            pcm(a + (b - a) * (pos % 3) as f32 / 3.0)
        })
        .collect()
}

/// Returns the rounded charge in millionths of a dollar for transmitted audio.
pub fn usd_micros_for_audio(backend_model: &str, audio_ms: u64) -> u64 {
    let per_minute = match backend_model {
        s if s.starts_with("stt-rt-") => 2000,
        s if s.contains("mini") => 3000,
        "gpt-4o-transcribe" => 6000,
        _ => 0,
    };
    ((audio_ms as u128 * per_minute + 30_000) / 60_000) as u64
}
