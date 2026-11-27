# RTT 라이브 노트·회의 요약·노트 앱 내보내기 계획서 (notes-plan)

작성 2026-11-27. 작업자 W1·W2·W3(agy, Gemini 4 Neon high). 오케스트레이터는 M0 병합, 검증, 실제 LLM·Obsidian 확인, 병합, 공개를 맡는다. 버전 0.5.0.

## 1. 목표

- 대화가 이어지는 동안 몇 분마다 핵심 항목(키노트)을 쌓아 보여 준다.
- 끝나면 한 장짜리 요약을 만든다.
- 키노트와 요약을 로컬 Markdown 파일에 항상 저장하고, 사용자가 고르면 Obsidian 금고나 Notion 페이지에 바로바로 덧붙인다. 연결은 기존 `@bitefoundry/obsidian`·`@bitefoundry/notion` CLI(둘 다 npm 공개, 2026-11-27 기준 0.4.8)를 부른다. rtt 안에 Notion API나 Obsidian 파일 형식을 새로 만들지 않는다.
- 노트에 쓸 모델을 번역 모델과 따로 고를 수 있다. 기본은 번역 모델과 같다(이 PC는 지금 `gpt-6-luna`).

## 2. 범위

바꾸는 것: 노트 생성(키노트·요약), 새 탭 `Notes`, F8, 설정 탭의 Notes 구역 세 줄, 로컬 노트 파일, Obsidian·Notion 내보내기, `config.json` 새 키, README Notes 단락, 버전 0.5.0.

바꾸지 않는 것: `crates/rtt-llm/prompts/translate_system.txt`·`reply_system.txt`(한 글자도), 번역·답변 동작, `history/`·`usage.json`·세션 폴더 형식, 라이브 캡션 처리, 키 저장, 기존 탭의 화면 배치와 문구(Live 화면 아래 안내 줄 포함), 첫 실행 단계.

## 3. 동작 정의

### 3.1 노트 한 개 = 실시간 구간

- 구간은 앱 시작 또는 화면 지우기(`Ctrl+L`, `F4` = `UiCommand::ClearLive`) 뒤 **첫 확정 문장**에서 시작하고, 다음 화면 지우기나 종료에서 끝난다.
- 시작할 때 불러오는 지난 기록(`UiUpdate::HistoryLoaded`)은 넣지 않는다. 이번 실행에서 확정된 문장만 넣는다.
- 노트 id: 첫 문장의 지역 시각 `YYYYMMDD-HHMMSS`. 제목: `RTT YYYY-MM-DD HH:MM`. 파일 이름용 제목: `RTT YYYY-MM-DD HHMM`(Windows 파일 이름에 `:`를 쓸 수 없다).
- 키노트도 요약도 없는 노트는 파일도 내보내기도 만들지 않는다(`NoteEvent::Started`는 첫 키노트나 첫 요약 바로 앞에 보낸다).

### 3.2 키노트

- 자동 갱신 조건(모두 참): Live notes 켜짐, 번역 모드(`TranslationSwitch`가 켜짐), 키 있음(`llm_available`), 진행 중인 키노트 요청 없음, 지난 갱신 뒤 새 확정 문장 5개 이상, 그리고 (지난 요청 뒤 `notes_interval_s`(기본 120 s) 지남 **또는** 새 문장 40개 이상).
- 요청: 이미 쓴 키노트(최근 40개의 글자만), 새 확정 문장들(화자, 원문), 쓸 언어 = 번역 대상 언어.
- 결과: 새 항목 0~5개. 각 항목의 시각은 이번 묶음의 마지막 문장 시각.
- 실패하면 같은 문장을 다음 주기에 다시 보낸다. 3번 연속 실패하면 알림 한 번(N-C5). 알림 뒤에도 주기마다 계속 시도하고, 성공하면 연속 실패 수를 0으로 되돌린다.
- 시간당 한도(`max_hourly_usd`) 보호는 노트에 적용하지 않는다(부분 번역만 멈추는 지금 동작 유지). 비용은 지금처럼 `CostMeter`에 더한다.

### 3.3 요약

- **F8**: 현재 노트를 요약한다. 모드·Live notes 설정과 관계없이 키만 있으면 동작한다. 요약 중에 누른 F8은 무시한다.
- **화면 지우기 때 자동**: `notes_auto_summary`(기본 켬)이고 끝나는 노트에 문장이 20개 이상이고 그 노트에 요약이 아직 없으면, 끝나는 노트를 요약한다. 새 노트는 바로 시작한다.
- **종료(`q`)**: 자동 요약하지 않는다. 진행 중인 요약은 취소한다.
- 입력: 제목, 그 노트의 키노트 전부, 그 노트의 확정 문장 전부. 문장 글자 합이 `NOTES_MAX_TRANSCRIPT_CHARS`(300,000자)를 넘으면 오래된 문장부터 빼고 `truncated = true`.
- 화면에는 스트리밍으로 보여 준다(답변처럼 100 ms 간격).
- 요약이 이미 있는 노트에서 F8을 다시 누르면 새로 만들어 **덧붙인다**(앞의 요약은 지우지 않는다).

### 3.4 저장과 내보내기

- 로컬: 항상 `%LOCALAPPDATA%\RTT\notes\<id>.md`와 상태 파일 `<id>.json`. 보관 기간 없음(지우지 않는다).
- 내보내기 대상: 꺼짐(기본) / Obsidian 금고 / Notion 상위 페이지. 설정 탭에서 고른다. **노트가 시작될 때의 대상**을 그 노트 끝까지 쓴다(중간에 바꾸면 다음 노트부터).
- 덧붙이기만 한다. 로컬 `.md`에서 첫 줄 제목(`# …`)을 뺀 본문은 원격에 보낸 글을 순서대로 이은 것과 같다.

### 3.5 비용 (참고)

`gpt-6-luna`($0.10 입력 / $0.50 출력, 100만 토큰당), 2026-11-27에 잰 말의 양(영어 원문 시간당 약 1.3만 토큰) 기준으로 키노트는 시간당 약 $0.006, 요약 한 번은 약 $0.002다. 노트를 다 써도 시간당 1센트 안팎이다.

## 4. 계약 (M0이 `main`에 넣는다)

### 4.1 `rtt-core` — 새 파일 `src/notes.rs`, `CONTRACT_VERSION` 6

`lib.rs`에서 `pub use notes::*;`. 아래 이름·필드·derive는 그대로 쓴다. 문서 주석은 영어로.

```rust
/// Upper bound on transcript characters in one summary request (notes-plan 3.3).
pub const NOTES_MAX_TRANSCRIPT_CHARS: usize = 300_000;

/// One notes document (one live segment): local start time `YYYYMMDD-HHMMSS`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct NoteId(pub String);

/// One closed caption sentence used for notes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteLine {
    pub at: Timestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<Speaker>,
    pub text: String,
}

/// One live key point.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Keynote {
    pub at: Timestamp,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeynoteRequest {
    /// Key points already written for this note, oldest first (at most 40).
    pub existing: Vec<String>,
    /// Closed sentences since the previous update, oldest first.
    pub lines: Vec<NoteLine>,
    /// Language the notes are written in (the translation target).
    pub target: Lang,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeynoteOutput {
    /// New key points only, 0..=5 items, without list markers.
    pub items: Vec<String>,
    pub usage: Usage,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryRequest {
    pub title: String,
    pub keynotes: Vec<String>,
    pub lines: Vec<NoteLine>,
    /// True when the oldest lines were dropped to fit NOTES_MAX_TRANSCRIPT_CHARS.
    pub truncated: bool,
    pub target: Lang,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SummaryOutput {
    /// Trimmed Markdown body (level-2 headings at most).
    pub markdown: String,
    pub usage: Usage,
}

/// Synchronous notes generator; runs on a worker thread.
pub trait NoteTaker: Send + Sync {
    fn keynotes(&self, req: &KeynoteRequest, cancel: &CancelToken)
        -> Result<KeynoteOutput, LlmError>;
    /// `on_delta` receives the full accumulated text so far.
    fn summarize(&self, req: &SummaryRequest, on_delta: &mut dyn FnMut(&str), cancel: &CancelToken)
        -> Result<SummaryOutput, LlmError>;
}

/// Always returns Err(LlmError::MissingKey). Default for tests.
pub struct NullNoteTaker;

/// Events from the pipeline to the notes store/exporter, in order per note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum NoteEvent {
    Started { id: NoteId, title: String, started_at: Timestamp },
    Keynotes { id: NoteId, items: Vec<Keynote> },
    Summary { id: NoteId, at: Timestamp, markdown: String },
    Ended { id: NoteId },
}

/// Non-blocking receiver of NoteEvent values. Callable from any thread.
pub trait NoteSink: Send + Sync {
    fn send(&self, event: NoteEvent);
}

/// Drops every event.
pub struct NullNoteSink;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SummaryState {
    Idle,
    Generating { text: String },
    Done { at: Timestamp, markdown: String },
    Failed { message: String },
}

/// Snapshot of the current note for the Notes tab.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesView {
    /// None until the first closed sentence of the segment.
    pub id: Option<NoteId>,
    pub title: String,
    /// Closed sentences in this note so far.
    pub lines: usize,
    pub keynotes: Vec<Keynote>,
    /// A keynote request is in flight.
    pub updating: bool,
    pub summary: SummaryState,   // Default: Idle
}

/// Export status of the current note.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportState {
    /// Export is off; the local file is up to date.
    Local,
    Saved { target: String },
    Pending { target: String, message: String },
}

/// Export destination stored in config.json as notes_export.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "target", rename_all = "kebab-case")]
pub enum NotesExport {
    #[default]
    Off,
    /// vault: the CLI vault id; folder: default "RTT".
    Obsidian { vault: String, vault_name: String, folder: String },
    /// parent: Notion page id.
    Notion { parent: String, parent_title: String },
}

impl NotesExport {
    /// "Off", "Obsidian · {vault_name}", "Notion · {parent_title}".
    pub fn label(&self) -> String;
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Destination {
    pub export: NotesExport,
    pub label: String,
}

/// Lists export destinations. Blocking (runs CLIs): call off the UI thread.
pub trait DestinationLister: Send + Sync {
    /// Returns destinations and short user-facing problems (N-C12).
    fn list(&self) -> (Vec<Destination>, Vec<String>);
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesSettings {
    pub enabled: bool,
    pub auto_summary: bool,
    pub export: NotesExport,
}

/// Hot-swappable NotesSettings shared by settings, pipeline and exporter.
#[derive(Debug, Clone)]
pub struct SharedNotesSettings { /* Arc<RwLock<NotesSettings>> */ }

impl SharedNotesSettings {
    pub fn new(settings: NotesSettings) -> Self;
    pub fn snapshot(&self) -> NotesSettings;
    pub fn set_enabled(&self, on: bool);
    pub fn set_export(&self, export: NotesExport);
}
```

`SummaryState`의 `Default`는 `Idle`(수동 `impl Default`).

### 4.2 `rtt-core` 나머지

- `ModelPurpose::Notes`를 추가한다(문서: notes and summaries).
- `UiUpdate::Notes(NotesView)`, `UiUpdate::NotesExport(ExportState)`, `UiCommand::RequestSummary`를 추가한다.
- `Config` 새 필드와 기본값:

| 키 | 타입 | 기본값 | 뜻 |
|---|---|---|---|
| `notes_enabled` | bool | `true` | Live notes(자동 키노트) |
| `notes_model` | String | `""` | 빈 값 = 번역 모델과 같음 |
| `notes_extra` | map | `{"reasoning_effort":"none"}` | `notes_model`이 빈 값이면 쓰지 않음 |
| `notes_interval_s` | u64 | `120` | 30보다 작으면 30 |
| `notes_auto_summary` | bool | `true` | 화면 지우기 때 자동 요약 |
| `notes_export` | `NotesExport` | `Off` | 내보내기 대상 |

- `impl Config`: `pub fn effective_notes_model(&self) -> (&str, &BTreeMap<String, serde_json::Value>)`(빈 값이면 번역 모델·번역 extra), `pub fn notes_settings(&self) -> NotesSettings`.

### 4.3 `rtt-store`

`load_config`가 새 키를 지금 규칙대로 하나씩 읽는다. 잘못된 값은 기본값 + 알림. `notes_model`은 빈 문자열을 허용한다. `notes_export`는 객체를 `NotesExport`로 읽고, 못 읽으면 `Off` + 알림.

### 4.4 `rtt-session-core` — `SESSION_CONTRACT_VERSION` 5

```rust
// SettingsCommand에 추가
SetNotesEnabled(bool),
ListDestinations,
SetExport(NotesExport),
// Choose { purpose: ModelPurpose::Notes, model: String::new() } = "Same as translation", 시험 호출 없음.

// SettingsTask에 추가
ListingDestinations,
SavingNotes,

// SettingsStatus에 필드 추가
pub notes_enabled: bool,
pub notes_model: String,       // "" = same as translation
pub notes_export: NotesExport,

// SettingsUpdate에 추가
Destinations { items: Vec<Destination>, problems: Vec<String> },
```

`rtt-core`의 새 notes 타입을 `pub use`로 다시 내보낸다.

### 4.5 새 crate `crates/rtt-notes` (M0은 뼈대만)

의존: `rtt-core`와 workspace에 이미 있는 crate(`serde`, `serde_json`, `time`, `log`, `thiserror`)만. 새 외부 crate 금지.

```rust
pub struct NotesService { /* worker thread, queue */ }

impl NotesService {
    /// Starts the background worker. Never blocks on CLIs.
    pub fn start(data_dir: PathBuf, settings: SharedNotesSettings,
                 ui: Arc<dyn UiSink>, utc_offset: UtcOffset) -> Arc<NotesService>;
    /// Flushes local writes, then pending exports for at most `wait`.
    pub fn shutdown(&self, wait: Duration);
}

impl NoteSink for NotesService { ... }
impl DestinationLister for NotesService { ... }
```

M0 뼈대: `send`는 버리고, `list`는 `(vec![], vec![])`, `shutdown`은 아무것도 하지 않는다.

### 4.6 배선 (M0, W1)

- `impl NoteTaker for OpenAiClient`(M0: `Err(LlmError::BadResponse("notes not implemented".into()))`), `impl NoteTaker for LlmSwitch`(현재 클라이언트에 넘김, 없으면 `MissingKey`).
- `PipelineDeps`에 `note_taker: Arc<dyn NoteTaker>`, `note_sink: Arc<dyn NoteSink>`, `notes: SharedNotesSettings`. `PipelineDeps::new` 기본값은 `NullNoteTaker`, `NullNoteSink`, `enabled: false`(기존 테스트가 그대로 돈다).
- 조립: `config.notes_settings()`로 `SharedNotesSettings`를 만들고, `NotesService::start`에 파이프라인과 같은 `UiSink`를 준다. `note_taker`는 번역과 같은 `LlmSwitch`. `SettingsController`에 같은 `SharedNotesSettings`와 `NotesService`(`DestinationLister`)를 준다(빌더 이름은 M0이 정하고 보고서 맨 위에 적는다). 종료할 때 파이프라인을 멈춘 뒤 `NotesService::shutdown(5 s)`.
- 엔진은 M0에서 새 필드를 받기만 하고 `RequestSummary`는 무시한다. TUI·세션 쪽 `match`는 컴파일되게만 고친다(새 변형은 무시).
- M1에서는 배선을 바꾸지 않는다. 바꿔야 하면 `question` 보고.

### 4.7 고정 문구

문구는 표 그대로 쓴다. 테스트는 자기 문구만 글자로 적고, 남의 문구는 그 상수나 함수를 불러 비교한다.

| id | 주인 | 문구 |
|---|---|---|
| N-C1 | W3 | `Key points appear here a few minutes into a conversation.` (Notes 탭, 노트 없음, Live notes 켜짐) |
| N-C2 | W3 | `Live notes are off. Press F8 for a summary.` (노트 없음, 꺼짐) |
| N-C3 | W1 | `No captions to summarize yet.` (`SummaryState::Failed`) |
| N-C4 | W1 | `Summary saved: {title}` (끝난 노트의 자동 요약이 끝났을 때 `UiUpdate::Notice`) |
| N-C5 | W1 | `Could not update notes: {err}` (키노트 3번 연속 실패 때 알림) |
| N-C6 | W2 | `Could not export notes to {target}: {err}` (노트마다 첫 내보내기 실패 때 알림) |
| N-C7 | W3 | `Saved locally` / `Saved to {target}` / `Export pending` (Notes 탭 머리줄) |
| N-C8 | W3 | `Writing summary…` / `Updating…` |
| N-C9 | W3 | `F8 Summary · ↑↓ Scroll · Tab Next tab` (Notes 탭 아래 안내) |
| N-C10 | W3 | 탭 `Notes`, 설정 구역 `Notes`, 줄 `Live notes` · `Notes model` · `Export to`, 값 `On` · `Off` · `Same as translation` |
| N-C11 | W1(rtt-core) | `NotesExport::label()`: `Off`, `Obsidian · {vault_name}`, `Notion · {parent_title}` |
| N-C12 | W2 | `Obsidian CLI not found`, `Notion CLI not found`, `Could not list Obsidian vaults: {err}`, `Could not list Notion pages: {err}` |
| N-C13 | W2 | 내보내는 Markdown 제목: `## Key points`, `## Summary · {HH:MM}`, 로컬 파일 첫 줄 `# {title}` |

키가 없을 때 F8의 실패 문구는 기존 `MISSING_KEY_REPLY_MESSAGE`를 그대로 쓴다. `{err}`는 120자 이내로 자르고 키·노트 본문을 넣지 않는다.

## 5. 영역별 규칙

### 5.1 LLM (W1, `rtt-llm`)

- **N-L1** 새 프롬프트 파일 `prompts/keynotes_system.txt`, `prompts/summary_system.txt`(영어). 기존 두 파일은 바꾸지 않는다.
- **N-L2** 키노트 프롬프트 요구: 이미 쓴 항목과 겹치지 않는 **새** 핵심만, 한 줄에 하나 `- `로 시작, 최대 5개, 항목당 대략 100자 이내, {target}으로 쓰기, 이름·숫자·단위는 들은 그대로, 대화에 없는 사실 추가 금지, 새로 쓸 것이 없으면 정확히 `NONE`. 원문은 자동 자막이라 잘못 들은 말이 있을 수 있다는 점, `Me:` 줄은 사용자 본인이라는 점을 알린다.
- **N-L3** 요약 프롬프트 요구: {target}으로 쓴 한 장짜리 Markdown. 순서: Overview(2~3문장), Key points, Numbers and facts, Decisions, Open questions, Action items(말한 사람이 있으면 담당자). 제목은 `##`로, 제목 글도 {target}으로. 내용 없는 구역은 뺀다. 400단어 이내. 앞뒤 인사말 없음. 회의가 아닌 방송·잡담일 수도 있다. `truncated`이면 앞부분은 키노트로만 정리했다고 한 줄 적는다.
- **N-L4** 요청: 기존 chat completions 경로, `effective_notes_model()`의 모델과 extra. 화자 귀속이 켜진 줄은 `Them: `/`Me: `를 붙인다(답변과 같은 규칙). 키노트는 스트리밍 없이, 요약은 스트리밍. 제한 시간은 W1이 정해 보고서에 적는다(권장: 키노트 45 s, 요약 180 s).
- **N-L5** 파싱: 키노트는 `- `, `* `, `• `로 시작하는 줄만 항목으로 받고 표시를 뗀다. `NONE`이면 빈 목록. 6개째부터 버린다. 항목은 200자에서 자른다. 요약은 앞뒤 공백을 자르고, `#` 하나짜리 제목은 `##`로 낮춘다. 비어 있으면 `BadResponse`.
- **N-L6** `Usage.model`은 실제로 부른 노트 모델. 로그에 대화 원문·키를 쓰지 않는다.

### 5.2 엔진 (W1, `rtt-pipeline`)

- **N-E1** 노트 상태는 엔진 안의 별도 구조(`notes.rs` 권장)로 둔다. 문장 보관 한도(`max_retained_sentences`)와 관계없이 노트 문장을 따로 쌓는다(3.3의 글자 한도까지).
- **N-E2** 문장이 확정되는 지점(지금 history에 쓰는 곳)에서 `NoteLine`을 더한다. `reply_floor`보다 작은 id와 `HistoryLoaded`는 넣지 않는다.
- **N-E3** 키노트·요약 호출은 새 `WorkerKind::Notes` 줄에서 돈다. 번역·답변을 막지 않는다. 결과는 job id와 노트 id로 맞추고, 늦게 온 결과는 해당 노트에 붙인다(이미 끝난 노트면 `NoteEvent`만 보내고 화면은 바꾸지 않는다).
- **N-E4** `UiUpdate::Notes`는 키노트·요약·`updating`이 바뀔 때, 그리고 `lines`가 바뀌었을 때 최대 1초에 한 번. 요약 스트리밍은 100 ms 간격.
- **N-E5** `ClearLive`: 끝나는 노트에 3.3의 자동 요약 조건이면 요약을 보내고, 그 결과(성공·실패)가 온 뒤 `Ended`. 아니면 바로 `Ended`(Started를 보낸 노트만). 화면에는 새 빈 `NotesView`를 바로 보낸다. 자동 요약이 성공하면 N-C4 알림.
- **N-E6** 종료: 진행 중인 노트 호출을 취소하고, Started를 보낸 노트에 `Ended`.
- **N-E7** `NoteEvent` 순서: 노트마다 `Started` → (`Keynotes` | `Summary`)* → `Ended`. 같은 노트에 `Started`는 한 번.

### 5.3 저장·내보내기 (W2, `rtt-notes`)

- **N-X1** 모든 일은 `NotesService`의 작업 스레드 하나에서 순서대로 한다. `send`는 큐에 넣기만 한다.
- **N-X2** 로컬: `<data_dir>\notes\<id>.json`(제목, 시작 시각, 블록 목록, 내보내기 상태)과 `<id>.md`. 바뀔 때마다 임시 파일에 쓴 뒤 바꿔 넣는다. 블록은 순서대로 `Keynotes(Vec<Keynote>)` 또는 `Summary { at, markdown }`. 이어지는 키노트는 같은 블록에 붙는다.
- **N-X3** 본문 모양(로컬과 원격이 같다): 새 키노트 블록이 시작될 때 `## Key points` 한 줄, 항목은 `- HH:MM {text}`(지역 시각). 요약은 `## Summary · HH:MM` 다음 줄부터 요약 Markdown(그 안의 `##`는 `###`로 낮춘다). 블록 사이는 빈 줄 하나. 로컬 `.md`만 맨 위에 `# {title}`.
- **N-X4** 내보내기 상태: 대상(노트 시작 때의 `NotesExport`), 원격 핸들, 보낸 블록·항목 수. 이벤트마다 아직 안 보낸 것만 순서대로 보낸다. 실패하면 남겨 두고 다음 이벤트 때, 그리고 다음 앱 시작 때 한 번(최근 7일 안에 바뀐 노트만) 다시 보낸다. 노트마다 첫 실패에 N-C6 알림 한 번. 현재 노트의 상태는 `UiUpdate::NotesExport`로 보낸다.
- **N-X5** CLI 찾기: PATH의 각 폴더에서 먼저 `<dir>\node_modules\@bitefoundry\<pkg>\bin\<exe>`(npm 전역 설치 모양), 다음 `<dir>\<exe>`. Obsidian은 `bitefoundry-obsidian.exe`/`obsidian`, Notion은 `notion.exe`/`notion`. 찾으면 `--version`을 불러 출력이 `bitefoundry-obsidian `, `notion `으로 시작하는지 확인한다(Notion 데스크톱 앱과 헷갈리지 않게). `.cmd`·`.ps1`·`cmd.exe`로는 절대 부르지 않는다.
- **N-X6** 프로세스: `CREATE_NO_WINDOW`(창이 뜨면 안 된다), 표준 입력 없음, 표준 출력·오류는 파이프로 받아 TUI 화면에 섞이지 않게, 한 번에 30 s(`--version`은 5 s) 넘으면 종료. 성공 = 종료 코드 0이고 JSON에 `"ok": false`가 없음. 실패 메시지는 `error.message`(없으면 종료 코드). 로그에는 명령 이름·종료 코드·`error.code`만 쓴다(노트 본문 금지).
- **N-X7** Obsidian: 시작 `notes create "<파일용 제목>" --folder "<folder>" --vault "<vault>" --tags rtt --content "<첫 블록>" --json`. 핸들은 응답의 `rel_path`, 없으면 `<folder>/<파일용 제목>.md`. 같은 이름이 있다는 오류면 제목 끝에 ` (2)`, ` (3)`…을 붙여 다시. 덧붙이기 `notes append "<rel_path>" "<글>" --vault "<vault>" --json`. 글이 8,000자를 넘으면 줄 경계에서 나눠 여러 번.
- **N-X8** Notion: 시작 `pages create --parent "<parent>" --title "<제목>" --file "<임시.md>" --json`. 핸들은 응답의 `id`, 없으면 `page.id`, 그것도 없으면 제목(종료 코드 0이면 다시 만들지 않는다. 중복 페이지 방지). 덧붙이기 `pages append "<핸들>" --file "<임시.md>" --json`. 임시 파일은 OS 임시 폴더에 만들고 호출 뒤 지운다.
- **N-X9** 목록(`DestinationLister::list`): Obsidian `vaults list --json`에서 `exists`가 true인 금고 → `Obsidian { vault: id, vault_name: name, folder: "RTT" }`. Notion `pages list --json --limit 100`의 `pages`에서 `archived`가 false인 것 → `Notion { parent: id, parent_title: title }`. 응답 순서 그대로. 문제는 N-C12 문구로.
- **N-X10** 사용자의 실제 금고·Notion에 쓰는 테스트를 만들지 않는다. 테스트는 가짜 실행기(`CliRunner` 같은 trait로 주입)를 쓴다.

### 5.4 설정 (W3, `rtt-session/src/settings.rs`)

- **N-S1** `Choose { purpose: Notes, model }`: 빈 문자열이면 시험 호출 없이 "번역과 같음"으로 기록. 아니면 지금 번역·답변 모델과 같은 시험 호출 사다리. `Apply`가 `notes_model`·`notes_extra`를 쓰고 새 클라이언트로 바꾼다. 빈 문자열을 고르면 `notes_model: ""`만 쓴다.
- **N-S2** `SetNotesEnabled`, `SetExport`: 시험 호출 없이 `config.json`의 그 키만 고치고(`update_config_keys`), `SharedNotesSettings`를 바꾸고, `Status`를 보낸다. 실패하면 `Failed { task: SavingNotes, … }`이고 메모리 값은 그대로.
- **N-S3** `ListDestinations`: 뒤쪽 스레드에서 `DestinationLister::list` → `Destinations`. 진행 중엔 `Busy(ListingDestinations)`.
- **N-S4** 가격 저장 규칙(price-plan P-6)은 노트 모델에도 같게 적용한다.

### 5.5 화면 (W3, `rtt-tui`)

- **N-U1** 탭 순서: `Live · Sessions · (Playback) · Notes · Settings`.
- **N-U2** Notes 탭: 머리줄 = 제목 · `{n} lines`, 오른쪽에 N-C7(내보내기 상태)과 `Updating…`. 그 아래 키노트 `HH:MM  글`(시각은 흐린 색, 글은 줄바꿈). 요약이 있으면 `Summary · HH:MM` 구분 줄 뒤에 요약을 그린다(`#` 제목은 굵게, `#` 기호는 숨김, 목록은 그대로). 요약 중이면 N-C8과 스트리밍 글. 실패면 메시지를 오류 색으로. 노트가 없으면 N-C1 또는 N-C2.
- **N-U3** 스크롤: ↑↓ PgUp PgDn Home End. 맨 아래에 있으면 새 내용을 따라가고, 위로 올렸으면 그 자리 유지.
- **N-U4** F8: Live·Sessions·Playback·Notes 탭에서 `UiCommand::RequestSummary`를 보내고 Notes 탭으로 옮긴다. Settings 탭, 첫 실행, 이름 바꾸기 입력, 파일 탐색기 안에서는 무시. Live 탭 아래 안내 줄은 바꾸지 않는다.
- **N-U5** 설정 탭에 `Notes` 구역(Language 아래): `Live notes`(Enter로 On/Off), `Notes model`(Enter로 기존 모델 고르기 목록, 맨 위에 `Same as translation`, 가격 표시 유지), `Export to`(Enter로 목록 받기 → `Off` + 목적지, 문제는 흐린 글씨로 아래에, 고를 수 없음).
- **N-U6** 80×24와 52×16에서 안내 줄과 설정 줄이 잘리지 않는다. 52×16에서 설정 줄이 다 안 들어가면 선택한 줄이 보이게 스크롤한다.
- **N-U7** 화면 글자 캡처(창 없이 `TestBackend`): Notes 탭(없음·켜짐, 없음·꺼짐, 키노트 여러 개, 요약 중, 요약 완료+`Saved to Obsidian · Vault`, `Export pending`)과 Notes 구역이 보이는 설정 탭, 각각 80×24와 52×16 → `reports/W3-notes-captures.md`. 캡처에는 지어낸 예시 글만 쓴다.

## 6. 소유

| 작업자 | M0 | M1 / M2 |
|---|---|---|
| W1 | `crates/rtt-core`, `crates/rtt-session-core`, `crates/rtt-store`, `crates/rtt-llm`(기존 프롬프트 두 파일 제외), `crates/rtt-pipeline`, `crates/rtt-runtime`, `crates/rtt-notes` 뼈대, 루트 `Cargo.toml`·`Cargo.lock`, 4.6의 기계적 수정(`rtt-tui`, `rtt-session`, runner 배선) | M1: `crates/rtt-llm`, `crates/rtt-pipeline` |
| W2 | — | M1: `crates/rtt-notes/**`. M2: `README.md`(Notes 단락), 버전 0.5.0(`Cargo.toml`, `package.json`, `node scripts/sync-version.mjs`) |
| W3 | — | M1: `crates/rtt-tui/**`(배선 제외), `crates/rtt-session/src/settings.rs`와 그 테스트, `crates/rtt-uicommon/**` |

모두 `reports/WN-notes*.md`를 만들 수 있다. 남의 경로나 4장 계약을 바꿔야 하면 `question` 보고(C-CCR). 새 외부 의존성 없음.

## 7. 단계

1. **M0** (W1 혼자): 4장 전부와 4.6 배선. 동작은 지금 그대로. 오케스트레이터가 `check.ps1`로 확인하고 `main`에 병합한다.
2. **M1** (W1·W2·W3 병렬): 각자 `git merge main`으로 M0을 받고 5장. 서로의 결과가 필요하면 4장 계약과 가짜 구현으로 테스트한다. 오케스트레이터가 하나씩 병합하고 병합마다 `check.ps1`.
3. **M2** (W2): README Notes 단락(무엇을 하는지, 로컬 파일 위치, Obsidian·Notion 연결에 필요한 설치 `npm i -g @bitefoundry/obsidian` / `npm i -g @bitefoundry/notion`과 로그인, Notion을 고르면 노트가 Notion 서버에 저장된다는 점, `config.json` 키 표), 버전 0.5.0.
4. 오케스트레이터 확인(9장) → 사용자 확인 → 공개.

## 8. 테스트 (네트워크·실제 CLI 없이)

- **NT-1** (W1, M0) 계약: `Config` 기본값, `effective_notes_model`, `NotesExport` 직렬화(`{"target":"obsidian",…}`)와 `label()`, `SharedNotesSettings`, `load_config`의 새 키(잘못된 값 → 기본값 + 알림), 버전 상수.
- **NT-2** (W1) 파싱: N-L5의 모든 경우(`NONE`, 6개 이상, 다른 표시, 빈 요약, `#` 낮추기).
- **NT-3** (W1) 엔진: 가짜 `NoteTaker`·`NoteSink`·시계로 3.2 조건(5문장 미만이면 안 보냄, 120 s, 40문장, 번역 모드 아님, 키 없음, 꺼짐), 3번 연속 실패 알림, F8(문장 없음 → N-C3, 키 없음, 요약 중 무시), 화면 지우기 자동 요약(20문장 경계, 이미 요약 있음), `NoteEvent` 순서(N-E7), 늦게 온 결과, 종료 취소, 비용이 `CostMeter`에 더해짐.
- **NT-4** (W1) 요청 본문: 노트 모델·extra, `Them:`/`Me:`, 300,000자 자르기와 `truncated`.
- **NT-5** (W2) 로컬 파일: 이벤트 순서대로 `.md`/`.json`, N-X3 모양, 키노트 → 요약 → 키노트일 때 `## Key points`가 다시 나옴, 원격에 보낸 글을 이으면 로컬 본문과 같음.
- **NT-6** (W2) 가짜 실행기로 Obsidian·Notion 명령 인자(N-X7·N-X8), 핸들 고르기, 8,000자 나누기, 이름 충돌, 실패 뒤 다시 보내기(보낸 수 유지, 중복 없음), 시작 때 다시 보내기, N-C6 한 번, `ExportState`.
- **NT-7** (W2) CLI 찾기(가짜 PATH 폴더 구조, `--version` 확인 실패), 목록 파싱(`exists` false·`archived` 제외, 문제 문구). 실제 프로세스 실행기는 시스템 exe(예: `where.exe`)로 성공·시간 초과 각각 한 번, 창 없이.
- **NT-8** (W3) 설정: N-S1~N-S4, 저장 파일에 키 값이 없음.
- **NT-9** (W3) 화면: 탭 순서, F8 동작과 무시되는 곳, 스크롤 따라가기, N-U7 캡처 상태들을 `TestBackend`로 그려 문구 확인.
- **NT-10** 전체 `scripts/check.ps1` 통과(한글 검사 포함), `git diff main -- crates/rtt-llm/prompts/translate_system.txt crates/rtt-llm/prompts/reply_system.txt` 비어 있음.

실제 확인용 `#[ignore]` 테스트(만들기만 하고 작업자는 돌리지 않는다. 오케스트레이터가 돌린다):

- **NI-1** (W1) `crates/rtt-llm/tests/fixtures/notes-meeting-en.txt`(W1이 지어낸 영어 회의 약 80줄, 숫자·결정·할 일 포함, 실제 자막 금지)를 3묶음으로 키노트 → 요약. 공급자·모델·키는 환경 변수 `RTT_LIVE_PROVIDER`(공급자 코드), `RTT_LIVE_MODEL`, `RTT_LIVE_KEY_VAR`(키가 든 환경 변수의 **이름**)로 받는다. 결과 글과 토큰 수를 출력하고 키는 출력하지 않는다.
- **NI-2** (W2) 실제 `bitefoundry-obsidian`로 임시 폴더 금고(`--vault <경로>`)에 만들기·덧붙이기 → 파일을 읽어 로컬 본문과 비교. 시작·끝에 `vaults list --json`을 비교해 등록 목록이 바뀌었으면 실패로 알린다.

## 9. 수용 기준과 확인

- NT-1~NT-10 통과. 테스트 수는 461 + 새 테스트, 실패 0.
- 보고 첫 줄 `[WN] NOTES-<M0|M1|M2> <한 줄 결과> commit=<해시>`.
- 오케스트레이터: NI-1(이 PC에서 동작하는 키로 `gpt-6-luna`), NI-2(금고 등록 목록 전후 확인), release 빌드, `check-imports`, `npm-smoke`, 캡처 검토.
- 사용자(U-1): 실제 방송이나 통화에서 10분 이상 써 보고 키노트·F8 요약·로컬 파일을 확인한다. 내보내기를 쓰려면 설정 탭에서 금고나 Notion 페이지를 직접 고른다(Notion에 쓰는 첫 확인은 사용자가 고른 페이지에서만).
- npm 공개 전에 파일 목록을 확인받는다.

## 10. 결정 (기본값, 사용자 확인 대상)

- **D-1** 키노트 주기: 2분마다(새 문장 5개 이상), 말이 빠르면 40문장마다.
- **D-2** 요약: F8, 그리고 화면 지우기 때 자동(20문장 이상). 종료할 때는 자동 요약하지 않는다.
- **D-3** 노트 언어: 번역 대상 언어(지금 한국어).
- **D-4** 노트 모델: 기본은 번역 모델과 같음(지금 `gpt-6-luna`). 설정에서 노트만 따로 바꿀 수 있다.
- **D-5** 내보내기: 기본 꺼짐. 로컬 Markdown은 항상 저장.
- **D-6** 자동 키노트는 번역 모드에서만. 받아쓰기 모드에서는 F8 요약만.
- **D-7** 화면: 새 `Notes` 탭. Live 화면에 패널을 넣지 않는다(80칸에 자리가 없다).

## 11. 다음 후보

- 지난 노트 목록과 다시 요약하기, 녹음 세션(Sessions 탭) 요약.
- 종료할 때 자동 요약(요약이 끝날 때까지 기다리거나 건너뛰는 화면 필요).
- Notion 데이터베이스 행으로 저장, Obsidian 일일 노트에 덧붙이기.
