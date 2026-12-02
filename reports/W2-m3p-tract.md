# W2-m3p-tract — candidate B: `tract-onnx` 0.23 + 3D-Speaker CAM++ + pure-Rust Kaldi fbank

Done: `probe-tract` builds `--release` with the inherited `+crt-static`, and `scripts/check-imports.ps1` exits 0 (no VC++ CRT DLL, no `onnxruntime.dll`). fmt / clippy `-D warnings` / test (4 tests, no model needed) pass. Code commit `5288c7c` on `feat/m3p-tract`. One deviation from the brief: features are computed on [-1, 1] samples, not `x * 32768`; see Objections.

Core: estimated 120, actual 151. Added: code 151 lines (blank and comment lines excluded; 189 physical) + 2 `Cargo.toml` dependency lines, tests 102 lines (114 physical, 4 tests). Under the 360-line stop line.

Production lines by file (physical / code-only): `probe-tract/src/fbank.rs` 111 / 88 (production part, above `#[cfg(test)]`), `probe-tract/src/main.rs` 78 / 63.

## What was built

- `probe-tract/Cargo.toml`: `rustfft = "6"` (6.4.1) and `tract-onnx = { version = "0.23", default-features = false }` (0.23.11). The default `transformers` feature adds LLM ops (RmsNorm, SDPA, ...) that CAM++ does not use.
- `probe-tract/src/fbank.rs`: `Fbank::new` builds the Povey window, the 80 x 256 mel weights and the 512-point FFT plan once. `log_mel` (`fbank.rs:65`) returns `[T][80]` log-mel frames. `compute` (`fbank.rs:97`) subtracts each bin's mean over time (CMVN) and is the CAM++ input.
- `probe-tract/src/main.rs`: `CamPlus::load` (`main.rs:22`) optimises the graph once. `CamPlus::run` computes fbank, builds a `[1, T, 80]` tensor and runs the plan. `SpeakerEmbedder` is `name = "tract-campplus"`, `dim` comes from the output fact. `main` runs `harness::parse_args` → timed `load` (`load_ms`) → `harness::run_probe`. Any error prints one line to stderr and exits 1.
- `probes/diarize-probe/Cargo.lock`: +940 lines for the tract dependency tree. As W1 noted, the two Wave 2 branches conflict only in lock entries, and `cargo update -w` after the merge regenerates it.

## fbank: pure `rustfft`, not `diaric`

`diaric` 0.2.0 exposes `diaric::embed::compute_full_fbank` (variable length, int16 scale, per-bin mean removal), but it is the WeSpeaker/pyannote configuration with a **Hamming** window hard-coded (`diaric-0.2.0/src/embed/fbank.rs:24`, "Hamming window (alpha=0.54, beta=0.46, periodic=false)"). 3D-Speaker uses Kaldi's default Povey window. The crate also pulls `nalgebra`, `kodama`, `memmapix`, `fs4`, `tempfile`, `rand`, `realfft` and a `build.rs`. So I wrote the fbank on `rustfft` alone.

Reference pipeline: 3D-Speaker `speakerlab/process/processor.py:153` `FBank` = `torchaudio.compliance.kaldi.fbank(wav, num_mel_bins=80, sample_frequency=16000, dither=0)`, then `feat - feat.mean(0)` with `mean_nor=True` (`speakerlab/bin/infer_sv.py:276`).

Parameters used (torchaudio / Kaldi defaults of that call):

- 400-sample frames (25 ms), shift 160 (10 ms), `snip_edges = true`: `T = (N - 400) / 160 + 1`. Input under 400 samples is zero-padded to one frame (`fbank.rs:66-67`).
- Per-frame DC removal, then pre-emphasis `y[i] = x[i] - 0.97 x[i-1]` with `x[-1] = x[0]` (`fbank.rs:74-77`).
- Povey window `(0.5 - 0.5 cos(2 pi i / 399))^0.85` (`fbank.rs:42`), zero-padded to 512, complex FFT, power `re^2 + im^2`.
- 80 triangular bins on `mel(f) = 1127 ln(1 + f / 700)`, equally spaced in mel from 20 Hz to **8000 Hz** (Nyquist; torchaudio `high_freq = 0`), weights over FFT bins 0..255 (Nyquist bin unused, as in Kaldi). `ln(max(energy, f32::EPSILON))` (`fbank.rs:89`).
- Scale: samples stay in [-1, 1] (see Objections).
- CMVN: `feat[t][b] -= (1/T) * sum_t' feat[t'][b]` (mean accumulated in f64), per utterance.

## tract-onnx 0.23.11 and the dynamic `T`

The ONNX file declares `x: [N, T, 80]` → `embedding: [?, 192]` (onnxruntime `get_inputs` / `get_outputs`). `load` takes the loader's own symbol `T` (`model.symbols.sym("T")`, `main.rs:24`), pins the input fact to `[1, T, 80]` f32 (`main.rs:26`) and calls `into_optimized()?.into_runnable()?` **once** (`main.rs:27`). Optimisation with symbolic `T` succeeds, so there is no `into_decluttered` fallback. The optimised output fact is `1,192,F32`, and `dim()` = 192 is read from it (`main.rs:28`). The same plan ran inputs of 1, 2, 3, 4, 5, 7, 48, 98, 298 and 998 frames in one process without re-optimisation.

## Parity checks (scratch, not committed)

Method: a throw-away crate in the session scratchpad included `probe-tract/src/fbank.rs` via `#[path]` and ran the same tract load code on `3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx` (28 281 165 bytes, from `huggingface.co/csukuangfj/speaker-embedding-models`). It dumped log-mel, CMVN features and embeddings. A Python venv compared them with `kaldi-native-fbank` (`OnlineFbank`: dither 0, snip_edges, povey, 80 bins, 20 Hz..Nyquist, same [-1, 1] samples) and with onnxruntime (CPU) on the same model. Test signal: chirp + 700 Hz tone under a 1.3 Hz envelope plus LCG noise. `pad` = 2 s of it with 500 ms of zeros on each side.

| clip | frames | log-mel vs knf: max / mean abs | tract vs ORT, same features: max abs | cos(Rust fbank + tract, knf + ORT) |
|---|---:|---|---:|---:|
| 0.5 s | 48 | 2.06e-4 / 3.59e-6 | 7.09e-6 | 1.000000 |
| 1.0 s | 98 | 7.06e-4 / 5.89e-6 | 7.00e-6 | 1.000000 |
| 3.0 s | 298 | 6.38e-3 / 1.20e-5 | 3.81e-6 | 1.000000 |
| 10 s | 998 | 9.93e-3 / 1.20e-5 | 4.95e-6 | 1.000000 |
| pad (0.5 + 2 + 0.5 s) | 298 | 8.67e-4 / 6.59e-6 | 6.54e-6 | 1.000000 |

The worst cell (10 s clip, frame 801, bin 8: knf -14.642, Rust -14.632) is 22.9 log units below that frame's peak (8.28). That is the f32 FFT rounding floor. 50 of 79 840 cells differ by more than 1e-3.

`log_mel_matches_kaldi_native_fbank` pins 27 of these knf reference values (1 s clip, frames 0/49/97, bins 0, 10, .., 70, 79, tolerance 2e-3) as a unit test.

## Verification

All commands ran in `probes/diarize-probe` (rustc / cargo 1.99.1). Build output: `C:\Users\user\source\RTT\.worktrees\w3\probes\diarize-probe\target`.

1. `cargo fmt --check` → exit 0, no output.
2. `cargo clippy -p probe-tract --all-targets -- -D warnings` → `Finished \`dev\` profile`, no warnings.
3. `cargo test -p probe-tract` → `test result: ok. 4 passed; 0 failed`:
   - `one_second_gives_98_frames_with_zero_mean_bins`: 16 000 samples → 98 x 80, all finite, every bin's mean `|m| < 1e-4` after CMVN.
   - `log_mel_matches_kaldi_native_fbank`: 27 knf reference cells within 2e-3.
   - `sine_and_chirp_give_different_spectral_patterns`: a 1 kHz sine peaks in bin 27 (mel 1000) in every frame. A 200 → 4000 Hz chirp's peak bin never decreases and rises by at least 30 bins.
   - `input_shorter_than_a_frame_is_zero_padded_to_one_frame`: 0 / 100 / 399 samples → 1 finite frame, CMVN → zeros. 400 → 1 frame, 560 → 2 frames.
4. `cargo build --release -p probe-tract` → `Finished \`release\` profile [optimized]` (2 m 29 s). `-v` shows `-C lto -C strip=symbols -C target-feature=+crt-static -C target-feature=+crt-static` on the `probe_tract` rustc line. The flag comes twice because cargo merges `rustflags` from `.worktrees\w3\.cargo\config.toml` and the parent `RTT\.cargo\config.toml`.
5. `pwsh -NoProfile -ExecutionPolicy Bypass -File ..\..\scripts\check-imports.ps1 target\release\probe-tract.exe` → exit 0. Full import list:

```text
api-ms-win-core-synch-l1-2-0.dll
bcryptprimitives.dll
kernel32.dll
ntdll.dll
```

6. `target\release\probe-tract.exe` = **25 674 240 bytes (24.48 MiB / 25.67 MB)**. That is 25 206 784 bytes over W1's harness-linked stub baseline (467 456 bytes). PE sections: `.text` 21 218 304, `.rdata` 3 667 968, `.pdata` 660 992, `.reloc` 103 424, `.data` 22 016 bytes. The size is mostly tract code.
7. End-to-end smoke run of the release binary: `probe-tract.exe --model <scratch>\campplus.onnx --manifest <scratch>\m.json --pad-ms 500` on 20 synthetic harmonic "voices" (4 speakers x 1.0/1.5/2.5/3.0/4.0 s) → exit 0 and the full harness report. Accuracy numbers on synthetic tones mean nothing. Timing: `load_ms` 790.1. Warm latency p50 / p95 per bucket: short (1.0/1.5 s) 31.3 / 32.2 ms, medium (2.5/3.0 s) 65.2 / 68.8 ms, long (4.0 s) 89.3 / 89.9 ms, RTF 0.022. The scratch build without LTO took 68-79 ms per 3.0 s clip (fbank + inference, 6 runs) and 270-291 ms per 10 s clip.
8. Error path: `--model <missing>.onnx` → `<path>: Opening "<path>": 지정된 파일을 찾을 수 없습니다. (os error 2)`, exit 1.

Not checked: real-speech accuracy (Zeroth-Korean / LibriSpeech fixtures are the orchestrator's step).

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Zero-pad input under 400 samples to one frame (`fbank.rs:66-67`, brief 2.1) | A manifest slice shorter than 25 ms (not in the planned datasets) | 1 frame of features. CAM++ then returns NaN, and the harness stops with `segment <i>: tract-campplus returned an embedding with L2 norm NaN` |
| Model load error → one line, exit 1 (`main.rs:66-67`, `main.rs:71-77`, plan 4.2) | Wrong `--model` path or a non-ONNX file | `<path>: <tract error chain>`, exit 1 |

Other failures (CLI, manifest, audio, NaN embeddings) are the harness's existing guards. `probe-tract` only maps their `Err` to the same one-line exit 1.

## Left out, and the result

- No `into_decluttered` fallback: `into_optimized` works with symbolic `T` on this model.
- No minimum-length gate. CAM++ returns NaN for 1-2 frames (under 720 samples, 45 ms; measured at 400/560 → NaN, 720 → finite). Such a clip stops the whole run with the harness's NaN error. Manifest utterances are 0.8 s or longer.
- No reading of ONNX metadata (`normalize_samples`, `feature_normalize_type`): preprocessing is fixed for this model. A different ONNX speaker model with other metadata would get features on the wrong scale without warning.
- No sparse mel weights: each frame does a dense 80 x 256 dot product (about 20 k multiply-adds). fbank time is not measured separately from inference.
- No batching or explicit threading: one utterance per `plan.run`.

## For the owner

- Binary size: +24.0 MiB over the stub (25.67 MB total) plus the 28.28 MB model. Per plan 4.3 there is no size cut-off; it is recorded for the Go/No-Go comparison. A smaller build needs workspace profile settings (`opt-level = "s"`, `codegen-units = 1`) in `probes/diarize-probe/Cargo.toml`, which this brief did not let me touch.
- The model lives only in my session scratchpad. The benchmark step needs it under `probes/diarize-probe/models/` (gitignored).
- sherpa-onnx's own runtime defaults (`snip_edges = false`, `high_freq = -400` → 7600 Hz, `sherpa-onnx/csrc/features.h:39,56`) differ from 3D-Speaker training. I followed training (torchaudio defaults: `snip_edges = true`, Nyquist 8000 Hz), which the brief allowed.

## Objections

- **Sample scale: [-1, 1], not `x * 32768` (brief 2.1 "Scale 확인").** I checked the scale as the brief asked, and the evidence points the other way for this model:
  - The `.onnx` file's own metadata (onnxruntime `custom_metadata_map`): `'normalize_samples': '1'`, `'feature_normalize_type': 'global-mean'`, `'framework': '3d-speaker'`.
  - sherpa-onnx `scripts/3dspeaker/export-onnx.py:150` sets `normalize_samples = 1` for all 3D-Speaker models. `sherpa-onnx/csrc/features.cc:92-98` multiplies by 32768 only when `normalize_samples` is false, which is the WeSpeaker case.
  - 3D-Speaker `speakerlab/bin/infer_sv.py:266` loads with `torchaudio.load` ([-1, 1]), and `processor.py:153` passes it to `Kaldi.fbank` unscaled.

  The choice matters in exactly the harness's padded pass. `harness::audio::pad_silence` (`harness/src/audio.rs:73-76`) pads with exact zeros, and those frames hit the `EPSILON` floor. On the `pad` clip, knf features at `x` vs `32768 x` differ by up to 14.1 log units after CMVN, and the two CAM++ embeddings have cosine **0.798**. On the same audio without zero padding the cosine is 0.999998. So `x * 32768` would distort the "padded" and "padded+trim" rows against what the model was trained on. I implemented [-1, 1] (`fbank.rs:9-12` documents it). Switching back is one multiplication in `log_mel` if you still want `x * 32768`.
