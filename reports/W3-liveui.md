# W3 LIVEUI 보고서

작업 경로: `C:\Users\user\source\RTT\.worktrees\u3` (브랜치 `rtt/w3-liveui`)  
빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\u3\target`

---

## M1: Settings·고르기 목록·첫 실행 마우스 조작 및 UT-6

### 바꾼 파일

- **수정한 파일**
  - `crates/rtt-tui/src/mouse_settings.rs`: `TuiState::mouse_settings` 및 `wheel_settings_list` 구현 — `SettingsRow`(클릭 선택 / 이미 선택된 줄 클릭 시 Enter / 더블클릭 Enter / 휠 ±3 이동), `PickerRow`(`ModelPicker`·`DestinationPicker` 클릭 선택 / 더블클릭 Enter / 휠 ±3 이동, `ModelPicker::is_busy()` 중 무시).
  - `crates/rtt-tui/src/settings_ui.rs`: `SettingsRow::{index, from_index}`, `ModelPickerState::select_row`, `DestinationPickerState::select_row`, `render_span_line_clipped_with_hits` 추가; `render_model_picker`·`render_destination_picker`·`render_settings_tab_content`·`render_inline_model_subview`에 `hit_map: &mut HitMap` 대상 등록(Overview 9개 줄, `LangEdit`의 `←`/값/`→`, `ModelPicker`·`DestinationPicker` 목록 줄 및 내부 안내 줄 버튼, `KeyInput` 내부 안내 줄 버튼). 기존 화면 배치·문구·스타일 불변.
  - `crates/rtt-tui/src/onboarding.rs`: `OnboardingState::handle_mouse`에 `OnboardingStep::ModelSelect`의 `HitTarget::PickerRow` 클릭·더블클릭·휠(±3) 처리 완성, `render_onboarding_in_buffer`에서 `render_model_picker`에 `&mut state.hit_map` 전달.
  - `crates/rtt-tui/src/render.rs`: `render_framed`의 `ActiveTab::Settings` 분기 2줄만 갱신(`state.throbber_and_hit_map_mut()`로 `hit_map`을 `render_settings_tab_content`에 전달).
- **새 파일**
  - `crates/rtt-tui/tests/liveui_m1_w3_tests.rs`: UT-6 테스트 6개 추가(`TestBackend` + `test_support::find_text` 기반, 고정 좌표 미사용).

### 대상 표 (`HitTarget` 등록 및 동작)

| 화면 / 상태 | 등록 영역 | `HitTarget` | 클릭 | 더블클릭 | 휠 (M-3) | M-8 모달 차단 |
|---|---|---|---|---|---|---|
| Settings `Overview` (80×24·52×16 스크롤 포함) | 9개 설정 줄 전체 폭 (`Provider`..`NotesExport`) | `SettingsRow(0..9)` | 미선택 줄 → 선택(`pending_key_remove`·`alert` 해제), 이미 선택된 줄 → `Enter` | 선택 후 `Enter` | `↑`/`↓` 3회 | — (섹션 제목·빈 줄·버전 줄 미등록) |
| Settings `LangEdit` (`Caption language` / `Translate to`) | 편집 중인 줄의 `← `, 값 텍스트, ` →` | `Key(Left)` / `Key(Right)` / `Key(Right)` | `← `=`←`, 값=`→`, ` →`=`→` | 연속 클릭 시 동일 키 반복 | 무시 | 다른 `SettingsRow` 미등록 + 상단 `Tab` 차단 |
| Settings `ModelPicker` (인라인 Translate/Reply, 전체 화면 Notes/`probe_both`) | 표시된 필터링 행(`Same as translation` 포함) | `PickerRow(idx)` | 해당 줄 선택(프로브 미시작, busy 시 무시) | 선택 후 `Enter`(프로브/적용, busy 시 무시) | `↑`/`↓` 3회 (busy 시 무시) | 배경 Overview 줄 미등록 + 상단 `Tab` 차단 |
| Settings `ModelPicker` 내부 안내 줄 | `↑`, `↓`, `Enter Test and select`, `Esc Close` | `Key(Up/Down/Enter/Esc)` | 해당 키와 동일 | 해당 키와 동일 | 무시 | 허용(M-5·M-8) |
| Settings `DestinationPicker` (`Export to`) | 선택 가능 대상 행(`Off` + 감지된 대상) | `PickerRow(idx)` | 해당 줄 선택 | 선택 후 `Enter`(`SetExport` 후 `Overview` 복귀) | `↑`/`↓` 3회 | 문제 안내 줄 미등록 + 상단 `Tab` 차단 |
| Settings `DestinationPicker` 내부 안내 줄 | `↑`, `↓`, `Enter OK`, `Esc Close` | `Key(Up/Down/Enter/Esc)` | 해당 키와 동일 | 해당 키와 동일 | 무시 | 허용(M-5·M-8) |
| Settings `KeyInput` 내부 안내 줄 | `Enter OK`, `←`, `→`, `Esc Cancel` | `Key(Enter/Left/Right/Esc)` | 해당 키와 동일 | 해당 키와 동일 | 무시 | 상단 `Tab` 차단 (실제 터미널에서는 M-9로 캡처 꺼짐) |
| 첫 실행 `LiveCaptionsMissing` / `LiveCaptionsConsent` / `ApiKey` | 하단 안내 줄 버튼(M0 등록 유지) | `Key(Enter/Esc)` | 해당 키와 동일 | 해당 키와 동일 | 무시 | — |
| 첫 실행 `ModelSelect` | 표시된 모델 행 + 하단 안내 줄(`↑`, `↓`, `Enter Test and select`, `Esc Close`) | `PickerRow(idx)` / `Key(...)` | 줄 선택(프로브 미시작) / 버튼 키 실행 | 모델 줄 `Enter`(프로브 시작) | `↑`/`↓` 3회 (busy 시 무시) | — |

### M-9를 확인한 방법

1. **자동 테스트 (`ut6_m9_key_input_mouse_capture_toggle_settings_and_onboarding`)**:
   - `TuiState`: Settings `Overview`(`wants_mouse_capture() == true`) → 선택된 `Provider` 줄 클릭으로 `SettingsSubView::KeyInput` 진입(`false`) → `SettingsUpdate::Models` 수신으로 `ModelPicker` 전환(`true`) → `Esc`로 `Overview` 복귀(`true`) → `set_mouse_enabled(false)` 시 `false` 및 `hit_map.is_empty()` 확인.
   - `OnboardingState`: `LiveCaptionsMissing`(`true`) → `Enter Continue` 버튼 클릭으로 `OnboardingStep::ApiKey` 진입(`false`) → `SettingsUpdate::Models`로 `ModelSelect` 전환(`true`) → `Esc Close` 버튼 클릭으로 `ApiKey` 복귀(`false`) 확인.
2. **호출 경로 코드 확인**:
   - `crates/rtt-tui/src/runner.rs:641`(온보딩 루프)과 `crates/rtt-tui/src/runner.rs:878`(본 TUI 루프)에서 매 프레임 그리기 직후 `live.set_mouse_capture(state.wants_mouse_capture())`를 호출하고, `TerminalGuard::set_mouse_capture`가 상태 변화 시에만 `EnableMouseCapture`/`DisableMouseCapture`를 전송함을 확인.
3. **미검증**: 실제 터미널 창에서 키 입력 화면의 오른쪽 클릭 붙여넣기·마우스 글자 선택 동작은 창 띄우기 금지 규칙에 따라 실행하지 않았음(계획서 9장 3번 사용자 확인 대상).

### 테스트 결과 (`scripts/check.ps1`)

실행 명령: `.\scripts\check.ps1` (2026-11-27)

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
- `cargo test --workspace`: **519 passed, 0 failed, 15 ignored** (총 61 스위트)
  - `liveui_m1_w3_tests` (UT-6): **6 passed, 0 failed**
  - `liveui_m0_tests` (UT-1~UT-3): 9 passed, 0 failed
  - `onboard_ui_tests`: 8 passed, 0 failed
  - `notes_ui_tests`: 4 passed, 0 failed
  - `en_ui_tests`: 4 passed, 0 failed
- `node scripts/sync-version.mjs --check`: 통과 (`0.5.0`)
- `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 118 files`)
- **미검증**: 실제 터미널 창에서의 마우스 클릭·더블클릭·휠·키 입력 화면 우클릭 붙여넣기·종료 후 터미널 글자 선택 복구(창·소리 금지 규칙에 따라 `TestBackend`로만 검증).

### 계획과 다르게 한 것

1. **`crates/rtt-tui/src/render.rs`의 `ActiveTab::Settings` 분기 2줄 수정**: M0 시점의 `render_framed`는 `render_settings_tab_content`에 `hit_map`을 넘기지 않고 있었으므로, `ActiveTab::Settings` 분기 안에서만 W1 M0이 추가해 둔 `state.throbber_and_hit_map_mut()`을 사용해 `hit_map`을 전달하도록 2줄 수정했다(`ActiveTab::Live`·`Sessions`·`Player` 및 나머지 함수는 수정하지 않음).
2. **`state.rs` 미수정**: `TuiState::handle_key`가 이미 `pub`이고 `ActiveTab::Settings`일 때 `handle_settings_key`로 바로 위임하므로 `mouse_settings.rs`가 `self.handle_key(...)`를 호출하도록 구현해 `state.rs`를 건드리지 않았다(병합 충돌 여지 제거).

---

## M2: README 갱신 및 버전 0.6.0

### 바꾼 파일

- `README.md`:
  - `## Notes`: 기존 `Notes` 탭 언급을 `Live` 탭 안 노트 영역으로 수정하고, Live 노트 영역 배치(안쪽 폭 100칸 이상 나란히 / 미만 위아래)·`n`(표시/숨김, `tui.json`의 `notes_pane` 저장)·`←`/`→`(번역/노트 스크롤 초점 전환)·`F8`(요약 생성 및 이번 실행 동안 노트 영역 표시, `Sessions`/`Playback`에서는 `Live`로 복귀) 단락을 추가.
  - `## Key bindings`: 탭 목록에서 `Notes`를 제거(`Live`, `Sessions`, `Playback`, `Settings`), `F8` 설명을 `Live` 노트 영역 기준으로 수정, `n`과 `←`/`→` 행 추가 및 스크롤 설명에 노트 영역 `Home` 반영.
  - `## Mouse`: 마우스 기본 활성화(왼쪽 클릭·더블클릭·휠), 클릭·스크롤 가능한 대상 요약(W1·W2·W3 M1 실제 동작 반영), 키 입력 화면 자동 일시 해제(M-9), Windows Terminal에서 글자 선택 시 `Shift`+드래그, `%LOCALAPPDATA%\RTT\tui.json`에서 `"mouse": false`로 끄는 방법 단락 추가.
- `Cargo.toml`: `[workspace.package]` 버전을 `0.5.0` → `0.6.0`으로 변경.
- `package.json`: `node scripts/sync-version.mjs` 실행으로 `0.6.0` 동기화.
- `Cargo.lock`: 워크스페이스 내부 크레이트 13개 버전 `0.6.0` 반영.

### 테스트 결과 (`scripts/check.ps1`)

실행 명령: `node scripts/sync-version.mjs` 후 `.\scripts\check.ps1` (2026-11-27, `git merge main` 반영 커밋 `bec1b28` 위에서 실행)

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
- `cargo test --workspace`: **531 passed, 0 failed, 15 ignored** (총 63 스위트 — UT-1~UT-6 전체 포함)
- `node scripts/sync-version.mjs --check`: 통과 (`0.6.0`)
- `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 118 files`)
- **미검증**: 실제 터미널 창에서의 실마우스 동작·릴리스 빌드·npm 패키징/배포(지시서 금지 규칙 및 9장 3번에 따라 오케스트레이터·사용자 확인 단계).

### 계획과 다르게 한 것

- `Cargo.toml`을 `0.6.0`으로 올린 뒤 `cargo clippy`/`cargo test` 실행 시 워크스페이스 내부 크레이트 13개 버전이 갱신된 `Cargo.lock`을 함께 커밋했다(외부 의존성 변경 없음).
