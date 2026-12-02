# W1-m3p-harness — `probes/diarize-probe` shared evaluation harness

Done: the mini-workspace, `harness` crate and both compiling stubs are on `feat/m3p-harness` (code commit `3d3332f`). All four Done-when checks pass. **Over the size stop line:** harness production code is 484 code lines (567 physical lines at rustfmt defaults), above the 450-line stop line. I did not cut any section the brief lists; see Objections.

Core: estimated 150, actual 484. Added: code 484 lines (harness, blank and comment lines excluded; 567 physical) + 38 stub lines (2 x 19), tests 281 physical lines (9 tests).

Production lines by file (physical / code-only): `harness/src/lib.rs` 77 / 64, `harness/src/audio.rs` 94 / 79, `harness/src/eval.rs` 396 / 341, `probe-polyvoice/src/main.rs` 28 / 19, `probe-tract/src/main.rs` 28 / 19.

## What was built

- `probes/diarize-probe/Cargo.toml`: `[workspace]`, `resolver = "2"`, members `harness`, `probe-polyvoice`, `probe-tract`; `[profile.release] lto = true, strip = true`. The worktree's `.cargo/config.toml` `+crt-static` applies, because cargo reads config from parent directories.
- `probes/diarize-probe/.gitignore`: `target/ models/ fixtures/ *.onnx *.wav *.flac *.bin *.safetensors`.
- `harness/src/lib.rs`: `SpeakerEmbedder` (`lib.rs:9`), `CliArgs` (`lib.rs:16`), `parse_args` (`lib.rs:25`, `std::env::args`: `--model`, `--manifest`, `--pad-ms <u64>`, `-h`/`--help` prints usage and exits 0), `run_probe` (`lib.rs:50`): reads the manifest, resolves `file` against the manifest directory (absolute paths work too), numbers speakers in order of first appearance, loads all audio and then calls `eval::report`.
- `harness/src/audio.rs`: `load` (`audio.rs:12`). It reads FLAC (`claxon`) by the `.flac` extension and WAV (`hound`: int 8/16/24/32, f32) otherwise, averages the channels to mono, scales integer samples by `2^(bits-1)`, resamples to 16 kHz with linear interpolation (`audio.rs:56`) and cuts to `[start_ms, end_ms)`. It also has `pad_silence` (`audio.rs:73`) and `trim_silence` (`audio.rs:80`: 320-sample frame RMS > `max(peak_rms*0.05, 0.005)`, first..last loud frame + 40 ms each side, all-quiet → original).
- `harness/src/eval.rs`:
  - `embed_all` (`eval.rs:46`): one untimed warm-up on segment 0, then a timed `embed()` per segment, a NaN/Inf/`norm <= 1e-12` check and L2 normalisation.
  - Metrics: `eer` (`eval.rs:102`, min over candidate thresholds of `max(FAR, FRR)`, accept when cosine >= threshold), `round_robin` (`:120`), `online_cluster` (`:136`, centroid = normalised running sum), `mapped_accuracy` (`:160`, exact best one-to-one cluster→speaker mapping by DP over speaker subsets), `cluster_eval` (`:184`), `reid_scores` / `reid_rates` (`:199`, `:229`).
  - `report` (`eval.rs:267`) prints the five sections and the pad comparison: Summary (`:277`), Duration Buckets (`:282`; p50/p95 are nearest-rank, RTF = total warm latency / total audio length, EER shows `-` unless the bucket has both same- and different-speaker pairs), Cosine Separation with same-gender pairs (`:311`), Online Cosine Clustering (`:334`), Re-ID + Stranger FAR (`:347`), Padding (`:357`, raw / padded / padded+trim: EER and best online accuracy with its threshold).
  - Re-ID rules: with 4+ speakers the last-appearing speaker is the stranger. Every other speaker enrolls its first 3 utterances in manifest order, and the score is the max cosine over prototypes. An enrolled utterance counts toward `enrolled_top1%` when its best match is the right speaker and the score is >= the threshold. A stranger utterance counts toward `stranger_far%` when any prototype scores >= the threshold. With 2–3 speakers the stranger column shows `-`.
- `probe-polyvoice/src/main.rs`, `probe-tract/src/main.rs`: stubs that depend on `harness`. They call `parse_args` and `run_probe` with an embedder that always returns `Err("stub")`, then `eprintln!("stub")` and exit 2. See "For the owner" for why they call the harness.

Sample output (fake embedder, from `cargo test -p harness run_probe_reports -- --nocapture`):

```text
## Duration Buckets

| bucket | count | warm p50 / p95 / max (ms) | RTF | EER(%) |
|---|---:|---|---:|---:|
| short <1.8s | 8 | 0.1 / 0.1 / 0.1 | 0.000 | 0.0 |
| medium 1.8-3.5s | 5 | 0.2 / 0.2 / 0.2 | 0.000 | 0.0 |
| long >=3.5s | 4 | 0.3 / 0.3 / 0.3 | 0.000 | - |
| all | 17 | 0.1 / 0.3 / 0.3 | 0.000 | 0.0 |
...
## Padding (--pad-ms 500)

| pass | EER(%) | best online acc% (threshold) |
|---|---:|---:|
| raw | 0.0 | 100.0 (0.75) |
| padded | 0.0 | 100.0 (0.75) |
| padded+trim | 0.0 | 100.0 (0.75) |
```

## Tests (9, fake deterministic embedders)

- `audio::wav_stereo_44k_is_downmixed_resampled_and_sliced`: a 16-bit stereo 44.1 kHz ramp WAV (`hound`) → 16 000 mono samples; `250..750 ms` → 8 000 samples whose values match the interpolated ramp (±1e-3). A `start_ms` past the end gives the one-line error.
- `audio::flac_16bit_loads_as_scaled_mono`: a FLAC encoded in the test with `flacenc` (dev-dependency) loads with exact sample values.
- `audio::pad_and_trim_silence`: 500 ms padding on each side; trim keeps the tone + 640 samples each side; an all-quiet clip is unchanged.
- `eval::cosine_and_eer`: cosine of unit vectors; perfect separation → `Some((0.0, 0.7))`; overlap → 50.0; no different-speaker pairs → `None`.
- `eval::online_clustering_runs_round_robin_with_best_mapping`: round-robin order; thresholds 0.5 / 0.999 / -1.0 → (2 clusters, 100%) / (4, 50%) / (1, 50%); one-to-one mapping cases at 75%.
- `eval::reid_keeps_three_prototypes_and_measures_stranger_far`: 3 enrolled + 1 stranger → top-1 100%, FAR 50% at 0.75 and 0% at 0.85; with 3 speakers, no stranger (`None`).
- `eval::nan_and_zero_embeddings_fail_and_valid_ones_are_normalised`: NaN and zero vectors fail with `segment 0: fixed ...`; `[3, 4]` → `[0.6, 0.8]`.
- `tests::run_probe_reports_a_four_speaker_manifest_with_padding`: end to end with 17 temp WAV segments (4 speakers, relative paths, one `start_ms`/`end_ms` slice, `same_gender_pairs`) and `--pad-ms 500`.
- `tests::run_probe_rejects_an_empty_manifest`.

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Manifest read/parse error (`lib.rs:55-56`, brief) | Wrong `--manifest` path or malformed JSON | `<manifest>: <io/serde error>` |
| Empty `segments` (`lib.rs:58`, brief) | Manifest with no segments | `<manifest>: no segments` |
| Audio open/decode error (`audio.rs:16-36`, brief) | Wrong `file` path or a broken file | `<file>: <hound/claxon error>` |
| Empty slice (`audio.rs:49`) | `start_ms` past the end of the file, or `end_ms <= start_ms` | `<file>: no audio in the selected range` |
| NaN/Inf/zero-norm embedding (`eval.rs:56`, brief) | Model/preprocessing mismatch in a Wave 2 backend | `segment <i>: <backend> returned an embedding with L2 norm <x>` |
| CLI errors (`lib.rs:28-45`, brief) | Missing `--model`/`--manifest`, a flag without a value, unknown flag, non-numeric `--pad-ms` | One line + usage |

The probe binary decides the exit code; the stubs always exit 2.

## Left out, and the result

- No check that the embedding length equals `dim()`: a backend returning the wrong length gets cosines over the shorter vector.
- No validation of `same_gender_pairs` names: a misspelled name shows a `-` row.
- Linear resampling has no anti-alias filter: 44.1/48 kHz input aliases content above 8 kHz. Zeroth-Korean and LibriSpeech are 16 kHz FLAC, so the planned datasets are not resampled.
- The exact cluster mapping costs `clusters x 2^speakers x speakers`. That is instant for the 4-speaker manifests and becomes slow at about 20+ speakers in one manifest.
- Durations come from the slice that is embedded. Buckets follow the brief (`<1.8s`, `1.8-3.5s`, `>=3.5s`), so clips under 0.8 s are counted as short; the plan's `0.8–1.8s` lower bound is not separate.

## For the owner

- **Stubs link the harness.** A stub with only `eprintln!("stub")` would not link `harness`, so its size would not show what Wave 2 adds. These stubs call `parse_args` / `run_probe` with an always-failing embedder: the baseline `probe-polyvoice.exe` (467 456 bytes) includes `harness`, `hound`, `claxon` and `serde_json`, so a Wave 2 binary minus this baseline is the engine's own increment. Behaviour matches the brief: `stub` on stderr, exit 2.
- `probes/diarize-probe/Cargo.lock` is committed, as in the other probes. It is outside the brief's owned-path list. With a committed base, the two Wave 2 branches conflict only in the lock entries they add, and running `cargo update -w` after merging regenerates it.
- `flacenc = 0.5.1` (`default-features = false`, already approved in the root workspace) is a dev-dependency used only by the FLAC test. It is not in the release binary.

## Objections

- **Size estimate vs. the brief's feature list.** The ~150-line core in plan section 4.1 does not cover what brief section 2.4 asks for. Physical lines per part: two decoders + downmix + resample + slice (`audio.rs:12-70`, 59), pad/trim (`audio.rs:72-94`, 23), CLI + manifest load (`lib.rs:22-77`, 56), embedding pass (`eval.rs:44-72`, 29), EER/clustering/mapping/Re-ID metrics (`eval.rs:74-238`, 165), and five report sections + pad comparison (`eval.rs:240-396`, 157). Removing the pad comparison and pad/trim (about -61) and the same-gender table (about -9) still leaves about 500 physical lines. Getting under 450 means dropping clustering or Re-ID, which feed Go/No-Go G3/G4. I kept every section; please decide whether to accept the size or name a section to cut.

## Verification

Build output: mini-workspace default target `C:\Users\user\source\RTT\.worktrees\w1\probes\diarize-probe\target`. All commands were run inside `probes/diarize-probe` (rustc 1.99.1).

1. `cargo fmt --check` → exit 0, no output.
2. `cargo clippy --workspace --all-targets -- -D warnings` → `Finished \`dev\` profile [unoptimized + debuginfo] target(s)`, no warnings.
3. `cargo test --workspace` → `test result: ok. 9 passed; 0 failed; 0 ignored` (harness); 0 tests in each stub and in doc-tests.
4. `cargo build --release -p probe-polyvoice` → exit 0. `target/release/probe-polyvoice.exe` = **467 456 bytes** (stub linking the harness; release with `lto = true`, `strip = true`, `+crt-static`).
5. `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts\check-imports.ps1 probes\diarize-probe\target\release\probe-polyvoice.exe` → exit 0:

```text
api-ms-win-core-synch-l1-2-0.dll
KERNEL32.dll
ntdll.dll
```

6. Stub run: `probe-polyvoice.exe` (no args) → stderr `stub`, exit 2; `--model x --manifest nonexistent.json` → `stub`, exit 2.
7. `probe-tract`: built and tested in the workspace (debug) only. I did not build a release `probe-tract.exe`.
