# W2-m2-llm — M2 Vault Background Prompt Rendering (`w2-m2-llm`)

Goal: Implement `M2-C3` in `rtt-llm` (bump `MAX_PROMPT_CONTEXT_CHARS` from `2_400` to `3_200` and render `PromptContext::background` under `Vault background:` in `format_prompt_context`) and `M2-T3` tests, running in parallel with `W2-m2-rag` and `W2-m2-pipe`.
Size: core about 20 lines of production code; stop and report if production code changes pass 60 lines (tests excluded).
Don't: touch any file outside `crates/rtt-llm/`; don't change base prompt wording or alter byte-identical output when `background` is empty; no new flags or limits.
Done when: `M2-C3` and `M2-T3` are implemented, `scripts/check.ps1` passes completely, and `reports/W2-m2-llm.md` is written and committed on `rtt/w2-m2-llm`.
Objections: one section in `reports/W2-m2-llm.md`, with `file:line` evidence.

---

## Mandatory Reading

Before editing any file, read:
1. `docs/tasks/COMMON.md` (your owned paths below supersede the older W0-W4 table).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md` and follow it.
3. `docs/m2-obsidian-rag-plan.md` (especially `M2-C3` and `M2-T3`).

## Workspace & Git Rules

- Work only in `.worktrees/w2` on branch `rtt/w2-m2-llm` (branched from `main` after `W1-m2-core` merges).
- Verify `git rev-parse --show-toplevel` and `git branch --show-current` before making edits.
- Never commit to `main`, never push, never publish, never run `git worktree prune`.
- Commit format: `w2: <summary>`.

## Owned Paths

- `crates/rtt-llm/src/prompts.rs`
- `crates/rtt-llm/src/client/pin_tests.rs`
- `reports/W2-m2-llm.md`

Do not modify any other file (`W2-m2-rag` and `W2-m2-pipe` are running in parallel on `rtt-notes` and `rtt-pipeline`).

## Tasks

### 1. `M2-C3`: `Vault background:` Section (`crates/rtt-llm/src/prompts.rs`)
- Update `pub const MAX_PROMPT_CONTEXT_CHARS: usize = 3_200;` (from `2_400`).
- Add `const BACKGROUND_HEADING: &str = "Vault background:";`.
- In `format_prompt_context(ctx: &PromptContext)`:
  - After rendering `Topic:`, `Glossary:`, and `Recent session notes:`, normalize `ctx.background` items via `collapse_ws`, skip blank entries, prefix each with `"- "`, and append as many items in slice order as fit under `MAX_PROMPT_CONTEXT_CHARS` using `fitting_count` and `push_section` (omitting `Vault background:` if 0 fit).
  - Keep output byte-identical when `ctx.background` is empty.

### 2. `M2-T3`: Unit & Pin Tests
- Add tests in `crates/rtt-llm/src/prompts.rs` and `crates/rtt-llm/src/client/pin_tests.rs` covering:
  - `MAX_PROMPT_CONTEXT_CHARS == 3_200`.
  - Background-only `PromptContext` and full `PromptContext` (topic + glossary + notes + background) exact rendering and whitespace collapse.
  - Priority order under budget pressure: `Topic` → `Glossary` → newest `Notes` → `Vault background` (preserving background slice order and omitting heading when 0 fit).
  - Translate, compose, and reply client bodies include `Vault background:` when present and stay byte-identical when `background` is empty.

## Verification

Run and record exact output in `reports/W2-m2-llm.md`:
1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`
2. `git diff --stat` and `git status -sb`

## Completion Report (`reports/W2-m2-llm.md`)

Follow `anti-defensive-build` section 5 strictly:
1. First sentence: done or not.
2. `Core: estimated 20, actual M. Added: code X lines, tests Y lines.`
3. **Added guards** table.
4. **Left out, and the result**.
5. **For the owner** (objections/observations with `file:line`, if any).
6. Exact verification command results.

Commit your work on `rtt/w2-m2-llm` and notify the coordinator via `stackbite-room report --to terminal_63c3904555ff3d0669895efe283be062 --state completed --message-file <short summary>`.
