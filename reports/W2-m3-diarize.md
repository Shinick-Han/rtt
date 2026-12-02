# W2-m3-diarize: `crates/rtt-diarize` (polyvoice 1.0 embedder + SHA-256 on-demand model loader)

**Done.** `crates/rtt-diarize` implements `rtt_core::SpeakerEmbedder` with polyvoice 1.0 `ResNet34Native` (`embedder-native` only, no ONNX Runtime) and downloads `resnet34_int8.onnx` once into `<models_dir>` with SHA-256 verification. fmt, clippy `-D warnings` and `cargo test -p rtt-diarize` pass; a manual live run downloaded the real model from GitHub, loaded it and embedded audio; the release test binary imports no dynamic CRT DLL. Code commit `81ee667` on `feat/m3-diarize`.

Core: estimated 130, actual 141. Added: code 141 lines (`src/lib.rs`, 181 physical lines; blank, comment and doc lines excluded) + 12-line crate `Cargo.toml` + 5 lines in root `Cargo.toml`, tests 128 lines (`src/tests.rs`).

Build output: `target/` in this worktree (`target/debug` kept; `target/release` removed after the checks below).

## What was built

- Root `Cargo.toml` `[workspace.dependencies]`: `polyvoice = { version = "1", default-features = false, features = ["embedder-native"] }`, `sha2 = "0.10"`, `rtt-diarize = { path = "crates/rtt-diarize" }`. No other line changed.
- `crates/rtt-diarize/Cargo.toml`: `log`, `polyvoice`, `rtt-core`, `sha2`, `ureq` (all `workspace = true`; `ureq` carries `platform-verifier`).
- `crates/rtt-diarize/src/lib.rs` (`#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`):
  - `MODEL_FILE_NAME`, `MODEL_URL`, `MODEL_SHA256`, `MODEL_DISPLAY_SIZE_MB` exactly as in the brief.
  - `PolyVoiceEmbedder::new(models_dir)`, `with_source(models_dir, url, expected_sha256)`, `model_path()`; state `net: OnceLock<ResNet34Native>` + `init_lock: Mutex<()>`.
  - Private `net()` (`lib.rs:68`): fast path `OnceLock::get`; else take `init_lock` (`:75`), re-check, download when `model_path` is not a file (`:80`), `ResNet34Native::from_onnx_path` (`:84`), `get_or_init` (`:86`). `warm_up` (`:91`) is `net().map(|_| ())`; `embed` (`:99`) calls `net()?` (so it warms up on first use), `Embedder::embed`, then `l2_normalized`.
  - `is_model_cached` (`:95`): `model_path().is_file()`.
  - `l2_normalized` (`:108`): fails unless every element is finite and the norm is `> 1e-12`, then divides by the norm.
  - `download_and_verify` (`:119`): creates `models_dir`, streams to `<path>.part` while hashing (`fetch_to`, `:145`), compares the lowercase hex digest case-insensitively (`:132`), removes `.part` on any failure (`:137`), renames `.part` to `path` (`:141`).
  - `fetch_to`: `ureq::Agent` with `timeout_global(60 s)` (`:147`), `RootCerts::PlatformVerifier` (`:150`), default redirects (GitHub release URLs redirect), body read through `into_with_config().limit(20 MiB)` (`:160`).
- Error strings returned to the caller (pipeline prefixes `Speaker separation unavailable: `): `speaker model download failed: <ureq error>`, `speaker model checksum mismatch (expected <hex>, got <hex>)`, `cannot create|write|save <path>: <io error>`, `cannot load speaker model: <polyvoice error>`, `speaker embedding failed: <polyvoice error>`, `speaker embedding is empty or not a number`.

## Verification (this worktree, after commit `81ee667`)

| check | result |
|---|---|
| `cargo fmt --check` | exit 0 |
| `cargo clippy -p rtt-diarize --all-targets -- -D warnings` | exit 0, no warnings |
| `cargo test -p rtt-diarize` | exit 0: 7 passed, 1 ignored (the live test), 0 network calls |
| `cargo test -p rtt-diarize --release -- --ignored` (run once by hand) | exit 0, 1 passed in 1.53 s: `PolyVoiceEmbedder::new(<temp dir>)` downloaded the real `MODEL_URL` (GitHub redirect + platform verifier), SHA-256 matched, model loaded, a 1 s 150 Hz tone gave a 256-d vector with norm 1 within 1e-4; temp dir removed |
| `pwsh -File scripts/check-imports.ps1 target\release\deps\rtt_diarize-f38bd409736dd39e.exe` (the release test binary above, built with the repo's `+crt-static` rustflags) | exit 0. Imports: `ADVAPI32.dll`, `api-ms-win-core-synch-l1-2-0.dll`, `bcrypt.dll`, `bcryptprimitives.dll`, `crypt32.dll`, `kernel32.dll`, `ntdll.dll`, `USERENV.dll`, `WS2_32.dll`. No `VCRUNTIME140*`, `MSVCP140`, `api-ms-win-crt-*` or `onnxruntime.dll` |
| `node scripts/check-hangul.mjs` | exit 0 |
| `cargo check --workspace --all-targets` | exit 0 (the `Cargo.lock` change does not break other crates) |

Offline tests (`src/tests.rs`, local `TcpListener` HTTP server on 127.0.0.1):

- `download_with_matching_sha256_writes_model_file`: 200 + matching (upper-case) digest -> file holds the body, no `.part` left.
- `download_with_wrong_sha256_removes_part_file`: 200 + HTML body -> `Err` containing `checksum mismatch`, neither file nor `.part` exists.
- `download_http_404_is_an_error`: 404 -> `Err` containing `404`, nothing written.
- `is_model_cached_follows_the_model_file`: empty dir `false`, after writing the file `true`; `model_path` is `dir/resnet34_int8.onnx`.
- `corrupt_cached_model_fails_cleanly_without_download`: garbage bytes in the cached file -> `warm_up` returns `Err("cannot load speaker model: ...")` without panicking and without touching the (unroutable) URL; `embed` also returns `Err`.
- `l2_normalized_rejects_nan_and_zero_vectors`: `[3, 4]` -> `[0.6, 0.8]`; zero, NaN and infinity vectors -> `Err`.
- `embedder_is_send_and_sync`.
- `real_model_downloads_and_embeds` (`#[ignore]`, run on demand only, see above).

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| SHA-256 check of the download (`lib.rs:132`, brief + plan K2) | First run behind a captive portal or proxy that returns an HTML page, or a cut download | `.part` deleted; one `Speaker separation unavailable: speaker model checksum mismatch ...` notice; Them/Me mode continues; next launch retries |
| 20 MiB body cap (`lib.rs:33`, `:160`, brief) | Same proxy/error page that streams without end | Download error notice instead of an endless write |
| 60 s whole-request timeout (`lib.rs:31`, `:147`, brief) | Network stalls during the first-run download | `speaker model download failed: timeout ...` notice |
| `.part` removed on every failure (`lib.rs:137`) | Same as above | No stray partial file in `models\`; the next attempt starts clean |
| Finite and non-zero norm check (`lib.rs:110`, brief) | None observed; polyvoice already L2-normalises. Brief requirement | That sentence gets no speaker label |
| `init_lock` around download + load (`lib.rs:75`, brief) | Pipeline calls `warm_up` at start and `embed` for the first closed sentence while the download is still running | One download; the second caller waits and reuses the loaded model |

## Left out, and the result

- **No re-download of a cached file that fails to load.** Only a file damaged after its verified download reaches this; `warm_up` then fails at every launch with `cannot load speaker model: ...` until the user deletes `%LOCALAPPDATA%\RTT\models\resnet34_int8.onnx`.
- **No SHA-256 re-check of the cached file at load.** Load stays at polyvoice's ~39 ms; the file was verified when it was downloaded.
- **No explicit remove-before-rename** (brief 2.2 step 3). `std::fs::rename` already replaces an existing destination on Windows (`MoveFileExW` with `MOVEFILE_REPLACE_EXISTING`) and Unix, and the download only runs when the file is missing.
- **No retry, backoff, resume or progress bar.** A failed download is attempted again on the next `warm_up` / `embed` call (per plan: next launch).
- **No `.proxy(None)`** (unlike `rtt-llm/src/transport.rs:147`). ureq's default reads `HTTPS_PROXY` / `NO_PROXY`, so a corporate proxy works for this public, hash-checked file; no secret is sent.
- **No test for the 20 MiB cap.** It needs a >20 MiB local body; the cap is ureq's own `BodyWithConfig::limit`.
- **No `embed_batch`, no `ort`/`infer`/`download` polyvoice features** (brief).

## Objections

1. **The 60 s timeout covers the whole download** (`lib.rs:31`, `:147`). Below about 110 KB/s (6.45 MiB / 60 s) the download always times out, so that user never gets speaker separation. Kept as the brief says; suggest 300 s if slow links matter.
2. **`Cargo.lock` re-resolved one existing edge.** Besides adding 28 packages (`polyvoice`, `polyvoice-kernels`, `rten-*`, `rustfft`, `ndarray`, `rayon`, `tracing`, ...) and `rtt-diarize`, cargo switched `rustls-platform-verifier 0.7.1`'s `windows-sys` from `0.52.0` to `0.61.2` (the only `-` line in the lock diff). `cargo check --workspace --all-targets` passes. If W2-m3-audio or W2-m3-pipe also change the lock, take either side and run `cargo check --workspace` to regenerate.
3. **`rtt.exe` import check belongs to W3.** `rtt-diarize` is not linked into `rtt-tui` yet; the check above is on this crate's release test binary. W3 should run `scripts/check-imports.ps1` on `rtt.exe` after wiring.
