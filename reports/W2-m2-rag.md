# W2-m2-rag — M2 Obsidian CLI AutoRAG Adapter

Done: `M2-C4` and `M2-T4` are implemented on `rtt/w2-m2-rag` (code commit `81956b5`). The 7 new offline tests pass and `scripts/check.ps1` passes. Only `crates/rtt-notes/` and this report were touched.

Core: estimated 195, actual 340 code lines (non-blank, non-comment: `rag.rs` 334 + `lib.rs` 6). Added: code 395 file lines (`rag.rs` 389, `lib.rs` +6), tests 568 lines. This is under the 585-line stop line. Most of the overshoot comes from 47 lines of typed serde response structs (`rag.rs:335-389`) and rustfmt's one-call-per-line layout of iterator chains. There is no extra behavior.

## What changed

- `crates/rtt-notes/src/rag.rs` (new). It has the six constants from the brief (`rag.rs:24-34`).
  - `resolve_context_vault` (`rag.rs:41`) picks the first non-blank of `cli_override`, then `config_vault`. A value of `"off"` in any ASCII case returns `None`. With no explicit value it uses `NotesExport::Obsidian { vault }`. `Off` and `Notion` give `None`.
  - `ObsidianContextSource` has `system` and `with_runner`. `exclude_review_folder` becomes the prefix `"<folder>/Review/"` (`rag.rs:99`). The CLI is found once through `OnceLock<Option<PathBuf>>` + `find_cli(CliKind::Obsidian, ...)` (`rag.rs:106`). Every call is `--json --vault <V> ...` with `RAG_CLI_TIMEOUT` (`rag.rs:124`).
  - `load_glossary` (`rag.rs:167`):
    - Missing CLI returns `Obsidian context unavailable: bitefoundry-obsidian not found.`
    - Otherwise it runs `notes list --all`. A failure returns `Could not load Obsidian context for '<vault>': <reason>`. The reason is the CLI's `error.message`, `timed out`, or `unexpected CLI output` for JSON that does not parse.
    - It drops blank titles, `RTT 20*`, `YYYY-MM-DD` and `<folder>/Review/` paths. It sorts by `backlink_count + outgoing_count` DESC, `mtime_ms` DESC, `title` ASC, then dedupes on lowercase title.
    - It returns **all** entries, each with trimmed non-empty aliases and `note: None`.
  - `search_background` (`rag.rs:228`):
    - Takes at most 3 non-empty trimmed terms and runs `search --limit 3 <term>` for each.
    - Merges hits by `rel_path` and skips Review paths; `Decisions/` is kept. Ranks by matched-term count DESC, `mtime_ms` DESC, `rel_path` ASC, then reads the top 2 with `notes read --full`.
    - If there are fewer than 3 items and hit #1 was read, it reads one neighbor (`rag.rs:154`): the first resolved `outgoing_links[].target_resolved_path`, otherwise the first `backlinks[].source_path`. The neighbor must not already be read and must not be under Review.
    - A failed search or read logs `warn!` and skips that item (`rag.rs:150`, `rag.rs:250`).
  - Excerpt (`rag.rs:294-322`):
    - Text comes from `parsed.body_plain`, or `raw_markdown` when `parsed` is absent. Whitespace is collapsed.
    - If the text is over 280 chars, the excerpt is a 280-**char** window centered on the earliest case-insensitive match of any term, or the opening text when nothing matches. It slices a `Vec<char>`, so multi-byte text cannot panic.
    - Each item is `[{title}] {excerpt}`. Blank bodies produce no item.
- `crates/rtt-notes/src/lib.rs`: adds `pub mod rag;` and re-exports `resolve_context_vault`, `ObsidianContextSource` and the six constants.
- JSON shapes were read (not run) from the CLI source `C:\Users\user\source\obsidian`:
  - `notes list --all` → `{"notes":[NoteSummary]}` (`src/cli/notes.rs:129-135`).
  - `search` → `{"results":[SearchHit]}` (`src/models/graph.rs:41`).
  - `notes read --full` → serialized `NoteDetail` (`src/cli/notes.rs:172-174`, `src/models/note.rs:28-34`). The title is therefore read from `summary.title`.

Tests (`crates/rtt-notes/tests/rag_tests.rs`, fake `CliRunner` plus a fake executable file in a temp dir; no real CLI or vault):
- `resolve_context_vault_priority_off_and_blank` (`:181`): priority order, `off`/` OFF `/`Off`, blank values falling through, CLI value beating config `off`, Off/Notion → `None`.
- `missing_cli_returns_one_notice_and_probes_path_once` (`:237`): exact notice text. Two `load_glossary` calls plus one `search_background` call make exactly one `--version` probe and no vault command.
- `failed_vault_query_returns_actionable_notice` (`:273`): exact notice for `ok:false`, timeout, and non-JSON output.
- `load_glossary_filters_sorts_dedupes_and_returns_every_entry` (`:296`): exact argv; drops `RTT 2026-12-03 0930`, `2026-12-03`, `RTT/Review/` and blank titles; keeps `RTT/Decisions/` and `RTT Roadmap`. Checks the full ordering (degree, then mtime, then title) and that all 37 entries come back (>25). Also checks alias trimming and case-insensitive dedupe, where the higher-ranked `Stackbite` wins over `stackbite`.
- `search_background_merges_terms_ranks_reads_top_two_and_one_outgoing_neighbor` (`:370`):
  - Checks the exact search, read and neighbor commands: 3 terms are searched and the 4th is not; matched-count ranking beats mtime; the Review hit is never read.
  - The Decisions note ranks first. Its unresolved and already-read outgoing links are skipped, so `Teams/Platform.md` is read as the neighbor.
  - Returns 3 items, so the cap holds. `--version` is called once. Blank-only terms run nothing.
- `search_background_tolerates_failures_and_falls_back_to_backlinks` (`:462`): one failing search and one failing read. The backlinks fallback skips the already-read, empty and Review entries, and the `raw_markdown` fallback is used when `parsed` is absent.
- `search_background_excerpts_multibyte_text_around_the_match` (`:512`): long Korean + emoji text gives exactly 280 chars containing the match. An upper-case ASCII match is found from a lower-case term. A short body is returned whole.

## Added guards

None beyond the plan. Every check in `rag.rs` is one that `M2-C4` asks for.

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| One startup notice on missing CLI / failed `notes list` (`rag.rs:167-186`) | Runs `rtt --vault WrongName`, or configures a vault without `bitefoundry-obsidian` installed | `Could not load Obsidian context for 'WrongName': ...` or `... bitefoundry-obsidian not found.` once; RTT stays M1 |
| CLI discovery cached once per source (`OnceLock`, `rag.rs:106`) | Every background refresh in a meeting | No repeated `PATH` scans or `--version` spawns |
| Review paths excluded from glossary, hits and neighbors (`rag.rs:118`) | Has RTT meeting-brief drafts under `RTT/Review/` | Unapproved drafts never reach the prompt; `RTT/Decisions/` does |
| Failed search/read skipped with `warn!` (`rag.rs:150`, `:250`) | One note is mid-sync, or one term hits a transient error | The other excerpts still arrive |

## Left out, and the result

- No `#[serde(default)]` on fields the CLI always emits (`aliases`, `raw_markdown`, `backlinks`, `outgoing_links`; see `src/models/note.rs:10-34`). If a future CLI drops one, `notes list` shows the startup notice and a bad read skips only that item.
- No `.trash/` filter (the CLI index excludes it). No cap on `notes list` or on the glossary size.
- No word-boundary snapping and no `…` markers on excerpts. A window can start or end mid-word.
- `warn!` lines carry only the command kind, with no terms, paths or error text, following the `cli.rs` rule that logs never include note text. `parse_json_cli_output` / `format_cli_run_error` already log the command label, exit code and `error.code`.
- No real-vault run: the brief forbids it in this task. Real-vault behavior has not been run here (planned as the orchestrator's `M2-T7` smoke test).

## For the owner

- **W3-m2-wire**: `ObsidianContextSource::system(vault, exclude_review_folder)` expects the bare export **folder** (e.g. `"RTT"`, from `NotesExport::Obsidian { folder, .. }`). It must not be `"RTT/Review"`. With `None` nothing is excluded. The match is a case-sensitive prefix on the CLI's `/`-separated `rel_path` (`rag.rs:99`, `rag.rs:118`).
- Spec wording "first case-insensitive match of any query term" is implemented as the **earliest position** among all terms (`rag.rs:311-316`), not the first term in list order.
- The `raw_markdown` fallback (`rag.rs:298`) is kept because the spec asks for it. Real `notes read --full` always emits `parsed` (`src/models/note.rs:31`), so it does not fire with the current CLI. It can be dropped later.

## Objections

None.

## Verification

Build output: worktree default `target/` (`C:\Users\user\source\RTT\.worktrees\w2\target`).

1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1` → exit code 0 (about 53 s, warm cache):

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
==> cargo test --workspace
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.12.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 175 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

   Summed over all 110 `test result:` lines: 1095 passed, 0 failed, 17 ignored (all 17 were already ignored before this change). `rag_tests.rs`: `7 passed; 0 failed`.

2. `git show --stat 81956b5`:

```text
 crates/rtt-notes/src/lib.rs         |   6 +
 crates/rtt-notes/src/rag.rs         | 389 ++++++++++++++++++++++++
 crates/rtt-notes/tests/rag_tests.rs | 568 ++++++++++++++++++++++++++++++++++++
 3 files changed, 963 insertions(+)
```

3. Not run: the real `bitefoundry-obsidian` binary and real vaults (forbidden by the brief), and latency on a real vault (not measured).
