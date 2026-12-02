# W2-m2-pipe — M2 Pipeline Background Vault RAG Scheduling

Done: `M2-C5` and `M2-T5` are implemented on `rtt/w2-m2-pipe` (code commit `51804c0`), all edits stay inside `crates/rtt-pipeline/`, and `scripts/check.ps1` passes.

Core: estimated 180, actual 507 added production lines (418 non-blank, non-comment), 6 changed. Added: code 507 lines, tests 544 lines (`vault_context_tests.rs`) plus 21 mechanical `vault_context: None` lines. Under the 540-line stop line.

Production lines by file (`git diff --numstat`): `crates/rtt-pipeline/src/vault.rs` +307 (new; about 45 of it doc comments and 15 the Korean/English word lists), `engine.rs` +146/-5, `runtime.rs` +49/-1, `lib.rs` +5.

## What changed

- `vault.rs` (new, `pub mod vault` + re-exports in `lib.rs`):
  - `VAULT_REFRESH_COOLDOWN_MS = 10_000`, `VAULT_MAX_QUERY_TERMS = 3`, `VAULT_PROMPT_GLOSSARY_CAP = 15` (`vault.rs:7-13`).
  - `extract_query_terms` (`vault.rs:103`): sources are topic, newest 3 notes, newest 5 captions, in that order. Known terms first: case-insensitive substring of `term` or any alias emits the canonical `term` (Korean particles may follow, `스택바이트를` -> `Stackbite`). Then words: Hangul runs with one trailing particle stripped when the stem keeps >= 2 syllables, minus a filler list; ASCII runs >= 3 that are topic words, capitalized, acronyms or hyphenated ("strong"); then lowercase non-stopwords >= 4 ("weak"). Case-insensitive dedupe, cap 3.
  - `merge_prompt_glossary` (`vault.rs:181`): all manual entries in order, then up to 15 vault entries not already in manual (case-insensitive `term`), entries whose term/alias appears in `active_text` first, then vault order.
  - `VaultPhase` (`Off`/`Idle`/`Loading`/`Ready`) and `VaultState` (`vault.rs:44`, `vault.rs:56`) hold the engine's vault fields; `clear_live` (`vault.rs:86`) bumps the generation and clears background, query key and cooldown, keeping the glossary.
- `engine.rs`:
  - `PipelineInput::VaultGlossaryLoaded` / `VaultContextLoaded` (`engine.rs:294`, `:301`), `PipelineAction::LoadVaultGlossary` / `SearchVaultContext` (`:393`, `:395`), `with_vault_context_enabled` (`:880`).
  - Startup: the first `handle()` emits `LoadVaultGlossary` once (`:989`). On arrival a notice is sent as `UiUpdate::Notice` and the session stays M1-only; otherwise the glossary is stored and a warm-up search is tried at once (`:1086-1094`). With a topic or cold-start notes that search runs; with neither, the extracted query is empty and nothing is sent.
  - Dirty signals: closed caption after the `ClearLive` floor (`:1364`), memo (`:1594`), pin (`:1599`), note item edit (`:1623`), keynote result (`:2243`).
  - `maybe_dispatch_vault_search` (`:1826`), called on `Tick` (`:2832`) and after the glossary loads: skips unless `Ready`, not in flight, dirty and past the 10s cooldown; extracts against manual + vault entries; sorted lowercase query key; equal or empty key clears dirty and sends nothing; else marks in flight and emits `SearchVaultContext { generation, terms }`.
  - `VaultContextLoaded` clears in-flight and applies the background only for the current generation (`:1096-1104`). `ClearLive` calls `vault.clear_live()` (`:2126`).
  - `build_prompt_context` (`:1785`) passes `merge_prompt_glossary(manual, vault, topic + notes + newest 5 captions)` and `background`; with no vault glossary it clones the manual glossary as before, so M1 prompts are unchanged (the existing `context_feedback_tests` pass unmodified).
- `runtime.rs`: `PipelineDeps::vault_context: Option<Arc<dyn VaultContextSource>>` (`runtime.rs:419`, `None` in `production` at `:459`), `with_vault_context` (`:479`), `build_engine` passes `.with_vault_context_enabled(deps.vault_context.is_some())` (`:658`); `dispatch_action` runs `load_glossary` / `search_background` through `spawner.spawn_io` (`:1042`, `:1055`) for both the threaded runtime and `PipelineDriver`. No new threads.
- Tests: `vault_context: None` added to the 21 existing `PipelineDeps { ... }` literals in `crates/rtt-pipeline/tests/*.rs` (additions only).

Three refinements inside the extractor go beyond the spec wording; each traces to a case real captions hit:

1. ASCII word boundaries in term matching (`contains_term`, `vault.rs:219`): an ASCII letter/digit at the edge of a name must not continue into another ASCII letter/digit. Without it a vault note titled `Go` or `AI` matches inside `going` / `said` on almost every English caption. Korean particles still attach freely.
2. A sentence-initial capital does not make a proper noun (`classify`, `vault.rs:271`): Live Captions capitalize every sentence, so `Sounds`, `Okay`, `Then` would otherwise outrank `kubernetes`. Internal capitals still count (`OpenAI`, `API` at sentence start).
3. Words already covered are skipped (`vault.rs:157`): a word equal to a known name, or contained in an already chosen term (`Agent` after `Agent Knowledge`, `스택바이트` after `Stackbite`), does not take one of the 3 slots.

## Tests added (`crates/rtt-pipeline/tests/vault_context_tests.rs`, 10 tests)

- `known_terms_match_canonically_through_korean_particles`: alias with `를` -> canonical, Korean term with `은`, `Go` not matched in `going`, all-caps repeat not re-added.
- `korean_words_drop_trailing_particles_and_fillers`: `회의에서`/`마이그레이션까지` stripped, `우리가` dropped as filler, `회의` kept whole.
- `lowercase_tech_words_of_four_or_more_letters_are_used`: `kubernetes`, `cluster`; `aws` and stopwords out.
- `proper_nouns_and_topic_words_come_before_lowercase_words_and_cap_at_three`: cap 3, sentence-initial `Sounds` not strong, topic words first, newest note before older note.
- `merge_keeps_manual_first_promotes_session_matches_and_caps_vault_additions`: manual untouched first, duplicate of manual skipped, term and alias matches promoted, exactly 15 vault additions.
- `disabled_vault_context_emits_no_vault_actions` (engine directly): no vault actions over ticks, captions, 60s and `ClearLive`; prompt context is the M1 one.
- `startup_loads_glossary_once_warms_up_and_feeds_every_live_request` (`PipelineDriver` + `ManualSpawner` + `ManualClock` + fake `VaultContextSource`): one I/O load, warm-up search from the topic, then partial translate, closed translate, reply and Say all carry manual + promoted vault glossary and the background; still one load after more ticks.
- `startup_notice_is_forwarded_and_the_session_stays_m1_only`: notice reaches the UI, no searches afterwards, M1 prompt.
- `cooldown_and_query_key_debounce_limit_searches`: new term waits until exactly 10s after the last search; same query = 0 repeat searches over 60s; a memo with a new name triggers a search.
- `single_flight_and_clear_live_drop_stale_results_but_keep_vault_glossary`: no warm-up without topic/notes; second search held while one is in flight; `ClearLive` during the search drops its late result, keeps the vault glossary, and the next signal searches immediately in the new generation.

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Single flight (`in_flight`) | Talks while a vault search is still running (cold index, slow disk) | At most one search queued; no pile-up on the I/O thread |
| 10s cooldown + sorted query-key equality | Talks on one topic for minutes, or switches topic mid-meeting | Unchanged query: 0 searches; new terms: next search within 10s |
| `generation` check on `VaultContextLoaded` | Presses `Ctrl+L` while a search is in flight | Pre-clear excerpts never reach the new segment's prompts |
| `VaultPhase::Off` after a startup notice | Runs `rtt --vault WrongName` or has no `bitefoundry-obsidian` | One notice; prompts stay M1; no CLI call per topic change (plan §2 "continues in M1-only mode") |
| Searches wait for the glossary (`Ready`) | Starts with a topic set; first captions arrive before the vault list returns | Warm-up search uses vault titles as known terms; earlier signals fold into it |
| Word boundary / sentence-initial / covered-word rules (above) | English captions; vaults with short titles | The 3 query slots go to names and terms actually discussed |

## Left out, and the result

- Removing a note item (`Del`) does not mark the query dirty (plan lists pin, memo, edit only); the next caption or keynote refreshes it.
- No retry of the glossary load after a notice: the user fixes the vault/CLI and restarts RTT.
- No topic-change trigger: `context_hint` is fixed for the run (no command changes it in the engine).
- No caching of the merged prompt glossary: it is recomputed per request over all vault entries (a few thousand lowercase compares). Not measured.

## For the owner

- Shared I/O lane: vault glossary loads and searches run on the single `rtt-io` thread (`runtime.rs:100`) as the brief required. While a search runs (about 1 s per plan §1 timings; up to `RAG_CLI_TIMEOUT` = 10 s per CLI call when the CLI hangs), a `Ctrl+S` save or an older-history page load waits behind it.
- Query churn: when topic, notes and known terms give fewer than 3 terms, caption words fill the rest and change with nearly every sentence, so a search runs about every 10 s while people talk (bounded by the cooldown). Korean caption words all count as "strong" per spec, so verb forms such as `검토했습니다` can take a slot. The "steady topic -> 0 searches" claim in plan §6 holds when topic/notes/known terms fill all 3 slots. If that rate is too high, using caption words only when topic and notes give no term is a one-line change in `extract_query_terms`.
- `dispatch_action` now has 7 parameters (`runtime.rs`), clippy's `too_many_arguments` limit; the next added dependency should bundle them.
- `ManualSpawner::drain_io()` named in plan §4 does not exist; tests use the existing `run_next_io()`.

## Objections

None.

## Verification

Build output: worktree default `target/` (`C:\Users\user\source\RTT\.worktrees\w3\target`).

1. `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1` on the code commit -> exit code 0 (about 46 s, warm cache). Step headers and node-step output, verbatim:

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

   `cargo test --workspace` totals summed over all 110 `test result:` lines: 1098 passed, 0 failed, 17 ignored (all pre-existing). W1's run had 1088 passed; the difference is the 10 new `vault_context_tests`.

2. `git diff --stat` before the code commit:

```text
 crates/rtt-pipeline/src/engine.rs                  | 151 +++++-
 crates/rtt-pipeline/src/lib.rs                     |   5 +
 crates/rtt-pipeline/src/runtime.rs                 |  50 +-
 crates/rtt-pipeline/src/vault.rs                   | 429 ++++++++++++++++
 crates/rtt-pipeline/tests/annot_engine_tests.rs    |   1 +
 crates/rtt-pipeline/tests/brief_tests.rs           |   1 +
 crates/rtt-pipeline/tests/clear_live_tests.rs      |   1 +
 crates/rtt-pipeline/tests/compose_tests.rs         |   1 +
 crates/rtt-pipeline/tests/keep_engine_tests.rs     |   1 +
 crates/rtt-pipeline/tests/language_tests.rs        |   1 +
 .../rtt-pipeline/tests/llm_availability_tests.rs   |   2 +
 .../tests/memory_and_late_partial_tests.rs         |   1 +
 crates/rtt-pipeline/tests/notes_tests.rs           |   2 +
 crates/rtt-pipeline/tests/pipeline_tests.rs        |   3 +
 crates/rtt-pipeline/tests/range_summary_tests.rs   |   1 +
 crates/rtt-pipeline/tests/reopen_tests.rs          |   1 +
 crates/rtt-pipeline/tests/resume_notes_tests.rs    |   2 +
 crates/rtt-pipeline/tests/resume_reply_tests.rs    |   1 +
 .../tests/speaker_attribution_tests.rs             |   1 +
 .../rtt-pipeline/tests/translation_switch_tests.rs |   1 +
 crates/rtt-pipeline/tests/vault_context_tests.rs   | 544 +++++++++++++++++++++
 21 files changed, 1194 insertions(+), 6 deletions(-)
```

   (`vault.rs` was later compacted from 429 to 307 lines by turning the word lists into whitespace-separated string constants; the commit has the 307-line version.)

3. `git status -sb` after the code commit: `## rtt/w2-m2-pipe`, clean.

4. Not run: a real `bitefoundry-obsidian` vault (W2-m2-rag adapter and W3-m2-wire assembly are separate), real OpenAI calls (not needed; requests are checked through the fake translator/reply suggester).
