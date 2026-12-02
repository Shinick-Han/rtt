# W1-base — M1 Shared Contracts & Glossary Store

Done: `M1-C1`, `M1-C2`, `M1-T1` and `M1-T2` are implemented on `rtt/w1-base` (code commit `ad25027`), the whole workspace compiles with `prompt_context: None` at existing call sites, and `scripts/check.ps1` passes completely.

Core: estimated 100, actual 209 (163 without doc comments and blank lines). Added: code 209 lines, tests 282 lines; plus 45 mechanical `prompt_context: None` lines (44 in compile-only files, 1 in an existing `rtt-core` test literal).

Production lines by file: `crates/rtt-store/src/glossary.rs` 149 (new), `crates/rtt-core/src/llm.rs` +49/-1, `crates/rtt-core/src/lib.rs` +3/-3, `crates/rtt-core/src/config.rs` +3, `crates/rtt-store/src/lib.rs` +4/-1, `crates/rtt-store/src/config.rs` +1. Under the 300-line stop line; most of the overrun against the estimate is rustfmt-expanded notice pushes and doc comments in `glossary.rs`.

## What changed

- `rtt-core`: `GlossaryEntry` and `PromptContext` (with `is_empty`) exactly as in plan §3 `M1-C1`, re-exported at the crate root; `prompt_context: Option<PromptContext>` (`serde(default, skip_serializing_if = "Option::is_none")`) on `TranslateRequest`, `ReplyRequest`, `ComposeRequest`; `Config::context_hint: String` (default `""`); `CONTRACT_VERSION = 8` with both assertions updated.
- `rtt-store`: `parse_config_str` reads `"context_hint"` via `parse_trimmed_string_allow_empty`; new `glossary.rs` exports `GLOSSARY_FILE_NAME`, `GlossaryLoadResult`, `load_glossary`, `parse_glossary_str` (re-exported from `rtt_store`).
- Compile-only: `prompt_context: None` appended to existing request literals in `rtt-llm` tests/pin tests, `rtt-testkit/src/llm.rs`, `rtt-pipeline/src/engine.rs`, `rtt-runtime/src/{runtime,startup}.rs`. Additions only (44 `+` lines, 0 `-` lines), no runtime behavior change.

Tests added: `rtt-core` `m1_t1_prompt_context_contracts_roundtrip_and_omit_when_none`, `m1_t1_context_hint_roundtrips` (+ default assertions); `rtt-store` `m1_t2_config_context_hint_trimmed_missing_default_and_wrong_type_notice`, `m1_t2_config_context_hint_survives_settings_update`, `m1_t2_glossary_missing_file_is_silent_and_not_created`, `m1_t2_glossary_loads_string_and_object_forms_with_bom` (also empty array), `m1_t2_glossary_malformed_json_non_array_root_and_unreadable_file_emit_one_notice`, `m1_t2_glossary_skips_invalid_entries_and_fields_with_indexed_notices`.

## Added guards

All rows are required by plan §3 `M1-C2`; nothing beyond it was added.

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Strip leading UTF-8 BOM (`glossary.rs`) | Saves `glossary.json` from Notepad / PowerShell 5.1 `Set-Content -Encoding UTF8` | Glossary loads normally |
| Unreadable file / malformed JSON / non-array root -> empty + 1 notice | Typo that breaks the JSON, or writes an object instead of an array | One startup notice; app runs without a glossary |
| Skip invalid item with `#N` notice | One item is a number, `null`, or has a missing/blank `term` | Notice naming entry `#N`; other entries load |
| Drop invalid `aliases` / `note` with notice, keep the term | Writes `"aliases": "x"`, a non-string alias, or a non-string `note` | Notice naming entry `#N`; the term still loads |
| Trim values, drop blank aliases, blank `note` -> `None` | Leaves stray spaces or `""` in the file | Nothing; clean entries |

## Left out, and the result

- No entry-count cap, no dedupe of terms/aliases: duplicates in `glossary.json` pass through as-is; prompt size is bounded later by `MAX_PROMPT_CONTEXT_CHARS` in `rtt-llm` (W2).
- No file watcher: `glossary.json` edits apply on the next launch.
- `null` for `aliases` / `note` is treated as a wrong type (plan: "non-string emits a notice"): a user writing `"note": null` gets a notice, and the term still loads.
- No redundant field-level `#[serde(default)]` on `Config::context_hint`: `Config` already has struct-level `#[serde(default)]` (`crates/rtt-core/src/config.rs:27`), so a missing key deserializes to `""` (asserted in `config_deserializes_empty_and_unknown_keys`).
- No `format_prompt_context`, prompt injection, Active Context Card, `PipelineDeps`/`AssemblyConfig` wiring, `--topic` or README changes (W2-llm / W3-app).

## For the owner

- Default `Translator::compose` now forwards the request's context: `prompt_context: req.prompt_context.clone()` (`crates/rtt-core/src/llm.rs:217`), doc comment updated. A translator without its own `compose` therefore keeps the Say context instead of silently dropping it. No behavior change today because every caller passes `None`.
- Existing defect, not fixed (outside owned scope): `config.json` with a leading UTF-8 BOM falls back to **all** defaults. `load_config` passes the raw text straight to `parse_config_str` (`crates/rtt-store/src/config.rs:34`). Verified with a temporary test (reverted): `parse_config_str("\u{feff}{\"context_pairs\": 4}")` -> notice `Could not parse config.json; using defaults: expected value at line 1 column 1`, `context_pairs = 3`. Users who add `context_hint` with PowerShell 5.1 `Set-Content -Encoding UTF8` would hit this. Suggest the same one-line `strip_prefix('\u{feff}')` in `parse_config_str`.
- `crates/rtt-testkit/README.md:79` shows a `TranslateRequest { id, text, context }` example that was already missing `source`/`target` and now also lacks `prompt_context`. It is not compiled and is outside owned paths.
- `SESSION_CONTRACT_VERSION` in `crates/rtt-session-core/src/lib.rs:24` stays `7`; it is a separate contract and the plan does not mention it.

## Verification

Build output: worktree default `target/` (`C:\Users\user\source\RTT\.worktrees\w1\target`).

1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1` -> exit code 0 (about 71 s). Step headers and node-step output, verbatim:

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

   `cargo test --workspace` totals summed over all 107 `test result:` lines: 1065 passed, 0 failed, 17 ignored (all pre-existing ignores). `cargo fmt --check` and `cargo clippy --workspace --all-targets -- -D warnings` printed no diagnostics.

2. `git diff --stat` and `git status -sb` before the code commit (`glossary.rs` was still untracked, so it is not in the stat):

```text
 crates/rtt-core/src/config.rs            |  16 ++++
 crates/rtt-core/src/lib.rs               | 132 +++++++++++++++++++++++++--
 crates/rtt-core/src/llm.rs               |  50 ++++++++++-
 crates/rtt-core/src/notes.rs             |   2 +-
 crates/rtt-llm/src/client/pin_tests.rs   |   3 +
 crates/rtt-llm/tests/catalog_tests.rs    |   2 +
 crates/rtt-llm/tests/client_pin_tests.rs |   3 +
 crates/rtt-llm/tests/compose_tests.rs    |   3 +
 crates/rtt-llm/tests/llm_tests.rs        |  20 +++++
 crates/rtt-pipeline/src/engine.rs        |   4 +
 crates/rtt-runtime/src/runtime.rs        |   3 +
 crates/rtt-runtime/src/startup.rs        |   2 +
 crates/rtt-store/src/config.rs           |   1 +
 crates/rtt-store/src/lib.rs              |   5 +-
 crates/rtt-store/tests/store_tests.rs    | 148 ++++++++++++++++++++++++++++++-
 crates/rtt-testkit/src/llm.rs            |   4 +
 16 files changed, 387 insertions(+), 11 deletions(-)
```

```text
## rtt/w1-base
 M crates/rtt-core/src/config.rs
 M crates/rtt-core/src/lib.rs
 M crates/rtt-core/src/llm.rs
 M crates/rtt-core/src/notes.rs
 M crates/rtt-llm/src/client/pin_tests.rs
 M crates/rtt-llm/tests/catalog_tests.rs
 M crates/rtt-llm/tests/client_pin_tests.rs
 M crates/rtt-llm/tests/compose_tests.rs
 M crates/rtt-llm/tests/llm_tests.rs
 M crates/rtt-pipeline/src/engine.rs
 M crates/rtt-runtime/src/runtime.rs
 M crates/rtt-runtime/src/startup.rs
 M crates/rtt-store/src/config.rs
 M crates/rtt-store/src/lib.rs
 M crates/rtt-store/tests/store_tests.rs
 M crates/rtt-testkit/src/llm.rs
?? crates/rtt-store/src/glossary.rs
```

   `git diff --stat main..HEAD` after code commit `ad25027`:

```text
 crates/rtt-core/src/config.rs            |  16 ++++
 crates/rtt-core/src/lib.rs               | 132 +++++++++++++++++++++++++--
 crates/rtt-core/src/llm.rs               |  50 ++++++++++-
 crates/rtt-core/src/notes.rs             |   2 +-
 crates/rtt-llm/src/client/pin_tests.rs   |   3 +
 crates/rtt-llm/tests/catalog_tests.rs    |   2 +
 crates/rtt-llm/tests/client_pin_tests.rs |   3 +
 crates/rtt-llm/tests/compose_tests.rs    |   3 +
 crates/rtt-llm/tests/llm_tests.rs        |  20 +++++
 crates/rtt-pipeline/src/engine.rs        |   4 +
 crates/rtt-runtime/src/runtime.rs        |   3 +
 crates/rtt-runtime/src/startup.rs        |   2 +
 crates/rtt-store/src/config.rs           |   1 +
 crates/rtt-store/src/glossary.rs         | 149 +++++++++++++++++++++++++++++++
 crates/rtt-store/src/lib.rs              |   5 +-
 crates/rtt-store/tests/store_tests.rs    | 148 +++++++++++++++++++++++++++++-
 crates/rtt-testkit/src/llm.rs            |   4 +
 17 files changed, 536 insertions(+), 11 deletions(-)
```

   `git status -sb` after code commit: `## rtt/w1-base` (clean).
