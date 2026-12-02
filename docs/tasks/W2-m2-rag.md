# W2-m2-rag — M2 Obsidian CLI AutoRAG Adapter (`w2-m2-rag`)

Goal: Implement `M2-C4` (`crates/rtt-notes/src/rag.rs`: `resolve_context_vault` and `ObsidianContextSource` implementing `rtt_core::VaultContextSource` via `CliRunner` + `find_cli(CliKind::Obsidian, ...)` with `notes list --all`, multi-term FTS5 `search`, `notes read --full` `body_plain` excerpting, 1-hop neighbor expansion, and actionable startup notice on failure) and offline `M2-T4` tests, running in parallel with `W2-m2-pipe`.
Size: core about 195 lines of production code; stop and report if production code changes pass 585 lines (tests excluded).
Don't: touch any file outside `crates/rtt-notes/`; don't cap `notes list` at 200 or truncate `load_glossary` at 25; don't add duplicate `.trash/` filtering (the CLI index already excludes `.trash/`); never invoke real `bitefoundry-obsidian` or touch real vaults in tests.
Done when: `M2-C4` and `M2-T4` pass, `scripts/check.ps1` passes, and `reports/W2-m2-rag.md` is committed on `rtt/w2-m2-rag`.
Objections: one section in `reports/W2-m2-rag.md`, with `file:line` evidence.

---

## Mandatory Reading

1. `docs/tasks/COMMON.md` (owned paths below supersede the older W0-W4 table).
2. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md`.
3. `docs/m2-obsidian-rag-plan.md` (§1, §2, `M2-C4`, `M2-T4`).
4. `crates/rtt-notes/src/cli.rs` and `crates/rtt-notes/src/lib.rs`.

## Workspace & Git Rules

- Work only in `.worktrees/w2` on branch `rtt/w2-m2-rag` (branched from `main` after `W1-m2-base` merges). Verify `git rev-parse --show-toplevel` and `git branch --show-current` first.
- Never commit to `main`, push, publish, or run `git worktree prune`.
- Never run external CLIs or touch real Obsidian vaults in tests (use injected `CliRunner`).
- Commit format: `w2: <summary>`.

## Owned Paths

- `crates/rtt-notes/src/lib.rs`
- `crates/rtt-notes/src/rag.rs` (new file)
- `crates/rtt-notes/tests/rag_tests.rs` (new file)
- `reports/W2-m2-rag.md`

Do not edit any other file (`W2-m2-pipe` runs in parallel on `crates/rtt-pipeline/`).

## Tasks

### 1. `M2-C4`: `crates/rtt-notes/src/rag.rs` + Re-exports in `lib.rs`
- Constants: `RAG_CLI_TIMEOUT = Duration::from_secs(10)`, `VAULT_SEARCH_MAX_TERMS = 3`, `VAULT_SEARCH_LIMIT_PER_TERM = 3`, `VAULT_MAX_BACKGROUND_ITEMS = 3`, `VAULT_PRIMARY_READS = 2`, `VAULT_EXCERPT_MAX_CHARS = 280`.
- `resolve_context_vault(cli_override: Option<&str>, config_vault: &str, notes_export: &NotesExport) -> Option<String>` matching §2 (`cli_override` → `config_vault` → `NotesExport::Obsidian { vault, .. }`; `"off"` case-insensitively disables).
- `ObsidianContextSource` implementing `rtt_core::VaultContextSource`:
  - `system(vault, exclude_review_folder)` and `with_runner(vault, exclude_review_folder, runner, path_override)`.
  - Lazily discovers `bitefoundry-obsidian` once via `OnceLock<Option<PathBuf>>` + `find_cli(CliKind::Obsidian, ...)`.
  - `load_glossary()`:
    - Missing CLI → `VaultGlossaryLoad { entries: vec![], notice: Some("Obsidian context unavailable: bitefoundry-obsidian not found.".into()) }`.
    - Runs `["--json", "--vault", &self.vault, "notes", "list", "--all"]` (`RAG_CLI_TIMEOUT`). Failure → `VaultGlossaryLoad { entries: vec![], notice: Some(format!("Could not load Obsidian context for '{}': {}", self.vault, sanitize_error_message(&err))) }`.
    - Filters blank titles, excluded `<folder>/Review/` paths, `RTT 20*` titles, and `YYYY-MM-DD` titles; sorts by `(backlink_count + outgoing_count) DESC, mtime_ms DESC, title ASC`; dedupes case-insensitively on `title`; returns **all** qualifying entries with trimmed non-empty aliases (`note: None`).
  - `search_background(terms)`:
    - Takes up to 3 non-empty trimmed terms (returns empty if none or CLI absent).
    - Runs `["--json", "--vault", &self.vault, "search", "--limit", "3", term]` per term, merges by `rel_path` (excluding `<folder>/Review/`, keeping `Decisions/`), ranks by `(matched_term_count DESC, mtime_ms DESC, rel_path ASC)`, reads top 2 via `["--json", "--vault", &self.vault, "notes", "read", "--full", rel_path]`.
    - Extracts match-centered `<= 280`-char excerpt from `parsed.body_plain` (fallback `raw_markdown`), formats `[{title}] {excerpt}`.
    - If `< 3` items and hit #1 was read, reads at most 1 linked neighbor not already read or excluded (first `outgoing_links[]` with `resolved == true` + `target_resolved_path`, else first `backlinks[]` with `source_path`), appends `[{title}] {excerpt}` if non-empty.
    - Individual search/read errors log `warn!` and skip that item while keeping remaining results.

### 2. `M2-T4`: Offline Tests (`crates/rtt-notes/tests/rag_tests.rs`)
Using a fake `CliRunner`, cover:
- `resolve_context_vault` priority and `"off"` / `"OFF"` / blank cases.
- Missing CLI and failed vault query returning one actionable `notice` and probing `PATH` only once.
- `load_glossary` using `notes list --all`, filtering `RTT 20*`/`2026-12-03`/`Review/`, sorting by link degree + `mtime_ms`, returning > 25 entries without truncation, trimming aliases, and deduping case-insensitively.
- `search_background` multi-term merge/ranking, keeping `RTT/Decisions/`, multi-byte Korean/CJK match-window excerpting without panic, 1-hop `outgoing_links` and `backlinks` fallback, cap 3, and tolerating one failing search/read.

## Verification & Report

Run `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1`, `git diff --stat`, and `git status -sb`. Write `reports/W2-m2-rag.md` following `anti-defensive-build` §5, commit on `rtt/w2-m2-rag`, and notify `terminal_63c3904555ff3d0669895efe283be062` via `stackbite-room report`.
