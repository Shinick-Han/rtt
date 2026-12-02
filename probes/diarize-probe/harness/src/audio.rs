//! WAV/FLAC loading to 16 kHz mono f32, silence padding and energy trimming.

use std::fmt::Display;
use std::path::Path;

pub const SAMPLE_RATE: u32 = 16_000;
/// 20 ms at 16 kHz.
const FRAME: usize = 320;

/// Loads a WAV (`hound`) or FLAC (`claxon`) file as 16 kHz mono in [-1.0, 1.0], cut to
/// `[start_ms, end_ms)` when given.
pub fn load(path: &Path, start_ms: Option<u64>, end_ms: Option<u64>) -> Result<Vec<f32>, String> {
    let fail = |e: &dyn Display| format!("{}: {e}", path.display());
    let flac = path
        .extension()
        .is_some_and(|x| x.eq_ignore_ascii_case("flac"));
    let (samples, channels, rate) = if flac {
        let mut r = claxon::FlacReader::open(path).map_err(|e| fail(&e))?;
        let info = r.streaminfo();
        let scale = (1u64 << (info.bits_per_sample - 1)) as f32;
        let s = r
            .samples()
            .map(|x| x.map(|v| v as f32 / scale))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| fail(&e))?;
        (s, info.channels as usize, info.sample_rate)
    } else {
        let mut r = hound::WavReader::open(path).map_err(|e| fail(&e))?;
        let spec = r.spec();
        let s = match spec.sample_format {
            hound::SampleFormat::Float => r.samples::<f32>().collect::<Result<Vec<_>, _>>(),
            hound::SampleFormat::Int => {
                let scale = (1u64 << (spec.bits_per_sample - 1)) as f32;
                r.samples::<i32>()
                    .map(|x| x.map(|v| v as f32 / scale))
                    .collect()
            }
        }
        .map_err(|e| fail(&e))?;
        (s, usize::from(spec.channels), spec.sample_rate)
    };
    let mono: Vec<f32> = samples
        .chunks(channels)
        .map(|f| f.iter().sum::<f32>() / channels as f32)
        .collect();
    let pcm = resample(&mono, rate);
    let at = |ms: u64| ((ms * u64::from(SAMPLE_RATE) / 1000) as usize).min(pcm.len());
    let (start, end) = (start_ms.map_or(0, at), end_ms.map_or(pcm.len(), at));
    if end <= start {
        return Err(fail(&"no audio in the selected range"));
    }
    Ok(pcm[start..end].to_vec())
}

/// Linear-interpolation resample from `rate` to 16 kHz.
fn resample(x: &[f32], rate: u32) -> Vec<f32> {
    if rate == SAMPLE_RATE {
        return x.to_vec();
    }
    let n = (x.len() as u64 * u64::from(SAMPLE_RATE) / u64::from(rate)) as usize;
    let step = f64::from(rate) / f64::from(SAMPLE_RATE);
    (0..n)
        .map(|i| {
            let pos = i as f64 * step;
            let j = pos as usize;
            let (a, b) = (x[j], x.get(j + 1).copied().unwrap_or(x[j]));
            a + (b - a) * (pos - j as f64) as f32
        })
        .collect()
}

/// Adds `pad_ms` of digital silence before and after the clip.
pub fn pad_silence(pcm: &[f32], pad_ms: u64) -> Vec<f32> {
    let pad = vec![0.0; (pad_ms * u64::from(SAMPLE_RATE) / 1000) as usize];
    [&pad[..], pcm, &pad[..]].concat()
}

/// Keeps the 20 ms frames from the first to the last one whose RMS exceeds
/// `max(peak_rms * 0.05, 0.005)`, plus 40 ms on each side; an all-quiet clip is returned whole.
pub fn trim_silence(pcm: &[f32]) -> Vec<f32> {
    let rms: Vec<f32> = pcm
        .chunks(FRAME)
        .map(|f| (f.iter().map(|x| x * x).sum::<f32>() / f.len() as f32).sqrt())
        .collect();
    let threshold = (rms.iter().copied().fold(0.0, f32::max) * 0.05).max(0.005);
    let loud = |r: &f32| *r > threshold;
    let (Some(first), Some(last)) = (rms.iter().position(loud), rms.iter().rposition(loud)) else {
        return pcm.to_vec();
    };
    let start = (first * FRAME).saturating_sub(2 * FRAME);
    let end = ((last + 3) * FRAME).min(pcm.len());
    pcm[start..end].to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn tmp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("diarize-probe-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn wav_stereo_44k_is_downmixed_resampled_and_sliced() {
        let dir = tmp("wav");
        let path = dir.join("ramp.wav");
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&path, spec).unwrap();
        for i in 0..44_100 {
            let left = 0.5 * i as f32 / 44_100.0;
            w.write_sample((left * 32768.0) as i16).unwrap();
            w.write_sample(((left + 0.25) * 32768.0) as i16).unwrap();
        }
        w.finalize().unwrap();

        let full = load(&path, None, None).unwrap();
        let cut = load(&path, Some(250), Some(750)).unwrap();
        let err = load(&path, Some(2_000), None).unwrap_err();
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(full.len(), 16_000);
        assert_eq!(cut.len(), 8_000);
        assert!(err.ends_with("no audio in the selected range"), "{err}");
        // The mono mix is the left ramp + 0.125; interpolation keeps the ramp exact at 16 kHz
        // positions that fall between 44.1 kHz frames.
        for k in [0usize, 1_234, 7_999] {
            let expect = 0.5 * (4_000 + k) as f32 / 16_000.0 + 0.125;
            assert!((cut[k] - expect).abs() < 1e-3, "cut[{k}] = {}", cut[k]);
        }
    }

    #[test]
    fn flac_16bit_loads_as_scaled_mono() {
        use flacenc::component::BitRepr;
        use flacenc::error::Verify;

        let samples: Vec<i32> = (0..16_000).map(|i| (i % 100) * 100 - 5_000).collect();
        let config = flacenc::config::Encoder::default()
            .into_verified()
            .map_err(|e| e.1)
            .unwrap();
        let source = flacenc::source::MemSource::from_samples(&samples, 1, 16, 16_000);
        let stream =
            flacenc::encode_with_fixed_block_size(&config, source, config.block_size).unwrap();
        let mut sink = flacenc::bitsink::ByteSink::new();
        stream.write(&mut sink).unwrap();
        let dir = tmp("flac");
        let path = dir.join("saw.flac");
        std::fs::write(&path, sink.as_slice()).unwrap();

        let pcm = load(&path, None, None).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(pcm.len(), 16_000);
        assert_eq!(pcm[0], -5_000.0 / 32_768.0);
        assert_eq!(pcm[99], 4_900.0 / 32_768.0);
    }

    #[test]
    fn pad_and_trim_silence() {
        let tone: Vec<f32> = (0..3_200).map(|i| 0.5 * (i as f32 * 0.3).sin()).collect();
        let padded = pad_silence(&tone, 500);
        assert_eq!(padded.len(), 8_000 + 3_200 + 8_000);
        assert!(padded[..8_000].iter().all(|&x| x == 0.0));
        assert_eq!(&padded[8_000..11_200], &tone[..]);

        // The 200 ms tone stays, with 40 ms (640 samples) of the padding on each side.
        let trimmed = trim_silence(&padded);
        assert_eq!(trimmed.len(), 640 + 3_200 + 640);
        assert_eq!(&trimmed[640..3_840], &tone[..]);

        let quiet = vec![0.001; 1_000];
        assert_eq!(trim_silence(&quiet), quiet);
    }
}
