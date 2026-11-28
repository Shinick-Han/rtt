# W1 보고서 — REVIEW (브리프 계약 M0 · 브리프 생성 M1)

## M0 — 브리프 계약 · 뼈대 · 화면 전달 길

### W2·W3 M1 핸드오프 요약 (바로 쓸 것)

1. **상태를 화면에 보내는 함수 (`crates/rtt-notes/src/review.rs`, `rtt_notes` 루트 re-export)**
   - `rtt_notes::send_review_state(ui: &dyn UiSink, id: NoteId, state: ReviewState)` → `UiUpdate::NotesReview { id, state }` 전송.
   - `rtt_notes::send_review_status(ui: &dyn UiSink, pending: usize)` → `UiUpdate::ReviewStatus(ReviewStatus { pending })` 전송.
   - `rtt_notes::send_review_update(ui: &dyn UiSink, id: NoteId, state: ReviewState, pending: usize)` → 위 둘을 순서대로 전송.
   - TUI 수신 경로 (`crates/rtt-tui/src/state.rs`):
     - `TuiState::apply_update`가 `UiUpdate::NotesReview { id, state }`를 받으면 현재 `notes_view.id == Some(id)`일 때 `notes_view.review`를 갱신한다. 이후 파이프라인이 `UiUpdate::Notes`로 문장 수·키노트를 갱신하더라도 파이프라인 측 `review`가 바뀌지 않았으면 `NotesReview`로 받은 상태를 보존한다(새 노트로 바뀌거나 파이프라인이 `review`를 명시적으로 바꾸면 갱신).
     - `UiUpdate::ReviewStatus(status)`는 `TuiState.review_status`에 저장되며 W3는 `state.review_status().pending`으로 Live 상태 줄(`RV-8`)을 그릴 수 있다.

2. **`ReviewQueue`를 만드는 곳**
   - 상시 런타임(백그라운드 워커): `crates/rtt-notes/src/lib.rs`의 `NotesService::start_with_runner` 안에서 `WorkerContext.review_queue`로 이미 생성·보유한다(`ReviewQueue::with_runner(Arc::clone(&runner), ReviewStore::new(data_dir), settings, path_override)`).
     - `NotesService::review_queue(&self) -> ReviewQueue` 헬퍼도 제공하며, `NotesService::set_review_poll_s(seconds)` / `review_poll_s()`로 `config.review_poll_s`(60..=3600, 기본 300)를 전달한다(`AssembledRuntime::start_gated_with_prices`에서 이미 배선 완료).
     - `WorkerContext::handle_item`에 `QueuedItem::Other(NoteEvent::Brief { .. })` 및 `QueuedItem::CheckReviews` 분기가 열려 있다(M0은 빈 분기).
   - 헤드리스 CLI (`rtt --merge-reviews`, R-16): `crates/rtt-tui/src/main.rs`의 `if cli.merge_reviews` 분기에서 `rtt_store::load_config(&data_dir)`, `ReviewStore::new(data_dir)`, `SharedNotesSettings::new(loaded.config.notes_settings())`, `ReviewQueue::new(store, settings)`로 생성해 `sync()`를 호출하면 된다(`crates/rtt-tui/Cargo.toml`에 `rtt-notes`, `rtt-store` 의존성 추가 완료).
   - 오프라인 단위 테스트: `ReviewQueue::with_runner(fake_runner, ReviewStore::new(dir), settings, Some(fake_path))`.

3. **새 `SettingsCommand`와 `ReviewDbLister` / `ReviewTrigger` 쓰는 법 (`rtt-core`, `rtt-session-core`, `rtt-session`, `rtt-runtime`)**
   - `SettingsStatus`에 `notes_review: bool` 추가(`default = true`), `NotesExport::Notion`에 `review_db: Option<String>`·`review_db_title: Option<String>` 추가(기존 `config.json` 호환).
   - `SettingsCommand` 새 변형 4개:
     - `SettingsCommand::SetReview(bool)` — `notes_review` 저장 및 `SharedNotesSettings::set_review` 갱신.
     - `SettingsCommand::SetReviewDatabase { id, title }` — 현재 `NotesExport::Notion`의 `review_db`/`review_db_title` 갱신·저장.
     - `SettingsCommand::ListReviewDatabases` — 워커 스레드에서 `ReviewDbLister::list()` 실행 후 `SettingsUpdate::Busy(SettingsTask::ListingReviewDatabases)` → `SettingsUpdate::ReviewDatabases { items: Vec<ReviewDatabase>, problems: Vec<String> }` 방출.
     - `SettingsCommand::CheckReviews` — `ReviewTrigger::check_now()` 호출로 `NotesService` 워커에 `QueuedItem::CheckReviews`를 즉시 적재.
   - `ReviewDbLister` (`rtt_core::ReviewDbLister`, `rtt_session_core::ReviewDbLister`):
     - `fn list(&self) -> (Vec<ReviewDatabase>, Vec<String>)` (`ReviewDatabase { id: String, title: String, valid: bool }`, `valid == false`이면 W3가 흐리게 표시하고 `RV-10` 안내).
     - 구현체: `NotesService` (`crates/rtt-notes/src/lib.rs`, M0은 빈 목록 반환). 주의: `NotesService`가 `DestinationLister`와 `ReviewDbLister` 둘 다 구현하므로 둘 다 import한 코드에서는 `ReviewDbLister::list(svc.as_ref())`처럼 트레이트 한정 호출을 사용한다.
     - 배선 완료: `AssembledRuntime::review_db_lister()` / `review_trigger()` → `crates/rtt-tui/src/runner.rs`에서 `SettingsController::with_review_db_lister(...)` / `.with_review_trigger(...)` 연결 완료.

---

### 1. 변경 내용 (계획서 4장 · 6장 M0 소유 범위)

- **`rtt-core` (`CONTRACT_VERSION` 6 → 7)**
  - `crates/rtt-core/src/notes.rs`: `ActionItem`, `BriefOutput` (`is_empty()`), `BriefRequest`, `NoteTaker::brief` (+ `NullNoteTaker::brief`), `NoteEvent::Brief`, `ReviewState`, `NotesView.review`, `NotesExport::Notion { review_db, review_db_title }`, `NotesSettings.review` (+ `SharedNotesSettings::set_review`), `ReviewStatus`, `ReviewDatabase`, `ReviewDbLister`, `ReviewTrigger` + `NullReviewTrigger`.
  - `crates/rtt-core/src/config.rs`: `notes_review: bool` (기본 `true`), `review_poll_s: u64` (기본 `300`, `MIN_REVIEW_POLL_S = 60`, `MAX_REVIEW_POLL_S = 3600`).
  - `crates/rtt-core/src/ui.rs`: `UiUpdate::NotesReview { id, state }`, `UiUpdate::ReviewStatus(ReviewStatus)`.
- **`rtt-session-core` (`SESSION_CONTRACT_VERSION` 5 → 6)**
  - `crates/rtt-session-core/src/lib.rs`: 새 `rtt-core` 타입 재수출, `SettingsCommand::{SetReview, SetReviewDatabase, ListReviewDatabases, CheckReviews}`, `SettingsTask::ListingReviewDatabases`, `SettingsStatus.notes_review`, `SettingsUpdate::ReviewDatabases`.
- **`rtt-store`**
  - `crates/rtt-store/src/config.rs`: `notes_review` 파싱, `review_poll_s` 60..=3600 클램프 파싱, 기존 `review_db` 없는 Notion `notes_export` 호환 검증 테스트 추가(`crates/rtt-store/tests/store_tests.rs`).
- **`rtt-notes` 뼈대 및 화면 전달 길 배선**
  - `crates/rtt-notes/src/review.rs` 신규: `ProposalBackend`, `ProposalStatus`, `Proposal`, `ReviewStore`, `ReviewQueue` (`propose`/`sync`/`pending_count` 빈 스텁), `render_brief_markdown` 빈 스텁, `note_brief_md_path`, `send_review_state` / `send_review_status` / `send_review_update`.
  - `crates/rtt-notes/src/lib.rs`: `NotesService`에 `review_queue`·`review_poll_s`·`ReviewDbLister`·`ReviewTrigger` 및 `NoteEvent::Brief`/`CheckReviews` M0 no-op 배선.
  - `crates/rtt-runtime/src/assembly.rs`, `crates/rtt-session/src/settings.rs`, `crates/rtt-tui/src/{cli.rs,main.rs,runner.rs,state.rs,fake_backend.rs}`, `crates/rtt-tui/Cargo.toml`: `--merge-reviews` 옵션 자리, `ReviewDbLister`/`ReviewTrigger` 배선, `TuiState` 수신·보존 경로 및 컴파일 호환성 유지(기존 앱 동작 변화 없음).
  - `crates/rtt-llm/src/{client.rs,switch.rs}`, `crates/rtt-pipeline/src/{notes.rs,runtime.rs}` 및 기존 테스트 파일: 새 계약 필드·메서드 스텁 반영. 기존 프롬프트 4개(`translate_system.txt`, `reply_system.txt`, `keynotes_system.txt`, `summary_system.txt`) 미수정, 새 외부 의존성 없음.

### 2. 검증 결과

- 실행 명령: `cargo fmt` 후 `.\scripts\check.ps1` (`C:\Users\user\source\RTT\.worktrees\r1`)
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
  - `cargo test --workspace`: 534 passed, 0 failed, 15 ignored
  - `node scripts/sync-version.mjs --check`: 통과 (`0.6.0`)
  - `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 119 files`)

### 3. 미검증 항목

- 실제 브리프 LLM 생성(`brief_system.txt` · `OpenAiClient::brief`), 엔진 브리프 디스패치(M1 범위): 미검증
- `ReviewQueue` 실제 Obsidian/Notion CLI 동작 및 `rtt --merge-reviews` 실행 몸통(W2 M1 범위): 미검증
- Settings 탭 `Review` 줄·DB 피커 렌더링 및 Live 상태 줄 `n in review`(W3 M1 범위): 미검증

### 4. 빌드 출력 경로

- `C:\Users\user\source\RTT\.worktrees\r1\target`

### 5. 다음 단계

- M0 병합 후 알림을 받으면 `git merge main` 뒤 M1(`rtt-llm` 프롬프트·`brief()` 구현, `rtt-pipeline` 브리프 디스패치, RT-1·RT-2)을 수행한다.

---

## M1 — 브리프 생성 (LLM · 파이프라인 · RT-1/RT-2)

### 1. 변경 내용 (계획서 4.4 · 4.5 · 5.1 R-L1/R-L2 · 5.2 R-E1 · 6장 W1 M1 소유 범위)

- **`rtt-llm` (5.1 R-L1/R-L2, 4.5)**
  - `crates/rtt-llm/prompts/brief_system.txt` 신규: 영어 지시문, `{target}` 언어 출력, `decisions`/`actions`/`questions` JSON 스키마 고정, 언급되지 않은 `owner`/`due` 지어내지 않고 `null` 규칙. 기존 프롬프트 4개(`translate_system.txt`, `reply_system.txt`, `keynotes_system.txt`, `summary_system.txt`) 미수정.
  - `crates/rtt-llm/src/prompts.rs`, `crates/rtt-llm/src/lib.rs`: `BRIEF_SYSTEM_TEMPLATE`, `brief_system_prompt(target)`, `parse_brief` 공개.
  - `crates/rtt-llm/src/parse.rs`: `parse_brief` 구현 — 첫 `{`~마지막 `}` 추출, `decisions`/`actions`/`questions` 스키마·타입 엄격 검증(불일치 시 `LlmError::BadResponse`), 문자열 앞뒤 공백 정리 및 빈 항목 제거(빈 `owner`/`due`는 `None`, 빈 `task`는 제거).
  - `crates/rtt-llm/src/client.rs`: `OpenAiClient::brief` 구현 — `notes_model`·`notes_extra`(`model`/`messages`/`stream`/`stream_options` 제외)·요약과 동일한 타임아웃(`timeouts.summary`) 사용, JSON 모드 지원 공급자(`OpenAi`/`Gemini`/`Groq`/`OpenRouter`)에 `response_format: { "type": "json_object" }` 설정, 깨진 JSON/봉투/빈 응답 시 1회 재시도 후 실패, 키·원문·요약·브리프 본문 로그 미출력(메타데이터만 `debug` 로그).
  - `crates/rtt-llm/src/switch.rs`: `LlmSwitch::brief` 미설정 키 테스트 보강.
  - `crates/rtt-llm/tests/brief_tests.rs` 신규 (**RT-1**): 정상/펜스 JSON 파싱·트림, `owner`/`due` 없음 및 빈 브리프(`is_empty`), 잘못된 타입·깨진 JSON 엄격 거부, 깨진 JSON 1회 재시도 성공 및 2회 실패, 키 없음 무네트워크 반환, 요약 타임아웃·`stream` extra 차단, 오케스트레이터용 `#[ignore]` 라이브 테스트(`ni_r_live_brief_from_synthetic_meeting`, 만들기만).
- **`rtt-pipeline` (4.4, 5.2 R-E1)**
  - `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-pipeline/src/runtime.rs`: `PipelineInput::BriefResult`, `PipelineAction::StartBrief`, `WorkerKind::Notes` 백그라운드 실행 및 닫힌 문장 번역(`record_closed_translation`) 연결.
  - `crates/rtt-pipeline/src/notes.rs`: 요약 `Done`(F8·자동 요약 모두) 시 `notes_review`가 켜져 있으면 원문+번역(`NOTES_MAX_TRANSCRIPT_CHARS` 한도 내)·키노트·요약으로 `StartBrief` 발행 및 `NotesView.review = ReviewState::Drafting`. 빈 브리프는 `ReviewState::Empty`로 종료하고 `NoteEvent::Brief` 미발행. `ClearLive`(Ctrl+L) 후에도 `EndingNote`에서 진행 중/자동 요약 후 브리프를 이전 `NoteId`로 끝까지 전달(`NoteEvent::Brief` → `NoteEvent::Ended`). 같은 노트에 브리프가 동시 2개 돌지 않도록 직렬화(`in_flight_brief.superseded` + `pending_brief`, 이전 결과 폐기 후 최신 요약으로 재실행).
  - `crates/rtt-pipeline/tests/brief_tests.rs` 신규 (**RT-2**): 요약 Done→브리프 1회(정상/빈 브리프/실패), 리뷰 Off 시 미실행, Ctrl+L 뒤 진행 중 브리프 및 자동 요약 브리프의 이전 `NoteId` 전달, 겹친 요약 시 동시 실행 1건 제한 및 구결과 폐기, `NOTES_MAX_TRANSCRIPT_CHARS` 한도 준수 검증.

### 2. 검증 결과

- 실행 명령: `cargo fmt` 후 `.\scripts\check.ps1` (`C:\Users\user\source\RTT\.worktrees\r1`, 코드 커밋 `5553762` 기준)
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
  - `cargo test --workspace`: **547 passed, 0 failed, 16 ignored**
    - 신규 통과(13건): `rtt-llm` 단위 1건(`build_brief_body_sets_json_mode_only_for_supporting_providers`) + `brief_tests` 7건(RT-1), `rtt-pipeline` `brief_tests` 5건(RT-2)
    - 신규 `#[ignore]`(1건): `ni_r_live_brief_from_synthetic_meeting` (실행하지 않음)
  - `node scripts/sync-version.mjs --check`: 통과 (`0.6.0`)
  - `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 119 files`)
- 기존 프롬프트 4개(`translate_system.txt`, `reply_system.txt`, `keynotes_system.txt`, `summary_system.txt`) `git diff` 변경 없음 확인.

### 3. 미검증 항목

- 실제 LLM API 호출 브리프 생성(계획서 9장 `gpt-6-luna` 확인, `ni_r_live_brief_from_synthetic_meeting`): 미검증 (지시서 규칙상 오케스트레이터가 실행)
- `ReviewQueue` 실제 Obsidian/Notion 제안·병합·거절 및 `rtt --merge-reviews` (W2 M1 범위): 미검증
- Settings 탭 `Review` 줄·DB 피커 및 Live 상태 줄 `n in review` UI (W3 M1 범위): 미검증

### 4. 빌드 출력 경로

- `C:\Users\user\source\RTT\.worktrees\r1\target`

### 5. 다음 단계

- M1 병합 및 오케스트레이터 확인 대기. 추가 지시가 올 때까지 대기한다.
