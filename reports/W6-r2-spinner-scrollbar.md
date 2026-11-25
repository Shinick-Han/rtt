# W6 R2 보고서 — 답변 생성 중 스피너 + 기록 영역 스크롤바

- 작성일: 2026-11-25
- 브랜치: `rtt/w6-tui`
- worktree: `C:\Users\user\source\RTT\.worktrees\w6`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w6\target` (WorkBite Task ID 없음)
- 증거 CSV: `C:\Users\user\source\evidence\rtt\w6-r2-demo-60s.csv`

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (R2-1 ~ R2-2)

#### R2-1. 답변 생성 중 진행 표시(스피너)
- 의존성: 루트 `Cargo.toml` `[workspace.dependencies]`에 `throbber-widgets-tui = "0.11.1"` 추가 및 `crates/rtt-tui/Cargo.toml` 연결. `cargo tree -p rtt-tui -e normal` 확인 결과 `throbber-widgets-tui`가 `ratatui v0.30.2` 외 추가 외부 크레이트를 끌어오지 않았고 `slint`/`winit` 일치 0건.
- 상태 및 타이머 (`crates/rtt-tui/src/state.rs`, `crates/rtt-tui/src/runner.rs`):
  - `TuiState`에 `ThrobberState`, `next_spinner_tick: Option<Instant>`, `SPINNER_TICK_INTERVAL = 100ms`, `next_timer_deadline()` 추가.
  - `ReplyState::Generating` 진입 시에만 스피너 타이머를 가동하고, `tick(now)`가 약 100ms마다 `calc_next()`를 호출해 `dirty = true`를 반환한다.
  - `Idle`/`Structured`/`Raw`/`Failed` 전환 시 `next_spinner_tick = None`으로 해제되어 Generating이 아닐 때는 주기적 다시 그리기가 0회다.
- 렌더링 (`crates/rtt-tui/src/render.rs`):
  - 답변 생성 중 하단 오른쪽 안내 자리에 `BRAILLE_SIX` 점자 스피너(1칸, `unicode-width` 검증: 6개 기호 모두 폭 1칸) + 공백 1칸 + `"추천 중 · q 종료"`(말줄임표 `…` 제거, 좁은 폭 축약 `"추천 중"`)를 색 없이 `Modifier::DIM`만으로 렌더링.

#### R2-2. 기록 영역 스크롤바
- 의존성 추가 없이 `ratatui::widgets::{Scrollbar, ScrollbarOrientation, ScrollbarState}` 사용.
- 배치 및 폭 예약 (`crates/rtt-tui/src/render.rs`):
  - 기록 영역 맨 오른쪽 1칸을 항상 비워 두어(`text_w = area.width - 1`) 스크롤바가 나타나거나 사라질 때 글이 다시 접히지 않게 했다.
  - `CurrentSentenceRenderer`에 넘기는 `CurrentSentenceInput.width`와 렌더링 `Rect.width`도 `area.width - 1`로 맞췄다.
  - 답변 영역과 하단 줄은 전체 폭(`area.width`)을 그대로 사용한다.
- 표시 조건 및 모양:
  - `!state.is_following() && total_lines > viewport_h`일 때만 오른쪽 예약 칸에 `Scrollbar`를 그린다. 따라가는 중에는 아무것도 그리지 않는다.
  - `begin_symbol(None)`, `end_symbol(None)`, `track_symbol(None)`, `thumb_symbol("│")` (`SCROLLBAR_THUMB_SYMBOL`), `thumb_style(Style::default().add_modifier(Modifier::DIM))` — 색 없이 thumb만 표시.
  - `ScrollbarState::new(max_scroll + 1).viewport_content_length(viewport_h).position(scroll_top)`로 전체 줄 수와 뷰포트 높이에 비례하는 thumb 길이·위치를 계산.

#### 문서 갱신
- `docs/tui-plan.md` 2.3, 3.1, 3.2, 3.6 갱신.
- `crates/rtt-tui/README.md` 답변 생성 중 스피너 및 기록 스크롤바 설명 갱신.

### 미완료 / 미검증
- 실제 `LiveCaptions.exe`·실제 OpenAI API 연동 실행: 지시서 제한에 따라 **미검증**(실호출 0회).
- Windows Terminal 실화면에서의 `BRAILLE_SIX` 글리프 및 `│` thumb 육안 확인: `unicode-width` 1칸 폭과 `TestBackend` 셀 위치·스타일 단위 테스트로 검증했고, 실제 콘솔 창에서는 release `demo` 60초 idle 실행으로 정상 동작·종료를 확인함.

## 2. `scripts\check.ps1` 실행 결과

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 10.84s
==> cargo test --workspace
...
ALL CHECKS PASSED
```

- 전체 워크스페이스 테스트 합계: **166 passed, 0 failed, 3 ignored** (R1 기준 163 + 신규 R2 테스트 3개; `rtt-tui` unit 25 + integration 2 = 27개).
- `crates/rtt-tui/src`·`examples` 비-테스트 영역 `unwrap`/`expect`/`panic!`/`unsafe` 검사: **0건**.

## 3. 건별 테스트 목록 및 자원 측정

### 테스트 목록
- **R2-1 (스피너 & 재렌더 조건)**:
  - `state::tests::spinner_tick_only_dirties_during_generating_and_is_idle_otherwise` — (a) Generating 중 100ms 간격으로만 `tick`이 `true` 반환 및 인덱스 진행, (b) Idle/Structured/Raw/Failed에서 `next_timer_deadline() == None` 및 `tick` 항상 `false`
  - `render::tests::renders_spinner_left_of_generating_label_at_widths_40_and_80` — `BRAILLE_SIX` 6개 기호 모두 `display_width == 1` 검증, 폭 40·80에서 스피너 1칸 + `" 추천 중 · q 종료"` 위치·DIM 스타일·색 없음 검증, 100ms 경과 후 다음 프레임 전환 검증
  - `render::tests::renders_all_five_reply_states_and_copied_indicator` — Generating에서 `"추천 중"`(말줄임표 없음)과 점자 스피너 표시 확인
- **R2-2 (기록 영역 스크롤바 & 예약 폭)**:
  - `render::tests::renders_scrollbar_only_when_scrolled_up_and_reserves_rightmost_column` — 폭 40·80·120에서 (a) 따라가기 중 오른쪽 칸 전체 공백, (b) 맨 위/중간 스크롤 시 `│` thumb(DIM, 색 없음, track·화살표 없음) 표시 및 위치 이동, (c) `End` 복귀 시 스크롤바 소멸, (d) `CurrentSentenceRenderer`에 `area.width - 1`(80 → 79) 전달 확인
  - `render::tests::renders_cleanly_across_widths_40_80_120_and_heights_10_30` — 예약 폭 기준 전체 렌더링 및 색 제약 유지 확인

### R2-1 60초 release `demo` 자원 측정 (idle 기준, 답변 요청 없음)
- 측정 방법: `cargo build -p rtt-tui --release --example demo --bin rtt-tui` 후 최소화 콘솔(`Start-Process -WindowStyle Minimized`)에서 `target\release\examples\demo.exe --exit-after-ms 60000`을 60초 실행하며 `scripts\measure.ps1 -TargetPid <PID> -DurationSeconds 60 -IntervalSeconds 1 -OutCsv C:\Users\user\source\evidence\rtt\w6-r2-demo-60s.csv` 측정(60샘플, `exited_early=False`, 정상 종료 코드 0).
- 결과:
  - Working Set: `min=5.875 MB`, `avg=5.904 MB`, `max=5.922 MB`, `final=5.898 MB` (목표 ≤ 20 MB)
  - Private Bytes: `min=1.344 MB`, `avg=1.393 MB`, `max=1.434 MB`, `final=1.363 MB`
  - **평균 CPU (1코어 대비)**: **`0.29%`** (`max_interval=3.07%`, `delta_cpu=0.1719s`, 목표 ≤ 1% 통과)

## 4. 계약에서 벗어난 점, 임시 우회

- 없음. 변경 범위는 `crates/rtt-tui`, 루트 `Cargo.toml`, `Cargo.lock`, `docs/tui-plan.md`, `reports/W6-r2-spinner-scrollbar.md`에만 국한했고 다른 crate는 건드리지 않았다.

## 5. 열린 질문

- 없음.
