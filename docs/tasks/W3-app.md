# W3-app — M1 Active Context Card, Runtime/CLI `--topic` Wiring & Docs (`w3-app`)

Goal: Implement `M1-C4` (`rtt-pipeline` Active Context Card from live notes and cold-start previous note + `glossary` wiring into closed/partial translate, reply, and Say compose requests) and `M1-C5` (`rtt-runtime` `glossary.json` loading in `prepare_assembly`, `rtt-tui` one-shot `--topic` CLI flag, and English `README.md` docs), running in parallel with `W2-llm`.
Size: core about 115 lines of production code; stop and report if production code changes pass 345 lines (tests, `README.md`, and mechanical 1-line `glossary: Vec::new()` updates on existing test struct literals excluded).
Don't: touch `rtt-core`, `rtt-store`, `rtt-llm`, `F1 Settings` layout, or `reports/W3-review-captures.md`; no fuzzy/phonetic matcher, no file watchers, no extra note state, no persistence of `--topic` to `config.json`.
Done when: `M1-C4`, `M1-C5`, and `M1-T4` through `M1-T8` are implemented, `scripts/check.ps1`, `cargo build --release -p rtt-tui`, and `scripts/check-imports.ps1 target/release/rtt.exe` pass, and `reports/W3-app.md` is written and committed on `rtt/w3-app`.
Objections: one section in `reports/W3-app.md`, with `file:line` evidence.

---

## Mandatory Reading

Before editing any file, read:
1. `docs/tasks/COMMON.md` (note: your owned paths below supersede the older W0-W4 table in `COMMON.md`).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md` and follow it.
3. `docs/m1-context-plan.md` (especially `M1-C4`, `M1-C5`, and `M1-T4`..`M1-T8`).

## Workspace & Git Rules

- Work only in `.worktrees/w3` on branch `rtt/w3-app` (branched from `main` after `W1-base` merges).
- Verify `git rev-parse --show-toplevel` and `git branch --show-current` before making edits.
- Never commit to `main`, never push, never publish, never run `git worktree prune`.
- Never launch visible windows, steal focus, play audio, touch `%LOCALAPPDATA%\RTT\` or `Documents\RTT\`, or make live external LLM/network calls during tests.
- Commit format: `w3: <summary>`.

## Owned Paths

- `crates/rtt-pipeline/src/notes.rs`
- `crates/rtt-pipeline/src/engine.rs`
- `crates/rtt-pipeline/src/runtime.rs`
- `crates/rtt-pipeline/tests/*.rs` (including new `crates/rtt-pipeline/tests/context_feedback_tests.rs`)
- `crates/rtt-runtime/src/assembly.rs`
- `crates/rtt-runtime/tests/*.rs`
- `crates/rtt-tui/src/cli.rs`
- `crates/rtt-tui/src/runner.rs`
- `crates/rtt-tui/src/main.rs`
- `crates/rtt-tui/tests/integration_tests.rs`
- `README.md`
- `reports/W3-app.md`

Do not modify any other file (another worker `W2-llm` is running in parallel on `crates/rtt-llm/`).

## Tasks

### 1. `M1-C4`: Active Context Card & Pipeline Wiring (`rtt-pipeline`)
- In `crates/rtt-pipeline/src/notes.rs`:
  - Add `pub(crate) const ACTIVE_CONTEXT_MAX_NOTES: usize = 10;` and `pub(crate) const PREVIOUS_NOTE_CONTEXT_MAX_NOTES: usize = 6;`.
  - Implement `NotesManager::context_notes(&self) -> Vec<String>`:
    - If `self.current` exists and `!note.keynotes.is_empty()`, return the last `ACTIVE_CONTEXT_MAX_NOTES` keynote texts (covers `Auto`, `Pin`, `Memo`), oldest-first.
    - Else if `self.resume_candidate` is `Some(record)`, collect all `Keynote` items from `NoteBlock::Keynotes { items }` in `record.blocks` and return the last `PREVIOUS_NOTE_CONTEXT_MAX_NOTES` non-empty texts, oldest-first.
    - Else return `Vec::new()`.
  - Do not add parallel note state; reuse `NotesManager`'s existing `current` / `resume_candidate` / `on_clear_live` lifecycle.
- In `crates/rtt-pipeline/src/engine.rs`:
  - Add `glossary: Vec<GlossaryEntry>` field on `PipelineEngine` (default `Vec::new()`) and `pub fn with_glossary(mut self, glossary: Vec<GlossaryEntry>) -> Self`.
  - Add `fn build_prompt_context(&self) -> Option<PromptContext>` combining trimmed `self.config.context_hint` (if non-empty), `self.notes.context_notes()`, and `self.glossary.clone()`, returning `None` when `ctx.is_empty()`.
  - Replace the 4 `prompt_context: None` placeholders (`maybe_dispatch_closed`, `maybe_dispatch_partial`, `on_request_reply`, `on_compose`) with `prompt_context: self.build_prompt_context()`.
- In `crates/rtt-pipeline/src/runtime.rs`:
  - Add `pub glossary: Vec<GlossaryEntry>` to `PipelineDeps` (default `Vec::new()` in `PipelineDeps::production`), add `pub fn with_glossary(mut self, glossary: Vec<GlossaryEntry>) -> Self`, and pass `.with_glossary(deps.glossary)` in `build_engine`.
- Update existing `PipelineDeps { ... }` literals in `crates/rtt-pipeline/tests/*.rs` with `glossary: Vec::new()`.
- Add `crates/rtt-pipeline/tests/context_feedback_tests.rs` (`M1-T4`) covering:
  - `prompt_context == None` when topic, notes, and glossary are empty.
  - Active note keynotes (`Auto`, `Pin`, `Memo`) capped to last 10 (oldest-first), updated on edit/delete, flowing into closed translate, partial translate, reply, and Say compose requests.
  - Cold-start `resume_candidate` seeding last 6 keynotes before new keynotes arrive, and switching to active note once first keynote/pin/memo arrives.
  - `ClearLive` (`Ctrl+L`) clearing `prompt_context.notes` immediately while preserving configured `topic` and `glossary`.

### 2. `M1-C5`: Runtime Assembly, CLI `--topic`, and `README.md`
- **`crates/rtt-runtime/src/assembly.rs`**:
  - Add `pub glossary: Vec<GlossaryEntry>` to `AssemblyConfig`.
  - In `prepare_assembly`: call `rtt_store::load_glossary(data_dir)`, extend `startup_notices` with `loaded_glossary.notices`, and set `assembly.glossary = loaded_glossary.entries`.
  - In `AssembledRuntime::start_gated_inner`: chain `.with_glossary(cfg.glossary)` on `PipelineDeps::production(...)`.
  - Update existing `AssemblyConfig { ... }` literals in `crates/rtt-runtime/tests/*.rs` and `crates/rtt-tui/tests/integration_tests.rs` with `glossary: Vec::new()`.
  - Add an assembly test (`M1-T5`) verifying `prepare_assembly` loads `glossary.json` + `config.json` (`context_hint`), forwards malformed-glossary notices into `startup_notices`, delivers them to dispatched translation requests via `AssembledRuntime::start_gated_with_prices`, and that overriding `assembly.config.context_hint` in memory does not modify `config.json` on disk.
- **`crates/rtt-tui/src/cli.rs`**:
  - Add `pub topic: Option<String>` to `CliArgs`.
  - Parse `--topic <text>` and `--topic=<text>` (trimmed non-empty; return error on missing or blank value).
  - Update `USAGE` and `help_text()` (`  --topic <text>   Session topic or domain hint, this run only`).
  - Add unit tests (`M1-T6`) covering `--topic <text>`, `--topic=<text>`, missing/blank value errors, and `help_text()`.
- **`crates/rtt-tui/src/runner.rs` & `crates/rtt-tui/src/main.rs`**:
  - Add `pub topic_override: Option<String>` to `TuiLaunchConfig` and wire `topic_override: cli.topic` in `main.rs` (logging `has_topic_override={}` in startup `log::info!`).
  - In `run_tui_app`, apply `launch.topic_override` to `assembly_cfg.config.context_hint` in memory only (never persist to `config.json`), and emit one `log::info!` summarizing `has_topic` and `glossary_entries`.
- **`README.md`**:
  - Add a concise English `## Context & Glossary` section covering Active Context Card, `context_hint` / `--topic`, and `%LOCALAPPDATA%\RTT\glossary.json` with a short JSON example.
  - Mention `glossary.json` in the `%LOCALAPPDATA%\RTT` bullet under `## Data locations`.
  - Keep `README.md` English/ASCII (`scripts/check-hangul.mjs` must pass).

## Verification

Run and record exact output in `reports/W3-app.md`:
1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`
2. `cargo build --release -p rtt-tui`
3. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check-imports.ps1 target\release\rtt.exe`
4. `git diff --stat` and `git status -sb`

## Completion Report (`reports/W3-app.md`)

Follow `anti-defensive-build` section 5 strictly:
1. First sentence: done or not.
2. `Core: estimated 115, actual M. Added: code X lines, tests Y lines.`
3. **Added guards** table.
4. **Left out, and the result**.
5. **For the owner** (objections/observations with `file:line`, if any).
6. Exact verification command results (including `check-imports.ps1` DLL list).

Commit your work on `rtt/w3-app` and notify the coordinator via `stackbite-room report --to terminal_63c3904555ff3d0669895efe283be062 --state completed --message-file <short summary>`.
