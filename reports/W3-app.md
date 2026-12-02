# W3-app — M1 Active Context Card, Runtime/CLI `--topic` Wiring & Docs

Done: `M1-C4`, `M1-C5` and `M1-T4` through `M1-T8` are implemented on `rtt/w3-app` (code commit `24c8401`); `scripts/check.ps1`, `cargo build --release -p rtt-tui` and `scripts/check-imports.ps1 target/release/rtt.exe` all pass.

Core: estimated 115, actual 135 (110 without doc comments and blank lines). Added: code 135 lines, tests 637 lines (`context_feedback_tests.rs` 443, `context_assembly_tests.rs` 154, `cli.rs` test module 40); plus 43 mechanical one-line `glossary: Vec::new()` updates on existing test struct literals (21 `PipelineDeps`, 14 `AssemblyConfig` in `rtt-runtime/tests`, 8 in `rtt-tui/tests/integration_tests.rs`).

Production lines by file (added/removed; removals are import and doc-comment reflow): `rtt-pipeline/src/notes.rs` +37, `rtt-pipeline/src/engine.rs` +30/-9, `rtt-pipeline/src/runtime.rs` +16/-5, `rtt-runtime/src/assembly.rs` +15/-9, `rtt-tui/src/cli.rs` +21/-2 (excluding tests), `rtt-tui/src/runner.rs` +12, `rtt-tui/src/main.rs` +4/-2. Under the 345-line stop line. Build output: worktree default `target/` (`C:\Users\user\source\RTT\.worktrees\w3\target`).

## What changed

- `rtt-pipeline`
  - `notes.rs`: `ACTIVE_CONTEXT_MAX_NOTES = 10`, `PREVIOUS_NOTE_CONTEXT_MAX_NOTES = 6`, `NotesManager::context_notes()` (`notes.rs:874`). Reads the existing `current` / `resume_candidate` state only; no new note state.
  - `engine.rs`: `glossary` field + `with_glossary` (`engine.rs:843`), `build_prompt_context` (`engine.rs:1720`) returning `None` when topic, notes and glossary are all empty; the four placeholders now call it: Say compose `engine.rs:1780`, reply `engine.rs:2229`, closed translate `engine.rs:2847`, partial translate `engine.rs:2950`.
  - `runtime.rs`: `PipelineDeps.glossary` (default empty in `production`), `with_glossary`, forwarded in `build_engine` (`runtime.rs:645`).
- `rtt-runtime/src/assembly.rs`: `AssemblyConfig.glossary`; `prepare_assembly` calls `rtt_store::load_glossary` and appends its notices to `startup_notices` (`assembly.rs:85-86`); `start_gated_inner` chains `.with_glossary(cfg.glossary)` (`assembly.rs:288`).
- `rtt-tui`
  - `cli.rs`: `CliArgs.topic`; `--topic <text>` and `--topic=<text>` (trimmed) at `cli.rs:191-197`, `parse_topic` at `cli.rs:229`; `USAGE` and `help_text()` list `--topic <text>   Session topic or domain hint, this run only`.
  - `runner.rs`: `TuiLaunchConfig.topic_override`; `run_tui_app` replaces `assembly_cfg.config.context_hint` in memory (`runner.rs:1157`) and logs `prompt context (has_topic=..., glossary_entries=...)` once.
  - `main.rs`: forwards `cli.topic`; startup log gains `has_topic_override`.
- `README.md`: new `## Context & Glossary` section (Active Context Card, `context_hint` / `--topic`, `glossary.json` example); `glossary.json` added to the `%LOCALAPPDATA%\RTT` bullet in `## Data locations`. ASCII only.

Tests added:
- `M1-T4` `crates/rtt-pipeline/tests/context_feedback_tests.rs`: `prompt_context_is_none_when_topic_notes_and_glossary_are_empty` (closed, partial, reply, Say); `active_note_items_feed_last_ten_into_every_live_request_and_follow_edits` (Auto from a `KeynotesResult`, then memos and pins to 12 items, last 10 oldest-first in closed, partial, reply and Say; `EditNoteItem` / `RemoveNoteItem` reflected); `cold_start_seeds_last_six_previous_items_until_the_active_note_gets_one` (two keynote blocks with a summary between and one blank item; caption lines alone keep the previous items; the first pin switches to the active note); `clear_live_drops_note_items_but_keeps_topic_and_glossary` (both previous-note and active-note items cleared by `ClearLive`).
- `M1-T5` `crates/rtt-runtime/tests/context_assembly_tests.rs`: `prepare_assembly_feeds_glossary_and_in_memory_topic_into_translation_requests` (BOM-prefixed `glossary.json` with one invalid entry, `context_hint` from `config.json`, notice `#3` in `startup_notices` and in the UI, in-memory topic override delivered in the dispatched `TranslateRequest.prompt_context` via `AssembledRuntime::start_gated_with_prices`, `config.json` bytes unchanged after shutdown).
- `M1-T6` `cli::tests::m1_t6_parses_topic_flag_and_rejects_missing_or_blank_values`.
- `M1-T8`: no existing assertion was changed; existing test files only gained `glossary: Vec::new()` (and `topic: None` in two `CliArgs` literals in `cli.rs`).

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Reject missing or blank `--topic` value (`cli.rs:191-197`, `cli.rs:229`) | Runs `rtt --topic` or `rtt --topic ""` | `Missing value for --topic (session topic text)` or `Empty value for --topic (session topic text)`, exit code 1 |
| Skip blank previous-note item texts (`notes.rs:894`) | No ordinary trigger: saved items are already sanitized non-empty. Kept because the brief specifies "non-empty texts" (skill section 3, owner request) | Nothing |

`None` for an empty context is the `M1-C3` contract (byte-identical bodies), not an added guard.

## Left out, and the result

- Fuzzy/phonetic matcher, `glossary.json` watcher, `F1 Settings` row or status badge, saving `--topic`: not built (brief). Glossary edits apply on the next launch; the active topic is visible only as `has_topic` in `rtt.log`.
- No extra note state: the card follows `NotesManager`; an auto key point reaches prompts only after its keynote call returns.
- `KeynoteRequest` / `SummaryRequest` / `BriefRequest` get no context (plan section 6).
- No dedupe between glossary terms and note items: a term that also appears in a note is sent twice.

## For the owner

- **Prompt text arrives with W2-llm.** On this branch `rtt-llm` does not read `prompt_context` yet (only `prompt_context: None` literals in `crates/rtt-llm/src/client/pin_tests.rs:64`, `:108`, `:146`); requests carry the context (tests above), and the system prompt changes once `W2-llm` (`M1-C3`) merges.
- **Cold-start seeding needs Live notes on.** The previous note is loaded only when notes are enabled (`engine.rs:924`, existing resume behavior). With `notes_enabled: false`, pins and memos still feed the card, but nothing is seeded from the previous note. No change made.
- **Say retry reuses the first request.** A failed compose is retried with the request built at first dispatch (`engine.rs:1955`), so its context is the snapshot from about 500 ms earlier. Closed retries rebuild the request. Harmless; noted for completeness.
- **Settings never sees `--topic`.** `SettingsController` is built before the override (`runner.rs:1154` vs `runner.rs:1157`) and saves through `update_config_keys`, so `context_hint` on disk is untouched. Relevant if a Settings topic row is added later.
- **`--topic` takes the next token as text**, so `rtt --topic --mode translate` uses `--mode` as the topic, the same as existing `--to` / `--from` / `--theme` parsing (`cli.rs:191`). Not guarded.
- **README budget sentence depends on `M1-C3`.** "Topic first, then glossary entries in file order, then the newest note items" mirrors plan `M1-C3`; update it if W2's order differs.

## Verification

All commands run in `C:\Users\user\source\RTT\.worktrees\w3` on the final code (commit `24c8401`).

1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1` — exit 0. Step lines and final lines, verbatim:

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
==> cargo test --workspace
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.11.3
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 174 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

   Across the 109 `test result:` lines: 1071 passed, 0 failed, 17 ignored. New tests in that run:

```text
     Running tests\context_feedback_tests.rs (target\debug\deps\context_feedback_tests-4403fccd51f6aba1.exe)
test prompt_context_is_none_when_topic_notes_and_glossary_are_empty ... ok
test active_note_items_feed_last_ten_into_every_live_request_and_follow_edits ... ok
test clear_live_drops_note_items_but_keeps_topic_and_glossary ... ok
test cold_start_seeds_last_six_previous_items_until_the_active_note_gets_one ... ok
     Running tests\context_assembly_tests.rs (target\debug\deps\context_assembly_tests-92b1840027c0c9c9.exe)
test prepare_assembly_feeds_glossary_and_in_memory_topic_into_translation_requests ... ok
test cli::tests::m1_t6_parses_topic_flag_and_rejects_missing_or_blank_values ... ok
```

2. `cargo build --release -p rtt-tui` — exit 0:

```text
Finished `release` profile [optimized] target(s) in 1m 02s
```

3. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check-imports.ps1 target\release\rtt.exe` — exit 0, DLL list:

```text
ADVAPI32.dll
api-ms-win-core-handle-l1-1-0.dll
api-ms-win-core-synch-l1-2-0.dll
api-ms-win-core-winrt-error-l1-1-0.dll
bcrypt.dll
bcryptprimitives.dll
combase.dll
crypt32.dll
dwmapi.dll
KERNEL32.dll
mmdevapi.dll
ntdll.dll
ole32.dll
oleaut32.dll
propsys.dll
user32.dll
ws2_32.dll
```

   Headless CLI smoke on the same binary (no TUI launched):

```text
> target\release\rtt.exe --help   (excerpt)
  --to <code>      Translate to, this run only (see below)
  --topic <text>   Session topic or domain hint, this run only
> target\release\rtt.exe --topic
Missing value for --topic (session topic text)   [exit 1]
> target\release\rtt.exe --topic="  "
Empty value for --topic (session topic text)   [exit 1]
```

4. `git diff --stat` and `git status -sb` before the code commit:

```text
 README.md                                          | 19 ++++++-
 crates/rtt-pipeline/src/engine.rs                  | 39 ++++++++++----
 crates/rtt-pipeline/src/notes.rs                   | 37 +++++++++++++
 crates/rtt-pipeline/src/runtime.rs                 | 21 ++++++--
 crates/rtt-pipeline/tests/annot_engine_tests.rs    |  1 +
 crates/rtt-pipeline/tests/brief_tests.rs           |  1 +
 crates/rtt-pipeline/tests/clear_live_tests.rs      |  1 +
 crates/rtt-pipeline/tests/compose_tests.rs         |  1 +
 crates/rtt-pipeline/tests/keep_engine_tests.rs     |  1 +
 crates/rtt-pipeline/tests/language_tests.rs        |  1 +
 .../rtt-pipeline/tests/llm_availability_tests.rs   |  2 +
 .../tests/memory_and_late_partial_tests.rs         |  1 +
 crates/rtt-pipeline/tests/notes_tests.rs           |  2 +
 crates/rtt-pipeline/tests/pipeline_tests.rs        |  3 ++
 crates/rtt-pipeline/tests/range_summary_tests.rs   |  1 +
 crates/rtt-pipeline/tests/reopen_tests.rs          |  1 +
 crates/rtt-pipeline/tests/resume_notes_tests.rs    |  2 +
 crates/rtt-pipeline/tests/resume_reply_tests.rs    |  1 +
 .../tests/speaker_attribution_tests.rs             |  1 +
 .../rtt-pipeline/tests/translation_switch_tests.rs |  1 +
 crates/rtt-runtime/src/assembly.rs                 | 24 +++++----
 crates/rtt-runtime/tests/annot_assembly_tests.rs   |  1 +
 crates/rtt-runtime/tests/assembly_tests.rs         |  4 ++
 crates/rtt-runtime/tests/compose_assembly_tests.rs |  1 +
 crates/rtt-runtime/tests/gate_tests.rs             |  1 +
 crates/rtt-runtime/tests/keep_assembly_tests.rs    |  1 +
 crates/rtt-runtime/tests/r1_gate_ids_tests.rs      |  1 +
 crates/rtt-runtime/tests/speaker_gate_tests.rs     |  4 ++
 crates/rtt-tui/src/cli.rs                          | 63 +++++++++++++++++++++-
 crates/rtt-tui/src/main.rs                         |  6 ++-
 crates/rtt-tui/src/runner.rs                       | 12 +++++
 crates/rtt-tui/tests/integration_tests.rs          |  8 +++
 32 files changed, 235 insertions(+), 28 deletions(-)
```

```text
## rtt/w3-app
 M README.md
 M crates/rtt-pipeline/src/engine.rs
 M crates/rtt-pipeline/src/notes.rs
 M crates/rtt-pipeline/src/runtime.rs
 M crates/rtt-pipeline/tests/annot_engine_tests.rs
 M crates/rtt-pipeline/tests/brief_tests.rs
 M crates/rtt-pipeline/tests/clear_live_tests.rs
 M crates/rtt-pipeline/tests/compose_tests.rs
 M crates/rtt-pipeline/tests/keep_engine_tests.rs
 M crates/rtt-pipeline/tests/language_tests.rs
 M crates/rtt-pipeline/tests/llm_availability_tests.rs
 M crates/rtt-pipeline/tests/memory_and_late_partial_tests.rs
 M crates/rtt-pipeline/tests/notes_tests.rs
 M crates/rtt-pipeline/tests/pipeline_tests.rs
 M crates/rtt-pipeline/tests/range_summary_tests.rs
 M crates/rtt-pipeline/tests/reopen_tests.rs
 M crates/rtt-pipeline/tests/resume_notes_tests.rs
 M crates/rtt-pipeline/tests/resume_reply_tests.rs
 M crates/rtt-pipeline/tests/speaker_attribution_tests.rs
 M crates/rtt-pipeline/tests/translation_switch_tests.rs
 M crates/rtt-runtime/src/assembly.rs
 M crates/rtt-runtime/tests/annot_assembly_tests.rs
 M crates/rtt-runtime/tests/assembly_tests.rs
 M crates/rtt-runtime/tests/compose_assembly_tests.rs
 M crates/rtt-runtime/tests/gate_tests.rs
 M crates/rtt-runtime/tests/keep_assembly_tests.rs
 M crates/rtt-runtime/tests/r1_gate_ids_tests.rs
 M crates/rtt-runtime/tests/speaker_gate_tests.rs
 M crates/rtt-tui/src/cli.rs
 M crates/rtt-tui/src/main.rs
 M crates/rtt-tui/src/runner.rs
 M crates/rtt-tui/tests/integration_tests.rs
?? crates/rtt-pipeline/tests/context_feedback_tests.rs
?? crates/rtt-runtime/tests/context_assembly_tests.rs
```

   The two `??` files were added in commit `24c8401` (34 files changed, 832 insertions(+), 28 deletions(-)).

Not run: a live `rtt` session against a real LLM (not allowed by the brief); prompt rendering is `W2-llm`'s scope.
