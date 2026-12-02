# W2-llm — M1 LLM Prompt Context Formatting & Injection (`w2-llm`)

Goal: Implement `M1-C3` (`rtt-llm` `MAX_PROMPT_CONTEXT_CHARS`, `format_prompt_context`, and conditional system-prompt injection in `build_translate_body`, `build_compose_body`, and `build_reply_body`) and `M1-T3` tests, running in parallel with `W3-app`.
Size: core about 65 lines of production code; stop and report if production code changes pass 195 lines (tests excluded).
Don't: touch any crate outside `crates/rtt-llm/`; don't change `build_keynotes_body`, `build_summary_body`, or `build_brief_body`; don't modify existing prompt wording when `prompt_context` is `None`/empty; no flags, fallback layers, or limits other than `MAX_PROMPT_CONTEXT_CHARS = 2_400`.
Done when: `M1-C3` and `M1-T3` are implemented, `scripts/check.ps1` passes completely, and `reports/W2-llm.md` is written and committed on `rtt/w2-llm`.
Objections: one section in `reports/W2-llm.md`, with `file:line` evidence.

---

## Mandatory Reading

Before editing any file, read:
1. `docs/tasks/COMMON.md` (note: your owned paths below supersede the older W0-W4 table in `COMMON.md`).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md` and follow it.
3. `docs/m1-context-plan.md` (especially `M1-C3` and `M1-T3`).

## Workspace & Git Rules

- Work only in `.worktrees/w2` on branch `rtt/w2-llm` (branched from `main` after `W1-base` merges).
- Verify `git rev-parse --show-toplevel` and `git branch --show-current` before making edits.
- Never commit to `main`, never push, never publish, never run `git worktree prune`.
- Never launch visible windows, steal focus, play audio, touch `%LOCALAPPDATA%\RTT\` or `Documents\RTT\`, or make live external LLM/network calls during tests.
- Commit format: `w2: <summary>`.

## Owned Paths

- `crates/rtt-llm/src/lib.rs`
- `crates/rtt-llm/src/prompts.rs`
- `crates/rtt-llm/src/client.rs`
- `crates/rtt-llm/src/client/pin_tests.rs`
- `crates/rtt-llm/tests/catalog_tests.rs`
- `crates/rtt-llm/tests/client_pin_tests.rs`
- `crates/rtt-llm/tests/compose_tests.rs`
- `crates/rtt-llm/tests/llm_tests.rs`
- `reports/W2-llm.md`

Do not modify any other file (another worker `W3-app` is running in parallel on `rtt-pipeline`, `rtt-runtime`, `rtt-tui`, and `README.md`).

## Tasks

### 1. `M1-C3`: `format_prompt_context` & System Prompt Injection (`rtt-llm`)
- In `crates/rtt-llm/src/prompts.rs`, implement `pub const MAX_PROMPT_CONTEXT_CHARS: usize = 2_400;` and `pub fn format_prompt_context(ctx: &PromptContext) -> Option<String>` matching `docs/m1-context-plan.md` §3 `M1-C3`, and re-export both from `crates/rtt-llm/src/lib.rs`:
  - Returns `None` if `ctx.is_empty()` (or after trimming/normalization nothing remains).
  - Normalizes internal newlines and repeated whitespace inside `topic`, `term`, `aliases`, `note`, and `notes` items to single spaces.
  - Renders:
    ```text
    Session context (use to disambiguate speech-to-text homophones/mishearings and keep terms consistent; still do not invent facts or mention this context):
    Topic: <topic>
    Glossary:
    - <term> (often misheard as: <alias1>, <alias2>) — <note>
    - <term> — <note>
    - <term>
    Recent session notes:
    - <note1>
    - <note2>
    ```
    Omitting any empty section.
  - Enforces `<= MAX_PROMPT_CONTEXT_CHARS` (Unicode scalar chars) in priority order:
    1. Header line
    2. `Topic:` (truncated to fit remaining budget if oversized)
    3. `Glossary:` entries in file order (omit heading if none fit)
    4. `Recent session notes:` — select the newest notes that fit in the remaining budget, then render them oldest-first (omit heading if none fit).
- In `crates/rtt-llm/src/client.rs`, add one private helper `append_prompt_context(system_prompt: &mut String, ctx: Option<&PromptContext>)` and call it in `build_translate_body`, `build_compose_body`, and `build_reply_body`:
  - When `prompt_context` is `None` or empty, keep request JSON **byte-identical** to before.
  - When non-empty, append `"\n\n"` and the formatted block to the `system` message.
  - Leave `build_keynotes_body`, `build_summary_body`, and `build_brief_body` unchanged.

### 2. `M1-T3`: Unit & Client Body Tests (`rtt-llm`)
Add tests covering:
- `prompt_context: None` and `Some(PromptContext::default())` produce byte-identical bodies for `build_translate_body`, `build_compose_body`, and `build_reply_body`.
- Non-empty `PromptContext` injects `Topic`, `Glossary` (plain term, term + aliases, term + note, term + aliases + note), and `Recent session notes` into the `system` message for translate, compose, and reply.
- Newlines/extra whitespace inside values are collapsed to single spaces.
- Output always satisfies `chars().count() <= MAX_PROMPT_CONTEXT_CHARS` with priority `Topic` → `Glossary` → newest `Notes` (oldest-first order preserved among retained notes).

## Verification

Run and record exact output in `reports/W2-llm.md`:
1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`
2. `git diff --stat` and `git status -sb`

## Completion Report (`reports/W2-llm.md`)

Follow `anti-defensive-build` section 5 strictly:
1. First sentence: done or not.
2. `Core: estimated 65, actual M. Added: code X lines, tests Y lines.`
3. **Added guards** table.
4. **Left out, and the result**.
5. **For the owner** (objections/observations with `file:line`, if any).
6. Exact verification command results.

Commit your work on `rtt/w2-llm` and notify the coordinator via `stackbite-room report --to terminal_63c3904555ff3d0669895efe283be062 --state completed --message-file <short summary>`.
