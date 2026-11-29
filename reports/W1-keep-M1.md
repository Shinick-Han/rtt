# W1 Report — KEEP-M1 (옛 기록 이어 보기 · 이전 노트 · 저장 칸)

## 1. 구현 요약

- **기준 커밋**: `main` `ea50c39` 병합 (W2 M0 `8bf826a`, 계획서 9장 `2bdf37e`, W2 M1 `ea50c39`), 구현 커밋 `7fd1334` (브랜치 `rtt/w1-keep`, worktree `C:\Users\user\source\RTT\.worktrees\w1`).
- **변경 파일 (W1 소유 및 계약 공용 지점)**:
  - `crates/rtt-uicommon/src/history.rs`:
    - `MAX_HISTORY_ENTRIES`를 `2_000` → `20_000`으로 상향 (`keep-plan` 3.3).
    - `HistoryIndex`에 읽기 전용 옛 기록 묶음 개수(`older_count`)와 `prepend_older(incoming_count)` 추가 (`keep-plan` 9 K-2). `HistoryOlder` 항목은 `by_id`(`SentenceId -> index`) 표에 넣지 않아 새 실행의 `SentenceId(1)` 갱신이 옛 줄을 덮지 않으며, `upsert`가 20,000을 넘으면 가장 오래된 줄부터 500줄 버리고 `retain_from`은 옛 기록 묶음도 함께 비움.
  - `crates/rtt-tui/src/screens/live/save.rs` (신규):
    - `SaveOption`, `SavePanelState` (M1 5개 범위: `Last 10 minutes`, `Last 30 minutes`, `Last hour`, `Since last clear`, `Today`; M2에서 `Selection` 줄 연결 예정), `format_save_outcome`, `SAVE_EMPTY_TEXT`, `build_save_panel_lines` (F10 언어 칸과 동일 모양의 작은 칸 + 인라인 힌트).
  - `crates/rtt-tui/src/keymap.rs`, `crates/rtt-tui/src/key_config.rs`, `crates/rtt-tui/src/screens/live/keys.rs`:
    - 11번째 바꿀 수 있는 동작 `RebindableAction::Save` (`save`, 기본 `Ctrl+S`, 한글 2벌식 별칭 `Ctrl+ㄴ`) 추가. `key_config.rs`의 `Ctrl+C` 고정 키 항목은 W3 소유로 무변경 유지.
    - 새 `KeyContext::LiveSave` (`Esc` 닫기, `↑`/`↓` 이동, `Enter` 저장)와 `LIVE_SAVE_BINDINGS`·`LIVE_SAVE_HINTS`·`LIVE_SAVE_FRAMELESS_HINTS` 추가.
    - 번역 칸 `↑`/`PgUp` 시 `scroll_up_live` 호출 연결.
  - `crates/rtt-tui/src/screens/live/mod.rs`:
    - `RowMeta { id, at, state, is_older }`로 행별 시각 및 옛 기록 여부 추적.
    - `UiUpdate::HistoryOlder`, `UiUpdate::PreviousNote`, `UiUpdate::SaveResult` 처리 구현.
    - K-1: 첫 `HistoryLoaded` 수신 시 `take_startup_history_request(now)`로 `LoadOlderHistory { before: min(now, first_live.at), limit: 300 }` 1회 발행 (무음 시작 로드이므로 기존 테스트·캡처 화면에 `Loading earlier…`가 새지 않음).
    - 3.3 스크롤·앵커링: 맨 위에서 `↑`/`PgUp`/마우스 휠 위로 시 `LoadOlderHistory { before: top.at, limit: 300 }` 1회 발행(받는 중 재발행 금지), `Loading earlier…` / `Start of saved history` 흐린 배너, `HistoryOlder` 병합 시 `row_line_starts` 재사용 버퍼(매 프레임 할당 없음)와 `pending_scroll_anchor`로 보던 줄 위치 정확 고정.
    - 3.3/K-2 구분선: `date_divider_before_row` — 불러온 옛 기록에서 날짜가 바뀔 때 흐린 `── Nov 28 ──`, 같은 날 옛 기록→이번 실행 경계에는 흐린 `── Earlier ──`, 다른 날 경계에는 날짜 줄 대체, 오늘 기록 안에는 미삽입.
    - 3.3 `Ctrl+L`: 옛 기록 묶음 제거 및 `history_load_disabled = true`로 이후 옛 기록 로드 중단·지연 도착 `HistoryOlder` 무시, `max_seen_id`는 옛 기록 ID로 올리지 않아 새 실행 `SentenceId(1)` 보존.
    - 3.4 저장 칸: `open_save_panel`, `confirm_save_panel`, `mouse_live_save`(클릭 선택·더블클릭 저장·휠 이동), `save_in_flight` 중복 전송 방지.
  - `crates/rtt-tui/src/screens/live/notes.rs`:
    - `is_showing_previous_note()`일 때 흐린 `Previous note · Nov 29 14:36` 머리말 + 기존 키 포인트/요약 모양으로 읽기 전용 렌더링(내보내기 상태 줄 생략). 현재 노트에 첫 키 포인트 또는 요약이 생기면 즉시 현재 노트로 전환.
  - `crates/rtt-tui/src/screens/live/render.rs`:
    - `render_save_panel` 추가(기존 `HitTarget::PickerRow(idx)` 재사용으로 `hit.rs` 무변경), `render_history`·`render_dialogue_history`에 상단 배너·날짜/Earlier 구분선·`row_line_starts` 기록 추가.
  - `crates/rtt-tui/src/state/mod.rs`, `crates/rtt-tui/src/chrome/mod.rs`, `crates/rtt-tui/src/runner.rs`, `crates/rtt-tui/src/lib.rs`:
    - `state/mod.rs`: `LiveSave` 모달 키·마우스 라우팅, `LivePane` 휠 위로 시 `scroll_up_live(WHEEL_STEP)` 호출(`screens/live/mouse.rs` 무변경), `save_alert` 우선순위 반영.
    - `chrome/mod.rs`: 저장 칸이 열렸을 때 F10 언어 칸과 동일하게 하단 테두리 힌트 숨김(1줄).
    - `runner.rs`: `drain_sources`에서 `take_startup_history_request(Timestamp::now_utc())` 연결(W3 붙여넣기 영역과 비충돌).
    - `lib.rs`: `SaveOption`, `SavePanelState`, `format_save_outcome`, `SAVE_EMPTY_TEXT`, `HISTORY_LOADING_TEXT`, `HISTORY_START_TEXT`, `HISTORY_EARLIER_DIVIDER`, `OLDER_HISTORY_PAGE_LIMIT` 재내보내기.
  - W3 소유 파일(`selection.rs`, `hit.rs`, `screens/live/{mouse,say}.rs`, `clipboard.rs`, `Ctrl+C` 동작) 수정 0건.

---

## 2. 승인된 기존 테스트 단언 갱신 및 새 테스트 목록

### 2.1 오케스트레이터 승인에 따른 기존 테스트 단언 갱신

1. `crates/rtt-tui/tests/say_ui_tests.rs:599-600`:
   - 전: `assert_eq!(RebindableAction::COUNT, 10); assert_eq!(RebindableAction::ALL.len(), 10);`
   - 후: `assert_eq!(RebindableAction::COUNT, 11); assert_eq!(RebindableAction::ALL.len(), 11);` (`save` 11번째 동작 추가 반영)
2. `crates/rtt-uicommon/src/history.rs:195-247` (`evicts_oldest_500_when_exceeding_max_history`, `history_loaded_trims_oversized_initial_batch`):
   - 전: `2_000` / `1_501` / `2_300` / `1_800` 하드코딩
   - 후: `MAX_HISTORY_ENTRIES` (`20_000`) 및 `EVICT_BATCH_SIZE` (`500`) 기준 상한 초과 시 최오래된 500건 제거 검증(동일 의미 유지, 실행 시간 `0.01s`)
3. `crates/rtt-tui/src/screens/live/tests.rs:175-199` (`enforces_history_2000_entry_cap_via_history_index`):
   - 전: `for id in 1..=MAX_HISTORY_ENTRIES` 개별 upsert 후 `1_501`·`Line 2001` 하드코딩
   - 후: `HistoryLoaded`로 `MAX_HISTORY_ENTRIES`(20,000)건 적재 후 `cap + 1` upsert 시 최오래된 500건 제거(`19_501`, `Line 501`, `Line 20001`) 검증(동일 의미 유지, 속도 유지)

### 2.2 새 테스트 목록 (+10개) 및 불변식 확장

| 크레이트 / 파일 | 테스트 이름 | 검증 항목 | 결과 |
|---|---|---|---|
| `rtt-uicommon` (`src/history.rs`) | `history::tests::prepend_older_shifts_live_indices_and_caps_at_20000` | `prepend_older` 인덱스 이동, 20,000 상한 클램프, 혼합 eviction, `retain_from` 옛 기록 정리 | 통과 |
| `rtt-tui` (`src/state/tests.rs`) | `keymap_invariants::{i1,i2,i3}` (확장) | `ALL_CONTEXTS`(24)·`LIVE_FRAMELESS_CONTEXTS`(6)에 `KeyContext::LiveSave` 포함 | 통과 |
| `rtt-tui` (`tests/keep_ui_tests.rs`) | `w1_scroll_top_requests_older_once_pins_visible_line_and_shows_loading_and_start` | 맨 위 `↑`/`PgUp`/휠 → 명령 1회(로딩 중 재전송 금지), `Loading earlier…`, **`HistoryOlder` 부착 후 보던 줄 고정**, `Start of saved history` 및 도달 후 무전송 | 통과 |
| `rtt-tui` (`tests/keep_ui_tests.rs`) | `w1_history_older_keeps_viewed_line_stationary_in_dialogue_mode_and_mid_scroll` | 대화 모드(`Me`/`Them`) 중간 스크롤 상태에서 `HistoryOlder` 부착 시 뷰포트 줄 고정 | 통과 |
| `rtt-tui` (`tests/keep_ui_tests.rs`) | `w1_date_dividers_appear_only_in_older_history_across_date_changes` | 오늘 기록 내 날짜 줄 없음, 같은 날 `── Earlier ──`(흐림), 다일자 `── Nov 27 ──`/`28`/`29`(흐림), 다른 날 경계에서 날짜 줄 대체 | 통과 |
| `rtt-tui` (`tests/keep_ui_tests.rs`) | `w1_k1_k2_startup_older_request_and_restarting_sentence_ids_never_overwrite_older` | K-1 시작 `LoadOlderHistory(min(now, first.at), 300)` 1회 발행, K-2 같은 `SentenceId(1)` 새 문장이 옛 줄을 덮지 않음, `── Earlier ──`, `Ctrl+L` 옛 묶음 제거 및 `live_floor` 비차단 | 통과 |
| `rtt-tui` (`tests/keep_ui_tests.rs`) | `w1_20000_entry_cap_evicts_oldest_and_re_enables_loading_older` | 20,000 상한 초과 시 최오래된 500건 제거, `reached_start` 해제 후 재스크롤 시 재요청, `HistoryOlder` 상한 클램프 | 통과 |
| `rtt-tui` (`tests/keep_ui_tests.rs`) | `w1_ctrl_l_stops_older_history_loading_and_ignores_inflight_older` | `Ctrl+L` 뒤 옛 기록 재요청 중단 및 in-flight `HistoryOlder` 무시 | 통과 |
| `rtt-tui` (`tests/keep_ui_tests.rs`) | `w1_previous_note_shows_muted_header_without_export_and_switches_on_current_content` | 흐린 `Previous note · Nov 29 14:36`, 내보내기 상태 줄 미표시, 빈 현재 노트 유지 → 첫 키 포인트·요약 도착 시 즉시 전환 | 통과 |
| `rtt-tui` (`tests/keep_ui_tests.rs`) | `w1_save_panel_keys_mouse_inflight_guard_and_outcome_alerts` | `Ctrl+S`/`Ctrl+ㄴ` 열기, 5개 범위 키 이동/Enter/Esc, 모달 키 차단, 클릭/더블클릭/휠/힌트 클릭, 저장 중 재전송 금지, `Saved`/`Empty`/`Failed`(빨강) 알림 | 통과 |
| `rtt-tui` (`tests/keep_ui_tests.rs`) | `w1_save_action_rebinding_conflicts_korean_alias_and_keys_report` | `save` 11번째 동작, `--keys` 출력, `Ctrl+E`/`Ctrl+ㄷ` 재지정 및 구 키 비활성, 고정/기본/쌍 충돌 및 `clear`↔`save` 스왑 | 통과 |

---

## 3. 새로 추가한 `unsafe` 블록 목록과 SAFETY 근거

0건 (`rtt-uicommon`, `rtt-tui` 모두 `#![forbid(unsafe_code)]` 유지).

---

## 4. 실제로 돌린 검증과 결과

- **빌드 출력 경로**: `C:\Users\user\source\RTT\.worktrees\w1\target`
- **테스트 수 변화** (`cargo test --workspace` `test result: ok.` 합산):
  - `main` (`ea50c39`, W2 M1 병합 직후): `683 passed, 0 failed, 17 ignored` (총 700)
  - W1 M1 (`7fd1334`): **`693 passed, 0 failed, 17 ignored`** (총 710, **+10**)
- **실행한 명령**:
  - `cargo fmt` → exit 0
  - `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1`:
    - `cargo fmt --check` → 통과
    - `cargo clippy --workspace --all-targets -- -D warnings` → 통과 (경고 0)
    - `cargo test --workspace` → 통과 (`693 passed, 0 failed, 17 ignored`)
    - `node scripts/sync-version.mjs --check` → 통과 (`0.9.0`)
    - `node scripts/check-hangul.mjs` → 통과 (`no Hangul in 157 files`)
    - `node scripts/check-deps.mjs` → 통과
- **규칙 준수 확인**:
  - 제품 함수 150줄 이하, `too_many_arguments` 신규 추가 0건, 매 프레임 신규 할당 없음(`row_line_starts` 재사용).
  - 기존 캡처 파일 무변경, 사용자 `%LOCALAPPDATA%\RTT`·`Documents\RTT` 무접촉.
  - 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI·`npm publish`/`login`·`git push` 호출 0건.

---

## 5. 미검증 항목

- **미검증**: W3(`selection_time_range()`, 칸별 끌기 선택·복사·붙여넣기)와의 병합 및 M2 작업(저장 칸 `Selection` 줄 연결, README 절 및 Keys 표, 버전 0.10.0, Live 캡처 새 절 추가).
- **미검증**: 실제 터미널 창에서 Live Captions / 실제 디스크 데이터로 대화형 조작(지시서상 창 띄우기·실제 장치 호출 금지).
