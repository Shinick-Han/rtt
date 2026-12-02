//! Compiling stub; Wave 2 (W2-m3p-polyvoice) replaces it with the real backend.
//! It drives the shared harness with an embedder that always fails, so the release binary
//! links `harness` and its size is the baseline for the backend's own increment.

struct Stub;

impl harness::SpeakerEmbedder for Stub {
    fn name(&self) -> &'static str {
        "stub"
    }

    fn dim(&self) -> usize {
        0
    }

    fn embed(&mut self, _: &[f32]) -> Result<Vec<f32>, String> {
        Err("stub".into())
    }
}

fn main() -> std::process::ExitCode {
    if let Ok(args) = harness::parse_args() {
        let _ = harness::run_probe(&args, 0.0, &mut Stub);
    }
    eprintln!("stub");
    std::process::ExitCode::from(2)
}
