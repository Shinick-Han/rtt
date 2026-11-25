# W6 R1 수정 보고서 — Panic Hook 범위 제한, IME 안전 키, 현재 문장 중간 번역 강조

- 작성일: 2026-11-25
- 브랜치: `rtt/w6-tui`
- worktree: `C:\Users\user\source\RTT\.worktrees\w6`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w6\target` (WorkBite Task ID 없음)

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (R1-1 ~ R1-3)

#### R1-1. Panic hook을 TUI 스레드로 한정 (`crates/rtt-tui/src/terminal.rs`, `crates/rtt-tui/src/lib.rs`)
- `install_panic_restore_hook`에 TUI 스레드 `ThreadId` 인자를 추가하고 `LiveTerminal::enter`에서 `thread::current().id()`를 기록한다.
- 판단 로직을 순수 함수 `dispatch_panic_hook` + `PanicHookAction`(`ForwardOnly` / `RestoreAndForward` / `SuppressAndLog`)으로 분리:
  1. `restored == true`(이미 화면 복구 완료)이면 터미널 복구 없이 `prev` hook만 호출(`ForwardOnly`).
  2. panic 스레드가 TUI 스레드이면 1회만 복구 후 `prev` hook 호출(`RestoreAndForward`).
  3. 다른 스레드(`captions` 등)에서 panic이 나면 터미널을 복구하지 않고(`restored`는 `false` 유지), `prev` hook도 호출하지 않으며(stderr 출력 금지), `log::error!(target: "rtt_tui", ...)`로 스레드 이름·위치(`file:line:col`)·메시지를 파일 로그에 기록(`SuppressAndLog`).

#### R1-2. 한글 IME 안전 키(`Enter`/`Space`) 및 하단 안내·README 갱신
- `crates/rtt-tui/src/state.rs`: 답변 요청 키에 `KeyCode::Enter`, `KeyCode::Char(' ')` 추가(`r`/`R`/`ㄱ`와 동일, `Ctrl`/`Alt` 조합 제외, 생성 중 무시 규칙 동일). 종료 키(`q`/`Q`/`ㅂ`/`Ctrl+C`)는 그대로 유지.
- `crates/rtt-tui/src/render.rs`: 하단 키 안내 및 좁은 폭 축약 후보 갱신:
  - 평상시: `Enter 답변 · q 종료` → 좁은 폭 `Enter · q`
  - 답변 열림: `1-3 복사 · Enter 다시 · Esc 닫기` → 좁은 폭 `1-3 복사 · Enter · Esc` → `1-3 · Esc`
  - 생성 중: `추천 중… · q 종료` → `추천 중…` (유지)
- `crates/rtt-tui/README.md`: 키 표에 `Enter`, `Space` 추가 및 한글 입력 상태에서 `r`·`q` 조합 지연 가능성과 `Enter`·`Ctrl+C` 상시 동작 안내 추가.
- `docs/tui-plan.md`: 3.1 하단 줄 안내 및 3.5 키 표 동기화.

#### R1-3. 현재 문장 중간 번역(`Pending`) 강조 규칙 변경
- `docs/tui-plan.md` 3.2: 현재 문장의 한국어는 완료(`Done`)와 중간 번역(`Pending`) 모두 굵게, 영어는 흐리게; 지난 항목은 한국어 완료 보통, 중간 번역(`Pending`)·영어 흐리게; 번역 실패(`번역 실패`)는 현재·지난 항목 모두 흐리게로 명세 수정.
- `crates/rtt-tui/src/current_renderer.rs`: `BoldCurrentRenderer`에서 `RowStateKind::Done | RowStateKind::Pending` 모두 `Modifier::BOLD`, `RowStateKind::Failed`만 `Modifier::DIM`으로 변경.
- `crates/rtt-tui/src/render.rs`: 지난 항목 규칙(`Done` 보통, `Pending`·`Failed` 흐리게) 유지 확인 및 테스트 보강.

### 미완료 / 미검증
- 실제 `LiveCaptions.exe`·실제 OpenAI 호출 및 실제 Windows Terminal 한글 IME 인터랙티브 입력 확인은 지시서 제한에 따라 **미검증**(단위·통합 테스트로 상태 전이 및 렌더링 검증).

## 2. `scripts\check.ps1` 실행 결과

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.67s
==> cargo test --workspace
...
ALL CHECKS PASSED
```

- 전체 워크스페이스 테스트 합계: **163 passed, 0 failed, 3 ignored** (기존 161 + 신규 R1-1 테스트 2개).
- `crates/rtt-tui/src`·`examples` 비-테스트 영역 `unwrap`/`expect`/`panic!`/`unsafe` 검사: **0건**.

## 3. 건별 테스트 목록

- **R1-1 (`crates/rtt-tui/src/terminal.rs`)**:
  - `terminal::tests::panic_hook_ignores_other_thread_panic_and_keeps_terminal_active` — 다른 스레드 panic 시 `leave` 0회, `prev_hook` 0회, `log` 1회, `restored == false` 유지 확인 후 Drop 시 `leave` 1회 확인
  - `terminal::tests::panic_hook_restores_once_for_tui_thread_and_forwards_only_after_restore` — (b) TUI 스레드 panic 시 `leave` 1회 + `prev_hook` 1회(이후 Drop에서 중복 `leave` 없음), (c) 복구 완료 후 TUI/백그라운드 스레드 panic 시 추가 `leave` 0회 + `prev_hook`만 호출 확인
  - `terminal::tests::guard_restores_once_on_normal_drop_and_error_return` (기존 유지)
  - `terminal::tests::guard_and_panic_hook_restore_exactly_once_on_panic` (기존 유지)
  - `terminal::tests::guard_restores_on_unwind_drop_without_hook` (기존 유지)
- **R1-2 (`crates/rtt-tui/src/state.rs`, `src/render.rs`, `tests/integration_tests.rs`)**:
  - `state::tests::handles_all_3_5_keys_including_korean_and_release_filtering` — `Enter`/`Space` 답변 요청, `Ctrl+Enter`/`Alt+Space` 무시, 생성 중 `Enter`/`Space` 무시 검증
  - `render::tests::renders_empty_state_with_cost_and_hints` — `Enter 답변 · q 종료` 검증
  - `render::tests::renders_all_five_reply_states_and_copied_indicator` — `Enter 답변 · q 종료`, `1-3 복사 · Enter 다시 · Esc 닫기` 검증
  - `render::tests::renders_cleanly_across_widths_40_80_120_and_heights_10_30` — 폭 40 축약(`1-3 복사 · Enter · Esc`) 및 폭 24 축약(`Enter · q`) 검증
  - `replay_source_and_fake_translator_through_assembled_runtime_render_expected_tui_screen` — 통합 테스트 안내 문구 갱신
- **R1-3 (`crates/rtt-tui/src/current_renderer.rs`, `src/render.rs`)**:
  - `current_renderer::tests::bold_renderer_bolds_done_and_partial_korean_and_dims_failed_and_english` — 현재 문장 `Pending`(중간 번역)·`Done` 모두 `BOLD`, `Failed`·영어 `DIM` 검증
  - `render::tests::renders_all_four_entry_states_and_current_bold_emphasis` — 현재 문장 `Translating` `BOLD`, 지난 항목 `Done` 보통 / `Translating` `DIM` / `Failed` `DIM`, 현재 문장 `Failed` `DIM` 검증

## 4. 계약에서 벗어난 점, 임시 우회

- 없음. 변경 파일은 `crates/rtt-tui/`, `docs/tui-plan.md`, `reports/W6-r1-fixes.md` 범위 안에만 국한했고 다른 crate는 수정하지 않았다.

## 5. 열린 질문

- 없음.
