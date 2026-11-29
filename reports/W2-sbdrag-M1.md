# W2 보고서 — 스크롤바 끌기: 공용 계약(C0) + Live 칸(M1) (SBDRAG-M1)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w3`
- Branch: `rtt/w2-sbdrag`
- Base: `main` (`ec4f7e6`, SBDRAG C0 `0b25157` 포함)
- M1 code commits:
  - `9064376` — `w2: implement Live pane scrollbar dragging and tests (SBDRAG M1)`
  - `render_translation_scrollbar` helper 추출 커밋 (모든 제품 함수 ≤ 150줄)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w3\target`

---

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (`docs/sbdrag-plan.md` 2·3·4·5장, `docs/tasks/W2-sbdrag.md`)

1. **C0 공용 계약 (`0b25157`, `main` `ec4f7e6` 병합 완료)**:
   - `hit.rs`·`lib.rs`: `ScrollTarget`(8개 variant), `HitTarget::Scrollbar(ScrollTarget)`, `MouseInput::{ScrollbarDragStart, ScrollbarDragMove, ScrollbarDragEnd}`, `MouseTracker` 스크롤바 끌기 상태·분류(드래그 중 휠 무시, 클릭/더블클릭/선택 미생성, 비드래그 휠 유지) 및 단위 테스트.
   - `chrome/mod.rs`: `pub(crate) fn scrollbar_scroll_top(sb_area, total_lines, viewport_h, y) -> usize`(SB-2 공식) 및 단위 테스트 2개.
   - `state/mod.rs`: `modal_allows_target`에 Settings 스크롤바 허용, `handle_mouse`에 `ScrollbarDragMove | ScrollbarDragEnd` 및 `HitTarget::Scrollbar` 화면별 라우팅 연결.
2. **M1 Live 칸 스크롤바 히트 등록·끌기·휠 (`SB-1`~`SB-6`, `SB-8`)**:
   - **히트 등록 (`SB-1`)**:
     - 번역 칸(`screens/live/render.rs`, 일반·대화 두 경로 + `chrome/mod.rs` 프레임 없는 경로): 내용이 칸보다 길면(`total_lines > viewport_h`) 따라가는 중(`is_following()`)에도 `HitTarget::Scrollbar(ScrollTarget::Translation)`을 등록하고 `state.live.sb_translation`에 사각형을 기록. 막대 그리기는 `!state.is_following()` 조건 그대로 유지(`SB-8`).
     - 키 포인트·요약 칸(`screens/live/notes.rs`, 비분할 키 포인트·분할 키 포인트·분할 요약 3곳): 각자 `total_lines > list_h`일 때 `HitTarget::Scrollbar(ScrollTarget::Keynotes | Summary)` 등록 및 `sb_keynotes`/`sb_summary` 기록.
     - Say 목록(`screens/live/say.rs`): `total_lines > list_h`일 때 `HitTarget::Scrollbar(ScrollTarget::SayList)` 등록 및 `sb_say` 기록.
     - 겹침 우선순위: 각 칸 대상(`LivePane`, `NotesPane`, `SummaryPane`, `SayPane`) 뒤, `HitTarget::Splitter(...)` 앞에 등록되어 칸 위에서는 스크롤바가, 경계선 위에서는 `Splitter`가 이김.
   - **끌기 처리 (`SB-2`~`SB-5`)**:
     - `screens/live/mouse.rs`의 `mouse_live_scrollbar`·`apply_live_scrollbar_drag`가 공용 `scrollbar_scroll_top`으로 목표 줄을 계산하고, 기존 스크롤 함수(`scroll_up_live`, `scroll_down`, `notes_scroll_up/down`, `summary_scroll_up/down`, `say_scroll_up/down`)로 차이만큼 이동(`scroll_top` 직접 대입 없음).
     - 번역 칸 맨 끝 도달 시 자동 따라가기 복귀, 맨 위 도달 시 `scroll_up_live(1)` 경로로 옛 기록 요청(`LoadOlderHistory`) 1회 발행 및 기존 중복 방지 유지.
     - 기존 선택·초점을 건드리지 않음(`SB-5`), 포인터가 칸 밖으로 나가도 `y`만 사용해 계속 추적(`SB-3`), 드래그 중 휠 무시(`C0-2`).
   - **스크롤바 위 휠 (`SB-6`)**:
     - `mouse_live_wheel`에 `HitTarget::Scrollbar(Translation | Keynotes | Summary | SayList)` 분기 추가(번역 위 휠은 `scroll_up_live(WHEEL_STEP)`).
   - **문서 (`README.md`)**: `## Mouse` 절에 스크롤바 눌러 끌기 안내 1문장 추가.
   - **바뀐 함수 목록**:
     - `crates/rtt-tui/src/chrome/mod.rs`: `render_framed_live`, `render_frameless_live`, `scrollbar_scroll_top` (`dead_code` 허용 제거)
     - `crates/rtt-tui/src/screens/live/mod.rs`: `LiveScreen` (`active_scrollbar_drag`, `sb_translation`, `sb_keynotes`, `sb_summary`, `sb_say` 추가), `TuiState::clear_live_scrollbar_rects`
     - `crates/rtt-tui/src/screens/live/render.rs`: `render_translation_scrollbar` (신규), `render_dialogue_history` (136줄), `render_history` (142줄)
     - `crates/rtt-tui/src/screens/live/notes.rs`: `render_notes_content`, `render_split_keynotes_pane`, `render_split_summary_pane`
     - `crates/rtt-tui/src/screens/live/say.rs`: `render_say_content`
     - `crates/rtt-tui/src/screens/live/mouse.rs`: `mouse_live` (116줄), `mouse_live_wheel`, `mouse_live_scrollbar` (신규), `apply_live_scrollbar_drag` (신규), `is_scrollbar_mouse_input` (신규)

### 미완료 / 범위 외 항목

- W3 몫(`Sessions`, `Player`, `Settings` 팝업·드롭다운·목록)은 W3 브랜치에서 별도 진행.
- 실제 Windows Terminal에서의 육안 확인 및 릴리스 빌드·설치·스모크는 오케스트레이터/사용자 단계.

---

## 2. 실행한 명령과 결과

### `pwsh -NoProfile -File scripts/check.ps1`

```text
[1/6] cargo fmt --check          -> OK
[2/6] cargo clippy --workspace --all-targets -- -D warnings -> OK
[3/6] cargo test --workspace     -> OK (770 passed, 0 failed, 17 ignored; 88 suites; sbdrag_live_tests.rs 9/9 passed)
[4/6] node scripts/sync-version.mjs --check -> sync-version: OK (0.11.0)
[5/6] node scripts/check-hangul.mjs         -> check-hangul: OK (no Hangul in 159 files)
[6/6] node scripts/check-deps.mjs           -> check-deps: OK
ALL CHECKS PASSED
```

*(보고서 커밋 및 최종 `git merge main` 직후에도 `scripts/check.ps1`을 다시 실행해 통과 확인.)*

---

## 3. 수용 기준 체크표, 새 테스트 목록, 120×30 캡처

### 수용 기준 체크표

| 항목 | 기준 (`docs/sbdrag-plan.md` 2·3·5장) | 결과 |
| --- | --- | --- |
| SB-1 | Live 4개 칸(+ frameless) 오버플로 시 `HitTarget::Scrollbar` 등록, 번역 칸은 따라가기 중에도 등록, 칸 < 스크롤바 < 경계선 우선순위 | 충족 (`sb1`, `sb4`, `sb8`, `sb9`) |
| SB-2 | 누르면 공용 `scrollbar_scroll_top` 공식 위치로 즉시 이동, 끌면 포인터 `y` 추적, 막대 포인터 ±1행 | 충족 (`sb1`, `sb4`) |
| SB-3 | 포인터가 스크롤바·칸 밖으로 나가도 `y` 추적, 뗌으로 종료, 저장 없음 | 충족 (`sb5`) |
| SB-4 | 기존 스크롤 함수로 차이만큼 이동(`scroll_top` 직접 대입 없음): 끝→따라가기, 위→옛 기록 1회 요청, 요약 독립, 선택 유지 | 충족 (`sb2`, `sb3`, `sb4`, `sb6`) |
| SB-5 | 선택 미생성·미삭제, 초점 유지, 더블클릭 특수 동작 없음 | 충족 (`sb6`, `hit.rs` 단위 테스트) |
| SB-6 | 비드래그 상태에서 스크롤바 위 휠은 해당 칸 휠과 동일 | 충족 (`sb7`) |
| SB-8 | 그리는 모양·색·노출 조건 무변경(기존 캡처·테스트 diff = 0) | 충족 |
| 공통 | 프레임당 할당 0(Copy `Option<Rect>`/`Option<ScrollTarget>`만), 수정 제품 함수 전부 ≤ 150줄(`render_history` 142줄, `render_dialogue_history` 136줄, `mouse_live` 116줄), 신규 `too_many_arguments` 0건 | 충족 |

### 새 테스트 (`crates/rtt-tui/tests/sbdrag_live_tests.rs`, 9개)

1. `sb1_translation_follow_press_bottom_drag_up_updates_scroll_top_and_thumb` — 번역 칸 따라가기 중 막대 숨김 확인 → 스크롤바 열 맨 아래 누름 후 중간 행으로 끌기 → 따라가기 해제, `scroll_top` 공식 일치, 재렌더 막대가 포인터 행 ±1에 위치.
2. `sb2_translation_drag_to_bottom_resumes_follow` — 위로 이동 후 맨 끝까지 내려 따라가기(`is_following()`) 복귀 확인.
3. `sb3_translation_drag_to_top_requests_older_history_once` — 맨 위에 닿을 때 `UiCommand::LoadOlderHistory` 1회 발행, 계속 맨 위/바깥으로 끌어도 중복 요청 없음.
4. `sb4_keynotes_summary_and_say_scrollbars_drag_independently` — 키 포인트·요약(키 포인트 `scroll_top`/`follow` 불변)·Say 목록 각각 누름·끌기·끝 이동 독립 동작.
5. `sb5_drag_outside_scrollbar_and_pane_still_follows_y` — 번역 스크롤바를 누른 채 오른쪽 노트 칸(`x=115`)·왼쪽 화면 끝(`x=0, y=29`)으로 끌어도 `y`를 따라 스크롤·클램프.
6. `sb6_scrollbar_drag_preserves_existing_selection_and_focus` — 번역 선택 존재 + `LiveFocus::Notes` 상태에서 요약 스크롤바 누름·끌기·뗌 후에도 선택과 초점이 그대로 유지.
7. `sb7_wheel_during_scrollbar_drag_is_discarded_and_idle_wheel_scrolls_pane` — 끌기 중 위/아래 휠 무시 확인 + 뗌 후 스크롤바 위 휠이 `WHEEL_STEP` 스크롤(`SB-6`).
8. `sb8_splitter_column_still_drags_splitter_and_not_scrollbar` — 번역 스크롤바 바로 옆 `Splitter::NotesWidth` 열은 경계선으로 해석되어 크기 조절만 수행(스크롤·따라가기 무변경).
9. `sb9_frameless_live_registers_and_drags_translation_scrollbar` — 프레임 없는 좁은 화면(`36×9`)에서도 번역 스크롤바 등록·끌기 동작 확인.

### 120×30 캡처 (번역 칸 따라가기 중 스크롤바 맨 아래에서 중간 행 `y=10`으로 끈 직후)

```text
╭ Live · Sessions ────────────────────────────────────────────────────────────────────────────────────────── Settings ─╮
│ Translated line 13 body                                              │ RTT 2026-11-29 14:00 · 60 lines               │
│ English sentence 13 content                                          │                                 Saved locally │
│                                                                      │                                               │
│ Translated line 14 body                                              │ 14:50  Keypoint 18: notes detail item.        │
│ English sentence 14 content                                          │ 14:51  Keypoint 19: notes detail item.        │
│                                                                      │ 14:52  Keypoint 20: notes detail item.        │
│ Translated line 15 body                                              │ 14:53  Keypoint 21: notes detail item.        │
│ English sentence 15 content                                          │ 14:54  Keypoint 22: notes detail item.        │
│                                                                     ││ 14:55  Keypoint 23: notes detail item.       ││
│ Translated line 16 body                                             ││ 14:56  Keypoint 24: notes detail item.       ││
│ English sentence 16 content                                         ││ Summary · 14:47 ───────────────────────────── │
│                                                                     ││                                               │
│ Translated line 17 body                                              │ Overview                                     ││
│ English sentence 17 content                                          │ Top summary line for scrollbar drag.         ││
│                                                                      │                                               │
│ Translated line 18 body                                              │ Decisions                                     │
│ English sentence 18 content                                          │ - Decision 01: summary detail line 01.        │
│                                                                      │ - Decision 02: summary detail line 02.        │
│ Translated line 19 body                                              │ - Decision 03: summary detail line 03.        │
│ English sentence 19 content                                          │ - Decision 04: summary detail line 04.        │
│─ Say · Korean → English ─────────────────────────────────────────────────────────────────────────────────────────────│
│ Say translated 12 line                                                                                               │
│ Say source 13                                                                                                        │
│ Say translated 13 line                                                                                               │
│ Say source 14                                                                                                        │
│ Say translated 14 line                                                                                              ││
│ i  Type what you want to say in Korean, Enter to translate                                                           │
╰─────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes ─╯
                                                                                 Translate English→Korean · Today $0.00
```

---

## 4. 남은 위험, 가정, 막힌 점

- **남은 위험 / 가정**: 실제 Windows Terminal 마우스 드래그 체감은 창 실행 금지 규칙상 자동 테스트로만 검증했으므로 오케스트레이터/사용자 육안 확인 필요.
- **막힌 점**: 없음.

---

## 5. 다음 단계 / 병합 참고

- 브랜치 `rtt/w2-sbdrag`의 M1 변경은 W2 소유 파일(`chrome/mod.rs`, `screens/live/*`, `tests/sbdrag_live_tests.rs`, `README.md`, `reports/W2-sbdrag-M1.md`)에만 국한되어 있으며 `state/mod.rs`는 C0 이후 추가 수정이 없어 W3 M1과의 병합 충돌이 없음.
