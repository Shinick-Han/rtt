use crate::{PreparedStream, TurnSpan};
use serde::Deserialize;
use std::{error::Error, fs::File, path::Path};

#[derive(Deserialize)]
struct Manifest {
    name: String,
    #[serde(default)]
    terms: Vec<String>,
    turns: Vec<Turn>,
}

#[derive(Deserialize)]
struct Turn {
    id: String,
    lang: String,
    file: String,
    reference: Option<String>,
    pause_after_ms: Option<u32>,
}

fn decode(path: &Path) -> Result<(Vec<f32>, u32), Box<dyn Error>> {
    let flac = path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("flac"));
    let (samples, channels, hz) = if flac {
        let mut reader = claxon::FlacReader::open(path)?;
        let info = reader.streaminfo();
        let scale = 2f32.powi(info.bits_per_sample as i32 - 1);
        let samples = reader
            .samples()
            .map(|s| s.map(|v| v as f32 / scale))
            .collect::<Result<Vec<_>, _>>()?;
        (samples, info.channels as usize, info.sample_rate)
    } else {
        let mut reader = hound::WavReader::open(path)?;
        let spec = reader.spec();
        let samples = match spec.sample_format {
            hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<Vec<_>, _>>()?,
            hound::SampleFormat::Int => {
                let scale = 2f32.powi(i32::from(spec.bits_per_sample) - 1);
                reader
                    .samples::<i32>()
                    .map(|s| s.map(|v| v as f32 / scale))
                    .collect::<Result<Vec<_>, _>>()?
            }
        };
        (samples, usize::from(spec.channels), spec.sample_rate)
    };
    if hz == 0 || channels == 0 || samples.is_empty() {
        return Err("empty audio or invalid sample format".into());
    }
    let mono = samples
        .chunks_exact(channels)
        .map(|f| f.iter().sum::<f32>() / channels as f32)
        .collect();
    Ok((mono, hz))
}

/// Load manifest-relative clips, downmix and resample to the probe's PCM rate.
pub fn load_stream(manifest_path: &Path, target_hz: u32) -> Result<PreparedStream, String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", manifest_path.display());
    let file = File::open(manifest_path).map_err(|e| fail(&e))?;
    let manifest: Manifest = serde_json::from_reader(file).map_err(|e| fail(&e))?;
    if manifest.turns.is_empty() || target_hz == 0 {
        return Err(fail(&"need at least one turn and a nonzero target rate"));
    }
    let mut pcm = Vec::new();
    let mut turns = Vec::new();
    let at_ms = |len: usize| len as u64 * 1000 / u64::from(target_hz);
    for turn in manifest.turns {
        let path = manifest_path.with_file_name(turn.file);
        let (mono, hz) = decode(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let start_ms = at_ms(pcm.len());
        let len = mono.len() as u64 * u64::from(target_hz) / u64::from(hz);
        for i in 0..len {
            let pos = i as f64 * f64::from(hz) / f64::from(target_hz);
            let index = pos as usize;
            let left = mono[index];
            let right = mono.get(index + 1).copied().unwrap_or(left);
            let sample = left + (right - left) * pos.fract() as f32;
            pcm.push((sample * 32768.0).round() as i16);
        }
        turns.push(TurnSpan {
            id: turn.id,
            lang: turn.lang,
            reference: turn.reference,
            start_ms,
            end_ms: at_ms(pcm.len()),
        });
        let pause = u64::from(turn.pause_after_ms.unwrap_or(1200)) * u64::from(target_hz) / 1000;
        pcm.resize(pcm.len() + pause as usize, 0);
    }
    pcm.resize(pcm.len() + target_hz as usize * 2, 0);
    Ok(PreparedStream {
        name: manifest.name,
        sample_rate_hz: target_hz,
        pcm,
        terms: manifest.terms,
        turns,
    })
}
