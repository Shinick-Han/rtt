//! Shared harness for the M3-P diarize probes: CLI parsing, manifest loading and the
//! metrics report every `SpeakerEmbedder` backend is measured with.

pub mod audio;
pub mod eval;

use std::path::{Path, PathBuf};

pub trait SpeakerEmbedder {
    fn name(&self) -> &'static str;
    fn dim(&self) -> usize;
    /// Input: 16 kHz mono PCM in [-1.0, 1.0].
    fn embed(&mut self, pcm_16k_mono: &[f32]) -> Result<Vec<f32>, String>;
}

pub struct CliArgs {
    pub model: PathBuf,
    pub manifest: PathBuf,
    pub pad_ms: Option<u64>,
}

const USAGE: &str = "usage: <probe> --model <path> --manifest <path.json> [--pad-ms <ms>]";

/// Parses `--model`, `--manifest` and optional `--pad-ms`; `-h`/`--help` prints usage and exits.
pub fn parse_args() -> Result<CliArgs, String> {
    let (mut model, mut manifest, mut pad_ms) = (None, None, None);
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        let mut value = || it.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--model" => model = Some(PathBuf::from(value()?)),
            "--manifest" => manifest = Some(PathBuf::from(value()?)),
            "--pad-ms" => pad_ms = Some(value()?.parse().map_err(|e| format!("--pad-ms: {e}"))?),
            "-h" | "--help" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ => return Err(format!("unknown argument {arg}\n{USAGE}")),
        }
    }
    let missing = |flag: &str| format!("{flag} is required\n{USAGE}");
    Ok(CliArgs {
        model: model.ok_or_else(|| missing("--model"))?,
        manifest: manifest.ok_or_else(|| missing("--manifest"))?,
        pad_ms,
    })
}

/// Loads every manifest segment, embeds it with `embedder` and prints the report to stdout.
pub fn run_probe(
    args: &CliArgs,
    load_ms: f64,
    embedder: &mut dyn SpeakerEmbedder,
) -> Result<(), String> {
    let fail = |e: &dyn std::fmt::Display| format!("{}: {e}", args.manifest.display());
    let text = std::fs::read_to_string(&args.manifest).map_err(|e| fail(&e))?;
    let manifest: eval::Manifest = serde_json::from_str(&text).map_err(|e| fail(&e))?;
    if manifest.segments.is_empty() {
        return Err(fail(&"no segments"));
    }
    let dir = args.manifest.parent().unwrap_or(Path::new(""));
    let mut speakers: Vec<String> = Vec::new();
    let mut clips = Vec::with_capacity(manifest.segments.len());
    for seg in &manifest.segments {
        let speaker = match speakers.iter().position(|s| *s == seg.speaker) {
            Some(i) => i,
            None => {
                speakers.push(seg.speaker.clone());
                speakers.len() - 1
            }
        };
        let pcm = audio::load(&dir.join(&seg.file), seg.start_ms, seg.end_ms)?;
        clips.push(eval::Clip { speaker, pcm });
    }
    eval::report(&manifest, &speakers, &clips, load_ms, args.pad_ms, embedder)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic fake: the clip's peak level picks a direction on the unit circle.
    struct PeakAngle;

    impl SpeakerEmbedder for PeakAngle {
        fn name(&self) -> &'static str {
            "peak-angle"
        }

        fn dim(&self) -> usize {
            2
        }

        fn embed(&mut self, pcm: &[f32]) -> Result<Vec<f32>, String> {
            let peak = pcm.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            Ok(vec![(peak * 6.0).cos(), (peak * 6.0).sin()])
        }
    }

    #[test]
    fn run_probe_reports_a_four_speaker_manifest_with_padding() {
        let dir = std::env::temp_dir().join(format!("diarize-probe-e2e-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("clips")).unwrap();
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 16_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut segments = Vec::new();
        for (s, amp) in [0.1f32, 0.35, 0.6, 0.85].into_iter().enumerate() {
            for (u, secs) in [1.0f32, 2.5, 4.0, 1.5].into_iter().enumerate() {
                let file = format!("clips/s{s}_{u}.wav");
                let mut w = hound::WavWriter::create(dir.join(&file), spec).unwrap();
                for i in 0..(secs * 16_000.0) as usize {
                    w.write_sample(amp * (i as f32 * 0.09).sin()).unwrap();
                }
                w.finalize().unwrap();
                segments.push(serde_json::json!({ "speaker": format!("spk{s}"), "file": file }));
            }
        }
        segments.push(serde_json::json!({
            "speaker": "spk0", "file": "clips/s0_2.wav", "start_ms": 500, "end_ms": 2500
        }));
        let manifest = serde_json::json!({
            "name": "fake-4spk",
            "same_gender_pairs": [["spk0", "spk1"], ["spk2", "spk3"]],
            "segments": segments,
        });
        std::fs::write(dir.join("m.json"), manifest.to_string()).unwrap();
        let args = CliArgs {
            model: PathBuf::from("unused"),
            manifest: dir.join("m.json"),
            pad_ms: Some(500),
        };
        let result = run_probe(&args, 1.0, &mut PeakAngle);
        std::fs::remove_dir_all(&dir).unwrap();
        result.unwrap();
    }

    #[test]
    fn run_probe_rejects_an_empty_manifest() {
        let path =
            std::env::temp_dir().join(format!("diarize-probe-empty-{}.json", std::process::id()));
        std::fs::write(&path, r#"{ "name": "empty", "segments": [] }"#).unwrap();
        let args = CliArgs {
            model: PathBuf::new(),
            manifest: path.clone(),
            pad_ms: None,
        };
        let err = run_probe(&args, 0.0, &mut PeakAngle).unwrap_err();
        std::fs::remove_file(&path).unwrap();
        assert!(err.ends_with("no segments"), "{err}");
    }
}
