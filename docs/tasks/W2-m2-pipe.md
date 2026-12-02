# W2-m2-pipe — M2 Pipeline Background Vault RAG Scheduling (`w2-m2-pipe`)

Goal: Implement `M2-C5` in `rtt-pipeline` (`src/vault.rs` query-term extractor with Korean particle stripping + lowercase tech keywords and session-promoted glossary merge; non-blocking startup glossary load + notice forwarding + 10s-cooldown query-debounced search on `spawn_io`; `ClearLive` generation bump; `PipelineDeps::vault_context`) and `M2-T5` deterministic tests, running in parallel with `W2-m2-rag`.
Size: core about 180 lines of production code; stop and report if production code changes pass 540 lines (tests and mechanical `vault_context: None` test literal updates excluded).
Don't: touch any file outside `crates/rtt-pipeline/`; don't add new OS threads (reuse `spawn_io`); don't depend on `ObsidianContextSource` or `rtt-notes::rag` (use `rtt_core::VaultContextSource` only).
Done when: `M2-C5` and `M2-T5` pass, `scripts/check.ps1` passes, and `reports/W2-m2-pipe.md` is committed on `rtt/w2-m2-pipe`.
Objections: one section in `reports/W2-m2-pipe.md`, with `file:line` evidence.

---

## Mandatory Reading

1. `docs/tasks/COMMON.md` (owned paths below supersede the older W0-W4 table).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md`.
3. `docs/m2-obsidian-rag-plan.md` (`M2-C5`, `M2-T5`).
4. `crates/rtt-pipeline/src/engine.rs` and `crates/rtt-pipeline/src/runtime.rs`.

## Workspace & Git Rules

- Work only in `.worktrees/w3` on branch `rtt/w2-m2-pipe` (branched from `main` after `W1-m2-base` merges). Verify `git rev-parse --show-toplevel` and `git branch --show-current` first.
- Never commit to `main`, push, publish, or run `git worktree prune`.
- Commit format: `w2: <summary>`.

## Owned Paths

- `crates/rtt-pipeline/src/lib.rs`
- `crates/rtt-pipeline/src/vault.rs` (new file)
- `crates/rtt-pipeline/src/engine.rs`
- `crates/rtt-pipeline/src/runtime.rs`
- `crates/rtt-pipeline/tests/*.rs` (including new `crates/rtt-pipeline/tests/vault_context_tests.rs`)
- `reports/W2-m2-pipe.md`

Do not edit any other file (`W2-m2-rag` runs in parallel on `crates/rtt-notes/`).

## Tasks

### 1. `M2-C5`: `crates/rtt-pipeline/src/vault.rs`
- Constants: `VAULT_REFRESH_COOLDOWN_MS = 10_000`, `VAULT_MAX_QUERY_TERMS = 3`, `VAULT_PROMPT_GLOSSARY_CAP = 15`.
- `extract_query_terms(topic, notes, recent_captions, known_terms) -> Vec<String>` matching `docs/m2-obsidian-rag-plan.md` §4 `M2-C5`:
  - Matches canonical terms/aliases from `known_terms` (case-insensitive substring) first.
  - Strips common Korean trailing particles (`에서`, `으로`, `까지`, `부터`, `은`, `는`, `이`, `가`, `을`, `를`, `의`, `에`, `로`, `과`, `와`, `도`, `만`) when stem >= 2 Hangul chars.
  - Accepts proper nouns/acronyms/hyphenated ASCII (`>= 3`), topic words, and lowercase non-stopword ASCII (`>= 4`) so lowercase Live Captions terms match.
  - Deduplicates case-insensitively, caps at `3`.
- `merge_prompt_glossary(manual, vault, active_text) -> Vec<GlossaryEntry>`:
  - Keeps all `manual` entries first, then promotes `vault` entries matching `active_text` (term or alias), then fills up to `15` vault entries total in vault priority order (case-insensitive dedupe against `manual`).

### 2. `M2-C5`: `engine.rs` & `runtime.rs`
- Add `PipelineAction::LoadVaultGlossary`, `PipelineAction::SearchVaultContext { generation, terms }`, `PipelineInput::VaultGlossaryLoaded { entries, notice }`, and `PipelineInput::VaultContextLoaded { generation, background }`.
- Add `PipelineEngine::with_vault_context_enabled(mut self, enabled: bool) -> Self`.
- Wire startup glossary load (forwarding any `notice` to `UiUpdate::Notice`), warm-up search when topic/notes exist, dirty tracking on closed captions + keynotes/pins/memos/edits, `10s` cooldown + sorted-lowercase query-key debounce + single-flight guard on `Tick`, `ClearLive` generation bump (clearing `background` and dropping stale results while keeping `vault_glossary`), and `build_prompt_context` merging manual + promoted vault glossary + `background`.
- In `runtime.rs`: add `pub vault_context: Option<Arc<dyn VaultContextSource>>` to `PipelineDeps` (default `None` in `PipelineDeps::production`), builder `.with_vault_context(...)`, pass `.with_vault_context_enabled(deps.vault_context.is_some())`, and dispatch the two vault actions onto `spawner.spawn_io(...)`.
- Update existing `PipelineDeps { ... }` literals in `crates/rtt-pipeline/tests/*.rs` with `vault_context: None`.

### 3. `M2-T5`: Deterministic Tests (`crates/rtt-pipeline/tests/vault_context_tests.rs`)
Using a fake `VaultContextSource`, `ManualClock`, and `ManualSpawner`, cover:
- `extract_query_terms` (known-term match with Korean particles attached, Korean particle stripping, lowercase tech words `>= 4`, proper nouns, cap 3) and `merge_prompt_glossary` (manual priority, session-matched vault promotion, cap 15 vault additions).
- Disabled (`vault_context: None`) emits zero vault actions.
- Startup loads glossary once, forwards startup `notice` when present, triggers warm-up search when topic/notes exist, and delivers merged glossary + background into closed/partial translate, reply, and Say requests.
- `10s` cooldown + query-key debounce (same query = 0 repeat searches; new topic runs after 10s).
- Single-flight guard and `ClearLive` dropping stale in-flight search results while preserving `vault_glossary`.

## Verification & Report

Run `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`, `git diff --stat`, and `git status -sb`. Write `reports/W2-m2-pipe.md` following `anti-defensive-build` §5, commit on `rtt/w2-m2-pipe`, and notify `terminal_63c3904555ff3d0669895efe283be062` via `stackbite-room report`.
