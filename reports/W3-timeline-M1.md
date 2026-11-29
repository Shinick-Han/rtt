# W3 TIMELINE M1 Report — Range Summary Popup & `range_summary` Key

- Branch: `rtt/w3-timeline` (branched from `main` C0 `30221ab`, merged `main` `4872b09` with W1 timeline engine M1 cleanly at `f34bba4`)
- Implementation commit: `faf6222`
- Worktree: `C:\Users\user\source\RTT\.worktrees\w4`
- Build output path: `C:\Users\user\source\RTT\.worktrees\w4\target\`
- Scope: `docs/timeline-plan.md` section 4 (S-1..S-5), README updates (section 6), and `docs/tasks/W3-timeline.md`.
- Ownership & regression check:
  - Zero edits to `timeline.rs`, `layout.rs`, `screens/live/{mod,render,mouse,notes,say}.rs`, `hit.rs`, `rtt-pipeline/`, `rtt-runtime/`, version files, or any existing capture (0-byte diff on Sessions/Player/Settings captures).
  - Zero per-frame allocations in steady state (Markdown/error lines cached in `RangeSummaryLineCache`); longest product function in modified files is 141 lines (≤ 150); zero new `#[allow(clippy::too_many_arguments)]`.

---

## 1. Changed Files and Functions

### Range Summary Popup (`crates/rtt-tui/src/screens/range_summary.rs`, new)
- `RangeSummaryBinding`, `bindings`, `hint_candidates` for `KeyContext::RangeSummary` (`Ctrl+S Save · c Copy · Esc Close`) and `KeyContext::RangeSummaryFailed` (`Shift+F8 Retry · Esc Close`).
- `RangeSummaryUiState` & `RangeSummaryLineCache` (caches wrapped Markdown headings/bullets matching Live Notes rules, or wrapped danger error text, rebuilding only on text/width/theme change).
- `compute_range_summary_popup_rect`: centered `min(78, W-4) x min(20, H-4)` popup, falling back to full screen when `width < 40 || height < 10`.
- `format_range_summary_header`: formats `Summary · Nov 29 14:02–14:35` (or cross-day `Summary · Nov 28 23:40–Nov 29 00:15`).
- `render_range_summary_popup`, `render_popup_header`, `render_popup_body`, `render_popup_bottom_hints`: clears occluded background hits, renders rounded popup + spinner / Markdown body + scrollbar (`HitTarget::Scrollbar(ScrollTarget::RangeSummary)`) + clickable bottom hints.
- `TuiState::trigger_range_summary` (S-1 priority: `selection_time_range()` -> `timeline_range()` -> reopen last `range_summary` -> notice `Select lines or drag on the timeline first.`; S-5: `Shift+F8` while open closes popup unless `Failed`, which retries the failed range).
- `TuiState::handle_range_summary_key`, `copy_range_summary` (`c` copies full text + `Copied` status feedback), `save_range_summary` (`Ctrl+S` emits `UiCommand::SaveRangeSummary` only when `Done`), `range_summary_scroll_*` (`↑↓ PgUp PgDn Home End`).
- `TuiState::mouse_range_summary` (`ScrollTarget::RangeSummary` scrollbar drag via `chrome::scrollbar_scroll_top` & wheel), `TuiState::handle_range_summary_untargeted_mouse` (outside click closes popup while keeping result; body wheel scrolls; inside click no-op).
- `TuiState::is_range_summary_open`, `range_summary_scroll_top`, `close_range_summary`, `range_summary_needs_spinner`, `set_timeline_range`.

### Keymap, Hints, Modal & Docs Integration
- `crates/rtt-tui/src/screens/mod.rs` & `crates/rtt-tui/src/lib.rs`: registered `range_summary` module and re-exported `compute_range_summary_popup_rect`, `format_range_summary_header`, `RANGE_SUMMARY_EMPTY_NOTICE`.
- `crates/rtt-tui/src/keymap.rs` & `crates/rtt-tui/src/key_config.rs`: added `BindingId::RangeSummary`, `Action::{RangeSummarySave, RangeSummaryCopy, RangeSummaryClose}`, `KeyContext::{RangeSummary, RangeSummaryFailed}`, and pre-built `RuntimeKeymap` override tables so rebinding `save` / `range_summary` updates popup hints and keys with zero per-frame allocations.
- `crates/rtt-tui/src/screens/live/keys.rs`: wired `Action::RangeSummary => state.trigger_range_summary()`.
- `crates/rtt-tui/src/chrome/hints.rs` & `crates/rtt-tui/src/chrome/mod.rs`: added `has_translation_selection` to `BorderHintState` and `select_selection_range_summary_hints` so `Shift+F8 Summarize` (clickable, respects rebinding) appears on Live bottom border only while translation lines are selected (S-2); overlaid `render_range_summary_popup` in `render_tui` and suppressed background Say cursor while open.
- `crates/rtt-tui/src/state/mod.rs` & `crates/rtt-tui/src/state/tests.rs`: added `range_summary_ui`, modal hit/key/mouse isolation (`Esc` closes popup rather than clearing background selection; clicking `Shift+F8 Summarize` preserves selection before dispatch; `Ctrl+C` does not quit; `q` quits; spinner ticks while loading), and added both new contexts to exhaustive keymap invariants (`ALL_CONTEXTS`).
- `README.md` & `crates/rtt-tui/README.md`: added `Timeline and range summary` section, `Shift+F8` in Key bindings, and 13th rebindable action `range_summary` in `Keys` table.

---

## 2. New Tests (`crates/rtt-tui/tests/range_summary_ui_tests.rs`)

1. `s1_priority_order_selection_then_timeline_then_reopen_then_empty_notice` — verifies all 4 S-1 priority steps and S-4 background streaming updates while closed.
2. `s2_selection_shows_clickable_summarize_hint_and_f8_remains_unchanged` — verifies `Shift+F8 Summarize` appears only during translation selection, clicking it preserves selection and emits `RequestRangeSummary`, and `F8` note summary is unchanged.
3. `s3_s4_s5_popup_scroll_drag_copy_save_retry_toggle_close_and_modal_isolation` — verifies same-day/cross-day headers, Loading/Writing/Done/Failed states, `↑↓ PgUp PgDn Home End` + body wheel + `ScrollTarget::RangeSummary` scrollbar drag, `c` Copy, `Ctrl+S` Save (`Done`-only), `Shift+F8` toggle-close (S-5) & Failed retry, outside-click close (S-4), modal key isolation, and 39×9 tiny terminal rendering.
4. `rebinding_range_summary_updates_live_and_popup_hints_and_rejects_conflicts` — verifies rebinding `"range_summary"` (13th action) updates Live & popup Failed hints, unbinds old `Shift+F8`, and rejects conflicts.
5. `timeline_m1_captures_writing_done_and_failed_at_80x24` — verifies exact 80×24 geometry and renders Writing, Done, and Failed captures.

---

## 3. Screen Captures (`ratatui::TestBackend`, 80x24, Synthetic Data)

Generated via `$env:RTT_PRINT_TIMELINE_CAPTURES='1'; cargo test -p rtt-tui --test range_summary_ui_tests -- --nocapture` (zero windows, zero audio, zero network calls).

### Range Summary Popup — Writing (80x24)

```text
╭ Live · Sessions ────────────────────────────────────────────────── Settings ─╮
│                                                                              │
│ ╭ Summary · Nov 29 14:02–14:35 ────────────────────────────────────────────╮ │
│ │ Key topics                                                               │ │
│ │ - Agreed to split timeline delivery into two phases.                     │ │
│ │ - Ad-hoc range summary runs separately from live notes.                  │ │
│ │                                                                          │ │
│ │                                                                          │ │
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
│ │                                                                          │ │
│ │                                                                          │ │
│ ╰─────────────────────────────────────── Ctrl+S Save · c Copy · Esc Close ─╯ │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.00
```

### Range Summary Popup — Done (80x24)

```text
╭ Live · Sessions ────────────────────────────────────────────────── Settings ─╮
│                                                                              │
│ ╭ Summary · Nov 29 14:02–14:35 ────────────────────────────────────────────╮ │
│ │ Decisions                                                                │ │
│ │ - Ship timeline bar and range summary popup in phase 1.                  │ │
│ │ - Keep live notes and exports isolated from ad-hoc range summaries.      │ │
│ │                                                                          │ │
│ │ Action items                                                             │ │
│ │ - Alex: Wire range history loading and Markdown export.                  │ │
│ │ - Sam: Add timeline bar compression and drag selection.                  │ │
│─│                                                                          │─│
│ │                                                                          │ │
│ │                                                                          │ │
│ │                                                                          │ │
│ │                                                                          │ │
│ │                                                                          │ │
│─│                                                                          │─│
│ │                                                                          │ │
│ │                                                                          │ │
│ │                                                                          │ │
│ │                                                                          │ │
│ ╰─────────────────────────────────────── Ctrl+S Save · c Copy · Esc Close ─╯ │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.00
```

### Range Summary Popup — Failed (80x24)

```text
╭ Live · Sessions ────────────────────────────────────────────────── Settings ─╮
│                                                                              │
│ ╭ Summary · Nov 29 14:02–14:35 ────────────────────────────────────────────╮ │
│ │ No saved captions in this range.                                         │ │
│ │                                                                          │ │
│ │                                                                          │ │
│ │                                                                          │ │
│ │                                                                          │ │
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
│ │                                                                          │ │
│ │                                                                          │ │
│ ╰───────────────────────────────────────────── Shift+F8 Retry · Esc Close ─╯ │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.00
```

---

## 4. Verification (`scripts/check.ps1` after merging `main` `4872b09`)

All 6 workspace gates passed:
- `cargo fmt --check` — PASS
- `cargo clippy --workspace --all-targets -- -D warnings` — PASS (0 warnings)
- `cargo test --workspace` — PASS (**788 passed, 0 failed, 17 ignored** — includes all 5 new tests in `crates/rtt-tui/tests/range_summary_ui_tests.rs`, all W1 `range_summary_tests`, and unchanged Sessions/Player/Settings captures)
- `node scripts/sync-version.mjs --check` — PASS (`0.11.0`)
- `node scripts/check-hangul.mjs` — PASS (`no Hangul in 161 files`)
- `node scripts/check-deps.mjs` — PASS
