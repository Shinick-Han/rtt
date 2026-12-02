# W2 Report — langfix TUI (`crates/rtt-tui`)

Done: implemented `LF-U1..LF-U3` and tests `LF-T7..LF-T10` on branch `rtt/w2-langfix`, and `scripts\check.ps1` passed across the workspace.

Core: estimated 90, actual 114 (net across `screens/live/keys.rs`, `screens/live/lang_panel.rs`, `screens/settings/dropdown.rs`, `screens/settings/keys.rs`, `screens/settings/render.rs`, `chrome/status_bar.rs`). Added: code 147 net lines (+190 / -43 across 12 non-test files in `crates/rtt-tui/src`), tests 483 net lines (+514 / -31 across 5 updated test files and `crates/rtt-tui/tests/langfix_ui_tests.rs`).

## Implemented Scope

- **LF-U1 — F10 & F1 Settings reapply fix**:
  - `crates/rtt-tui/src/screens/live/keys.rs` & `crates/rtt-tui/src/screens/live/mod.rs`: `resolve_lang_panel_caption()` sets `original_caption` to `Some(loc)` only for `Set(loc)` and `Applying { to }`, leaving `None` for `Unknown`, `NeedsRestart`, and `Failed`. `apply_languages_update()` passes the previous resolved selection to `sync_lang_panel_with_languages()` so untouched panel selections still follow incoming `SessionUpdate::Languages` updates even when opened from a non-`Set` state, while `F10` -> `Enter` emits `SessionCommand::SetCaptionLocale(selected)`.
  - `crates/rtt-tui/src/screens/settings/dropdown.rs`: `SettingsDropdownState::caption_locale()` keeps `selected` initialized to `current` while setting `original` from `languages.caption` (`Set`/`Applying` only), so confirming a locale in `Unknown`, `NeedsRestart`, or `Failed` emits `SettingsDropdownAction::SelectCaptionLocale(loc)` instead of `ConfirmUnchanged`.
- **LF-U2 — Honest caption language status display (plain English, no badges/borders)**:
  - `crates/rtt-tui/src/screens/live/lang_panel.rs` & `crates/rtt-tui/src/screens/live/render.rs`: `build_lang_panel_lines()` accepts `caption_state: &CaptionLocaleState` and appends `…` (`Applying`), ` (restart Live Captions)` (`NeedsRestart`, muted), ` (failed)` (`Failed`, danger), or ` (not set)` (`Unknown` with a selected locale, muted) only when the selected value matches the active non-`Set` state; moving to another locale drops the suffix.
  - `crates/rtt-tui/src/screens/settings/render.rs`: `push_language_section_lines()` renders `Set(loc)` -> `loc.label()`, `Applying { to }` -> `{}…`, `NeedsRestart { to }` -> `to.label()` + muted ` (restart Live Captions)`, `Failed { to, .. }` -> `to.label()` + danger ` (failed)`, `Unknown` -> `-`.
  - `crates/rtt-tui/src/chrome/status_bar.rs`: `build_mode_with_lang_spans()` renders `NeedsRestart { to }` as `{} (restart)` (muted) and `Failed { to, .. }` as `{} (failed)` (danger), preserving `{}…` (muted) for `Applying`.
- **LF-U3 — `Translate my speech` setting row & backend wiring**:
  - `crates/rtt-tui/src/state/mod.rs`: added `translate_me: bool` (default `false`), `TuiState::translate_me(&self) -> bool`, and replaced W1's placeholder `SessionUpdate::TranslateMe(_) => false` with real state update.
  - `crates/rtt-tui/src/fake_backend.rs` & `crates/rtt-tui/src/runner.rs`: wired `translate_me: bool`, `snapshot()` inclusion, and `SessionCommand::SetTranslateMe` in `FakeSessionBackend`; included `SessionUpdate::TranslateMe(false)` in `NoopSessionBackend::snapshot()`.
  - `crates/rtt-tui/src/screens/settings/` (`mod.rs`, `render.rs`, `keys.rs`, `dropdown.rs`): added `SettingsRow::TranslateMe` right after `TargetLang` (`ALL` 10 -> 11), rendered `"  Translate my speech "` (22-column label) with `On` / `Off`, wired immediate `←`/`→` toggle (`SetTranslateMe(!state.translate_me())`), and added `SettingsDropdownKind::TranslateMe` / `SettingsDropdownAction::SelectTranslateMe` (`On`/`Off` dropdown on `Enter`).

## Added Guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| None | — | — |

## Left Out, and the Result

- `Translate my speech` row in the `F10` panel: omitted per scope; users toggle it in `F1 Settings` -> `Language`.
- Dedicated keybinding or CLI flag for `Translate my speech`: omitted per scope; users toggle via `F1 Settings` or `tui.json`.
- Status bar narrow-width drop priority and Settings popup height (`OVERVIEW_CONTENT_LINES = 17`) changes: omitted per scope; on `80x24`/`120x30` all 16 overview lines plus the version line still fit in 17 inner rows without scrolling (without the blank spacer row above the version line).
- Re-sending `SetCaptionLocale` when already `Set(loc)` or `Applying { to }`: omitted; confirming an already-active or in-flight locale remains a no-op.

## For the Owner & Objections

- **Objections**: None on cut guards.
- **Observation (`crates/rtt-tui/src/screens/settings/render.rs:39`)**: Keeping `OVERVIEW_CONTENT_LINES = 17` preserved the existing centered popup geometry (`78x19` on `120x30`, `setpop_ui_tests.rs:597`) while fitting all 16 lines + version row cleanly without a scrollbar. If a blank spacer line above the version line is desired in a future UI pass, bumping `OVERVIEW_CONTENT_LINES` to `18` and updating `setpop_ui_tests.rs:597` will restore it.

## Updated Existing Tests, Captures & New Tests

- **Updated existing tests (directly affected by `LF-U2` status text or `SettingsRow::ALL` 10 -> 11)**:
  - `crates/rtt-tui/src/chrome/status_bar/pin_tests.rs`: `b_p1_needs_restart_and_failed_translate_and_transcribe_spans_and_widths` (`English (restart)` muted / `English (failed)` danger and updated widths).
  - `crates/rtt-tui/src/state/tests.rs`: `lang_t4_status_bar_renders_all_language_states_and_drops_lang_first_when_narrow` (`Korean (restart)` muted / `Korean (failed)` danger).
  - `crates/rtt-tui/tests/liveui_m1_w3_tests.rs`: `ut6_settings_overview_click_double_click_and_wheel` (targeted `HitTarget::PickerRow(1)` for Live notes `Off` so it does not hit the new `Translate my speech   Off` row above it; updated wheel-step row assertions for 11 rows: `ReplyModel` -> `TranslateMe` -> `NotesExport` -> `NotesReview`).
  - `crates/rtt-tui/tests/notes_ui_tests.rs`: `nt9_settings_notes_section_pickers_and_52x16_scrolling` (`NotesExport` index 8 -> 9).
  - `crates/rtt-tui/tests/review_ui_tests.rs`: `rt7_settings_review_row_values_menu_and_toggle_keyboard` (`NotesReview` index 9 -> 10).
- **Updated golden capture (approved by coordinator)**:
  - `reports/W3-review-captures.md`: regenerated via `RTT_UPDATE_CAPTURES=1` so `review_ui_tests::rt7_captures_80x24_and_52x16_match_report` reflects the new `Translate my speech   Off` row in Settings Overview sections 4 & 5.
- **Added tests (`crates/rtt-tui/tests/langfix_ui_tests.rs`, `LF-T7..LF-T10`)**:
  - `LF-T7`: `lf_t7_f10_panel_status_display_non_set_enter_reapply_and_sync`
  - `LF-T8`: `lf_t8_settings_overview_status_display_and_non_set_dropdown_reapply`
  - `LF-T9`: `lf_t9_status_bar_needs_restart_and_failed_labels_and_styles`
  - `LF-T10`: `lf_t10_translate_me_settings_row_controls_and_backend_roundtrip`

## Verification (`scripts\check.ps1`)

Command: `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1` (exit 0)

- `cargo fmt --check`: passed
- `cargo clippy --workspace --all-targets -- -D warnings`: passed (0 warnings)
- `cargo test --workspace`: passed (`1055 passed; 0 failed; 17 ignored` across 107 suites)
- `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.11.1`
- `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 173 files`
- `node scripts/check-deps.mjs`: `[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)`
- `Cargo.lock`: 0 changes

## Unverified Items

- Live interactive terminal rendering and real `LiveCaptions.exe` / `%LOCALAPPDATA%\RTT\tui.json` end-to-end session runs: **unverified** (excluded from W2 scope by safety rule 4.2; all UI rendering and interactions verified via `ratatui::TestBackend` and unit/integration tests).

## Build Output Path

- `C:\Users\user\source\RTT\.worktrees\w2\target`
