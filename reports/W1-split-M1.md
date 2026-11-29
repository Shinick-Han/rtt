# W1 보고서 — 첫 실행 화면·실행 루프 정리 M1 (SPLIT-M1)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- Branch: `rtt/w1-split`
- Base: `main` (`d9a1884`)
- Code commits:
  - `e03c982` — `w1: add pinning tests for onboarding and runner branches`
  - `452959f` — `w1: migrate onboarding key handling and hints to keymap`
  - `0367768` — `w1: split render_onboarding_in_buffer into per-step renderers`
  - `c71f580` — `w1: split runner loops and remove too_many_arguments`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`

---

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료 (`docs/split-plan.md` 4.1 및 `docs/tasks/W1-split.md` M1 전체)

1. **나누기 전 고정 단위 테스트 추가 (`e03c982`, P-3)**:
   - 기존 통합 테스트가 덮지 않던 첫 실행 화면·러너 갈래를 리팩터링 전에 단위 테스트 8건으로 고정하고 원코드에서 전부 통과 확인:
     - `onboarding::tests` 5건: `missing_step_esc_advances_to_api_key_and_records_notice`, `consent_waiting_ignores_enter_while_closed_and_error_reopen_on_enter`, `api_key_narrow_hints_fallback_and_busy_esc_cancels_backend`, `model_select_esc_returns_to_api_key_and_done_ignores_non_ctrl_c`, `render_respects_tiny_area_short_height_and_mouse_disabled`.
     - `runner::tests` 3건: `apply_onboarding_action_covers_consent_settings_and_quit_paths`, `apply_tui_action_routes_commands_sessions_and_settings_in_order`, `persist_notes_pane_config_writes_valid_and_preserves_corrupt_file`.
2. **첫 실행 화면 키맵 전환 및 불변식 I-1·I-2·I-3 전수 적용 (`452959f`, 4.1)**:
   - `KeyContext`에 첫 실행 단계별 컨텍스트 5종 추가(`OnboardingCaptionsMissing`, `OnboardingCaptionsConsent`, `OnboardingCaptionsClosed`, `OnboardingKey`, `OnboardingModel`). 모두 `inherits_global() == false` 유지(U-7).
   - `BindingId::Onboarding(OnboardingBinding)`, `Action::Onboarding(OnboardingKeyAction)`, 바인딩 표 5종, `hint_candidates`, `perform`, `OnboardingState::active_key_context` 구현.
   - `OnboardingKey`의 좁은 폭 축약 라벨(`" Skip (transcription only)"`)에서도 클릭 대상과 키 표기가 단일 바인딩에서 오도록 `HintItem::WithLabel(BindingId, &'static str)` 추가 및 `chrome/hints.rs` `expand_hint_items` 반영.
   - `OnboardingState::handle_key`가 `keymap::lookup` → `perform`으로 분배하고, `ApiKey`·`ModelSelect` 글자 입력(및 붙여넣기)은 바인딩 밖(`handle_char_key` / `handle_paste`)에서 처리.
   - `render_hint_spans`의 직접 적은 안내 조각을 제거하고 `select_hint_candidate_or_shortest` 기반 `render_onboarding_hints`로 단일화.
   - `state/tests.rs` `keymap_invariants`의 `ALL_CONTEXTS`를 17개 → **22개**로 확장(컴파일 타임 전수 가드 포함), I-1·I-2·I-3 모두 새 첫 실행 컨텍스트까지 전수 검증.
3. **`render_onboarding_in_buffer` 단계별 분할 (`0367768`, 4.1)**:
   - `OnboardingLayout`과 기존 `RenderCtx`를 사용해 `render_onboarding_in_buffer`(273줄)를 `render_missing_step`, `render_consent_step`, `render_api_key_step`, `render_model_select_step`, `render_onboarding_hints`로 분할.
4. **`runner.rs` 큰 함수 분할 및 `too_many_arguments` 제거 (`c71f580`, 4.1)**:
   - `run_tui_loop_on_terminal`(241줄, `#[allow(clippy::too_many_arguments)]`)을 `TuiLoopParams` + `TuiLoopRunner`(소스 드레인, 타이머, 그리기, 대기 시간 계산, 이벤트 분배 메서드)로 분할하고 `#[allow(clippy::too_many_arguments)]` 제거.
   - `run_onboarding_on_terminal`(133줄)을 `OnboardingLoop`와 단계별 메서드로 분할.
   - `run_tui_app`(158줄)에서 `run_first_run_phase`, `build_caption_source_factory`, `build_command_forwarder` 추출.
   - 모든 종료 경로(정상 종료, 외부 `StopToken`, 그리기·마우스 캡처·이벤트 폴링/읽기 오류, 패닉)에서 `hotkey_handle.stop_and_join()` → `backend.shutdown()` → `on_command(UiCommand::Quit)` → `live.restore()`(마우스 캡처 해제 → 브래킷 붙여넣기 해제 → 커서 복구 → 대체 화면 이탈 → raw 모드 해제) 및 `AssembledRuntime::start_gated_with_prices` 실패 시 `live_terminal.restore()` 순서를 그대로 유지.

### 미완료 / 미검증 항목
- M2(키 바꾸기, `rtt --keys`, README `Keys`, 0.8.0): 지시서 3항에 따라 M1 병합 후 오케스트레이터 지시를 기다림.
- 실제 창/TTY·장치·라이브 캡션·LLM·노트 CLI 실행: **미검증** (지시서 금지).

---

## 2. `check.ps1` 실행 결과

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.51s
==> cargo test --workspace
    Total: 597 passed, 0 failed, 17 ignored
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.7.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 152 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

- `cargo build --release -p rtt-tui`: **통과** (`Finished release profile [optimized] target(s) in 1m 11s`, exit 0).

---

## 3. 인수 기준별 통과 여부와 측정값

### 3.1 수용 기준 요약 (`docs/split-plan.md` 9장)

| 기준 | 결과 | 측정값 / 근거 |
|---|---|---|
| 9.1 `scripts\check.ps1` 통과 | **통과** | fmt 0 diff, clippy `-D warnings` 0 warnings, `cargo test --workspace` **597 passed, 0 failed, 17 ignored** (기준 589 + 고정 테스트 8건), `sync-version` `0.7.0`, `check-hangul` 152 files clean, `check-deps` 4 deps OK |
| 9.2 캡처·통합 테스트·`prompts/` 무변경 | **통과** | `git diff main -- reports/*-captures.md crates/*/tests prompts/` 출력 0줄 |
| 9.3 `cargo build --release -p rtt-tui` 통과 | **통과** | exit 0 (`1m 11s`) |
| 9.4 M1 소유 범위 준수 | **통과** | 변경 파일 8개 전부 `crates/rtt-tui/src/**` + 본 보고서 `reports/W1-split-M1.md` |
| 9.5 150줄 초과 함수 0개 / `too_many_arguments` 0개(P-1 예외 보고) | **통과** | `crates/rtt-tui/src` 제품 파일 150줄 초과 함수 **0개**, `runner.rs` `too_many_arguments` **0개** (공개 어댑터 2건은 3.4 예외 표기) |

### 3.2 나눈 함수 표 (전 줄 수 → 후 줄 수)

측정 방법: Python 스크립트로 `crates/rtt-tui/src/**/*.rs`의 비테스트 코드(`#[cfg(test)]` 이전) 내 각 `fn` 선언 줄부터 닫는 `}`까지 줄 수 집계 (`main` `d9a1884` vs `HEAD` `c71f580`).

| 파일 | 원래 함수 | 전 (줄) | 후 (줄) | 분리된 함수 / 구조체 메서드 (줄 수) |
|---|---|---:|---:|---|
| `onboarding.rs` | `render_onboarding_in_buffer` | 273 | 41 | `OnboardingLayout::from_area`(19), `render_missing_step`(28), `render_consent_step`(85), `render_api_key_step`(48), `render_model_select_step`(30), `render_onboarding_hints`(17) |
| `onboarding.rs` | `OnboardingState::handle_key` | 113 | 50 | `active_key_context`(17), `bindings`(10), `hint_candidates`(10), `perform`(102) |
| `runner.rs` | `run_tui_loop_on_terminal` | 241 | 35 | `TuiLoopRunner::new`(68), `is_stopped`(3), `drain_sources`(37), `advance_timers`(12), `draw_if_dirty`(20), `next_poll_wait`(17), `handle_input_outcome`(19), `handle_terminal_event`(21), `poll_and_handle_events`(36) |
| `runner.rs` | `run_tui_app` | 158 | 116 | `run_first_run_phase`(48), `build_caption_source_factory`(23), `build_command_forwarder`(12) |
| `runner.rs` | `run_onboarding_on_terminal` | 133 | 28 | `OnboardingLoop::new`(20), `take_outcome`(7), `drain_settings_and_tick`(32), `draw_if_dirty`(10), `next_poll_wait`(8), `handle_event`(41), `poll_and_handle_events`(21) |

- 전체 `crates/rtt-tui/src` 제품 모듈(`fake_backend.rs`·`test_support.rs`·`tests.rs` 제외)에서 150줄 초과 함수: **0개**.

### 3.3 이름이 바뀐 테스트

- **없음 (0건).** 기존 테스트 이름·단언을 일절 변경하거나 삭제하지 않음.
  - 단, `keymap::HintItem`에 `WithLabel(BindingId, &'static str)` 변형이 추가되어 컴파일 오류를 막기 위해 `screens/player/tests.rs:424`와 `screens/sessions/tests.rs:486`의 기존 `match item` 패턴에 `| HintItem::WithLabel(id, _)`만 보강함(테스트 이름·단언 내용 무변경).
  - 신규 추가된 단위 테스트: 8건 (`onboarding::tests` 5건, `runner::tests` 3건).

### 3.4 예외 (`#[allow(clippy::too_many_arguments)]`)

`crates/rtt-tui/src` 전체 검색 결과 총 **2건** (`runner.rs` 1건 제거 완료, 내부 구현 함수 0건):

| 위치 | 함수 | 유지 사유 |
|---|---|---|
| `crates/rtt-tui/src/screens/settings/render.rs:153` | `pub fn render_settings_tab_content` (인자 11개) | `docs/split-plan.md` P-1 및 4.1에 따라 공개 재수출 어댑터 시그니처 그대로 유지(워크스페이스 내 호출자 0곳) |
| `crates/rtt-tui/src/screens/settings/model_picker.rs:518` | `pub fn render_model_picker` (인자 8개) | `docs/split-plan.md` P-1 및 4.1에 따라 공개 재수출 어댑터 시그니처 그대로 유지(워크스페이스 내 호출자 0곳) |

---

## 4. 계약에서 벗어난 점, 임시 우회

- **계약 이탈 / 임시 우회 없음.**
- **P-2 동작 보존 메모**: 기존 `onboarding.rs`의 `OnboardingStep::ApiKey` `Esc` 처리에서는 `input.handle_key(key)`가 먼저 `input.busy = false`로 바꾼 뒤 `let was_busy = input.is_busy()`를 읽어 `OnboardingAction::None`을 반환한다. P-2(로직 개선·순서 변경 금지)에 따라 `perform`에서도 `input.perform_action(settings_action)` 호출 후 `input.is_busy()`를 읽는 기존 순서를 그대로 유지하고 고정 테스트로 확인했다.

---

## 5. 열린 질문

- 없음. SPLIT-M1 완료; 병합 및 M2 지시를 대기한다.
