# W2 LIVEUI 보고서

작업 경로: `C:\Users\user\source\RTT\.worktrees\u2` (브랜치 `rtt/w2-liveui`)  
빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\u2\target`

---

## M1: Sessions·파일 탐색기·Playback 마우스 조작 및 UT-5

### 바꾼 파일

- **수정한 파일**
  - `crates/rtt-tui/src/mouse_browse.rs`: `TuiState::mouse_browse` 구현(`SessionRow`, `ExplorerRow`, `PlayerLine`, `PlayerProgress` 클릭·더블클릭·휠 처리), 진행 막대 비율 계산 함수 `progress_bar_seek_ms` 및 단위 테스트 1건 추가
  - `crates/rtt-tui/src/explorer.rs`: `AudioFileExplorer::{selected_idx, select_index, is_valid_index, render_with_hits}` 추가, 파일 목록 및 드라이브 선택 목록의 보이는 줄마다 `HitTarget::ExplorerRow(idx)` 등록(기존 `render` 시그니처와 화면 배치·문구 유지)
  - `crates/rtt-tui/src/render.rs`: 소유 함수 3곳만 수정
    - `render_sessions_content`: 파일 탐색기 열림 시 `render_with_hits` 호출, Sessions 목록의 보이는 줄마다 `HitTarget::SessionRow(idx)` 등록
    - `render_player_content`: `RenderedPlayerLine`에 `item_idx: Option<usize>` 추가, 각 대본 항목의 보이는 줄(번역·원문·줄바꿈·대화형 오른쪽 정렬 줄 포함, 항목 사이 빈 줄 제외)마다 `HitTarget::PlayerLine(idx)` 등록, `render_player_progress_bar`에 `hit_map` 전달
    - `render_player_progress_bar`: 진행 막대 칸 범위(`0..bar_w`, 오른쪽 시간 라벨 제외)에 `HitTarget::PlayerProgress { x0, width }` 등록
  - `crates/rtt-tui/src/state.rs`: Sessions·Playback·탐색기 영역 끝에 내부 도우미 3개만 추가(`explorer_and_hit_map_mut`, `select_session_row`, `select_player_line`)
- **새 파일**
  - `crates/rtt-tui/tests/liveui_m1_browse_tests.rs`: UT-5 `TestBackend` 통합 테스트 5건

### 마우스 대상 표 (화면·클릭·더블클릭·휠)

| 화면 | 등록 대상 (`HitTarget`) | 클릭 | 더블클릭 | 휠 (M-3) |
|---|---|---|---|---|
| Sessions 목록 | `SessionRow(idx)` (보이는 세션 줄 전체 폭, 빈 여백 제외) | 해당 줄 선택(`pending_trash` 해제) | 해당 줄 선택 후 `Enter`(`SessionCommand::OpenSession`) | `↑`/`↓` 3회 전송(선택 이동·양 끝 고정) |
| Sessions 이름 바꾸기 모달 (`F6`, M-8) | 안내 줄 버튼(`Key`)만 허용(`SessionRow`·`Tab` 차단) | 목록·탭 클릭 무시, 안내 줄 버튼 동작 | 목록 더블클릭 무시 | 목록 휠 무시 |
| 파일 탐색기 (`F7`, 드라이브 선택 `F8` 포함, M-8) | `ExplorerRow(idx)` (보이는 파일/폴더 또는 드라이브 줄 전체 폭) | 해당 줄 선택 | 해당 줄 선택 후 `Enter`(폴더 이동·드라이브 전환·파일 열기 `OpenFile`) | `↑`/`↓` 3회 전송(선택 이동) |
| Playback 대본 | `PlayerLine(idx)` (보이는 번역·원문·대화형 줄 전체 폭, 항목 간 빈 구분 줄 제외) | 해당 줄 선택 및 `player_follow` 해제 | 해당 줄 선택 후 `Enter`(`SessionCommand::SeekToLine(idx)`) | `↑`/`↓` 3회 전송(`player_follow` 해제 후 선택 이동·양 끝 고정) |
| Playback 진행 막대 | `PlayerProgress { x0, width }` (진행 막대 칸만, 시간 라벨 제외) | 클릭 칸 비율 `offset / (width - 1) * duration_ms`로 `SeekTo(ms)`(처음 칸 `0`, 끝 칸 `duration_ms`, 길이 초과 방지; 길이 미상 시 무시) | 클릭과 동일하게 `SeekTo(ms)`(빠른 연속 위치 조정 허용) | 무시 |

### 테스트 결과 (`scripts/check.ps1`)

실행 명령: `.\scripts\check.ps1` (2026-11-27, 창·소리·네트워크 없이 `TestBackend`로 실행)

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
- `cargo test --workspace`: **519 passed, 0 failed, 15 ignored** (총 61 스위트)
  - `rtt-tui` unit tests: **85 passed** (`mouse_browse::tests::progress_bar_seek_ms_endpoints_midpoints_and_clamping` 포함 +1)
  - `liveui_m1_browse_tests` (UT-5): **5 passed**
    - `ut5_sessions_click_double_click_wheel_and_scrolled_list`
    - `ut5_sessions_rename_modal_ignores_list_clicks_and_wheel`
    - `ut5_explorer_click_double_click_wheel_scroll_and_drive_picker`
    - `ut5_playback_transcript_click_double_click_and_wheel`
    - `ut5_playback_progress_bar_seek_ratio_endpoints_and_bounds`
  - `liveui_m0_tests` (UT-1~UT-3): **9 passed**
  - `en_ui_tests`: **4 passed**
  - `notes_ui_tests`: **4 passed**
  - `onboard_ui_tests`: **8 passed**
  - `integration_tests`: **14 passed, 1 ignored**
- `node scripts/sync-version.mjs --check`: 통과 (`0.5.0`)
- `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 118 files`)
- **미검증**: 실제 터미널 창을 띄운 마우스 클릭·더블클릭·휠·진행 막대 탐색(창·소리 금지 규칙에 따라 `TestBackend`로만 검증; 계획서 9장 3번에 따라 사용자 확인 대상).

### 계획과 다르게 한 것

1. **`AudioFileExplorer::render` 시그니처 유지 및 `render_with_hits` 추가**: 기존 `render(&mut self, area, theme, buf)` 호출부(단위 테스트 포함)를 깨지 않도록 `render_with_hits`를 추가하고, 두 메서드가 내부 공통 함수 `render_inner`를 공유하도록 했다.
2. **진행 막대 빠른 연속 클릭(`DoubleClick`) 처리**: 4.1 표의 진행 막대 더블클릭 칸은 `—`이지만, 사용자가 재생 위치를 미세 조정하려고 400ms 안에 같은 칸(±1)을 다시 누를 때 `MouseTracker`가 `DoubleClick`으로 분류하므로 M0의 `Key`/`Tab` 처리와 같은 이유로 `Click`과 동일하게 `SeekTo(ms)`를 보내도록 했다.
3. **진행 막대 비율 분모 `(width - 1)`**: UT-5 요구사항("처음 칸 0, 끝 칸 길이, 중간 비율")을 정확히 만족하고 `duration_ms`를 넘지 않도록 `width >= 2`일 때 `offset / (width - 1)` 정수 비율(`u128`)로 계산하고 `duration_ms`로 상한을 고정했다(`width == 1` 또는 `duration_ms == 0`이면 `0`).
