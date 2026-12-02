# W3-m2-wire — M2 Runtime Assembly, CLI `--vault` & Docs (`w3-m2-wire`)

Goal: Implement `M2-C6` (`rtt-runtime` `build_obsidian_context_source` + `AssemblyConfig::vault_context`, `rtt-tui` one-shot `--vault <name|off>` CLI flag, and English `README.md` documentation) and `M2-T6`/`M2-T7` verification after Wave 2 merges.
Size: core about 65 lines of production code; stop and report if production code changes pass 195 lines (tests, `README.md`, and mechanical `vault_context: None` test literal updates excluded).
Don't: touch `rtt-core`, `rtt-store`, `rtt-llm`, `rtt-notes`, `rtt-pipeline`, `F1 Settings` layout, or `reports/W3-review-captures.md`; never persist `--vault` to `config.json`; never invoke real `bitefoundry-obsidian` during tests.
Done when: `M2-C6`, `M2-T6`, and `M2-T7` are implemented, `scripts/check.ps1`, `cargo build --release -p rtt-tui`, and `scripts/check-imports.ps1 target/release/rtt.exe` pass, and `reports/W3-m2-wire.md` is written and committed on `rtt/w3-m2-wire`.
Objections: one section in `reports/W3-m2-wire.md`, with `file:line` evidence.

---

## Mandatory Reading

Before editing any file, read:
1. `docs/tasks/COMMON.md` (your owned paths below supersede the older W0-W4 table).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md` and follow it.
3. `docs/m2-obsidian-rag-plan.md` (especially §2, `M2-C6`, `M2-T6`, `M2-T7`).

## Workspace & Git Rules

- Work only in `.worktrees/w5` on branch `rtt/w3-m2-wire` (branched from `main` after all Wave 2 branches merge).
- Verify `git rev-parse --show-toplevel` and `git branch --show-current` before making edits.
- Never commit to `main`, never push, never publish, never run `git worktree prune`.
- Never launch visible windows, steal focus, play audio, touch `%LOCALAPPDATA%\RTT\` or `Documents\RTT\`, or run external CLIs/network calls during tests.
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

Do not modify any other file.

## Tasks

### 1. `M2-C6`: `crates/rtt-runtime/src/assembly.rs`
- Add `pub vault_context: Option<Arc<dyn VaultContextSource>>` to `AssemblyConfig`.
- Add `pub fn build_obsidian_context_source(config: &Config, cli_vault: Option<&str>) -> Option<Arc<dyn VaultContextSource>>` using `rtt_notes::resolve_context_vault` and `rtt_notes::ObsidianContextSource::system` (passing the Obsidian export folder when `config.notes_export` is `NotesExport::Obsidian { folder, .. }`).
- In `prepare_assembly`, set `vault_context: build_obsidian_context_source(&loaded.config, None)`.
- In `AssembledRuntime::start_gated_inner`, if `let Some(source) = cfg.vault_context`, chain `.with_vault_context(source)` onto `PipelineDeps::production(...)`.
- Update existing `AssemblyConfig { ... }` literals in `crates/rtt-runtime/tests/*.rs` and `crates/rtt-tui/tests/integration_tests.rs` with `vault_context: None`.

### 2. `M2-C6`: `crates/rtt-tui/src/{cli,runner,main}.rs`
- In `cli.rs`:
  - Add `pub vault: Option<String>` to `CliArgs`; parse `--vault <name>` and `--vault=<name>` (trimmed non-empty; return plain error on missing or blank value).
  - Update `USAGE` and `help_text()` (`  --vault <name>   Obsidian vault for context ("off" to disable), this run only`).
- In `runner.rs` & `main.rs`:
  - Add `pub vault_override: Option<String>` to `TuiLaunchConfig` and forward `cli.vault` from `main.rs` (add `has_vault_override={}` to startup `log::info!`).
  - In `run_tui_app`, if `let Some(ref vault) = launch.vault_override`, replace `assembly_cfg.vault_context = build_obsidian_context_source(&assembly_cfg.config, Some(vault))` in memory only (never saved to `config.json`).
  - Add `has_vault_context={}` to the existing `prompt context (...)` `log::info!` line.

### 3. `M2-C6`: `README.md`
- Extend `## Context & Glossary` concisely (English/ASCII, passing `scripts/check-hangul.mjs`) to document Obsidian AutoRAG (`context_vault` in `config.json`, automatic reuse of Obsidian export vault, one-shot `rtt --vault <name|off>`, Vault Auto-Glossary, background FTS5 + 1-hop notes, and silent M1-only fallback when `bitefoundry-obsidian` is absent).

### 4. `M2-T6`: Integration & CLI Tests
- In `crates/rtt-runtime/tests/context_assembly_tests.rs`, add tests verifying:
  - `build_obsidian_context_source` returns `None`/`Some` for `"off"`, empty + `NotesExport::Off`, empty + `NotesExport::Obsidian`, explicit `context_vault`, and CLI override (without writing `config.json`).
  - Injecting a fake `VaultContextSource` into `AssemblyConfig` delivers both vault glossary and retrieved background excerpts into dispatched translation requests through `AssembledRuntime::start_gated_with_prices`.
- In `crates/rtt-tui/src/cli.rs`, add unit tests covering `--vault <name>`, `--vault=off`, missing/blank errors, and `help_text()`.

## Verification

Run and record exact output in `reports/W3-m2-wire.md`:
1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`
2. `cargo build --release -p rtt-tui`
3. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check-imports.ps1 target\release\rtt.exe`
4. `git diff --stat` and `git status -sb`

## Completion Report (`reports/W3-m2-wire.md`)

Follow `anti-defensive-build` section 5 strictly:
1. First sentence: done or not.
2. `Core: estimated 65, actual M. Added: code X lines, tests Y lines.`
3. **Added guards** table.
4. **Left out, and the result**.
5. **For the owner** (objections/observations with `file:line`, if any).
6. Exact verification command results (including `check-imports.ps1` DLL list).

Commit your work on `rtt/w3-m2-wire` and notify the coordinator via `stackbite-room report --to terminal_63c3904555ff3d0669895efe283be062 --state completed --message-file <short summary>`.
