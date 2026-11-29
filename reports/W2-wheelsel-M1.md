# W2 보고서 — 선택 중 휠 스크롤 (WHEELSEL-M1)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w3`
- Branch: `rtt/w2-wheelsel`
- Base: `main` (`9168b61`)
- M1 code commit: `11a0f39` — `w2: support mouse wheel scrolling during drag selection (WHEELSEL M1)`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w3\target`

---

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (`docs/wheelsel-plan.md` 2·3·5장, `docs/tasks/W2-wheelsel.md`)

1. **C-1에서 고른 방식 — `MouseInput::SelectWheel` 새 variant 추가 (`crates/rtt-tui/src/hit.rs`)**
   - `MouseInput::SelectWheel { target: HitTarget, start: Option<(u16, u16)>, down: bool, x: u16, y: u16 }`를 추가하고, `MouseInput::target()`이 `Some(target)`을 돌려주도록 연결함.
   - **선택 근거**:
     - `state/mod.rs`를 전혀 고치지 않고(소유 범위 준수) 기존 모달 가드(`modal_allows_target(target)`)와 선택 유지 경로(`clear_selection` 미호출, `MouseInput::Wheel`의 `LivePane` 단축 분기 우회)를 그대로 타며 `self.mouse_live(input, now)`로 바로 전달됨.
     - `WS-1`(이미 선택 진행 중: `start: None`)과 `WS-3`(버튼만 누른 직후 첫 휠: `start: Some((anchor_x, anchor_y))`)을 단일 variant로 깔끔하게 표현하며, `MouseTracker::classify`가 `pending_select.active == false`일 때 `map.hit(ev.column, ev.row) == Some(sel.target)`인 경우에만 `sel.active = true` 및 `last_click = None`으로 전이함. 다른 칸 위에서 휠이 들어온 미종료 `pending_select`는 정리한 뒤 일반 `MouseInput::Wheel`로 처리해 기존 테스트(`Down` 후 `Up` 없이 다른 칸 휠)와 실제 터미널의 `Up` 유실 상황 모두 안전하게 보존함.
     - `active_drag.is_some()` 분기를 `pending_select` 검사보다 앞에 두어 스플리터 드래그 중 휠 무시(`WS-5`)를 그대로 유지함.
2. **선택 중 휠 스크롤 및 head 재계산 (`crates/rtt-tui/src/screens/live/mouse.rs`)**
   - `WS-1`: `SelectWheel` 수신 시 선택이 시작된 칸(`sel.pane` 또는 `target`)만 `WHEEL_STEP`(3줄)만큼 스크롤하고, 새 `scroll_top`을 캐시된 `viewport.scroll_top`에 반영한 뒤 `(x, y)`를 `viewport.map_point(total_lines, x, y)`로 다시 매핑해 `selection.head`만 갱신(`anchor` 고정).
   - `WS-2`: `Translation`, `Notes`(키 포인트), `Summary`(요약), `Say` 4개 칸 모두 공통 helper(`scroll_pane_lines`, `pane_scroll_top`, `wheel_scroll_and_map_selection_point`)로 동일 경로 처리. 요약 칸 선택 중 휠은 요약만 스크롤하고 키 포인트 스크롤·follow를 건드리지 않음.
   - `WS-3`: `start: Some((ax, ay))`일 때 스크롤 **이전** `viewport`로 `anchor`를 먼저 계산한 뒤 스크롤하고, 스크롤 **이후** `viewport`로 `head`를 계산해 `Selection { pane, anchor, head }`를 시작(`dragging = true`).
   - `WS-4`: 칸 맨 위/맨 아래에서 더 스크롤되지 않을 때도 `viewport.map_point`로 `head`를 다시 계산하며, `changed = scrolled || sel.head != head`를 돌려주어 변화가 없으면 `(false, TuiAction::None)` 반환.
   - `WS-6` / `WS-7`: 선택 중이 아닌 휠(`MouseInput::Wheel`)과 경계 밖 드래그 스크롤(`scroll_and_map_selection_point`, 1줄 단위) 경로는 기존 동작 그대로 유지(내부 4칸 분기만 `scroll_pane_lines`·`pane_scroll_top`으로 공유).
3. **바뀐 함수 목록**
   - `crates/rtt-tui/src/hit.rs`:
     - `MouseInput` (`SelectWheel` variant 추가)
     - `MouseInput::target` (`SelectWheel` → `Some(target)` 추가)
     - `MouseTracker::classify` (`ScrollUp | ScrollDown` 분기 통합 및 `pending_select` 기반 `SelectWheel` 발행)
   - `crates/rtt-tui/src/screens/live/mouse.rs`:
     - `TuiState::mouse_live` (`MouseInput::SelectWheel` 분기 추가)
     - `TuiState::mouse_live_select_wheel` (신규 — `WS-1`..`WS-4` 처리)
     - `TuiState::scroll_pane_lines` (신규 — 4개 `SelectablePane` 공통 스크롤 실행)
     - `TuiState::pane_scroll_top` (신규 — 4개 `SelectablePane` 현재 `scroll_top` 조회)
     - `TuiState::wheel_scroll_and_map_selection_point` (신규 — `WHEEL_STEP` 스크롤 + 캐시 `viewport.scroll_top` 동기화 + `map_point`)
     - `TuiState::scroll_and_map_selection_point` (기존 1줄 경계 드래그가 `scroll_pane_lines`/`pane_scroll_top` 재사용하도록 정리)
     - `is_selection_mouse_input` (`MouseInput::SelectWheel` 포함)
4. **새 테스트 (`crates/rtt-tui/tests/wheelsel_tests.rs`, 7개)** 및 **문서 (`README.md`)**
   - `docs/wheelsel-plan.md` 5장의 7개 테스트 전부 신규 추가.
   - `README.md` `## Selecting and copying` 절에 한 문장 추가("You can also roll the mouse wheel while holding the left button to scroll the selected pane and extend the selection across off-screen lines.").
   - 기존 테스트 및 캡처 파일 변경 0건.

### 미완료 / 범위 외 항목

- 실제 Windows Terminal 환경에서 왼쪽 버튼을 누른 채 마우스 휠을 굴릴 때의 실제 터미널 입력 시퀀스 육안 확인(규칙상 창 띄우기 금지로 오케스트레이터/사용자 수동 확인 항목).
- 릴리스 빌드·패키징·설치·게시(`npm publish` 등 범위 외).

---

## 2. 실행한 명령과 결과

### `pwsh -NoProfile -File scripts/check.ps1` (커밋 `11a0f39` 기준)

```text
[1/6] cargo fmt --check          -> OK
[2/6] cargo clippy --workspace --all-targets -- -D warnings -> OK
[3/6] cargo test --workspace     -> OK (758 passed, 0 failed, 17 ignored; 87 suites; wheelsel_tests.rs 7/7 passed)
[4/6] node scripts/sync-version.mjs --check -> sync-version: OK (0.11.0)
[5/6] node scripts/check-hangul.mjs         -> check-hangul: OK (no Hangul in 159 files)
[6/6] node scripts/check-deps.mjs           -> check-deps: OK
ALL CHECKS PASSED
```

*(이 보고서 커밋 후에도 동일하게 `scripts/check.ps1`을 다시 실행해 통과 확인.)*

---

## 3. 수용 기준 체크표, 새 테스트 목록, 할당 없음 근거

### 수용 기준 체크표

| 항목 | 기준 (`docs/wheelsel-plan.md` 2·3·4·5장) | 결과 |
| --- | --- | --- |
| WS-1 | 선택 중 휠 → 선택 시작 칸만 `WHEEL_STEP`(3줄) 스크롤, `anchor` 고정, `head` 재계산, 커서 밖에서도 동일 | 충족 (`ws1`, `ws3`) |
| WS-2 | 번역·키 포인트·요약·Say 4개 칸 동일 동작, 요약 선택 시 키 포인트 미스크롤 | 충족 (`ws1`, `ws2`) |
| WS-3 | 누름 → 드래그 없이 휠 → 뗌 시 스크롤 전 위치가 `anchor`, 스크롤 후 위치가 `head` | 충족 (`ws4`) |
| WS-4 | 칸 맨 위/맨 아래에서 스크롤 불가 시 `head` 재계산, 변화 없으면 `changed = false` | 충족 (`ws5`) |
| WS-5 | 스플리터 드래그 중 휠 무시(크기·스크롤·선택 무변경, `changed = false`) | 충족 (`ws6`) |
| WS-6 | 선택 중이 아닐 때 휠은 기존과 동일(커서 아래 칸 스크롤, 선택 미생성) | 충족 (`ws7`) |
| WS-7 | 경계 밖 드래그 1줄 자동 스크롤 경로 기존 동작 유지 | 충족 (기존 테스트 전부 무변경 통과) |
| C-1 | `hit.rs`·`mouse.rs` 소유 범위 내 처리(`state/mod.rs` 무변경) | 충족 |
| C-2 | 포인터가 칸 밖에 있어도 `viewport.map_point`가 칸 경계로 클램프 | 충족 (`ws3`) |
| C-3 | 선택 중 휠 경로 및 렌더 캐시 힙 재할당 없음 | 충족 (아래 근거 및 `ws1` 포인터 불변 단언) |
| C-4 | 기존 테스트·캡처 diff = 0 | 충족 (`git diff` 4개 파일: `hit.rs`, `mouse.rs`, `wheelsel_tests.rs`, `README.md`) |
| 코드 품질 | 수정 함수 길이 ≤ 150줄(`hit.rs::classify` 141줄, `mouse.rs::mouse_live` 113줄), 신규 `too_many_arguments` 0건 | 충족 |

### 새 테스트 (`crates/rtt-tui/tests/wheelsel_tests.rs`)

1. `ws1_translation_drag_select_wheel_up_twice_extends_across_offscreen_lines` — 번역 칸 드래그 시작 → 휠 위 2회(6줄) → 추가 휠로 anchor 화면 밖 이동 → 렌더 후 `SelectableLines` 버퍼 포인터 불변 확인(C-3) → 뗌 + `Ctrl+C` 복사 결과가 화면 밖 줄까지 포함.
2. `ws2_keynotes_summary_and_say_wheel_select_independently` — 키 포인트(요약 미혼합·미스크롤), 요약(키 포인트 `scroll_top`·`follow` 불변), Say 목록 각 칸에서 드래그 + 휠 2회(6줄) 독립 동작.
3. `ws3_wheel_with_pointer_over_another_pane_scrolls_only_selected_pane` — 요약 칸 선택 중 포인터를 번역 칸 위로 옮겨 휠을 굴려도 요약 칸만 스크롤되고 번역·키 포인트는 정지.
4. `ws4_press_wheel_release_without_drag_starts_selection_from_prescroll_anchor` — 요약 칸(맨 위 → 아래 휠) 및 번역 칸(맨 아래 → 위 휠)에서 드래그 없이 `Down` → `Scroll` → `Up` 시 스크롤 전 좌표가 `anchor`로 잡히고 기대 범위가 선택됨.
5. `ws5_wheel_at_pane_edges_does_not_scroll_and_only_dirties_when_head_moves` — 요약 맨 위에서 위 휠(동일 포인터 → `(false, None)`, 열 이동 → `(true, None)` 및 `head.1` 갱신), 번역 맨 아래에서 아래 휠 → `(false, None)`.
6. `ws6_wheel_during_splitter_drag_is_ignored` — `Splitter::SummaryHeight` 드래그 중 위/아래 휠 모두 `(false, None)`이며 칸 크기·스크롤·선택 변화 없음.
7. `ws7_wheel_without_selection_scrolls_pane_under_pointer_without_selecting` — 선택 중이 아닐 때 번역·요약 위 휠이 각 칸만 3줄 스크롤하고 `selection == None` 유지.

### 할당 없음 근거 (C-3)

1. **이벤트 분류·처리 경로**: `MouseInput::SelectWheel`은 `Copy` 스칼라 필드(`HitTarget`, `Option<(u16, u16)>`, `bool`, `u16`, `u16`)만으로 구성된 enum variant이며, `MouseTracker::classify`, `mouse_live_select_wheel`, `scroll_pane_lines`, `pane_scroll_top`, `wheel_scroll_and_map_selection_point`는 모두 정수 산술과 기존 필드 제자리 갱신(`scroll_top`, `selection`, `dragging`)만 수행해 힙 할당이 0회임.
2. **후속 렌더 프레임의 선택 줄 캐시**: `SelectableLines` 캐시(`PaneSelectionCache`)는 콘텐츠와 표시 폭 지문(fingerprint)만 비교하고 `scroll_top` 변경 시 무효화하지 않으므로, 휠 스크롤로 화면만 이동할 때 `SelectableLines`의 `Vec`이 재구축·재할당되지 않음. 이를 `ws1_translation_drag_select_wheel_up_twice_extends_across_offscreen_lines`에서 스크롤 전·후 `pane_selectable_lines(SelectablePane::Translation).as_slice().as_ptr()` 동일성으로 직접 검증함.

---

## 4. 남은 위험, 가정, 막힌 점

- **남은 위험 / 환경 가정**: 일부 터미널 에뮬레이터나 Windows 호스트 마우스 드라이버는 마우스 왼쪽 버튼을 누른 상태에서 휠 이벤트를 앱으로 전달하거나 생략하는 동작이 다를 수 있음. Crossterm이 `MouseEventKind::ScrollUp`/`ScrollDown`을 전달하는 모든 환경에서 본 구현이 동작하며, 실제 Windows Terminal 화면에서의 체감 확인은 오케스트레이터/사용자 수동 확인이 필요함.
- **막힌 점**: 없음.

---

## 5. 다음 단계 / 병합 참고

- 브랜치 `rtt/w2-wheelsel`은 `main`(`9168b61`) 위에서 바로 fast-forward 가능하며 충돌 없음.
- 변경 파일은 소유 범위 내 5개(`crates/rtt-tui/src/hit.rs`, `crates/rtt-tui/src/screens/live/mouse.rs`, `crates/rtt-tui/tests/wheelsel_tests.rs`, `README.md`, `reports/W2-wheelsel-M1.md`)뿐임.
