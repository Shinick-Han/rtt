# W3 보고서 — status bar·live 칸 helper (tuitidy)

- worktree: `C:\Users\user\source\RTT\.worktrees\tu3`
- 브랜치: `rtt/w3-tuitidy` (기준 `main` `aad1e15`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\tu3\target` (WorkBite Task ID 없음, worktree 기본 `target/`)
- 커밋:
  - M1: `5fad111` (`w3: pin status bar and live pane behavior with tests`)
  - M2: `1c332e5` (`w3: share status bar and live pane helpers`)

## 1. 완료한 작업 항목 번호와 미완료 항목

- 완료:
  - **4.5 W3 M1**: `crates/rtt-tui/src/chrome/status_bar/pin_tests.rs` (B-P1: 4개 함수, 180사례) 및 `crates/rtt-tui/src/screens/live/pin_tests.rs` (R-P1: 4개 함수 16사례, U-P1: 2개 함수 10사례, U-P2: 2개 함수 9사례, U-P3: 3개 함수 10사례 — 총 15개 테스트 함수, 225사례) 작성 및 커밋(`5fad111`). M1 제품 코드 변경은 `status_bar.rs` 끝과 `screens/live/mod.rs`의 `#[cfg(test)] mod pin_tests;` 두 선언뿐.
  - **4.6 W3 M2**:
    - **B-1** (`crates/rtt-tui/src/chrome/status_bar.rs`): `build_mode_with_lang_spans`에서 `Applying`·`NeedsRestart`·`Failed` 분기를 하나로 합쳐 언어 글자(`p2`)만 분기하고 span 조립과 폭 계산을 단일 경로로 정리.
    - **R-1** (`crates/rtt-tui/src/screens/live/render.rs`): `finish_translation_pane(sb_area, total_lines, vp, state, buf)` private helper 도입, `render_dialogue_history`와 `render_history` 양쪽에서 호출.
    - **U-1** (`crates/rtt-tui/src/screens/live/mouse.rs`): `scroll_translation_toward(&mut self, target_top, cur_top, max_scroll, refollow_at_bottom)` private helper 도입(`apply_live_scrollbar_drag`는 `true`, `jump_translation_to_timestamp`는 `false` 전달).
    - **U-2** (`crates/rtt-tui/src/screens/live/mouse.rs`): `SelectionHeadTarget` private enum과 `begin_live_selection(&mut self, target, anchor_pos, head_target)` private helper 도입(`SelectStart`와 `mouse_live_select_wheel` 양쪽에서 호출; Say 복사 표시 지우기 → 노트 항목 선택 지우기 → head 구하기 순서 C-3 유지).
  - **4.7 완료 조건**: 전체 검증 통과.
- 미완료 항목: 없음.

## 2. `check.ps1` 실행 결과(마지막 출력)

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
==> cargo test --workspace
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.11.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 173 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

## 3. 인수 기준별 통과 여부와 측정값

| 기준 | 결과 | 측정값 / 확인 방법 |
|---|---|---|
| `scripts\check.ps1` 통과 | 통과 | 종료 코드 `0`, 6단계 전부 통과 (`fmt`, `clippy -D warnings`, `test`, `sync-version`, `check-hangul`, `check-deps`) |
| 테스트 이름 목록 (`cargo test --workspace -q -- --list`) | 통과 | 기준 `main` 989개 → 현재 1,004개 (+15개, 삭제 0개). 추가된 15개 전부 `chrome::status_bar::pin_tests::`(4개)와 `screens::live::pin_tests::`(11개) 아래 |
| M1 → M2 테스트 무변경 (C-5 / V-2) | 통과 | `git diff --stat 5fad111..1c332e5 -- crates/rtt-tui/src/chrome/status_bar/pin_tests.rs crates/rtt-tui/src/screens/live/pin_tests.rs` 출력 0줄, 기존 테스트 파일 변경 0줄 |
| 4.6 단일 위치 확인 | 통과 | `render.rs` `sync_translation_selectable_lines(` 1회, `mouse.rs` `scroll_up_live(cur_top - target_top)` 1회, `mouse.rs` `self.live.say.copied_id = None` 1회, `status_bar.rs` `(p2, muted, lang_hit)` 1회 (`Select-String -SimpleMatch`) |
| `#[allow(..)]` 미사용 (C-6) | 통과 | `git diff main` 내 `#[allow` 0건, 모든 helper 인자 수 ≤ 5 (clippy 7개 상한 미만) |
| 소유 경로 준수 (C-7) | 통과 | `git diff --stat main` 변경 파일 7개 전부 W3 소유 경로(`status_bar.rs`, `status_bar/pin_tests.rs`, `live/mod.rs`, `live/render.rs`, `live/mouse.rs`, `live/pin_tests.rs`, `reports/W3-tuitidy.md`) |

## 4. 계약에서 벗어난 점, 임시 우회

- 없음. 모든 고정 사례(B-P1, R-P1, U-P1, U-P2, U-P3)를 고정했고 "고정 못 함" 분기 없음.

## 5. 열린 질문

- 없음.
