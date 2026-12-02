# W1 — M1 Context Contracts, Glossary Store & LLM Prompt Injection (`w1-ctx`)

Goal: Implement `M1-C1` (`rtt-core` `PromptContext`, `GlossaryEntry`, `Config::context_hint`, `CONTRACT_VERSION = 8`), `M1-C2` (`rtt-store` `glossary.json` loader and `context_hint` parsing), and `M1-C3` (`rtt-llm` `format_prompt_context` and conditional system-prompt injection for translate, compose, and reply), keeping the entire workspace compiling and green.
Size: core about 145 lines of production code; stop and report if production code changes pass 435 lines (tests and mechanical 1-line `prompt_context: None` compile updates excluded).
Don't: wire Active Context Card, `PipelineDeps`, `AssemblyConfig`, CLI `--topic`, UI, or `README.md` (those belong to W2); no entry-count caps in `rtt-store`, no file watchers, no flags or states the plan did not ask for.
Done when: `M1-C1` through `M1-C3` and `M1-T1` through `M1-T3` are implemented, `scripts/check.ps1` passes completely, and `reports/W1-ctx.md` is written and committed on `rtt/w1-ctx`.
Objections: one section in `reports/W1-ctx.md`, with `file:line` evidence.

---

## Mandatory Reading

Before editing any file, read:
1. `docs/tasks/COMMON.md` (note: your owned paths below supersede the older W0-W4 table in `COMMON.md`).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md` and follow it.
3. `docs/m1-context-plan.md`.

## Workspace & Git Rules

- Work only in `.worktrees/w1` on branch `rtt/w1-ctx`.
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
- `crates/rtt-llm/src/lib.rs`
- `crates/rtt-llm/src/prompts.rs`
- `crates/rtt-llm/src/client.rs`
- `crates/rtt-llm/src/client/pin_tests.rs`
- `crates/rtt-llm/tests/catalog_tests.rs`
- `crates/rtt-llm/tests/client_pin_tests.rs`
- `crates/rtt-llm/tests/compose_tests.rs`
- `crates/rtt-llm/tests/llm_tests.rs`
- `crates/rtt-testkit/src/llm.rs` (compile-only `prompt_context: None` on request literals, if any)
- `crates/rtt-pipeline/src/engine.rs` (compile-only `prompt_context: None` on the 4 request literals so `scripts/check.ps1` stays green; W2 wires real values)
- `crates/rtt-runtime/src/runtime.rs` (compile-only `prompt_context: None` on request literals)
- `crates/rtt-runtime/src/startup.rs` (compile-only `prompt_context: None` on request literals)
- `reports/W1-ctx.md`

Do not modify any other file.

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

### 3. `M1-C3`: LLM Prompt Context Formatting & Injection (`rtt-llm`)
- In `crates/rtt-llm/src/prompts.rs`, implement `pub const MAX_PROMPT_CONTEXT_CHARS: usize = 2_400;` and `pub fn format_prompt_context(ctx: &PromptContext) -> Option<String>` matching `docs/m1-context-plan.md` §3 `M1-C3`, and re-export both from `crates/rtt-llm/src/lib.rs`:
  - Returns `None` if `ctx.is_empty()`.
  - Normalizes internal newlines/whitespace in fields to single spaces.
  - Uses the exact header and section framing (`Topic:`, `Glossary:`, `Recent session notes:`), omitting empty sections.
  - Keeps output `<= MAX_PROMPT_CONTEXT_CHARS` chars in priority order: header → `Topic:` (truncated if oversized) → `Glossary:` entries in order → newest `Recent session notes:` that fit, rendered oldest-first.
- In `crates/rtt-llm/src/client.rs`, add private helper `append_prompt_context(system_prompt: &mut String, ctx: Option<&PromptContext>)` and call it in `build_translate_body`, `build_compose_body`, and `build_reply_body`.
  - When `prompt_context` is `None` or empty, keep request JSON byte-identical to existing behavior.
  - Do not change `build_keynotes_body`, `build_summary_body`, or `build_brief_body`.
- Add unit/integration tests (`M1-T3`) in `rtt-llm` proving byte-identical bodies for `None`/empty context, formatted injection into translate/compose/reply system prompts when non-empty, newline normalization, and `MAX_PROMPT_CONTEXT_CHARS` priority truncation.

### 4. Compile-Only Call-Site Updates
- Add `prompt_context: None` to existing `TranslateRequest`, `ReplyRequest`, and `ComposeRequest` struct literals across `crates/rtt-llm`, `crates/rtt-testkit/src/llm.rs`, `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-runtime/src/runtime.rs`, and `crates/rtt-runtime/src/startup.rs`. Do not change any behavior in `rtt-pipeline` or `rtt-runtime`.

## Verification

Run and record exact output in `reports/W1-ctx.md`:
1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`
2. `git diff --stat` and `git status -sb`

## Completion Report (`reports/W1-ctx.md`)

Follow `anti-defensive-build` section 5 strictly:
1. First sentence: done or not.
2. `Core: estimated 145, actual M. Added: code X lines, tests Y lines.`
3. **Added guards** table.
4. **Left out, and the result**.
5. **For the owner** (objections/observations with `file:line`, if any).
6. Exact verification command results.

Commit your work on `rtt/w1-ctx` and notify the coordinator via `stackbite-room report --to <coordinator-seat>`.
