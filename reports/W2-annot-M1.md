# W2 보고서 — annot timeline 표시·Hover·작은 칸 (ANNOT-M1)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w3`
- Branch: `rtt/w2-annot`
- Base: `main` (`469491f`, C0 포함; 최종 병합 시 최신 `main` 반영)
- M1 code commit: `c4561e4` — `w2: implement annot M1 timeline markers, hover/click popover, and LoadAnnotations`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w3\target`

---

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (`docs/annot-plan.md` 4장 H-1..H-5, `docs/tasks/W2-annot.md`)

1. **H-1 — 화면 쪽 `LoadAnnotations` 요청 및 주석 합치기 (`screens/live/mod.rs`, `runner.rs`, `screens/live/timeline_bar.rs`)**:
   - `LiveScreen`에 `loaded_annotations`, `annot_requested_from`, `annot_version` 추가.
   - `take_annotations_request(&mut self) -> Option<UiCommand>`를 `runner.rs` `drain_sources`에 연결해 최초 기록 로드 및 `HistoryOlder`로 시작 시각이 더 앞당겨질 때만 `UiCommand::LoadAnnotations { from, to }`를 구간당 1회 전송(같은 구간 반복 요청 및 실시간 `EntryUpsert` 재요청 방지).
   - `UiUpdate::Annotations(items)` 수신 시 중복 제거 후 저장하고, 현재 노트(`notes_view.keynotes`) + 이전 노트(`previous_note.keynotes`) + 로드된 과거 노트 주석(`loaded_annotations`)을 시간순·중복 제거해 `TimelineCache`에 캐시(`(rows_version, annot_version, track_w, offset_secs)` 키 기반, 정상 프레임당 힙 할당 0회).
2. **H-2 — timeline 위 점 표시 (`timeline.rs`, `screens/live/timeline_bar.rs`)**:
   - `MarkerKind::{Auto, PinnedOrMemo}`, `TIMELINE_MARKER_PINNED_SYMBOL = "•"`, `TIMELINE_MARKER_AUTO_SYMBOL = "·"`, `TimelineAnnotation`, `fill_timeline_markers`, `format_timeline_annotation` 추가.
   - `Pinned`/`Memo`가 1개 이상 있는 칸은 `•`, `Auto`만 있는 칸은 `·`로 `theme.muted()` 색으로 표시(시각 라벨·오른쪽 힌트 문구·압축 공백 `┊`은 덮어쓰지 않음).
   - 표시가 그려진 칸에 `HitTarget::Timeline` 뒤에 `HitTarget::TimelineMarker`를 등록해 마커 칸 판정을 분리.
3. **H-3 — `MouseInput::Hover` 및 Hover 작은 칸 (`hit.rs`, `screens/live/timeline_bar.rs`, `chrome/mod.rs`, `state/mod.rs`)**:
   - `MouseTracker::classify`에서 스플리터·스크롤바·텍스트 선택 끌기가 없고 수식키가 없을 때 `MouseEventKind::Moved`를 `Some(MouseInput::Hover { x, y })`로 방출(더블클릭 감지는 깨지 않음).
   - `TuiState::handle_timeline_hover(x, y) -> bool`: 표시 칸 밖에서 움직이면 즉시 `false` 반환(다시 그리지 않음). 표시 칸 위로 들어오면 `TimelinePopover { col, pinned: false }` 열기(`changed = true`), 표시 칸과 열린 작은 칸 밖으로 벗어나면 즉시 닫기(`changed = true`).
   - `render_timeline_popover`: `chrome::render_framed_live` 마지막 단계(모달 팝업 전)에서 timeline 바로 위에 둥근 테두리 작은 칸을 그리며, 대상 칸 ±1칸 안의 항목을 최대 5개(`TIMELINE_POPOVER_MAX_ITEMS`)까지 `HH:MM ★ ...` / `HH:MM Memo ...` / `HH:MM ...` 형식으로 표시.
4. **H-4 — 클릭 고정·해제 (`screens/live/mouse.rs`, `screens/live/timeline_bar.rs`, `state/mod.rs`)**:
   - 표시 칸 클릭(`Down`→`Up` 이동 없음) 시 기존 `T-5` 점프 이동을 수행하면서 작은 칸을 `pinned: true`로 고정. 고정 상태에서는 마우스를 밖으로 옮겨도 유지되며, 같은 표시 칸 재클릭 또는 `Esc` 키로 닫힘(`Esc`는 작은 칸을 먼저 닫고 이후 구간 선택 해제).
5. **H-5 — 작은 칸 항목 클릭 이동 (`screens/live/mouse.rs`, `screens/live/timeline_bar.rs`)**:
   - 열린 작은 칸의 항목 줄을 클릭하면 `jump_translation_to_timestamp`가 기존 `scroll_up_live`/`scroll_down` 차이 이동으로 해당 시각의 번역 줄로 즉시 이동하고 작은 칸을 닫음(모달/선택·초점 보존 규칙 준수).
6. **바뀐 함수 목록**:
   - `crates/rtt-tui/src/hit.rs`: `MouseTracker::classify` (`Moved` → `MouseInput::Hover`)
   - `crates/rtt-tui/src/timeline.rs`: `MarkerKind::symbol`, `format_timeline_annotation`, `fill_timeline_markers` (신규)
   - `crates/rtt-tui/src/lib.rs`: `timeline` 주석/마커 상수·타입·함수 re-export
   - `crates/rtt-tui/src/screens/live/timeline_bar.rs`: `TimelinePopover`, `TimelineCache::{ensure_annotations, markers, annotations}`, `render_timeline_bar` (109줄 — `draw_plain_rule`, `compute_right_hint_mode`, `render_timeline_track` 분리), `render_timeline_popover` (102줄), `TuiState::handle_timeline_hover`
   - `crates/rtt-tui/src/screens/live/mod.rs`: `LiveScreen` 주석·팝오버 필드 추가, `apply_annotations`, `take_annotations_request`, `close_timeline_popover`, `is_timeline_popover_open`, `is_timeline_popover_pinned`, `apply_notes_update`/`apply_previous_note`/`clear_live`의 `annot_version` 갱신
   - `crates/rtt-tui/src/screens/live/mouse.rs`: `mouse_live_wheel` (`TimelineMarker`), `try_handle_timeline_mouse` (114줄 — 팝오버 항목 클릭·마커 클릭 분기), `timeline_marker_click`, `jump_translation_to_timestamp`, `popover_item_at`
   - `crates/rtt-tui/src/chrome/mod.rs`: `render_framed_live` (`render_timeline_popover` 호출 추가)
   - `crates/rtt-tui/src/state/mod.rs`: `handle_mouse` (`Hover` 및 `TimelineMarker` 라우팅), `handle_key` (`Esc` 팝오버 우선 닫기)
   - `crates/rtt-tui/src/runner.rs`: `drain_sources` (`take_annotations_request` 전달)
7. **사전 승인된 기존 테스트 1건 갱신 (`crates/rtt-tui/tests/liveui_m0_tests.rs`)**:
   - `ut1_mouse_tracker_double_click_timing_tolerance_and_ignored_events`: 더블클릭 사이 `Moved(16, 7)` 및 `ignored_kind` 목록의 `Moved(15, 6)` 단언을 삭제 없이 `Some(MouseInput::Hover { x, y })`로 이동(나머지 7종 무시 단언 및 더블클릭 유지 단언 보존). 기존 캡처 변경 0건.

### 미완료 / 범위 외 항목

- 엔진 저장/읽기·`LoadAnnotations` IO(W1), 노트 저장·내보내기 형식(W3), 메모 입력·`p` 고정·노트 항목 선택/삭제/수정·`README.md`(W4)는 각 담당 워커 범위.

---

## 2. 실행한 명령과 결과

### `pwsh -NoProfile -File scripts/check.ps1`

```text
==> cargo fmt --check                                         -> OK
==> cargo clippy --workspace --all-targets -- -D warnings     -> OK
==> cargo test --workspace                                    -> OK (0 failed)
==> node scripts/sync-version.mjs --check                     -> OK (0.11.0)
==> node scripts/check-hangul.mjs                             -> OK (164 files)
==> node scripts/check-deps.mjs                               -> OK
ALL CHECKS PASSED
```

*(최신 `main` 병합 후 최종 `scripts/check.ps1` 통과 확인 완료.)*

---

## 3. 새 테스트 목록 및 120×30·80×24 캡처

### 새 테스트 (총 8개)

- `crates/rtt-tui/src/timeline.rs` 단위 테스트 (2개):
  1. `fill_timeline_markers_prioritizes_pinned_or_memo_over_auto_and_ignores_out_of_bounds`
  2. `format_timeline_annotation_formats_all_kinds`
- `crates/rtt-tui/tests/annot_timeline_tests.rs` 통합 테스트 (6개):
  1. `h2_marker_symbols_distinguish_pinned_memo_and_auto_and_preserve_labels`
  2. `h3_hover_opens_popover_caps_at_five_items_closes_on_leave_and_noops_elsewhere`
  3. `h4_click_marker_jumps_and_pins_popover_then_reclick_and_esc_close`
  4. `h5_clicking_popover_item_jumps_translation_pane_to_item_timestamp`
  5. `h1_load_annotations_requests_once_per_range_and_re_requests_when_widened`
  6. `h2_h3_captures_render_markers_and_popover_at_120x30_and_80x24`

### 120×30 캡처 (timeline `·`/`•` 표시 + Hover 작은 칸 `09:26 ★` · `09:26 Memo`)

```text
╭ Live · Sessions ────────────────────────────────────────────────────────────────────────────────────────── Settings ─╮
│ Caption 23 at 09:46                                                  │ RTT 2026-11-29 09:00 · 30 lines               │
│                                                                      │                                 Saved locally │
│ Translated 24 at 09:48                                               │                                               │
│ Caption 24 at 09:48                                                  │ 09:10  Auto budget recap                      │
│                                                                      │ 09:26  Pinned launch date                     │
│ Translated 25 at 09:50                                               │ 09:42  Follow up with QA                      │
│ Caption 25 at 09:50                                                  │                                               │
│                                                                      │                                               │
│ Translated 26 at 09:52                                               │                                               │
│ Caption 26 at 09:52                                                  │                                               │
│                                                                      │                                               │
│ Translated 27 at 09:54                                               │                                               │
│ Caption 27 at 09:54                                                  │                                               │
│                                                                      │                                               │
│ Translated 28 at 09:56                                               │                                               │
│ Caption 28 at 09:56                                                  │                                               │
│                                                                      │                                               │
│ Translated 29 at 09:58                                               │                                               │
│ Caption 29 at 09:58                                                  │                                               │
│─ Say · Korean → English ─────────────────────────────────────────────────────────────────────────────────────────────│
│                                                                                                                      │
│                                                                                                                      │
│                                     ╭─────────────────────────────────╮                                              │
│                                     │ 09:26 ★ Pinned launch date      │                                              │
│                                     │ 09:26 Memo Check staging deploy │                                              │
│ i  Type what you want to say in Kore╰─────────────────────────────────╯                                              │
│ 09:00 ──────────────────·────────────────────────────••───────────────────────────•──────━━━━━━━━━━━━━━━━━━━━━━━ now │
╰─────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes ─╯
                                                                                 Translate English→Korean · Today $0.00
```

### 80×24 캡처 (세로 쌓임 레이아웃 + timeline `·`/`•` 표시 + Hover 작은 칸)

```text
╭ Live · Sessions ────────────────────────────────────────────────── Settings ─╮
│ Translated 27 at 09:54                                                       │
│ Caption 27 at 09:54                                                          │
│                                                                              │
│ Translated 28 at 09:56                                                       │
│ Caption 28 at 09:56                                                          │
│                                                                              │
│ Translated 29 at 09:58                                                       │
│ Caption 29 at 09:58                                                          │
│─ Notes ──────────────────────────────────────────────────────────────────────│
│ RTT 2026-11-29 09:00 · 30 lines                                Saved locally │
│                                                                              │
│ 09:10  Auto budget recap                                                     │
│ 09:26  Pinned launch date                                                    │
│ 09:42  Follow up with QA                                                     │
│─ Say · Korean → English ─────────────────────────────────────────────────────│
│                                                                              │
│                   ╭─────────────────────────────────╮                        │
│                   │ 09:26 ★ Pinned launch date      │                        │
│                   │ 09:26 Memo Check staging deploy │                        │
│ i  Type what you w╰─────────────────────────────────╯slate                   │
│ 09:00 ───────────·─────────────────••────────────────•─────────────━━━━━ now │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.00
```

---

## 4. 품질·규칙 점검 결과

- 모든 수정 함수 150줄 이하 확인 (최대: `state/mod.rs::handle_key` 141줄, `timeline_bar.rs::render_timeline_bar` 109줄, `render_timeline_popover` 102줄, `try_handle_timeline_mouse` 114줄).
- 신규 `too_many_arguments` 없음 (`clippy -D warnings` 통과).
- 정상 프레임당 힙 할당 0회(`TimelineCache` 캐시 + `timeline_popover_items` 버퍼 재사용).
- Hover가 표시 칸 밖일 때 `changed = false`(불필요한 재그리기 없음) 단위·통합 검증 완료.
- `crates/**/src/**` 한글 0건(`check-hangul.mjs` 통과).
- 실제 장치·LLM·Obsidian/Notion CLI·사용자 데이터 폴더 미접촉.

---

## 5. 다음 단계에 남긴 리스크나 주의점

- 없음. Windows Terminal `mouse-probe`에서 `Moved` 수신이 확인(YES)되어 Hover 기본 + 클릭 고정 보조 UX가 실환경과 테스트 모두에서 일치합니다.
