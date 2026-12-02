# W1-m3-base — M3 shared contracts, `FileSpeakerStore`, mechanical compile fixes

Done. `scripts/check.ps1` passes completely on `feat/m3-base` (fmt check, clippy `-D warnings`, `cargo test --workspace` 1120 tests passed / 0 failed, sync-version, check-hangul, check-deps → `ALL CHECKS PASSED`). Code commit `77a495e`.

Core: estimated 170, actual 279 physical production lines in owned paths (rustdoc required by `#![warn(missing_docs)]` and rustfmt reflow included; 22 lines removed). Added outside owned paths: 25 mechanical production lines. Total production 304, under the 510 stop line. Tests: 219 inline + 152 in test files (owned crates + `rtt-llm` pin test) + about 120 mechanical `speaker_label: None` lines in existing tests.

Build output: worktree default `C:\Users\user\source\RTT\.worktrees\w1\target` (5.4 GB).

## What was built

- `rtt-core` (`CONTRACT_VERSION = 10`): `LogEntry.speaker_label` and `NoteLine.speaker_label` (`serde(default, skip_serializing_if)`, so `None` serializes byte-identical to v9), `SpeakerSummary`, `UiUpdate::Speakers`, `UiCommand::RenameSpeaker`, `Config.speaker_diarization` (default `true`), new `speaker.rs` with `SpeakerProfile`, `SpeakerEmbedder` (`warm_up`/`is_model_cached` defaults, `embed`), `SpeakerProfileStore`; all re-exported from `lib.rs`.
- `rtt-session-core` (`SESSION_CONTRACT_VERSION = 8`): `TranscriptLine.speaker_label`; `ActivityMeter::start_system_only` (default `self.start()`) and `system_pcm_16k` (default empty). No existing `ActivityMeter` impl or fake needed a change.
- `rtt-store`:
  - `speakers.rs`: `SPEAKERS_FILE_NAME`, `FileSpeakerStore { data_dir }` + `new`. `load`: missing file → `([], [])` and no file created; BOM stripped; malformed root → one notice; malformed item → notice `Skipped speakers.json entry #N (...)` and skipped; empty or non-finite prototype vectors dropped (`speakers.rs:68`). `save`: `create_dir_all` + pretty JSON via the existing `write_file_atomic` (made `pub(crate)`, `saved.rs`).
  - `config.rs`: `speaker_diarization` parsed with the existing `parse_bool` (wrong type → field notice, default kept). `update_config_keys` strips a UTF-8 BOM (`config.rs:220`); rustfmt re-indented the surrounding `match`, so the diff shows +19/-11 for one semantic line plus the 6-line `parse_bool` call.
  - `HistoryRecord.speaker_label`, carried through `ParsedHistoryRow` into `LogEntry.speaker_label` on load. New `DataStore::append_history_with_speaker_label` (`lib.rs:299`); `append_history`, `append_history_with_speaker`, `append_history_with_meta` signatures unchanged.
  - `render_live_markdown`: `Speaker::Me` → `(Me) ` (unchanged), otherwise non-empty `speaker_label` → `(label) `, else nothing (`saved.rs:111`).
- `rtt-uicommon`: `FormattedRow.speaker_label` copied from `LogEntry`.
- `rtt-llm`: `format_note_line` (`client.rs:888`): `Me` first, then non-empty `speaker_label`, then legacy `Them:` / bare text.
- Mechanical fixes elsewhere: `speaker_label: None` in struct literals (`rtt-pipeline`, `rtt-runtime`, `rtt-session` tests, `rtt-testkit`, `rtt-tui`, `rtt-llm` tests); no-op arms `UiCommand::RenameSpeaker { .. } => {}` (`rtt-pipeline/src/engine.rs:1629`, `rtt-tui/examples/tui-demo.rs` ×2) and `UiUpdate::Speakers(_) => {}` (`rtt-tui/src/screens/live/mod.rs:1053`); `notes.rs` contract-version pin 9 → 10.
- One non-`None` mechanical site: `rtt-session/src/controller.rs:1344` and `:2343` build `TranscriptLine` from a `LogEntry` next to `speaker: entry.speaker, lang: entry.lang`; they copy `entry.speaker_label` the same way. No M3 wave owns `rtt-session`, so with `None` the new `TranscriptLine.speaker_label` would never be filled. Existing session tests pass unchanged.

## Tests added

- `rtt-core`: version 10 pin; `LogEntry`/`NoteLine` `speaker_label` roundtrip and omitted when `None`; `SpeakerProfile` (with/without `note`), `SpeakerSummary`, `UiUpdate::Speakers`, `UiCommand::RenameSpeaker` roundtrip; `SpeakerEmbedder` defaults.
- `rtt-store`: `FileSpeakerStore` missing file / save-into-missing-dir + roundtrip / BOM / corrupt items #2,#3 skipped with valid ones kept and bad prototypes dropped / malformed root; `update_config_keys` on a BOM file + `speaker_diarization` default, `false`, wrong-type notice; `append_history_with_speaker_label` JSONL key present/omitted, load restores labels, `render_live_markdown` `(Alice)`, unlabelled, and `Me` over a label.
- `rtt-llm` (`client/pin_tests.rs`): `Me` wins over a label, `Alice:`, `Speaker 2:` without `speaker`, empty label → `Them:`, `Unknown` → `Them:`, `None` → bare text.
- `rtt-uicommon`: `format_entry` copies `speaker_label`.

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| `speakers.json` BOM strip + per-item skip with notice (spec; same as `glossary.json`) | Edits `speakers.json` in Notepad (BOM, typo in one profile) | Other profiles load; one notice line per broken item |
| Drop empty / non-finite prototype vectors (spec) | Hand-edits a vector while adding a `note` | That vector is ignored; profile still loads |
| `update_config_keys` BOM strip (spec, M2 follow-up) | Saved `config.json` with Notepad, then changes a setting in the app | Setting saves instead of failing |
| `speaker_diarization` wrong-type notice (existing `parse_bool` pattern) | Writes `"speaker_diarization": "yes"` | One notice; diarization stays on |

The empty-label checks in `render_live_markdown` / `format_note_line` are the spec's "non-empty" rule, not extra guards.

## Left out, and the result

- `rtt-pipeline` (`notes.rs:279,352,467,477`, `range_summary.rs:109`) and `rtt-tui/src/fake_backend.rs` set `speaker_label: None`; W2-m3-pipe / W3 fill them. Until then notes, range summaries and the fake backend show no labels.
- No notice when a prototype vector is dropped: the spec did not ask for one; the profile still loads.
- Labels are not passed through `sanitize_single_line` in Markdown: they come from the single-line rename popup.
- `FileSpeakerStore::save` reuses `write_file_atomic`, so its temp file is named `.live-save.tmp.<pid>.<n>`. Cosmetic only.

## Objections / for the owner

- Plan vs brief on the Markdown label format: `docs/m3-diarization-plan.md:110` says `SaveLive` Markdown shows `[Alice]`; the brief (§2.3.4) says `"({label}) "`. I followed the brief, matching the existing `(Me) ` (`crates/rtt-store/src/saved.rs:111`).
- `append_history_with_speaker_label` takes 8 arguments under `#[allow(clippy::too_many_arguments)]`, the same pattern as `append_history_with_meta` (`crates/rtt-store/src/lib.rs:274`). If W2-m3-pipe prefers, `HistoryEntryInput` could be made public instead; I did not, to avoid widening the API without a caller.
- Suggestion for W2-m3-pipe: `range_summary.rs:109` builds `NoteLine` from saved `LogEntry` history; copying `entry.speaker_label.clone()` there makes range summaries show `Alice:` from saved history with one line.
- Renamed existing test `contract_version_is_nine_and_speaker_and_clear_live_roundtrip` → `..._ten_...` (`crates/rtt-core/src/lib.rs`) for the version bump; no test was deleted or loosened.

## `scripts/check.ps1`

`pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1` exit 0: `cargo fmt --check` OK, clippy `--workspace --all-targets -D warnings` OK, `cargo test --workspace` 1120 passed / 0 failed, `[sync-version] package.json version is 0.12.0`, `[check-hangul] no Hangul in 178 files`, `[check-deps] rtt-tui normal rtt-* deps OK`, `ALL CHECKS PASSED`.
