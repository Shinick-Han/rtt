# M2 Obsidian Vault AutoRAG Specification & Plan (`m2-rag`)

Date: 2026-12-03  
Target release: `v0.13.0`  
Goal: Connect `bitefoundry-obsidian` as a read-only background AutoRAG backend feeding RTT's `PromptContext` (Vault Auto-Glossary + FTS5/1-hop background excerpts) — with zero extra LLM calls, zero added translation latency, zero new crates or dependencies, and silent M1-only behavior when no vault is configured.

---

## 1. Problem & Verified Baseline (`search-first`)

1. **M1 (`v0.12.0`) established the in-process loop**: `PromptContext` carries `topic`, `notes` (Active Context Card), and `glossary` (`%LOCALAPPDATA%\RTT\glossary.json`) into closed/partial translation, reply suggestions, and `Say`.
2. **Missing long-term knowledge**: Project notes, terminology, and approved `RTT/Decisions/` already live in the user's Obsidian vault, yet RTT only sees the current session and the last 7-day note's keynotes.
3. **Empirically verified `bitefoundry-obsidian` CLI surface (2026-12-03)**:
   - RTT already discovers, verifies (`--version`), spawns (`CREATE_NO_WINDOW`), and mocks `bitefoundry-obsidian` in `crates/rtt-notes/src/cli.rs` (`find_cli(CliKind::Obsidian, ...)`, `CliRunner`).
   - Benchmarked on a real 2,496-note vault (`Obsidian-Test`):
     - `bitefoundry-obsidian --json --vault <V> notes list --all`: **472 ms / 1.37 MB** (well below `MAX_PIPE_BYTES = 4 MB`; returns every note's `title`, `aliases`, `rel_path`, `backlink_count`, `outgoing_count`, `mtime_ms` without alphabetical truncation).
     - `bitefoundry-obsidian --json --vault <V> search --limit 3 <term>`: **243 ms** (SQLite FTS5 + Korean/CJK substring search; returns `results[]` with `rel_path`, `title`, `snippet`, `mtime_ms`).
     - `bitefoundry-obsidian --json --vault <V> notes read --full <rel_path>`: **27 ms** (returns `summary`, `parsed.body_plain` with frontmatter & Markdown already stripped, `outgoing_links[]` with `resolved` + `target_resolved_path`, and `backlinks[]` with `source_path`).
   - **Critical query finding**: `bitefoundry-obsidian search` treats multi-word queries as literal/AND phrases (`"Stackbite 음문"` and `"A OR B"` return `0` hits), whereas individual focused terms (`"Stackbite"`, `"로드맵"`, `"RTT-Roadmap"`) match reliably. RTT therefore extracts up to **3 individual terms**, issues bounded `search --limit 3 <term>` calls, and merges/ranks results by `(matched_term_count DESC, mtime_ms DESC)`.
   - `bitefoundry-obsidian daemon` is off by default and `serve` requires server/token lifecycle management. Reusing `CliRunner` on RTT's existing `rtt-io` thread needs zero daemons, zero open ports, zero new threads, and zero new dependencies.

---

## 2. Vault Selection & Outcomes

M2 never silently reads an unconfigured personal Obsidian vault. Vault resolution at startup follows `resolve_context_vault(cli_override, config_vault, notes_export)`:

1. **CLI `--vault <VAULT>` / `--vault=<VAULT>`** (one-shot, never saved to `config.json`):
   - `"off"` (ASCII case-insensitive) → M2 disabled for this run.
   - Any other non-empty trimmed string → query that vault (name, ID, or path).
2. **`config.json` `"context_vault"`** (default `""`):
   - `"off"` (ASCII case-insensitive) → M2 disabled even when Obsidian export is active.
   - Any other non-empty trimmed string → query that vault.
3. **`config.json` `"notes_export"`**:
   - `NotesExport::Obsidian { vault, .. }` → reuse that vault automatically.
   - `Off` or `Notion` → M2 disabled (silent M1-only mode, zero CLI calls, zero notices).

**Two outcomes (`anti-defensive-build`)**:
- When no vault is resolved: M1-only mode, zero CLI calls, zero notices.
- When a vault IS resolved: startup loads the vault glossary off-thread. If `bitefoundry-obsidian` is missing or the requested vault fails (`vault_not_found`, invalid JSON, timeout), RTT shows **one actionable startup notice** (e.g. `Obsidian context unavailable: bitefoundry-obsidian not found.` or `Could not load Obsidian context for '<vault>': <reason>`) and continues in M1-only mode. Transient errors during later background searches log `warn!` and keep retrying on the next topic change.

---

## 3. Sizing (`anti-defensive-build`)

`Core: add PromptContext::background & VaultContextSource contracts, config BOM fix + context_vault, Vault background prompt section, Obsidian CLI AutoRAG adapter (notes list --all + FTS5 search + 1-hop read), background pipeline scheduling/query extraction, and runtime/CLI --vault wiring, about 495 lines total (W1-base ~55, W2-rag ~195, W2-pipe ~180, W3-wire ~65).`

- **W1-m2-base stop line**: 165 lines of production code (excluding tests and mechanical `background: Vec::new()` compile updates).
- **W2-m2-rag stop line**: 585 lines of production code (excluding tests).
- **W2-m2-pipe stop line**: 540 lines of production code (excluding tests and mechanical `vault_context: None` test literal updates).
- **W3-m2-wire stop line**: 195 lines of production code (excluding tests, `README.md`, and mechanical `vault_context: None` test literal updates).

---

## 4. Contracts (`M2-C1` through `M2-C6`)

### `M2-C1`: Shared Contracts (`rtt-core`)

1. Bump `CONTRACT_VERSION` from `8` to `9` in `crates/rtt-core/src/lib.rs` and update assertions in `crates/rtt-core/src/lib.rs` and `crates/rtt-core/src/notes.rs`.
2. In `crates/rtt-core/src/llm.rs` (re-exported at `rtt_core` root):
   - Add to `PromptContext`:
     ```rust
     /// Compact background excerpts retrieved from local knowledge (e.g. Obsidian vault in M2).
     #[serde(default, skip_serializing_if = "Vec::is_empty")]
     pub background: Vec<String>,
     ```
     Update `PromptContext::is_empty(&self)` to check `self.background.is_empty()`.
   - Add `VaultGlossaryLoad` and `VaultContextSource`:
     ```rust
     /// Startup result of loading vault-derived glossary terms (`m2-obsidian-rag-plan` M2-C1).
     #[derive(Debug, Clone, Default, PartialEq, Eq)]
     pub struct VaultGlossaryLoad {
         /// Vault note titles and aliases ordered by link degree and recency.
         pub entries: Vec<GlossaryEntry>,
         /// Optional user-facing startup notice when the configured vault could not be queried.
         pub notice: Option<String>,
     }

     /// Background local knowledge-base retriever feeding `PromptContext` (`m2-obsidian-rag-plan` M2-C1).
     pub trait VaultContextSource: Send + Sync {
         /// Loads domain/project/entity glossary entries from the vault once on startup.
         fn load_glossary(&self) -> VaultGlossaryLoad;
         /// Retrieves compact background excerpts relevant to `terms` (most relevant first).
         fn search_background(&self, terms: &[String]) -> Vec<String>;
     }
     ```
3. In `crates/rtt-core/src/config.rs`:
   - Add `#[serde(default)] pub context_vault: String` (default `""`) to `Config`.

### `M2-C2`: Config Loader (`rtt-store`)

In `crates/rtt-store/src/config.rs`:
1. Strip an optional leading UTF-8 BOM (`\u{feff}`) at the start of `parse_config_str` (observed failure reported in `reports/W1-base.md`; matches `glossary.rs`).
2. Parse optional `"context_vault"` using existing `parse_trimmed_string_allow_empty`.

### `M2-C3`: System Prompt Rendering (`rtt-llm`)

In `crates/rtt-llm/src/prompts.rs`:
1. Increase `MAX_PROMPT_CONTEXT_CHARS` from `2_400` to `3_200` (~800–1,000 tokens).
2. Add `const BACKGROUND_HEADING: &str = "Vault background:";`.
3. Extend `format_prompt_context(ctx: &PromptContext)` to append `Vault background:` after `Recent session notes:` in priority order:
   1. Header
   2. `Topic:` (truncated if oversized)
   3. `Glossary:` entries in order (manual `glossary.json` entries first, then promoted/hub vault entries)
   4. `Recent session notes:` (newest items that fit, rendered oldest-first)
   5. `Vault background:` (normalized via `collapse_ws`, blank entries skipped, `- <item>` in relevance order up to remaining `MAX_PROMPT_CONTEXT_CHARS`; heading omitted if 0 fit).
4. When `ctx.background` is empty, output remains **byte-identical** to M1.

### `M2-C4`: Obsidian CLI AutoRAG Adapter (`rtt-notes`)

New module `crates/rtt-notes/src/rag.rs`, re-exported from `crates/rtt-notes/src/lib.rs`:
- Constants:
  - `pub const RAG_CLI_TIMEOUT: Duration = Duration::from_secs(10);` (headroom for cold-start reindex on large vaults while bounding hung processes)
  - `pub const VAULT_SEARCH_MAX_TERMS: usize = 3;`
  - `pub const VAULT_SEARCH_LIMIT_PER_TERM: usize = 3;`
  - `pub const VAULT_MAX_BACKGROUND_ITEMS: usize = 3;`
  - `pub const VAULT_PRIMARY_READS: usize = 2;`
  - `pub const VAULT_EXCERPT_MAX_CHARS: usize = 280;`
- `pub fn resolve_context_vault(cli_override: Option<&str>, config_vault: &str, notes_export: &NotesExport) -> Option<String>`:
  - Implements §2 priority (`cli_override` → `config_vault` → `notes_export` Obsidian vault; `"off"` case-insensitively returns `None`).
- `pub struct ObsidianContextSource`:
  - Constructors:
    - `ObsidianContextSource::system(vault: String, exclude_review_folder: Option<String>) -> Self`
    - `ObsidianContextSource::with_runner(vault: String, exclude_review_folder: Option<String>, runner: Arc<dyn CliRunner>, path_override: Option<OsString>) -> Self`
  - Lazily discovers `bitefoundry-obsidian` once via `OnceLock<Option<PathBuf>>` + `crate::cli::find_cli(CliKind::Obsidian, ...)`.
  - **`VaultContextSource::load_glossary`**:
    - If CLI is missing: returns `VaultGlossaryLoad { entries: vec![], notice: Some("Obsidian context unavailable: bitefoundry-obsidian not found.".into()) }`.
    - Runs `["--json", "--vault", &self.vault, "notes", "list", "--all"]` with `RAG_CLI_TIMEOUT`.
    - On CLI/JSON failure: returns `VaultGlossaryLoad { entries: vec![], notice: Some(format!("Could not load Obsidian context for '{}': {}", self.vault, sanitize_error_message(&err))) }`.
    - Filters out:
      - blank titles
      - `rel_path` under `<exclude_review_folder>/Review/` (when configured)
      - timestamped RTT session titles starting with `"RTT 20"`
      - pure `YYYY-MM-DD` Daily Note titles (10 ASCII chars `dddd-dd-dd`).
    - Sorts by `(backlink_count + outgoing_count) DESC`, then `mtime_ms DESC`, then `title ASC`.
    - Deduplicates by lowercase `title` and returns **all** qualifying entries (no artificial 25-entry drop-off, so `extract_query_terms` can match every project/person note in the vault).
  - **`VaultContextSource::search_background(&self, terms: &[String])`**:
    - Takes up to `VAULT_SEARCH_MAX_TERMS` (`3`) non-empty trimmed terms; returns `Vec::new()` immediately if empty or if CLI was not found.
    - Runs `["--json", "--vault", &self.vault, "search", "--limit", "3", term]` per term with `RAG_CLI_TIMEOUT`.
    - Merges hits by `rel_path`, skipping excluded `Review/` paths (keeping `Decisions/` and normal vault notes), and ranks by `(matched_term_count DESC, mtime_ms DESC, rel_path ASC)`.
    - Reads top `VAULT_PRIMARY_READS` (`2`) hits via `["--json", "--vault", &self.vault, "notes", "read", "--full", rel_path]`.
    - Extracts one compact excerpt (`<= VAULT_EXCERPT_MAX_CHARS` = 280 chars) from `parsed.body_plain` (falling back to `raw_markdown` if absent), centering a bounded char window around the first case-insensitive match of any query term when present (else the opening text), formatted as `[{title}] {excerpt}`.
    - **1-hop neighbor**: if `< VAULT_MAX_BACKGROUND_ITEMS` (`3`) excerpts so far and hit #1 was read, reads at most 1 linked neighbor not already read and not excluded — first `outgoing_links[]` with `resolved == true` and non-empty `target_resolved_path`, else first `backlinks[]` with non-empty `source_path` — via `notes read --full`, and appends `[{title}] {excerpt}` if non-empty.
    - Individual search/read errors log `warn!` and skip that item while keeping remaining results.

### `M2-C5`: Pipeline Scheduling & Query Extraction (`rtt-pipeline`)

1. New module `crates/rtt-pipeline/src/vault.rs`:
   - `pub const VAULT_REFRESH_COOLDOWN_MS: u64 = 10_000;` (10s minimum gap between searches when the extracted query changes; steady topic triggers 0 searches via query-key equality)
   - `pub const VAULT_MAX_QUERY_TERMS: usize = 3;`
   - `pub const VAULT_PROMPT_GLOSSARY_CAP: usize = 15;` (keeps vault auto-glossary compact in the prompt so it never starves `Recent session notes` or `Vault background` on large vaults)
   - `pub fn extract_query_terms(topic: Option<&str>, notes: &[String], recent_captions: &[String], known_terms: &[GlossaryEntry]) -> Vec<String>`:
     1. First: scan `topic` + newest 3 `notes` + newest 5 `recent_captions` for case-insensitive substring matches against `known_terms` (manual `glossary.json` + all loaded vault titles/aliases); emit the canonical `term` (works even when Korean particles attach, e.g. `"스택바이트를"` → `"스택바이트"`).
     2. Fill remaining slots (up to `3`) from `topic`, then newest 3 `notes`, then newest 5 `recent_captions`:
        - For Korean words (Hangul, len `>= 2` chars): strip common trailing particles (`에서`, `으로`, `까지`, `부터`, `은`, `는`, `이`, `가`, `을`, `를`, `의`, `에`, `로`, `과`, `와`, `도`, `만`) when the remaining stem is at least 2 Hangul chars; exclude a small common Korean filler list.
        - For ASCII/Latin words: prefer capitalized/mixed-case/hyphenated/acronym tokens (len `>= 3`) and topic words, then lowercase non-stopword words (len `>= 4`, excluding a ~40-word common English stopword list) so lowercase Live Captions tech terms like `kubernetes` still match.
        - Deduplicate case-insensitively and cap at `VAULT_MAX_QUERY_TERMS` (`3`).
   - `pub fn merge_prompt_glossary(manual: &[GlossaryEntry], vault: &[GlossaryEntry], active_text: &str) -> Vec<GlossaryEntry>`:
     - Preserves all `manual` entries in order first.
     - From `vault` entries not already present in `manual` (case-insensitive on `term`), promotes entries matching `active_text` (case-insensitive substring on `term` or any alias) first, then fills remaining slots up to `VAULT_PROMPT_GLOSSARY_CAP` (`15`) in vault priority order (hubness + recency).
2. In `crates/rtt-pipeline/src/engine.rs`:
   - Add `PipelineAction::LoadVaultGlossary`, `PipelineAction::SearchVaultContext { generation: u64, terms: Vec<String> }`, `PipelineInput::VaultGlossaryLoaded { entries: Vec<GlossaryEntry>, notice: Option<String> }`, and `PipelineInput::VaultContextLoaded { generation: u64, background: Vec<String> }`.
   - Add `PipelineEngine::with_vault_context_enabled(mut self, enabled: bool) -> Self`.
   - Lifecycle:
     - **Startup**: once on `start()` / first `handle()` when `vault_context_enabled` and `!vault_glossary_loaded`, emit `PipelineAction::LoadVaultGlossary`. If `topic` or cold-start `notes` are non-empty, set `vault_dirty = true`.
     - **Glossary arrival (`VaultGlossaryLoaded`)**: if `notice` is `Some(msg)`, send `UiUpdate::Notice(msg)`. Store `vault_glossary`. If `vault_dirty` (or topic/notes non-empty), immediately attempt a warm-up search.
     - **Live signals**: closed caption arrival, keynote result, pin (`k`), memo (`m`), and note item edit set `vault_dirty = true`.
     - **Scheduling (`maybe_dispatch_vault_search`, called on `Tick` and after `VaultGlossaryLoaded`)**:
       - Skip if `!vault_context_enabled`, `vault_search_in_flight`, or `!vault_dirty`.
       - Skip if `last_vault_query_at` is `Some(prev)` and `now.saturating_elapsed_ms(prev) < VAULT_REFRESH_COOLDOWN_MS`.
       - Extract terms via `extract_query_terms` against ALL manual + vault entries.
       - Build sorted lowercase `query_key`; if empty or equal to `last_vault_query_key`, clear `vault_dirty = false` and skip.
       - Otherwise set `vault_search_in_flight = true`, `vault_dirty = false`, `last_vault_query_at = Some(now)`, `last_vault_query_key = query_key`, and emit `PipelineAction::SearchVaultContext { generation: self.vault_generation, terms }`.
     - **Search arrival (`VaultContextLoaded`)**: clear `vault_search_in_flight = false`; if `generation == self.vault_generation`, update `self.vault_background = background`; else drop stale pre-clear result.
     - **`ClearLive` (`Ctrl+L`)**: increment `vault_generation`, clear `vault_background`, clear `last_vault_query_key`, reset `last_vault_query_at = None`, set `vault_dirty = !self.config.context_hint.trim().is_empty()`. Preserve `vault_glossary`.
     - **`build_prompt_context`**: uses `merge_prompt_glossary(&self.glossary, &self.vault_glossary, &active_text)` and `background: self.vault_background.clone()`.
3. In `crates/rtt-pipeline/src/runtime.rs`:
   - Add `pub vault_context: Option<Arc<dyn VaultContextSource>>` to `PipelineDeps` (default `None` in `PipelineDeps::production`) and `pub fn with_vault_context(mut self, source: Arc<dyn VaultContextSource>) -> Self`.
   - Pass `.with_vault_context_enabled(deps.vault_context.is_some())` in `build_engine`.
   - Dispatch `LoadVaultGlossary` and `SearchVaultContext` onto `spawner.spawn_io(...)` (zero new threads; works with `ManualSpawner::drain_io()`).

### `M2-C6`: Runtime Assembly, CLI `--vault`, and Docs (`rtt-runtime`, `rtt-tui`, `README.md`)

1. **`crates/rtt-runtime/src/assembly.rs`**:
   - Add `pub vault_context: Option<Arc<dyn VaultContextSource>>` to `AssemblyConfig`.
   - Add `pub fn build_obsidian_context_source(config: &Config, cli_vault: Option<&str>) -> Option<Arc<dyn VaultContextSource>>` using `rtt_notes::resolve_context_vault` and `rtt_notes::ObsidianContextSource::system`.
   - In `prepare_assembly`, set `vault_context: build_obsidian_context_source(&loaded.config, None)`.
   - In `AssembledRuntime::start_gated_inner`, if `let Some(source) = cfg.vault_context`, chain `.with_vault_context(source)`.
2. **`crates/rtt-tui` (`cli.rs`, `runner.rs`, `main.rs`)**:
   - Add `pub vault: Option<String>` to `CliArgs`; parse `--vault <name>` and `--vault=<name>` (trimmed non-empty; error on missing or blank value).
   - Document `--vault <name>` in `USAGE` and `help_text()`:
     `  --vault <name>   Obsidian vault for context ("off" to disable), this run only`
   - Add `pub vault_override: Option<String>` to `TuiLaunchConfig`, forward from `main.rs`, apply in `run_tui_app` in memory only (never saved to `config.json`), and include `has_vault_context={}` in the startup `prompt context (...)` `log::info!` line.
   - Do **not** alter `F1 Settings` layout or `reports/W3-review-captures.md`.
3. **`README.md`**:
   - Extend `## Context & Glossary` concisely (English/ASCII) to document Obsidian AutoRAG (`context_vault` in `config.json`, automatic reuse of Obsidian export vault, one-shot `rtt --vault <name|off>`, Vault Auto-Glossary, background FTS5 + 1-hop context, and notice on missing CLI / invalid vault).

---

## 5. Worker Split & Execution Order (3-Wave, 4 Workers)

| Wave | Worker | Branch / Worktree | Scope | Owned Paths |
|---|---|---|---|---|
| 1 | **W1-m2-base** | `rtt/w1-m2-base` / `.worktrees/w1` | `M2-C1`, `M2-C2`, `M2-C3` + compile-only `background: Vec::new()` | `crates/rtt-core/src/{lib,llm,config,notes}.rs`, `crates/rtt-store/src/config.rs`, `crates/rtt-store/tests/store_tests.rs`, `crates/rtt-llm/src/prompts.rs`, `crates/rtt-llm/src/client/pin_tests.rs`, compile-only `background: Vec::new()` in `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-pipeline/tests/context_feedback_tests.rs`, `crates/rtt-runtime/tests/context_assembly_tests.rs`, `reports/W1-m2-base.md` |
| 2 (parallel) | **W2-m2-rag** | `rtt/w2-m2-rag` / `.worktrees/w2` | `M2-C4` | `crates/rtt-notes/src/lib.rs`, `crates/rtt-notes/src/rag.rs` (new), `crates/rtt-notes/tests/rag_tests.rs` (new), `reports/W2-m2-rag.md` |
| 2 (parallel) | **W2-m2-pipe** | `rtt/w2-m2-pipe` / `.worktrees/w3` | `M2-C5` | `crates/rtt-pipeline/src/{lib,vault,engine,runtime}.rs`, `crates/rtt-pipeline/tests/*.rs` (incl. new `vault_context_tests.rs`), `reports/W2-m2-pipe.md` |
| 3 | **W3-m2-wire** | `rtt/w3-m2-wire` / `.worktrees/w4` | `M2-C6` | `crates/rtt-runtime/src/assembly.rs`, `crates/rtt-runtime/tests/*.rs`, `crates/rtt-tui/src/{cli,runner,main}.rs`, `crates/rtt-tui/tests/integration_tests.rs`, `README.md`, `reports/W3-m2-wire.md` |

Wave 2 runs `W2-m2-rag` and `W2-m2-pipe` in **true parallel** with 100% disjoint owned paths and zero merge conflicts.

---

## 6. Added Guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Strip leading UTF-8 BOM in `parse_config_str` (`rtt-store`) | Edits `config.json` in Notepad or PowerShell 5.1 `Set-Content -Encoding UTF8` (observed defect from `W1-base`) | `config.json` loads normally instead of resetting all settings |
| Opt-in vault resolution (`--vault` / `context_vault` / `notes_export: Obsidian`; `"off"` disables) | Has personal Obsidian vaults on disk without configuring Obsidian in RTT | RTT stays M1-only and never sends unconfigured vault notes to an LLM |
| One startup notice on missing CLI or invalid configured vault | Runs `rtt --vault WrongName` or configures `context_vault` without `bitefoundry-obsidian` installed | Clear actionable notice in the notice bar; app continues in M1-only mode |
| `RAG_CLI_TIMEOUT = 10s` + single-flight `vault_search_in_flight` | Queries a large vault during cold reindex or slow disk | Cold reindex succeeds; stuck CLI cannot pile up background jobs |
| `10s` cooldown + `last_vault_query_key` equality check | Steady topic for minutes vs. mid-meeting topic shift | Zero redundant searches on steady topic; new topics resolve within ~10s |
| `vault_generation` check on `VaultContextLoaded` | Presses `Ctrl+L` (`ClearLive`) while a background search is in flight | Stale pre-clear background excerpts are discarded cleanly |
| `VAULT_PROMPT_GLOSSARY_CAP = 15` (session-matched promoted first) | Uses a 500+ note vault alongside live notes and background excerpts | Vault titles never starve `Recent session notes` or `Vault background`, while every vault note remains matchable |
| Exclude `Review/`, `RTT 20*`, and `YYYY-MM-DD` Daily Notes from Auto-Glossary | Exports RTT sessions or keeps Daily Notes in the same vault | Glossary stays focused on real projects, people, and concepts |

---

## 7. Left Out, and the Result

- **`bitefoundry-obsidian serve` HTTP / `daemon` management**: left out. CLI via existing `CliRunner` takes ~130–470 ms off-thread on 2,500-note vaults with zero daemons, ports, or tokens.
- **Embeddings / `sqlite-vec` inside RTT**: left out. When `bitefoundry-obsidian search` gains vector/hybrid search later, RTT gets it automatically through the same CLI call.
- **LLM query rewriting / reranking**: left out. Keeps M2 at zero extra LLM cost and zero added translation latency.
- **Duplicate `.trash/` path filtering**: left out (`bitefoundry-obsidian` already excludes `.trash/` from its SQLite index).
- **`F1 Settings` UI row or status-bar indicator**: left out (CLI/config-first; keeps `W3-review-captures.md` unchanged; `Settings -> Notes -> Export to -> Obsidian` already activates M2 automatically).
- **Multi-hop (`depth >= 2`) graph traversal or full-note dumping**: left out. Top 2 search hits + at most 1 resolved 1-hop neighbor (`<= 280` chars each) stay compact in the 3,200-char prompt budget.
- **Automatic `bitefoundry-obsidian reindex`**: left out. RTT accesses the vault strictly read-only.

---

## 8. Acceptance Criteria & Verification

- **`M2-T1` (`rtt-core`)**: `CONTRACT_VERSION == 9`, `PromptContext` with `background` serde roundtrip / omit-when-empty / `is_empty()`, `VaultGlossaryLoad`, `Config::context_vault` default/roundtrip.
- **`M2-T2` (`rtt-store`)**: `config.json` UTF-8 BOM loading, `context_vault` trimmed/default/invalid-type handling, and survival across `update_config_keys`.
- **`M2-T3` (`rtt-llm`)**: `MAX_PROMPT_CONTEXT_CHARS == 3_200`, byte-identical bodies when `background` is empty, `Vault background:` rendering in translate/compose/reply system prompts, and priority truncation (`Topic` → `Glossary` → newest `Notes` → `Vault background`).
- **`M2-T4` (`rtt-notes`)**: Offline `CliRunner`-mocked tests (`crates/rtt-notes/tests/rag_tests.rs`) covering `resolve_context_vault`, missing CLI / vault error returning actionable startup `notice`, `load_glossary` using `notes list --all` with `RTT 20*`/date/`Review/` filtering + degree/mtime sorting + full recall (no 25-entry drop), and `search_background` (multi-term merge/ranking, keeping `Decisions/`, `body_plain` match-window excerpting with Korean/CJK safety, 1-hop `outgoing_links` and `backlinks` fallback, cap 3, partial-failure tolerance).
- **`M2-T5` (`rtt-pipeline`)**: Deterministic `PipelineDriver` + `ManualClock` + `ManualSpawner` tests (`vault_context_tests.rs`) covering `extract_query_terms` (known-term match across Korean particles, Korean particle stripping, lowercase tech words >= 4 chars, proper nouns, cap 3), `merge_prompt_glossary` (manual first, session-matched vault terms promoted, cap 15 vault additions), startup glossary load + notice forwarding + warm-up search, `10s` cooldown + query-key debounce, single-flight guard, `ClearLive` dropping stale in-flight results while preserving `vault_glossary`, and propagation into closed/partial translate, reply, and Say requests.
- **`M2-T6` (`rtt-runtime` + `rtt-tui`)**: Assembly test for `build_obsidian_context_source` + fake `VaultContextSource` end-to-end delivery through `AssembledRuntime::start_gated_with_prices` + in-memory `--vault` override not touching `config.json`, and `cli.rs` tests for `--vault <name>`, `--vault=off`, missing/blank errors, and `help_text()`.
- **`M2-T7` (Workspace & release)**: `scripts/check.ps1`, `cargo build --release -p rtt-tui`, `scripts/check-imports.ps1 target/release/rtt.exe`, plus orchestrator read-only smoke verification against real `Agent-Knowledge`.
