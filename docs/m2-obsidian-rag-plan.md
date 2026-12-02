# M2 Obsidian Vault AutoRAG Specification & Plan (`m2-rag`)

Date: 2026-12-03  
Target release: `v0.13.0`  
Goal: Connect `bitefoundry-obsidian` as a loosely coupled, read-only background AutoRAG backend feeding RTT's `PromptContext` (Vault Auto-Glossary + FTS5/1-hop background excerpts) — with zero extra LLM calls, zero added translation latency, zero new crates or dependencies, and silent fallback to M1-only mode when `bitefoundry-obsidian` is absent or no vault is configured.

---

## 1. Problem & Verified Baseline (`search-first`)

1. **M1 (`v0.12.0`) established the in-process loop**: `PromptContext` carries `topic`, `notes` (Active Context Card), and `glossary` (`%LOCALAPPDATA%\RTT\glossary.json`) into closed/partial translation, reply suggestions, and `Say`.
2. **Missing long-term knowledge**: Project architecture notes, people/domain terminology, and past approved `RTT/Decisions/` already live in the user's Obsidian vault, yet RTT only sees the current session and the last 7-day note's keynotes.
3. **Empirically verified `bitefoundry-obsidian` CLI surface on this machine (2026-12-03)**:
   - RTT already discovers, verifies (`--version`), spawns (`CREATE_NO_WINDOW`), and mocks `bitefoundry-obsidian` in `crates/rtt-notes/src/cli.rs` (`find_cli(CliKind::Obsidian, ...)`, `CliRunner`).
   - Benchmarked on a real 2,496-note vault (`Obsidian-Test`):
     - `bitefoundry-obsidian --json --vault <V> notes list --limit 200`: **~133 ms** (returns `notes[]` with `title`, `aliases`, `folder`, `tags`, `backlink_count`, `outgoing_count`, `rel_path`, `mtime_ms`).
     - `bitefoundry-obsidian --json --vault <V> search --limit 3 <term>`: **~243 ms** (SQLite FTS5 + Korean/CJK substring search; returns `results[]` with `rel_path`, `title`, `folder`, `snippet`, `mtime_ms`).
     - `bitefoundry-obsidian --json --vault <V> notes read --full <rel_path>`: **~27 ms** (returns `summary`, `parsed.body_plain` with frontmatter & Markdown already stripped, `outgoing_links[]` with `resolved` + `target_resolved_path`, and `backlinks[]` with `source_path`).
   - **Critical query finding**: `bitefoundry-obsidian search` treats multi-word queries as literal/AND phrases (`"Stackbite 음문"` returns `0` hits even when both words appear in the same note, and `"A OR B"` does not act as FTS5 `OR`). Single focused terms (`"Stackbite"`, `"로드맵"`, `"RTT-Roadmap"`) match reliably. Therefore RTT must extract up to **3 individual terms** and issue separate bounded `search --limit 3 <term>` queries, merging and ranking results by `(matched_term_count DESC, mtime_ms DESC)`.
   - `bitefoundry-obsidian daemon` is not running by default (`running: false`), and `serve` requires managing a server + bearer token. Direct CLI calls via `CliRunner` on RTT's existing `rtt-io` background thread need zero daemons, zero open ports, and zero new dependencies.

---

## 2. Vault Selection & Privacy Policy

M2 never silently reads an unconfigured personal Obsidian vault. Vault resolution at startup follows a strict 3-level priority implemented by `resolve_context_vault(cli_override, config_vault, notes_export)`:

1. **CLI `--vault <VAULT>` / `--vault=<VAULT>`** (one-shot, never saved to `config.json`):
   - `"off"` (ASCII case-insensitive) → M2 disabled for this run.
   - Any other non-empty trimmed string → query that vault (name, ID, or filesystem path).
2. **`config.json` `"context_vault"`** (default `""`):
   - `"off"` (ASCII case-insensitive) → M2 disabled even when Obsidian export is active.
   - Any other non-empty trimmed string → query that vault.
3. **`config.json` `"notes_export"`**:
   - If `NotesExport::Obsidian { vault, .. }` → reuse that configured vault automatically.
   - Otherwise (`Off` or `Notion`) → M2 disabled (M1-only mode, zero CLI calls).

When a vault is resolved, `bitefoundry-obsidian` discovery runs lazily on the background I/O thread (never blocking startup). If `bitefoundry-obsidian` is not installed or fails, RTT logs once (`info!` if absent, `warn!` on error) and runs M1-only silently.

---

## 3. Sizing (`anti-defensive-build`)

`Core: add PromptContext::background and VaultContextSource contract, config BOM fix + context_vault, Vault background prompt section, Obsidian CLI AutoRAG adapter (notes list + FTS5 search + 1-hop read), background pipeline scheduling/query extraction, and runtime/CLI --vault wiring, about 505 lines total (W1 ~35, W2-llm ~20, W2-rag ~210, W2-pipe ~175, W3-wire ~65).`

- **W1-m2-core stop line**: 105 lines of production code (excluding tests and mechanical `background: Vec::new()` updates on existing literals).
- **W2-m2-llm stop line**: 60 lines of production code (excluding tests).
- **W2-m2-rag stop line**: 630 lines of production code (excluding tests).
- **W2-m2-pipe stop line**: 525 lines of production code (excluding tests and mechanical `vault_context: None` literal updates).
- **W3-m2-wire stop line**: 195 lines of production code (excluding tests, `README.md`, and mechanical `vault_context: None` literal updates).

---

## 4. Contracts (`M2-C1` through `M2-C6`)

### `M2-C1`: Shared Contracts (`rtt-core`)

1. Bump `CONTRACT_VERSION` from `8` to `9` in `crates/rtt-core/src/lib.rs` and update the assertions in `crates/rtt-core/src/lib.rs` and `crates/rtt-core/src/notes.rs`.
2. In `crates/rtt-core/src/llm.rs`:
   - Add to `PromptContext`:
     ```rust
     /// Compact background excerpts retrieved from local knowledge (e.g. Obsidian vault in M2).
     #[serde(default, skip_serializing_if = "Vec::is_empty")]
     pub background: Vec<String>,
     ```
     Update `PromptContext::is_empty(&self)` to also require `self.background.is_empty()`.
   - Add trait `VaultContextSource` and re-export it at `rtt_core` root:
     ```rust
     /// Background local knowledge-base retriever feeding `PromptContext` (`m2-obsidian-rag-plan` M2-C1).
     pub trait VaultContextSource: Send + Sync {
         /// Loads domain/project/entity glossary entries from the vault once on startup.
         fn load_glossary(&self) -> Vec<GlossaryEntry>;
         /// Retrieves compact background excerpts relevant to `terms` (most relevant first).
         fn search_background(&self, terms: &[String]) -> Vec<String>;
     }
     ```
3. In `crates/rtt-core/src/config.rs`:
   - Add `#[serde(default)] pub context_vault: String` (default `""`) to `Config`.

### `M2-C2`: Config Loader (`rtt-store`)

In `crates/rtt-store/src/config.rs`:
1. Strip an optional leading UTF-8 BOM (`\u{feff}`) at the start of `parse_config_str` (observed bug reported in `reports/W1-base.md`; matches `glossary.rs`).
2. Parse optional `"context_vault"` using the existing `parse_trimmed_string_allow_empty` helper.

### `M2-C3`: System Prompt Rendering (`rtt-llm`)

In `crates/rtt-llm/src/prompts.rs`:
1. Increase `MAX_PROMPT_CONTEXT_CHARS` from `2_400` to `3_200` so topic + glossary + active session notes + up to 3 compact vault excerpts fit comfortably (~800–1,000 tokens).
2. Add `const BACKGROUND_HEADING: &str = "Vault background:";`.
3. Extend `format_prompt_context(ctx: &PromptContext)` to append `Vault background:` after `Recent session notes:` in priority order:
   1. Header
   2. `Topic:` (truncated if oversized)
   3. `Glossary:` entries in order (manual entries first, then vault auto-glossary)
   4. `Recent session notes:` (newest items that fit, rendered oldest-first)
   5. `Vault background:` (normalized via `collapse_ws`, blank entries skipped, `- <item>` in relevance order up to remaining `MAX_PROMPT_CONTEXT_CHARS`; heading omitted if 0 items fit).
4. When `ctx.background` is empty, output remains **byte-identical** to M1.

### `M2-C4`: Obsidian CLI AutoRAG Adapter (`rtt-notes`)

New module `crates/rtt-notes/src/rag.rs`, re-exported from `crates/rtt-notes/src/lib.rs`:
- Constants:
  - `pub const RAG_CLI_TIMEOUT: Duration = Duration::from_secs(5);`
  - `pub const VAULT_GLOSSARY_LIST_LIMIT: usize = 200;`
  - `pub const VAULT_GLOSSARY_MAX_ENTRIES: usize = 25;`
  - `pub const VAULT_SEARCH_MAX_TERMS: usize = 3;`
  - `pub const VAULT_SEARCH_LIMIT_PER_TERM: usize = 3;`
  - `pub const VAULT_MAX_BACKGROUND_ITEMS: usize = 3;`
  - `pub const VAULT_PRIMARY_READS: usize = 2;`
  - `pub const VAULT_EXCERPT_MAX_CHARS: usize = 280;`
- `pub fn resolve_context_vault(cli_override: Option<&str>, config_vault: &str, notes_export: &NotesExport) -> Option<String>`:
  - Implements §2 priority (`cli_override` → `config_vault` → `notes_export` Obsidian vault; `"off"` case-insensitively returns `None`).
- `pub struct ObsidianContextSource`:
  - Constructors:
    - `ObsidianContextSource::system(vault: String, exclude_review_folder: Option<String>) -> Self` (uses `SystemCliRunner` and process `PATH`)
    - `ObsidianContextSource::with_runner(vault: String, exclude_review_folder: Option<String>, runner: Arc<dyn CliRunner>, path_override: Option<OsString>) -> Self` (deterministic unit tests)
  - Lazily resolves `bitefoundry-obsidian` once via `OnceLock<Option<PathBuf>>` using `crate::cli::find_cli(CliKind::Obsidian, ...)`. Logs once at `info!` if not installed and returns empty vectors on subsequent calls without re-probing `PATH`.
  - **`VaultContextSource::load_glossary`**:
    - Runs `["--json", "--vault", &self.vault, "notes", "list", "--limit", "200"]` with `RAG_CLI_TIMEOUT`.
    - Parses `notes[]` (`title`, `aliases`, `rel_path`, `backlink_count`, `outgoing_count`, `mtime_ms`).
    - Filters out:
      - blank titles
      - `rel_path` inside `.trash/` (any path segment `.trash`, case-insensitive) or under `<exclude_review_folder>/Review/` (or `/Review/` when under default `RTT/Review/`)
      - timestamped RTT note titles starting with `"RTT 20"`
      - pure `YYYY-MM-DD` date titles (10 ASCII chars `dddd-dd-dd`).
    - Sorts by `(backlink_count + outgoing_count) DESC`, then `mtime_ms DESC`, then `title ASC`.
    - Deduplicates by lowercase `title` and keeps up to `VAULT_GLOSSARY_MAX_ENTRIES` (`25`), returning `GlossaryEntry { term: title, aliases: trimmed_non_empty_aliases, note: None }`.
  - **`VaultContextSource::search_background(&self, terms: &[String])`**:
    - Takes up to `VAULT_SEARCH_MAX_TERMS` (`3`) non-empty trimmed terms. If empty, returns `Vec::new()` without invoking CLI.
    - For each term, runs `["--json", "--vault", &self.vault, "search", "--limit", "3", term]` with `RAG_CLI_TIMEOUT`.
    - Aggregates `results[]` by `rel_path`, skipping `.trash/` and excluded `Review/` paths (keeping `Decisions/` and normal vault notes!).
    - Ranks unique `rel_path`s by `(matched_term_count DESC, mtime_ms DESC, rel_path ASC)`, taking top `VAULT_PRIMARY_READS` (`2`).
    - Reads each primary hit via `["--json", "--vault", &self.vault, "notes", "read", "--full", rel_path]` with `RAG_CLI_TIMEOUT`.
    - Builds one excerpt per readable note from `parsed.body_plain` (falling back to `raw_markdown` if absent):
      - Collapse whitespace runs to single spaces; if a search term matches case-insensitively inside the text, take a bounded window around the first match (up to `VAULT_EXCERPT_MAX_CHARS` chars, starting slightly before the match on a char boundary); otherwise take the leading `VAULT_EXCERPT_MAX_CHARS` chars.
      - Format as `format!("[{title}] {excerpt}")` (skipping empty bodies).
    - **1-hop graph neighbor**: if fewer than `VAULT_MAX_BACKGROUND_ITEMS` (`3`) excerpts were collected and hit #1 was read, look for the first eligible neighbor path not already read and not excluded:
      1. First `outgoing_links[]` entry with `resolved == true` and non-empty `target_resolved_path`
      2. Else first `backlinks[]` entry with non-empty `source_path`
      - Read that 1 neighbor via `notes read --full` and append `[{title}] {excerpt}` if non-empty.
    - Individual read/search failures log `warn!` and skip that item while keeping successful results.

### `M2-C5`: Pipeline Scheduling & Query Extraction (`rtt-pipeline`)

1. New module `crates/rtt-pipeline/src/vault.rs`:
   - `pub const VAULT_REFRESH_INTERVAL_MS: u64 = 45_000;`
   - `pub const VAULT_MAX_QUERY_TERMS: usize = 3;`
   - `pub(crate) fn extract_query_terms(topic: Option<&str>, notes: &[String], recent_captions: &[String], known_terms: &[GlossaryEntry]) -> Vec<String>`:
     - Pure, deterministic, zero-LLM extractor:
       1. Match known canonical terms / aliases from `known_terms` (case-insensitive substring match against `topic`, newest 3 `notes`, newest 5 `recent_captions`), emitting the canonical `term` first (highest precision).
       2. Fill remaining slots (up to `3`) from `topic`, then newest 3 `notes`, then newest 5 `recent_captions`:
          - Prefer capitalized/mixed-case/hyphenated/acronym ASCII words (len `>= 3`, excluding a compact ~30-word common English stopword list) and Hangul/CJK words (len `>= 2` chars, excluding a small common Korean filler list), then other non-stopword topic tokens (len `>= 3`).
       3. Deduplicate case-insensitively and cap at `VAULT_MAX_QUERY_TERMS` (`3`).
   - `pub(crate) fn merge_glossary(manual: &[GlossaryEntry], vault: &[GlossaryEntry]) -> Vec<GlossaryEntry>`:
     - Preserves all `manual` entries in order first, then appends `vault` entries whose lowercased `term` is not already present (case-insensitive dedupe).
2. In `crates/rtt-pipeline/src/engine.rs`:
   - Add `PipelineAction::LoadVaultGlossary` and `PipelineAction::SearchVaultContext { generation: u64, terms: Vec<String> }`.
   - Add `PipelineInput::VaultGlossaryLoaded { entries: Vec<GlossaryEntry> }` and `PipelineInput::VaultContextLoaded { generation: u64, background: Vec<String> }`.
   - Add `PipelineEngine::with_vault_context_enabled(mut self, enabled: bool) -> Self` (default `false`).
   - State on `PipelineEngine`: `vault_context_enabled`, `vault_glossary`, `vault_background`, `vault_generation`, `vault_glossary_loaded`, `vault_search_in_flight`, `last_vault_query_at`, `last_vault_query_key`, `vault_dirty`.
   - Lifecycle:
     - **Startup**: on `start()` (or first `handle()` tick when `vault_context_enabled` and `!vault_glossary_loaded`), emit `PipelineAction::LoadVaultGlossary` once. If `topic` or cold-start `notes` are non-empty, mark `vault_dirty = true`.
     - **Glossary arrival (`VaultGlossaryLoaded`)**: store `vault_glossary`; if `vault_dirty` (or topic/notes non-empty), immediately attempt a background search (`maybe_dispatch_vault_search`) so startup warm-up happens right after glossary loads.
     - **Live signals**: closed caption arrival, keynote result, pin (`k`), memo (`m`), and note item edit mark `vault_dirty = true`.
     - **Scheduling (`maybe_dispatch_vault_search`, called on `Tick` and after `VaultGlossaryLoaded`)**:
       - Skip if `!vault_context_enabled`, `vault_search_in_flight`, or `!vault_dirty`.
       - Skip if `last_vault_query_at` is `Some(prev)` and `now.saturating_elapsed_ms(prev) < VAULT_REFRESH_INTERVAL_MS`.
       - Extract terms via `extract_query_terms(topic, &notes, &recent_closed_captions, &merged_glossary)`.
       - Build normalized sorted lowercase key `query_key`; if empty or `query_key == self.last_vault_query_key`, clear `vault_dirty = false` and skip (zero redundant CLI calls!).
       - Otherwise set `vault_search_in_flight = true`, `vault_dirty = false`, `last_vault_query_at = Some(now)`, `last_vault_query_key = query_key`, and emit `PipelineAction::SearchVaultContext { generation: self.vault_generation, terms }`.
     - **Search arrival (`VaultContextLoaded`)**: set `vault_search_in_flight = false`; if `generation == self.vault_generation`, store `self.vault_background = background`; otherwise discard stale pre-clear result.
     - **`ClearLive` (`Ctrl+L`)**: increment `vault_generation`, clear `vault_background`, clear `last_vault_query_key`, reset `last_vault_query_at = None`, set `vault_dirty = !self.config.context_hint.trim().is_empty()`. Preserve `vault_glossary`.
     - **`build_prompt_context`**: uses `merge_glossary(&self.glossary, &self.vault_glossary)` and `background: self.vault_background.clone()`.
3. In `crates/rtt-pipeline/src/runtime.rs`:
   - Add `pub vault_context: Option<Arc<dyn VaultContextSource>>` to `PipelineDeps` (default `None` in `PipelineDeps::production`), add `pub fn with_vault_context(mut self, source: Arc<dyn VaultContextSource>) -> Self`.
   - Pass `.with_vault_context_enabled(deps.vault_context.is_some())` in `build_engine`.
   - Execute `PipelineAction::LoadVaultGlossary` and `PipelineAction::SearchVaultContext` on `spawner.spawn_io(...)` (reusing the existing `rtt-io` worker thread and `ManualSpawner::drain_io()` in tests — zero new threads!).

### `M2-C6`: Runtime Assembly, CLI `--vault`, and Docs (`rtt-runtime`, `rtt-tui`, `README.md`)

1. **`crates/rtt-runtime/src/assembly.rs`**:
   - Add `pub vault_context: Option<Arc<dyn VaultContextSource>>` to `AssemblyConfig`.
   - Add helper `pub fn build_obsidian_context_source(config: &Config, cli_vault: Option<&str>) -> Option<Arc<dyn VaultContextSource>>`:
     - Calls `rtt_notes::resolve_context_vault(cli_vault, &config.context_vault, &config.notes_export)`.
     - Extracts export folder when `config.notes_export` is `NotesExport::Obsidian { folder, .. }`.
     - Returns `Some(Arc::new(ObsidianContextSource::system(vault, export_folder)))`.
   - In `prepare_assembly`: set `vault_context: build_obsidian_context_source(&loaded.config, None)`.
   - In `AssembledRuntime::start_gated_inner`: if `let Some(source) = cfg.vault_context`, chain `.with_vault_context(source)` on `PipelineDeps::production(...)`.
2. **`crates/rtt-tui` (`cli.rs`, `runner.rs`, `main.rs`)**:
   - Add `pub vault: Option<String>` to `CliArgs`; parse `--vault <name>` and `--vault=<name>` (trimmed non-empty; error on missing or blank value).
   - Update `USAGE` and `help_text()`:
     `  --vault <name>   Obsidian vault for context ("off" to disable), this run only`
   - Add `pub vault_override: Option<String>` to `TuiLaunchConfig`, forward `cli.vault` from `main.rs` (log `has_vault_override={}`), and apply in `run_tui_app` via `build_obsidian_context_source(&assembly_cfg.config, Some(vault))` in memory only (never written to `config.json`).
   - Include `has_vault_context={}` in `run_tui_app`'s existing `prompt context (...)` `log::info!` line.
   - Do **not** alter `F1 Settings` layout or `reports/W3-review-captures.md`.
3. **`README.md`**:
   - Update `## Context & Glossary` concisely (English/ASCII) to explain Obsidian AutoRAG (`context_vault` in `config.json`, automatic reuse of configured Obsidian export vault, one-shot `rtt --vault <name|off>`, Vault Auto-Glossary, background FTS5 + 1-hop context, silent M1-only fallback when `bitefoundry-obsidian` is absent).

---

## 5. Worker Split & Execution Order (3-Wave Parallel)

| Wave | Worker | Branch / Worktree | Scope | Owned Paths |
|---|---|---|---|---|
| 1 | **W1-m2-core** | `rtt/w1-m2-core` / `.worktrees/w1` | `M2-C1`, `M2-C2` + compile-only `background: Vec::new()` | `crates/rtt-core/src/{lib,llm,config,notes}.rs`, `crates/rtt-store/src/config.rs`, `crates/rtt-store/tests/store_tests.rs`, compile-only `background: Vec::new()` in `crates/rtt-llm/src/{prompts,client/pin_tests}.rs`, `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-pipeline/tests/context_feedback_tests.rs`, `crates/rtt-runtime/tests/context_assembly_tests.rs`, `reports/W1-m2-core.md` |
| 2 (parallel) | **W2-m2-llm** | `rtt/w2-m2-llm` / `.worktrees/w2` | `M2-C3` | `crates/rtt-llm/src/prompts.rs`, `crates/rtt-llm/src/client/pin_tests.rs`, `reports/W2-m2-llm.md` |
| 2 (parallel) | **W2-m2-rag** | `rtt/w2-m2-rag` / `.worktrees/w3` | `M2-C4` | `crates/rtt-notes/src/lib.rs`, `crates/rtt-notes/src/rag.rs` (new), `crates/rtt-notes/tests/rag_tests.rs` (new), `reports/W2-m2-rag.md` |
| 2 (parallel) | **W2-m2-pipe** | `rtt/w2-m2-pipe` / `.worktrees/w4` | `M2-C5` | `crates/rtt-pipeline/src/{lib,vault,engine,runtime}.rs`, `crates/rtt-pipeline/tests/*.rs` (incl. new `vault_context_tests.rs`), `reports/W2-m2-pipe.md` |
| 3 | **W3-m2-wire** | `rtt/w3-m2-wire` / `.worktrees/w5` | `M2-C6` | `crates/rtt-runtime/src/assembly.rs`, `crates/rtt-runtime/tests/*.rs`, `crates/rtt-tui/src/{cli,runner,main}.rs`, `crates/rtt-tui/tests/integration_tests.rs`, `README.md`, `reports/W3-m2-wire.md` |

Wave 2 runs **3 workers in true parallel** with **100% disjoint owned paths** and zero merge conflicts.

---

## 6. Added Guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Strip leading UTF-8 BOM in `parse_config_str` (`rtt-store`) | Edits `config.json` with Notepad or PowerShell 5.1 `Set-Content -Encoding UTF8` (observed defect from `W1-base`) | `config.json` loads normally instead of resetting all settings to defaults |
| Opt-in vault resolution (`--vault` / `context_vault` / `notes_export: Obsidian`; `"off"` disables) | Installs `bitefoundry-obsidian` with personal vaults without configuring RTT to use Obsidian | RTT stays in M1-only mode and never sends notes from unconfigured vaults to an LLM |
| `RAG_CLI_TIMEOUT = 5s` + `OnceLock` CLI discovery + single-flight `vault_search_in_flight` | Runs without `bitefoundry-obsidian` installed, or on a slow disk / busy vault | Zero startup delay, zero retry storm, silent M1-only fallback with one log entry |
| 45s refresh interval + `last_vault_query_key` debounce | Steady conversation on the same topic for minutes | No redundant `bitefoundry-obsidian search` invocations |
| `vault_generation` check on `VaultContextLoaded` | Presses `Ctrl+L` (`ClearLive`) while a background vault search is in flight | Stale pre-clear background excerpts are dropped cleanly |
| Exclude `.trash/`, `Review/`, `RTT 20*`, and `YYYY-MM-DD` Daily Notes | Exports live RTT notes or keeps Daily Notes / trashed drafts in the same vault | Auto-glossary and background context stay focused on real concepts, projects, and approved Decisions |

---

## 7. Left Out, and the Result

- **`bitefoundry-obsidian serve` HTTP client / daemon lifecycle**: left out. CLI via existing `CliRunner` takes ~130–240 ms off-thread on 2,500-note vaults with zero daemon/port/token management.
- **Vector embeddings / `sqlite-vec` inside RTT**: left out. If `bitefoundry-obsidian search` later upgrades to hybrid FTS5 + vector search, RTT inherits it automatically via the same CLI call.
- **LLM-based query generation or reranking**: left out. Keeps M2 at zero extra LLM cost and zero extra latency; deterministic keyword + known-term matching handles query construction.
- **`F1 Settings` UI row / status-bar indicator for `context_vault`**: left out (CLI/config-first; keeps `W3-review-captures.md` unchanged; selecting Obsidian under `Settings -> Notes -> Export to` already enables M2 automatically).
- **Multi-hop (`depth >= 2`) graph traversal or full-note dumping**: left out. Top 2 search hits + at most 1 resolved 1-hop neighbor (`<= 280` chars each) stay compact inside the 3,200-char prompt budget.
- **Automatic `bitefoundry-obsidian reindex` calls**: left out. RTT accesses the vault strictly read-only during AutoRAG.

---

## 8. Acceptance Criteria & Verification

- **`M2-T1` (`rtt-core`)**: `CONTRACT_VERSION == 9`, `PromptContext` with `background` serde roundtrip & `is_empty()`, `Config::context_vault` default/roundtrip.
- **`M2-T2` (`rtt-store`)**: `config.json` UTF-8 BOM loading, `context_vault` trimmed/default/invalid-type handling, and preservation across `update_config_keys`.
- **`M2-T3` (`rtt-llm`)**: `MAX_PROMPT_CONTEXT_CHARS == 3_200`, byte-identical output when `background` is empty, `Vault background:` rendering in translate/compose/reply system prompts, and priority truncation (`Topic` → `Glossary` → newest `Notes` → `Vault background`).
- **`M2-T4` (`rtt-notes`)**: Offline `CliRunner`-mocked tests in `crates/rtt-notes/tests/rag_tests.rs` verifying `resolve_context_vault` (all priority & `"off"` cases), `load_glossary` (filtering `RTT 20*`/dates/`.trash`/`Review/`, sorting by link degree + `mtime_ms`, cap 25, silent empty on missing CLI), and `search_background` (multi-term merge & ranking, `body_plain` match-window excerpting, 1-hop `outgoing_links` and `backlinks` fallback, cap 3, partial-failure tolerance).
- **`M2-T5` (`rtt-pipeline`)**: Deterministic `PipelineDriver` + `ManualClock` + `ManualSpawner` tests (`vault_context_tests.rs`) verifying `extract_query_terms` (known terms prioritized, ASCII + Korean/CJK extraction, stopword filtering, cap 3), `merge_glossary` (manual precedence + case-insensitive dedupe), startup glossary load + warm-up search, 45s throttle & query-key debounce, single-flight guard, `ClearLive` dropping stale in-flight results while keeping `vault_glossary`, and propagation into closed/partial translate, reply, and Say requests.
- **`M2-T6` (`rtt-runtime` + `rtt-tui`)**: Assembly test verifying `build_obsidian_context_source` resolution, fake `VaultContextSource` end-to-end flow through `AssembledRuntime::start_gated_with_prices` into dispatched requests, in-memory `--vault` override not touching `config.json`, and `cli.rs` tests for `--vault <name>`, `--vault=off`, missing/blank errors, and `help_text()`.
- **`M2-T7` (Workspace & release)**: `scripts/check.ps1` passes completely, `cargo build --release -p rtt-tui` succeeds, `scripts/check-imports.ps1 target/release/rtt.exe` passes, and orchestrator runs a safe read-only verification against real `Agent-Knowledge` after merge.
