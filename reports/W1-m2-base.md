# W1-m2-base — M2 Shared Contracts, Config Loader & Prompt Section

Done: `M2-C1`, `M2-C2`, `M2-C3` and `M2-T1`..`M2-T3` are implemented on `rtt/w1-m2-base` (code commit `8480f97`), the whole workspace compiles with `background: Vec::new()` at the three listed literals, and `scripts/check.ps1` passes.

Core: estimated 55, actual 49. Added: code 49 lines, tests 274 lines; plus 3 mechanical `background: Vec::new()` lines in the compile-only files. Under the 165-line stop line.

Production lines by file (non-test part of each file, `git diff -U0`): `crates/rtt-core/src/llm.rs` +23/-1, `crates/rtt-llm/src/prompts.rs` +16/-4 (most of it the doc comment and the new section), `crates/rtt-core/src/config.rs` +4, `crates/rtt-store/src/config.rs` +4/-2, `crates/rtt-core/src/lib.rs` +2/-1.

## What changed

- `rtt-core` (`M2-C1`): `CONTRACT_VERSION = 9` (`crates/rtt-core/src/lib.rs:45`, both assertions updated); `PromptContext::background: Vec<String>` with `serde(default, skip_serializing_if = "Vec::is_empty")` (`crates/rtt-core/src/llm.rs:57`), included in `is_empty()` (`llm.rs:68`); `VaultGlossaryLoad` (`llm.rs:74`) and `VaultContextSource` (`llm.rs:82`) exactly as in plan §4, re-exported at the crate root (`lib.rs:32`); `Config::context_vault: String`, default `""` (`crates/rtt-core/src/config.rs:89`).
- `rtt-store` (`M2-C2`): `parse_config_str` drops one leading `\u{feff}` (`crates/rtt-store/src/config.rs:55`, same one-liner as `glossary.rs:49`) and reads `"context_vault"` through `parse_trimmed_string_allow_empty` (`config.rs:194`). `"off"` is stored as written (trimmed); interpreting it is `resolve_context_vault`'s job (W2-m2-rag).
- `rtt-llm` (`M2-C3`): `MAX_PROMPT_CONTEXT_CHARS = 3_200` (`crates/rtt-llm/src/prompts.rs:139`), `BACKGROUND_HEADING = "Vault background:"` (`prompts.rs:144`). `format_prompt_context` appends `- <item>` for each `collapse_ws`-normalized non-blank excerpt in slice order after `Recent session notes:`, using the existing `fitting_count`/`push_section` (`prompts.rs:176-185`). The M1 code above it is untouched, so an empty `background` renders the same bytes as M1.
- Compile-only: `background: Vec::new()` on the literal in `crates/rtt-pipeline/src/engine.rs` (`build_prompt_context`), `crates/rtt-pipeline/tests/context_feedback_tests.rs` (`ctx()` helper) and `crates/rtt-runtime/tests/context_assembly_tests.rs`. Additions only, no behavior change.

Tests added:
- `M2-T1`: `rtt-core` `m2_t1_prompt_context_background_roundtrips_omits_when_empty_and_counts_for_is_empty` (exact JSON, M1-shaped JSON still parses, empty `background` omitted, background-only context is non-empty, `VaultGlossaryLoad::default`, `VaultContextSource` usable as `Arc<dyn _>`), `m2_t1_context_vault_defaults_empty_and_roundtrips`, default assertion in `config_defaults_match_section_6_7`, `CONTRACT_VERSION == 9` in both tests.
- `M2-T2`: `rtt-store` `m2_t2_config_with_utf8_bom_loads_instead_of_falling_back_to_defaults` (file with BOM + CRLF via `load_config`), `m2_t2_config_context_vault_trimmed_missing_default_and_wrong_type_notice`, `m2_t2_config_context_vault_survives_settings_update`.
- `M2-T3`: `rtt-llm` `m2_t3_format_prompt_context_appends_vault_background_after_notes_in_order` (`MAX_PROMPT_CONTEXT_CHARS == 3_200`, exact full block, whitespace collapse, blank skipped, background-only, blank-only -> `None`), `m2_t3_format_prompt_context_gives_background_only_the_budget_left_after_notes` (kept excerpts are a prefix in slice order, the next one would not fit; notes that fill the budget drop the whole section and the output equals the no-background output), pin test `m2_t3_vault_background_is_appended_after_notes_in_translate_compose_reply_system_message` (translate/compose/reply system message = base + block ending in `Vault background:`, every other body field unchanged; blank-only background gives byte-identical bodies). The existing `m1_t3_*` exact-string tests now carry `background: Vec::new()` and still pass unchanged, which pins M1 byte-identity.

## Added guards

None beyond the plan. Every row below is required by plan §4 `M2-C2` / `M2-C3`.

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Strip leading UTF-8 BOM in `parse_config_str` | Edits `config.json` in Notepad or with PowerShell 5.1 `Set-Content -Encoding UTF8` | `config.json` loads instead of resetting every setting to defaults |
| `context_vault` of a non-string type -> default `""` + notice (existing `parse_trimmed_string_allow_empty`) | Writes `"context_vault": true` | One notice naming `'context_vault'`; other keys load |
| Blank background excerpts skipped; excerpts that do not fit the remaining budget dropped, heading omitted when none fit | Long notes plus vault hits in one session | Prompt stays within 3,200 chars; topic, glossary and notes keep priority |

## Left out, and the result

- No field-level `#[serde(default)]` on `Config::context_vault`: `Config` already has struct-level `#[serde(default)]` (`crates/rtt-core/src/config.rs:27`) like `context_hint`; a missing key deserializes to `""` (asserted in `m2_t1_context_vault_defaults_empty_and_roundtrips`).
- No `"off"` handling, vault resolution, CLI adapter, scheduling or wiring here (W2-m2-rag / W2-m2-pipe / W3-m2-wire). `engine.rs` still sends an empty `background`, so runtime behavior is M1 until Wave 2 lands.
- No per-item cap on background excerpt length in `rtt-llm`: the adapter caps excerpts at 280 chars (`M2-C4`); an over-long first excerpt simply does not fit and the section is dropped.

## For the owner

- Existing defect, not fixed (the brief limits the BOM strip to `parse_config_str`): with a BOM-prefixed `config.json`, saving from Settings fails. `update_config_keys` parses the file with `serde_json::from_str::<Value>(&raw)?` and no BOM strip (`crates/rtt-store/src/config.rs:213`); the caller returns `Could not save settings: ...` (`crates/rtt-session/src/settings.rs:766`). Verified with a temporary test (reverted): `update_config_keys` on `"\u{feff}{\"context_pairs\": 4}"` -> `Err(Serialize(Error("expected value", line: 1, column: 1)))`, file unchanged (`context_pairs` still 4). Now that M2 makes the BOM file load, a user who edited `config.json` in Notepad sees their settings but cannot change them in Settings. Suggest the same one-line strip at `config.rs:213`.
- Two existing tests were adjusted for the new constant/field, not loosened: `contract_version_is_eight_and_...` renamed to `contract_version_is_nine_and_speaker_and_clear_live_roundtrip` (`crates/rtt-core/src/lib.rs`); `m1_t3_format_prompt_context_truncates_oversized_topic_by_chars_before_other_sections` now repeats the topic `MAX_PROMPT_CONTEXT_CHARS` times instead of `3_000` (3,000 chars + header would fit under 3,200 and the test would stop testing truncation), and gains a background item plus `!out.contains("Vault background:")`.

## Objections

None.

## Verification

Build output: worktree default `target/` (`C:\Users\user\source\RTT\.worktrees\w1\target`).

1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1` -> exit code 0 (about 110 s, warm cache). Step headers and node-step output, verbatim:

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
==> cargo test --workspace
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.12.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 174 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

   `cargo test --workspace` totals summed over all 109 `test result:` lines: 1088 passed, 0 failed, 17 ignored (all pre-existing ignores). All new `m2_t1_*`, `m2_t2_*`, `m2_t3_*` tests and the adjusted `m1_t3_*` tests appear as `ok`.

2. `git diff --stat HEAD~1` for the code commit `8480f97`:

```text
 crates/rtt-core/src/config.rs                      |  19 ++++
 crates/rtt-core/src/lib.rs                         |  73 ++++++++++++-
 crates/rtt-core/src/llm.rs                         |  24 ++++-
 crates/rtt-core/src/notes.rs                       |   2 +-
 crates/rtt-llm/src/client/pin_tests.rs             |  45 ++++++++
 crates/rtt-llm/src/prompts.rs                      | 114 ++++++++++++++++++++-
 crates/rtt-pipeline/src/engine.rs                  |   1 +
 .../rtt-pipeline/tests/context_feedback_tests.rs   |   1 +
 crates/rtt-runtime/tests/context_assembly_tests.rs |   1 +
 crates/rtt-store/src/config.rs                     |   6 +-
 crates/rtt-store/tests/store_tests.rs              |  52 ++++++++++
 11 files changed, 326 insertions(+), 12 deletions(-)
```

3. Not run: real OpenAI calls (not needed; prompt bodies are pinned offline), any vault/CLI behavior (Wave 2).
