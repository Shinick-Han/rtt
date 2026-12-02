# W2-llm — M1 LLM Prompt Context Formatting & Injection

Done: `M1-C3` and `M1-T3` are implemented on `rtt/w2-llm`, and `scripts/check.ps1` passes completely (ALL CHECKS PASSED, 1074 passed / 0 failed).

Core: estimated 65, actual 90 (116 with doc comments and blank lines). Added: code 116 lines, tests 297 lines.

Production lines by file: `crates/rtt-llm/src/prompts.rs` +92/-1 (69 without doc comments/blank lines), `crates/rtt-llm/src/client.rs` +20/-7, `crates/rtt-llm/src/lib.rs` +4/-3 (re-export list reflowed by rustfmt). Under the 195-line stop line. Tests: `prompts.rs` test module +178, `client/pin_tests.rs` +119/-3 (import list reflowed).

## What changed

- `crates/rtt-llm/src/prompts.rs:139` `pub const MAX_PROMPT_CONTEXT_CHARS: usize = 2_400;`
- `crates/rtt-llm/src/prompts.rs:152` `pub fn format_prompt_context(ctx: &PromptContext) -> Option<String>`: header line, `Topic:` (char-truncated to the remaining budget, `:158`), `Glossary:` entries in file order, `Recent session notes:` with the newest notes that fit rendered oldest-first. Each value goes through `split_whitespace().join(" ")`, so newlines/tabs/runs collapse to one space. A section whose items do not fit is omitted with its heading. Returns `None` when only the header would remain (`:175`), which covers `ctx.is_empty()`, blank-only values, and nothing fitting.
- Glossary bullet shapes: `- <term>`, `- <term> (often misheard as: a, b)`, `- <term> — <note>`, `- <term> (often misheard as: a) — <note>` (U+2014).
- `crates/rtt-llm/src/client.rs:898` private `append_prompt_context(system_prompt: &mut String, ctx: Option<&PromptContext>)` appends `"\n\n" + block` only when `format_prompt_context` returns `Some`. Called in `build_translate_body` (`:200`), `build_compose_body` (`:221`), `build_reply_body` (`:253`). `build_keynotes_body`, `build_summary_body`, `build_brief_body` are untouched. Existing prompt wording is untouched.
- `crates/rtt-llm/src/lib.rs` re-exports `format_prompt_context` and `MAX_PROMPT_CONTEXT_CHARS`.

Tests added (`M1-T3`):

- `client/pin_tests.rs` `m1_t3_none_and_empty_prompt_context_keep_bodies_byte_identical`: translate/compose/reply bodies with `None`, `Some(PromptContext::default())` and a whitespace-only topic are byte-identical, and the system message equals the base prompt.
- `client/pin_tests.rs` `m1_t3_prompt_context_is_appended_to_translate_compose_reply_system_message`: for all three builders the system message is exactly `base + "\n\n" + format_prompt_context(ctx)` and contains Topic, all four glossary shapes and the notes; with the system message reset to the base, the whole body equals the `None` body (nothing else changes).
- `prompts.rs` tests: exact rendering of all sections and glossary shapes; omitted sections and `None` when nothing remains; whitespace/newline collapsing in topic/term/aliases/note/notes; oversized multi-byte topic truncated to exactly 2,400 chars (byte length larger) with glossary/notes dropped; glossary kept as an in-order prefix before notes; newest notes kept oldest-first, with the next older note proven not to fit; budget boundary inclusive (exactly 2,400 chars kept, 2,401 dropped).

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| `MAX_PROMPT_CONTEXT_CHARS` budget, priority Topic → Glossary → newest Notes (`prompts.rs:139`, `:205`) | Keeps a large `glossary.json` or a long `context_hint` / `--topic` with 10 session notes | Prompt context stays at most 2,400 chars; lowest-priority items are left out of the prompt |
| Blank `term` / blank note skipped after whitespace collapse; header-only result → `None` (`prompts.rs:169`, `:186`, `:175`) | Brief requirement ("`None` ... after trimming/normalization nothing remains"). Ordinary trigger is mostly the budget: no item fits. The W1 loader already drops blank terms | No context block; request byte-identical to before |

Nothing else was added: no flags, no fallback, no other limits.

## Left out, and the result

- Glossary and notes are selected as contiguous runs (glossary: prefix in file order; notes: newest-first suffix). The first item that does not fit ends the section; later, shorter items are not tried. Result: one ~2,000-char glossary entry hides every entry after it.
- No ellipsis or word-boundary cut for an oversized topic. Result: a topic over ~2,200 chars is cut mid-word and fills the whole budget, so glossary and notes are left out (spec priority).
- No blank-alias / blank-note filtering at render time: the W1 loader (`crates/rtt-store/src/glossary.rs`) already trims and drops them. Result: only a `PromptContext` built by hand with `aliases: [""]` would render `(often misheard as: )`.
- No dedupe of glossary terms or notes. Result: duplicates in `glossary.json` appear twice in the prompt.
- No mock-HTTP end-to-end test: `translate`/`compose`/`reply` send exactly the `build_*_body` bytes (`client.rs:461`, `:501`, `:545`), which the pin tests cover.

## For the owner

- Glossary order matters: entries earlier in `glossary.json` win when the budget runs out. W3's README `## Context & Glossary` section could say "put the most important terms first".
- `Translator::compose` default (`crates/rtt-core/src/llm.rs:217`) forwards `prompt_context` into a `TranslateRequest`, so translators without their own `compose` get the context through the translate system prompt. Consistent with this change; no action.
- The plan says the block sits in the "stable prompt-cache prefix". The system message changes whenever a keynote is added, edited or deleted, so the cached prefix is reused only between note changes. OpenAI also caches only prompts of at least 1,024 tokens; a translate prompt with a full 2,400-char English context is about 700 tokens. Not measured here (no live calls).
- Build output: worktree default `C:\Users\user\source\RTT\.worktrees\w2\target` (11G after these runs); remove it when the round is merged.

## Verification

1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1` → exit code 0. Step lines and final output, verbatim:

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 5.53s
==> cargo test --workspace
    Finished `test` profile [unoptimized + debuginfo] target(s) in 21.82s
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.11.3
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 174 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

Totals counted by summing every `test result:` line in the run's output: 107 suites, 1074 passed, 0 failed, 17 ignored. `rtt-llm` suites from the same run:

```text
rtt_llm unittests (src/lib.rs): test result: ok. 43 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
Running tests\brief_tests.rs -> test result: ok. 7 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.36s
Running tests\catalog_pin_tests.rs -> test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 2.05s
Running tests\catalog_tests.rs -> test result: ok. 7 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 0.09s
Running tests\client_pin_tests.rs -> test result: ok. 58 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 4.06s
Running tests\compose_tests.rs -> test result: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
Running tests\llm_tests.rs -> test result: ok. 11 passed; 0 failed; 2 ignored; 0 measured; 0 filtered out; finished in 0.61s
Running tests\notes_tests.rs -> test result: ok. 6 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.01s
```

2. `git diff --stat` (before adding this report):

```text
 crates/rtt-llm/src/client.rs           |  27 +++-
 crates/rtt-llm/src/client/pin_tests.rs | 122 ++++++++++++++-
 crates/rtt-llm/src/lib.rs              |   7 +-
 crates/rtt-llm/src/prompts.rs          | 271 ++++++++++++++++++++++++++++++++-
 4 files changed, 413 insertions(+), 14 deletions(-)
```

`git status -sb` (before adding this report):

```text
## rtt/w2-llm
 M crates/rtt-llm/src/client.rs
 M crates/rtt-llm/src/client/pin_tests.rs
 M crates/rtt-llm/src/lib.rs
 M crates/rtt-llm/src/prompts.rs
```
