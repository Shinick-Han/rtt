//! Candidate B of the M3-P diarize probe: 3D-Speaker CAM++
//! (`3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx`, `x: [N, T, 80]` ->
//! `embedding: [N, 192]`) on the pure-Rust `tract-onnx` runtime with a pure-Rust Kaldi fbank.

mod fbank;

use std::path::Path;
use std::process::ExitCode;
use std::time::Instant;

use tract_onnx::prelude::*;

struct CamPlus {
    plan: Arc<TypedRunnableModel>,
    fbank: fbank::Fbank,
    dim: usize,
}

impl CamPlus {
    /// Optimises the graph once with `N = 1` and the time axis left symbolic, so every
    /// utterance length runs on the same plan.
    fn load(path: &Path) -> TractResult<Self> {
        let mut model = tract_onnx::onnx().model_for_path(path)?;
        let t = model.symbols.sym("T");
        let shape = [TDim::from(1), TDim::from(t), TDim::from(fbank::NUM_BINS)];
        model.set_input_fact(0, f32::fact(shape).into())?;
        let plan = model.into_optimized()?.into_runnable()?;
        let dim = plan.model().output_fact(0)?.shape[1].to_i64()? as usize;
        Ok(Self {
            plan,
            fbank: fbank::Fbank::new(),
            dim,
        })
    }

    fn run(&self, pcm: &[f32]) -> TractResult<Vec<f32>> {
        let feats = self.fbank.compute(pcm);
        let x = Tensor::from_shape(&[1, feats.len(), fbank::NUM_BINS], feats.as_flattened())?;
        let out = self.plan.run(tvec!(x.into()))?;
        Ok(out[0]
            .to_plain_array_view::<f32>()?
            .iter()
            .copied()
            .collect())
    }
}

impl harness::SpeakerEmbedder for CamPlus {
    fn name(&self) -> &'static str {
        "tract-campplus"
    }

    fn dim(&self) -> usize {
        self.dim
    }

    fn embed(&mut self, pcm_16k_mono: &[f32]) -> Result<Vec<f32>, String> {
        self.run(pcm_16k_mono).map_err(|e| format!("{e:#}"))
    }
}

fn main() -> ExitCode {
    let run = || {
        let args = harness::parse_args()?;
        let start = Instant::now();
        let mut embedder =
            CamPlus::load(&args.model).map_err(|e| format!("{}: {e:#}", args.model.display()))?;
        let load_ms = start.elapsed().as_secs_f64() * 1000.0;
        harness::run_probe(&args, load_ms, &mut embedder)
    };
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
