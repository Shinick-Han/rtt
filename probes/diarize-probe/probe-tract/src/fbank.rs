//! Kaldi 80-dim log-mel fbank with utterance CMVN, matching the features 3D-Speaker CAM++ was
//! trained on: `torchaudio.compliance.kaldi.fbank(wav, num_mel_bins=80, sample_frequency=16000,
//! dither=0)` followed by `feat - feat.mean(0)` (3D-Speaker `speakerlab/process/processor.py`,
//! `FBank(mean_nor=True)`). Kaldi defaults that call relies on: 400-sample (25 ms) frames every
//! 160 samples (10 ms) with `snip_edges`, per-frame DC removal, pre-emphasis 0.97, Povey window
//! `(0.5 - 0.5 cos(2 pi i / 399))^0.85`, 512-point FFT power spectrum, 80 triangular bins on the
//! Kaldi mel scale `1127 ln(1 + f / 700)` from 20 Hz to Nyquist (8 kHz), `ln(max(e, f32::EPSILON))`.
//!
//! Scale: samples stay in [-1, 1]. The model's ONNX metadata says `normalize_samples = 1`, and
//! 3D-Speaker loads audio with `torchaudio.load` (also [-1, 1]); WeSpeaker models are the ones fed
//! `x * 32768`. A constant scale `s` adds `ln(s^2)` to every log energy, which CMVN removes,
//! except in frames whose mel energy hits the `EPSILON` floor (digital silence such as zero padding).

use std::sync::Arc;

use rustfft::num_complex::Complex32;
use rustfft::{Fft, FftPlanner};

pub const NUM_BINS: usize = 80;
const FRAME_LEN: usize = 400;
const FRAME_SHIFT: usize = 160;
const FFT_LEN: usize = 512;
const SAMPLE_RATE: f32 = 16_000.0;
const LOW_FREQ: f32 = 20.0;
const PREEMPHASIS: f32 = 0.97;

pub struct Fbank {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    /// One row of weights over FFT bins `0..FFT_LEN / 2` per mel bin (Nyquist bin unused, as in Kaldi).
    mel: Vec<Vec<f32>>,
}

fn mel_scale(hz: f32) -> f32 {
    1127.0 * (1.0 + hz / 700.0).ln()
}

impl Fbank {
    pub fn new() -> Self {
        let a = 2.0 * std::f64::consts::PI / (FRAME_LEN - 1) as f64;
        let window = (0..FRAME_LEN)
            .map(|i| (0.5 - 0.5 * (a * i as f64).cos()).powf(0.85) as f32)
            .collect();
        let (low, high) = (mel_scale(LOW_FREQ), mel_scale(SAMPLE_RATE / 2.0));
        let delta = (high - low) / (NUM_BINS + 1) as f32;
        let mel = (0..NUM_BINS)
            .map(|b| {
                let (left, center) = (low + b as f32 * delta, low + (b + 1) as f32 * delta);
                let right = center + delta;
                (0..FFT_LEN / 2)
                    .map(|k| {
                        let m = mel_scale(k as f32 * SAMPLE_RATE / FFT_LEN as f32);
                        ((m - left) / (center - left))
                            .min((right - m) / (right - center))
                            .max(0.0)
                    })
                    .collect()
            })
            .collect();
        let fft = FftPlanner::new().plan_fft_forward(FFT_LEN);
        Self { fft, window, mel }
    }

    /// Log-mel frames before CMVN. Input shorter than one frame is zero-padded to one frame.
    pub fn log_mel(&self, pcm: &[f32]) -> Vec<[f32; NUM_BINS]> {
        let mut padded = pcm.to_vec();
        padded.resize(pcm.len().max(FRAME_LEN), 0.0);
        let frames = (padded.len() - FRAME_LEN) / FRAME_SHIFT + 1;
        let mut buf = vec![Complex32::default(); FFT_LEN];
        let mut scratch = vec![Complex32::default(); self.fft.get_inplace_scratch_len()];
        (0..frames)
            .map(|t| {
                let frame = &padded[t * FRAME_SHIFT..t * FRAME_SHIFT + FRAME_LEN];
                let mean = frame.iter().sum::<f32>() / FRAME_LEN as f32;
                for (i, slot) in buf[..FRAME_LEN].iter_mut().enumerate() {
                    let prev = frame[i.saturating_sub(1)] - mean;
                    let x = frame[i] - mean - PREEMPHASIS * prev;
                    *slot = Complex32::new(x * self.window[i], 0.0);
                }
                buf[FRAME_LEN..].fill(Complex32::default());
                self.fft.process_with_scratch(&mut buf, &mut scratch);
                let mut row = [0.0; NUM_BINS];
                for (out, weights) in row.iter_mut().zip(&self.mel) {
                    let energy: f32 = weights
                        .iter()
                        .zip(&buf)
                        .map(|(w, c)| w * c.norm_sqr())
                        .sum();
                    *out = energy.max(f32::EPSILON).ln();
                }
                row
            })
            .collect()
    }

    /// `[T][80]` CAM++ input: log-mel frames with each bin's mean over time subtracted.
    pub fn compute(&self, pcm: &[f32]) -> Vec<[f32; NUM_BINS]> {
        let mut feats = self.log_mel(pcm);
        let mut mean = [0.0f64; NUM_BINS];
        for row in &feats {
            mean.iter_mut().zip(row).for_each(|(m, &v)| *m += v as f64);
        }
        let n = feats.len() as f64;
        for row in &mut feats {
            row.iter_mut()
                .zip(&mean)
                .for_each(|(v, m)| *v -= (m / n) as f32);
        }
        feats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TAU: f64 = 2.0 * std::f64::consts::PI;

    /// Chirp + tone under a slow envelope plus LCG noise; generated the same way in the Python
    /// script that produced the `kaldi-native-fbank` reference values below.
    fn test_signal(n: usize) -> Vec<f32> {
        let mut seed = 12345u32;
        (0..n)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let noise = seed as f64 / 4_294_967_296.0 - 0.5;
                let t = i as f64 / 16_000.0;
                let chirp = 0.3 * (TAU * (200.0 * t + 1500.0 * t * t)).sin();
                let tone = 0.1 * (TAU * 700.0 * t).sin();
                let env = 0.6 + 0.4 * (TAU * 1.3 * t).sin();
                (env * (chirp + tone) + 0.02 * noise) as f32
            })
            .collect()
    }

    fn argmax(row: &[f32; NUM_BINS]) -> usize {
        (0..NUM_BINS).fold(0, |best, b| if row[b] > row[best] { b } else { best })
    }

    #[test]
    fn one_second_gives_98_frames_with_zero_mean_bins() {
        let feats = Fbank::new().compute(&test_signal(16_000));
        assert_eq!(feats.len(), 98);
        assert!(feats.iter().flatten().all(|v| v.is_finite()));
        for b in 0..NUM_BINS {
            let mean = feats.iter().map(|row| row[b] as f64).sum::<f64>() / feats.len() as f64;
            assert!(mean.abs() < 1e-4, "bin {b} mean {mean}");
        }
    }

    #[test]
    fn log_mel_matches_kaldi_native_fbank() {
        // kaldi_native_fbank 1.x OnlineFbank: dither 0, snip_edges, povey, 80 bins, 20 Hz..Nyquist,
        // fed the same [-1, 1] samples; frames 0 / 49 / 97, bins 0, 10, .., 70, 79.
        let reference = [
            (
                0,
                [
                    -9.6513, -2.2469, 0.7981, -6.7278, -6.8522, -5.1025, -2.5693, -2.3561, -1.5523,
                ],
            ),
            (
                49,
                [
                    -11.1901, -11.8776, -0.8562, -7.4861, -2.1863, -4.8308, -3.2386, -2.3834,
                    -1.8862,
                ],
            ),
            (
                97,
                [
                    -10.8521, -9.2099, 1.6956, -5.1656, -4.4404, -4.0448, -4.3556, -2.1441, -1.6335,
                ],
            ),
        ];
        let log_mel = Fbank::new().log_mel(&test_signal(16_000));
        for (frame, expected) in reference {
            for (b, want) in [0, 10, 20, 30, 40, 50, 60, 70, 79]
                .into_iter()
                .zip(expected)
            {
                let got = log_mel[frame][b];
                assert!(
                    (got - want).abs() < 2e-3,
                    "frame {frame} bin {b}: {got} vs {want}"
                );
            }
        }
    }

    #[test]
    fn sine_and_chirp_give_different_spectral_patterns() {
        let fbank = Fbank::new();
        let sine: Vec<f32> = (0..16_000)
            .map(|i| (0.5 * (TAU * 1000.0 * i as f64 / 16_000.0).sin()) as f32)
            .collect();
        let chirp: Vec<f32> = (0..16_000)
            .map(|i| {
                let t = i as f64 / 16_000.0;
                (0.5 * (TAU * (200.0 * t + 1900.0 * t * t)).sin()) as f32
            })
            .collect();
        let sine_peaks: Vec<usize> = fbank.log_mel(&sine).iter().map(argmax).collect();
        let chirp_peaks: Vec<usize> = fbank.log_mel(&chirp).iter().map(argmax).collect();
        // 1 kHz is mel 1000, the centre of bin 27 on the 20 Hz..8 kHz scale.
        assert!(sine_peaks.iter().all(|&b| b == 27), "{sine_peaks:?}");
        assert!(
            chirp_peaks.windows(2).all(|w| w[1] >= w[0]),
            "{chirp_peaks:?}"
        );
        assert!(chirp_peaks[97] >= chirp_peaks[0] + 30, "{chirp_peaks:?}");
    }

    #[test]
    fn input_shorter_than_a_frame_is_zero_padded_to_one_frame() {
        let fbank = Fbank::new();
        for len in [0, 100, 399] {
            let log_mel = fbank.log_mel(&test_signal(len));
            assert_eq!(log_mel.len(), 1, "len {len}");
            assert!(log_mel[0].iter().all(|v| v.is_finite()));
            assert_eq!(fbank.compute(&test_signal(len)), vec![[0.0; NUM_BINS]]);
        }
        assert_eq!(fbank.log_mel(&test_signal(400)).len(), 1);
        assert_eq!(fbank.log_mel(&test_signal(560)).len(), 2);
    }
}
