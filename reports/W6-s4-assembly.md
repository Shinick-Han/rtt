# W6 S4 보고서 — 실제 조립 (`start_gated` + `SessionController` + `rtt-audio`), U-10 CLI 및 자원 측정

- 작업 브랜치: `rtt/w6-tui` (최종 `main` 병합 기준: `189a83f`, W7·W8·W9 R1/R2 포함)
- 소유 범위 준수: `crates/rtt-tui`, `reports/W6-s4-assembly.md` (다른 crate 수정 0건)

## 1. 변경 요약

- **`crates/rtt-tui/Cargo.toml`**
  - 워크스페이스 내부 crate `rtt-audio`, `rtt-session` 연결 (`dev-dependencies`에 `serde_json` 추가). 외부 신규 의존성 0건.
- **`crates/rtt-tui/src/cli.rs` (U-10 실행 인자)**
  - `parse_cli_args` / `CliArgs` 신설:
    - `--theme auto|dark|light|plain` (`--theme=...` 포함, 기존 유지)
    - `--mode record-only|transcribe|translate` (`--mode=...` 포함, 미지정 시 `tui.json`의 `default_mode` 사용)
    - `play <파일>` (시작 시 즉시 해당 오디오 파일을 재생기로 열어 재생 탭 표시)
  - 잘못된 값·누락 인자·알 수 없는 플래그에 한국어 1줄 오류 출력 후 종료 코드 1 반환.
- **`crates/rtt-tui/src/explorer.rs` (U-9)**
  - `DEFAULT_SUPPORTED_EXTENSIONS`를 `rtt_audio::SUPPORTED_EXTENSIONS`로 교체.
  - S3b 실화면 검토 피드백 반영: 탐색기 첫 줄 오른쪽 `"F8 드라이브"` 중복 문구 제거(하단 틀 키 안내에만 표시, 드라이브 선택 중일 때만 첫 줄 오른쪽 `"드라이브 선택"` 표시).
- **`crates/rtt-tui/src/runner.rs` & `crates/rtt-tui/src/main.rs` (S4 조립 및 종료 순서)**
  - `prepare_tui_session`: `rtt_session::load_tui_config`로 `tui.json` 로드(`sessions_dir`, `last_open_dir`, `default_mode`, 녹음 설정) → `SharedEngineGate::from_mode(initial_mode)` 및 `SessionController::new(WasapiRecorder, RodioPlayer, gate, SystemClock)` 생성 → `play <파일>`이 있으면 **`start_gated` 호출 전**에 `SessionCommand::OpenFile`을 실행해 전사가 이미 있는 파일이면 LiveCaptions가 잠깐이라도 뜨지 않도록 게이트를 먼저 동기화(C-1).
  - `run_tui_app`: `AssembledRuntime::start_gated`로 엔진을 시작하고, `run_tui_loop_with_backend`가 단일 스레드에서 `SessionController`를 소유해 `UiUpdate` 탭·키 명령·최대 4Hz tick을 구동.
  - **종료 순서 보장**: `run_tui_loop_with_backend` 종료 시 **1) `backend.shutdown()`** (활성 녹음 파일/매니페스트 마무리, 재생기 unload, `transcript.txt` 갱신) → **2) `UiCommand::Quit`** → `run_tui_app`에서 **3) `runtime.shutdown()`** (게이트 자막 정지·조인 → 파이프라인 조인·`usage.json` 저장).
  - `main.rs`: `parse_cli_args` 연결, `LiveCaptionsSource::from_config`를 재호출 가능한 `Fn` 팩토리로 전달, `info` 로그에서 `data_dir` 사용자 경로 제거(S-10).

## 2. 규칙 번호 ↔ 테스트 이름 표

| 규칙 | 내용 | 테스트 이름 |
|---|---|---|
| U-9 | `rtt_audio::SUPPORTED_EXTENSIONS` 연결, 탐색기 첫 줄 `"F8 드라이브"` 중복 제거, 한글 경로·드라이브 전환 | `explorer::tests::explorer_filters_extensions_and_handles_korean_paths`, `explorer::tests::explorer_drive_picker_switches_working_directory`, `explorer::tests::explorer_handles_empty_or_unreadable_directory_without_panicking` |
| U-10 | `--mode`, `play <파일>`, `--theme` 파싱 및 잘못된 인자 종료 코드 1 | `cli::tests::u10_parses_defaults_mode_theme_and_play_subcommand`, `cli::tests::u10_rejects_invalid_mode_missing_values_and_unknown_flags`, `integration_tests::u10_invalid_mode_and_missing_play_file_exit_with_code_one`, `integration_tests::invalid_theme_flag_exits_with_code_one_and_error_line` |
| S4 / G-1..G-5 / C-1 | `RecordOnly`에서 자막 소스 생성 0회·번역 호출 0회, `Transcribe`에서 `tui.json` `default_mode` 반영 및 번역 호출 0회, `play <파일>` 즉시 재생 탭 열기 | `integration_tests::s4_record_only_mode_never_starts_captions_and_makes_zero_translation_calls`, `integration_tests::s4_transcribe_mode_play_file_and_shutdown_order_session_before_engine` |
| S4 종료 순서 | 종료 시 세션(`SessionController::shutdown` → `transcript.txt` 플러시·녹음 마무리)이 엔진(`AssembledRuntime::shutdown`)보다 먼저 완료 | `integration_tests::s4_transcribe_mode_play_file_and_shutdown_order_session_before_engine` |
| 2.2 | `wants_tick()`이 `false`일 때 tick/재그리기 0회, 활성 시 최대 4 Hz | `runner::tests::redraw_rule_produces_zero_ticks_when_idle_and_caps_at_4hz_when_active` |

## 3. 검증 결과 (`scripts\check.ps1` 및 감사)

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace`: **285 passed / 0 failed / 6 ignored** (`rtt-tui`: 단위 50 + 통합 6 = 56 passed, 1 ignored)
- 비-테스트 코드(`crates/rtt-tui/src/*.rs`, `crates/rtt-tui/examples/*.rs`) `unwrap`/`expect`/`panic!`/`unsafe` 감사: **0건**
- `cargo tree -p rtt-tui -e normal` 중 `slint`/`winit` 검색: **0건**
- 실제 OpenAI 호출: **0회**

## 4. 자원 측정 (release, `scripts\measure.ps1`)

| 항목 | 대상 및 조건 | 기간 | 평균 CPU (1-core %) | Working Set (MB) | Private (MB) | 증거 CSV |
|---|---|---|---|---|---|---|
| 대기 (목표 ≤ 1%) | `target\release\examples\demo.exe --theme dark --exit-after-ms 33000` (`wants_tick=false`, 합성 자막 대기) | 30.00s (31샘플) | **0.21%** (`delta_cpu=0.0625s`, `max=3.09%`) | `min=7.453 / avg=7.496 / max=7.500` | `avg=2.127` | `C:\Users\user\source\evidence\rtt\w6-s4-idle-30s.csv` |
| 녹음 중 (실제 WASAPI) | release `s4_measure_real_recording_session_25s` (`WasapiRecorder` + `SessionController` + `AssembledRuntime::start_gated`, `RecordOnly`, FLAC 임시 폴더 저장 후 즉시 삭제, LiveCaptions 0 / OpenAI 0) | 20.01s (21샘플) | **0.16%** (`delta_cpu=0.0313s`, `max=1.55%`) | `min=13.562 / avg=13.562 / max=13.562` (증가 0) | `avg=3.410` | `C:\Users\user\source\evidence\rtt\w6-s4-recording-20s.csv` |

- 녹음 측정 중 생성된 임시 폴더(`rtt_tui_s2_6_s4_bench_record_*`)와 오디오 파일은 테스트 종료 시 즉시 삭제했으며 커밋·보고서에 인용하지 않았습니다.

## 5. 추가 의존성과 근거

- S4에서 추가한 외부 크레이트: **없음** (워크스페이스 내부 크레이트 `rtt-audio`, `rtt-session` 및 dev-dependency `serde_json`만 연결).

## 6. 미검증 항목

- **미검증**: 실제 `LiveCaptions.exe` + 실제 OpenAI API + 실제 스피커 출력을 결합한 대화형 종단 간 수동 확인(작업 규칙상 사용자 실행 중인 `LiveCaptions.exe` 미접촉 및 실제 OpenAI 호출 0회 제한; 오케스트레이터 실기기 검증 단계에서 수행).
