# W3 SBDRAG M1 Report — Scrollbar Dragging (Sessions · Player · Settings)

- Branch: `rtt/w3-sbdrag` (branched from `main` C0 `ec4f7e6`, merged `main` `2f82330` with W2 Live M1 cleanly at `153aa28`)
- Implementation commit: `d5e7f99`
- Worktree: `C:\Users\user\source\RTT\.worktrees\w4`
- Build output path: `C:\Users\user\source\RTT\.worktrees\w4\target\`
- Scope: `docs/sbdrag-plan.md` sections 2 & 5 (W3 screens & tests), `docs/tasks/W3-sbdrag.md`.
- Ownership & regression check:
  - Zero edits to `screens/live/`, `hit.rs`, `chrome/`, `state/mod.rs`, `rtt-session/`, version files, or any existing test/capture file (0-byte diff on all existing captures).
  - Zero per-frame allocations added; longest product function in modified files is 137 lines (≤ 150); zero new `#[allow(clippy::too_many_arguments)]`.

---

## 1. Changed Files and Functions

### Sessions (`ScrollTarget::Sessions`)
- `crates/rtt-tui/src/screens/sessions/mod.rs`
  - Added `scrollbar_rect: Rect` and `scrollbar_dragging: bool` to `SessionsScreen`.
  - Added `TuiState::session_scroll_top` and `TuiState::set_sessions_scrollbar_rect`.
- `crates/rtt-tui/src/screens/sessions/render.rs`
  - `render_sessions_content`: resets stale `scrollbar_rect` at start of frame.
  - `render_session_rows`: when `total > list_h`, registers `HitTarget::Scrollbar(ScrollTarget::Sessions)` on `sb_area` and saves `sb_area` (visual rendering unchanged).
- `crates/rtt-tui/src/screens/sessions/mouse.rs`
  - `TuiState::mouse_sessions`: handles `ScrollbarDragStart { target: ScrollTarget::Sessions, y }`, `ScrollbarDragMove { y }`, `ScrollbarDragEnd`, and `Wheel` over `HitTarget::Scrollbar(ScrollTarget::Sessions)` (SB-6).
  - `TuiState::drag_sessions_scrollbar`: maps pointer `y` via `chrome::scrollbar_scroll_top`, updates `scroll_top`, and keeps `selected` inside the visible viewport via `select_session_row`.

### Player (`ScrollTarget::Player`)
- `crates/rtt-tui/src/screens/player/mod.rs`
  - Added `total_lines`, `viewport_height`, `scrollbar_rect`, `top_visible_item`, `scroll_pinned`, and `scrollbar_dragging` to `PlayerScreen` (reset cleanly on close / fresh open / empty transcript).
  - Added `TuiState::player_scroll_top` and `TuiState::set_player_scrollbar_metrics`.
  - `TuiState::sync_player_scroll`: records `total_lines`/`viewport_height` and respects `scroll_pinned` so dragged `scroll_top` does not snap back to `focus_range`.
- `crates/rtt-tui/src/screens/player/keys.rs`
  - `perform` (`ScrollUp`, `ScrollDown`, `End`) & `TuiState::select_player_line`: clears `scroll_pinned` and resumes selection smoothly from `top_visible_item` when stepping with keys/wheel after a scrollbar drag.
- `crates/rtt-tui/src/screens/player/render.rs`
  - `render_player_content` & `draw_player_transcript_lines`: when `total_lines > list_h`, registers `HitTarget::Scrollbar(ScrollTarget::Player)` on `sb_area` and stores `(sb_area, top_visible_item)` (visual rendering unchanged).
- `crates/rtt-tui/src/screens/player/mouse.rs`
  - `TuiState::mouse_player`: handles `ScrollbarDragStart { target: ScrollTarget::Player, y }`, `ScrollbarDragMove { y }`, `ScrollbarDragEnd`, and `Wheel` over `HitTarget::Scrollbar(ScrollTarget::Player)` (SB-6).
  - `TuiState::drag_player_scrollbar`: disengages `follow`, pins scroll, and sets `scroll_top` via `chrome::scrollbar_scroll_top`.

### Settings Popup Overview (`ScrollTarget::SettingsPopup`) & Lists (`ScrollTarget::SettingsList`)
- `crates/rtt-tui/src/screens/settings/mod.rs`
  - Added `Copy` `ScrollbarMetrics { rect, total, viewport_h }` and `overview_scroll_pinned`, `overview_scrollbar`, `list_scrollbar`, `active_scrollbar_drag` to `SettingsTabState`.
- `crates/rtt-tui/src/screens/settings/keys.rs`
  - `step_overview_row`: clears `overview_scroll_pinned` on keyboard/wheel navigation.
- `crates/rtt-tui/src/screens/settings/render.rs`
  - `render_settings_popup` & `render_settings_tab_content`: resets `overview_scrollbar` / `list_scrollbar` each frame.
  - `render_overview_viewport`: respects `overview_scroll_pinned`; registers `HitTarget::Scrollbar(ScrollTarget::SettingsPopup)` and records `overview_scrollbar` when `is_overview && total > viewport_h`.
  - `render_full_popup_subview` & `render_active_dropdown` + `record_dropdown_scrollbar`: records `list_scrollbar` for full-popup `ModelPicker` and all dropdown pickers (`Dropdown`, `ModelPicker`, `DestinationPicker`, `ReviewDbPicker`).
- `crates/rtt-tui/src/screens/settings/dropdown.rs`
  - Added `scrollbar_rect: Rect` to `DropdownPlacement`; `render_dropdown` populates it and `render_dropdown_items` registers `HitTarget::Scrollbar(ScrollTarget::SettingsList)` (pushed after `SettingsDropdownFrame` so dragging never triggers backdrop dismissal).
  - Added `scroll_pinned`, `is_scroll_pinned`, and `scroll_to_top` on `SettingsDropdownState` (keeps `selected` on an enabled row inside the visible window).
- `crates/rtt-tui/src/screens/settings/model_picker.rs`
  - Added `scrollbar_rect`, `pub fn scroll_top`, and `scroll_to_top` (no-op while `is_busy()`); `render_model_picker_rows` registers `HitTarget::Scrollbar(ScrollTarget::SettingsList)` and saves `scrollbar_rect`.
- `crates/rtt-tui/src/screens/settings/destination_picker.rs`
  - Added `pub fn scroll_top` and `scroll_to_top`; `render_destination_picker` registers `HitTarget::Scrollbar(ScrollTarget::SettingsList)`.
- `crates/rtt-tui/src/screens/settings/review_db_picker.rs`
  - Added `scroll_pinned`, `is_scroll_pinned`, `pub fn scroll_top`, and `scroll_to_top` (keeps `selected` on a valid database inside the visible window without ever selecting invalid rows); `render_review_db_picker` registers `HitTarget::Scrollbar(ScrollTarget::SettingsList)`.
- `crates/rtt-tui/src/screens/settings/mouse.rs`
  - `TuiState::mouse_settings` & `TuiState::drag_settings_scrollbar`: handles `ScrollbarDragStart` / `ScrollbarDragMove` / `ScrollbarDragEnd` for `SettingsPopup` and `SettingsList`, wheel over both scrollbar targets (SB-6), and clears `overview_scroll_pinned` on row click without closing dropdown or popup (SB-7).

---

## 2. New Tests (`crates/rtt-tui/tests/sbdrag_other_tests.rs`)

1. `sbdrag_sessions_press_drag_outside_release_wheel_and_row_clicks` — verifies SB-2 press jump, wheel suppression during drag, outside-column drag to bottom/top/3/4, release persistence, SB-6 wheel over scrollbar, and unchanged row clicks.
2. `sbdrag_player_press_drag_outside_release_wheel_and_click` — verifies follow disengagement on press, exact wrapped-line SB-2 midpoint drag outside pane, release persistence across re-renders, SB-6 wheel over scrollbar, `End` re-follow, and unchanged single/double click (`SeekToLine`).
3. `sbdrag_settings_popup_overview_drag_keeps_popup_open_and_preserves_clicks` — verifies 52×16 Settings popup overview scrollbar press, drag outside popup, release outside popup (popup stays open & reveals `Review` row), SB-6 wheel over overview scrollbar, and outside-click backdrop close.
4. `sbdrag_settings_dropdown_and_model_list_never_close_and_follow_pointer` — verifies `Translate to` dropdown (16 languages) and `Translation model` dropdown (16 models): press/drag/release outside both dropdown and popup never closes either, `scroll_top` & `selected` follow SB-2 & SB-7, SB-6 wheel works, and backdrop click closes only dropdown.
5. `sbdrag_destination_review_db_and_full_popup_model_pickers` — verifies `DestinationPicker` dropdown (15 rows including `Off`), `ReviewDbPicker` dropdown (mixed valid/invalid DBs, never selects invalid rows), and full-popup post-key `ModelPicker` (24 models).

---

## 3. Settings Dropdown Capture After Scrollbar Drag (80x24)

Generated via `$env:RTT_PRINT_SBDRAG_CAPTURE='1'; cargo test -p rtt-tui --test sbdrag_other_tests -- --nocapture` (`ratatui::TestBackend`, synthetic data, zero windows/audio/network):

```text
╭ Live · Sessions ────────────────────────────────────────────────── Settings ─╮
│                                                                              │
│ ╭ Settings ────────────────────────────────────────────────────────────────╮ │
│ │ API                                                                      │ │
│ │   Provider            OpenAI                                             │ │
│ │   Key                 …f2a9   Credential Manager                         │ │
│ │   Translation model   gpt-5.4-mini                                       │ │
│ │   Reply model         gpt-5.4-mini                                       │ │
│ │                                                                          │ │
│ │ Language                                                                 │ │
│─│   Caption language    English (US)                                       │─│
│ │   Translate to        Korean                                             │ │
│ │                       ╭───────────────────────╮                          │ │
│ │ Notes                 │ French                │                          │ │
│ │   Live notes          │ German                │                          │ │
│ │   Notes model         │ Spanish              ││                          │ │
│─│   Export to           │ Portuguese           ││                          │─│
│ │   Review              │ Italian              ││                          │ │
│ │                       │ Danish                │                          │ │
│ │ rtt <version> · C:\Use╰───────────────────────╯                          │ │
│ ╰─────────────────────────────────────── ↑↓ Select   Enter OK   Esc Close ─╯ │
│ i  Type what you want to say in Korean, Enter to translate                   │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.00
```

---

## 4. Verification (`scripts/check.ps1` after merging `main` `2f82330`)

All 6 workspace gates passed:
- `cargo fmt --check` — PASS
- `cargo clippy --workspace --all-targets -- -D warnings` — PASS (0 warnings)
- `cargo test --workspace` — PASS (**775 passed, 0 failed, 17 ignored** — includes all W2 `sbdrag_live_tests` and all 5 W3 `sbdrag_other_tests`, plus `rt7_captures_80x24_and_52x16_match_report` with 0 diff)
- `node scripts/sync-version.mjs --check` — PASS (`0.11.0`)
- `node scripts/check-hangul.mjs` — PASS (`no Hangul in 159 files`)
- `node scripts/check-deps.mjs` — PASS
