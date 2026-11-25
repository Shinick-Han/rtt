# W7 Report — S1 (`rtt-session`)

## 1. 변경 요약

- `crates/rtt-session` 신규 crate 구현 (`#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`, 비-테스트 코드 `unwrap`/`expect`/`panic!`/`unsafe` 0건).
- 모듈 구성:
  - `src/config.rs`: `TuiConfig` (`<data_dir>/tui.json` 로드·저장, 모르는 키 무시, 필드별 기본값 복구, S-1 기본 `sessions_dir` 계산).
  - `src/media_probe.rs`: 외부 의존성 없는 순수 Rust WAV RIFF / FLAC `STREAMINFO` 헤더 길이 판독기 (S-8 미완료 part 복구용).
  - `src/storage.rs`: `SessionStore`, `SessionManifest`, `PartRecord`, 원자적 임시파일+rename 저장(`session.json`, `transcript.txt`), `transcript.jsonl` 줄 단위 flush·중복 시 마지막 항목 우선·`(part, offset_ms, sentence)` 정렬, `.trash/<id>-<유닉스초>` 이동(삭제 API 미사용), 외부 파일 경로 정규화·재사용·원본 누락 감지, 시작 시 S-8 복구 및 손상 항목 1회 Notice.
  - `src/controller.rs`: 단일 스레드 `SessionController` (`SessionBackend` 구현) — 의존성 주입 `SessionController::new(cfg, recorder: Box<dyn Recorder>, player: Box<dyn Player>, gate: Arc<dyn EngineGate>, clock: Arc<dyn Clock>)` 및 `UtcOffset` 주입, C-1~C-10 제어·전사 탭·멀티파트 재생·4Hz tick 제한·`Flac` `Unsupported` 시 `Wav` 폴백·안전 종료.
  - `src/testing.rs`: W6 demo 및 테스트에서 재사용 가능한 공개(`pub mod testing`, `#[doc(hidden)]` 아님) `FakeRecorder`, `FakePlayer`, `FakeEngineGate` 및 최소 WAV/FLAC 헤더 생성기.
- 루트 `Cargo.toml`의 `[workspace.dependencies]`에 `rtt-session = { path = "crates/rtt-session" }` 추가 및 `Cargo.lock` 갱신.
- 통합·시나리오 테스트 `crates/rtt-session/tests/session_tests.rs` 31건 작성(전부 임시 폴더에서 실행, 실제 `Documents\RTT` 및 `%LOCALAPPDATA%\RTT` 미접촉).

## 2. 규칙 ↔ 테스트 표

### 4.1 세션 저장 (S-1 ~ S-10)

| 규칙 | 테스트 이름 (`crates/rtt-session/tests/session_tests.rs`) | 결과 |
|---|---|---|
| S-1 위치·폴더명·충돌 접미사(`-2`, `-3`) | `s1_default_sessions_dir_and_collision_suffix` | 통과 |
| S-2 세션 폴더 파일 구성(`session.json`, `part-001`, `transcript.jsonl/txt`) | `s2_session_folder_files_layout` | 통과 |
| S-3 매니페스트 스키마·원자적 쓰기·`complete:false`→`true` | `s3_manifest_schema_atomic_write_and_incomplete_flag` | 통과 |
| S-4 `transcript.jsonl` 추가 전용·중복 시 마지막 우선·정렬 | `s4_transcript_jsonl_append_dedup_last_wins_and_sort_order` | 통과 |
| S-5 `transcript.txt` 형식·누적 시각·`--- part 2 ---` 경계 | `s5_transcript_txt_format_cumulative_time_and_part_boundary` | 통과 |
| S-6 `.trash` 이동(삭제 API 미사용)·녹음/재생 중 거부 | `s6_trash_moves_folder_without_deleting_and_refuses_active` | 통과 |
| S-7 외부 파일 재사용·비복사·`missing_media` 및 열기 Error | `s7_external_file_reuses_session_and_detects_missing_media` | 통과 |
| S-8 미완료 part(WAV/FLAC) 길이 복구·손상 건너뜀 Notice 1회·파일 무삭제 | `s8_startup_recovery_probes_wav_and_flac_and_skips_corrupt_with_single_notice` | 통과 |
| S-9 `tui.json` 기본값·모르는 키 무시·깨진 JSON/필드 복구·저장 왕복 | `s9_tui_config_defaults_unknown_keys_and_corrupt_fallback` | 통과 |
| S-10 사생활·로그/에러에 전사 글 및 사용자 경로 비노출 | `s10_privacy_no_transcript_text_or_user_paths_in_errors_or_logs` | 통과 |

### 4.2 제어 (C-1 ~ C-10)

| 규칙 | 테스트 이름 (`crates/rtt-session/tests/session_tests.rs`) | 결과 |
|---|---|---|
| C-1 게이트 동기화(`captions`, `translation`, `following`) | `c1_gate_sync_on_mode_and_following_session` | 통과 |
| C-2 녹음/재생 상호 배타 및 안내 문구 | `c2_mutual_exclusion_recording_vs_playback` | 통과 |
| C-3 `ToggleRecording` 생성·재사용·정지 마무리 | `c3_toggle_recording_creates_session_and_reuses_active_session` | 통과 |
| C-4 `NewSession` 녹음 중 즉시 새 세션 이어 녹음 / 대기 시 비움 | `c4_new_session_rolls_over_while_recording_and_clears_when_idle` | 통과 |
| C-5 `ContinueSession` 외부 세션 거부 및 `part-002` 추가 | `c5_continue_session_appends_part_002_and_rejects_external` | 통과 |
| C-6 전사 탭(지연 차감, `Failed` 번역 None, 종료 시 미확정 flush, 기타 업데이트 무시) | `c6_transcript_tap_latency_offset_failed_pending_flush_and_ignores_other_updates` | 통과 |
| C-7 재생 제어(`PlayPause`, `SeekBy`, `SeekTo`, `SeekToLine`, 멀티파트 자동 진행, `live_transcribing`) | `c7_playback_controls_multipart_advance_seek_to_line_and_live_transcribing` | 통과 |
| C-8 `current_line` 경계 및 빈 전사 처리 | `c8_current_line_tracking_across_boundaries_and_empty` | 통과 |
| C-9 `wants_tick`, 4Hz 제한, `take_failure` 정리 | `c9_tick_throttling_wants_tick_and_failure_handling` | 통과 |
| C-10 `shutdown` 안전 마무리 및 멱등성 | `c10_shutdown_finalizes_recording_and_closes_player_without_panic` | 통과 |

### W7 필수 시나리오 (1 ~ 10) 및 보조 검증

| 시나리오 | 테스트 이름 | 결과 |
|---|---|---|
| (1) 녹음→자막 3문장→정지 후 폴더 전체 검증 | `scenario_01_record_three_sentences_stop_verify_folder` | 통과 |
| (2) `NewSession`으로 녹음이 끊기지 않고 새 폴더로 넘어감 | `scenario_02_new_session_continues_recording_in_new_folder` | 통과 |
| (3) `ContinueSession`으로 `part-002` 생성 및 `transcript.txt` 경계 표시 | `scenario_03_continue_session_creates_part_002_and_boundary_in_txt` | 통과 |
| (4) 재생 중 녹음 거부·녹음 중 재생 거부 | `scenario_04_reject_record_during_playback_and_playback_during_record` | 통과 |
| (5) 전사 있는 세션 열면 `gate.captions=false`, 닫으면 복구 | `scenario_05_open_transcribed_session_disables_captions_close_restores` | 통과 |
| (6) 외부 파일 두 번 열어도 세션 1개 | `scenario_06_open_external_file_twice_creates_only_one_session` | 통과 |
| (7) `Trash`가 폴더를 `.trash`로 옮기고 지우지 않음 | `scenario_07_trash_moves_folder_without_deleting` | 통과 |
| (8) 깨진 `session.json`/`jsonl` 줄이 있어도 유효 목록 표시 | `scenario_08_corrupt_manifest_and_jsonl_still_lists_valid_sessions` | 통과 |
| (9) 모드 순환과 게이트 값 | `scenario_09_mode_cycle_updates_engine_gate` | 통과 |
| (10) `recorder.take_failure` 시 part 마무리 및 Error 1회 | `scenario_10_recorder_failure_finalizes_part_and_emits_error_once` | 통과 |
| (보조) `Flac` `Unsupported` 시 `Wav` 폴백 및 녹음 중 `Rename` 반영 | `flac_unsupported_falls_back_to_wav_and_rename_updates_live_status` | 통과 |

## 3. `scripts/check.ps1` 실행 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w7\target`
- 명령: `.\scripts\check.ps1` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`)
- 결과: **ALL CHECKS PASSED** (종료 코드 0, 경고 0).
  - `rtt-session-core`: 7 passed, 0 failed.
  - `rtt-session`: 31 passed, 0 failed (0.37s).
  - 비-테스트 코드(`crates/rtt-session-core/src/*.rs`, `crates/rtt-session/src/*.rs`) `unwrap`/`expect`/`panic!`/`unsafe` 전수 검사: **0건**.
- 실제 OpenAI 호출: 0회. 사용자가 실행 중인 `rtt.exe`, `rtt-tui.exe`, `LiveCaptions.exe` 미접촉.

## 4. 추가한 의존성과 근거

- 신규 외부 의존성: **없음** (WAV/FLAC S-8 복구용 헤더 판독도 순수 Rust 120줄로 구현해 의존성 추가 0건).
- 기존 워크스페이스 의존성만 재사용:
  - `rtt-core`, `rtt-session-core` (workspace path)
  - `log` (`0.4`, MIT OR Apache-2.0)
  - `serde` (`1`, `derive`, MIT OR Apache-2.0)
  - `serde_json` (`1`, MIT OR Apache-2.0)
  - `thiserror` (`2.0.21`, MIT OR Apache-2.0)
  - `time` (`0.3.55`, `local-offset`, MIT OR Apache-2.0; `rtt_store::UtcOffset`과 동일한 `time::UtcOffset` 재수출)
  - `rtt-testkit` (`dev-dependencies`, workspace path — `ManualClock`)

## 5. 미검증 항목

- 실기기 오디오(`rtt-audio`) 및 실 `rtt-tui` 통합 실행: **미검증** (W8/W9/W6 완료 후 S4 및 오케스트레이터 통합 단계에서 검증 예정; 본 단계는 `FakeRecorder`/`FakePlayer`/`FakeEngineGate` 기반 단위·시나리오 테스트로 검증 완료).
