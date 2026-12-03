[W2] M4 pipeline completed on `feat/m4-pipe` commit=936c005

Core: estimated 110, actual 169. Added: code 169 lines, tests 399 lines.

Physical additions from `git diff --numstat f190b05 936c005` include 398 new test lines and one updated test comment. Production deletions total 36 lines. Build output is the worktree's `target/` directory.

## Results

- Speaker attribution and M3 both queried the reported 2,000–2,500 ms speech interval. The test also verified the lag-based fallback for missing, empty and reversed intervals.
- The OpenAI Korean caption produced zero translation calls across open, tick and closed updates. The UI showed a done row with a speaker label, history contained the source with an empty translation, and the active note gained one line. English on OpenAI and Korean on Live Captions each produced one closed translation.
- A 30-second event for 1,500 microdollars immediately added $0.0015 to today's and session totals. The hour estimate crossed the configured partial-translation budget. A second charge after midnight persisted the previous day's cost and started a new daily total.

## Added guards

| Condition | Behavior and evidence |
|---|---|
| Nonpositive speech interval | Use the existing caption-lag calculation. `crates/rtt-pipeline/src/engine.rs:540` |
| Eight consecutive Latin tokens in a mixed turn | Translate the turn. Latin-script targets require a matching detected prefix to skip. `crates/rtt-pipeline/src/lang_skip.rs:16` |
| Revised detection or target change while queued | Recheck the target and discard superseded partial results. The private predicate uses the caller's current target snapshot. `crates/rtt-pipeline/src/engine.rs:531`, `crates/rtt-pipeline/src/engine.rs:3203` |
| Zero, negative or nonfinite charge | Check day rollover and ignore the amount. `crates/rtt-pipeline/src/cost.rs:132` |

## Left out

- Provider connections, real audio capture and UI assembly belong to other M4 tasks. The pipeline tests used synthetic captions, audio, time and translation responses.

## Objections

The legacy heard-language setting can equal the target even when the streaming utterance is in a different language. Caption translation now uses automatic source language in streaming mode. The regression test reproduced zero calls before the fix and passed afterward. `crates/rtt-pipeline/src/engine.rs:3499`, `crates/rtt-pipeline/tests/m4_stt_pipeline_tests.rs:253`

## Verification

| Command | Result |
|---|---|
| `cargo fmt --check` | Exit 0 |
| `cargo clippy -p rtt-pipeline --all-targets -- -D warnings` | Exit 0 |
| `cargo test -p rtt-pipeline` | 186 passed, including 8 M4 tests. Exit 0 |
| `node scripts/check-hangul.mjs` | 185 files scanned. Exit 0 |
