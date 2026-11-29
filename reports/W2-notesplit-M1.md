# W2 보고서 — 노트 칸 나누기 그리기·스크롤·초점·선택 (NSPLIT-M1)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w3`
- Branch: `rtt/w2-notesplit`
- Base: `main` (`a2d2631`, W1 `NSPLIT C0+M1` `89bebaf` + W3 `SETPOP M1` `a2d2631` 포함)
- M1 code commits:
  - `4c2d513` — `w2: implement notesplit rendering, focus, scroll, selection, and tests (NSPLIT M1)`
  - `c42efe9` — `w2: extract helpers in keys.rs and mouse.rs to keep functions <= 150 lines`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w3\target`

---

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (`docs/notesplit-plan.md` 3.4, 4장 W2 M1, 5장, 6장 W2)

1. **분할 그리기 (`crates/rtt-tui/src/screens/live/notes.rs`)**:
   - `NotesSplit.summary == None` 경로: 기존 단일 목록 그리기·`notes_scroll_top`/`notes_follow`·`sync_notes_selectable_lines` 경로를 그대로 유지하고(`summary_pane_rendered = false`, `summary_scroll_metrics(0, 0)`만 동기화), 요약 `Idle` 화면은 한 글자도 바꾸지 않음.
   - `NotesSplit.summary == Some(summary_rect)` 경로:
     - 넓은 화면(위/아래): 키 포인트 칸(`keynotes` — 머리말 + `build_notes_keynotes_lines`만, 기존 `notes_scroll_top`/`notes_follow` 유지), 요약 칸(`summary` — 첫 줄이 경계 줄 `Summary · HH:MM ───` / `Writing summary… ───` / `Summary ───`, 아래에 마크다운·실패 위험색·브리프 검토 상태 줄, 새 `summary_scroll_top`으로 독립 스크롤).
     - 좁은 화면(좌/우): `notes_split.splitter`(`Splitter::SummaryWidth`) 좌표에 세로 `│` 열을 그리고, 왼쪽 키 포인트 칸과 오른쪽 요약 칸(첫 줄에 동일한 요약 머리줄)을 각자 독립 스크롤바로 그림.
     - 이전 노트(`Previous note` 머리말)도 동일한 규칙으로 분할 그리기·초점·스크롤·선택 적용.
     - `summary_rect`를 `HitTarget::SummaryPane`으로 등록(`chrome/mod.rs`의 `HitTarget::NotesPane` 뒤, `HitTarget::Splitter(...)` 앞 순서).
2. **상태·초점·독립 스크롤 (`crates/rtt-tui/src/screens/live/mod.rs`, `screens/live/keys.rs`)**:
   - `LiveScreen`에 `summary_scroll_top`, `summary_viewport_height`, `summary_total_lines`, `summary_pane_rendered`, `last_summary_rect` 추가.
   - `summary_scroll_top`은 맨 위(`0`)에서 시작, 새 요약 완료(`SummaryState::Done`의 `at` 변경)·스트리밍/실패 전환·노트 변경(`id` 변경, 이전 노트→현재 노트 전환) 시 `0`으로 초기화, 스트리밍(`Generating`) 중 추가 청크나 같은 `Done.at`의 새 키 포인트 갱신 시 사용자 스크롤 위치 보존.
   - 초점 이동: 노트 초점에서 요약 칸이 보일 때 `→` → `LiveFocus::Summary`(반복 `→` 유지), 요약 초점에서 `←` → `LiveFocus::Notes` → `←` → `LiveFocus::Translation`. 요약 칸이 사라지면(요약 `Idle` 전환 또는 좁은 창 분할 불가) `LiveFocus::Notes`로, 노트 칸 전체가 숨겨지면 `LiveFocus::Translation`으로 복귀.
   - 초점 표시: 요약 초점 시 요약 머리줄 문구를 `theme.primary_bold()`로 강조(비초점 `theme.muted()`), 키 포인트/이전 노트 초점 시 기존 노트 칸 초점 표시 규칙 적용.
   - 요약 초점 시 `↑`/`↓`/`PgUp`/`PgDn`/`Home`/`End`는 요약 칸만 스크롤.
3. **마우스 휠·클릭·칸별 선택 (`crates/rtt-tui/src/screens/live/mouse.rs`, `selection.rs`, 승인된 C-CCR 최소 변경 `hit.rs`·`state/mod.rs`)**:
   - 휠: `HitTarget::NotesPane`은 키 포인트만, `HitTarget::SummaryPane`은 요약만 커서 아래 칸 기준으로 초점 변경 없이 스크롤(`WHEEL_STEP = 3`).
   - 클릭: 키 포인트 영역은 `LiveFocus::Notes`, 요약 영역은 `LiveFocus::Summary` 초점 전환.
   - 선택: 요약 본문은 `SelectablePane::Summary`(경계/머리줄과 여백 제외), 분할 시 키 포인트 선택 줄(`sync_notes_keynotes_selectable_lines`)은 키 포인트 줄만 포함. 드래그가 칸 경계를 넘어도 해당 칸에 고정·클램프되며, 드래그-스크롤 시 요약 칸은 `summary_scroll_up/down(1)` 호출. 캐시 fingerprint로 내용·폭 미변경 프레임 재할당 없음.
4. **승인된 C-CCR 최소 변경 줄**:
   - `crates/rtt-tui/src/hit.rs`:
     - L30–L31: `HitTarget::SummaryPane` variant 추가(문서 주석 포함 2줄).
     - L218–L222: `is_selectable_target`에 `HitTarget::SummaryPane` 갈래 추가.
   - `crates/rtt-tui/src/state/mod.rs`:
     - L745: `handle_mouse` 분기에 `| HitTarget::SummaryPane` 1줄 추가.
5. **사전 보고·승인된 기존 요약 테스트·캡처 4건 갱신(단언 삭제 없음)**:
   - `crates/rtt-tui/src/screens/live/notes.rs` — `w1_resume_previous_note_header_captures_120x30_and_80x24`: `120×30` 전체 머리말 단언 유지, `80×24` 좌우 분할(키 포인트 36열)에서 타임스탬프 보존(`Previous note · Nov 28 14:36`) + 분할 요약(`Summary · 14:45`, `Decisions`) 확인 추가.
   - `crates/rtt-tui/tests/notes_ui_tests.rs` — `nt9_and_nu7_notes_and_settings_captures_at_80x24_and_52x16`: Case 5 `80×24` 초기 화면에서 `Summary · 14:47`·`Overview` 확인 후 `summary_scroll_end()` + `summary_scroll_up(2)` 스크롤 뒤 `Action items` 단언 유지.
   - `crates/rtt-tui/tests/review_ui_tests.rs` — `rt7_notes_pane_review_status_lines_rv1_through_rv7`: `80×24` 하단 힌트 단언은 초기 화면 유지, `summary_scroll_end()` 후 오른쪽 요약 열(41..78)에서 브리프 검토 7종 문구 단언 유지.
   - `reports/W3-review-captures.md` (`rt7_captures_80x24_and_52x16_match_report`): 섹션 1·2의 `80×24` 요약 있는 Live 캡처 2개만 새 분할 배치로 갱신(`52×16` 및 섹션 3~5 Settings 캡처 무변경).

### 바뀐 함수 목록

| 파일 | 추가/변경 함수 |
|---|---|
| `crates/rtt-tui/src/screens/live/notes.rs` | `subpane_text_rect`, `subpane_sb_rect`, `NotesRenderSnapshot::capture`, `render_notes_content`, `render_notes_split_content`, `render_split_keynotes_pane`, `render_split_summary_pane`, `render_summary_header`, `build_summary_body_lines`, `render_previous_note_header` |
| `crates/rtt-tui/src/screens/live/mod.rs` | `LiveScreen::new`, `TuiState::{set_notes_pane, is_summary_pane_visible, set_notes_pane_rendered, set_summary_pane_rendered, live_focus, set_live_focus, toggle_notes_pane, summary_scroll_top, apply_update, normalize_summary_focus_after_update, apply_notes_update, sync_summary_scroll_metrics, summary_scroll_home, summary_scroll_end, summary_scroll_up, summary_scroll_down}` |
| `crates/rtt-tui/src/screens/live/keys.rs` | `perform`, `perform_live_focus`, `perform_live_scroll_up`, `perform_live_scroll_down`, `perform_live_scroll_end` |
| `crates/rtt-tui/src/screens/live/mouse.rs` | `TuiState::{mouse_live, mouse_live_wheel, mouse_live_selection, scroll_and_map_selection_point, point_in_summary_pane, selectable_pane_for_target}` |
| `crates/rtt-tui/src/selection.rs` | `hash_summary_and_review`, `notes_fingerprint`, `summary_fingerprint`, `sync_notes_selectable_lines`, `sync_notes_keynotes_selectable_lines`, `sync_notes_selectable_inner`, `sync_summary_selectable_lines`, `fill_notes_keynotes_selectable_lines`, `fill_summary_body_selectable` |
| `crates/rtt-tui/src/hit.rs` (C-CCR 승인) | `HitTarget::SummaryPane`, `is_selectable_target` |
| `crates/rtt-tui/src/state/mod.rs` (C-CCR 승인) | `TuiState::handle_mouse` (1줄) |

### 미완료 / 미검증 항목

- 실제 창/TTY·장치·라이브 캡션·LLM·노트 CLI 실행, 릴리스 빌드/`npm-smoke`/설치/게시: **미검증**(지시서 금지 / 오케스트레이터 단계).

---

## 2. `scripts/check.ps1` 실행 결과

코드 커밋 `c42efe9` (`main` `a2d2631` 반영 후) 기준 `pwsh -NoProfile -File scripts/check.ps1`:

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Checking rtt-tui v0.11.0 (C:\Users\user\source\RTT\.worktrees\w3\crates\rtt-tui)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 4.43s
==> cargo test --workspace
    Total: 751 passed, 0 failed, 17 ignored
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.11.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 159 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

---

## 3. 인수 기준별 통과 여부와 측정값

### 3.1 수용 기준 요약

| 기준 | 결과 | 측정값 / 근거 |
|---|---|---|
| 단계별 커밋 및 `scripts/check.ps1` 통과 | **통과** | `4c2d513`, `c42efe9` 모두 `check.ps1` 전체 통과 (`751 passed, 0 failed, 17 ignored`, 신규 +7건) |
| 제품 함수 ≤ 150줄 / `too_many_arguments` 신규 0건 | **통과** | 최대 변경 함수 길이: `render_notes_content` 122줄, `mouse_live` 113줄, `render_split_keynotes_pane` 98줄, `perform` 88줄; `#[allow(clippy::too_many_arguments)]` 신규 0건(`NotesSelectableParams` 구조체 사용) |
| 요약 Idle 기존 캡처·동작 무변경 | **통과** | 기존 요약 Idle 테스트 전량 무변경 통과 + `w2_idle_summary_stays_unsplit_with_no_summary_focus_or_splitter` 통과 |
| 독립 스크롤(따라가기·맨 위 시작·Done `at` 초기화·스트리밍·노트 전환) | **통과** | `w2_independent_scroll_follow_streaming_done_reset_and_note_switch` 통과 |
| 초점 `→`/`←` 이동·볼드 표시·사라짐 복귀 | **통과** | `w2_focus_navigation_bold_headers_and_fallback_when_summary_disappears` 통과 |
| 휠·클릭 칸별 분기 | **통과** | `w2_mouse_wheel_and_click_target_keynotes_and_summary_independently` (`120×30`·`80×24`) 통과 |
| 칸별 선택·경계 줄 제외·재할당 0건 | **통과** | `w2_selection_stays_within_subpane_excludes_summary_divider_and_reuses_cache` 통과(포인터 동일성 검증) |
| 이전 노트 분할·전환 초기화 | **통과** | `w2_previous_note_splits_scrolls_focuses_selects_and_resets_on_current_note` 통과 |

### 3.2 새 테스트 목록 (`crates/rtt-tui/tests/notesplit_ui_tests.rs`, +7건)

1. `w2_idle_summary_stays_unsplit_with_no_summary_focus_or_splitter` — 요약/브리프 `Idle` 시 `120×30`·`80×24` 분할 없음, 요약 히트타깃/분할선 미등록, `→` 반복 시 `Notes` 유지 검증.
2. `w2_independent_scroll_follow_streaming_done_reset_and_note_switch` — 키 포인트 하단 따라가기 + 요약 상단 시작(`0`), 각 칸 독립 스크롤(`↓`/`PgDn`/`End`/`Home`), 같은 `Done.at`의 새 키 포인트 도착 시 요약 스크롤 보존, 스트리밍(`Generating`) 중 사용자 스크롤 보존, 새 `Done.at` 완료 시 요약 `0` 복귀, `Failed` 위험색 표시, `NoteId` 변경 시 양쪽 초기화 검증.
3. `w2_focus_navigation_bold_headers_and_fallback_when_summary_disappears` — `120×30`·`80×24`에서 `Translation ↔ Notes ↔ Summary` 초점 이동 및 볼드 표시 전환, `50×24` 축소(분할 불가) 및 요약 `Idle` 전환 시 `Notes` 복귀, `n`으로 노트 숨김 시 `Translation` 복귀 검증.
4. `w2_mouse_wheel_and_click_target_keynotes_and_summary_independently` — `120×30`·`80×24`에서 `HitTarget::NotesPane`/`HitTarget::SummaryPane`별 휠 스크롤(초점 유지, 반대 칸 불변) 및 클릭 초점 전환 검증.
5. `w2_selection_stays_within_subpane_excludes_summary_divider_and_reuses_cache` — `Notes`/`Summary` `SelectableLines` 캐시 포인터 재사용(프레임당 재할당 0), 분할 시 `Notes` 선택 줄에서 요약 제외, 넓은/좁은 요약 머리줄(경계 줄) 선택 제외, 경계 밖 드래그 클램프·`Ctrl+C` 복사·경계 밖 드래그 1줄 요약 스크롤 검증.
6. `w2_previous_note_splits_scrolls_focuses_selects_and_resets_on_current_note` — 이전 노트(`Previous note`) `120×30`·`80×24` 분할 그리기·초점·스크롤·선택 및 현재 노트 전환 시 양쪽 스크롤·선택 초기화 검증.
7. `w2_notesplit_captures_120x30_and_80x24_with_summary` — 요약 있는 `120×30`·`80×24` 가짜 화면 폭 검증 및 결정론적 캡처 생성.

### 3.3 화면 캡처 (요약 있음, `RTT_PRINT_NOTESPLIT_CAPTURES=1 cargo test -p rtt-tui --test notesplit_ui_tests -- --nocapture`)

#### 120×30 (넓은 화면 — 키 포인트 위 / 요약 아래, 각 칸 스크롤바)

```text
╭ Live · Sessions ────────────────────────────────────────────────────────────────────────────────────────── Settings ─╮
│                                                                      │ RTT 2026-11-27 14:30 · 48 lines               │
│                                                                      │                      Saved to Obsidian · Work │
│                                                                      │                                               │
│                                                                      │ 14:36  Keypoint 04: checkpoint detail agreed. │
│                                                                      │ 14:37  Keypoint 05: checkpoint detail agreed. │
│                                                                      │ 14:38  Keypoint 06: checkpoint detail agreed.││
│                                                                      │ 14:39  Keypoint 07: checkpoint detail agreed.││
│                                                                      │ 14:40  Keypoint 08: checkpoint detail agreed.││
│                                                                      │ 14:41  Keypoint 09: checkpoint detail agreed.││
│ Translated line 01 for split check.                                  │ 14:42  Keypoint 10: checkpoint detail agreed.││
│ English transcript line 01 for split testing.                        │ Summary · 14:47 ───────────────────────────── │
│                                                                      │                                               │
│ Translated line 02 for split check.                                  │ Overview                                     ││
│ English transcript line 02 for split testing.                        │ Top summary paragraph explaining v0.11.0     ││
│                                                                      │ goals.                                       ││
│ Translated line 03 for split check.                                  │                                               │
│ English transcript line 03 for split testing.                        │ Decisions                                     │
│                                                                      │ - Decision 01: finalize deliverable item 01.  │
│ Translated line 04 for split check.                                  │ - Decision 02: finalize deliverable item 02.  │
│ English transcript line 04 for split testing.                        │ - Decision 03: finalize deliverable item 03.  │
│─ Say · Korean → English ─────────────────────────────────────────────────────────────────────────────────────────────│
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ i  Type what you want to say in Korean, Enter to translate                                                           │
╰─────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes ─╯
                                                                                 Translate English→Korean · Today $0.04
```

#### 80×24 (좁은 화면 — 키 포인트 왼쪽 `│` 요약 오른쪽, 각 칸 스크롤바)

```text
╭ Live · Sessions ────────────────────────────────────────────────── Settings ─╮
│                                                                              │
│ Translated line 02 for split check.                                          │
│ English transcript line 02 for split testing.                                │
│                                                                              │
│ Translated line 03 for split check.                                          │
│ English transcript line 03 for split testing.                                │
│                                                                              │
│ Translated line 04 for split check.                                          │
│ English transcript line 04 for split testing.                                │
│─ Notes ──────────────────────────────────────────────────────────────────────│
│ RTT 2026-11-27 14:30 · 48 lines      │ Summary · 14:47 ───────────────────── │
│             Saved to Obsidian · Work │                                       │
│                                      │ Overview                             ││
│ 14:42  Keypoint 10: checkpoint       │ Top summary paragraph explaining      │
│        detail agreed.               ││ v0.11.0 goals.                        │
│─ Say · Korean → English ─────────────────────────────────────────────────────│
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ i  Type what you want to say in Korean, Enter to translate                   │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.04
```

---

## 4. 남은 위험과 가정

- C-CCR 승인으로 추가한 `HitTarget::SummaryPane`은 `render_notes_split_content`에서 `HitTarget::NotesPane` 뒤, `chrome/mod.rs`의 `HitTarget::Splitter(...)` 앞에 등록된다. 따라서 `120×30`에서 요약 첫 줄(`Summary · HH:MM ───`)은 `HitTarget::Splitter(SummaryHeight)`로 히트되어 경계 끌기·더블클릭이 우선하고, 본문 행은 `HitTarget::SummaryPane`으로 히트된다. `80×24`에서는 세로 `│` 열이 `HitTarget::Splitter(SummaryWidth)`로 히트되고, 요약 첫 줄은 `SummaryPane` 영역이지만 `summary_vp.area` 밖이므로 클릭 초점은 동작하되 드래그 선택에서는 제외된다.
- 실제 터미널에서의 마우스 휠·경계 끌기 체감 확인 및 릴리스 빌드/`npm-smoke`/설치는 오케스트레이터 확인 단계(7장) 몫이다.

---

## 5. 다음 단계 / 병합 참고

- 브랜치 `rtt/w2-notesplit`은 최신 `main`(`a2d2631`) 기준 fast-forward 가능 상태이며 `scripts/check.ps1` 전체 통과(`751 passed, 0 failed, 17 ignored`).
- W1(`NSPLIT C0+M1`)과 W3(`SETPOP M1`) 모두 반영 완료되어 오케스트레이터 병합 및 7장 검증을 바로 진행할 수 있다.
