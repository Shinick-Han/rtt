# M1 Context Feedback & Local Glossary Plan (`m1-ctx`)

Date: 2026-12-02  
Target release: `v0.12.0`  
Goal: Feed active session notes (key points, pins, memos, and recent cold-start notes), a local terminology glossary (`%LOCALAPPDATA%\RTT\glossary.json`), and a session topic hint (`config.json` `context_hint` or one-shot CLI `--topic`) into RTT's translation, reply, and Say prompts through a shared `PromptContext` contract — with zero extra LLM calls and zero added latency.

---

## 1. Problem & Motivation

1. **Short sliding window**: Closed translation currently passes only the last `context_pairs` (`5`) sentence pairs; partial translation carries no prior pairs; `Say` (`Compose`) carries 4 recent lines; `Reply` carries recent transcript lines only.
2. **Unused in-process memory**: RTT already extracts live key points (`ActiveNote.keynotes`), records user pins (`k`) and memos (`m`), and loads the most recent previous note from the last 7 days at startup (`load_previous_note_record`), yet none of this feeds back into live translation, reply suggestions, or `Say`.
3. **Live Captions ASR mishearings**: Windows Live Captions frequently mishears proper nouns, product/project names, acronyms, and domain jargon (for example `"Stackbite"` heard as `"stack byte"`). Without domain terms and aliases in the system prompt, the LLM translates the misheard literal words.
4. **Foundation for M2/M3**: Introducing one clean `PromptContext` slot on `TranslateRequest`, `ReplyRequest`, and `ComposeRequest` delivers immediate self-contained value in M1 and gives M2 (Obsidian AutoRAG) and M3 (speaker memory) a stable integration point later.

---

## 2. Sizing (`anti-defensive-build`)

`Core: add PromptContext/GlossaryEntry contracts, glossary.json & context_hint loading, prompt-context rendering in rtt-llm, Active Context Card assembly in rtt-pipeline, and --topic CLI/runtime wiring, about 260 lines total (W1-base ~100 lines, W2-llm ~65 lines, W3-app ~115 lines).`

- **W1-base stop line**: 300 lines of production code (excluding tests and mechanical 1-line `prompt_context: None` compile updates on existing struct literals).
- **W2-llm stop line**: 195 lines of production code (excluding tests).
- **W3-app stop line**: 345 lines of production code (excluding tests, `README.md`, and mechanical 1-line `glossary: Vec::new()` updates on existing test struct literals).

---

## 3. Contracts (`M1-C1` through `M1-C5`)

### `M1-C1`: Shared Contracts (`rtt-core`)

1. Bump `CONTRACT_VERSION` from `7` to `8` in `crates/rtt-core/src/lib.rs` and update the `CONTRACT_VERSION` assertions in `crates/rtt-core/src/lib.rs` and `crates/rtt-core/src/notes.rs`.
2. Add two serializable structs in `crates/rtt-core/src/llm.rs` and re-export them at `rtt_core` root:
   ```rust
   /// One terminology / proper-noun entry from `glossary.json`.
   #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
   pub struct GlossaryEntry {
       /// Canonical term or proper noun (e.g. "Stackbite").
       pub term: String,
       /// Known speech-to-text mishearings or aliases (e.g. ["stack byte", "stack bite"]).
       #[serde(default, skip_serializing_if = "Vec::is_empty")]
       pub aliases: Vec<String>,
       /// Optional short domain hint (e.g. "multi-agent workspace").
       #[serde(default, skip_serializing_if = "Option::is_none")]
       pub note: Option<String>,
   }

   /// Session context shared across translation, reply, and Say prompts.
   #[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
   pub struct PromptContext {
       /// Session topic or domain hint (CLI `--topic` or `config.json` `context_hint`).
       #[serde(default, skip_serializing_if = "Option::is_none")]
       pub topic: Option<String>,
       /// Compact bullet points from active session notes (or recent previous note on cold start).
       #[serde(default, skip_serializing_if = "Vec::is_empty")]
       pub notes: Vec<String>,
       /// Local terminology and ASR-alias entries.
       #[serde(default, skip_serializing_if = "Vec::is_empty")]
       pub glossary: Vec<GlossaryEntry>,
   }
   ```
   With `PromptContext::is_empty(&self) -> bool` returning `true` when `topic` is `None`/blank, `notes` is empty, and `glossary` is empty.
3. Add `#[serde(default, skip_serializing_if = "Option::is_none")] pub prompt_context: Option<PromptContext>` to:
   - `TranslateRequest`
   - `ReplyRequest`
   - `ComposeRequest`
4. Add `#[serde(default)] pub context_hint: String` (default `""`) to `Config` in `crates/rtt-core/src/config.rs`.

### `M1-C2`: Resilient Storage Loaders (`rtt-store`)

1. **`config.json` (`crates/rtt-store/src/config.rs`)**:
   - In `parse_config_str`, parse optional `"context_hint"` using the existing `parse_trimmed_string_allow_empty` helper.
   - Missing key silently defaults to `""`; invalid type appends a startup notice and defaults to `""`.
   - `update_config_keys` already preserves untouched keys, so Settings edits never clobber `context_hint`.
2. **`glossary.json` (`crates/rtt-store/src/glossary.rs`, re-exported from `rtt_store`)**:
   - `pub const GLOSSARY_FILE_NAME: &str = "glossary.json";`
   - `pub struct GlossaryLoadResult { pub entries: Vec<GlossaryEntry>, pub notices: Vec<String> }`
   - `pub fn load_glossary(data_dir: &Path) -> GlossaryLoadResult`
   - `pub fn parse_glossary_str(raw: &str) -> GlossaryLoadResult`
   - **Missing file** (`ErrorKind::NotFound`): silently returns empty `entries` and empty `notices` without creating the file.
   - **I/O error, malformed JSON, or non-array root**: logs `warn!`, returns empty `entries` plus one user-facing startup notice.
   - **UTF-8 BOM**: strip an optional leading `\u{feff}` before JSON parsing (common when Windows users edit JSON in Notepad or PowerShell `Set-Content`).
   - **Accepted array item shapes**:
     - String: `"Stackbite"` → trimmed non-empty `term`, empty `aliases`, `note: None`.
     - Object: `{ "term": "Stackbite", "aliases": ["stack byte", "stack bite"], "note": "multi-agent workspace" }`:
       - `term`: required trimmed non-empty string.
       - `aliases`: optional array of strings; trim each item and ignore blank strings; non-array or non-string element emits a notice and ignores the bad value.
       - `note`: optional string; trimmed, empty string becomes `None`; non-string emits a notice and ignores `note`.
       - Unknown object keys are ignored.
     - Any invalid element (wrong type or missing/blank `term`) is skipped with a startup notice referencing the 1-based entry index while valid sibling entries still load.
   - **No artificial count cap in the loader**: prompt size budgeting happens once in `rtt-llm`.

### `M1-C3`: System Prompt Injection (`rtt-llm`)

1. In `crates/rtt-llm/src/prompts.rs`:
   - `pub const MAX_PROMPT_CONTEXT_CHARS: usize = 2_400;`
   - `pub fn format_prompt_context(ctx: &PromptContext) -> Option<String>`:
     - Returns `None` when `ctx.is_empty()`.
     - Normalizes internal newlines/whitespace within individual values (`topic`, `term`, `aliases`, `note`, `notes` items) to single spaces so user text cannot break section framing.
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
       Omits any section with no rendered content.
     - Enforces `<= MAX_PROMPT_CONTEXT_CHARS` (Unicode scalar chars) in priority order:
       1. Header line
       2. `Topic:` (truncated to fit remaining budget if unusually long)
       3. `Glossary:` entries in file order (omit heading if none fit)
       4. `Recent session notes:` — select the newest items that fit in the remaining budget, then render them oldest-first (omit heading if none fit).
2. In `crates/rtt-llm/src/client.rs`:
   - Add one private helper `append_prompt_context(system_prompt: &mut String, ctx: Option<&PromptContext>)` called by `build_translate_body`, `build_compose_body`, and `build_reply_body`.
   - When `prompt_context` is `None` or empty, the generated request body is **byte-identical** to before (zero token overhead when unused; all existing prompt pin tests stay untouched).
   - When non-empty, append `"\n\n"` and the formatted block to the `system` message (keeping it in the stable prompt-cache prefix).
   - Leave `build_keynotes_body`, `build_summary_body`, and `build_brief_body` unchanged.

### `M1-C4`: Active Context Card & Pipeline Wiring (`rtt-pipeline`)

1. In `crates/rtt-pipeline/src/notes.rs`:
   - Add `pub(crate) const ACTIVE_CONTEXT_MAX_NOTES: usize = 10;` and `pub(crate) const PREVIOUS_NOTE_CONTEXT_MAX_NOTES: usize = 6;`.
   - Add `NotesManager::context_notes(&self) -> Vec<String>`:
     - If `self.current` exists and `!note.keynotes.is_empty()`: return the last `ACTIVE_CONTEXT_MAX_NOTES` keynote texts (covers `Auto`, `Pin`, and `Memo`, automatically reflecting `e` edits and `Del` deletes), oldest-first.
     - Else if `self.resume_candidate` is `Some(record)`: collect all `Keynote` items from `NoteBlock::Keynotes { items }` in `record.blocks` and return the last `PREVIOUS_NOTE_CONTEXT_MAX_NOTES` non-empty texts, oldest-first.
     - Else: return `Vec::new()`.
   - Reuses `NotesManager`'s existing lifecycle with zero extra state:
     - `PipelineEngine::start()` already loads `resume_candidate` via `load_previous_note_record` (zero extra disk I/O).
     - `NotesManager` already clears `resume_candidate` once the active note gains content (first keynote/pin/memo/summary) or is resumed.
     - `NotesManager::on_clear_live` (`Ctrl+L`) already clears both `resume_candidate` and `current`, so note context clears immediately on `Ctrl+L`.
2. In `crates/rtt-pipeline/src/engine.rs`:
   - Store `glossary: Vec<GlossaryEntry>` on `PipelineEngine` (default empty) with `pub fn with_glossary(mut self, glossary: Vec<GlossaryEntry>) -> Self`.
   - Add `fn build_prompt_context(&self) -> Option<PromptContext>`:
     - `topic`: trimmed `self.config.context_hint` (`None` if empty).
     - `notes`: `self.notes.context_notes()`.
     - `glossary`: `self.glossary.clone()`.
     - Returns `None` when `ctx.is_empty()`.
   - Pass `prompt_context: self.build_prompt_context()` into all 4 live LLM request builders:
     1. `maybe_dispatch_closed` (`TranslateRequest`, closed)
     2. `maybe_dispatch_partial` (`TranslateRequest`, partial — keeps live streaming terminology consistent with closed translations and shares the same cached system prompt prefix)
     3. `on_request_reply` (`ReplyRequest`)
     4. `on_compose` (`ComposeRequest`)
   - `ClearLive` (`Ctrl+L`) clears `notes` via `self.notes.on_clear_live`, while keeping `config.context_hint` (or CLI `--topic`) and `glossary` active for the rest of the run.
3. In `crates/rtt-pipeline/src/runtime.rs`:
   - Add `pub glossary: Vec<GlossaryEntry>` to `PipelineDeps` (default `Vec::new()` in `PipelineDeps::production`), add `pub fn with_glossary(mut self, glossary: Vec<GlossaryEntry>) -> Self`, and pass `.with_glossary(deps.glossary)` inside `build_engine`.

### `M1-C5`: Runtime Assembly, CLI `--topic`, and Docs (`rtt-runtime`, `rtt-tui`, `README.md`)

1. **`rtt-runtime` (`crates/rtt-runtime/src/assembly.rs`)**:
   - Add `pub glossary: Vec<GlossaryEntry>` to `AssemblyConfig`.
   - In `prepare_assembly`: call `rtt_store::load_glossary(data_dir)`, append `loaded_glossary.notices` to `startup_notices`, and set `assembly.glossary = loaded_glossary.entries`.
   - In `AssembledRuntime::start_gated_inner`: chain `.with_glossary(cfg.glossary)` onto `PipelineDeps::production(...)`.
2. **`rtt-tui` (`cli.rs`, `runner.rs`, `main.rs`)**:
   - Add `pub topic: Option<String>` to `CliArgs`; parse `--topic <text>` and `--topic=<text>` (trimmed non-empty; return a plain error on missing or blank value).
   - Document `--topic <text>` in `USAGE` and `help_text()` (`Session topic or domain hint, this run only`).
   - Add `pub topic_override: Option<String>` to `TuiLaunchConfig` and forward `cli.topic` from `main.rs`.
   - In `run_tui_app`, apply `launch.topic_override` to `assembly_cfg.config.context_hint` in memory only (never saved to `config.json`) before starting `AssembledRuntime`.
   - Log a single `info!` startup line recording `has_topic` (boolean) and `glossary_entries` (count) — never logging secrets or transcript text.
   - Do **not** alter `F1 Settings` Overview rows or `reports/W3-review-captures.md`.
3. **`README.md`**:
   - Add a concise English `## Context & Glossary` section documenting Active Context Card, `context_hint` / `--topic`, and `%LOCALAPPDATA%\RTT\glossary.json` (with a compact example).
   - Add `glossary.json` to the `%LOCALAPPDATA%\RTT` bullet in `## Data locations`.
   - Keep `README.md` English/ASCII so `scripts/check-hangul.mjs` passes.

---

## 4. Worker Split & Execution Order (2-Wave Parallel: W1-base -> Parallel W2-llm + W3-app)

Two-wave split so shared contracts land first and the remaining two feature halves run in **true parallel** with 100% disjoint owned paths and zero merge conflicts:

| Wave | Worker | Branch / Worktree | Scope | Owned Paths |
|---|---|---|---|---|
| 1 | **W1-base** | `rtt/w1-base` / `.worktrees/w1` | `M1-C1`, `M1-C2` + compile-only `prompt_context: None` | `crates/rtt-core/src/{lib,llm,config,notes}.rs`, `crates/rtt-store/src/{lib,config,glossary}.rs`, `crates/rtt-store/tests/store_tests.rs`, compile-only `prompt_context: None` in `crates/rtt-llm/`, `crates/rtt-testkit/src/llm.rs`, `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-runtime/src/{runtime,startup}.rs`, `reports/W1-base.md` |
| 2 (parallel) | **W2-llm** | `rtt/w2-llm` / `.worktrees/w2` (from `main` after W1 merge) | `M1-C3` | `crates/rtt-llm/src/{lib,prompts,client}.rs`, `crates/rtt-llm/src/client/pin_tests.rs`, `crates/rtt-llm/tests/*.rs`, `reports/W2-llm.md` |
| 2 (parallel) | **W3-app** | `rtt/w3-app` / `.worktrees/w3` (from `main` after W1 merge) | `M1-C4`, `M1-C5` | `crates/rtt-pipeline/src/{notes,engine,runtime}.rs`, `crates/rtt-pipeline/tests/*.rs`, `crates/rtt-runtime/src/assembly.rs`, `crates/rtt-runtime/tests/*.rs`, `crates/rtt-tui/src/{cli,runner,main}.rs`, `crates/rtt-tui/tests/integration_tests.rs`, `README.md`, `reports/W3-app.md` |

---

## 5. Added Guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Strip leading UTF-8 BOM in `parse_glossary_str` | Edits `%LOCALAPPDATA%\RTT\glossary.json` in Windows Notepad or PowerShell `Set-Content` | Glossary loads normally instead of failing JSON parsing |
| Per-entry validation with skip + notice in `parse_glossary_str` | Makes a syntax/type mistake on one item in a hand-edited `glossary.json` | Startup notice naming entry `#N`; all other valid glossary entries still load |
| `MAX_PROMPT_CONTEXT_CHARS = 2_400` budget in `format_prompt_context` | Maintains a large `glossary.json` or long `context_hint` alongside 10 session notes | Context stays bounded (`Topic` → `Glossary` → newest `Notes`) without inflating latency or token cost |
| Reject missing or blank `--topic` value in `parse_cli_args` | Runs `rtt --topic` or `rtt --topic ""` | Clear CLI error message and non-zero exit |

---

## 6. Left Out, and the Result

- **Pure-Rust phonetic/fuzzy pre-matcher (Jaro-Winkler / Soundex / Levenshtein)**: left out (deferred to M1-b). All glossary entries up to the 2,400-char prompt budget go directly into the system prompt; if real-world testing shows large glossaries (>30–50 entries) need per-utterance filtering, add the matcher in M1-b.
- **Automatic term extraction in meeting briefs (`terms` field)**: left out (deferred to M1-b). `glossary.json` stays 100% user-curated so hallucinated terms cannot pollute live translations.
- **`F1 Settings` editor and status-bar badges for topic/glossary**: left out per CLI/file-first UX decision (`W3-review-captures.md` stays unchanged). Users configure via `--topic`, `config.json`, and `glossary.json`, with malformed-file notices in the existing notice bar and counts logged to `rtt.log`.
- **Live file watcher / hot-reload for `glossary.json`**: left out. Changes to `glossary.json` apply on next `rtt` launch.
- **Feeding `PromptContext` into `KeynoteRequest` / `SummaryRequest` / `BriefRequest`**: left out in M1 to avoid circular keynote-to-keynote reinforcement and keep M1 focused on live Translate, Reply, and Say requests.
- **Obsidian AutoRAG (`M2`) and speaker voiceprint memory (`M3`)**: left out of M1; both will feed the same `PromptContext` contract in later milestones.

---

## 7. Acceptance Criteria & Verification

- **`M1-T1` (`rtt-core`)**: Roundtrip tests for `GlossaryEntry`, `PromptContext`, `Config::context_hint`, `CONTRACT_VERSION == 8`, and `prompt_context: None` omitted in serialized request JSON.
- **`M1-T2` (`rtt-store`)**: Unit tests for `load_glossary` / `parse_glossary_str` (missing file silent empty, UTF-8 BOM, string and object forms, empty array, malformed JSON, non-array root, per-entry bad types with notices preserving valid siblings) and `config.json` `context_hint` parsing/fallback.
- **`M1-T3` (`rtt-llm`)**: Tests verifying byte-identical bodies when `prompt_context` is `None`/empty, formatted system-prompt injection for translate/compose/reply when non-empty, newline normalization, and `MAX_PROMPT_CONTEXT_CHARS` (`<= 2_400`) priority truncation (`Topic` → `Glossary` → newest `Notes`).
- **`M1-T4` (`rtt-pipeline`)**: Engine tests (`context_feedback_tests.rs`) verifying active keynotes/pins/memos (last 10 + edit/delete reflection), cold-start `resume_candidate` seeding (last 6) switching to active note on first keynote/pin/memo, `ClearLive` clearing note context while retaining topic and glossary, propagation to closed translate, partial translate, reply, and Say compose, and `prompt_context == None` when nothing is set.
- **`M1-T5` (`rtt-runtime`)**: Assembly test verifying `prepare_assembly` loads `glossary.json` + `config.json` (`context_hint`), forwards malformed-glossary notices into `startup_notices`, delivers them to dispatched translation requests via `AssembledRuntime::start_gated_with_prices`, and that applying an in-memory topic override does not modify `config.json` on disk.
- **`M1-T6` (`rtt-tui`)**: CLI parser tests for `--topic <text>`, `--topic=<text>`, missing/blank value errors, and `help_text()` output.
- **`M1-T7` (Workspace checks)**: `scripts/check.ps1` passes completely (fmt, clippy `-D warnings`, all workspace tests, version sync, `check-hangul`, `check-deps`); `cargo build --release -p rtt-tui` and `scripts/check-imports.ps1 target/release/rtt.exe` pass.
- **`M1-T8` (Zero regressions)**: All existing tests pass without weakening or deleting any assertion (`notes_tests`, `resume_notes_tests`, `clear_live_tests`, `compose_tests`, `client::pin_tests`, `W3-review-captures`).
