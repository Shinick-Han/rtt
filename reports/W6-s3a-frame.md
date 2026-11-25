# W6 S3a 보고서 — 화면 구조 (틀·탭·상태 줄·좁은 창 폴백·테마 역할)

- 작성일: 2026-11-25
- 브랜치: `rtt/w6-tui`
- worktree: `C:\Users\user\source\RTT\.worktrees\w6`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w6\target` (WorkBite Task ID 없음)

## 1. 변경 요약

### 완료 (S3a)
- **U-1 틀과 전체 배치 (`crates/rtt-tui/src/render.rs`)**:
  - `width >= 40 && height >= 10`일 때 둥근 모서리 한 겹 틀(`╭ ╮ ╰ ╯ ─ │`, `rule` 색, 배경색 0건) 렌더링.
  - 틀 안쪽 좌우 여백 1칸(`x = 1` 공백, `x = W - 2` 실시간 스크롤바 전용), 내용 영역 `x = 2..W-3` (`width = W - 4`)으로 기존 실시간 화면(기록·답변·안내 줄)을 이동.
  - 틀 아랫선 오른쪽에 키 안내(`Enter 답변 · F2 녹음 · Tab 화면`, 답변 열림 시 `1-3 복사 · Enter 다시 · Esc 닫기`, 답변 생성 중 스피너 + `추천 중 · q 종료`) 배치.
- **U-2 탭 (`crates/rtt-tui/src/state.rs`, `src/render.rs`)**:
  - `ActiveTab`(`Live`/`Sessions`/`Player`) 추가, 틀 윗선 안에 인라인 배치.
  - 활성 탭은 `primary_bold`, 비활성 탭은 `muted`, 구분점(`·`)은 `rule`.
  - 재생기가 닫혀 있으면(`player_open == false`) `재생` 탭을 숨김(`실시간 · 세션`).
  - 세션·재생 화면은 S3b 연결 전 빈 자리(`세션 화면 (준비 중)`, `재생 화면 (준비 중)`)로 배치.
- **U-3 틀 밖 상태 줄 (`crates/rtt-tui/src/state.rs`, `src/render.rs`)**:
  - 틀 아래 맨 끝 줄(좌우 1칸 여백)에 왼쪽 녹음 표시(`●` `recording` 색 + `HH:MM:SS` `body` + 3칸 레벨 미터 `▁▂▃▄▅▆▇█` `muted` + 세션 이름 `muted`, 녹음 중이 아니면 비움), 오른쪽 모드(`번역`/`전사`/`녹음만`, `body`) · 비용(`muted`) 표시.
  - 폭이 부족하면 `세션 이름 → 레벨 → 비용` 순서로 축소·생략하고 모드와 녹음 표시(`● HH:MM:SS`)는 끝까지 유지.
- **U-4 좁은 창 대응 (`crates/rtt-tui/src/render.rs`)**:
  - `width < 40 || height < 10`(예: `39x9`)이면 틀·탭을 그리지 않고 기존 R3b 배치(`render_frameless_live`)로 폴백. 폭 `0..=4` 극단에서도 패닉·폭 초과 0건.
- **U-5 테마 역할 추가 (`crates/rtt-tui/src/theme.rs`)**:
  - `Theme::selected()` 추가: `dark` bg `#37373d`, `light` bg `#e4e4e4`, `plain` `REVERSED`(배경색을 쓰는 유일한 역할).
  - `Theme::recording()` 추가: `self.danger()` (`#f14c4c` / `#c62828` / ANSI `Red`).
- **U-6 전역 탭 전환 키 (`crates/rtt-tui/src/state.rs`)**:
  - `Tab` / `Shift+Tab`(`KeyCode::BackTab` 및 `Shift+Tab`)으로 가시 탭 순환 연결. 실시간 전용 키는 `ActiveTab::Live`에서만 동작, 전역 종료(`q`/`Q`/`ㅂ`/`Ctrl+C`)는 전체 탭에서 동작.

### 미완료 / 다음 단계 대기
- S3b(세션·재생 화면, `SessionBackend` 연동, 파일 탐색기): 오케스트레이터의 S0 `main` 병합 통지 대기.
- S4(실제 `start_gated` + `SessionController` + `rtt-audio` 조립): W7·W8·W9 병합 통지 대기.

## 2. 규칙 번호 ↔ 테스트 이름 표

| 규칙 | 테스트 이름 | 검증 내용 |
|---|---|---|
| U-1 | `render::tests::renders_empty_state_with_frame_tabs_hints_and_status` | 둥근 틀(`╭ ╮ ╰ ╯`), 윗선 탭, 아랫선 키 안내, 상태 줄 확인 |
| U-1 | `render::tests::renders_scrollbar_only_when_scrolled_up_and_reserves_inner_column` | 틀 안쪽 좌우 여백(`x=1`, `x=W-2`), `CurrentSentenceRenderer` 폭(`W-4`), 스크롤바 thumb 확인 |
| U-2 | `render::tests::s3a_tabs_show_player_only_when_open_and_status_bar_shrinks_in_u3_priority` | 재생 닫힘 시 `재생` 탭 숨김, 열림 시 3탭 표시, 활성 탭 `BOLD` 확인 |
| U-2 / U-6 | `state::tests::tab_and_shift_tab_cycle_visible_tabs_and_hide_player_when_closed` | `Tab`/`Shift+Tab`(`BackTab`) 순환, `player_open=false` 시 `Player` 제외·폴백 |
| U-3 | `state::tests::formats_recording_hms_and_single_cell_level_meter` | `HH:MM:SS` 및 3칸 레벨 미터(`▁`..`█` 각 1칸 폭) 확인 |
| U-3 | `render::tests::s3a_tabs_show_player_only_when_open_and_status_bar_shrinks_in_u3_priority` | 녹음 중/대기 상태 줄 표시 및 좁은 폭 축약 순서(세션 이름→레벨→비용, 모드·녹음 유지) |
| U-4 | `render::tests::s3a_five_sizes_and_three_themes_render_frame_and_39x9_fallback_without_panic` | 5종 크기(`120x40`, `80x24`, `60x16`, `40x10`, `39x9`) × 3종 테마(`dark`/`light`/`plain`), `39x9` 틀 없는 R3b 폴백, 폭 `0..=4` 패닉 0건 |
| U-4 | `render::tests::frameless_narrow_layout_keeps_spacer_at_height_8_and_omits_at_height_7` | 좁은 높이(7·8) R3b 폴백 경계값 유지 확인 |
| U-5 | `theme::tests::palette_roles_match_spec_with_no_bg_and_no_dim_on_dark_and_light` | `selected`(dark `#37373d`, light `#e4e4e4`, plain `REVERSED`), `recording`(=`danger`), 비-`selected` 역할 bg 0건·dark/light DIM 0건 |
| U-5 | `render::tests::renders_dark_and_light_theme_roles_without_dim_or_background` | 틀·탭·실시간 본문·답변·상태 줄 전 역할 색 및 dark/light DIM 0건·bg 0건 확인 |

## 3. `scripts\check.ps1` 실행 결과

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2.30s
==> cargo test --workspace
...
ALL CHECKS PASSED
```

- 전체 워크스페이스 테스트 합계: **177 passed, 0 failed, 3 ignored** (`rtt-tui` unit 35 + integration 3 = 38개).
- `crates/rtt-tui/src`·`examples` 비-테스트 영역 `unwrap`/`expect`/`panic!`/`unsafe` 검사: **0건**.

## 4. 추가한 의존성

- 없음 (S3a에서 새 의존성 미추가).

## 5. 미검증 항목

- 실제 콘솔 창에서의 S3a 화면 육안 확인 및 실제 `LiveCaptions.exe`·OpenAI 호출: 지시서 범위·제한에 따라 **미검증**(`TestBackend` 단위·통합 테스트로 검증 완료).
