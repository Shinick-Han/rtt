# W2-m2-rag — M2 Obsidian CLI AutoRAG Adapter (`w2-m2-rag`)

Goal: Implement `M2-C4` (`crates/rtt-notes/src/rag.rs`: `resolve_context_vault`, `ObsidianContextSource` implementing `rtt_core::VaultContextSource` via existing `CliRunner` + `find_cli(CliKind::Obsidian, ...)` with Vault Auto-Glossary, FTS5 multi-term search, `body_plain` excerpting, and 1-hop link expansion) and offline `M2-T4` tests, running in parallel with `W2-m2-llm` and `W2-m2-pipe`.
Size: core about 210 lines of production code; stop and report if production code changes pass 630 lines (tests excluded).
Don't: touch any file outside `crates/rtt-notes/`; never invoke real `bitefoundry-obsidian`, never run `init` or `reindex`, never touch real Obsidian vaults or add new dependencies.
Done when: `M2-C4` and `M2-T4` are implemented, `scripts/check.ps1` passes completely, and `reports/W2-m2-rag.md` is written and committed on `rtt/w2-m2-rag`.
Objections: one section in `reports/W2-m2-rag.md`, with `file:line` evidence.

---

## Mandatory Reading

Before editing any file, read:
1. `docs/tasks/COMMON.md` (your owned paths below supersede the older W0-W4 table).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md` and follow it.
3. `docs/m2-obsidian-rag-plan.md` (especially §1, §2, `M2-C4`, `M2-T4`).
4. `crates/rtt-notes/src/cli.rs` and `crates/rtt-notes/src/lib.rs`.

## Workspace & Git Rules

- Work only in `.worktrees/w3` on branch `rtt/w2-m2-rag` (branched from `main` after `W1-m2-core` merges).
- Verify `git rev-parse --show-toplevel` and `git branch --show-current` before making edits.
- Never commit to `main`, never push, never publish, never run `git worktree prune`.
- Never launch visible windows, steal focus, play audio, touch real Obsidian vaults, or run external CLIs in tests (use injected `CliRunner`).
- Commit format: `w2: <summary>`.

## Owned Paths

- `crates/rtt-notes/src/lib.rs`
- `crates/rtt-notes/src/rag.rs` (new file)
- `crates/rtt-notes/tests/rag_tests.rs` (new file)
- `reports/W2-m2-rag.md`

Do not modify any other file (`W2-m2-llm` and `W2-m2-pipe` are running in parallel on `rtt-llm` and `rtt-pipeline`).

## Tasks

### 1. `M2-C4`: `crates/rtt-notes/src/rag.rs` + Re-exports in `lib.rs`
Implement and re-export from `rtt_notes`:
- Constants matching `docs/m2-obsidian-rag-plan.md` §4 `M2-C4`:
  - `RAG_CLI_TIMEOUT = Duration::from_secs(5)`
  - `VAULT_GLOSSARY_LIST_LIMIT = 200`
  - `VAULT_GLOSSARY_MAX_ENTRIES = 25`
  - `VAULT_SEARCH_MAX_TERMS = 3`
  - `VAULT_SEARCH_LIMIT_PER_TERM = 3`
  - `VAULT_MAX_BACKGROUND_ITEMS = 3`
  - `VAULT_PRIMARY_READS = 2`
  - `VAULT_EXCERPT_MAX_CHARS = 280`
- `resolve_context_vault(cli_override: Option<&str>, config_vault: &str, notes_export: &NotesExport) -> Option<String>`:
  - Priority: `cli_override` → `config_vault` → `NotesExport::Obsidian { vault, .. }`.
  - `"off"` (ASCII case-insensitive) at the active level returns `None`.
- `ObsidianContextSource` implementing `rtt_core::VaultContextSource`:
  - `ObsidianContextSource::system(vault: String, exclude_review_folder: Option<String>) -> Self`
  - `ObsidianContextSource::with_runner(vault: String, exclude_review_folder: Option<String>, runner: Arc<dyn CliRunner>, path_override: Option<OsString>) -> Self`
  - Lazily discovers `bitefoundry-obsidian` once via `OnceLock<Option<PathBuf>>` + `crate::cli::find_cli(CliKind::Obsidian, ...)`. If absent, logs once at `info!` and returns empty vectors silently.
  - `load_glossary()`: runs `["--json", "--vault", &self.vault, "notes", "list", "--limit", "200"]`, filters `.trash/`, excluded `Review/`, blank titles, `RTT 20*`, and `YYYY-MM-DD`, sorts by `(backlink_count + outgoing_count) DESC, mtime_ms DESC, title ASC`, dedupes case-insensitively on `title`, caps at `25`, returns `GlossaryEntry { term, aliases, note: None }`.
  - `search_background(terms)`: caps to `3` non-empty terms, runs `["--json", "--vault", &self.vault, "search", "--limit", "3", term]` per term, merges & filters `.trash/` and excluded `Review/` (keeping `Decisions/`!), ranks by `(matched_term_count DESC, mtime_ms DESC, rel_path ASC)`, reads top `2` primary hits via `["--json", "--vault", &self.vault, "notes", "read", "--full", rel_path]`, extracts match-centered compact excerpt (`<= 280` chars) from `parsed.body_plain` (fallback `raw_markdown`), formats `[{title}] {excerpt}`, and expands at most 1 resolved 1-hop neighbor (`outgoing_links[].target_resolved_path` where `resolved == true`, else `backlinks[].source_path`, not already read or excluded) up to `3` total items.

### 2. `M2-T4`: Offline Tests (`crates/rtt-notes/tests/rag_tests.rs`)
Using a fake `CliRunner` (zero real subprocesses), test:
- `resolve_context_vault` across all priority rules and `"off"` / `"OFF"` / whitespace cases.
- Missing CLI returns empty glossary & empty background silently and only probes once.
- `load_glossary` filtering (`RTT 20*`, `2026-12-03`, `.trash/`, `<folder>/Review/`), degree + `mtime_ms` ranking, aliases trimming, case-insensitive dedupe, and cap 25.
- `search_background` multi-term merge/ranking, keeping `RTT/Decisions/`, `body_plain` match-window excerpting (including multi-byte Korean/CJK chars without panicking!), 1-hop `outgoing_links` and `backlinks` fallback, cap 3, and tolerating one failing search/read while returning remaining valid excerpts.

## Verification

Run and record exact output in `reports/W2-m2-rag.md`:
1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`
2. `git diff --stat` and `git status -sb`

## Completion Report (`reports/W2-m2-rag.md`)

Follow `anti-defensive-build` section 5 strictly:
1. First sentence: done or not.
2. `Core: estimated 210, actual M. Added: code X lines, tests Y lines.`
3. **Added guards** table.
4. **Left out, and the result**.
5. **For the owner** (objections/observations with `file:line`, if any).
6. Exact verification command results.

Commit your work on `rtt/w2-m2-rag` and notify the coordinator via `stackbite-room report --to terminal_63c3904555ff3d0669895efe283be062 --state completed --message-file <short summary>`.
