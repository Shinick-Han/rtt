# W7 Report — M2 (`rtt-session`: 마이크 트랙 녹음·재생·모드·화자 저장·설정)

## 1. 변경 요약

M0(`4077f3b`) 이후 `crates/rtt-session` 범위에서만 `docs/mic-plan.md` 3.3(파일 형식)과 4.3(MS-1~MS-14)을 구현함. 기존 공개 API(`SessionController::new` 등)는 깨지 않고 유지함.

- **`crates/rtt-session/src/config.rs` (MS-12)**:
  - `TuiConfig`에 `default_mic: MicMode`(기본 `Off`)와 `speaker: SpeakerParams`(기본값 3.2) 추가(`f32` 필드에 맞춰 `Eq` 제거).
  - `parse_tui_config_str`에서 `default_mic` 및 `speaker` 각 필드를 개별 검증해 깨진 키만 기본값 + Notice로 복구(`lag_max_ms <= lag_min_ms`도 오류로 처리).
  - `F9`(`SetMic`/`CycleMic`)는 실행 중 상태만 변경하며 `tui.json`에 쓰지 않음.
- **`crates/rtt-session/src/storage.rs` (3.3, MS-11, MS-13)**:
  - `MicTrackRecord` 및 `PartRecord.mic: Option<MicTrackRecord>`(`#[serde(default, skip_serializing_if = "Option::is_none")]`, `version` 1 유지, `None`일 때 `"mic"` 키 미출력), `mic_part_filename`, `SessionStore::checked_mic_path` 추가.
  - `format_transcript_txt`: 화자가 있는 줄 앞에 `상대: `·`나: `·`미확인: ` 접두 추가, 화자가 없는 줄/세션은 기존과 바이트 동일(MS-11).
  - `scan_sessions(true)`: `complete:false` 마이크 트랙도 시스템 트랙과 동일하게 WAV/FLAC 헤더 길이 복구, `next_part_index_safe`가 `part-NNN.mic.*`까지 반영(MS-13).
- **`crates/rtt-session/src/controller.rs` (MS-1~MS-10, MS-14)**:
  - `SessionControllerConfig.initial_mic` 추가(`new()` 기본 `Off`, `from_tui_config`는 `tui.default_mic`).
  - 빌더 `SessionController::with_mic_recorder(self, Box<dyn Recorder>) -> Self` 추가(MS-3).
  - `SetMic`/`CycleMic` 처리, `snapshot()`에 `SessionUpdate::Mic` 포함, `sync_gate()`에서 `gate.set_mic_captions(mic.captions() && mode.captions() && player_closed)` 적용(MS-1, MS-2).
  - 듀얼 트랙 녹음 시작/정지/실패/폴백(`part-NNN.mic.<ext>`, channels=1, `offset_ms` 측정, `complete:false` 선저장, 마이크 시작 실패·미연결·단독 중단 시 시스템 녹음 유지 + Error 1회, `record_source=Microphone` 시 Notice 1회, 녹음 중 `records()` 변화 시 같은 세션 내 part 분할 + Notice, `mic_level` 변화 추적)(MS-4, MS-5, MS-6, MS-9).
  - `on_ui_update`/`flush_pending_tap`에서 `LogEntry.speaker` 복사 및 speaker-only 변경 재추가(MS-7).
  - `load_part_in_player`: 마이크 트랙이 있으면 `load_tracks([sys(0), mic(offset_ms)])` 호출, 파일 누락 또는 `load_tracks` 실패 시 `load(sys)` 폴백 + 세션 열기당 Notice 1회(part 전환·`SeekToLine`·재시작 공통)(MS-8).
  - `wants_tick()`에 `last_emitted_mic_state == MicCaptionsState::Pending` 조건 추가, `tick()`/`handle()`에서 `gate.mic_captions_state()` 변화 시 `Mic` 업데이트 및 `Failed` 전환 시 Error 1회(MS-10).
- **`crates/rtt-session/src/testing.rs`**:
  - `FakePlayer::load_tracks` 트랙 검증·호출 기록(`loaded_tracks_calls`)·`fail_next_load_tracks` 추가.
  - `FakeEngineGate::set_mic_captions_state` 및 `mic_captions_history` 추가.
- **`crates/rtt-session/tests/mic_tests.rs`**: MS-1~MS-14 및 지시서 필수 13개 시나리오 테스트 작성.

## 2. 규칙(MS-1~MS-14) 및 필수 시나리오 ↔ 테스트 표

| 규칙 / 시나리오 | 테스트 이름 (`crates/rtt-session/tests/mic_tests.rs`) | 결과 |
|---|---|---|
| MS-1, MS-2, 시나리오 6 (게이트 표: 작업 모드 × 마이크 모드 × 재생기) | `ms1_ms2_scen06_gate_truth_table_work_mode_x_mic_mode_x_player_open` | 통과 |
| MS-3, MS-4, 시나리오 2 (마이크 시작 실패·녹음기 없음 → 시스템 계속·Error 1회) | `ms3_ms4_scen02_mic_start_failure_and_missing_mic_recorder_continue_system` | 통과 |
| MS-4, MS-5, MS-9, 시나리오 1 (듀얼 트랙 녹음·정지·`offset_ms`·`mic_level`) | `ms4_ms5_ms9_scen01_dual_track_record_stop_manifest_and_mic_level` | 통과 |
| MS-4, 시나리오 5 (`record_source = microphone` → 마이크 트랙 없음·Notice 1회) | `ms4_scen05_primary_record_source_microphone_skips_mic_track_with_single_notice` | 통과 |
| MS-5, 시나리오 3 (마이크 녹음기만 죽음 → 마이크만 마무리·시스템 계속·Error 1회 + 시스템 죽음 시 마이크도 정지) | `ms5_scen03_mic_only_failure_finalizes_mic_and_keeps_system_recording` | 통과 |
| MS-6, 시나리오 4 (녹음 중 마이크 모드 변경: `records()` 변화 시 part 분할 + Notice, 유지 시 분할 없음) | `ms6_scen04_mic_mode_change_during_recording_splits_only_when_records_changes` | 통과 |
| MS-7, 시나리오 8 (`transcript.jsonl` speaker 복사 및 speaker만 바뀌어도 재추가·마지막 값 우선) | `ms7_scen08_transcript_jsonl_speaker_copy_and_speaker_only_update` | 통과 |
| MS-8, 시나리오 10 (두 트랙 `load_tracks`·offset·파일 누락/실패 시 폴백 + Notice 1회·part 전환/`SeekToLine`) | `ms8_scen10_dual_track_playback_load_tracks_offset_fallback_and_part_switch` | 통과 |
| MS-10, 시나리오 7 (`Mic` 업데이트·상태 전환·`Failed` Error 1회·`Pending` 동안 `wants_tick`) | `ms10_scen07_mic_update_state_transitions_failed_error_once_and_pending_wants_tick` | 통과 |
| MS-11, 시나리오 9 (`transcript.txt` 화자 접두 `상대: `/`나: `/`미확인: ` 및 speaker 없을 때 바이트 동일) | `ms11_scen09_transcript_txt_speaker_prefixes_and_byte_identical_without_speaker` | 통과 |
| MS-12, 시나리오 12 (`tui.json` `default_mic`·`speaker` 정상/깨진 값·`lag_max_ms <= lag_min_ms` + F9 비저장) | `ms12_scen12_tui_json_default_mic_and_speaker_valid_and_corrupt_fields` | 통과 |
| MS-13, 시나리오 11 (`part-NNN.mic.*` 번호 계산 및 `complete:false` 마이크 트랙 복구) | `ms13_scen11_recovery_part_number_includes_mic_files_and_incomplete_mic_track` | 통과 |
| MS-14, 시나리오 13 (마이크 끔: `session.json` mic 키 없음·`transcript.jsonl` speaker 키 없음·외부 파일 마이크 없음) | `ms14_scen13_mic_off_omits_mic_and_speaker_keys_and_external_has_no_mic` | 통과 |

## 3. `scripts/check.ps1` 실행 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w7\target`
- 명령: `.\scripts\check.ps1` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`)
- 결과: **ALL CHECKS PASSED** (종료 코드 0, 경고 0).
  - `rtt-session`: `mic_tests` 13/13, `r2_tests` 2/2, `r1_tests` 13/13, `session_tests` 31/31 (**총 59/59 통과**).
  - `rtt-core`: 7/7 통과, `rtt-session-core`: 11/11 통과, 창 버전(`rtt-ui`/`rtt-app`) 포함 전 crate 통과.
  - 비-테스트 코드(`crates/rtt-session/src/*.rs`) `unwrap`/`expect`/`panic!`/`unsafe` 전수 검사: **0건**.
- 실제 OpenAI 호출·마이크·스피커·LiveCaptions 접촉: **0회**.

## 4. 추가한 의존성과 근거

- 신규 외부 의존성: **없음**.

## 5. 미검증 항목

- 실기기 듀얼 트랙 WASAPI 녹음·`RodioPlayer::load_tracks` 재생·실 `rtt-tui` 통합: **미검증** (W8/W9/W6 병합 후 M5 및 오케스트레이터 실기기 확인 단계 예정; 본 단계는 두 개의 `FakeRecorder`·`FakePlayer`·`FakeEngineGate` 기반 임시 폴더 테스트 59건으로 검증 완료).
