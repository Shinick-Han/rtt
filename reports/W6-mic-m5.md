# W6 M5 보고서 — MU-7 마이크·화자 구분 런타임 조립

- 작업자: W6 (`rtt-tui`)
- 브랜치: `rtt/w6-tui` (기반: `main` `3214eb3` fast-forward 병합)
- 범위: `docs/mic-plan.md` 4.5 MU-7 조립 (`crates/rtt-tui`, `reports/W6-mic-m5.md`)

## 1. 변경 요약

- **`crates/rtt-tui/src/runner.rs`**
  - `TuiSessionDeps` · `ActivityMeterFactory` 및 `prepare_tui_session_with_deps(...)` 추가.
    - `tui.json`에서 `default_mode`, `default_mic`, `speaker: SpeakerParams`를 읽어 `ctrl_cfg.initial_mode = mode_override.unwrap_or(default_mode)`, `ctrl_cfg.initial_mic = mic_override.unwrap_or(default_mic)`를 직접 설정(M4의 임시 후처리 `SetMic` 제거).
    - `SharedEngineGate::from_mode(initial_mode).with_speaker(meter, speaker_params)`로 계측기와 `SpeakerParams`를 게이트에 연결.
    - `SessionController::new(...).with_mic_recorder(mic_recorder)`로 마이크용 녹음기 연결.
  - 기존 `prepare_tui_session(...)` 시그니처를 그대로 유지해(`prepare_tui_session_with_deps`로 위임) 기존 S2·S4·U-10 통합 테스트를 한 줄도 수정하지 않고 그대로 통과하도록 보존.
  - `run_tui_app(...)` 조립 배선(MU-7):
    - 하나의 `clock: Arc<dyn Clock> = Arc::new(SystemClock)`을 생성해 엔진(`AssemblyConfig.clock`), 계측기(`WasapiActivityMeter::new(params, meter_clock)`), 세션(`SessionController`), 자막 소스 팩토리(`make_caption_source`)에 동일 인스턴스로 공유.
    - 주 녹음기 `WasapiRecorder::new()` + 마이크 녹음기 `WasapiRecorder::new()` + 재생기 `RodioPlayer::new()` 연결.
    - 자막 소스 팩토리 시그니처를 `Fn(&Config, Arc<dyn Clock>, Arc<MicCaptionsSwitch>) -> Box<dyn CaptionSource>`로 확장하고, `prepared.gate.mic_switch()`를 매 생성 시 전달.
    - CAP-1 미구현(`Unavailable`)으로 발생하는 `MicCaptionsState::Failed(...)`를 우회하거나 숨기지 않고 `SessionController` → `TuiState` → 상태 줄(`마이크 전사 실패`)로 그대로 전달.
    - 종료 순서 유지: `SessionController::shutdown()` → `UiCommand::Quit` → `AssembledRuntime::shutdown()`(게이트 `shutdown_mic()` 및 계측기 `stop()` 포함).
- **`crates/rtt-tui/src/main.rs`**
  - `LiveCaptionsSource::from_config(config).with_clock(clock).with_mic_switch(mic_switch)`로 조립 연결.
- **`crates/rtt-tui/src/lib.rs`**
  - `prepare_tui_session_with_deps`, `ActivityMeterFactory`, `TuiSessionDeps` 공개 재수출.
- **`crates/rtt-tui/tests/integration_tests.rs`**
  - 기존 통합 테스트 6건 무수정 유지 + MU-7 조립 통합 테스트 4건 추가.

## 2. MU-7 규칙 ↔ 테스트 매핑

| 항목 | 검증 내용 | 테스트 이름 (`crates/rtt-tui/tests/integration_tests.rs`) |
|---|---|---|
| MU-7 기본(마이크 끔) · RT-1 · CAP-5 | `default_mic=Off` + `--mic` 미지정 상태에서 계측기 `start` 0회, `activity` 조회 0회, LiveCaptions 마이크 설정 접근 0회(`desired == false`), 녹음 중에도 마이크용 녹음기 `start` 0회, `session.json`에 `"mic"` 키 없음, `transcript.jsonl`에 `"speaker"` 키 없음, 번역 호출 횟수·`speaker == None` 기존과 동일 | `mu7_mic_off_default_starts_zero_meter_zero_mic_recorder_and_zero_mic_switch_access` |
| MU-7 `initial_mic` · `SpeakerParams` · 동일 `Clock` · 이중 녹음기 | `--mic` 미지정 시 `tui.json` `default_mic` 적용 및 `SpeakerParams`·동일 `Arc<dyn Clock>`(`Arc::ptr_eq`)이 계측기 팩토리에 전달됨; `--mic record`가 `default_mic`를 덮어쓰고 녹음 시작 시 주/마이크 녹음기 모두 `start` 1회 + `session.json` `"mic"` 저장 + 계측기 `start` 0회 | `mu7_initial_mic_uses_cli_override_over_tui_json_and_record_mode_starts_dual_recorders` |
| MU-7 `Transcribe` 조립 · 화자 판정 · SP-6 · 대화형 화면 · 종료 정리 | `--mic transcribe`에서 계측기 `start`, `mic_switch.desired() == true`, `AssembledRuntime::start_gated`를 거쳐 `Speaker::Them`(번역 호출 1회) / `Speaker::Me`(번역 생략 0회, 오른쪽 정렬)가 `TuiState`·화면에 반영되고, 종료 시 계측기 `stop` 및 `desired == false` 정리 | `mu7_transcribe_mode_starts_meter_attributes_speakers_and_renders_dialogue` |
| MU-7 CAP-1 실패 비우회 | CAP-1이 `Unavailable`로 `MicCaptionsState::Failed`를 설정할 때 우회·숨김 없이 `TuiState`와 상태 줄에 `마이크 전사 실패` 표시 | `mu7_cap1_unavailable_surfaces_mic_captions_failed_without_hiding` |
| MU-3 보완 (dBFS 레벨 척도) | `normalize_level`이 주·마이크 레벨 공통으로 dBFS(`clamp((20·log10(x)+60)/60, 0, 1)`) 척도를 사용해 무음/`-70`/`-60`/`-42`/`-33`/`-26`/`-6`/`0` dBFS를 정확히 `▁`/`▁`/`▁`/`▃`/`▄`/`▅`/`▇`/`█`로 매핑하고 `fake_backend`가 `-50~-20 dBFS` 선형 값을 생성 | `state::tests::level_meter_uses_dbfs_scale` |
| 기존 통합 테스트 회귀 없음 | 마이크 끔 상태에서 S2·S4·U-10 기존 통합 테스트 6건 무수정 통과 | `replay_source_and_fake_translator_through_assembled_runtime_render_expected_tui_screen`, `non_tty_stdout_exits_with_code_one_without_entering_tui`, `invalid_theme_flag_exits_with_code_one_and_error_line`, `u10_invalid_mode_and_missing_play_file_exit_with_code_one`, `s4_record_only_mode_never_starts_captions_and_makes_zero_translation_calls`, `s4_transcribe_mode_play_file_and_shutdown_order_session_before_engine` |

## 3. 검증 결과

- `scripts\check.ps1` 통과 (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`):
  - 전체 **351 passed / 0 failed / 9 ignored** (M5 초기 350 + MU-3 dBFS 테스트 1)
  - `output filename collision` 경고: **0건**
- 비-테스트 안전성 감사 (`crates/rtt-tui/src/*.rs`, `crates/rtt-tui/examples/*.rs`의 `#[cfg(test)]` 이전 구간):
  - `unwrap` / `expect` / `panic!` / `unsafe`: **0건** (`#![forbid(unsafe_code)]`)
- 의존성 감사 (`cargo tree -p rtt-tui -e normal`):
  - `slint` / `winit`: **0건**
- 실행 제한 준수:
  - 실제 `LiveCaptions.exe` 실행·제어 0회, 실제 마이크·스피커 캡처/재생 0회, 실제 OpenAI API 호출 0회.

## 4. 미검증 항목

- **미검증**: 실제 `WasapiActivityMeter` + 이중 `WasapiRecorder` + `LiveCaptions.exe` + Windows Terminal 환경에서의 실기기 동작 확인(오케스트레이터 실기기 확인 단계에서 수행).
- **미검증**: W9 P1b 완료 후 CAP-1 실제 토글과 연동된 라이브 마이크 전사 종단간 동작.
