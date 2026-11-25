# W9 Report — 엔진 게이트 (`rtt-pipeline`, `rtt-runtime`)

## 1. 변경 요약

### 1.1 `rtt-pipeline` 번역 스위치 (G-1, G-2)
- 오케스트레이터 질문 회신 결정 반영: `PipelineDeps` 구조체에는 필드를 추가하지 않고(기존 통합 테스트 3개 파일·36건 0줄 수정 우선), 계획서 G-1의 "`PipelineDeps`에 더한다"는 문구를 아래 공개 API로 대체했다.
  - `TranslationSwitch`: `Arc<AtomicBool>`을 감싼 공유 스위치 타입 (`Debug`, `Clone`, `Default = 켜짐`, `new`, `enabled`, `set`, `is_enabled`).
  - `PipelineEngine::with_translation_switch(self, switch)` 및 `PipelineEngine::is_translation_enabled(&self)` 추가 (`PipelineEngine::new` 시그니처 무변경).
  - `spawn_pipeline_gated(deps, translation_switch)` 및 `PipelineDriver::new_gated(deps, spawner, translation_switch)` 추가 (기존 `spawn_pipeline` / `PipelineDriver::new`는 기본 켜짐 스위치로 위임).
- **꺼짐 동작 (G-1)**: `translation_switch`가 꺼져 있으면 중간 번역(`Partial`)과 확정 번역(`Closed`) 요청을 생성하지 않는다(요청 0건). 문장이 닫히면 `EntryState::Done`, `translation = None`으로 UI에 내보내고, 기록(`history`)에는 번역 없이 저장한다. `UiCommand::RequestReply`는 스위치와 무관하게 기존대로 동작한다.
- **실행 중 전환 (G-2)**: `handle()` 진입 시 스위치가 꺼져 있으면 진행 중인 `Closed`/`Partial` 번역을 `CancelToken::cancel()`로 취소하고, 대기 중이던 `closed_queue` / `pending_closed_retry`와 진행 중 `Closed` 문장을 `Done`/`translation = None`으로 확정·저장하며, `min_valid_translate_job_id` 워터마크를 올려 늦게 도착한 번역 응답(재활성화 이후 도착 포함)이 `Done` 항목을 덮어쓰지 않도록 폐기한다. 다시 켜면 그 이후 닫히는 문장부터 번역한다.
- **`has_api_key = false` 기존 "자막만" 경로와의 차이**:
  - `has_api_key = false` (`missing_key = true`): 세션 동안 영구 래치되며(`LlmError::MissingKey` 수신 시에도 자동 전환, 런타임 재활성화 불가), 번역과 답변 추천(`RequestReply`)을 **모두** 비활성화하고 1회 안내 `UiUpdate::Notice`를 방출한다.
  - `TranslationSwitch = false` (G-1, G-2): 공유 원자값으로 런타임 양방향 전환이 가능하며, 번역(중간/확정)만 비활성화하고 `has_api_key = true`인 경우 `RequestReply`는 기록된 자막을 문맥으로 정상 동작한다. 의도된 모드 전환이므로 오류/누락 `Notice`를 방출하지 않으며, 전환 시점의 진행 중 작업 취소·큐 플러시·epoch 기반 늦은 응답 차단을 수행한다.

### 1.2 `rtt-runtime` 자막 게이트 (G-3 ~ G-6)
- `crates/rtt-runtime/src/gate.rs` 신규 추가: `SharedEngineGate`(`rtt_session_core::EngineGate` 구현, `Default = WorkMode::Translate`, `new`, `from_mode`, `translation_switch`) 및 `CAPTION_GATE_DEBOUNCE = 200ms`. `set_translation`/`translation`은 내부 `TranslationSwitch`에 위임한다.
- `crates/rtt-runtime/src/assembly.rs`: `AssembledRuntime::start_gated(cfg, make_source, ui_sink, gate)` 추가. 기존 `AssembledRuntime::start`와 창 버전(`rtt-app`) 경로는 그대로 유지했다.
  - **G-4**: `captions`가 꺼진 상태에서는 `make_source` 팩토리를 호출하지 않는다. 켜지면 팩토리로 새 `CaptionSource`를 만들어 `spawn_guarded("captions-source", ...)`로 실행하고, 꺼지면 소스별 `StopToken`을 정지하고 스레드를 join한다.
  - **G-5**: `SourceStatus`를 새로 추가하지 않으며(`rtt-core` 무수정), 게이트가 의도적으로 소스를 멈추기 직전에 `gate_stopped` 플래그를 세워 종료 과정의 `SourceStatus::Lost`/`Unavailable`이 UI로 전파되지 않도록 차단한다.
  - **G-6**: `SharedEngineGate::next_caption_action`에서 런타임 연속 전환에 200ms trailing debounce를 적용해 200ms 안의 연속 전환은 마지막 값만 적용한다(초기 시작과 전체 종료는 지연 없이 즉시 반영).
  - **종료 순서**: `start_gated`는 파이프라인에 별도 `pipeline_stop`을 부여해 `AssembledRuntime::shutdown()` 시 자막 게이트 및 활성 `CaptionSource` join이 끝난 뒤 `pipeline.join()`이 실행되도록 보장한다.

### 1.3 `rtt-captions` 종료 동작 분석 (읽기 전용)
- `crates/rtt-captions/src/source.rs` (`LiveCaptionsSource::run`): `stop.is_stopped()`가 true가 되면 폴링 루프에서 빠져나와 `backend.disconnect()`를 호출(`UiaCaptionReader::invalidate_cache()` → `LiveCaptionsController::shutdown()`). 정상 폴링 중 에러 경로는 `if !stop.is_stopped()`로 `Lost`를 억제하지만, `connect()`의 `Transient` 경로와의 경합에 대비해 `start_gated` 싱크 계층에서도 `gate_stopped`로 `Lost`/`Unavailable`을 한 번 더 차단했다.
- `crates/rtt-captions/src/controller.rs` (`LiveCaptionsController::shutdown` / `Drop`):
  - **RTT가 새로 띄운 경우(`launched_by_us == true`)**: 대상 HWND에 `WM_CLOSE`를 보내고 최대 3초(`50ms` 간격) 종료를 기다린 뒤, 아직 살아 있으면 `child.kill()` + `child.wait()`로 종료한다. `attach_or_launch` 도중 `stop`이 걸려도 `Drop`이 `shutdown()`을 호출하므로 미아 프로세스가 남지 않는다.
  - **이미 실행 중이던 `LiveCaptions.exe`에 붙은 경우(`launched_by_us == false`)**: 창을 닫거나 프로세스를 종료하지 않고, RTT가 숨김 처리했던 경우에만 `restore_if_hidden()`으로 원래 `GWL_EXSTYLE` 복원 및(원래 최소화가 아니었다면) `SW_RESTORE`를 수행한다.
- `crates/rtt-captions/src/uia.rs`: 스레드 종료 시 `ComGuard::drop`이 `CoUninitialize()`를 호출해 COM 자원을 정리한다.
- 결론: `rtt-captions` 수정 불필요. 기존 종료 계약을 그대로 따른다.

## 2. 규칙 ↔ 테스트 표

| 규칙 | 테스트 이름 | 위치 | 결과 |
|---|---|---|---|
| G-1 (꺼짐 시 요청 0건·Done·translation=None·history 저장) | `g1_switch_off_skips_partial_and_closed_translation_emits_done_none_and_saves_history` | `crates/rtt-pipeline/tests/translation_switch_tests.rs` | 통과 |
| G-1 (꺼짐 시 RequestReply 기존대로 동작) | `g1_switch_off_still_allows_request_reply` | `crates/rtt-pipeline/tests/translation_switch_tests.rs` | 통과 |
| G-1 (스위치 켜짐 기존 동작 동일·무수정 통과) | 기존 `pipeline_tests` (24), `memory_and_late_partial_tests` (7), `reopen_tests` (5) 전체 무수정 | `crates/rtt-pipeline/tests/` | 통과 (36/36) |
| G-2 (실행 중 꺼짐: 진행 중 취소·늦은 응답 덮어쓰기 차단·재활성화 후 late 응답 차단) | `g2_runtime_disable_cancels_in_flight_and_drops_late_translation_without_overwriting_done` | `crates/rtt-pipeline/tests/translation_switch_tests.rs` | 통과 |
| G-2 (실행 중 꺼짐: tick 전 완료된 워커 응답도 덮어쓰기 차단) | `g2_runtime_disable_before_tick_drops_already_completed_worker_result` | `crates/rtt-pipeline/tests/translation_switch_tests.rs` | 통과 |
| G-2 (다시 켜면 이후 닫히는 문장부터 번역) | `g2_runtime_reenable_translates_only_sentences_closed_after_reenable` | `crates/rtt-pipeline/tests/translation_switch_tests.rs` | 통과 |
| G-1, G-2 (스레드 파이프라인 실시간 전환·500ms 내 종료) | `g1_g2_spawn_pipeline_gated_toggles_live_and_joins_promptly` | `crates/rtt-pipeline/tests/translation_switch_tests.rs` | 통과 |
| G-3 (`SharedEngineGate` `EngineGate` trait·`TranslationSwitch` 연동) | `gate::tests::shared_engine_gate_default_and_engine_gate_trait_methods` | `crates/rtt-runtime/src/gate.rs` | 통과 |
| G-3, G-4 (꺼진 채 시작 시 팩토리 0회·SourceStatus 0건) | `g3_g4_start_gated_with_captions_off_never_calls_factory` | `crates/rtt-runtime/tests/gate_tests.rs` | 통과 |
| G-3, G-4, G-5 (켜기 1회 → 끄기 500ms 내 종료·Lost/Unavailable 미방출 → 다시 켜기 2회·번역 스위치 연동) | `g3_g4_g5_toggle_captions_recreates_source_stops_within_500ms_and_suppresses_errors` | `crates/rtt-runtime/tests/gate_tests.rs` | 통과 |
| G-6 (200ms 안 연속 전환 시 마지막 값만 적용) | `g6_rapid_transitions_within_200ms_apply_only_final_value` | `crates/rtt-runtime/tests/gate_tests.rs` | 통과 |
| G-3, G-4 (전체 종료 순서: 자막 → 파이프라인 유지) | `g3_g4_shutdown_joins_captions_before_pipeline` | `crates/rtt-runtime/tests/gate_tests.rs` | 통과 |

## 3. `scripts/check.ps1` 실행 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w9\target`
- 실행 명령: `pwsh -NoProfile -File scripts\check.ps1`
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0건)
  - `cargo test --workspace`: **ALL CHECKS PASSED** (종료 코드 0)
    - `rtt-pipeline`: 42 passed / 0 failed (기존 36 무수정 + 신규 6)
    - `rtt-runtime`: 22 passed / 0 failed (기존 단위 14 + 신규 단위 1 + 기존 `assembly_tests` 3 + 신규 `gate_tests` 4)
    - 워크스페이스 전체: 170 passed / 0 failed / 3 ignored (기존 live/network 테스트)
- 비-테스트 코드 감사: 수정·추가한 `crates/rtt-pipeline/src/*.rs`, `crates/rtt-runtime/src/gate.rs`, `crates/rtt-runtime/src/assembly.rs`의 비-테스트 코드에 `unwrap`/`expect`/`panic!`/`unsafe` **0건**.
- 실제 OpenAI API 호출: **0회**. 실행 중인 `rtt.exe`, `rtt-tui.exe`, `LiveCaptions.exe` 미접촉.

## 4. 추가한 의존성과 근거

- 신규 외부 의존성: **없음** (`Cargo.lock`에 새 외부 crate 추가 0건).
- 내부 워크스페이스 의존성 추가:
  - `crates/rtt-runtime/Cargo.toml`에 `rtt-session-core.workspace = true` 추가 (`EngineGate`, `WorkMode` 구현용; `rtt-session-core`는 이미 워크스페이스에 존재하는 `rtt-core`, `serde`만 의존).
- `cargo tree -p rtt-app --depth 2` 및 `cargo tree -p rtt-tui --depth 2` 확인 결과: 새 무거운 의존성 없음(`rtt-tui` 의존 트리에 `slint`/`winit` 없음).

## 5. 미검증 항목

- **미검증**: 실제 Windows `LiveCaptions.exe` 프로세스를 대상으로 한 자막 게이트 on/off 실기기 동작 확인 (계획서 6장 및 `docs/tasks/W9.md` 지시에 따라 W9에서는 가짜 `CaptionSource`로만 검증하고 실기기 확인은 오케스트레이터 단계에 위임).
