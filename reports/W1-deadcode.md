# W1 보고서 — 죽은 함수 지우기, rtt-tui (deadcode)

- 작업자: W1 (`rtt/w1-deadcode`, worktree `C:\Users\user\source\RTT\.worktrees\dc1`)
- 기준 커밋: `main` `2573d3f`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\dc1\target`

## 1. 파일별로 지운 함수 수 (총 34개, 16개 파일)

삭제 전 모든 34개 심볼에 대해 `git grep -n -w`로 `crates/` 전체를 점검했다. 내부 상호 호출 3건(`render_destination_picker` → `DestinationPickerState::problems`, `render_review_db_picker` → `ReviewDbPickerState::problems`, `render_review_db_picker` → `render_review_db_rows`)과 C-2 재수출 외에 호출부가 없음을 확인한 뒤 함수 정의·doc 주석·속성을 함께 제거했다. 비게 된 `impl` 블록은 없었다.

| 파일 | 지운 수 | 지운 함수 |
|---|---:|---|
| `crates/rtt-tui/src/explorer.rs` | 3 | `AudioFileExplorer::supported_extensions`, `AudioFileExplorer::drives`, `AudioFileExplorer::error_message` |
| `crates/rtt-tui/src/fake_backend.rs` | 9 | `FakeSessionBackend::empty`, `FakeSessionBackend::with_languages`, `FakeSettingsBackend::with_models`, `FakeSettingsBackend::set_list_error`, `FakeSettingsBackend::set_probe_error`, `FakeSettingsBackend::set_apply_error`, `FakeSettingsBackend::set_review_db_error`, `FakeSettingsBackend::set_save_notes_error`, `FakeFirstRunCaptions::start_counter` |
| `crates/rtt-tui/src/onboarding.rs` | 3 | `OnboardingState::theme`, `OnboardingState::throbber_state_mut`, `OnboardingState::mouse_enabled` |
| `crates/rtt-tui/src/runner.rs` | 1 | `runner::run_tui_loop` |
| `crates/rtt-tui/src/screens/live/mod.rs` | 2 | `TuiState::say_pane_enabled`, `TuiState::copied_until` |
| `crates/rtt-tui/src/screens/sessions/mod.rs` | 1 | `TuiState::last_open_dir` |
| `crates/rtt-tui/src/screens/settings/destination_picker.rs` | 2 | `DestinationPickerState::problems`, `destination_picker::render_destination_picker` |
| `crates/rtt-tui/src/screens/settings/dropdown.rs` | 1 | `SettingsDropdownState::kind` |
| `crates/rtt-tui/src/screens/settings/mod.rs` | 1 | `SettingsTabState::captures_all_keys` |
| `crates/rtt-tui/src/screens/settings/model_picker.rs` | 2 | `ModelPickerState::purpose`, `model_picker::render_model_picker` |
| `crates/rtt-tui/src/screens/settings/render.rs` | 1 | `render::render_settings_tab_content` |
| `crates/rtt-tui/src/screens/settings/review_db_picker.rs` | 4 | `ReviewDbPickerState::problems`, `ReviewDbPickerState::enable_after_select`, `review_db_picker::render_review_db_picker`, `review_db_picker::render_review_db_rows` |
| `crates/rtt-tui/src/screens/settings/review_menu.rs` | 1 | `review_menu::render_review_menu` |
| `crates/rtt-tui/src/selection.rs` | 1 | `Selection::line_count` |
| `crates/rtt-tui/src/state/mod.rs` | 1 | `TuiState::throbber_state_mut` |
| `crates/rtt-tui/src/terminal.rs` | 1 | `TerminalGuard<O>::mouse_capture_enabled` |
| **합계** | **34** | |

## 2. C-2와 C-3에서 고친 줄 목록

### C-2 재수출 정리

- `crates/rtt-tui/src/lib.rs`
  - `:70` `pub use runner::{ ... }`에서 `run_tui_loop` 제거
  - `:92-93` `pub use screens::settings::{ ... }`에서 `render_destination_picker`, `render_model_picker`, `render_review_db_picker`, `render_review_menu`, `render_settings_tab_content` 제거 (`rustfmt` 재정렬 포함)
- `crates/rtt-tui/src/screens/settings/mod.rs`
  - `:25` `pub use destination_picker::{ ... }`에서 `render_destination_picker` 제거
  - `:34` `pub use model_picker::{ ... }`에서 `render_model_picker` 제거
  - `:37` `pub use render::{compute_settings_popup_rect, render_settings_tab_content};` → `pub use render::compute_settings_popup_rect;`
  - `:38` `pub use review_db_picker::{ ... }`에서 `render_review_db_picker` 제거
  - `:39` `pub use review_menu::{ ... }`에서 `render_review_menu` 제거

### C-3 연쇄 정리 (부록 B.1 미사용 import)

- `crates/rtt-tui/src/screens/sessions/mod.rs`
  - `:9` `use std::path::{Path, PathBuf};` → `use std::path::PathBuf;` (`Path` 제거)
- `crates/rtt-tui/src/screens/settings/destination_picker.rs`
  - `:3` `use ratatui::buffer::Buffer;` 제거
  - `:5` `use ratatui::layout::Rect;` 제거
  - `:6` `use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};` 제거
  - `:9` `use crate::chrome::SCROLLBAR_THUMB_SYMBOL;` 제거
  - `:10` `use crate::hit::{HitMap, HitTarget, ScrollTarget};` 제거
  - `:14` `use crate::screens::settings::render::{render_settings_subview_hints, StyledSpanLine};` 제거
  - `:15` `use crate::theme::Theme;` 제거
  - `:16` `use crate::wrap::{render_span_line_clipped, truncate_to_width, wrap_text};` 제거
- `crates/rtt-tui/src/screens/settings/model_picker.rs`
  - `:3` `use std::time::Instant;` 제거
  - `:11` `use throbber_widgets_tui::ThrobberState;` 제거
  - `:15` `use crate::hit::{HitMap, HitTarget, ScrollTarget};` → `use crate::hit::{HitTarget, ScrollTarget};` (`HitMap` 제거)
- `crates/rtt-tui/src/screens/settings/review_db_picker.rs`
  - `:3` `use ratatui::buffer::Buffer;` 제거
  - `:5` `use ratatui::layout::Rect;` 제거
  - `:6` `use ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState, StatefulWidget};` 제거
  - `:9` `use crate::chrome::SCROLLBAR_THUMB_SYMBOL;` 제거
  - `:10` `use crate::hit::{HitMap, HitTarget, ScrollTarget};` 제거
  - `:14` `use crate::screens::settings::render::{render_settings_subview_hints, StyledSpanLine};` 제거
  - `:16` `use crate::theme::Theme;` 제거
  - `:17` `use crate::wrap::{render_span_line_clipped, truncate_to_width, wrap_text};` 제거
- `crates/rtt-tui/src/screens/settings/review_menu.rs`
  - `:3` `use ratatui::buffer::Buffer;` 제거
  - `:5` `use ratatui::layout::Rect;` 제거
  - `:8` `use crate::hit::{HitMap, HitTarget};` 제거
  - `:12` `use crate::screens::settings::render::{render_settings_subview_hints, StyledSpanLine};` 제거
  - `:14` `use crate::theme::Theme;` 제거
  - `:15` `use crate::wrap::{render_span_line_clipped, truncate_to_width};` 제거

## 3. `git diff --stat main` (소스 변경분)

```text
 crates/rtt-tui/src/explorer.rs                     |  18 --
 crates/rtt-tui/src/fake_backend.rs                 |  72 --------
 crates/rtt-tui/src/lib.rs                          |  19 +-
 crates/rtt-tui/src/onboarding.rs                   |  17 --
 crates/rtt-tui/src/runner.rs                       |  14 --
 crates/rtt-tui/src/screens/live/mod.rs             |  13 --
 crates/rtt-tui/src/screens/sessions/mod.rs         |   8 +-
 .../src/screens/settings/destination_picker.rs     | 145 ---------------
 crates/rtt-tui/src/screens/settings/dropdown.rs    |   6 -
 crates/rtt-tui/src/screens/settings/mod.rs         |  20 +--
 .../rtt-tui/src/screens/settings/model_picker.rs   |  36 +---
 crates/rtt-tui/src/screens/settings/render.rs      |  51 ------
 .../src/screens/settings/review_db_picker.rs       | 196 ---------------------
 crates/rtt-tui/src/screens/settings/review_menu.rs |  62 -------
 crates/rtt-tui/src/selection.rs                    |   7 -
 crates/rtt-tui/src/state/mod.rs                    |   5 -
 crates/rtt-tui/src/terminal.rs                     |   6 -
 17 files changed, 17 insertions(+), 678 deletions(-)
```

추가된 17줄은 모두 `use` / `pub use` 문 안의 줄이다(C-5 확인 완료).

## 4. check 결과와 테스트 수

- `.\scripts\check.ps1`: **ALL CHECKS PASSED** (exit code 0)
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 경고 0, 오류 0
  - `cargo test --workspace`: 848 passed, 0 failed, 17 ignored (doctest 0)
  - `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.11.0`
  - `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 165 files`
  - `node scripts/check-deps.mjs`: `[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)`
- `cargo test --workspace -q -- --list` 중 `: test` 줄 수: **865개** (기준 865개와 일치)

## 5. 지우지 않고 보고한 항목

없음 (부록 A.1의 34개 전부 삭제 완료, 부록 B.1 외 추가 경고/오류 없음).
