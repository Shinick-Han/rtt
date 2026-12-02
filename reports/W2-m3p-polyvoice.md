# W2-m3p-polyvoice — candidate A: `polyvoice` 1.0 pure-Rust WeSpeaker ResNet34 (INT8)

**Go-capable on G1 (static build + CRT).** `probe-polyvoice` builds `--release` with the inherited `+crt-static`, `scripts/check-imports.ps1` exits 0 (no VC++ CRT, no `onnxruntime.dll`), and the release binary loads the real `resnet34_int8.onnx` and embeds audio end to end on this PC. Code commit `e0e11d9` on `feat/m3p-polyvoice`. G2–G4 (speed and accuracy on real Korean/English speech) are not measured here; that is the orchestrator's benchmark.

Core: estimated 70, actual 31. Added: code 31 lines (`probe-polyvoice/src/main.rs`, 41 physical lines; blank and comment lines excluded) + 1 dependency line in `probe-polyvoice/Cargo.toml`, tests 0 lines.

Build output: `probes/diarize-probe/target/` in this worktree (`target/release/probe-polyvoice.exe`).

## What was built

- `probe-polyvoice/Cargo.toml`: `polyvoice = { version = "1", default-features = false, features = ["embedder-native"] }`.
- `probe-polyvoice/src/main.rs`:
  - `PolyVoice(ResNet34Native)` implements `harness::SpeakerEmbedder` (`main.rs:9-23`): `name` = `polyvoice-1.0 resnet34-int8 native`, `dim` = `Embedder::dim` (256), `embed` = `Embedder::embed` with the error turned into a `String`.
  - `run` (`main.rs:25-31`): `harness::parse_args()`, times `ResNet34Native::from_onnx_path(&args.model)` with `Instant` as `load_ms`, then `harness::run_probe(&args, load_ms, &mut PolyVoice(net))`.
  - `main` prints any error on stderr and exits 1.
- `probes/diarize-probe/Cargo.lock`: +42 packages (`polyvoice`, `polyvoice-kernels`, `rten-*`, `rustfft`, `ndarray`, `rayon`, `tracing`, …). See Objections 1.

## polyvoice version, features, API (read from the crate source)

Source: `~/.cargo/registry/src/index.crates.io-1949cf8c6b5b557f/polyvoice-1.0.0` and `.../polyvoice-kernels-0.1.3`.

- `polyvoice 1.0.0`, MIT (`Cargo.toml:16`, `:49`), MSRV 1.94.0 (`Cargo.toml:14`); toolchain here is rustc 1.99.1. `polyvoice-kernels 0.1.3`, MIT (`polyvoice-kernels/Cargo.toml:16`, `:25`).
- Minimal features: `embedder-native = ["dep:polyvoice-kernels"]` (`Cargo.toml:116`) alone. `default = []` (`:109`). The `embedder` feature is not needed: it only gates the ONNX-runtime adapters together with `infer` (`src/lib.rs:104`). No `infer`, `backend-tract`, `download`, `local-models` or `pipeline-*` feature is on, so no `ort`, `tract`, `ureq` or model-registry code is compiled.
- Public API used:
  - `pub use embedder::ResNet34Native;` under `#[cfg(feature = "embedder-native")]` (`src/lib.rs:107-108`).
  - `ResNet34Native::from_onnx_path(path: impl AsRef<Path>) -> Result<Self, EmbedderError>` (`src/embedder/native.rs:19`), which calls `polyvoice_kernels::ResNet34::from_onnx_path` (`polyvoice-kernels/src/resnet34.rs:385`; "initializers only; QDQ weights are dequantized", `:384`).
  - `pub trait Embedder: Send + Sync { fn dim(&self) -> usize; fn embed(&self, audio: &[f32]) -> Result<Vec<f32>, EmbedderError>; ... }` (`src/embedder/mod.rs:38-47`); input 16 kHz mono PCM, output L2-normalised. `ResNet34Native` implements it (`native.rs:94`, `embed` at `native.rs:268`): Kaldi-style fbank + CMVN + ResNet34 + L2 inside polyvoice. `EMBED_DIM = 256` (`resnet34.rs:14`).
- The C shim in `polyvoice-kernels/build.rs:4-15` (`cc::Build` for BNNS) only runs when `CARGO_CFG_TARGET_VENDOR == "apple"`; nothing is compiled with `cc` on Windows.

## Model file

| field | value |
|---|---|
| file / format | `resnet34_int8.onnx`, one ONNX file (static QDQ INT8, per-channel). `--model` takes the file path, not a directory. Only the initializers are read; no ONNX runtime runs the graph. |
| official URL | `https://github.com/ekhodzitsky/polyvoice/releases/download/models-int8-v2/resnet34_int8.onnx` |
| SHA-256 | `24b58559fefb2af624a5d371c43ebae891a9a8ca363b2f9e7c31fd8e440a36b3` |
| size | 6,765,058 bytes (6.45 MiB) |
| license | Apache-2.0 per polyvoice's manifest (`src/models/manifest.toml:203`, URL `https://huggingface.co/Wespeaker/wespeaker-voxceleb-resnet34`); provenance "INT8 quant of Wespeaker ResNet34", calibration `voxconverse_dev_fbank_cmvn_rttm_segments_1819` (`manifest.toml:197-205`) |

Verified: downloaded once with curl into the session scratchpad; `sha256sum` and byte size match the manifest exactly. The copy is at `C:\Users\user\AppData\Local\Temp\claude\c04fb268756d73e3\4a9a528b-67ea-42a6-a675-762d83a8c893\scratchpad\model-dl\resnet34_int8.onnx` (temporary). To place it for the benchmark:

```powershell
curl.exe -sSL --fail -o probes\diarize-probe\models\resnet34_int8.onnx https://github.com/ekhodzitsky/polyvoice/releases/download/models-int8-v2/resnet34_int8.onnx
(Get-FileHash probes\diarize-probe\models\resnet34_int8.onnx -Algorithm SHA256).Hash   # 24B58559...36B3
```

## Verification (in `probes/diarize-probe`, final commit state)

| check | result |
|---|---|
| `cargo fmt --check` | exit 0 |
| `cargo clippy -p probe-polyvoice --all-targets -- -D warnings` | exit 0, no warnings |
| `cargo test -p probe-polyvoice` | exit 0, `running 0 tests` (see Left out) |
| `cargo build --release -p probe-polyvoice` | exit 0; `-v` shows `-C target-feature=+crt-static` on the `probe_polyvoice` rustc line, with `-C lto` and `-C strip=symbols` |
| `pwsh -File ..\..\scripts\check-imports.ps1 target\release\probe-polyvoice.exe` | exit 0 |
| `target\release\probe-polyvoice.exe` | **2,258,944 bytes (2.15 MiB)**; stub baseline (`probe-tract.exe` stub, same harness) 467,456 bytes, so polyvoice adds **1,791,488 bytes (1.71 MiB)** |

Full import list printed by `check-imports.ps1`:

```text
api-ms-win-core-synch-l1-2-0.dll
bcryptprimitives.dll
KERNEL32.dll
ntdll.dll
```

### End-to-end smoke run with the real model

Not a quality measurement. 16 synthetic clips (4 "speakers" = harmonic stacks at 110/150/210/260 Hz, each 1.0 / 2.5 / 3.0 / 4.0 s, 16 kHz 16-bit WAV) written by a throwaway Python script in the scratchpad, run with `probe-polyvoice.exe --model <resnet34_int8.onnx> --manifest <m.json> [--pad-ms 500]`, three runs. Machine: AMD Ryzen 9 9950X (32 logical CPUs), AVX-512 VNNI present (`is_x86_feature_detected!("avx512vnni") == true`, checked with a scratch program).

| | run 1 (`--pad-ms 500`) | run 2 | run 3 |
|---|---:|---:|---:|
| exit code / dim | 0 / 256 | 0 / 256 | 0 / 256 |
| `load_ms` | 38.5 | 40.8 | 39.4 |
| 1.0 s clips warm p50 (ms) | 25.3 | 26.3 | 27.8 |
| 2.5–3.0 s clips warm p50 / p95 (ms) | 57.7 / 58.8 | 58.0 / 61.2 | 57.1 / 59.8 |
| 4.0 s clips warm p50 / p95 (ms) | 78.5 / 78.9 | 81.0 / 82.7 | 78.1 / 78.9 |
| RTF (all) | 0.020 | 0.021 | 0.020 |

No NaN / zero-norm embedding (the harness check at `harness/src/eval.rs:56` would have failed the run). The EER / clustering numbers from these tones say nothing about speaker accuracy and are not reported. A missing model file prints `model file io error on <path>: failed to read <path>: ... (os error 2)` and exits 1.

## Added guards

None. Errors from polyvoice are passed through as text and the process exits 1; NaN / zero-norm checks are the harness's.

## Left out, and the result

- **No unit test in `probe-polyvoice`.** The crate is 31 lines of glue; a real test needs the 6.7 MB gitignored model and the brief forbids auto-download. A test that skips when the model is missing would pass without testing anything. Instead I ran the release binary on the real model (above). The harness's 9 tests cover the evaluator.
- **No `embed_batch`.** The harness times one `embed()` per clip, which matches the RTT use (one sentence at a time). polyvoice's batch path spawns its own thread pool (`native.rs:100-262`) and would distort per-clip latency.
- **No `embedder` feature, no download / model registry code, no extra CLI flags** (brief).

## Objections

1. **`Cargo.lock` conflict with W2-m3p-tract.** Adding the dependency necessarily rewrote `probes/diarize-probe/Cargo.lock` (+42 packages, commit `e0e11d9`), which neither brief assigns. The tract worker will change the same file, so merging both branches will conflict there. Resolution: take either side, then run `cargo check --workspace` in `probes/diarize-probe` to regenerate the lock; no hand edits needed.
2. **"INT8" execution depends on the CPU; benchmark both paths.** On x86_64 the exact integer i8 convolution runs only when AVX-512 VNNI is present (`polyvoice-kernels/src/conv_i8.rs:269-274`, gate `:2732-2741`); otherwise the INT8 weights are dequantized to FP32 at load (`resnet34.rs:384`) and the float kernels run. This PC has VNNI, so the default run measures the integer path. Many user PCs do not (Intel client CPUs since Alder Lake, AMD before Zen 4), so their latency and embeddings come from the float path. Suggest adding one run with `POLYVOICE_NO_I8_CONV=1` (forces the float path, `conv_i8.rs:263`) to the G2/G3 benchmark. (The comment at `native.rs:333` calls x86 an "FP32 fallback"; it sits in a disabled test, `native.rs:274` `cfg(all(test, any()))`, and predates the VNNI gate.)
3. **Weight license is Apache-2.0, not MIT.** The plan's table (`docs/m3-diarize-probe-plan.md`, section 1.3, row A) lists the WeSpeaker ResNet34 INT8 weights as MIT. polyvoice's own manifest says Apache-2.0 (`manifest.toml:203`). That is still in the plan's allowed set (G1), but the final report should say Apache-2.0. polyvoice notes elsewhere that VoxCeleb-trained weights may follow the dataset's CC-BY-4.0 (`manifest.toml`, `cam_pp_fp32` entry); worth one check of WeSpeaker's `docs/pretrained.md` before shipping in M3.
4. Minor: the release rustc line shows `-C target-feature=+crt-static` twice, because cargo merges both `.worktrees/w2/.cargo/config.toml` and the main checkout's `RTT/.cargo/config.toml` (a parent directory). It is harmless and the main-workspace build is unchanged.
