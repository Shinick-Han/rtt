# W1 LIVEUI 보고서

작업 경로: `C:\Users\user\source\RTT\.worktrees\u1` (브랜치 `rtt/w1-liveui`)  
빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\u1\target`

---

## M0: 마우스 기반 계약·Notes 탭 합치기 (임시 배치)

### W2·W3 참고 계약 요약

#### 1. 클릭 대상 등록 방법 (`HitMap`)

그리는 쪽(`render.rs`, `explorer.rs`, `settings_ui.rs`, `onboarding.rs`)은 매 프레임 `state.hit_map_mut().push(rect, target)`으로 사각형을 등록한다. `render_tui`·`render_onboarding_in_buffer` 시작 시 자동으로 `clear()`되며, 같은 칸에 겹쳐 등록하면 나중에 `push`한 항목이 이긴다(M-4). `mouse: false`이면 렌더 끝에서 `hit_map`을 비운다(M-10).

```rust
state.hit_map_mut().push(Rect::new(row_x, row_y, row_w, 1), HitTarget::SessionRow(idx));
```

#### 2. `test_support` 함수 목록 (`rtt_tui::test_support`, `#[doc(hidden)] pub`)

- `render_to_buffer(state: &mut TuiState, width: u16, height: u16) -> Buffer`
- `render_onboarding_to_buffer(state: &mut OnboardingState, width: u16, height: u16) -> Buffer`
- `buffer_to_text(buf: &Buffer) -> String`
- `find_text(buf: &Buffer, needle: &str) -> Option<(u16, u16)>`
- `find_text_in_row(buf: &Buffer, y: u16, needle: &str) -> Option<u16>`
- `find_text_all(buf: &Buffer, needle: &str) -> Vec<(u16, u16)>`
- `left_click_event(x: u16, y: u16) -> MouseEvent`
- `wheel_event(x: u16, y: u16, down: bool) -> MouseEvent`
- `click(state: &mut TuiState, x: u16, y: u16, now: Instant) -> (bool, TuiAction)`
- `double_click(state: &mut TuiState, x: u16, y: u16, now: Instant) -> (bool, TuiAction)` *(50ms 간격 두 번 클릭, `(c1 || c2, act2)` 반환)*
- `wheel(state: &mut TuiState, x: u16, y: u16, down: bool, now: Instant) -> (bool, TuiAction)`
- `click_onboarding(state: &mut OnboardingState, x: u16, y: u16, now: Instant) -> (bool, OnboardingAction)`
- `double_click_onboarding(state: &mut OnboardingState, x: u16, y: u16, now: Instant) -> (bool, OnboardingAction)`
- `wheel_onboarding(state: &mut OnboardingState, x: u16, y: u16, down: bool, now: Instant) -> (bool, OnboardingAction)`

#### 3. `HitTarget::KeyWith` 추가 여부

**추가함**: `HitTarget::KeyWith(KeyCode, KeyModifiers)`. Live 안내 줄의 `Ctrl+L Clear` 버튼(`KeyWith(KeyCode::Char('l'), KeyModifiers::CONTROL)`)이 실제 `Ctrl+L` 키 입력과 동일하게 동작하도록 추가했으며, `TuiState::handle_mouse`와 `OnboardingState::handle_mouse` 모두 `Key`와 동일하게 처리한다.

#### 4. M-8 모달 거르기 표 (`TuiState::modal_allows_target`)

`TuiState::handle_mouse`는 분류(`MouseTracker::classify`) 직후 모달 거르기를 적용한다. 모달이 열려 있으면 탭(`HitTarget::Tab`)과 배경 대상은 모두 무시된다(바깥 클릭으로 닫지 않음).

| 활성 모달 상태 | 허용되는 `HitTarget` | 차단되는 `HitTarget` |
|---|---|---|
| `rename_input.is_some()` (Sessions 이름 바꾸기) | `Key(_)`, `KeyWith(_, _)` | `Tab(_)`, `SessionRow(_)` 등 그 외 전부 |
| `explorer.is_some()` (파일 탐색기) | `Key(_)`, `KeyWith(_, _)`, `ExplorerRow(_)` | `Tab(_)`, `SessionRow(_)` 등 그 외 전부 |
| `lang_panel.is_some()` (F10 언어 패널) | `Key(_)`, `KeyWith(_, _)`, `LangPanelRow(_)` | `Tab(_)`, `LivePane`, `NotesPane`, `ReplyOption(_)` 등 그 외 전부 |
| `active_tab == Settings && settings_tab.captures_all_keys()` (설정 하위 화면) | `Key(_)`, `KeyWith(_, _)`, `PickerRow(_)` | `Tab(_)`, `SettingsRow(_)` 등 그 외 전부 |
| 모달 없음 | 전부 허용 (`Key`/`KeyWith` → `handle_key`, `Tab` → `select_tab`, 나머지는 `mouse_live` / `mouse_browse` / `mouse_settings`) | 없음 |

> 참고: `Click`과 `DoubleClick` 모두 `Key`·`KeyWith`·`Tab`에서 버튼 누름으로 처리하여 빠른 연속 클릭(예: `Tab`, `›`, `F2`)이 씹히지 않게 했으며, `Wheel`은 `Key`·`KeyWith`·`Tab`에서 무시한다.

---

### 바꾼 파일

- **새 파일**
  - `crates/rtt-tui/src/hit.rs`: `HitTarget`, `HitMap`, `MouseInput`, `MouseTracker`, `DOUBLE_CLICK_MS`, `WHEEL_STEP`
  - `crates/rtt-tui/src/test_support.rs`: `#[doc(hidden)] pub` TestBackend·마우스 테스트 도우미
  - `crates/rtt-tui/src/mouse_live.rs`: `TuiState::mouse_live` 빈 뼈대
  - `crates/rtt-tui/src/mouse_browse.rs`: `TuiState::mouse_browse` 빈 뼈대
  - `crates/rtt-tui/src/mouse_settings.rs`: `TuiState::mouse_settings` 빈 뼈대
  - `crates/rtt-tui/tests/liveui_m0_tests.rs`: UT-1~UT-3 통합·단위 테스트(9개)
- **수정한 파일**
  - `crates/rtt-session/src/config.rs`: `TuiConfig::{mouse, notes_pane}`(`default_true`) 및 `parse_tui_config_str` 불리언 파싱 추가
  - `crates/rtt-tui/src/lib.rs`: `hit`, `mouse_{live,browse,settings}`, `test_support` 모듈 선언 및 `hit` 심볼 재내보내기
  - `crates/rtt-tui/src/terminal.rs`: `TerminalOps::set_mouse_capture`, `TerminalGuard::{mouse_capture_enabled, set_mouse_capture}`, `LiveTerminal::set_mouse_capture`, 종료·오류·panic 3곳(`restore_stdout`, `leave`, `enter` 실패 경로)과 `TerminalGuard::restore`에 `DisableMouseCapture` 추가(M-12)
  - `crates/rtt-tui/src/runner.rs`: `PreparedTuiSession::{mouse_enabled, notes_pane}`, 온보딩·본 루프 `Event::Mouse` 처리, 그리기 전 `hit_map_mut().clear()`, 그린 뒤 `wants_mouse_capture()` 동기화
  - `crates/rtt-tui/src/state.rs`: `ActiveTab::Notes` 제거, `visible_tabs` 갱신, `select_tab`, `hit_map`/`hit_map_mut`, `mouse_enabled`/`set_mouse_enabled`, `notes_pane`/`set_notes_pane`, `wants_mouse_capture`, `handle_mouse`(M-8 모달 거르기), `F8`→`ActiveTab::Live`, `notes_scroll_{home,end,up,down}` 공개 메서드화
  - `crates/rtt-tui/src/render.rs`: `render_tui`·`render_framed`·`render_top_border_tabs`(탭 등록)·`render_bottom_border_hints`(안내 줄 버튼 등록), 5.6 임시 Live 하단 Notes 배치(L-3 높이 공식), 탭 순서·Live 높이 영향 기존 단위 테스트 갱신
  - `crates/rtt-tui/src/onboarding.rs`: `OnboardingState::{hit_map, hit_map_mut, mouse_enabled, set_mouse_enabled, wants_mouse_capture, handle_mouse}` 뼈대 및 첫 실행 4단계 안내 줄 버튼 등록
  - `crates/rtt-tui/tests/notes_ui_tests.rs`, `crates/rtt-tui/tests/onboard_ui_tests.rs`: `ActiveTab::Notes` 제거 및 Live 노트 영역 임시 배치에 맞춰 기존 테스트 갱신

### 새 `pub` 항목

- `rtt_session::TuiConfig`: 필드 `pub mouse: bool`, `pub notes_pane: bool`
- `rtt_tui::hit` (및 `rtt_tui::*` 재내보내기): `HitTarget` (`KeyWith` 포함), `HitMap` (`new`, `clear`, `push`, `hit`, `is_empty`, `entries`), `MouseInput` (`target`), `MouseTracker` (`new`, `reset`, `classify`), `DOUBLE_CLICK_MS`, `WHEEL_STEP`
- `rtt_tui::test_support` (`#[doc(hidden)] pub`): 위 2번 표의 14개 함수
- `rtt_tui::TuiState`: `select_tab`, `hit_map`, `hit_map_mut`, `mouse_enabled`, `set_mouse_enabled`, `notes_pane`, `set_notes_pane`, `wants_mouse_capture`, `handle_mouse`, `notes_scroll_home`, `notes_scroll_end`, `notes_scroll_up`, `notes_scroll_down`
- `rtt_tui::OnboardingState`: `hit_map`, `hit_map_mut`, `mouse_enabled`, `set_mouse_enabled`, `wants_mouse_capture`, `handle_mouse`
- `rtt_tui::TerminalOps`: `set_mouse_capture(&mut self, enabled: bool) -> io::Result<()>`
- `rtt_tui::TerminalGuard`: `mouse_capture_enabled`, `set_mouse_capture`
- `rtt_tui::LiveTerminal`: `set_mouse_capture`
- `rtt_tui::PreparedTuiSession`: 필드 `pub mouse_enabled: bool`, `pub notes_pane: bool`

### 테스트 결과 (`scripts/check.ps1`)

실행 명령: `.\scripts\check.ps1` (2026-11-27)

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
- `cargo test --workspace`: **513 passed, 0 failed, 15 ignored** (총 60 스위트)
  - `rtt-tui` unit tests: 84 passed
  - `liveui_m0_tests` (UT-1~UT-3): 9 passed
  - `notes_ui_tests`: 4 passed
  - `onboard_ui_tests`: 8 passed
  - `en_ui_tests`: 4 passed
  - `integration_tests`: 14 passed, 1 ignored
- `node scripts/sync-version.mjs --check`: 통과 (`0.5.0`)
- `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 118 files`)
- **미검증**: 실제 터미널 창을 띄운 마우스 클릭·휠·우클릭 붙여넣기·종료 후 텍스트 선택 복구(창·소리 금지 규칙에 따라 `TestBackend` 및 `FakeTerminalOps`로만 검증; 9장 3번에 따라 사용자 확인 대상).

### 계획과 다르게 한 것

1. **`TuiOptions` 필드 유지**: `crates/rtt-tui/examples/tui-demo.rs`(W1 소유 외)가 `TuiOptions` 구조체 리터럴을 직접 생성하므로 기존 `TuiOptions` 필드는 건드리지 않고, `PreparedTuiSession`에 `mouse_enabled`/`notes_pane`을 추가해 내부 함수 `run_tui_loop_on_terminal`로 전달했다(`run_tui_loop_with_backends`는 기본값 `true, true` 사용).
2. **`render_bottom_border_hints`의 화살표 쌍(`←→`, `↑↓`)**: 단일 키로 누를 수 있도록 `←`/`→`(Playback), `↑`/`↓`(Settings·Onboarding ModelSelect)를 각각 1칸 `Key(Left/Right/Up/Down)` 버튼으로 등록했다. 화면 글자와 스타일은 기존과 완전히 같다.
3. **`TuiState::handle_mouse`에서 모달 거르기 위치**: M-8("그 상태가 등록한 대상과 안내 줄 버튼만 받는다")을 지키기 위해 `modal_allows_target` 검사를 `HitTarget::Tab` 처리 전에 두어, 모달이 열려 있을 때 상단 탭 클릭을 차단하도록 했다. `Key`/`KeyWith`는 모달에서도 허용되어 `handle_key`로 전달된다.
4. **5.6 임시 배치에서 답변 후보·언어 패널 열림 시 노트 숨김**: L-4 규칙과 동일하게 답변 후보·F10 언어 패널이 열려 있을 때는 임시 하단 노트 영역을 숨겨 기존 80×20 답변/언어 패널 테스트 및 화면 겹침을 방지했다.

---

## M1: Live 노트 영역 배치(L-2~L-11)·Live 마우스(M-3·M-7·`mouse_live.rs`)·UT-4·캡처

### 바꾼 파일

- **새 파일**
  - `crates/rtt-tui/tests/liveui_m1_tests.rs`: UT-4 테스트 6개(120×30 나란히, 80×24·52×16 위아래, 6줄 규칙·`<40×10` frameless, `n`/`ㅜ` 숨기기·저장, Live notes Off 자동 숨김, `←`/`→` 초점·굵은 표시·키/휠 스크롤, F8 임시 표시·따라가기, 답변 후보 클릭 복사, F10 언어 패널 클릭/휠, 상태 줄 M-7, L-11 안내 줄, 12종 화면 캡처 생성)
  - `reports/W1-liveui-captures.md`: `TestBackend` 지어낸 글자 캡처 12종(노트 없음·키노트 여러 개·요약 중·답변 후보 열림 × 120×30·80×24·52×16)
- **수정한 파일**
  - `crates/rtt-tui/src/mouse_live.rs`: `TuiState::mouse_live` 구현(`LivePane`/`NotesPane` 클릭 초점·휠 `WHEEL_STEP=3`줄 포인터 아래 스크롤(초점 유지), `ReplyOption(0..3)` 클릭 복사, `LangPanelRow` 줄 이동·값 영역 클릭 `→`·휠 `↑`/`↓`)
  - `crates/rtt-tui/src/state.rs`: `LiveFocus`, `has_notes_content`, `should_show_notes_pane`, `is_notes_pane_visible`, `live_focus`/`set_live_focus`, `toggle_notes_pane`(`n`/`N`/`ㅜ` + `pending_notes_pane_save`), `take_pending_notes_pane_save`, F8(임시 표시·`notes_pane` 미저장·요약 따라가기·초점 유지), Live `←`/`→`/`↑`/`↓`/`PgUp`/`PgDn`/`Home`/`End` 초점 영역 스크롤
  - `crates/rtt-tui/src/render.rs`: L-2(안쪽 폭 ≥100 나란히 배치, 노트 폭 `max(36, 40%)`, 세로선 `│`)·L-3(미만 위아래 배치, 6줄 규칙, ` Notes ` 굵은 초점 표시)·L-4(위아래 배치에서 답변/언어 패널 시 노트 숨김, 나란히 배치에서는 유지)·L-7(나란히 배치 노트 머리줄 제목 굵기 토글)·L-10(frameless 노트 없음)·L-11(안쪽 폭 ≥100일 때만 Live 안내 줄에 `F8 Summary · n Notes` 추가 및 버튼 등록), 답변 후보 `ReplyOption`·F10 언어 패널 줄/내부 안내 줄 버튼·상태 줄 M-7(`Live` 탭에서만 모드=`F3`, 마이크=`F9`, 언어=`F10`, 비용 제외) 등록, `w=120` 나란히 분할을 반영한 기존 단위 테스트 2개 갱신
  - `crates/rtt-tui/src/runner.rs`: `persist_notes_pane_config` 추가 및 `n` 토글 시 `tui.json`의 `notes_pane` 저장 연결
  - `crates/rtt-tui/src/lib.rs`: `LiveFocus`, `persist_notes_pane_config` 재내보내기
  - `crates/rtt-tui/tests/notes_ui_tests.rs`: Case 2(`Live notes Off`)를 L-6 규칙(기본 숨김 → `n`으로 N-C2 표시)에 맞게 갱신

### 새 `pub` 항목

- `rtt_tui::LiveFocus` (`Translation`, `Notes`)
- `rtt_tui::TuiState`: `has_notes_content`, `should_show_notes_pane`, `is_notes_pane_visible`, `live_focus`, `set_live_focus`, `toggle_notes_pane`, `take_pending_notes_pane_save`
- `rtt_tui::persist_notes_pane_config` (`runner::persist_notes_pane_config`)

### 테스트 결과 (`scripts/check.ps1`)

실행 명령: `.\scripts\check.ps1` (2026-11-27)

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
- `cargo test --workspace`: **519 passed, 0 failed, 15 ignored** (총 61 스위트)
  - `rtt-tui` unit tests: 84 passed
  - `liveui_m0_tests` (UT-1~UT-3): 9 passed
  - `liveui_m1_tests` (UT-4 + 캡처 검증): 6 passed
  - `notes_ui_tests`: 4 passed
  - `onboard_ui_tests`: 8 passed
  - `en_ui_tests`: 4 passed
  - `integration_tests`: 14 passed, 1 ignored
- `node scripts/sync-version.mjs --check`: 통과 (`0.5.0`)
- `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 118 files`)
- **미검증**: 실제 터미널 창에서 실마우스 클릭·휠·종료 후 선택 복구(창·소리 금지 규칙; `TestBackend` 글자 캡처 `reports/W1-liveui-captures.md` 및 단위/통합 테스트로 검증).

### 계획과 다르게 한 것

1. **`notes_pane` 저장 경로 (`runner.rs`)**: 다른 crate(`rtt-session-core`)를 건드리지 않고 새 의존성도 추가하지 않기 위해 `TuiState::take_pending_notes_pane_save()`로 토글 결과를 전달하고, `runner.rs`의 `persist_notes_pane_config`가 기존 `rtt_session::{load_tui_config, save_tui_config}` 경로로 저장한다(손상된 `tui.json`은 덮어쓰지 않음).
2. **나란히 배치에서 노트가 비어 있을 때 머리줄**: `notes.id.is_none()`인 빈 노트 상태에서 나란히 배치(안쪽 폭 ≥100)일 때 오른쪽 영역 맨 위에 `Notes` 한 줄 머리줄을 표시해(비초점 `muted`, 초점 `primary_bold`), 빈 상태에서도 L-7 초점 굵기 표시가 보이도록 했다.
3. **F10 언어 패널 내부 안내 줄 버튼**: F10 언어 패널이 열리면 아래 테두리 안내 줄이 비고 패널 자체 안내 줄(`↑↓ Move · ←→ Change · Enter Apply · Esc Close`)이 표시되므로, 패널 내부 안내 줄의 각 키도 `HitTarget::Key` 버튼으로 함께 등록했다.
