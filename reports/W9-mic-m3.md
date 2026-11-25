# W9 M3 완료 보고서 — LiveCaptions 마이크 옵션 동기화, 화자 판정, 런타임, 분석기

- **작업자**: W9 (`rtt/w9-gate`, worktree `C:\Users\user\source\RTT\.worktrees\w9`)
- **기반 병합**: `6fb6591` (`main` = `f4ea97d`, M0 계약 포함)
- **커밋**:
  - `6eaa772` — `w9: redact CaptionsScrollViewer subtree and add reg get/set/restore (P1b)` (P1b 선행분: `CaptionsScrollViewer` 하위 전체 자막 가리기 + `reg get/set/restore`)
  - `9fa593b` — `w9: implement CAP-2..5, SP-1..9, RT-1..4 speaker attribution and analyzer (M3)`

---

## 1. 변경 요약

### 1.1 `crates/rtt-captions` (CAP-1 시그니처, CAP-2~CAP-5)
- `Cargo.toml`: 워크스페이스 내부 의존 `rtt-session-core` 추가(지시서 허용).
- `src/controller.rs`: `LiveCaptionsController::include_microphone(&self) -> Result<bool, ControllerError>` 및 `set_include_microphone(&mut self, on: bool) -> Result<(), ControllerError>` 공개 시그니처 추가.
  - 실제 UIA 메뉴 조작 본문(CAP-1)은 오케스트레이터의 `lc-mic dump --invoke` 결과를 받은 뒤 P1b에서 채운다(현재는 `ControllerError::Unavailable` 반환).
- `src/source.rs`:
  - `LiveCaptionsSource::with_mic_switch(self, switch: Arc<MicCaptionsSwitch>) -> Self` 빌더 추가(`from_config` 체이닝 가능).
  - 내부 `MicOptionSync` 구현:
    - **CAP-2**: 연결 직후·재연결 직후·`switch.desired()` 변경 시 적용, 폴링마다 비교하되 같은 값 반복 적용 없음, 상태 전이(`Pending` → `On`/`Failed(reason)`/`Off`).
    - **CAP-3**: 최초 변경 전 원래 설정값을 기억하고, `desired` 해제 및 소스 종료 시 원래 값이 `false`였을 때만 `false`로 원복(`original == true`면 끄지 않음).
    - **CAP-4**: 읽기/적용 실패 시 `Failed(reason)` 기록 후 자막 폴링을 중단하지 않고 30초 뒤 1회 재시도.
    - **CAP-5**: 스위치가 없거나 `desired`가 한 번도 켜지지 않았으면 `include_microphone`·`set_include_microphone` 호출 0회.

### 1.2 `crates/rtt-store` (3.3 일일 기록, SP-8)
- `src/history.rs`: `HistoryRecord`에 `#[serde(default, skip_serializing_if = "Option::is_none")] pub speaker: Option<Speaker>` 추가. `load_recent_history`가 `LogEntry.speaker`로 복원.
- `src/lib.rs`: 기존 `DataStore::append_history` 시그니처 유지(`None` 위임), `DataStore::append_history_with_speaker` 추가.

### 1.3 `crates/rtt-pipeline` (SP-1~SP-9, RT-3)
- `Cargo.toml`: 워크스페이스 내부 의존 `rtt-session-core` 추가(지시서 허용).
- `src/speaker.rs` (신규):
  - `SpeakerAttribution { meter, params, mic_switch }` 번들.
  - `pub fn attribution_window(first_at, last_growth_at, params) -> Option<(Timestamp, Timestamp, u64)>` (SP-2·SP-3).
  - `pub fn judge(window_ms: u64, s: Activity, m: Activity, params: &SpeakerParams) -> Speaker` 순수 함수 공개(SP-4; `probes/mic-drill-analyze`에서 직접 재사용).
- `src/engine.rs`, `src/runtime.rs`, `src/lib.rs`:
  - 기존 `PipelineDeps`, `PipelineEngine::new`, `spawn_pipeline`, `spawn_pipeline_gated`, `PipelineDriver::{new, new_gated}` 시그니처 및 기존 테스트 파일 무수정 원칙 유지.
  - `PipelineEngine::with_speaker_attribution`, `spawn_pipeline_with_speaker`, `PipelineDriver::new_with_speaker` 추가.
  - **SP-1**: 계측기+스위치 연결 && `desired()` && `state() == On` && 두 소스 모두 `is_running`일 때만 판정. 아니면 새 문장 `speaker = None`, 이미 정해진 `speaker`는 유지.
  - **SP-2·SP-3·SP-5**: `first_at`/`last_growth_at` 추적, 매 업데이트 재판정, `speaker`(또는 글·phase·state·번역) 변경 시에만 `EntryUpsert` 발행.
  - **SP-6**: `Speaker::Me && !params.translate_me`면 부분/확정 번역 요청 0건, 닫힐 때 `Done` + `translation = None`, 진행 중 요청 취소 및 결과 폐기(job_id 워터마크), 이후 `Me`가 아니게 재판정되면 일반 번역 규칙 복귀.
  - **SP-7**: SP-1 활성 시 `collect_reply_lines`에 `Them: ` / `Me: ` 접두(`Unknown`/`None`은 `Them: `), 마지막 `Them` 뒤 `Me` 제외, `Them` 0건이면 기존 `NO_CAPTIONS_MESSAGE` 실패; SP-1 비활성 시 기존과 바이트 동일.
  - **SP-8**: 확정 시점의 `speaker`를 일일 기록에 저장, `HistoryLoaded`에서 복원.
  - **SP-9**: `debug!` 로그에 문장 id, 창 길이, `s`/`m` voiced/covered, 판정 결과만 기록(글 내용 0바이트).
  - **RT-3**: `on_tick`에서 `meter.take_failure()` 확인 → `UiUpdate::Notice("화자 구분을 멈췄습니다: <이유>")` 1회 발행.

### 1.4 `crates/rtt-runtime` (RT-1, RT-2)
- `src/gate.rs`:
  - `SharedEngineGate::new(captions, translation)` 유지.
  - `with_speaker(self, meter: Arc<dyn ActivityMeter>, params: SpeakerParams) -> Self` 및 `mic_switch(&self) -> Arc<MicCaptionsSwitch>` 추가.
  - 실제 효과(`captions() && mic_captions()`): 켤 때 `meter.start()` → `switch.set_desired(true)` + `Pending`, 끌 때 `switch.set_desired(false)` → `meter.stop()`.
  - `mic_captions_state()` 4단계 우선순위: ① 요청 꺼짐 → `Off` ② 계측기 없음 또는 `start` 실패 → `Failed("화자 구분 계측기를 열 수 없습니다")` ③ 자막 꺼짐 → `Off` ④ 그 외 → `switch.state()`.
  - G-6 200ms 디바운스 유지.
- `src/assembly.rs`: `start_gated` 시그니처 유지, 게이트에 계측기가 있으면 `spawn_pipeline_with_speaker`로 전달, `shutdown()` 시 `gate.shutdown_mic()` 호출.

### 1.5 `probes/mic-drill-analyze` (RT-4 / 4.1 P-2)
- 워크스페이스 외부 독립 cargo 프로젝트(`probes/mic-drill-analyze`).
- 3.4 형식(`script.json`, `turns.jsonl`, `activity.jsonl`, `captions.jsonl`, `meta.json`)을 읽어:
  - `rtt_captions::similarity >= 0.6`로 대본 턴 정렬 및 2턴 이상 병합 문장("합쳐짐") 별도 집계.
  - 기록된 `rms_db`·`floor_db`로 AU-2 공식(`rms_db >= max(floor_db + floor_margin_db, abs_floor_db)`) 재계산 + 20ms 프레임 half-open 구간 집계 + `rtt_pipeline::speaker::judge` 호출.
  - 4.1 P-2 5변수 격자(3×4×3×3×3 = 324조합) 탐색 및 기본값/최적값 각각에 대해 종류별 정확도(`Unknown` 오답 처리), 누락된 내 턴 수(전체·normal), 합쳐진 문장 수, 지연 분포 `p5/p50/p95` 출력(자막 원문 출력 금지).
- 실행 방법: `probes\mic-drill-analyze\target\release\mic-drill-analyze.exe <drill-dir>`

---

## 2. `MicrophoneErrorTip` 검토 (오케스트레이터 P1a 피드백 #4)

오케스트레이터가 채집한 Windows 11 25H2 LiveCaptions UIA 트리에서 `Pane(50033) aid="MicrophoneErrorTip" class="Microsoft.UI.Xaml.Controls.TeachingTip" offscreen=true`가 확인되었다.

- **활용 가능성**: LiveCaptions에서 마이크 옵션을 켠 직후(또는 폴링 중) 마이크 장치 부재/권한 거부로 오류가 발생하면 `MicrophoneErrorTip`의 `IsOffscreen`이 `false`로 바뀔 가능성이 높다.
- **권장 적용 방식 (P1b / CAP-1 구현 시)**:
  1. `set_include_microphone(true)` 직후 토글 상태가 켜졌더라도 `MicrophoneErrorTip`을 `AutomationId`로 1회 조회하여 `IsOffscreen == false`이면 `ControllerError`를 반환해 `MicCaptionsState::Failed("마이크 오류(LiveCaptions MicrophoneErrorTip 표시)")`로 판정하는 보조 신호로 쓸 수 있다.
  2. 단, `MicrophoneErrorTip` 내부 텍스트나 자막 영역의 `Name`은 로그에 남기지 않으며, `IsOffscreen` 불리언 상태만 확인한다.
  3. 아직 실제 마이크 오류 상황에서 `IsOffscreen`이 `false`로 전환되는지 실측 확인은 안 되었으므로(**미검증**), P1b에서 메뉴 덤프를 받은 뒤 오케스트레이터 실측으로 확정하는 것이 안전하다.

---

## 3. 규칙 ↔ 테스트 표

| 규칙 | 내용 | 테스트 파일 | 테스트 이름 | 결과 |
|---|---|---|---|---|
| CAP-1 | `LiveCaptionsController` 두 메서드 시그니처 | `crates/rtt-captions/src/controller.rs` | 컴파일/트레이트 연결 (`Win32Backend`) | 통과 (실제 UIA 조작은 P1b 대기, **미검증**) |
| CAP-2 | 연결/재연결/desired 변경 시 적용, 중복 적용 방지 | `crates/rtt-captions/src/source.rs` | `cap2_cap3_applies_once_avoids_redundant_sets_and_restores_on_off_and_stop`, `cap2_reapplies_mic_option_after_reconnect` | 통과 |
| CAP-3 | 원상 복구(원래 false면 복원, 원래 true면 유지, 종료 시 복원) | `crates/rtt-captions/src/source.rs` | `cap2_cap3_applies_once_avoids_redundant_sets_and_restores_on_off_and_stop` | 통과 |
| CAP-4 | 실패 시 `Failed` 기록, 자막 계속 읽기, 1회 재시도 | `crates/rtt-captions/src/source.rs` | `cap4_failure_sets_failed_keeps_reading_captions_and_retries_once` | 통과 |
| CAP-5 | 스위치 없음 또는 desired 미활성 시 설정 접근 0회 | `crates/rtt-captions/src/source.rs` | `cap5_never_touches_mic_setting_when_switch_absent_or_never_desired` | 통과 |
| SP-1 | 조건별 `speaker`(`None` 또는 판정), 기존 `speaker` 보존 | `crates/rtt-pipeline/tests/speaker_attribution_tests.rs` | `sp1_preconditions_gate_attribution_and_never_erase_existing_speaker` | 통과 |
| SP-2·SP-3 | `first_at`/`last_growth_at` 및 창 `[first_at-lag_max, last_growth_at-lag_min)` | `crates/rtt-pipeline/src/speaker.rs`, `crates/rtt-pipeline/tests/speaker_attribution_tests.rs` | `sp3_attribution_window_calculation_and_empty_guard`, `sp2_sp3_sp5_rejudges_with_growth_window_and_emits_upsert_only_when_speaker_changes` | 통과 |
| SP-4 | `speaker::judge` 50% coverage, dominance, `min_voiced` 경계 | `crates/rtt-pipeline/src/speaker.rs` | `sp4_judge_coverage_dominance_and_min_voiced_boundaries` | 통과 |
| SP-5 | 매 업데이트 재판정, `speaker` 변경 시에만 `EntryUpsert` | `crates/rtt-pipeline/tests/speaker_attribution_tests.rs` | `sp2_sp3_sp5_rejudges_with_growth_window_and_emits_upsert_only_when_speaker_changes` | 통과 |
| SP-6 | `Me` 번역 0건, 진행 중 결과 폐기, 재판정 시 일반 규칙 복귀 | `crates/rtt-pipeline/tests/speaker_attribution_tests.rs` | `sp6_me_skips_translation_drops_in_flight_and_resumes_if_rejudged_them` | 통과 |
| SP-7 | 화자 접두, 마지막 `Them` 뒤 `Me` 제외, `Them` 없음 실패, 비활성 시 바이트 동일 | `crates/rtt-pipeline/tests/speaker_attribution_tests.rs` | `sp7_reply_prefixes_speakers_trims_trailing_me_and_fails_when_no_them` | 통과 |
| SP-8 / 3.3 | 일일 기록 `speaker` 저장(`None` 키 생략) 및 `HistoryLoaded` 복원 | `crates/rtt-store/tests/speaker_history_tests.rs`, `crates/rtt-pipeline/tests/speaker_attribution_tests.rs` | `sp8_history_roundtrips_speaker_and_omits_key_when_none`, `sp8_pipeline_persists_speaker_and_restores_in_history_loaded` | 통과 |
| SP-9 | `debug!` 로그에 자막 원문 미포함(id/창/voiced/결과만) | `crates/rtt-pipeline/src/engine.rs` | 정적 코드 감사 확인 | 통과 |
| RT-1 | `mic_captions_state` 4단계 순서, G-6 디바운스, 계측기 start/stop | `crates/rtt-runtime/src/gate.rs`, `crates/rtt-runtime/tests/speaker_gate_tests.rs` | `rt1_mic_captions_state_priority_and_meter_start_stop`, `rt1_g6_debounce_preserves_caption_source_and_reconciles_meter`, `rt1_rt2_start_gated_wires_speaker_attribution_and_skips_me_translation` | 통과 |
| RT-2 | `start_gated` 계측기 유/무 분기 | `crates/rtt-runtime/tests/speaker_gate_tests.rs` | `rt1_rt2_start_gated_wires_speaker_attribution_and_skips_me_translation`, `rt2_without_speaker_meter_leaves_attribution_off_and_translates_normally` | 통과 |
| RT-3 | `take_failure` → `Notice` 1회, 판정 중단 | `crates/rtt-pipeline/tests/speaker_attribution_tests.rs`, `crates/rtt-runtime/tests/speaker_gate_tests.rs` | `rt3_meter_failure_emits_notice_once_and_stops_attribution`, `rt1_rt2_start_gated_wires_speaker_attribution_and_skips_me_translation` | 통과 |
| RT-4 | `probes/mic-drill-analyze` 정렬, 합쳐짐, voiced 재계산, 지연 분포, 324 격자 탐색 | `probes/mic-drill-analyze/src/lib.rs` | `rt4_analyzes_synthetic_drill_alignment_merges_latency_and_grid_search`, `rt4_recomputes_voiced_and_respects_half_open_window` | 통과 |
| 마이크 끔 | 기존 테스트 전부 무수정 통과, 번역 요청 수 동일, 설정 접근 0회 | 워크스페이스 전체 기존 테스트 + `speaker_gate_tests.rs` + `source.rs` | `scripts\check.ps1` 전체 통과(기존 테스트 파일 0줄 수정), `rt2_without_speaker_meter_leaves_attribution_off_and_translates_normally`, `cap5_never_touches_mic_setting_when_switch_absent_or_never_desired` | 통과 |

---

## 4. 품질 게이트 및 안전 확인

- **`pwsh -NoProfile -File scripts\check.ps1`**: `ALL CHECKS PASSED` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` 전 크레이트 통과).
- **`probes/mic-drill-analyze`**: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (2/2), `cargo build --release` 통과.
- **`probes/lc-mic` (P1b 선행분 `6eaa772`)**: `CaptionsScrollViewer` 하위 전체 자막 가리기 + `reg get/set/restore` 반영 후 `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (12/12), `cargo build --release` 통과. (`probes\lc-mic\target\release\lc-mic.exe` 재빌드 완료 — `--invoke` 실행 준비됨.)
- **비-테스트 코드 안전 감사**: 수정/생성한 모든 비-테스트 `.rs` 파일에서 `unwrap`/`expect`/`panic!`/`todo!`/`unimplemented!` 0건. 신규 `unsafe` 0건(`probes/mic-drill-analyze` 포함 `#![forbid(unsafe_code)]`).
- **의존성**:
  - 워크스페이스 내부: `rtt-captions`, `rtt-pipeline`에 `rtt-session-core` 추가(지시서 허용).
  - 외부 crate 추가: **0건**.
  - `cargo tree -p rtt-tui`에 `slint`/`winit` **0건**.
- **실행 제한 준수**: 실제 `LiveCaptions.exe` 연결/조작 0회, 마이크/스피커 캡처 0회, OpenAI API 호출 0회, 실행 중인 사용자 프로세스 미접촉.

---

## 5. 미검증 항목

1. **CAP-1 실제 LiveCaptions UIA 메뉴 조작** (`LiveCaptionsController::include_microphone` / `set_include_microphone`): **미검증** (오케스트레이터의 `lc-mic dump --invoke` 결과 수령 후 P1b에서 구현 예정).
2. **`MicrophoneErrorTip` 실기기 동작**: 실제 마이크 권한 거부/장치 오류 시 `IsOffscreen` 변화 여부 **미검증**.
3. **실제 `WasapiActivityMeter` 연동 및 P-2 실대화 연습 데이터 분석**: **미검증** (M3는 가짜 계측기와 합성 3.4 기록으로 검증; 실기기 P-2는 오케스트레이터와 사용자 진행 후 분석기 실행).
