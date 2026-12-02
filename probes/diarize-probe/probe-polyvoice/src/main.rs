//! Candidate A: polyvoice 1.0 `ResNet34Native`, WeSpeaker ResNet34 (256-d) run by the
//! pure-Rust `polyvoice-kernels` from the shipping `resnet34_int8.onnx` initializers.
//! No ONNX Runtime; fbank + CMVN + L2 normalisation happen inside polyvoice.

use polyvoice::{Embedder, ResNet34Native};
use std::process::ExitCode;
use std::time::Instant;

struct PolyVoice(ResNet34Native);

impl harness::SpeakerEmbedder for PolyVoice {
    fn name(&self) -> &'static str {
        "polyvoice-1.0 resnet34-int8 native"
    }

    fn dim(&self) -> usize {
        self.0.dim()
    }

    fn embed(&mut self, pcm_16k_mono: &[f32]) -> Result<Vec<f32>, String> {
        self.0.embed(pcm_16k_mono).map_err(|e| e.to_string())
    }
}

fn run() -> Result<(), String> {
    let args = harness::parse_args()?;
    let start = Instant::now();
    let net = ResNet34Native::from_onnx_path(&args.model).map_err(|e| e.to_string())?;
    let load_ms = start.elapsed().as_secs_f64() * 1e3;
    harness::run_probe(&args, load_ms, &mut PolyVoice(net))
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
