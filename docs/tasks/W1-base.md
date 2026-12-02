# W1-base — M1 Shared Contracts & Glossary Store (`w1-base`)

Goal: Implement `M1-C1` (`rtt-core` `PromptContext`, `GlossaryEntry`, `Config::context_hint`, `CONTRACT_VERSION = 8`) and `M1-C2` (`rtt-store` `glossary.json` loader and `context_hint` parsing), plus compile-only `prompt_context: None` updates so the whole workspace compiles and passes `scripts/check.ps1` before Wave 2 (`W2-llm` and `W3-app`) launches in parallel.
Size: core about 100 lines of production code; stop and report if production code changes pass 300 lines (tests and mechanical 1-line `prompt_context: None` compile updates excluded).
Don't: implement `format_prompt_context` or prompt injection in `rtt-llm` (that belongs to `W2-llm`); don't wire Active Context Card, `PipelineDeps`, `AssemblyConfig`, CLI `--topic`, or `README.md` (those belong to `W3-app`); no entry-count caps in `rtt-store`, no file watchers, no flags or states the plan did not ask for.
Done when: `M1-C1`, `M1-C2`, `M1-T1`, and `M1-T2` are implemented, `scripts/check.ps1` passes completely, and `reports/W1-base.md` is written and committed on `rtt/w1-base`.
Objections: one section in `reports/W1-base.md`, with `file:line` evidence.

---

## Mandatory Reading

Before editing any file, read:
1. `docs/tasks/COMMON.md` (note: your owned paths below supersede the older W0-W4 table in `COMMON.md`).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md` and follow it.
3. `docs/m1-context-plan.md` (especially `M1-C1`, `M1-C2`, `M1-T1`, `M1-T2`).

## Workspace & Git Rules

- Work only in `.worktrees/w1` on branch `rtt/w1-base`.
- Verify `git rev-parse --show-toplevel` and `git branch --show-current` before making edits.
- Never commit to `main`, never push, never publish, never run `git worktree prune`.
- Never launch visible windows, steal focus, play audio, touch `%LOCALAPPDATA%\RTT\` or `Documents\RTT\`, or make live external LLM/network calls during tests.
- Commit format: `w1: <summary>`.

## Owned Paths

- `crates/rtt-core/src/lib.rs`
- `crates/rtt-core/src/llm.rs`
- `crates/rtt-core/src/config.rs`
- `crates/rtt-core/src/notes.rs` (only update the `CONTRACT_VERSION` assertion test)
- `crates/rtt-store/src/lib.rs`
- `crates/rtt-store/src/config.rs`
- `crates/rtt-store/src/glossary.rs` (new file)
- `crates/rtt-store/tests/store_tests.rs`
- Compile-only `prompt_context: None` field additions on existing request struct literals in:
  - `crates/rtt-llm/src/client/pin_tests.rs`
  - `crates/rtt-llm/tests/catalog_tests.rs`
  - `crates/rtt-llm/tests/client_pin_tests.rs`
  - `crates/rtt-llm/tests/compose_tests.rs`
  - `crates/rtt-llm/tests/llm_tests.rs`
  - `crates/rtt-testkit/src/llm.rs`
  - `crates/rtt-pipeline/src/engine.rs`
  - `crates/rtt-runtime/src/runtime.rs`
  - `crates/rtt-runtime/src/startup.rs`
- `reports/W1-base.md`

Do not modify any other file, and do not change any runtime behavior in `rtt-llm`, `rtt-pipeline`, or `rtt-runtime`.

## Tasks

### 1. `M1-C1`: Shared Contracts (`rtt-core`)
- Bump `CONTRACT_VERSION` from `7` to `8` in `crates/rtt-core/src/lib.rs`; update `CONTRACT_VERSION` assertions in `crates/rtt-core/src/lib.rs` and `crates/rtt-core/src/notes.rs`.
- Add `GlossaryEntry` and `PromptContext` (with `PromptContext::is_empty(&self) -> bool`) in `crates/rtt-core/src/llm.rs` matching `docs/m1-context-plan.md` §3 `M1-C1`, with doc comments (`#![warn(missing_docs)]` is enabled). Re-export both from `crates/rtt-core/src/lib.rs`.
- Add `#[serde(default, skip_serializing_if = "Option::is_none")] pub prompt_context: Option<PromptContext>` to `TranslateRequest`, `ReplyRequest`, and `ComposeRequest`.
- Add `#[serde(default)] pub context_hint: String` (default `String::new()`) to `Config` in `crates/rtt-core/src/config.rs`.
- Add unit tests (`M1-T1`) covering `CONTRACT_VERSION == 8`, `GlossaryEntry`/`PromptContext` serde roundtrip, `PromptContext::is_empty`, `Config::context_hint` default/roundtrip, and omitting `prompt_context` when `None`.

### 2. `M1-C2`: Storage Loaders (`rtt-store`)
- In `crates/rtt-store/src/config.rs`, parse `"context_hint"` in `parse_config_str` via `parse_trimmed_string_allow_empty` and add unit tests (valid trimmed string, missing key default, wrong type notice).
- Create `crates/rtt-store/src/glossary.rs` and re-export `GLOSSARY_FILE_NAME`, `GlossaryLoadResult`, `load_glossary`, `parse_glossary_str` from `crates/rtt-store/src/lib.rs`:
  - Read `<data_dir>/glossary.json`. Missing file (`ErrorKind::NotFound`) silently returns empty `entries` and empty `notices` without creating a file.
  - Unreadable file, invalid JSON, or non-array root logs `warn!` and returns empty `entries` + 1 notice.
  - Strip optional leading UTF-8 BOM (`\u{feff}`).
  - Accept string items (`"Stackbite"`) and object items (`{ "term", "aliases"?, "note"? }`) per `docs/m1-context-plan.md` §3 `M1-C2`. Skip malformed entries with a 1-based index notice while keeping valid siblings.
  - Add unit tests (`M1-T2`) covering missing file, BOM, string + object forms, empty array, malformed JSON, non-array root, partial invalid entries with notices, and invalid `aliases`/`note` fields.

### 3. Compile-Only Call-Site Updates
- Add `prompt_context: None` to existing `TranslateRequest`, `ReplyRequest`, and `ComposeRequest` struct literals in the owned files listed above so the entire workspace compiles cleanly without changing any behavior.

## Verification

Run and record exact output in `reports/W1-base.md`:
1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`
2. `git diff --stat` and `git status -sb`

## Completion Report (`reports/W1-base.md`)

Follow `anti-defensive-build` section 5 strictly:
1. First sentence: done or not.
2. `Core: estimated 100, actual M. Added: code X lines, tests Y lines.`
3. **Added guards** table.
4. **Left out, and the result**.
5. **For the owner** (objections/observations with `file:line`, if any).
6. Exact verification command results.

Commit your work on `rtt/w1-base` and notify the coordinator via `stackbite-room report --to terminal_63c3904555ff3d0669895efe283be062 --state completed --message-file <short summary>`.
