# W0 Report — M2 App Skeleton (`m2-app-skeleton`)

## 1. 완료한 작업 항목 번호와 미완료 항목

- **완료** (`crates/rtt-app`, `[[bin]] name = "rtt"`, `#![warn(missing_docs)]`):
  - `T0.7` (조립 뼈대 — `crates/rtt-app/src/runtime.rs`):
    - `AppRuntime::start` / `AppRuntime::shutdown` 스레드 기동·종료 순서 확정 (기동: `pipeline` → `captions`, 종료: `StopToken::stop` → `captions` join → `pipeline` join).
    - `UiCommandSink`에서 `UiCommand::Quit` 수신 시 즉시 `StopToken` 전파 및 채널 전달.
    - W1/W3/W4 API를 추측하지 않고 `rtt-core` trait + `rtt-testkit` (`ReplaySource`, `FakeTranslator`, `RecordingUiSink`) 기반 조립·종료(500ms 이내)·패닉·무키 통합 테스트 4개 구현.
  - `T0.8` (단일 실행 — `crates/rtt-app/src/single_instance.rs`):
    - 이름 있는 Windows mutex(`Local\RTT_SingleInstance_Mutex_v1`, `CreateMutexW` + `ERROR_ALREADY_EXISTS`) 및 RAII `SingleInstanceGuard` (`CloseHandle` on `Drop`).
    - 두 번째 실행 시 기존 `"RTT"` 창 포그라운드 전환(`focus_existing_window`) 후 정상 종료.
    - `rtt-app` 내에서 이 모듈에만 `unsafe` 허용(C-RT-6), 모든 `unsafe` 블록에 `// SAFETY:` 주석 명시.
  - `T0.9` (로깅 및 스레드 패닉 포착 — `crates/rtt-app/src/logging.rs`, `crates/rtt-app/src/panic_guard.rs`):
    - `RotatingFileWriter` / `RttLogger` / `init_file_logger`: `%LOCALAPPDATA%\RTT\rtt.log`에 UTC RFC-3339 형식으로 기록, 5 MiB 도달 시 `rtt.log.1`로 1회 회전.
    - `spawn_guarded` / `GuardedThread` / `ThreadExit`: 워커 스레드 패닉을 `catch_unwind`로 포착하여 `log::error!`와 `UiUpdate::Notice("내부 오류 (<thread>): <msg>")`로 전환 (프로세스 비정상 종료 방지).
  - `T0.10` (API key 없음 안내 — `crates/rtt-app/src/startup.rs`):
    - `build_llm_services`: `rtt_llm::OpenAiClient::new(&config, key_source)`로 키 유무 확인(`has_key()`). 키가 없으면 경고 로그 및 `MISSING_KEY_NOTICE`를 `UiUpdate::Notice`로 전송하고 번역·답변은 `MissingKey` 상태로 비활성화하며 자막 기록은 계속 유지.
- **미완료 (대기 중)**:
  - W1(`rtt-captions`), W3(`rtt-ui`), W4(`rtt-store`, `rtt-pipeline`) 브랜치 병합 및 `src/main.rs` 최종 실구현 연결.
  - 8장 I1~I11 실측 (사용자 일정 조율 후 수행; 이번 단계에서는 실제 `rtt.exe` 실행 및 라이브 캡션/OpenAI 실호출 미수행).

## 2. `check.ps1` 실행 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w0\target` (WorkBite Task ID 없음, 계획서 12장 D3 적용).
- `.\scripts\check.ps1` 실행 결과:
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
  - `cargo test --workspace`: 49 passed, 0 failed, 1 ignored (`a2_5_live_openai_smoke_test`)
    - `rtt-app`: 12 passed (`single_instance` 2, `logging` 2, `panic_guard` 2, `startup` 2, `runtime` 4)
    - `rtt-core`: 6 passed
    - `rtt-llm`: 11 unit passed + 10 integration passed (1 ignored)
    - `rtt-testkit`: 10 passed
  - `ALL CHECKS PASSED` (종료 코드 0)

## 3. 인수 기준별 통과 여부와 측정값

| 항목 | 상태 | 근거 / 측정값 |
|---|---|---|
| T0.7 조립 구조 (trait + testkit 기반) | 통과 (부분, 실crate 연결 대기) | `assembly_wires_replay_source_fake_translator_and_recording_ui_sink`, `quit_command_propagates_stop_token_and_shuts_down_within_500ms` 통과 |
| T0.8 단일 실행 mutex + 창 포커스 | 자동 테스트 통과 / 수동 확인 미검증 | `single_instance_blocks_second_acquire_until_dropped`, `focus_existing_window_returns_false_for_unknown_title` 통과; 실창 포커스 수동 확인은 W3 통합 후 수행 |
| T0.9 `rtt.log` 5MB 1회 회전 + 패닉 주입 테스트 | 통과 | `rotating_file_writer_rotates_once_at_threshold`, `panic_injection_is_caught_and_emits_ui_notice`, `pipeline_panic_is_converted_to_notice_and_shutdown_completes` 통과 |
| T0.10 key 없음 안내 + 자막 기록 유지 | 자동 테스트 통과 / 수동 확인 미검증 | `missing_key_emits_notice_and_disables_llm_calls`, `missing_key_keeps_caption_recording_alive_while_disabling_translation` 통과; 실창 수동 확인은 W3/W4 통합 후 수행 |
| 8장 I1~I11 실측 | 미검증 (지시에 따라 보류) | 사용자 일정 확정 후 수행 |

## 4. 계약에서 벗어난 점, 임시 우회

- `rtt-core` 계약 변경 없음 (`CONTRACT_VERSION = 1` 유지), `rtt-llm` 무수정.
- `crates/rtt-app/Cargo.toml`은 루트 `[workspace.dependencies]` 등록 crate만 사용(`log`에 `features = ["std"]`, `time`에 `features = ["formatting"]`, `windows`에 Win32 mutex/window feature 4개).
- `src/main.rs`는 W1/W3/W4 병합 전까지 단일 실행 mutex 획득과 파일 로거 초기화만 수행하는 최소 진입점으로 둠.

## 5. 열린 질문

- 없음. W1/W3/W4 완료 및 병합 지시를 대기함.
