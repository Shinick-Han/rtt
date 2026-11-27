# W1 Notes 보고서 (`rtt/w1-notes`)

## M0에서 정한 빌더·함수 이름 및 조립 위치

- **`SharedNotesSettings` 생성**: `rtt_runtime::assembly::prepare_assembly`에서 `SharedNotesSettings::new(loaded.config.notes_settings())`로 생성하여 `PreparedAssembly.notes_settings`와 `AssemblyConfig.notes_settings`에 공유한다.
- **`NotesService` 생성 및 종료 위치**: `rtt_runtime::assembly::AssembledRuntime::start_gated_with_prices`에서 `NotesService::start(cfg.data_dir.clone(), cfg.notes_settings.clone(), Arc::clone(&ui_sink), cfg.utc_offset)`로 생성한다(파이프라인과 같은 `UiSink` 공유). `AssembledRuntime::notes_service(&self) -> Arc<NotesService>` 및 `AssembledRuntime::destination_lister(&self) -> Arc<dyn DestinationLister>`로 노출하며, `AssembledRuntime::shutdown(self)`에서 캡션·파이프라인 종료(`self.pipeline.join()`) 뒤 `self.notes_service.shutdown(NOTES_SHUTDOWN_WAIT)`(`5s`)를 호출한다.
- **`SettingsController`에 노트 설정과 `DestinationLister`를 주는 방법** (`crates/rtt-session/src/settings.rs`):
  - `SettingsController::with_notes_settings(self, notes_settings: SharedNotesSettings) -> Self`
  - `SettingsController::with_destination_lister(self, lister: Arc<dyn DestinationLister>) -> Self`
  - 조회용 getter: `SettingsController::notes_settings(&self) -> &SharedNotesSettings`, `SettingsController::destination_lister(&self) -> &Arc<dyn DestinationLister>`
  - `crates/rtt-tui/src/runner.rs`(`run_tui_app`)에서 `SettingsController::new(...)` 직후 `.with_notes_settings(prepared_asm.notes_settings.clone())`를 연결하고, `AssembledRuntime::start_gated_with_prices` 성공 직후 `.with_destination_lister(runtime.destination_lister())`를 연결한다.
- **`PipelineDeps` / `PipelineEngine` 빌더**:
  - `PipelineDeps::with_note_taker(self, note_taker: Arc<dyn NoteTaker>) -> Self`
  - `PipelineDeps::with_note_sink(self, note_sink: Arc<dyn NoteSink>) -> Self`
  - `PipelineDeps::with_notes_settings(self, notes: SharedNotesSettings) -> Self`
  - `PipelineEngine::with_note_sink(self, note_sink: Arc<dyn NoteSink>) -> Self`
  - `PipelineEngine::with_notes_settings(self, notes: SharedNotesSettings) -> Self`

---

## M0 — 노트 계약(4장), 4.6 배선 및 NT-1

### 1. 완료 항목 / 미완료 항목

- **완료**:
  - 4.1 `crates/rtt-core/src/notes.rs` 신설, `lib.rs` `pub use notes::*;`, `CONTRACT_VERSION = 6`
  - 4.2 `ModelPurpose::Notes`, `UiUpdate::Notes(NotesView)`, `UiUpdate::NotesExport(ExportState)`, `UiCommand::RequestSummary`, `Config` 새 필드 6개(`notes_enabled`, `notes_model`, `notes_extra`, `notes_interval_s`, `notes_auto_summary`, `notes_export`), `Config::effective_notes_model()`, `Config::notes_settings()`
  - 4.3 `crates/rtt-store/src/config.rs` `load_config`/`parse_config_str` 새 키 6개 파싱(잘못된 값 → 기본값 + 알림, `notes_model` 빈 문자열 허용, `notes_interval_s` 30 미만 시 30으로 보정, `notes_export` 객체 파싱 실패 시 `Off` + 알림)
  - 4.4 `crates/rtt-session-core/src/lib.rs` `SESSION_CONTRACT_VERSION = 5`, `SettingsCommand` 3개·`SettingsTask` 2개·`SettingsStatus` 3필드·`SettingsUpdate::Destinations` 추가, `rtt-core` notes 타입 전체 재수출
  - 4.5 새 crate `crates/rtt-notes` 뼈대(`NotesService::start`, `shutdown`, `NoteSink`, `DestinationLister`) 및 루트 `Cargo.toml`·`Cargo.lock` 갱신(새 외부 의존성 없음)
  - 4.6 배선: `impl NoteTaker for OpenAiClient`/`LlmSwitch`, `rtt-llm/src/catalog.rs` `ModelPurpose::Notes` probe 분기, `PipelineDeps`/`PipelineEngine`/`PipelineDriver` 확장, `AssemblyConfig`/`PreparedAssembly`/`AssembledRuntime` 배선 및 종료 시 5s `NotesService::shutdown`, `SettingsController` 빌더 및 `runner.rs` 연결, `rtt-tui`·`rtt-session`·테스트들의 기계적 컴파일 수정(기존 동작 유지)
  - 4.7 `N-C11` (`NotesExport::label()`: `Off`, `Obsidian · {vault_name}`, `Notion · {parent_title}`)
  - 8장 `NT-1` 단위 테스트 8개 추가
- **미완료**: 없음(M1 항목은 다음 알림 대기).

### 2. 바꾼 파일

- 루트: `Cargo.toml`, `Cargo.lock`
- `crates/rtt-core`: `src/notes.rs`(신규), `src/lib.rs`, `src/config.rs`, `src/provider.rs`, `src/ui.rs`
- `crates/rtt-session-core`: `src/lib.rs`
- `crates/rtt-store`: `src/config.rs`, `tests/store_tests.rs`
- `crates/rtt-notes`: `Cargo.toml`(신규), `src/lib.rs`(신규)
- `crates/rtt-llm`: `src/client.rs`, `src/switch.rs`, `src/catalog.rs`
- `crates/rtt-pipeline`: `src/engine.rs`, `src/runtime.rs`, `tests/{clear_live,language,llm_availability,memory_and_late_partial,pipeline,reopen,speaker_attribution,translation_switch}_tests.rs`
- `crates/rtt-runtime`: `Cargo.toml`, `src/assembly.rs`, `tests/{assembly,gate,r1_gate_ids,speaker_gate}_tests.rs`
- `crates/rtt-session`: `src/settings.rs`
- `crates/rtt-tui`: `src/runner.rs`, `src/state.rs`, `src/settings_ui.rs`, `src/fake_backend.rs`, `examples/tui-demo.rs`, `tests/{integration,onboard_ui}_tests.rs`
- 보고서: `reports/W1-notes.md`

### 3. 새 `pub` 항목

- `rtt-core`:
  - `notes` 모듈 및 재수출: `NOTES_MAX_TRANSCRIPT_CHARS`, `NoteId`, `NoteLine`, `Keynote`, `KeynoteRequest`, `KeynoteOutput`, `SummaryRequest`, `SummaryOutput`, `NoteTaker`, `NullNoteTaker`, `NoteEvent`, `NoteSink`, `NullNoteSink`, `SummaryState`, `NotesView`, `ExportState`, `NotesExport`(및 `label()`), `Destination`, `DestinationLister`, `NotesSettings`, `SharedNotesSettings`(`new`, `snapshot`, `set_enabled`, `set_export`)
  - `config`: `MIN_NOTES_INTERVAL_S`, `Config::{notes_enabled, notes_model, notes_extra, notes_interval_s, notes_auto_summary, notes_export}`, `Config::effective_notes_model`, `Config::notes_settings`
  - `provider`: `ModelPurpose::Notes`
  - `ui`: `UiUpdate::Notes`, `UiUpdate::NotesExport`, `UiCommand::RequestSummary`
  - `CONTRACT_VERSION = 6`
- `rtt-session-core`:
  - `SESSION_CONTRACT_VERSION = 5`
  - `rtt-core` notes 심볼 재수출
  - `SettingsCommand::{SetNotesEnabled, ListDestinations, SetExport}`
  - `SettingsTask::{ListingDestinations, SavingNotes}`
  - `SettingsStatus::{notes_enabled, notes_model, notes_export}`
  - `SettingsUpdate::Destinations`
- `rtt-notes`:
  - `NotesService` (`start`, `shutdown`, `impl NoteSink`, `impl DestinationLister`), `UtcOffset` 재수출
- `rtt-pipeline`:
  - `PipelineDeps::{note_taker, note_sink, notes}`, `PipelineDeps::{with_note_taker, with_note_sink, with_notes_settings}`
  - `PipelineEngine::{with_note_sink, with_notes_settings}`
- `rtt-runtime`:
  - `assembly::NOTES_SHUTDOWN_WAIT` (`5s`)
  - `AssemblyConfig::{note_taker, notes_settings}`
  - `PreparedAssembly::notes_settings`
  - `AssembledRuntime::{notes_service, destination_lister}`
- `rtt-session`:
  - `SettingsController::{with_notes_settings, with_destination_lister, notes_settings, destination_lister}`

### 4. 정한 제한 시간

- `rtt_runtime::assembly::NOTES_SHUTDOWN_WAIT`: `Duration::from_secs(5)` (4.6 명세 준수).
- LLM 키노트/요약 호출 제한 시간: M1에서 확정 예정(M0 미구현).

### 5. `check.ps1` 실행 결과 및 테스트 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`
- `scripts/check.ps1` 마지막 출력: `ALL CHECKS PASSED`
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과(경고 0)
  - `cargo test --workspace`: **469 passed, 0 failed, 13 ignored** (기존 461 + 신규 NT-1 테스트 8개)
  - `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.4.1`
  - `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 108 files`
- 기존 프롬프트 파일 무변경 확인: `git diff main -- crates/rtt-llm/prompts/translate_system.txt crates/rtt-llm/prompts/reply_system.txt` 비어 있음.
- 실제 LLM/CLI 호출: 미검증(M0 범위 밖, 금지).

### 6. 계획과 다르게 한 점 / 임시 우회

- **SummaryState `Default` 구현**: 계획서 4.1에는 수동 `impl Default`라고 적혀 있으나, `clippy -- -D warnings`의 `clippy::derivable_impls` 규칙을 통과하기 위해 `#[derive(Default)]` + `#[default] Idle`로 작성했다(동작·API 완전히 동일).
- **`PipelineDeps` 기본 생성자 이름**: 기존 코드에 `PipelineDeps::new`가 없고 `PipelineDeps::production`이 존재하므로, `PipelineDeps::production`에 `NullNoteTaker`, `NullNoteSink`, `enabled: false`(및 `auto_summary: false`, `export: NotesExport::Off`) 기본값을 넣고 `with_note_taker`/`with_note_sink`/`with_notes_settings` 빌더를 추가했다.
- **`rtt-llm/src/catalog.rs`의 `ModelPurpose::Notes` 분기**: 컴파일을 위해 `probe_model`의 `ModelPurpose::Notes` 분기를 `ModelPurpose::Translate`와 같은 비스트리밍 시험 호출 사다리로 연결했다(5.4 N-S1 요구와 일치).

### 7. 열린 질문

- 없음. M0 병합 후 M1 알림 대기 중.

---

## M1 — LLM 노트 생성(5.1), 파이프라인 노트 엔진(5.2), N-C3~N-C5, NT-2~NT-4 및 NI-1

### 1. 완료 항목 / 미완료 항목

- **완료**:
  - 5.1 `crates/rtt-llm` 노트 프롬프트·파싱·`NoteTaker` 구현(`N-L1`~`N-L6`):
    - 새 프롬프트 파일 `prompts/keynotes_system.txt`, `prompts/summary_system.txt` 추가 및 `prompts.rs` 템플릿·빌더(`keynotes_system_prompt`, `summary_system_prompt`) 구현(기존 `translate_system.txt`·`reply_system.txt` 무변경).
    - `parse.rs`: `parse_keynotes`(최대 5개, 200자 제한, 글머리·번호·빈 줄 정규화, 빈 응답 허용) 및 `parse_summary`(공백 제거, 빈 본문 `BadResponse`, 펜스 코드 블록 외부의 최상위 `#` 헤딩만 `##`로 하향).
    - `client.rs`: `OpenAiClient`의 `NoteTaker::extract_keynotes`(비스트리밍 JSON 응답, `notes_model`/`notes_extra` 적용, 화자 표시 `Me:`/`Them:` 또는 생략) 및 `NoteTaker::summarize_stream`(SSE 스트리밍, `on_delta` 전달, 취소 협력, `Usage.model == notes_model`, 본문·자막 로그 미출력 `N-L6`).
  - 5.2 `crates/rtt-pipeline` 노트 상태 기계 및 전용 레인 구현(`3.1`~`3.3`, `N-E1`~`N-E7`, `N-C3`~`N-C5`):
    - `notes.rs`: `NotesManager`, 활성 노트/종료 대기 노트(`EndingNote`) 생명주기, 300,000자(최신 기준) 자름, `sent_up_to_seq` 진행 추적, 자동 키노트(최소 8줄 + `notes_interval_s` 경과 또는 40줄 이상, 중복 1회 제한), F8 수동 요약(자막 0줄 시 `N-C3`, 이미 생성 중 무시, 저장 알림 `N-C4`), 3연속 키노트 실패 시 `N-C5` 알림(성공 시 카운터 초기화), `ClearLive` 시 `notes_auto_summary && lines >= 20` 자동 요약 및 늦은 키노트/요약 결과 분리 처리, UI 줄 수 1초·요약 조각 100ms 스로틀, 종료 시 진행 중 노트 작업 취소 및 `NoteEvent::Ended` 방출, `NoteEvent` 순서(`Started` -> `Keynotes`/`Summary` -> `Ended`, 빈 노트 미전송 `N-E7`).
    - `runtime.rs`: `WorkerKind::Notes` 레인 및 `ThreadSpawner` 4번째 전용 스레드(`"rtt-notes"`) 추가(번역·답변 레인 무차단).
    - `engine.rs`: 닫힌 문장 훅(`id >= reply_floor`, `skip_for_me`·`translation_off` 이전), `UiCommand::RequestSummary`·`UiCommand::ClearLive`·`on_tick`·`shutdown` 연결, 키노트·요약 `Usage`를 `CostMeter::record_usage(..., false)` 및 실패 시 `record_error()`로 기록(`max_hourly_usd` 차단 제외).
  - 8장 자동 테스트 `NT-2`, `NT-3`, `NT-4` 추가:
    - `crates/rtt-llm/tests/notes_tests.rs`: 6개 오프라인 테스트(로컬 루프백 모의 서버 사용, 실네트워크 0).
    - `crates/rtt-pipeline/tests/notes_tests.rs`: 7개 오프라인 테스트(300k 자름·`CostMeter`·`ThreadSpawner` 비차단 검증 포함).
  - 8장 `NI-1` 실호출 수동 테스트(`#[ignore]`) 및 가공 영문 회의 픽스처(`crates/rtt-llm/tests/fixtures/notes-meeting-en.txt`, 약 80줄) 작성 완료.
- **미완료 / 미검증**:
  - `NI-1`(`ni_1_live_keynotes_and_summary_from_fixture`) 실제 LLM API 실행: 규칙에 따라 작성만 완료하고 실행하지 않음(**미검증**).

### 2. 바꾼 파일

- `crates/rtt-llm`:
  - 신규: `prompts/keynotes_system.txt`, `prompts/summary_system.txt`, `tests/fixtures/notes-meeting-en.txt`, `tests/notes_tests.rs`
  - 수정: `src/client.rs`, `src/lib.rs`, `src/parse.rs`, `src/prompts.rs`, `src/switch.rs`, `tests/llm_tests.rs`
- `crates/rtt-pipeline`:
  - 신규: `src/notes.rs`, `tests/notes_tests.rs`
  - 수정: `src/engine.rs`, `src/lib.rs`, `src/runtime.rs`, `tests/memory_and_late_partial_tests.rs`
- 보고서: `reports/W1-notes.md`
- 소유 경로 외(`rtt-notes`, `rtt-tui`, `rtt-session`, `rtt-core`, `rtt-store`, `Cargo.toml`, `Cargo.lock` 등) 및 기존 프롬프트(`translate_system.txt`, `reply_system.txt`) 변경 없음.

### 3. 새 `pub` 항목

- `rtt-llm`:
  - `DEFAULT_KEYNOTES_TIMEOUT` (`45s`), `DEFAULT_SUMMARY_TIMEOUT` (`180s`)
  - `ClientTimeouts::{keynotes, summary}`
  - `KEYNOTES_SYSTEM_TEMPLATE`, `SUMMARY_SYSTEM_TEMPLATE`
  - `keynotes_system_prompt`, `summary_system_prompt`
  - `MAX_KEYNOTE_ITEMS` (`5`), `MAX_KEYNOTE_ITEM_CHARS` (`200`)
  - `parse_keynotes`, `parse_summary`
- `rtt-pipeline`:
  - `notes` 모듈 및 재수출: `NO_CAPTIONS_TO_SUMMARIZE_MESSAGE` (`N-C3`), `format_summary_saved_notice` (`N-C4`), `format_notes_update_error_notice` (`N-C5`), `format_notes_error`, `format_note_id_and_title`, `KEYNOTE_MIN_NEW_LINES` (`8`), `KEYNOTE_FAST_NEW_LINES` (`40`), `KEYNOTE_EXISTING_LIMIT` (`20`), `KEYNOTE_FAILURE_NOTICE_THRESHOLD` (`3`), `AUTO_SUMMARY_MIN_LINES` (`20`), `MAX_NOTES_ERROR_CHARS` (`120`)
  - `PipelineInput::{KeynotesResult, SummaryDelta, SummaryResult}`
  - `PipelineAction::{StartKeynotes, StartSummary}`
  - `WorkerKind::Notes`

### 4. 정한 제한 시간

- `rtt_llm::DEFAULT_KEYNOTES_TIMEOUT`: `Duration::from_secs(45)` (`ClientTimeouts::keynotes` 기본값, 비스트리밍 키노트 호출)
- `rtt_llm::DEFAULT_SUMMARY_TIMEOUT`: `Duration::from_secs(180)` (`ClientTimeouts::summary` 기본값, 긴 회의 전체 스트리밍 요약 호출)

### 5. `check.ps1` 실행 결과 및 테스트 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`
- `scripts/check.ps1` 마지막 출력: `ALL CHECKS PASSED`
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과(경고 0)
  - `cargo test --workspace`: **482 passed, 0 failed, 14 ignored** (M0 469/0/13 대비 자동 테스트 +13, `#[ignore]` NI-1 +1)
  - `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.4.1`
  - `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 109 files`
- 기존 프롬프트 파일 무변경 확인: `git diff main -- crates/rtt-llm/prompts/translate_system.txt crates/rtt-llm/prompts/reply_system.txt` 비어 있음.
- 실제 LLM/CLI 호출(`NI-1`): **미검증**(작성만 완료, 규칙상 미실행).

### 6. 계획과 다르게 한 점 / 임시 우회

- **`format_note_id_and_title` 날짜 포맷**: `rtt-pipeline`은 `Cargo.toml` 변경 금지(소유 경로 밖)로 `time` crate에 직접 의존하지 않으므로, 기존 의존성 `rtt_store::format_rfc3339_millis(at, utc_offset)` 출력을 파싱해 `YYYYMMDD-HHMMSS` / `YYYY-MM-DD HH:MM` 형식을 생성했다(동작·형식 명세와 동일).
- **연속 키노트 실패 시 재시도 간격**: 키노트 호출이 실패해 미전송 줄이 40줄 이상 남아 있는 경우에도 매 틱마다 즉시 재요청하지 않도록 `consecutive_keynote_failures > 0`일 때는 `notes_interval_s` 경과 후 재시도하게 백오프를 적용했다.

### 7. 열린 질문

- 없음. M1 병합 후 다음 지시 대기 중.
