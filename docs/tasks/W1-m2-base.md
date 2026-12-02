# W1-m2-base — M2 Shared Contracts, Config Loader & Prompt Section (`w1-m2-base`)

Goal: Implement `M2-C1` (`rtt-core` `CONTRACT_VERSION = 9`, `PromptContext::background`, `VaultGlossaryLoad`, `VaultContextSource`, `Config::context_vault`), `M2-C2` (`rtt-store` UTF-8 BOM strip and `context_vault` parsing), and `M2-C3` (`rtt-llm` `MAX_PROMPT_CONTEXT_CHARS = 3_200` and `Vault background:` section in `format_prompt_context`), keeping the workspace compiling before Wave 2 (`W2-m2-rag` and `W2-m2-pipe`) runs in parallel.
Size: core about 55 lines of production code; stop and report if production code changes pass 165 lines (tests and mechanical `background: Vec::new()` compile updates excluded).
Don't: touch `rtt-notes`, wire scheduling in `rtt-pipeline`, or edit `rtt-runtime`/`rtt-tui`/`README.md`; don't alter base prompt wording or change byte-identical output when `background` is empty.
Done when: `M2-C1`, `M2-C2`, `M2-C3`, and `M2-T1`..`M2-T3` pass, `scripts/check.ps1` passes, and `reports/W1-m2-base.md` is committed on `rtt/w1-m2-base`.
Objections: one section in `reports/W1-m2-base.md`, with `file:line` evidence.

---

## Mandatory Reading

1. `docs/tasks/COMMON.md` (owned paths below supersede the older W0-W4 table).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md`.
3. `docs/m2-obsidian-rag-plan.md` (`M2-C1`, `M2-C2`, `M2-C3`, `M2-T1`..`M2-T3`).

## Workspace & Git Rules

- Work only in `.worktrees/w1` on branch `rtt/w1-m2-base`. Verify `git rev-parse --show-toplevel` and `git branch --show-current` first.
- Never commit to `main`, push, publish, or run `git worktree prune`.
- Commit format: `w1: <summary>`.

## Owned Paths

- `crates/rtt-core/src/lib.rs`
- `crates/rtt-core/src/llm.rs`
- `crates/rtt-core/src/config.rs`
- `crates/rtt-core/src/notes.rs` (only update the `CONTRACT_VERSION` assertion)
- `crates/rtt-store/src/config.rs`
- `crates/rtt-store/tests/store_tests.rs`
- `crates/rtt-llm/src/prompts.rs`
- `crates/rtt-llm/src/client/pin_tests.rs`
- Compile-only `background: Vec::new()` additions on existing `PromptContext` literals in:
  - `crates/rtt-pipeline/src/engine.rs`
  - `crates/rtt-pipeline/tests/context_feedback_tests.rs`
  - `crates/rtt-runtime/tests/context_assembly_tests.rs`
- `reports/W1-m2-base.md`

Do not edit any other file.

## Tasks

### 1. `M2-C1`: Shared Contracts (`rtt-core`)
- Bump `CONTRACT_VERSION` from `8` to `9`; update the two assertions in `lib.rs` and `notes.rs`.
- In `crates/rtt-core/src/llm.rs`, add `#[serde(default, skip_serializing_if = "Vec::is_empty")] pub background: Vec<String>` to `PromptContext` (update `is_empty()`), and add `VaultGlossaryLoad { entries: Vec<GlossaryEntry>, notice: Option<String> }` + `VaultContextSource` trait (`load_glossary` and `search_background`). Re-export both from `lib.rs`.
- In `crates/rtt-core/src/config.rs`, add `#[serde(default)] pub context_vault: String` (default `""`).
- Add `M2-T1` unit tests.

### 2. `M2-C2`: Config Loader (`rtt-store`)
- In `crates/rtt-store/src/config.rs`: strip optional leading `\u{feff}` in `parse_config_str`, and parse `"context_vault"` via `parse_trimmed_string_allow_empty`.
- Add `M2-T2` tests in `crates/rtt-store/tests/store_tests.rs` (BOM loading, `context_vault` parsing/default/invalid-type notice, preservation across `update_config_keys`).

### 3. `M2-C3`: Prompt Rendering (`rtt-llm`)
- In `crates/rtt-llm/src/prompts.rs`: bump `MAX_PROMPT_CONTEXT_CHARS` from `2_400` to `3_200`, add `const BACKGROUND_HEADING: &str = "Vault background:";`, and append normalized non-empty `ctx.background` items (`- <item>`) in slice order after `Recent session notes:` using `fitting_count` and `push_section`. Keep empty-`background` output byte-identical.
- Add `M2-T3` unit and client-body tests in `prompts.rs` and `client/pin_tests.rs`.

### 4. Compile-Only Updates
- Add `background: Vec::new()` to existing `PromptContext` literals in `engine.rs`, `context_feedback_tests.rs`, and `context_assembly_tests.rs` (no behavior change).

## Verification & Report

Run `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`, `git diff --stat`, and `git status -sb`. Write `reports/W1-m2-base.md` following `anti-defensive-build` §5, commit on `rtt/w1-m2-base`, and notify `terminal_63c3904555ff3d0669895efe283be062` via `stackbite-room report`.
