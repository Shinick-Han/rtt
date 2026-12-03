[W1] M4 base completed on `feat/m4-base`. Code commit `dc82331`.

Core: estimated 135, actual 267. Added: code 267 lines, tests 195 lines.
Physical additions from `git diff -U0 6a5a68d dc82331` include 241 production Rust lines and 26 manifest lines. The 195 test lines include updated version assertions. Other crates required 119 mechanical additions (6 production, 113 test). The generated lockfile added 386 lines and removed 2. Core stayed below the 405-line limit.

## Delivered

- Core v11 adds engine selection, an optional model override, speech windows, detected language and integer billing events. Session v9 exposes 320-sample mono frames. Legacy caption data and configuration round-trip with the original defaults.
- The meter resamples once per source frame and pairs chunks by capture timestamp. Its subscription persists across system-only/full switches. Speaker embedding still reads pure system output.
- The workspace includes the `rtt-stt` stub and its locked dependencies. The lockfile contains zero packages named `tokio` or `aws-lc-rs`.

## Added guards

| Condition | Result |
|---|---|
| Invalid STT setting | Field notice and default for that field (`crates/rtt-store/src/config.rs:82`). |
| Five unpaired frames | Releases the oldest frame alone and drops a late counterpart for that interval (`crates/rtt-audio/src/meter.rs:396`). |
| Full or disconnected channel | Drops the frame on overflow and releases a disconnected sender (`crates/rtt-audio/src/meter.rs:417`). |
| WebSocket Debug/Trace records | The logger filters the tungstenite target before formatting, including direct log calls (`crates/rtt-runtime/src/logging.rs:150`). |

## Verification

`pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1` exited 0 with `ALL CHECKS PASSED`. Fmt and clippy passed. Workspace tests: 1157 passed, 0 failed, 18 ignored. Version sync: 0.12.0. Hangul scan: 184 files clean. Dependency check: rtt-tui normal dependencies passed. Build output: `C:\Users\user\source\RTT\.worktrees\w1\target`.

The meter test verified 150 timestamped frames across three capture runs using synthetic 48 kHz rings, including sample values, clipping, microphone-only voice activity and pure system PCM.

## Left out

- Live provider connections, pipeline billing and Settings UI belong to later waves. Hardware and live-provider tests were not run.

## Objections

- The workspace excludes probes (`Cargo.toml:4`). Two constructors in `probes/mic-drill/src/main.rs:454` and seven test constructors starting at `probes/mic-drill-analyze/src/lib.rs:919` still require the two new optional fields. These paths are outside W1 ownership. Reported to the coordinator for the probe owner.
