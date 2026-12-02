# W3-m2-wire — M2 Runtime Assembly, CLI `--vault` & Docs (`w3-m2-wire`)

Goal: Implement `M2-C6` (`rtt-runtime` `build_obsidian_context_source` + `AssemblyConfig::vault_context`, `rtt-tui` one-shot `--vault <name|off>` CLI flag, and English `README.md` docs) and `M2-T6`/`M2-T7` verification after Wave 2 merges.
Size: core about 65 lines of production code; stop and report if production code changes pass 195 lines (tests, `README.md`, and mechanical `vault_context: None` test literal updates excluded).
Don't: touch `rtt-core`, `rtt-store`, `rtt-llm`, `rtt-notes`, `rtt-pipeline`, `F1 Settings` layout, or `reports/W3-review-captures.md`; never persist `--vault` to `config.json`; never run external CLIs in tests.
Done when: `M2-C6`, `M2-T6`, and `M2-T7` pass, `scripts/check.ps1`, `cargo build --release -p rtt-tui`, and `scripts/check-imports.ps1 target/release/rtt.exe` pass, and `reports/W3-m2-wire.md` is committed on `rtt/w3-m2-wire`.
Objections: one section in `reports/W3-m2-wire.md`, with `file:line` evidence.

---

## Mandatory Reading

1. `docs/tasks/COMMON.md` (owned paths below supersede the older W0-W4 table).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md`.
3. `docs/m2-obsidian-rag-plan.md` (§2, `M2-C6`, `M2-T6`, `M2-T7`).

## Workspace & Git Rules

- Work only in `.worktrees/w4` on branch `rtt/w3-m2-wire` (branched from `main` after Wave 2 merges). Verify `git rev-parse --show-toplevel` and `git branch --show-current` first.
- Never commit to `main`, push, publish, or run `git worktree prune`.
- Commit format: `w3: <summary>`.

## Owned Paths

- `crates/rtt-runtime/src/assembly.rs`
- `crates/rtt-runtime/tests/*.rs`
- `crates/rtt-tui/src/cli.rs`
- `crates/rtt-tui/src/runner.rs`
- `crates/rtt-tui/src/main.rs`
- `crates/rtt-tui/tests/integration_tests.rs`
- `README.md`
- `reports/W3-m2-wire.md`

Do not edit any other file.

## Tasks

### 1. `M2-C6`: `crates/rtt-runtime/src/assembly.rs`
- Add `pub vault_context: Option<Arc<dyn VaultContextSource>>` to `AssemblyConfig`.
- Add `pub fn build_obsidian_context_source(config: &Config, cli_vault: Option<&str>) -> Option<Arc<dyn VaultContextSource>>` using `rtt_notes::resolve_context_vault` and `rtt_notes::ObsidianContextSource::system` (passing the Obsidian export folder when `config.notes_export` is `NotesExport::Obsidian { folder, .. }`).
- In `prepare_assembly`, set `vault_context: build_obsidian_context_source(&loaded.config, None)`.
- In `AssembledRuntime::start_gated_inner`, if `let Some(source) = cfg.vault_context`, chain `.with_vault_context(source)`.
- Update existing `AssemblyConfig { ... }` literals in `crates/rtt-runtime/tests/*.rs` and `crates/rtt-tui/tests/integration_tests.rs` with `vault_context: None`.

### 2. `M2-C6`: `crates/rtt-tui/src/{cli,runner,main}.rs`
- In `cli.rs`: add `pub vault: Option<String>` to `CliArgs`; parse `--vault <name>` and `--vault=<name>` (trimmed non-empty; error on missing/blank value); update `USAGE` and `help_text()` (`  --vault <name>   Obsidian vault for context ("off" to disable), this run only`).
- In `runner.rs` & `main.rs`: add `pub vault_override: Option<String>` to `TuiLaunchConfig`, forward `cli.vault` from `main.rs` (log `has_vault_override={}`), apply in `run_tui_app` via `build_obsidian_context_source(&assembly_cfg.config, Some(vault))` in memory only (never saved to `config.json`), and include `has_vault_context={}` in `run_tui_app`'s startup `prompt context (...)` log line.

### 3. `M2-C6`: `README.md`
- Extend `## Context & Glossary` concisely (English/ASCII) to document Obsidian AutoRAG (`context_vault` in `config.json`, automatic reuse of Obsidian export vault, one-shot `rtt --vault <name|off>`, Vault Auto-Glossary, background FTS5 + 1-hop context, and startup notice when `bitefoundry-obsidian` is missing or the vault is invalid).

### 4. `M2-T6`: Integration & CLI Tests
- In `crates/rtt-runtime/tests/context_assembly_tests.rs`, cover `build_obsidian_context_source` resolution cases (without modifying `config.json`) and end-to-end delivery of fake `VaultContextSource` glossary + background excerpts through `AssembledRuntime::start_gated_with_prices`.
- In `crates/rtt-tui/src/cli.rs`, add tests for `--vault <name>`, `--vault=off`, missing/blank errors, and `help_text()`.

## Verification & Report

Run:
1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`
2. `cargo build --release -p rtt-tui`
3. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check-imports.ps1 target\release\rtt.exe`
4. `git diff --stat` and `git status -sb`

Write `reports/W3-m2-wire.md` following `anti-defensive-build` §5, commit on `rtt/w3-m2-wire`, and notify `terminal_63c3904555ff3d0669895efe283be062` via `stackbite-room report`.
