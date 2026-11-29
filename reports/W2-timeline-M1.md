# W2 보고서 — Timeline 막대 (TIMELINE-M1)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w3`
- Branch: `rtt/w2-timeline`
- Base: `main` (`30221ab`, C0 포함; 최종 병합 시 최신 `main` 반영)
- M1 code commits:
  - `99b55f4` — `w2: add pure timeline scale, gap compression, and formatting (TIMELINE M1 step 1)`
  - `2aadc24` — `w2: implement bottom Live timeline bar, click/drag/wheel, and tests (TIMELINE M1)`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w3\target`

---

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (`docs/timeline-plan.md` 3장, `docs/tasks/W2-timeline.md`)

1. **순수 시간 압축·매핑 모듈 (`crates/rtt-tui/src/timeline.rs`, 커밋 `99b55f4`)**:
   - `GAP_THRESHOLD_MS = 10 * 60 * 1_000`(10분 초과 공백만 1칸 `┊`로 압축, `T-3`).
   - `TimelineScale::build(timestamps, track_width)`: 10분 초과 간격을 `┊` 1칸으로 줄이고 남은 칸을 활성 구간 길이에 비례해 최대잔여(Largest Remainder) 방식으로 분배. 트랙 폭이 매우 좁아 `2k - 1 > track_width`이면 작은 간격부터 합쳐 큰 공백(밤사이 등)을 보존.
   - `cell_to_time`, `time_to_cell`, `cell_range_to_time_range`: 모든 활성 칸과 `┊` 공백 칸에 대해 정확한 정수 반올림 칸↔시각 왕복 보장.
   - `format_timeline_start`(`HH:MM` / 다른 날 `Nov 28`, `T-4`), `format_timeline_range`(`14:02–14:35` / 이전 날 / 다일, `T-6`).
2. **배치 (`crates/rtt-tui/src/layout.rs`)**:
   - `TIMELINE_HEIGHT = 1`, `compute_timeline_slice` 추가.
   - `live_layout`이 프레임 있는 Live 안쪽 맨 아래(`Say` 아래) 1줄을 `LiveLayout.timeline`에 배치하고, 높이가 줄어들면 **노트 칸 → timeline → Say** 순서로 숨김(`T-1`).
   - `drag_splitter_pct`도 `compute_timeline_slice`의 `body` 기준으로 계산해 스플리터 끌기 정밀도 일치.
   - 프레임 없는 작은 화면(`chrome::render_frameless_live`)에서는 timeline을 그리지 않음(`T-1`).
3. **그리기·캐시·상호작용 (`crates/rtt-tui/src/screens/live/timeline_bar.rs`, `chrome/mod.rs`, `screens/live/mod.rs`, `screens/live/mouse.rs`, `state/mod.rs`)**:
   - `TimelineCache`: `(rows_version, track_w, offset_secs)` 기준으로 `TimelineScale`·시작 라벨·범위 라벨을 재사용해 정상 프레임당 힙 할당 0회.
   - `render_timeline_bar`: 기록이 없으면 흐린 `─` 한 줄만 표시(클릭 무동작). 기록이 있으면 왼쪽 시작 시각(`09:12` 또는 `Nov 28`), 오른쪽 `now`, 흐린 `─` 트랙, 10분 초과 공백 `┊`, 현재 번역 칸 표시 구간 `━`(`theme.rule()`), 끌거나 고른 구간 `theme.selected()` 표시(`T-4`).
   - `try_handle_timeline_mouse` & `timeline_click_jump`:
     - 클릭(`Down` 후 이동 없이 `Up`, `T-5`): 클릭한 칸 시각에 가장 가까운 기록 줄을 이진 탐색(`closest_row_for_timestamp`)해 기존 스크롤 함수(`scroll_up_live` / `scroll_down`)로 차이만큼 이동(`scroll_top` 직접 대입 없음). 맨 오른쪽(`now`) 클릭 시 따라가기 복귀, 맨 위 도달 시 `LoadOlderHistory` 1회 요청, 기존 선택·초점 보존.
     - 끌기(`Down` → `Drag` → `Up`, `T-6`): 끄는 동안 선택 색 즉시 반영, 떼면 `timeline_range` 확정 후 `now` 앞에 `Shift+F8 Summarize HH:MM–HH:MM · Esc`(좁으면 `Shift+F8 Summarize`) 표시. `Esc` 키 또는 막대 재클릭으로 구간 해제. `Ctrl+L`·`HistoryLoaded` 시 구간 초기화.
     - 휠(`T-7`): `mouse_live_wheel`에 `HitTarget::Timeline` 연결(번역 칸 휠과 동일).
4. **바뀐 함수 목록**:
   - `crates/rtt-tui/src/timeline.rs` (신규): `TimelineScale::{build, cell_to_time, cell_range_to_time_range, time_to_cell, is_gap_col, ...}`, `apportion_widths`, `format_timeline_start`, `format_timeline_range`
   - `crates/rtt-tui/src/lib.rs`: `pub mod timeline;` 및 public re-export
   - `crates/rtt-tui/src/layout.rs`: `live_layout`, `drag_splitter_pct`, `compute_timeline_slice` (신규)
   - `crates/rtt-tui/src/chrome/mod.rs`: `render_framed_live` (timeline 호출 추가)
   - `crates/rtt-tui/src/screens/live/timeline_bar.rs` (신규): `TimelineBarLayout::screen_x_to_col`, `TimelineCache::{ensure_start_label, ensure_scale, range_label, scale}`, `render_timeline_bar` (148줄), `render_timeline_right_side`, `visible_translation_time_range`
   - `crates/rtt-tui/src/screens/live/mod.rs`: `LiveScreen` (`timeline_cache`, `timeline_bar_layout`, `timeline_drag` 추가), `clear_live_scrollbar_rects`, `clear_timeline_range` (신규), `clear_live`, `apply_history_loaded`
   - `crates/rtt-tui/src/screens/live/mouse.rs`: `mouse_live_wheel` (`HitTarget::Timeline` 추가), `try_handle_timeline_mouse` (신규), `timeline_click_jump` (신규), `closest_row_for_timestamp` (신규)
   - `crates/rtt-tui/src/state/mod.rs`: `modal_allows_target` (`pub(crate)`), `handle_mouse` (`try_handle_timeline_mouse` 연결 및 `HitTarget::Timeline` 라우팅), `handle_selection_key` (`Esc` 시 `clear_timeline_range`)
5. **사전 보고·승인된 기존 Live 테스트·캡처 이전 (7개 파일 15건 + `reports/W3-review-captures.md`, 단언 삭제 없음)**:
   - `crates/rtt-tui/src/state/tests.rs` (`r4_3_reserves_blank_row_above_alert_in_framed_and_narrow_layouts_only_when_present`)
   - `crates/rtt-tui/tests/keep_ui_tests.rs` (2건 — 번역 뷰포트 행 `1..13` 비교 + 13행 timeline 라벨 `14:00`/`15:00` → `Nov 28` 별도 단언 추가)
   - `crates/rtt-tui/tests/liveui_m1_tests.rs` (`ut4_layouts_side_by_side_stacked_six_row_rule_and_frameless`)
   - `crates/rtt-tui/tests/notesplit_layout_tests.rs` (`w1_notesplit_boundary_positions_and_drag_math_capture_120x30_and_80x24`)
   - `crates/rtt-tui/tests/say_layout_tests.rs` (`assert_exact_partition`에 `layout.timeline` 포함 등 7건)
   - `crates/rtt-tui/tests/say_ui_tests.rs` (`w3_say_sets_terminal_cursor_position_for_hangul_and_clears_when_unfocused`)
   - `crates/rtt-tui/tests/review_ui_tests.rs` (`inner_collapsed_text` 배경 구분선 트림) + `reports/W3-review-captures.md` (Settings 팝업 내부 무변경, 뒤쪽 Live 배경 1줄 반영).
   - Sessions·Player·Settings 단독 테스트 및 캡처 diff = 0.

### 미완료 / 범위 외 항목

- 4장 요약 칸 팝업·`Action::RangeSummary` 실행·README 갱신은 W3 몫.
- 2차 기능(메모, 키 포인트 점 표시, hover)은 이번 범위 외.

---

## 2. 실행한 명령과 결과

### `pwsh -NoProfile -File scripts/check.ps1`

```text
[1/6] cargo fmt --check          -> OK
[2/6] cargo clippy --workspace --all-targets -- -D warnings -> OK
[3/6] cargo test --workspace     -> OK (신규 timeline.rs 6개 + timeline_tests.rs 5개 포함 전 테스트 통과, 0 failed)
[4/6] node scripts/sync-version.mjs --check -> sync-version: OK (0.11.0)
[5/6] node scripts/check-hangul.mjs         -> check-hangul: OK
[6/6] node scripts/check-deps.mjs           -> check-deps: OK
ALL CHECKS PASSED
```

*(이 보고서 커밋 및 최신 `main` 병합 뒤 최종 `scripts/check.ps1` 재실행 통과 확인.)*

---

## 3. 새 테스트 목록 및 120×30·80×24 캡처

### 새 테스트 (총 11개)

- `crates/rtt-tui/src/timeline.rs` 단위 테스트 (6개):
  1. `empty_or_zero_width_returns_none`
  2. `single_segment_linear_mapping_and_cell_time_roundtrip`
  3. `gap_threshold_is_strictly_greater_than_10_minutes`
  4. `overnight_gap_compresses_to_one_cell_and_active_widths_are_proportional`
  5. `narrow_track_coalesces_smallest_gaps_when_gaps_exceed_width`
  6. `single_caption_maps_all_cells_to_same_timestamp` & `start_and_range_labels_format_same_day_and_multi_day` (총 7개 단위 테스트)
- `crates/rtt-tui/tests/timeline_tests.rs` 통합 테스트 (5개):
  1. `t1_layout_hiding_priority_notes_then_timeline_then_say_and_frameless_absent`
  2. `t2_t3_t4_labels_gap_compression_visible_segment_older_history_and_clear_live`
  3. `t5_click_jumps_now_resumes_follow_top_loads_older_and_preserves_selection_and_focus`
  4. `t6_drag_selects_range_shows_full_and_compact_hints_and_clears_on_esc_or_reclick`
  5. `t7_wheel_over_timeline_scrolls_translation_pane`

### 120×30 캡처 (구간 선택 후 `Shift+F8 Summarize 09:07–09:29 · Esc  now` 표시)

```text
╭ Live · Sessions ────────────────────────────────────────────────────────────────────────────────────────── Settings ─╮
│ English line 24 at 09:46                                             │ RTT 2026-11-29 09:00 · 30 lines               │
│                                                                      │                                 Saved locally │
│ Translated line 25                                                   │                                               │
│ English line 25 at 09:48                                             │ 09:15  Key point one                          │
│                                                                      │                                               │
│ Translated line 26                                                   │                                               │
│ English line 26 at 09:50                                             │                                               │
│                                                                      │                                               │
│ Translated line 27                                                   │                                               │
│ English line 27 at 09:52                                             │                                               │
│                                                                      │                                               │
│ Translated line 28                                                   │                                               │
│ English line 28 at 09:54                                             │                                               │
│                                                                      │                                               │
│ Translated line 29                                                   │                                               │
│ English line 29 at 09:56                                             │                                               │
│                                                                      │                                               │
│ Translated line 30                                                   │                                               │
│ English line 30 at 09:58                                             │                                               │
│─ Say · Korean → English ─────────────────────────────────────────────────────────────────────────────────────────────│
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ i  Type what you want to say in Korean, Enter to translate                                                           │
│ 09:00 ─────────────────────────────────────────────────────━━━━━━━━━━━━━━━ Shift+F8 Summarize 09:07–09:29 · Esc  now │
╰─────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes ─╯
                                                                                 Translate English→Korean · Today $0.00
```

### 80×24 캡처 (구간 선택 후 `Shift+F8 Summarize 09:07–09:29 · Esc  now` 표시)

```text
╭ Live · Sessions ────────────────────────────────────────────────── Settings ─╮
│ Translated line 28                                                           │
│ English line 28 at 09:54                                                     │
│                                                                              │
│ Translated line 29                                                           │
│ English line 29 at 09:56                                                     │
│                                                                              │
│ Translated line 30                                                           │
│ English line 30 at 09:58                                                     │
│─ Notes ──────────────────────────────────────────────────────────────────────│
│ RTT 2026-11-29 09:00 · 30 lines                                Saved locally │
│                                                                              │
│ 09:15  Key point one                                                         │
│                                                                              │
│                                                                              │
│─ Say · Korean → English ─────────────────────────────────────────────────────│
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ i  Type what you want to say in Korean, Enter to translate                   │
│ 09:00 ─────────────────────────━━━ Shift+F8 Summarize 09:07–09:29 · Esc  now │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.00
```

---

## 4. 남은 위험, 가정, 막힌 점

- **남은 위험 / 가정**: 실제 Windows Terminal에서 timeline 막대 클릭·끌기 및 `Shift+F8` 연동 체감은 W3 병합 후 오케스트레이터/사용자 수동 확인이 필요함.
- **막힌 점**: 없음.

---

## 5. 다음 단계 / 병합 참고

- `state/mod.rs`는 `try_handle_timeline_mouse` 3줄, `HitTarget::Timeline` 1줄, `Esc` 구간 해제 7줄만 추가되어 W3의 `RangeSummary` 팝업 갈래와 깔끔하게 합칠 수 있음.
- 모든 수정 제품 함수 ≤ 150줄(`render_timeline_bar` 148줄, `handle_key` 138줄, `render_framed` 127줄, `handle_mouse` 126줄, `mouse_live` 116줄), 신규 `too_many_arguments` 0건.
