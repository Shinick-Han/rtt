# W1 보고서 — 노트 칸 나누기 배치·경계 끌기·설정·README·0.11.0 (NSPLIT-M1)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- Branch: `rtt/w1-notesplit`
- Base: `main` (`f10f901`)
- C0 commit: `d497470` — `w1: add notesplit C0 shared types, notes_split, and enum variants`
- M1 code commit: `d64a544` — `w1: wire notesplit layout, summary config keys, README, tests, and version 0.11.0`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`

---

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (`docs/notesplit-plan.md` 3.1, 3.2, 3.3, 3.5, 4장 W1 C0·M1, 6장 W1)

1. **C0 공용 계약 (`d497470`)**:
   - `crates/rtt-tui/src/layout.rs`: `Splitter::{SummaryHeight, SummaryWidth}`, 상수(`DEFAULT_SUMMARY_HEIGHT_PCT = 50`, `DEFAULT_SUMMARY_WIDTH_PCT = 50`, `MIN_NOTES_SUB_HEIGHT = 3`, `MIN_NOTES_SUB_WIDTH = 24`, `NOTES_WIDE_HEADER_LINES = 2`, `MIN_KEYNOTES_SUB_HEIGHT = 4`), `OptionalPaneSizes`, `PaneSizes` 5개 필드/5인자 `from_optional`·`to_optional`·`set_pct`·`reset_splitter`·`pct`·`is_custom`, `NotesSplit`(`unsplit` 포함), `notes_split`·`notes_split_with_header`, `LiveLayoutFlags.has_summary`(기본 `false`), `LiveLayout.notes_split`, `live_layout`·`drag_splitter_pct` 새 갈래.
   - `crates/rtt-tui/src/lib.rs`: 새 타입·함수·상수 re-export.
   - `crates/rtt-tui/src/state/mod.rs`·`screens/live/mod.rs`: `LiveFocus::Summary` 및 명시적 빈 갈래(`live_focus`, `set_live_focus`).
   - `crates/rtt-tui/src/selection.rs`·`screens/live/mouse.rs`: `SelectablePane::Summary`, `LiveSelectionState.summary`, `pane_cache`/`pane_cache_mut`/`pane_selectable_lines`/`scroll_and_map_selection_point` 명시적 갈래.
   - `crates/rtt-tui/src/screens/live/notes.rs`: `render_notes_content`에 `notes_split: NotesSplit` 인자 추가 및 파일 내 테스트 호출부 2곳만 갱신(그리기 본문·초점·스크롤 키 무변경).
   - `crates/rtt-tui/src/chrome/mod.rs`: `render_framed_live`에서 `layout.notes_split`을 `render_notes_content`에 전달, `render_live_splitter`에 `Splitter::SummaryHeight | Splitter::SummaryWidth` 빈 갈래 추가(경계 줄/세로 `│` 그리기는 W2의 `render_notes_content`가 담당하고, `hit_map` 등록은 기존 `layout.splitters` 루프로 처리).
2. **M1 배치 연결·설정·README·버전 0.11.0 (`d64a544`)**:
   - `crates/rtt-tui/src/screens/live/mod.rs`: `TuiState::has_visible_summary` 추가(이전 노트 표시 중이면 이전 노트, 아니면 현재 노트의 `summary` 또는 `review`가 `Idle`이 아닐 때 `true`) 및 `live_layout_flags().has_summary` 연결.
   - `crates/rtt-session/src/config.rs`: `TuiLayoutConfig`에 `summary_height`, `summary_width`(10..=90) 추가, `is_empty`·`parse_layout`·`update_tui_layout_config` 확장(기존 세 값과 동일한 범위 검증·알림·모르는 키 보존·깨진 파일 덮어쓰기 거부).
   - `crates/rtt-tui/src/runner.rs`: `persist_layout_config`와 시작 시 `PaneSizes::from_optional`에 `summary_height`·`summary_width` 연결.
   - `README.md`: `## Pane sizes` 절에 노트 요약 분할 경계 끌기·두 번 누름 복원·최소 크기 설명과 `"layout"` 키 표/예시에 `summary_height`, `summary_width`(기본 `50`) 추가.
   - 버전 `0.11.0`: `Cargo.toml` `[workspace.package].version = "0.11.0"`, `node scripts/sync-version.mjs`로 `package.json` 동기화, `Cargo.lock` 갱신.

### 바뀐 함수 목록

| 파일 | 추가/변경 함수 |
|---|---|
| `crates/rtt-tui/src/layout.rs` | `PaneSizes::{default, from_optional, to_optional, set_pct, reset_splitter, pct, is_custom}`, `NotesSplit::unsplit`, `notes_split`, `notes_split_with_header`, `live_layout`, `drag_splitter_pct` |
| `crates/rtt-tui/src/screens/live/mod.rs` | `TuiState::{live_focus, set_live_focus, has_visible_summary, live_layout_flags}` |
| `crates/rtt-tui/src/chrome/mod.rs` | `render_framed_live`, `render_live_splitter` |
| `crates/rtt-tui/src/screens/live/notes.rs` | `render_notes_content` (C0 인자 `notes_split: NotesSplit` 추가만) |
| `crates/rtt-tui/src/selection.rs` | `LiveSelectionState::{pane_cache, pane_cache_mut}`, `TuiState::pane_selectable_lines` |
| `crates/rtt-tui/src/screens/live/mouse.rs` | `TuiState::scroll_and_map_selection_point` (C0 빈 갈래만; 경계 끌기 `mouse_live_splitter`는 기존 `Splitter` 제네릭 경로 그대로 동작) |
| `crates/rtt-tui/src/runner.rs` | `persist_layout_config`, `run_tui_app` (시작 `PaneSizes::from_optional`) |
| `crates/rtt-session/src/config.rs` | `TuiLayoutConfig::is_empty`, `update_tui_layout_config`, `parse_layout` |

### 미완료 / 미검증 항목

- `screens/live/notes.rs` 분할 그리기·초점·스크롤·선택: W2 몫(지시서 범위 밖).
- 실제 창/TTY·장치·라이브 캡션·LLM·노트 CLI 실행, 릴리스 빌드/`npm-smoke`/설치/게시: **미검증**(지시서 금지 / 오케스트레이터 단계).

---

## 2. `scripts/check.ps1` 실행 결과

코드 커밋 `d64a544` 기준 `pwsh -NoProfile -File scripts/check.ps1`:

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 5.75s
==> cargo test --workspace
    Total: 738 passed, 0 failed, 17 ignored
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.11.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 158 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

---

## 3. 인수 기준별 통과 여부와 측정값

### 3.1 수용 기준 요약

| 기준 | 결과 | 측정값 / 근거 |
|---|---|---|
| C0·M1 단계별 커밋 및 `scripts/check.ps1` 통과 | **통과** | C0(`d497470`), M1(`d64a544`) 모두 `check.ps1` 전체 통과 (`738 passed, 0 failed, 17 ignored`, 신규 +7건) |
| 함수 길이 ≤ 150줄 / `too_many_arguments` 신규 0건 | **통과** | `layout.rs`: `notes_split` 3줄, `notes_split_with_header` 62줄, `live_layout` 45줄, `drag_splitter_pct` 102줄; 신규 `too_many_arguments` 0건(`OptionalPaneSizes` 타입 별칭으로 clippy `type_complexity`도 해결) |
| 요약 Idle 시 `live_layout`·기존 캡처 무변경 | **통과** | `has_summary == false` 시 `splitters`에 내부 경계 미추가·`notes_split = Some(NotesSplit::unsplit(n))`; 기존 테스트 단언 변경 0건(호출 시그니처·구조체 리터럴만 갱신) |
| 끌기 → 퍼센트, 놓을 때 저장 1회, 더블클릭 복원 | **통과** | `w1_drag_summary_splitters_wide_and_narrow_saves_once_on_release`, `w1_double_click_summary_splitters_resets_only_that_value_and_saves_once` 통과 |
| 설정 읽기·쓰기(범위 밖 알림, 모르는 키 보존, 깨진 파일 보호) | **통과** | `summary_layout_keys_parse_validate_persist_and_preserve_unknown_keys` 통과 |
| 버전 `0.11.0` 동기화 | **통과** | `Cargo.toml`·`package.json`·`Cargo.lock` 전부 `0.11.0`, `sync-version.mjs --check` 통과 |

### 3.2 새 테스트 목록 (+7건)

- `crates/rtt-session/tests/layout_config_tests.rs` (+1건, 총 6건):
  1. `summary_layout_keys_parse_validate_persist_and_preserve_unknown_keys` — `summary_height`/`summary_width` 정상 범위(10·90), 범위 밖(9·91) 및 타입 오류(`"half"`, `50.5`) 알림 문구, 모르는 최상위/하위 키 보존, 개별 초기화 제거, 깨진 파일 덮어쓰기 거부 검증.
- `crates/rtt-tui/tests/notesplit_layout_tests.rs` (+6건, 신규):
  1. `w1_notes_split_wide_default_extremes_minimums_and_two_line_header` — 넓은 화면 기본 50%(짝수/홀수 반올림), 10%/90% 극값 클램핑, 최소 높이(`MIN_NOTES_SUB_HEIGHT=3`, 2줄 머리말 최소 `MIN_KEYNOTES_SUB_HEIGHT=4`, 합 7 미만은 안 나눔), 1줄/2줄 머리말 비교, `has_summary=false` 안 나눔.
  2. `w1_notes_split_narrow_default_extremes_minimums_and_fallback` — 좁은 화면 기본 50%(`│` 1열 포함), 10%/90% 최소 폭 `24` 클램핑, 폭 48 안 나눔·49 나눔, `has_summary=false`·빈 사각형 안 나눔.
  3. `w1_live_layout_idle_summary_matches_existing_layout_and_has_visible_summary_rules` — `has_summary=false`일 때 사용자 요약 퍼센트 유무와 무관하게 `LiveLayout` 동일성, `has_visible_summary()`의 현재/이전 노트 및 `SummaryState`/`ReviewState` 전 갈래 검증.
  4. `w1_drag_summary_splitters_wide_and_narrow_saves_once_on_release` — `120×30` `SummaryHeight`·`80×24` `SummaryWidth` 클릭-무이동 미저장, 드래그 중 즉시 반영·미저장·초점 불변, 릴리스 1회 저장, Shift 드래그 무시, 임시 `tui.json` 왕복 및 모르는 키 보존.
  5. `w1_double_click_summary_splitters_resets_only_that_value_and_saves_once` — `SummaryHeight`/`SummaryWidth` 각각 더블클릭 시 해당 값만 기본 50%로 초기화·1회 저장·타 설정(`notes_width`, 반대편 요약 키) 보존.
  6. `w1_notesplit_boundary_positions_and_drag_math_capture_120x30_and_80x24` — `120×30`·`80×24`·`52×16`·`50×24` 경계 좌표 및 `drag_splitter_pct` 양방향·극값 클램핑 일치 검증.

### 3.3 경계 위치 캡처 (측정값: `live_layout` / `drag_splitter_pct` 결정론적 검증)

| 화면(터미널 → interior) | 조건 | Notes 외곽 `Rect` | Keynotes `Rect` | Splitter `(Rect, kind)` | Summary `Rect` |
|---|---|---|---|---|---|
| `120×30` (`1,1,118,27`) | 요약 있음, 기본 50% | `(72, 1, 47, 20)` | `(72, 1, 47, 10)` | `(72, 11, 47, 1)` `SummaryHeight` | `(72, 11, 47, 10)` |
| `120×30` (`1,1,118,27`) | `y=7`로 끌기 → `70%` | `(72, 1, 47, 20)` | `(72, 1, 47, 6)` | `(72, 7, 47, 1)` `SummaryHeight` | `(72, 7, 47, 14)` |
| `120×30` (`1,1,118,27`) | 상단 극값(`y=0`) 클램프 → `80%` | `(72, 1, 47, 20)` | `(72, 1, 47, 4)` (2줄 머리말+2) | `(72, 5, 47, 1)` `SummaryHeight` | `(72, 5, 47, 16)` |
| `120×30` (`1,1,118,27`) | 하단 극값(`y=25`) 클램프 → `15%` | `(72, 1, 47, 20)` | `(72, 1, 47, 17)` | `(72, 18, 47, 1)` `SummaryHeight` | `(72, 18, 47, 3)` |
| `80×24` (`1,1,78,21`) | 요약 있음, 기본 50% | `(1, 11, 78, 5)` | `(1, 11, 38, 5)` | `(39, 11, 1, 5)` `SummaryWidth` | `(40, 11, 39, 5)` |
| `80×24` (`1,1,78,21`) | `x=30`으로 끌기 → `62%` | `(1, 11, 78, 5)` | `(1, 11, 29, 5)` | `(30, 11, 1, 5)` `SummaryWidth` | `(31, 11, 48, 5)` |
| `50×24` (`1,1,48,21`) | 요약 있음, 폭 48 (< 49) | `(1, 11, 48, 5)` | `(1, 11, 48, 5)` | `None` (안 나눔) | `None` |
| `52×16` (`1,1,50,13`) | 요약 있음, 높이 부족 | `None` (노트 숨김) | — | `None` | `None` |

---

## 4. 남은 위험과 가정

- `chrome/mod.rs`의 `render_live_splitter`는 `Splitter::SummaryHeight | Splitter::SummaryWidth`에서 버퍼를 덮어쓰지 않도록 비워 두고 `HitTarget::Splitter` 등록만 수행한다. 실제 시각적 경계(넓은 화면 `Summary · HH:MM ───` 줄, 좁은 화면 `│` 열)는 계획서 3.4에 따라 W2의 `render_notes_content`가 그리는 계약이다.
- `notes_split`은 넓은 화면 기본 머리말을 2줄(`NOTES_WIDE_HEADER_LINES = 2`, 최소 키 포인트 높이 `4`)로 계산한다. 1줄 머리말에 맞춰야 하는 호출자가 생기면 공용 보조 함수 `notes_split_with_header`를 사용할 수 있다.

---

## 5. 다음 단계 / 병합 참고

- W2가 C0(`d497470`) 기반에서 `screens/live/notes.rs`·`keys.rs`·`mod.rs`·`mouse.rs`·`selection.rs`를 구현해 합치면 분할 그리기·별도 스크롤·초점·선택이 완성된다.
- W1은 `mouse.rs`에서 `scroll_and_map_selection_point`의 `SelectablePane::Summary` 빈 갈래만 추가했으므로 W2의 `mouse.rs` 변경과 병합 시 W2 구현으로 자연스럽게 대체된다.
