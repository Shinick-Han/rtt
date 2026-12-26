# W2 CLI Reply Coach

Wave 2 W2 is complete on `rtt/cli-coach-w2` in implementation commit `96a8fb3`.

Core: estimated 350, actual 361. Added: code 479 lines, tests 611 lines.

Counts use `git diff --numstat 15e22ca..96a8fb3 -- crates` with test modules and test hunks separated. The core includes the Win32 implementation after imports (223 lines), pipeline actions and handlers after imports (46), and settings commands, generation, status and worker handling (92). Production additions include 477 Rust lines and two Windows feature lines. No new crates or lockfile changes. Builds used `C:\Users\user\source\RTT\.worktrees\cli-coach-w2\target\`.

## Scope and acceptance

All four W2 work items from [the approved plan](../docs/cli-reply-coach-plan.md#9-execution-waves--zero-overlap-file-ownership) are complete.

- The Windows spawner uses the existing `windows` 0.62.2 bindings. A local Rust child checked UTF-8 input through EOF, quoted and empty arguments, working directory, inherited variables and a child-only override. The termination test opened wait-only process handles for two live PIDs before stopping each tree. Both processes signaled within one shared two-second deadline for explicit termination and again for drop (`crates/rtt-runtime/src/process_tree.rs:380`).
- Pipeline tests cover CLI without a key, the API missing-key latch, cost and daily rollover, cancellation and stale results. The manual worker test switches to API after dispatch and before execution, then verifies the original CLI session reaches the worker (`crates/rtt-pipeline/tests/cli_reply_coach_tests.rs:253`).
- Settings tests verify off-thread discovery, cancellation, stale rows, concrete session validation and persistence. Making `config.json` a directory forced a save failure and left the active selection unchanged (`crates/rtt-session/tests/settings_tests.rs:1833`).
- Startup resolution and discovery use the Windows spawner. Settings and both pipeline interfaces share the router selection. A one-shot override reached settings and the router without writing a config file (`crates/rtt-runtime/src/app.rs:463`).

## Added guards

| Guard | Ordinary trigger | User sees |
|---|---|---|
| Suspended launch, job assignment before resume, termination on failure and job close | Start, cancel or quit during a CLI turn | Startup fails before sending input if the child cannot be managed. Cancellation stops descendants too. |
| Clear inheritance on parent pipe ends and allow only the three child handles | Run discovery and a reply concurrently | Each child receives EOF independently. |
| Reject embedded NUL in Win32 strings | A process argument contains a NUL | Launch fails before Windows can truncate the argument. |
| Capture one target per accepted request, retain the existing single-flight and job ID checks | Switch, cancel or request again during generation | No duplicate dispatch or late reply replacing the next one. |
| API-only availability and usage accounting | Use a CLI session with no key or after paid API work | CLI replies remain available. API charges and missing-key behavior are preserved. |
| Cancel superseded discovery and check the generation when polling | Refresh, close settings or quit | Old results are discarded. A disconnected worker produces a listing error. |
| Validate concrete ID, Pi path and supported tool mode, then save before activation | Select a coach or encounter a disk write error | Invalid or unsaved choices leave the previous coach active. |

## Left out, and the result

- No automatic turn retries, discovery caps or new timeouts. The user controls another attempt or cancellation.
- The portable fallback delegates to `StdProcessSpawner`, which stops the direct child. Non-Windows execution was unverified.
- Tests used local child processes and fakes. No paid turns or live StackBite listing ran. The parallel W3 picker and flag work is outside W2.

## For the owner / Objections

No blocking objections or open questions. The handle allowlist at `crates/rtt-runtime/src/process_tree.rs:194-242` isolates concurrent launches. The router uses the existing fields at `crates/rtt-runtime/src/assembly.rs:389-392`. Both `AssemblyConfig` and `PipelineDeps` retain their original shape.

## Verification

- `cargo fmt --all -- --check` and `cargo clippy --workspace --all-targets -- -D warnings` passed.
- `cargo test -p rtt-pipeline -p rtt-session -p rtt-runtime` passed with 446 passed, 0 failed and 1 ignored.
- `cargo test --workspace` passed with 1,516 passed, 0 failed and 18 ignored. Counts sum Cargo test summaries. All 13 added tests passed, including the Windows child helper.
- `scripts/check.ps1` finished with `ALL CHECKS PASSED`, including version, Hangul and dependency checks.
