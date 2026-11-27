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
