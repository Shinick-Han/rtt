# W3 Setpop M1 Report — Settings Popup & Shared Dropdown

- Branch: `rtt/w3-setpop` (branched from `main` at `f10f901`)
- Implementation commit: `56848b6`
- Worktree: `C:\Users\user\source\RTT\.worktrees\w4`
- Build output path: `C:\Users\user\source\RTT\.worktrees\w4\target\`
- Scope: `docs/setpop-plan.md` sections 3.1–3.3, README updates, section 5/6 tests, and regenerated `reports/W3-review-captures.md`.
- Ownership check: Zero modifications to `screens/live/`, `layout.rs`, `rtt-session/`, or version files (`Cargo.toml`, `package.json`, `npm/`). Settings save/validation/apply backend logic is untouched.

---

## 1. Changed Files and Functions

### Shared Dropdown Module (new)
- `crates/rtt-tui/src/screens/settings/dropdown.rs`
  - `DROPDOWN_MAX_VISIBLE_ROWS` (`10`), `DropdownItem`, `DropdownHeader`, `DropdownView`, `DropdownPlacement`
  - `compute_dropdown_rect`: places dropdown below `anchor_row_y` first, flips above when below has less room (≥ 3 lines preference), caps visible rows at 10, clamps width/position inside bounds, reserves scrollbar column only when `total_items > max_visible_rows`.
  - `clear_box_area`: resets cells in the popup/dropdown box and clears the leading half of any wide CJK/Hangul glyph straddling `rect.x - 1`.
  - `draw_rounded_box`, `render_dropdown`, `render_dropdown_items`, `render_loading_dropdown` (1-line spinner box in dropdown position; zero per-frame item list allocations).
  - `SettingsDropdownKind` (`Provider`, `CaptionLocale`, `TargetLang`, `LiveNotes`), `SettingsDropdownAction`, `SettingsDropdownState` (`new_provider`, `new_caption_locale`, `new_target_lang`, `new_live_notes`, `move_up`, `move_down`, `page_up`, `page_down`, `select_index`, `confirm`, `sync_scroll`, `items`, `view`).

### Settings Popup, Keys, Mouse & Sub-views
- `crates/rtt-tui/src/screens/settings/render.rs`
  - `compute_settings_popup_rect`: full screen when `width < 40 || height < 10`; otherwise centered with `width = min(78, W - 4)` and `height = min(content + 2, H - 4)`.
  - `render_settings_popup`: clears occluded background `HitMap` entries, pushes full-area `HitTarget::SettingsBackdrop`, draws rounded popup frame with ` Settings ` title and bottom-border hints, renders full-popup sub-views (`KeyInput`, post-key `ModelPicker`) or Overview + active dropdown / 1-line loading box (`render_active_dropdown`, `render_popup_bottom_hints`, `render_overview_body`, `render_overview_viewport`).
- `crates/rtt-tui/src/screens/settings/mod.rs`
  - Replaced `SettingsSubView::LangEdit` with `SettingsSubView::Dropdown(SettingsDropdownState)`; added `SettingsTabState::is_text_input()` and `is_dropdown_open()`; updated `handle_paste` to gate on `self.settings_open`.
- `crates/rtt-tui/src/screens/settings/keys.rs`
  - Replaced `SettingsLangEdit` bindings/hints with `SettingsDropdown`; `SettingsOverview` hints use `Esc Close` (dropping `Tab Next tab`); `Overview` `Esc` closes the popup (`close_settings()`); `Provider` / `CaptionLocale` / `TargetLang` / `NotesEnabled` open `SettingsDropdownState`; `CaptionLocale` / `TargetLang` retain direct `←`/`→` cycling on the Overview row; `Key` opens `KeyInputState::new()`.
- `crates/rtt-tui/src/screens/settings/mouse.rs`
  - Checks `self.is_settings_open()`; handles `SettingsBackdrop` (close popup), `SettingsDropdownBackdrop` (close dropdown only), `SettingsPopup` / `SettingsDropdownFrame` (click no-op, wheel scrolls), `SettingsRow` (click unselected selects, click selected or double-click opens), `PickerRow` (single click on enabled item selects & confirms immediately; disabled/busy items ignore click; wheel scrolls).
- `crates/rtt-tui/src/screens/settings/key_input.rs`
  - Added `KeyInputState::with_provider(provider: Provider)` to preserve provider pre-selection from the Provider dropdown.
- `crates/rtt-tui/src/screens/settings/{model_picker,destination_picker,review_menu,review_db_picker}.rs`
  - Added cached `dropdown_items` / `dropdown_footer` (rebuilt only on mutation, zero per-frame allocation) and `dropdown_view()` accessors; added `PgUp`/`PgDn` support in `review_menu.rs`; removed unused `render_inline_model_subview` in `model_picker.rs`.

### Tabs, Keymap, HitMap, State & Chrome
- `crates/rtt-tui/src/state/mod.rs`
  - Removed `ActiveTab::Settings`; added `settings_open: bool`, `is_settings_open()`, `open_settings()`, `close_settings()`, `toggle_settings()`, `background_key_context()`.
  - Updated `visible_tabs()` (`Live · Sessions`, plus `Playback` only when open), `wants_mouse_capture()`, `modal_allows_target()`, `handle_mouse()`, `active_key_context()`, `perform_global()`, `handle_key()`.
  - Preserved `Ctrl+C` rule (`keep-plan` 3.5): quits only in text-input contexts (`SettingsKeyInput`, `LiveSay`, `SessionsRename`); `q` still quits from Settings Overview/Dropdown, never while typing text.
- `crates/rtt-tui/src/chrome/{tabs,hints,mod}.rs`
  - `tabs.rs`: draws right-aligned muted `Settings` trigger on the top border (`HitTarget::SettingsButton`), omitted automatically when narrow; `mod.rs`: removed `ActiveTab::Settings` from `render_framed`, overlays `render_settings_popup` after both `render_framed` and `render_frameless_live` when `is_settings_open()`, suppresses background Say cursor while popup is open, renders outer frame bottom hints from `background_key_context()`.
- `crates/rtt-tui/src/keymap.rs` & `crates/rtt-tui/src/key_config.rs`
  - Added `GlobalBinding::Settings` / `Action::ToggleSettings` / 12th `RebindableAction::Settings` (`"settings"`, default `"F1"`, `"Settings"`, global).
  - Replaced `KeyContext::SettingsLangEdit` with `KeyContext::SettingsDropdown`; removed the legacy `SettingsOverview` `Tab`/`Shift+Tab` special-case override.
- `crates/rtt-tui/src/hit.rs`
  - Added `HitTarget::{SettingsButton, SettingsPopup, SettingsBackdrop, SettingsDropdownFrame, SettingsDropdownBackdrop}`.
- `crates/rtt-tui/src/test_support.rs`
  - Updated `normalize_capture_version_for` to preserve exact box width and right/nested dropdown border alignment (`│`, `╭`, `╰`) when normalizing `rtt <version>` inside narrow centered popups.
- `README.md` & `crates/rtt-tui/README.md`
  - Documented `F1` / top-border `Settings` popup, 12 rebindable actions (`settings`), two-tab bar (`Live`, `Sessions`), dropdowns, and outside-click dismissal without touching Layout or version files.

### Function Size & Clippy Compliance
- Longest product function in modified/added files: `handle_key` (138 lines) — all functions are ≤ 150 lines.
- Zero new `#[allow(clippy::too_many_arguments)]` attributes added.

---

## 2. Provider Enter Flow (Before vs After)

- **Before (`ActiveTab::Settings`)**:
  - Pressing `Enter` on either `SettingsRow::Provider` or `SettingsRow::Key` directly opened `SettingsSubView::KeyInput(KeyInputState::new())`.
  - Inside `KeyInput`, `←`/`→` switched providers, pasting/typing an API key and pressing `Enter` emitted `SettingsCommand::SubmitKey { key, provider, base_url }` -> `SettingsUpdate::Models { pending, chat, speech }` -> `ModelPickerState::new(ModelPurpose::Translate, pending, ...)` -> `Choose(Translate)` -> `Probed` -> (`Choose(Reply)` -> `Probed` when `pending`) -> `Apply` -> `Applied` -> `Overview`.
- **After (`setpop` M1)**:
  - Pressing `Enter` on `SettingsRow::Provider` opens `SettingsSubView::Dropdown(SettingsDropdownState::new_provider(current))` listing all 7 `ALL_PROVIDERS` entries (`OpenAI`, `Google Gemini`, `Anthropic`, `OpenRouter`, `Groq`, `NVIDIA`, `OpenAI-compatible`).
  - Confirming a provider (`Enter` or single click on `PickerRow`) transitions to `SettingsSubView::KeyInput(KeyInputState::with_provider(provider))` with that provider pre-selected (leaving `←`/`→` inside `KeyInput` functional as before).
  - From that point on, the entire downstream flow (`SubmitKey -> Models -> ModelPicker(Translate/Reply) -> Apply -> Applied -> Overview`) is completely unchanged.
  - Pressing `Enter` on `SettingsRow::Key` still opens `KeyInputState::new()` directly inside the popup.

---

## 3. Migrated Existing Tests and New Tests

### Migrated Existing Tests
- `crates/rtt-tui/src/state/tests.rs`: removed `ActiveTab::Settings` from tab cycling, keymap invariant fixtures, and `Ctrl+C` matrix; added `SettingsDropdown` context coverage and `F1`/`SettingsButton` assertions.
- `crates/rtt-tui/src/screens/settings/tests.rs`: migrated sub-view render/hint/hit tests to `open_settings()` popup + dropdown rendering (replacing `SettingsLangEdit` test with `SettingsDropdown`).
- `crates/rtt-tui/tests/en_ui_tests.rs`: updated Settings screen capture & no-Hangul checks to open Settings popup via `open_settings()`.
- `crates/rtt-tui/tests/keep_selection_tests.rs`: updated Settings paste check to open Settings popup.
- `crates/rtt-tui/tests/keep_ui_tests.rs`: updated `RebindableAction::COUNT` (12) and `settings` rebindable action check.
- `crates/rtt-tui/tests/key_rebinding_tests.rs`: added `settings` (`F1`) to CLI `--keys` report assertions.
- `crates/rtt-tui/tests/liveui_m0_tests.rs`: updated tab click test (Live/Sessions/SettingsButton/SettingsBackdrop) and hint-bar-vs-key matrix for Settings popup contexts.
- `crates/rtt-tui/tests/liveui_m1_w3_tests.rs`: migrated Settings overview, language dropdown, model dropdown, destination dropdown, and key-input mouse tests to popup/dropdown single-click confirm and backdrop dismissal.
- `crates/rtt-tui/tests/notes_ui_tests.rs`: updated tab order (`Live` / `Sessions`), F8 behavior, and Settings Notes section dropdown tests.
- `crates/rtt-tui/tests/onboard_ui_tests.rs`: migrated `t4` and `t7` to `open_settings()`, Provider dropdown -> KeyInput flow, and popup `Esc` / `Ctrl+C` rules.
- `crates/rtt-tui/tests/review_ui_tests.rs`: migrated Review menu & Notion DB picker tests to popup/dropdown + updated `inner_collapsed_text` for nested popup/dropdown borders; regenerated `reports/W3-review-captures.md`.
- `crates/rtt-tui/tests/say_ui_tests.rs`: updated Settings popup interaction checks and 12-action key count.

### New Tests (`crates/rtt-tui/tests/setpop_ui_tests.rs`)
1. `setpop_tab_cycle_omits_settings_with_and_without_player` — `Tab`/`Shift+Tab` cycle `Live <-> Sessions` (and `Playback` when open) without Settings; top border shows right-aligned `Settings` when space permits and omits it when narrow (40 cols with Playback).
2. `setpop_open_close_rebind_conflicts_and_key_isolation` — open/close from Live, Sessions, and Playback via `F1`, top-border click, `Esc`, outside click, and `F1` toggle; rebinding `"settings"` to `"F11"` updates hints/key handling and rejects conflicts; popup isolates background keys (`Tab`, `n`, `i`, `Enter`) while preserving `q` quit and `Ctrl+C` text-input-only rule.
3. `setpop_live_updates_render_behind_popup_and_tiny_screen_uses_full_area` — Live caption updates continue rendering behind the open popup; tiny screens (`39x9`, `50x9`, `39x20`) render Settings full-screen without panic or overflow.
4. `setpop_dropdown_placement_scrolling_disabled_items_and_dismissal` — below-first then above placement, 10-row visible cap + scrollbar, `PgUp`/`PgDn`/wheel scrolling, disabled item skip and click no-op (Notion invalid DBs, Destination problems), `Esc` / outside click closing only dropdown (not popup), and 1-line loading spinner box.
5. `setpop_all_rows_emit_expected_commands_and_provider_preserves_key_flow` — every Settings row emits identical `SettingsCommand` / `SessionCommand` as before; Provider dropdown -> `KeyInputState::with_provider` preserves full `SubmitKey -> Models -> ModelPicker -> Apply` flow; `Caption language` / `Translate to` keep Overview `←`/`→` cycling; `Key` stays non-dropdown `KeyInput`.
6. `setpop_captures_80x24_52x16_120x30_render_cleanly` — validates width/height/border integrity of Overview, Language dropdown, Model dropdown, and Key input across 80×24, 52×16, and 120×30.

---

## 4. Top-Border Before / After Comparison

Verified via `git diff reports/W3-review-captures.md`: Live screen sections 1 and 2 (both 80×24 and 52×16) changed **only** on line 1 (top border), with zero body/footer changes:

- **80×24 Before**: `╭ Live · Sessions · Settings ──────────────────────────────────────────────────╮`
- **80×24 After**:  `╭ Live · Sessions ────────────────────────────────────────────────── Settings ─╮`
- **52×16 Before**: `╭ Live · Sessions · Settings ──────────────────────╮`
- **52×16 After**:  `╭ Live · Sessions ────────────────────── Settings ─╮`

---

## 5. Screen Captures (`ratatui::TestBackend`, Synthetic Data)

Generated via `$env:RTT_PRINT_SETPOP_CAPTURES='1'; cargo test -p rtt-tui --test setpop_ui_tests setpop_captures_80x24_52x16_120x30_render_cleanly -- --nocapture` (zero windows, zero audio, zero network calls).

### Overview (80x24)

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
│ │                                                                          │ │
│ │ Notes                                                                    │ │
│ │   Live notes          On                                                 │ │
│ │   Notes model         Same as translation                                │ │
│─│   Export to           Off                                                │─│
│ │   Review              On · local only                                    │ │
│ │                                                                          │ │
│ │ rtt <version> · C:\Users\demo\Tools\rtt\rtt.exe                          │ │
│ ╰──────────────────── ↑↓ Move · Enter Change · Del Delete key · Esc Close ─╯ │
│ i  Type what you want to say in Korean, Enter to translate                   │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.00
```

### Language Dropdown (80x24)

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
│ │ Notes                 │ English              ││                          │ │
│ │   Live notes          │ Korean               ││                          │ │
│ │   Notes model         │ Japanese             ││                          │ │
│─│   Export to           │ Chinese (Simplified)  │                          │─│
│ │   Review              │ Chinese (Traditional) │                          │ │
│ │                       │ French                │                          │ │
│ │ rtt <version> · C:\Use╰───────────────────────╯                          │ │
│ ╰─────────────────────────────────────── ↑↓ Select   Enter OK   Esc Close ─╯ │
│ i  Type what you want to say in Korean, Enter to translate                   │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.00
```

### Model Dropdown (80x24)

```text
╭ Live · Sessions ────────────────────────────────────────────────── Settings ─╮
│                                                                              │
│ ╭ Settings ────────────────────────────────────────────────────────────────╮ │
│ │ API                                                                      │ │
│ │   Provider            OpenAI                                             │ │
│ │   Key                 …f2a9   Credential Manager                         │ │
│ │   Translation model   gpt-5.4-mini                                       │ │
│ │   Reply model         ╭─────────────────────────────────────────╮        │ │
│ │                       │ Translation model  _     Type to filter │        │ │
│ │ Language              │ gpt-5.01-mini   Default   $0.25 / $1.00││        │ │
│─│   Caption language    │ gpt-5.02-mini   $0.25 / $1.00          ││        │─│
│ │   Translate to        │ gpt-5.03-mini   $0.25 / $1.00          ││        │ │
│ │                       │ gpt-5.04-mini   $0.25 / $1.00          ││        │ │
│ │ Notes                 │ gpt-5.05-mini   $0.25 / $1.00          ││        │ │
│ │   Live notes          │ gpt-5.06-mini   $0.25 / $1.00          ││        │ │
│ │   Notes model         │ gpt-5.07-mini   $0.25 / $1.00           │        │ │
│─│   Export to           │ gpt-5.08-mini   $0.25 / $1.00           │        │─│
│ │   Review              │ gpt-5.09-mini   $0.25 / $1.00           │        │ │
│ │                       │ 14 chat models                          │        │ │
│ │ rtt <version> · C:\Use╰─────────────────────────────────────────╯        │ │
│ ╰────────────────────────── ↑↓ Select   Enter Test and select   Esc Close ─╯ │
│ i  Type what you want to say in Korean, Enter to translate                   │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.00
```

### Key Input (80x24)

```text
╭ Live · Sessions ────────────────────────────────────────────────── Settings ─╮
│                                                                              │
│ ╭ Settings ────────────────────────────────────────────────────────────────╮ │
│ │ Change API key                                                           │ │
│ │                                                                          │ │
│ │ OpenAI · Google Gemini · Anthropic · OpenRouter · Groq · NVIDIA          │ │
│ │                                                                          │ │
│ │ Key  ●●●●●●●●●●●●…f2a9   OpenAI key detected                             │ │
│ │                                                                          │ │
│ │                                                                          │ │
│─│                                                                          │─│
│ │                                                                          │ │
│ │                                                                          │ │
│ │                                                                          │ │
│ │                                                                          │ │
│ │                                                                          │ │
│─│                                                                          │─│
│ │                                                                          │ │
│ │                                                                          │ │
│ │ Enter OK   ←→ Provider   Esc Cancel                                      │ │
│ ╰──────────────────────────────────────────────────────────────────────────╯ │
│ i  Type what you want to say in Korean, Enter to translate                   │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.00
```

### Overview (52x16)

```text
╭ Live · Sessions ────────────────────── Settings ─╮
│                                                  │
│ ╭ Settings ────────────────────────────────────╮ │
│ │ API                                         ││ │
│ │   Provider            OpenAI                ││ │
│ │   Key                 …f2a9   Credential Man││ │
│ │   Translation model   gpt-5.4-mini          ││ │
│ │   Reply model         gpt-5.4-mini          ││ │
│ │                                              │ │
│ │ Language                                     │ │
│─│   Caption language    English (US)           │─│
│ │   Translate to        Korean                 │ │
│ │ rtt <version> · C:\Users\demo…ls\rtt\rtt.exe │ │
│ ╰───────── ↑↓ Move · Enter Change · Esc Close ─╯ │
╰ Enter Reply · F2 Record · F9 Mic · Tab Next tab ─╯
             Translate English→Korean · Today $0.00
```

### Language Dropdown (52x16)

```text
╭ Live · Sessions ────────────────────── Settings ─╮
│                                                  │
│ ╭ Settings ────────────────────────────────────╮ │
│ │ API                 ╭───────────────────────╮│ │
│ │   Provider          │ English              │││ │
│ │   Key               │ Korean               │││ │
│ │   Translation model │ Japanese             │││ │
│ │   Reply model       │ Chinese (Simplified)  ││ │
│ │                     │ Chinese (Traditional) ││ │
│ │ Language            │ French                ││ │
│─│   Caption language  ╰───────────────────────╯│─│
│ │   Translate to        Korean                 │ │
│ │ rtt <version> · C:\Users\demo…ls\rtt\rtt.exe │ │
│ ╰─────────── ↑↓ Select   Enter OK   Esc Close ─╯ │
╰ Enter Reply · F2 Record · F9 Mic · Tab Next tab ─╯
             Translate English→Korean · Today $0.00
```

### Model Dropdown (52x16)

```text
╭ Live · Sessions ────────────────────── Settings ─╮
│                                                  │
│ ╭ Settings ────────────────────────────────────╮ │
│ │ API                                         ││ │
│ │   Provider            OpenAI                ││ │
│ │   Key                 …f2a9   Credential Man││ │
│ │   Translation model   gpt-5.4-mini          ││ │
│ │   ╭─────────────────────────────────────────╮│ │
│ │   │ Translation model  _     Type to filter ││ │
│ │ La│ gpt-5.01-mini   Default   $0.25 / $1.00│││ │
│─│   │ gpt-5.02-mini   $0.25 / $1.00           ││─│
│ │   │ gpt-5.03-mini   $0.25 / $1.00           ││ │
│ │ rt╰─────────────────────────────────────────╯│ │
│ ╰────────── Enter Test and select · Esc Close ─╯ │
╰ Enter Reply · F2 Record · F9 Mic · Tab Next tab ─╯
             Translate English→Korean · Today $0.00
```

### Key Input (52x16)

```text
╭ Live · Sessions ────────────────────── Settings ─╮
│                                                  │
│ ╭ Settings ────────────────────────────────────╮ │
│ │ Change API key                               │ │
│ │                                              │ │
│ │ OpenAI · Google Gemini · Anthropic ·         │ │
│ │ OpenRouter · Groq · NVIDIA                   │ │
│ │                                              │ │
│ │ Key  ●●●●●●●●●●●●…f2a9   OpenAI key detected │ │
│ │                                              │ │
│─│                                              │─│
│ │                                              │ │
│ │ Enter OK   ←→ Provider   Esc Cancel          │ │
│ ╰──────────────────────────────────────────────╯ │
╰ Enter Reply · F2 Record · F9 Mic · Tab Next tab ─╯
             Translate English→Korean · Today $0.00
```

### Overview (120x30)

```text
╭ Live · Sessions ────────────────────────────────────────────────────────────────────────────────────────── Settings ─╮
│                                                                      │ Notes                                         │
│                                                                      │                                               │
│                                                                      │ Key points appear here a few minutes into a   │
│                                                                      │ conversation.                                 │
│                    ╭ Settings ──────────────────────────────────────────────────────────────────╮                    │
│                    │ API                                                                        │                    │
│                    │   Provider            OpenAI                                               │                    │
│                    │   Key                 …f2a9   Credential Manager                           │                    │
│                    │   Translation model   gpt-5.4-mini                                         │                    │
│                    │   Reply model         gpt-5.4-mini                                         │                    │
│                    │                                                                            │                    │
│                    │ Language                                                                   │                    │
│                    │   Caption language    English (US)                                         │                    │
│                    │   Translate to        Korean                                               │                    │
│                    │                                                                            │                    │
│                    │ Notes                                                                      │                    │
│                    │   Live notes          On                                                   │                    │
│                    │   Notes model         Same as translation                                  │                    │
│ Initial translated │   Export to           Off                                                  │                    │
│ Initial live captio│   Review              On · local only                                      │                    │
│─ Say · Korean → Eng│                                                                            │────────────────────│
│                    │ rtt <version> · C:\Users\demo\Tools\rtt\rtt.exe                            │                    │
│                    ╰────────────────────── ↑↓ Move · Enter Change · Del Delete key · Esc Close ─╯                    │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ i  Type what you want to say in Korean, Enter to translate                                                           │
╰─────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes ─╯
                                                                                 Translate English→Korean · Today $0.00
```

### Language Dropdown (120x30)

```text
╭ Live · Sessions ────────────────────────────────────────────────────────────────────────────────────────── Settings ─╮
│                                                                      │ Notes                                         │
│                                                                      │                                               │
│                                                                      │ Key points appear here a few minutes into a   │
│                                                                      │ conversation.                                 │
│                    ╭ Settings ──────────────────────────────────────────────────────────────────╮                    │
│                    │ API                                                                        │                    │
│                    │   Provider            OpenAI                                               │                    │
│                    │   Key                 …f2a9   Credential Manager                           │                    │
│                    │   Translation model   gpt-5.4-mini                                         │                    │
│                    │   Reply model         gpt-5.4-mini                                         │                    │
│                    │                                                                            │                    │
│                    │ Language                                                                   │                    │
│                    │   Caption language    English (US)                                         │                    │
│                    │   Translate to        Korean                                               │                    │
│                    │                       ╭───────────────────────╮                            │                    │
│                    │ Notes                 │ English              ││                            │                    │
│                    │   Live notes          │ Korean               ││                            │                    │
│                    │   Notes model         │ Japanese             ││                            │                    │
│ Initial translated │   Export to           │ Chinese (Simplified)  │                            │                    │
│ Initial live captio│   Review              │ Chinese (Traditional) │                            │                    │
│─ Say · Korean → Eng│                       │ French                │                            │────────────────────│
│                    │ rtt <version> · C:\Use╰───────────────────────╯                            │                    │
│                    ╰───────────────────────────────────────── ↑↓ Select   Enter OK   Esc Close ─╯                    │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ i  Type what you want to say in Korean, Enter to translate                                                           │
╰─────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes ─╯
                                                                                 Translate English→Korean · Today $0.00
```

### Model Dropdown (120x30)

```text
╭ Live · Sessions ────────────────────────────────────────────────────────────────────────────────────────── Settings ─╮
│                                                                      │ Notes                                         │
│                                                                      │                                               │
│                                                                      │ Key points appear here a few minutes into a   │
│                                                                      │ conversation.                                 │
│                    ╭ Settings ──────────────────────────────────────────────────────────────────╮                    │
│                    │ API                                                                        │                    │
│                    │   Provider            OpenAI                                               │                    │
│                    │   Key                 …f2a9   Credential Manager                           │                    │
│                    │   Translation model   gpt-5.4-mini                                         │                    │
│                    │   Reply model         ╭─────────────────────────────────────────╮          │                    │
│                    │                       │ Translation model  _     Type to filter │          │                    │
│                    │ Language              │ gpt-5.01-mini   Default   $0.25 / $1.00││          │                    │
│                    │   Caption language    │ gpt-5.02-mini   $0.25 / $1.00          ││          │                    │
│                    │   Translate to        │ gpt-5.03-mini   $0.25 / $1.00          ││          │                    │
│                    │                       │ gpt-5.04-mini   $0.25 / $1.00          ││          │                    │
│                    │ Notes                 │ gpt-5.05-mini   $0.25 / $1.00          ││          │                    │
│                    │   Live notes          │ gpt-5.06-mini   $0.25 / $1.00          ││          │                    │
│                    │   Notes model         │ gpt-5.07-mini   $0.25 / $1.00           │          │                    │
│ Initial translated │   Export to           │ gpt-5.08-mini   $0.25 / $1.00           │          │                    │
│ Initial live captio│   Review              │ gpt-5.09-mini   $0.25 / $1.00           │          │                    │
│─ Say · Korean → Eng│                       │ 14 chat models                          │          │────────────────────│
│                    │ rtt <version> · C:\Use╰─────────────────────────────────────────╯          │                    │
│                    ╰──────────────────────────── ↑↓ Select   Enter Test and select   Esc Close ─╯                    │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ i  Type what you want to say in Korean, Enter to translate                                                           │
╰─────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes ─╯
                                                                                 Translate English→Korean · Today $0.00
```

### Key Input (120x30)

```text
╭ Live · Sessions ────────────────────────────────────────────────────────────────────────────────────────── Settings ─╮
│                                                                      │ Notes                                         │
│                                                                      │                                               │
│                                                                      │ Key points appear here a few minutes into a   │
│                                                                      │ conversation.                                 │
│                    ╭ Settings ──────────────────────────────────────────────────────────────────╮                    │
│                    │ Change API key                                                             │                    │
│                    │                                                                            │                    │
│                    │ OpenAI · Google Gemini · Anthropic · OpenRouter · Groq · NVIDIA            │                    │
│                    │                                                                            │                    │
│                    │ Key  ●●●●●●●●●●●●…f2a9   OpenAI key detected                               │                    │
│                    │                                                                            │                    │
│                    │                                                                            │                    │
│                    │                                                                            │                    │
│                    │                                                                            │                    │
│                    │                                                                            │                    │
│                    │                                                                            │                    │
│                    │                                                                            │                    │
│                    │                                                                            │                    │
│ Initial translated │                                                                            │                    │
│ Initial live captio│                                                                            │                    │
│─ Say · Korean → Eng│                                                                            │────────────────────│
│                    │ Enter OK   ←→ Provider   Esc Cancel                                        │                    │
│                    ╰────────────────────────────────────────────────────────────────────────────╯                    │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ i  Type what you want to say in Korean, Enter to translate                                                           │
╰─────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes ─╯
                                                                                 Translate English→Korean · Today $0.00
```

---

## 6. Verification (`scripts/check.ps1`)

All 6 workspace gates passed:
- `cargo fmt --check` — PASS
- `cargo clippy --workspace --all-targets -- -D warnings` — PASS (0 warnings)
- `cargo test --workspace` — PASS (**737 passed, 0 failed, 17 ignored** — ignored tests are pre-existing real-device/live-API opt-in tests)
- `node scripts/sync-version.mjs --check` — PASS (`0.10.0`)
- `node scripts/check-hangul.mjs` — PASS (`no Hangul in 159 files`)
- `node scripts/check-deps.mjs` — PASS
