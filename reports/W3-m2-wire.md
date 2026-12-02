# W3-m2-wire — M2 Runtime Assembly, CLI `--vault` & Docs

Done: `M2-C6` and `M2-T6` are implemented on `rtt/w3-m2-wire` (code commit `0de5292`), the `M2-T7` worker checks pass (`scripts/check.ps1`, `cargo build --release -p rtt-tui`, `scripts/check-imports.ps1 target/release/rtt.exe`), and all edits stay inside the owned paths.

Core: estimated 65, actual 67 added production lines, 11 changed. Added: code 67 lines, tests 218 lines (183 in `context_assembly_tests.rs`, 35 in `cli.rs`) plus 23 mechanical literal lines (21 `vault_context: None` in `AssemblyConfig` literals, 2 `vault: None` in `CliArgs` test literals), README +9. Under the 195-line stop line.

Production lines by file (`git diff --numstat`): `crates/rtt-runtime/src/assembly.rs` +31/-4, `crates/rtt-tui/src/cli.rs` +21/-2 (production part), `crates/rtt-tui/src/runner.rs` +11/-3, `crates/rtt-tui/src/main.rs` +4/-2.

## What changed

- `assembly.rs`:
  - `AssemblyConfig::vault_context: Option<Arc<dyn VaultContextSource>>` (`assembly.rs:57`).
  - `build_obsidian_context_source(config, cli_vault)` (`assembly.rs:79`): `resolve_context_vault(cli_vault, &config.context_vault, &config.notes_export)`, then `ObsidianContextSource::system(vault, folder)` with the export `folder` when `notes_export` is `Obsidian` (`assembly.rs:85`). Construction runs no CLI (the adapter discovers the binary lazily).
  - `prepare_assembly` sets `vault_context` from `config.json` (`assembly.rs:134`); `start_gated_inner` chains `.with_vault_context(source)` when present (`assembly.rs:314`).
- `cli.rs`: `CliArgs::vault`; `--vault <name>` / `--vault=<name>` parsed at `cli.rs:202-208` through `parse_vault` (`cli.rs:248`, trimmed, blank -> `Empty value for --vault (vault name, or off)`; missing -> `Missing value for --vault (vault name, or off)`). `USAGE` and `help_text()` list it (`  --vault <name>   Obsidian vault for context ("off" to disable), this run only`, 79 columns).
- `runner.rs`: `TuiLaunchConfig::vault_override` (`runner.rs:222`); `run_tui_app` replaces `assembly_cfg.vault_context` with `build_obsidian_context_source(&assembly_cfg.config, Some(vault))` (`runner.rs:1163`). Only the in-memory source changes; `config.json` and `SettingsController` are not touched. The startup log line is now `prompt context (has_topic={}, glossary_entries={}, has_vault_context={})` (`runner.rs:1169`).
- `main.rs`: forwards `cli.vault` (`main.rs:109`) and logs `has_vault_override={}` (`main.rs:91`).
- `README.md`: new `### Obsidian vault context` under `## Context & Glossary`: vault priority (`--vault`, `context_vault`, export vault, `off`, chosen at launch), Vault Auto-Glossary (manual first, up to 15 vault terms per request, skipped note kinds), background FTS5 search (3 terms, 10 s) with top-match + one linked-note excerpts, and the one startup notice on missing CLI / unreadable vault.
- Tests: `vault_context: None` added to the 21 existing `AssemblyConfig { ... }` literals in `crates/rtt-runtime/tests/*.rs` and `crates/rtt-tui/tests/integration_tests.rs` (additions only).

## Tests added (M2-T6)

- `build_obsidian_context_source_follows_cli_config_and_export_vault_priority` (`context_assembly_tests.rs:168`): default config -> `None`; `--vault Work` -> source; Obsidian export -> source; `--vault OFF` over export -> `None`; `context_vault: "off"` over export -> `None`, but `--vault Work` still wins; `context_vault: "Work"` alone -> source. No CLI is run.
- `prepare_assembly_resolves_context_vault_and_cli_override_stays_in_memory` (`:192`): no `config.json` -> `None`; `{"context_vault": "Agent-Knowledge"}` -> source; applying `--vault off` the way `run_tui_app` does -> `None`, `config.context_vault` unchanged, `config.json` bytes unchanged.
- `vault_glossary_and_background_reach_translation_requests_through_assembly` (`:272`): `prepare_assembly` with `context_hint` + `glossary.json`, a fake `VaultContextSource` set on `AssemblyConfig`, real `AssembledRuntime::start_gated_with_prices` pipeline. The warm-up search gets `Stackbite`; the first translation request carries `topic`, glossary `[RTT (manual), Stackbite (vault, session-matched, promoted), Roadmap (vault)]` and the fake background excerpt.
- `cli.rs` `m2_t6_parses_vault_flag_and_rejects_missing_or_blank_values`: `--vault <name>` (trimmed), `--vault=off` with `--topic`, missing and three blank forms with exact messages, `help_text()` line, `USAGE` in the unknown-argument error.

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| `--vault` missing/blank value error (requested by the brief) | Runs `rtt --vault` or `rtt --vault=` | `Missing value for --vault (vault name, or off)` / `Empty value for --vault (vault name, or off)`, exit 1 |

No other check, fallback or state was added; vault resolution, notices and error handling live in `rtt-notes` / `rtt-pipeline` (W2).

## Left out, and the result

- Vault selection is resolved once at launch. Switching `Settings -> Notes -> Export to` to or from Obsidian mid-run changes vault context only on the next launch (README says "chosen at launch").
- No `F1 Settings` row or status indicator for the vault (plan section 7); the startup log line `has_vault_context=` and the startup notice are the only signals.
- No release smoke run against a real vault from this seat: M2-T7's `Agent-Knowledge` smoke check is the orchestrator's step.

## For the owner

- `build_obsidian_context_source` passes the export `folder` as the `Review/` exclusion even when `context_vault` / `--vault` points at a different vault than the export vault (`assembly.rs:85`, as the brief specifies). In that case notes under `<folder>/Review/` of the other vault are also left out of the glossary and background; nothing else changes.
- The end-to-end test emits its caption 100 ms after the fake search is called (`context_assembly_tests.rs:258`) because the background result reaches the pipeline only after `search_background` returns and nothing observable marks that point. 15 repeated runs passed (15/15, `cargo test -q -p rtt-runtime --test context_assembly_tests vault_glossary_and_background`).

## Objections

None.

## Verification

Build output: worktree default `target/` (`C:\Users\user\source\RTT\.worktrees\w4\target`).

1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1` -> exit code 0 (about 48 s). Step headers and node-step output, verbatim:

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
==> cargo test --workspace
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.12.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 176 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

   `cargo test --workspace` totals summed over all 111 `test result:` lines: 1109 passed, 0 failed, 17 ignored (all pre-existing). W2-m2-pipe reported 1098 passed; the difference is the 7 W2-m2-rag tests merged in between plus the 4 new tests here (3 runtime, 1 CLI). (The README wording was tightened after this run; `cargo fmt --all --check` and `node scripts/check-hangul.mjs` were re-run afterwards: `[check-hangul] no Hangul in 176 files`.)

2. `cargo build --release -p rtt-tui` -> exit 0, `Finished \`release\` profile [optimized] target(s) in 1m 27s`.

3. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check-imports.ps1 target\release\rtt.exe` -> exit 0; import list ends with `ADVAPI32.dll ... user32.dll, ws2_32.dll` (no new DLLs).

4. Release binary CLI smoke (prints and exits, no TUI): `rtt.exe --help` contains the `--vault` line; `rtt.exe --vault` -> exit 1 `Missing value for --vault (vault name, or off)`; `rtt.exe --vault=` -> exit 1 `Empty value for --vault (vault name, or off)`.

5. `git diff --stat` before the code commit:

```text
 README.md                                          |   9 +
 crates/rtt-runtime/src/assembly.rs                 |  35 +++-
 crates/rtt-runtime/tests/annot_assembly_tests.rs   |   1 +
 crates/rtt-runtime/tests/assembly_tests.rs         |   4 +
 crates/rtt-runtime/tests/compose_assembly_tests.rs |   1 +
 crates/rtt-runtime/tests/context_assembly_tests.rs | 186 ++++++++++++++++++++-
 crates/rtt-runtime/tests/gate_tests.rs             |   1 +
 crates/rtt-runtime/tests/keep_assembly_tests.rs    |   1 +
 crates/rtt-runtime/tests/r1_gate_ids_tests.rs      |   1 +
 crates/rtt-runtime/tests/speaker_gate_tests.rs     |   4 +
 crates/rtt-tui/src/cli.rs                          |  60 ++++++-
 crates/rtt-tui/src/main.rs                         |   6 +-
 crates/rtt-tui/src/runner.rs                       |  14 +-
 crates/rtt-tui/tests/integration_tests.rs          |   8 +
 14 files changed, 317 insertions(+), 14 deletions(-)
```

6. `git status -sb` after the code commit: `## rtt/w3-m2-wire`, clean.

7. Not run: `rtt` TUI against a real `bitefoundry-obsidian` vault (orchestrator's `Agent-Knowledge` smoke check), real OpenAI calls (requests checked through the fake translator).
