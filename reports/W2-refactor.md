# W2 보고서 — 조립 코드를 `rtt-runtime`으로 (REFACTOR-M1)

- 작업 위치: `C:\Users\user\source\RTT\.worktrees\w3` (브랜치 `rtt/w2-refactor`, 기준 `main` `4f363fc`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w3\target`

## 1. 완료한 작업 항목 및 미완료 항목

### 완료 (계획서 3.2 A-1~A-5)

- **3.2 표 / A-3 (`rtt_runtime::app` 신설)**: `crates/rtt-runtime/src/app.rs`에 아래 항목을 시그니처·동작·로그·오류 문구 변경 없이 이전·정의하고 `crates/rtt-runtime/src/lib.rs`에 `pub mod app;` 노출.
  - `PreparedSession`, `SessionDeps`, `ActivityMeterFactory`, `SessionOverrides`
  - `prepare_session`, `prepare_session_with_deps`, `prepare_session_with_overrides` (로컬 오프셋은 동일 구현인 `rtt_store::local_utc_offset()` 사용)
  - `system_session_deps(clock) -> SessionDeps`
  - `live_captions_source(config, clock, mic_switch, locale_switch) -> Box<dyn CaptionSource>`
  - `run_merge_reviews_cli(data_dir, out) -> io::Result<bool>`
  - `FirstRunCaptions`, `ConsentSession`, `SystemFirstRunCaptions` (비공개 `RealConsentSession` 포함)
  - `new_settings_controller(data_dir, prepared, key_store, key_source) -> SettingsController` 및 `SettingsController` 재노출
  - 하위 크레이트 재노출(`pub use`): `load_tui_config`, `parse_tui_config_str`, `save_tui_config`, `SessionController`, `SessionControllerConfig`, `SettingsController`, `TuiConfig`, `TuiConfigLoadResult`, `KeySource`, `KeyStore`, `ConsentProgress`, `LiveCaptionsAvailability`, `SUPPORTED_EXTENSIONS`, `installed_caption_locales`
- **A-1 (`rtt-tui` 일반 의존 축소)**: `crates/rtt-tui/Cargo.toml`의 `[dependencies]`에서 하위 워크스페이스 크레이트 6개를 제거하고 4개만 유지. 테스트 전용 하위 크레이트는 `[dev-dependencies]`에 배치(`rtt-audio`, `rtt-llm`, `rtt-session`).
  - **이전 (`[dependencies]` 워크스페이스 크레이트 10개)**: `rtt-audio`, `rtt-captions`, `rtt-core`, `rtt-llm`, `rtt-notes`, `rtt-runtime`, `rtt-session`, `rtt-session-core`, `rtt-store`, `rtt-uicommon`
  - **이후 (`[dependencies]` 워크스페이스 크레이트 4개)**: `rtt-core`, `rtt-runtime`, `rtt-session-core`, `rtt-uicommon`
  - **이후 (`[dev-dependencies]` 워크스페이스 크레이트 4개)**: `rtt-audio`, `rtt-llm`, `rtt-session`, `rtt-testkit`
- **A-2 (기존 공개 이름 호환 및 테스트 import 정리)**:
  - `crates/rtt-tui/src/runner.rs`: `PreparedTuiSession`, `TuiSessionDeps`, `TuiSessionOverrides`, `ActivityMeterFactory`, `prepare_tui_session`, `prepare_tui_session_with_deps`, `prepare_tui_session_with_overrides`를 `pub use rtt_runtime::app::{... as ...}` 별칭으로 유지. `run_tui_app` 시작·종료 순서 변경 없음.
  - `crates/rtt-tui/src/onboarding.rs`: `ConsentSession`, `FirstRunCaptions`, `SystemFirstRunCaptions`를 `pub use rtt_runtime::app::{...}`로 유지 (`OnboardingState::step_mut` 등 W1 소유 부분은 건드리지 않음).
  - `crates/rtt-tui/src/main.rs`: `run_merge_reviews_cli`, `live_captions_source`, `KeySource`를 `rtt_runtime::app`에서 사용.
  - `crates/rtt-tui/src/explorer.rs`: `DEFAULT_SUPPORTED_EXTENSIONS`를 `rtt_runtime::app::SUPPORTED_EXTENSIONS`로 연결.
  - `crates/rtt-tui/src/fake_backend.rs`: **오케스트레이터 승인 C-CCR**에 따라 11행 1줄만 `use rtt_runtime::app::{ConsentProgress, LiveCaptionsAvailability};`로 변경(파일 내 다른 줄 무변경).
  - `crates/rtt-tui/tests/{en_ui_tests,liveui_m0_tests,liveui_m1_w3_tests,notes_ui_tests,onboard_ui_tests}.rs`: `rtt_captions::first_run` import 1줄씩만 `rtt_runtime::app`으로 변경(검증 로직 무변경).
- **A-4 (단위 테스트 추가)**: `crates/rtt-runtime/src/app.rs`에 4개 오프라인 단위 테스트 추가(`prepare_session_applies_mode_override_to_gate_and_defaults`, `prepare_session_with_overrides_applies_one_shot_to_without_mutating_tui_json`, `run_merge_reviews_cli_empty_dir_reports_zero_pending_and_succeeds`, `new_settings_controller_wires_prepared_assembly_without_key`). 기존 `rtt-tui` 테스트는 하나도 삭제하지 않음.
- **A-5 (`scripts/check-deps.mjs` 및 `scripts/check.ps1`)**: `cargo metadata --format-version 1 --no-deps`로 `rtt-tui`의 일반 의존(`kind === null`) 중 허용 4개 외 `rtt-*` 크레이트가 있으면 출력하고 exit 1을 반환하는 `scripts/check-deps.mjs` 작성 후 `scripts/check.ps1` 마지막 단계에 연결.
- **`git merge main`**: 보고 직전 `git merge main` 실행 — `Already up to date.` (`main` `4f363fc`; 이 시점에 W1 브랜치는 아직 `main`에 병합되지 않음).

### 미완료 항목

- 없음.

## 2. `check.ps1` 실행 결과 및 `check-deps.mjs` 실패 경로 검증

### `pwsh -NoProfile -File scripts/check.ps1` 마지막 출력

```text
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.7.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 121 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
- `cargo test --workspace`: **569 passed, 0 failed, 17 ignored** (기존 565개 + `rtt_runtime::app` 신규 단위 테스트 4개)
- `node scripts/sync-version.mjs --check`: 통과 (`0.7.0`)
- `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 121 files`)
- `node scripts/check-deps.mjs`: 통과

### `scripts/check-deps.mjs` 실패 경로 확인 (7장)

`crates/rtt-tui/Cargo.toml`의 `[dependencies]`에 임시로 `rtt-audio.workspace = true`를 넣은 뒤 실행하고 원복함:

```text
[check-deps] disallowed normal rtt-tui dependency: rtt-audio
[check-deps] allowed normal rtt-* dependencies for rtt-tui: rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon
failure-path exit=1
```

원복 후 재실행:

```text
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
pass-path exit=0
```

## 3. 인수 기준별 통과 여부와 측정값 (계획서 8장)

| 기준 | 결과 | 측정값 / 확인 방법 |
|---|---|---|
| 1. `scripts/check.ps1` 통과 | 통과 | exit 0 (`fmt`, `clippy -D warnings`, `test` 569 passed / 0 failed / 17 ignored, `sync-version`, `check-hangul`, `check-deps`) |
| 2. `cargo build --release -p rtt-tui` 통과 | 통과 | exit 0 (`Finished release profile [optimized] target(s) in 1m 15s`) |
| 3. `reports/*-captures.md` 무변경 | 통과 | `git diff --stat reports/*-captures.md` 출력 없음(0줄 변경) |
| 4. `git diff main --stat` 소유 범위 준수 | 통과 | 5장 W2 소유 파일 + 승인된 C-CCR `crates/rtt-tui/src/fake_backend.rs` 1줄(+ `Cargo.lock` 워크스페이스 의존 그래프 자동 갱신) |
| `cargo metadata` 확인 | 통과 | `rtt-tui` 일반 `rtt-*` 의존: `['rtt-core', 'rtt-runtime', 'rtt-session-core', 'rtt-uicommon']` (4개) |

### 미검증 항목

- 실제 장치(WASAPI 녹음·재생·활동 측정), 실제 Windows Live Captions, 실제 LLM API, 실제 Obsidian/Notion CLI, 창 띄우기, `check-imports.ps1` / `npm-smoke.ps1`, repo-atlas 재실행: 지시서 규칙 및 계획서 9장 오케스트레이터 확인 범위로 미실행 — **미검증**.
- W1의 `testing` feature 병합 이후 통합 빌드: 현재 `main`(`4f363fc`)에 W1이 아직 병합되지 않아 미실행 — **미검증**. (W1이 `rtt-session`에 `testing` feature를 도입해 `main`에 병합되면, `crates/rtt-runtime/Cargo.toml`의 `[dev-dependencies]`에 `rtt-session = { path = "../rtt-session", features = ["testing"] }`를 추가하면 됩니다.)

## 4. 계약에서 벗어난 점, 임시 우회

- **승인된 C-CCR (`crates/rtt-tui/src/fake_backend.rs:11`)**: `fake_backend.rs`는 W1 소유이지만 `rtt-tui` 라이브러리 타깃의 일부라 `rtt-tui/Cargo.toml` `[dependencies]`에서 `rtt-captions`를 제거하면 컴파일되지 않으므로, 오케스트레이터에 C-CCR 질문 보고 후 승인을 받아 11행 1줄만 `use rtt_runtime::app::{ConsentProgress, LiveCaptionsAvailability};`로 변경했습니다. 그 외 어떤 줄도 수정하지 않았습니다.
- **`Cargo.lock`**: `crates/rtt-runtime/Cargo.toml`과 `crates/rtt-tui/Cargo.toml`의 내부 워크스페이스 의존 그래프 변경에 따라 Cargo가 갱신한 6줄 diff(외부 크레이트 변경 없음)를 함께 커밋했습니다.

## 5. 열린 질문

- 없음.
