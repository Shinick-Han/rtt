[W2] M4 streaming STT completed on `feat/m4-stt`. Code commit `cb30cdd`.

Core: estimated 280, actual 836. Added: code 832 lines, tests 561 lines.
Physical Rust lines from `git diff --numstat f190b05 cb30cdd`. Production includes four original lines. Tests include the two-line module declaration.

## Delivered

OpenAI Realtime uses server VAD, correlates speech windows by item ID and sends 24 kHz PCM appends. Soniox sends raw 16 kHz PCM, replaces interim tokens and assigns the final language by non-whitespace character count. Both sources retain session-wide sentence IDs across reconnects and share audio gating, transport and billing. The unavailable source emits one status and waits for shutdown.

## Added guards

| Condition | Behavior and evidence |
|---|---|
| Three seconds of silence | Stops forwarding audio and retains up to 300 ms of pre-roll for the next utterance (`crates/rtt-stt/src/audio.rs:29`). |
| Idle close, active loss, rejected key | Waits for voice, retries with 1–15 s backoff, or waits for shutdown after HTTP 401/403 (`crates/rtt-stt/src/stream.rs:149`). |
| Write backpressure | Flushes the queued frame once. The 30.2 s fixture decodes 302 frames and reports 30,000 ms plus 200 ms (`crates/rtt-stt/src/tests.rs:373`). |
| Credential exposure | Redacts handshake errors and checks the handshake trace target before opening TCP (`crates/rtt-stt/src/ws.rs:41`). RTT's existing logger already filters this target (`crates/rtt-runtime/src/logging.rs:150`). |

## Verification

| Command | Result |
|---|---|
| `cargo fmt --check` | Passed |
| `cargo clippy -p rtt-stt --all-targets -- -D warnings` | Passed |
| `cargo test -p rtt-stt` | 16 passed, 0 failed, 0 ignored. All offline. |
| `node scripts/check-hangul.mjs` | Passed across 190 files |
| `pwsh -NoProfile -File scripts/check.ps1` | `ALL CHECKS PASSED`. Workspace tests had 1,173 passes, 0 failures and 18 ignored. |

Build output was the worktree's `target/`. The locked crate dependency tree contains zero `tokio` or `aws-lc-rs` packages.

## Left out

- Live provider calls and hardware capture. Provider acceptance and live transcription accuracy were not measured in this worktree.
- Manual OpenAI commits, semantic VAD and application wiring, per the W2 assignment.

## Objections

The 15 s handshake read timeout and blocking TCP connect can outlast the source shutdown budget (`crates/rtt-stt/src/ws.rs:48`). The source polls a handshake worker and exits on stop or audio-channel closure. An OS connect already in progress may finish afterward. The worker closes a resulting socket if its receiver has gone away (`crates/rtt-stt/src/stream.rs:91`).
