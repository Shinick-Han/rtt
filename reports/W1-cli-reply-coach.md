# W1 CLI Reply Coach

Wave 1 implementation is complete on `rtt/cli-coach-w1` at `72fad53`, including the approved plan and contracts in `3db9103`.

Core: estimated 700, actual 1,113. Added: code 1,479 lines, tests 986 lines.

Measured Rust additions with `git diff --numstat acbab53..72fad53 -- crates`, separating test modules and test-only hunks. Core counts the two CLI modules through their production sections and the prompt changes, including process ownership and policy checks. No Cargo manifest or lockfile changed. Builds used `C:\Users\user\source\RTT\.worktrees\cli-coach-w1\target\`.

## Scope and acceptance

- Completed [Wave 1](../docs/cli-reply-coach-plan.md#9-execution-waves--zero-overlap-file-ownership). Contracts are now 13 and 11. Store tests cover API and CLI round trips, unsupported mode, invalid ID, missing Pi path and field-level fallback.
- Discovery fixtures exercise a 65-session Codex tree, Claude head and tail, Pi header replacement, OpenCode list and export, exact live-seat pinning, missing IDs, duplicate rows and relative working directories. The StackBite adapter was exercised only by a fake spawner.
- Streaming tests cover all four agents, Pi retry recovery and abort, final-step selection, empty results, template gating and API routing without a key. A Rust subprocess consumed multiline UTF-8 input to EOF and produced over 130 KB of stderr. Tests exercised cancellation before spawn, with a blocked input pipe and after output EOF.
- With an isolated temporary profile, OpenCode `debug agents --standalone` showed the intended deny rule, read-only allowances and environment-file exclusions. The list command returned a JSON array. No paid model calls or user session fixtures were used.

## Added guards

| Guard | Ordinary trigger | User sees |
|---|---|---|
| Configuration validation and safe labels | Loading a stale selection or saving a prompt-titled row | An invalid selection defaults to API with a notice. Only a folder or role is used for the persisted label. |
| Shared backend lock and explicit request target | Switching coach between turns | The router can use the captured selection independently of API availability. |
| Exact ID, directory, Pi file/header and OpenCode export checks | Choosing among sessions or moving a project | A verified target or an actionable failure before sending the prompt. Only matching live seats are pinned. |
| Tool policy and direct executable resolution | Choosing a CLI or npm installation | Unsupported Codex No-tools mode and unrecognized shims fail plainly. |
| Stdin-only prompt, concurrent pipes, cancellation and classified diagnostics | A CLI is slow, verbose or fails | Responsive cancellation and single-line errors without echoed transcripts or stderr. |
| Completion and strict template checks | Tool commentary, interrupted output or free-form prose | Only completed answers succeed. Prose remains intact and empty answers fail. |

## Left out, and the result

- The portable spawner stops the direct child (`crates/rtt-llm/src/cli_reply.rs:73`). Wave 2 owns Windows Job Object termination and runtime wiring.
- Cancel and settings commands remain compile bridges (`crates/rtt-pipeline/src/engine.rs:1820`, `crates/rtt-session/src/settings.rs:1250`). Picker, flags, cost accounting and end-to-end live turns await Wave 2.
- No automatic retries, CLI execution deadlines or local session count caps were added. The OpenCode list uses the specified `-n 100000`.

## For the owner / Objections

No blocking objections. Adding `reply_backend` to `SettingsStatus` increases the size of `ModelPickerUpdateResult::Applied` (`crates/rtt-tui/src/screens/settings/model_picker.rs:42`). A documented Clippy expectation on the picker module (`crates/rtt-tui/src/screens/settings/mod.rs:7`) preserves its existing public result type and Wave 1 file ownership.

## Verification

- `cargo fmt --all -- --check` passed.
- `cargo clippy --workspace --all-targets -- -D warnings` passed.
- `cargo test --workspace` passed. Summing the 120 test summaries gave 1,503 passed, 0 failed, 18 ignored. All 24 new tests passed.
- `scripts/check.ps1` finished with `ALL CHECKS PASSED`, including version, Hangul and crate dependency checks.
