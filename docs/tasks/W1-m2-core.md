# W1-m2-core — M2 Shared Contracts & Config Loader (`w1-m2-core`)

Goal: Implement `M2-C1` (`rtt-core` `CONTRACT_VERSION = 9`, `PromptContext::background`, `VaultContextSource` trait, `Config::context_vault`) and `M2-C2` (`rtt-store` UTF-8 BOM strip in `parse_config_str` and `context_vault` parsing), plus compile-only `background: Vec::new()` updates so the entire workspace compiles cleanly before Wave 2 (`W2-m2-llm`, `W2-m2-rag`, `W2-m2-pipe`) runs in parallel.
Size: core about 35 lines of production code; stop and report if production code changes pass 105 lines (tests and mechanical `background: Vec::new()` compile updates excluded).
Don't: touch `format_prompt_context` logic in `rtt-llm`, write `rag.rs` in `rtt-notes`, wire scheduling in `rtt-pipeline`, or modify `rtt-runtime`/`rtt-tui`/`README.md`.
Done when: `M2-C1`, `M2-C2`, `M2-T1`, and `M2-T2` are implemented, `scripts/check.ps1` passes completely, and `reports/W1-m2-core.md` is written and committed on `rtt/w1-m2-core`.
Objections: one section in `reports/W1-m2-core.md`, with `file:line` evidence.

---

## Mandatory Reading

Before editing any file, read:
1. `docs/tasks/COMMON.md` (your owned paths below supersede the older W0-W4 table).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md` and follow it.
3. `docs/m2-obsidian-rag-plan.md` (especially `M2-C1`, `M2-C2`, `M2-T1`, `M2-T2`).

## Workspace & Git Rules

- Work only in `.worktrees/w1` on branch `rtt/w1-m2-core`.
- Verify `git rev-parse --show-toplevel` and `git branch --show-current` before making edits.
- Never commit to `main`, never push, never publish, never run `git worktree prune`.
- Never launch visible windows, steal focus, play audio, touch `%LOCALAPPDATA%\RTT\` or `Documents\RTT\`, or run external CLIs/network calls.
- Commit format: `w1: <summary>`.

## Owned Paths

- `crates/rtt-core/src/lib.rs`
- `crates/rtt-core/src/llm.rs`
- `crates/rtt-core/src/config.rs`
- `crates/rtt-core/src/notes.rs` (only update the `CONTRACT_VERSION` assertion test)
- `crates/rtt-store/src/config.rs`
- `crates/rtt-store/tests/store_tests.rs`
- Compile-only `background: Vec::new()` additions on existing `PromptContext` struct literals in:
  - `crates/rtt-llm/src/prompts.rs`
  - `crates/rtt-llm/src/client/pin_tests.rs`
  - `crates/rtt-pipeline/src/engine.rs`
  - `crates/rtt-pipeline/tests/context_feedback_tests.rs`
  - `crates/rtt-runtime/tests/context_assembly_tests.rs`
- `reports/W1-m2-core.md`

Do not modify any other file or change runtime behavior in `rtt-llm`, `rtt-pipeline`, or `rtt-runtime`.

## Tasks

### 1. `M2-C1`: Shared Contracts (`rtt-core`)
- Bump `CONTRACT_VERSION` from `8` to `9` in `crates/rtt-core/src/lib.rs`; update assertions in `crates/rtt-core/src/lib.rs` and `crates/rtt-core/src/notes.rs`.
- In `crates/rtt-core/src/llm.rs`:
  - Add `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub background: Vec<String>` to `PromptContext` and update `PromptContext::is_empty()` to check `self.background.is_empty()`.
  - Add `pub trait VaultContextSource: Send + Sync` with `fn load_glossary(&self) -> Vec<GlossaryEntry>;` and `fn search_background(&self, terms: &[String]) -> Vec<String>;`, with doc comments (`#![warn(missing_docs)]`). Re-export `VaultContextSource` from `crates/rtt-core/src/lib.rs`.
- In `crates/rtt-core/src/config.rs`: add `#[serde(default)] pub context_vault: String` defaulting to `String::new()`.
- Add `M2-T1` unit tests covering `CONTRACT_VERSION == 9`, `PromptContext::background` serde roundtrip / omit-when-empty / `is_empty()`, and `Config::context_vault` default/roundtrip.

### 2. `M2-C2`: Config Loader (`rtt-store`)
- In `crates/rtt-store/src/config.rs`:
  - In `parse_config_str`, strip an optional leading UTF-8 BOM (`raw.strip_prefix('\u{feff}').unwrap_or(raw)`) before `serde_json::from_str`.
  - Parse `"context_vault"` via `parse_trimmed_string_allow_empty`.
- Add `M2-T2` tests in `crates/rtt-store/tests/store_tests.rs` covering UTF-8 BOM in `config.json`, `context_vault` trimmed/default/invalid-type notice, and survival across `update_config_keys`.

### 3. Compile-Only `PromptContext` Literal Updates
- Add `background: Vec::new()` to existing `PromptContext { ... }` literals in the owned files above that do not already use `..PromptContext::default()`.

## Verification

Run and record exact output in `reports/W1-m2-core.md`:
1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`
2. `git diff --stat` and `git status -sb`

## Completion Report (`reports/W1-m2-core.md`)

Follow `anti-defensive-build` section 5 strictly:
1. First sentence: done or not.
2. `Core: estimated 35, actual M. Added: code X lines, tests Y lines.`
3. **Added guards** table.
4. **Left out, and the result**.
5. **For the owner** (objections/observations with `file:line`, if any).
6. Exact verification command results.

Commit your work on `rtt/w1-m2-core` and notify the coordinator via `stackbite-room report --to terminal_63c3904555ff3d0669895efe283be062 --state completed --message-file <short summary>`.
