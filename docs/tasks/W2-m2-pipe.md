# W2-m2-pipe — M2 Pipeline Background Vault RAG Scheduling (`w2-m2-pipe`)

Goal: Implement `M2-C5` in `rtt-pipeline` (`src/vault.rs` pure query-term extraction + glossary dedupe, non-blocking startup glossary load and 45s debounced background vault search on `spawn_io`, `ClearLive` generation invalidation, and `PipelineDeps::vault_context`) and `M2-T5` deterministic tests, running in parallel with `W2-m2-llm` and `W2-m2-rag`.
Size: core about 175 lines of production code; stop and report if production code changes pass 525 lines (tests and mechanical `vault_context: None` test literal updates excluded).
Don't: touch any file outside `crates/rtt-pipeline/`; don't add new OS threads (reuse `spawn_io`); don't depend on `ObsidianContextSource` or `rtt-notes::rag` (code against `rtt_core::VaultContextSource` only).
Done when: `M2-C5` and `M2-T5` are implemented, `scripts/check.ps1` passes completely, and `reports/W2-m2-pipe.md` is written and committed on `rtt/w2-m2-pipe`.
Objections: one section in `reports/W2-m2-pipe.md`, with `file:line` evidence.

---

## Mandatory Reading

Before editing any file, read:
1. `docs/tasks/COMMON.md` (your owned paths below supersede the older W0-W4 table).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md` and follow it.
3. `docs/m2-obsidian-rag-plan.md` (especially `M2-C5` and `M2-T5`).
4. `crates/rtt-pipeline/src/engine.rs` and `crates/rtt-pipeline/src/runtime.rs`.

## Workspace & Git Rules

- Work only in `.worktrees/w4` on branch `rtt/w2-m2-pipe` (branched from `main` after `W1-m2-core` merges).
- Verify `git rev-parse --show-toplevel` and `git branch --show-current` before making edits.
- Never commit to `main`, never push, never publish, never run `git worktree prune`.
- Commit format: `w2: <summary>`.

## Owned Paths

- `crates/rtt-pipeline/src/lib.rs`
- `crates/rtt-pipeline/src/vault.rs` (new file)
- `crates/rtt-pipeline/src/engine.rs`
- `crates/rtt-pipeline/src/runtime.rs`
- `crates/rtt-pipeline/tests/*.rs` (including new `crates/rtt-pipeline/tests/vault_context_tests.rs`)
- `reports/W2-m2-pipe.md`

Do not modify any other file (`W2-m2-llm` and `W2-m2-rag` are running in parallel on `rtt-llm` and `rtt-notes`).

## Tasks

### 1. `M2-C5`: `crates/rtt-pipeline/src/vault.rs`
- `pub const VAULT_REFRESH_INTERVAL_MS: u64 = 45_000;`
- `pub const VAULT_MAX_QUERY_TERMS: usize = 3;`
- `pub fn extract_query_terms(topic: Option<&str>, notes: &[String], recent_captions: &[String], known_terms: &[GlossaryEntry]) -> Vec<String>` matching `docs/m2-obsidian-rag-plan.md` §4 `M2-C5` (re-export constants/helpers cleanly as appropriate).
- `pub fn merge_glossary(manual: &[GlossaryEntry], vault: &[GlossaryEntry]) -> Vec<GlossaryEntry>` preserving manual entries first and appending case-insensitively unique vault entries.

### 2. `M2-C5`: `engine.rs` & `runtime.rs`
- In `engine.rs`:
  - Add `PipelineAction::LoadVaultGlossary`, `PipelineAction::SearchVaultContext { generation: u64, terms: Vec<String> }`, `PipelineInput::VaultGlossaryLoaded { entries: Vec<GlossaryEntry> }`, and `PipelineInput::VaultContextLoaded { generation: u64, background: Vec<String> }`.
  - Add `PipelineEngine::with_vault_context_enabled(mut self, enabled: bool) -> Self`.
  - Implement startup glossary load, immediate warm-up search after glossary loads when topic/notes exist, dirty tracking on closed captions + keynotes/pins/memos/edits, 45s throttle + sorted-lowercase query-key debounce + single-flight `vault_search_in_flight` on `Tick`, `ClearLive` generation bump (clearing `vault_background` and discarding stale late results while preserving `vault_glossary`), and `build_prompt_context` merging manual + vault glossary + `vault_background`.
  - When `vault_context_enabled == false`, emit zero vault actions and preserve 100% existing behavior.
- In `runtime.rs`:
  - Add `pub vault_context: Option<Arc<dyn VaultContextSource>>` to `PipelineDeps` (default `None` in `PipelineDeps::production`) and `pub fn with_vault_context(mut self, source: Arc<dyn VaultContextSource>) -> Self`.
  - Wire `.with_vault_context_enabled(deps.vault_context.is_some())` in `build_engine`.
  - Execute `LoadVaultGlossary` and `SearchVaultContext` on `spawner.spawn_io(...)` (in both threaded runtime and `PipelineDriver`).
- Update existing `PipelineDeps { ... }` literals in `crates/rtt-pipeline/tests/*.rs` with `vault_context: None`.

### 3. `M2-T5`: Deterministic Tests (`crates/rtt-pipeline/tests/vault_context_tests.rs`)
Using a fake `VaultContextSource`, `ManualClock`, and `ManualSpawner`, cover:
- `extract_query_terms` (known glossary/alias match priority, English proper nouns/acronyms + Korean/CJK terms, stopword filtering, cap 3) and `merge_glossary` (manual wins over duplicate vault entry).
- Disabled (`vault_context: None`) emits zero vault actions.
- Startup loads vault glossary once, triggers immediate warm-up search when topic or cold-start notes exist, and delivers merged glossary + background into closed translate, partial translate, reply, and Say requests.
- 45s throttle & query-key debounce skip redundant searches until both 45s elapsed AND extracted term set changed.
- Single-flight guard prevents overlapping searches.
- `ClearLive` immediately clears `background`, bumps generation so an in-flight pre-clear search result is discarded on arrival, and preserves `vault_glossary`.

## Verification

Run and record exact output in `reports/W2-m2-pipe.md`:
1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`
2. `git diff --stat` and `git status -sb`

## Completion Report (`reports/W2-m2-pipe.md`)

Follow `anti-defensive-build` section 5 strictly:
1. First sentence: done or not.
2. `Core: estimated 175, actual M. Added: code X lines, tests Y lines.`
3. **Added guards** table.
4. **Left out, and the result**.
5. **For the owner** (objections/observations with `file:line`, if any).
6. Exact verification command results.

Commit your work on `rtt/w2-m2-pipe` and notify the coordinator via `stackbite-room report --to terminal_63c3904555ff3d0669895efe283be062 --state completed --message-file <short summary>`.
