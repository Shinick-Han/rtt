# W3 CLI Reply Coach

Wave 2 W3 is complete on `rtt/cli-coach-w3` at `c1f054c`.

Core: estimated 420, actual 457. Added: code 762 lines, tests 642 lines.

Measured Rust additions with `git diff --numstat 15e22ca..c1f054c -- crates/rtt-tui` and split mixed files at their test modules. Core includes the shared picker, reply divider, CLI and startup logic. The remaining production additions cover bindings, hints, routing, rendering, demo and fake backend. The test snapshot adds 263 Markdown lines separately. Builds used `C:\Users\user\source\RTT\.worktrees\cli-coach-w3\target\`. No manifest or lockfile changed.

## Scope and acceptance

- Live opens the shared picker with F6, c or the Korean keyboard alias, including Record only and open replies. API is available during discovery. Live shows up to eight items, supports mouse selection and refresh, and shows CLI mode and thinking state in the reply dock.
- Settings has 17 rows. Reply coach follows Reply model and works without an API key. The dropdown uses the existing item renderer, wheel and scrollbar. The keyboard and mouse tests reach the last of 35 synthetic sessions.
- Both pickers preserve the user's tool preference across Codex rows. Refresh follows the highlighted agent and ID. Tests cover all agents, 100 sessions, a 1×1 terminal, active selection and note-delete precedence, the simulated cancel command and Live save errors.
- The four launch flags accept separate and equals forms. The runtime resolver receives the selector once and the result goes to the shared backend before Settings starts (`crates/rtt-tui/src/runner.rs:1171-1195,1233-1239`). No configuration write occurs in that path.
- Existing fixed binding discovery reads the Live tables (`crates/rtt-tui/src/key_config.rs:645-652`). Tests cover F6, c and the Korean alias. Wider hint layouts show F6 Coach while shorter layouts preserve existing shortcuts.

## Added guards

| Guard | Ordinary trigger | User sees |
|---|---|---|
| Validate flag values, CLI agent and supported tool mode | Omit an agent or request Codex with no tools | A specific error and exit code 1 before terminal setup |
| Resolve before updating the shared target | Choose a missing session or directory | Startup error with the agent name, saved selection unchanged |
| Project Codex mode separately from explicit preference | Move past a Codex row or press t on it | Read-only for Codex, previous choice on other agents |
| Copy only the safe label | Choose a session with a private prompt title | The picker shows a preview and the backend receives the safe name |
| Modal key and mouse handling, viewport clipping, cancellation during loading | Close or resize a picker, scroll, click or press Esc while generating | The picker closes first, existing selection and note actions retain priority, and late lists leave closed pickers closed |
| Surface failed saves above older reply errors | Change coach after a failed reply and encounter a save failure | Live shows the failure and keeps the previous backend |

## Left out, and the result

- The picker has no ID entry box. Use `--reply-session` for an exact ID.
- No new runtime dependency, automatic retry or persistent launch setting was added. Explicit picker confirmation sends the save command.

## For the owner / Objections

- W2 integration remains necessary for live execution. This branch still has Wave 1 command stubs at `crates/rtt-session/src/settings.rs:1250` and `crates/rtt-pipeline/src/engine.rs:1820`, and status reads saved config at `crates/rtt-session/src/settings.rs:1409`. Real CLI turns, live discovery, process-tree termination, cost retention and disk rollback are unverified here. W3 uses the deterministic fake backend and checks the commands and resulting UI.
- The new row changed six lines across three Review captures. To respect report ownership, the full comparison at `crates/rtt-tui/tests/review_ui_tests.rs:879-900` uses `crates/rtt-tui/tests/fixtures/review-captures.md`. The historical `reports/W3-review-captures.md` remains unchanged.

## Verification

- `cargo fmt --all -- --check` and `git diff --cached --check` passed.
- `cargo clippy --workspace --all-targets -- -D warnings` passed.
- `cargo test -p rtt-tui` passed with 500 passed, 0 failed and 1 ignored.
- `cargo test --workspace` passed with 1,517 passed, 0 failed and 18 ignored across 120 result summaries.
- `scripts/check.ps1` finished with `ALL CHECKS PASSED`, including version, Hangul and dependency checks.
- Ran the debug binary with `--help`, `--reply-agent codex --reply-tools none` and `--reply-session=last` alone. Help listed all four flags. Each invalid invocation produced a one-line diagnostic and exit code 1.
