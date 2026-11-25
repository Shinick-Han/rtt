# W6 S2 보고서 — 터미널 앱 `rtt-tui` 구현 및 검증

- 작성일: 2026-11-25
- 브랜치: `rtt/w6-tui`
- worktree: `C:\Users\user\source\RTT\.worktrees\w6`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w6\target` (WorkBite Task ID 없음)
- 증거 CSV: `C:\Users\user\source\evidence\rtt\w6-s2-demo-60s.csv`

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (S2)
- 루트 `Cargo.toml` `[workspace.dependencies]`에 `ratatui = "0.30.2"`, `unicode-width = "0.2"`, `rtt-tui = { path = "crates/rtt-tui" }` 추가(`crossterm`은 별도 추가 없이 `ratatui::crossterm` 재수출만 사용).
- `crates/rtt-tui` 신설 (`#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`):
  - `src/wrap.rs`: `unicode-width` 기반 한글/영어 혼합 줄바꿈·폭 계산·말줄임(`wrap_text`, `display_width`, `truncate_to_width`).
  - `src/current_renderer.rs`: 현재 문장 그리기 분리 trait `CurrentSentenceRenderer` (`measure_height`, `render`) 및 기본 구현 `BoldCurrentRenderer` (3.4).
  - `src/state.rs`: `TuiState` (`UiUpdate` 6종 처리, `rtt-uicommon::format`·`HistoryIndex(2,000)` 재사용, 3.5 전체 키 처리 + Windows `KeyEventKind::Release` 필터링, `follow`/`scroll_top` 스크롤, 1초 `복사됨` 타이머).
  - `src/render.rs`: 3.1~3.4 화면 배치(기록 영역 / 답변 영역 + 상단 가로줄 1줄 / 안내 줄 / 하단 비용·키 안내 줄), 기본 전경·배경색 + `BOLD`/`DIM` + 오류만 ANSI `Red`.
  - `src/terminal.rs`: TTY 확인(`is_stdout_terminal`), `TerminalGuard<O>` Drop 복구 가드, `install_panic_restore_hook` 멱등 panic 복구, 마우스 캡처 미활성, 터미널 제목 `"RTT"`.
  - `src/runner.rs`: 비차단 `TuiSink`, 단일 주 스레드 이벤트 루프(변경/리사이즈/타이머 만료 시에만 재렌더, idle poll 33ms로 100ms 이내 반영), `HotkeyHandle`·`copy_text_to_clipboard` 연동, `rtt_runtime::assembly::prepare_assembly` + `AssembledRuntime::start` 공용 조립.
  - `src/main.rs`: 비-TTY 체크(stderr 1줄, 종료 코드 1) → `SingleInstanceGuard::acquire_default()`(`RTT가 이미 실행 중입니다.`, 종료 코드 1) → `resolve_data_dir`·`init_file_logger` → `run_tui_app`.
  - `examples/demo.rs`: 오프라인 합성 문장 시연 예제(열림 → 중간 번역 → 닫힘 → 번역 실패 1회, `r` 가짜 답변 3개, 선택 `--exit-after-ms`).
  - `tests/integration_tests.rs`: `ReplaySource` + `FakeTranslator` + `FakeReplySuggester` + `AssembledRuntime` → `TuiState` → `TestBackend` 통합 테스트 및 비-TTY 종료 테스트.
  - `README.md`: 실행 방법, 키 조작, 창 버전과 다른 점 정리.

### 미완료 / 제한으로 인한 미검증
- 실제 `LiveCaptions.exe` + 실제 OpenAI API에 붙이는 `rtt-tui.exe` 라이브 실행: 지시서 제한(사용자 `rtt.exe` 실행 중, 실제 OpenAI 호출 0회)에 따라 **미검증**.
- 실제 Windows 한글 IME 조합 중(`ㄱ`/`ㅂ`) 콘솔 키 입력 전달: 단위 테스트(`KeyCode::Char('ㄱ' | 'ㅂ')`)로 매핑은 검증했으나, 실제 IME 조합 상태 콘솔 입력은 **미검증**.
- 실제 콘솔 프로세스 강제 panic 시 화면 복구: 단위 테스트(`guard_and_panic_hook_restore_exactly_once_on_panic`, `guard_restores_on_unwind_drop_without_hook`)로 검증했고, 실제 콘솔에서는 정상 종료 복구(`demo.exe --exit-after-ms 60000`, 종료 코드 0)만 확인. 강제 panic의 실제 콘솔 육안 확인은 **미검증**.

## 2. `scripts\check.ps1` 실행 결과

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.73s
==> cargo test --workspace
...
ALL CHECKS PASSED
```

- 전체 워크스페이스 테스트 합계: **161 passed, 3 ignored** (S1 기준 139 passed + `rtt-tui` unit 20 + `rtt-tui` integration 2).

## 3. 인수 기준별 통과 여부와 측정값

| # | 기준 | 결과 | 근거 / 측정값 |
|---|---|---|---|
| S2-1 | `scripts\check.ps1` 통과 | 통과 | `ALL CHECKS PASSED` (161 passed, 3 ignored, 종료 코드 0) |
| S2-2 | `rtt-tui`에 Slint 없음 | 통과 | `cargo tree -p rtt-tui -e normal` 에서 `slint\|winit` 일치 **0건** |
| S2-3 | `TestBackend` 화면 그리기 자동 테스트 | 통과 | 아래 6개 테스트 통과 (빈 상태, 항목 상태 4종, 현재 문장 굵게 강조, 자막 상태 3종, 알림, 답변 상태 5종, 복사됨, 폭 40·80·120 × 높이 10·30, 교체 가능 렌더러) |
| S2-4 | 줄바꿈 테스트 | 통과 | 아래 6개 테스트 통과 (한글만, 영어만, 섞임, 공백 없는 긴 토큰, 폭 1~3 극단, 말줄임; 폭 초과 0건*, 글자 손실 0건) |
| S2-5 | 상태 전이 테스트 | 통과 | 아래 4개 테스트 통과 (`UiUpdate` 6종, 3.5 키 전부, 따라가기 켜짐/꺼짐, 2,000개 상한) |
| S2-6 | 통합 테스트 (`ReplaySource` + 가짜 번역기 + `AssembledRuntime`) | 통과 | `replay_source_and_fake_translator_through_assembled_runtime_render_expected_tui_screen`, `non_tty_stdout_exits_with_code_one_without_entering_tui` 통과 |
| S2-7 | 터미널 복구 (Drop + panic + 실제 콘솔) | 통과(부분 미검증 명시) | 단위 테스트 3개 통과 + 실제 최소화 콘솔에서 `demo.exe --exit-after-ms 60000` 실행 후 `DEMO_EXITED_CLEANLY=True EXIT_CODE=0` 확인 (강제 panic의 실제 콘솔 육안 확인은 미검증) |
| S2-8 | release `demo` 60초 자원 측정 | 통과 | Working Set **avg 6.646 MB / max 6.668 MB** (목표 ≤ 20 MB), Private **avg 1.426 MB / max 1.469 MB**, 평균 CPU(1코어 대비) **0.08%** (목표 ≤ 1%) |
| S2-9 | 런타임 경로 `unwrap`/`expect`/`panic!` 0건, `rtt-tui` `unsafe` 0건 | 통과 | `crates/rtt-tui/src`·`examples` 비-테스트 영역 정규식 검사 **0건**, 전 크레이트 `#![forbid(unsafe_code)]` 적용 |
| S2-10 | `crates/rtt-tui/README.md` | 통과 | 실행 방법, 키 조작, 창 버전과 다른 점 작성 완료 |

\* S2-4 폭 1 극단 참고: 전각 한글 1글자의 표시 폭은 2칸이므로 `max_width == 1`에서는 글자 손실 0건을 지키기 위해 해당 1글자를 단독 줄로 배치한다(`max_width >= 2`에서는 전 줄 엄격히 `width <= max_width`, `max_width == 1` ASCII는 `width <= 1`).

### S2-3 ~ S2-7 자동 테스트 목록 (`rtt-tui`, 총 22개)

- **S2-3 (`src/render.rs`, `src/current_renderer.rs`)**:
  - `current_renderer::tests::bold_renderer_omits_empty_pending_korean_and_bolds_done_korean`
  - `render::tests::renders_empty_state_with_cost_and_hints`
  - `render::tests::renders_all_four_entry_states_and_current_bold_emphasis`
  - `render::tests::renders_all_three_source_statuses_and_notice`
  - `render::tests::renders_all_five_reply_states_and_copied_indicator`
  - `render::tests::renders_cleanly_across_widths_40_80_120_and_heights_10_30`
  - `render::tests::custom_current_sentence_renderer_plugs_in_without_layout_changes`
- **S2-4 (`src/wrap.rs`)**:
  - `wrap::tests::wrap_korean_only_fits_width_without_loss`
  - `wrap::tests::wrap_english_only_preserves_words_and_width`
  - `wrap::tests::wrap_mixed_korean_and_english_text`
  - `wrap::tests::wrap_long_unbroken_token_splits_at_width`
  - `wrap::tests::wrap_extreme_narrow_widths_one_to_three`
  - `wrap::tests::truncate_to_width_respects_cjk_cell_boundaries`
- **S2-5 (`src/state.rs`)**:
  - `state::tests::applies_all_six_ui_update_variants_and_alert_priority`
  - `state::tests::handles_all_3_5_keys_including_korean_and_release_filtering`
  - `state::tests::follow_mode_pauses_on_scroll_up_stays_stationary_on_new_entries_and_resumes_on_end`
  - `state::tests::enforces_history_2000_entry_cap_via_history_index`
- **S2-6 (`tests/integration_tests.rs`)**:
  - `replay_source_and_fake_translator_through_assembled_runtime_render_expected_tui_screen`
  - `non_tty_stdout_exits_with_code_one_without_entering_tui`
- **S2-7 (`src/terminal.rs`)**:
  - `terminal::tests::guard_restores_once_on_normal_drop_and_error_return`
  - `terminal::tests::guard_and_panic_hook_restore_exactly_once_on_panic`
  - `terminal::tests::guard_restores_on_unwind_drop_without_hook`

### S2-8 자원 측정 상세

- 측정 방법: `cargo build -p rtt-tui --release --example demo --bin rtt-tui` 후 `target\release\examples\demo.exe --exit-after-ms 60000`을 최소화 콘솔(`Start-Process -WindowStyle Minimized`, 콘솔 창 1회/3회 제한 이내)로 기동하고 `scripts\measure.ps1 -TargetPid <PID> -DurationSeconds 60 -IntervalSeconds 1 -OutCsv C:\Users\user\source\evidence\rtt\w6-s2-demo-60s.csv`로 60초 측정(60샘플, `exited_early=False`, 정상 종료 코드 0).
- 결과:
  - Working Set: `min=6.480 MB`, `avg=6.646 MB`, `max=6.668 MB`, `final=6.637 MB` (목표 ≤ 20 MB, 60초간 증가 추세 없음)
  - Private Bytes: `min=1.352 MB`, `avg=1.426 MB`, `max=1.469 MB`, `final=1.352 MB`
  - CPU (1-core %): `avg=0.08%`, `max_interval=3.06%`, `delta_cpu=0.0469s` (목표 ≤ 1%)
  - Release 바이너리 크기: `rtt-tui.exe` 4,898,304 bytes (4.67 MB), `demo.exe` 526,336 bytes (514 KB)

## 4. 계약에서 벗어난 점, 임시 우회, `rtt-ui`와의 의도적 차이

- 계약 이탈 및 임시 우회: **없음**. `ratatui::crossterm` 재수출만으로 모든 이벤트·터미널 제어가 동작해 별도 `crossterm` 의존성 추가 불필요.

### `rtt-ui`와 의도적으로 다르게 한 점 (3.1 요구)

| 항목 | `rtt-ui` (Slint 창) | `rtt-tui` (터미널) | 이유 |
|---|---|---|---|
| `ReplyState::Generating` 표시 | 하단 우측 버튼을 비활성 `"추천 중…"`으로 표시 | 하단 우측 키 안내 자리에 `"추천 중… · q 종료"` 표시 | 터미널에 버튼이 없으며, 하단 우측 슬롯이 `rtt-ui` 버튼 위치와 1:1 대응 |
| 단일 실행 충돌 처리 | 기존 창을 앞으로 가져오고 종료 코드 0 | stderr에 `"RTT가 이미 실행 중입니다."` 1줄 출력 후 종료 코드 1 | `docs/tui-plan.md` 3.7 명세 |
| `always_on_top` / `window.json` | 적용·저장 | 미사용 | `docs/tui-plan.md` 3.7 명세 |
| 2,000개 축출 시 스크롤 보정 | `ListView` 모델 교체 | `follow == false`일 때 축출 행 수만큼 `scroll_top`을 근사 보정해 보는 위치 유지 | 3.3 스크롤 위치 고정 요구 |

### 참고 사항 (Cargo 경고)
- `rtt-ui`와 `rtt-tui` 모두 `examples/demo.rs`를 두어 `cargo test --workspace` 시 Cargo가 `output filename collision at target\debug\examples\demo.exe` 경고를 낸다(`docs/tui-plan.md` 3.8이 `cargo run -p rtt-tui --example demo`를 지정하고 `rtt-ui/examples/demo.rs`는 범위 밖). `scripts\check.ps1`(clippy `-D warnings` 포함)은 정상 통과한다.

## 5. 열린 질문

- 없음. S1·S2 모든 자동/측정 기준을 통과하여 완료 보고한다.
