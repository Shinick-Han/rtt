# RTT Rust 앱 구현 계획서

> 창 버전(`rtt-ui`, `rtt-app`)은 2026-11-26에 제거됨. 5~7장 계약은 현재 코드 기준으로 계속 유효하고, 창 UI 절은 기록으로만 남긴다.

- 작성일: 2026-11-24
- 상태: 초안 (사용자 승인 전, 구현 미착수)
- 프로젝트 폴더: `C:\Users\user\source\RTT`
- 이 문서 위치: `C:\Users\user\source\docs\rtt\rtt-rust-implementation-plan.md`

## 1. 목표와 범위

### 1.1 한 줄 목표

Windows 라이브 캡션이 만든 영어 자막을 읽어 한국어로 번역해 보여 주고, 마지막 문장에 대한 답변 후보(영어 + 한국어)를 추천하는 **단일 Rust 실행 파일** `rtt.exe`를 만든다. 지금의 LiveCaptions Translator(.NET)와 `rtt_helper.py`(Python) 두 프로그램을 대체한다.

### 1.2 왜 만드는가 (실측 근거)

| 구성 | 메모리(working set) | 비고 |
|---|---|---|
| 현재: 라이브 캡션 + LiveCaptions Translator + rtt_helper.py | 약 400 + 167 + 46 = 약 620MB | 2026-11-24 실측 |
| 목표: 라이브 캡션 + rtt.exe | 약 400 + 60 이하 | rtt.exe 수치는 목표치, 미검증 |

음성 인식은 라이브 캡션을 그대로 쓴다. 같은 날 측정에서 라이브 캡션(400MB, CPU)이 0.6B급 GPU 모델과 같은 정확도였고, 더 가벼운 모델은 전부 더 많이 틀렸다.

### 1.3 범위 안

1. 라이브 캡션 실행·숨김·자막 읽기·문장 분리
2. 문장 단위 한국어 번역 (OpenAI API)
3. 원문 + 번역 기록 패널 (스크롤, 자동 따라가기)
4. 마지막 문장에 대한 답변 추천 3쌍 (버튼, 전역 단축키)
5. 실시간 비용 표시 (세션 / 오늘 / 시간당)
6. 기록·비용의 로컬 저장

### 1.4 범위 밖 (이번에 만들지 않는다)

- 설정 화면 (설정은 `config.json` 직접 편집)
- 방송 위에 띄우는 자막 오버레이 창
- OpenAI 외의 번역 엔진
- 로컬/GPU 음성 인식 내장 (단, `CaptionSource` 계약을 지키면 나중에 교체 가능하게 둔다)
- 화자 구분, 한국어 음성 인식, 자동 업데이트, 설치 프로그램

## 2. 작업 전 사용자 결정이 필요한 것

| # | 결정 | 기본안 | 영향 |
|---|---|---|---|
| D1 | `RTT` 폴더를 git 저장소로 만들 것인가 | 만든다 (`git init`) | 작업자별 브랜치·worktree 분리의 전제. 지금은 git 저장소가 아니다 |
| D2 | 작업자 5명 구성(W0~W4)으로 갈 것인가 | 그대로 | 4장 참조. 인원이 적으면 W4를 W0에 합친다 |
| D3 | WorkBite Task를 작업자별로 만들 것인가 | 만든다 | 빌드 출력 폴더 규칙(C-ENV-2)이 검증된 Task ID를 요구한다 |
| D4 | UI 툴킷 | Slint (software renderer) | M0의 메모리 게이트(G-UI)에서 검증. 실패 시 사용자에게 보고 후 결정 |
| D5 | 기록 저장 여부와 보관 기간 | 저장함, 30일 | 다른 사람의 발화 전사가 로컬 파일로 남는다 |

## 3. 아키텍처

### 3.1 프로세스와 스레드

단일 프로세스, 콘솔 없는 GUI 실행 파일. async 런타임은 쓰지 않는다(표준 스레드 + 채널, blocking HTTP).

```
[LiveCaptions.exe]  (Windows, 음성 인식)
      │ UI Automation (CaptionsTextBlock)
      ▼
captions 스레드 ──CaptionEvent──▶ pipeline 스레드 ──UiUpdate──▶ UI 스레드(메인)
 (rtt-captions)                    (rtt-pipeline)   ◀─UiCommand── (rtt-ui, 단축키 스레드 포함)
                                     │      ▲
                          TranslateRequest  │ 결과
                                     ▼      │
                              llm 작업 스레드 (rtt-llm) ──HTTPS──▶ api.openai.com
                                     │
                               rtt-store (기록·비용·설정 파일)
```

### 3.2 저장소 구조

```
RTT/
  Cargo.toml                 # workspace, [workspace.dependencies]      (W0 소유)
  crates/
    rtt-core/                # 계약: 공용 타입·trait·순수 로직          (W0 소유, M0 이후 동결)
    rtt-testkit/             # 가짜 구현(재생 소스, 가짜 LLM, 기록용 UI) (W0 소유)
    rtt-captions/            # 라이브 캡션 제어·읽기·문장 분리           (W1 소유)
    rtt-llm/                 # OpenAI 클라이언트, 프롬프트, 응답 파싱    (W2 소유)
    rtt-ui/                  # 창, 패널, 전역 단축키                    (W3 소유)
    rtt-store/               # 설정·기록·비용 파일                      (W4 소유)
    rtt-pipeline/            # 상태 기계, 번역 스케줄링, 답변 흐름       (W4 소유)
    rtt-app/                 # 실행 파일 조립, 단일 실행, 로깅          (W0 소유)
  fixtures/captions/         # 자막 스냅샷 기록(.jsonl)과 기대 출력      (W1 작성, W0 승인)
  scripts/                   # check.ps1, measure.ps1                   (W0 소유)
  rtt_helper.py, config.json, usage.json   # 기존 Python 버전. 전환(M3) 전까지 수정·삭제 금지
```

### 3.3 데이터 폴더

런타임 파일은 저장소가 아니라 `%LOCALAPPDATA%\RTT\` 아래에 둔다.

| 파일 | 내용 |
|---|---|
| `config.json` | 설정. 없으면 기본값으로 동작하고 파일을 만들지 않는다 |
| `usage.json` | 날짜별 비용. 형식은 현재와 동일: `{"2026-11-24": 0.018883}` |
| `history\YYYY-MM-DD.jsonl` | 닫힌 문장의 원문·번역 기록, 한 줄에 하나 |
| `rtt.log` | 동작 로그. 5MB에서 1회 회전 |

### 3.4 기존 구현에서 재사용하는 것 (조사 결과)

| 대상 | 라이선스 | 재사용 방식 |
|---|---|---|
| SakiRinn/LiveCaptions-Translator `LiveCaptionsHandler.cs`, `Translator.cs`, `TextUtil.cs`, `RegexPatterns.cs` | Apache-2.0 | 자막 읽기 절차, 전처리 정규식, 문장 끝 판정을 Rust로 옮긴다. 옮긴 파일 머리에 출처를 적는다 |
| corbamico/get-livecaptions-rs `src/main.rs` | MIT OR Apache-2.0 | `windows` crate로 `CaptionsTextBlock`을 읽는 호출 순서를 참고한다 |
| 현재 `rtt_helper.py` | 자체 | 답변 프롬프트, 응답 정리 규칙, 비용 계산식, 화면 문구를 그대로 옮긴다 |
| 현재 번역기 `setting.json`의 `Prompt` | 자체 | 번역 프롬프트를 그대로 옮긴다 |

번역까지 하는 Rust 도구는 검색에서 찾지 못했다(2026-11-24). 그래서 조립은 새로 한다.

## 4. 작업자 구성과 소유 범위

| 작업자 | 소유 crate / 경로 | 한 줄 책임 | 선행 조건 |
|---|---|---|---|
| **W0 리드·통합** | 루트 `Cargo.toml`, `rtt-core`, `rtt-testkit`, `rtt-app`, `scripts/` | 계약 확정, 뼈대, 게이트 검증, 통합, 인수 | D1 |
| **W1 자막** | `rtt-captions`, `fixtures/captions/` | 라이브 캡션 → `CaptionEvent` | M0 완료 |
| **W2 LLM** | `rtt-llm` | 번역·답변 API 호출과 파싱 | M0 완료 |
| **W3 UI** | `rtt-ui` | 창·패널·단축키 | M0 완료, G-UI 통과 |
| **W4 파이프라인·저장** | `rtt-pipeline`, `rtt-store` | 상태 기계, 스케줄링, 파일 | M0 완료 |

W1~W4는 서로의 crate에 의존하지 않는다. 전부 `rtt-core`와 `rtt-testkit`에만 의존한다. 서로를 연결하는 것은 W0의 `rtt-app`뿐이다.

## 5. 공통 계약 (모든 작업자가 지킨다)

### C-OWN 소유권

1. 자기 소유 경로 밖의 파일을 수정하지 않는다. 필요하면 C-CCR 절차로 요청한다.
2. `rtt-core`, 루트 `Cargo.toml`, `Cargo.lock`은 W0만 수정한다.
3. 의존성은 루트 `[workspace.dependencies]`에 있는 것만 `dep.workspace = true`로 쓴다. 새 의존성은 C-CCR로 요청한다.
4. 기존 Python 파일 3개(`rtt_helper.py`, `config.json`, `usage.json`)와 LiveCaptions Translator 설치 폴더는 읽기만 한다.

### C-CCR 계약 변경 요청

1. 계약(`rtt-core`, 이 문서 5~7장)을 바꿔야 하면 작업을 멈추지 말고, 요청 내용을 W0에게 보낸다: 무엇을, 왜, 영향받는 crate.
2. W0가 승인하면 W0가 `rtt-core`를 고치고 `CONTRACT_VERSION`을 올린 뒤 전원에게 알린다.
3. 승인 전에는 자기 crate 안의 임시 어댑터로 우회하고, 보고서에 그 사실을 적는다.

### C-RT 실행 모델

1. async 런타임(tokio 등)을 넣지 않는다. 스레드와 blocking 호출을 쓴다.
2. 오래 도는 루프는 `StopToken`을 받아, 중지 요청 후 500ms 안에 끝난다.
3. 런타임 경로에서 `unwrap`, `expect`, `panic!`을 쓰지 않는다(테스트 코드는 예외). 오류는 `Result`로 올리거나 상태 이벤트로 알린다.
4. 다른 스레드로 보내는 콜백(`CaptionSink`, `UiSink` 등)은 호출한 쪽을 막지 않는다. 받은 쪽이 큐에 넣고 바로 돌아온다.
5. 전역 가변 상태를 만들지 않는다. 필요한 것은 생성자 인자로 받는다.
6. `unsafe`는 `rtt-captions`, `rtt-ui`의 Win32 연동부, `rtt-app`의 단일 실행 처리에서만 허용한다. 블록마다 `// SAFETY:` 주석을 단다.

### C-SEC 비밀과 개인정보

1. OpenAI key는 프로세스 환경변수 `OPENAI_API_KEY`에서 읽고, 없으면 `HKCU\Environment`의 같은 이름에서 읽는다. 그 외 경로에서 읽지 않는다.
2. key를 파일·로그·오류 문자열·화면에 쓰지 않는다. 오류 메시지를 만들 때 요청 헤더를 포함하지 않는다.
3. 네트워크 연결은 설정의 `api_base` 호스트 하나뿐이다. 통계 수집, 업데이트 확인을 넣지 않는다.
4. 자막·번역 텍스트는 데이터 폴더의 기록 파일과 OpenAI 요청에만 들어간다. `rtt.log`의 info 수준 이하에는 자막 텍스트를 쓰지 않는다(길이·id만 쓴다).
5. 사용자의 실제 Discord 대화를 fixture나 테스트 데이터로 커밋하지 않는다. fixture는 공개 영상(강연 등) 소리로 만든다.

### C-QA 품질 게이트

1. 제출 전 `scripts\check.ps1`이 통과해야 한다: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
2. 자동 테스트는 네트워크, 라이브 캡션, 화면 없이 돈다. 그것들이 필요한 테스트는 `#[ignore]`로 두고 실행 방법을 README에 적는다.
3. 자동 테스트에서 실제 OpenAI를 호출하지 않는다. 실호출 확인은 환경변수 `RTT_LIVE_TEST=1`일 때만 도는 테스트로 두고, 1회 실행 비용이 $0.01을 넘지 않게 한다.
4. 공개 함수와 타입에는 한 줄 이상 문서 주석을 단다. 코드 주석과 식별자는 영어로 쓴다.

### C-ENV 작업 환경

1. 작업 시작 전 `RTT` 폴더에 `ARCHIVED.json`이 있는지 확인한다. 있으면 그 안의 `restore_command`로 복원한 뒤 시작한다.
2. 빌드 출력 폴더는 사용자의 StorageGuardian 규칙을 따른다. 검증된 WorkBite Task ID가 있으면 `python C:\Users\user\Tools\StorageGuardian\guardian.py new-output --task-id <verified-id> --days 7`의 반환 경로를 `CARGO_TARGET_DIR`로 쓴다. Task ID가 없거나 검증에 실패하면 추측하지 말고 그 사실을 보고한다.
3. D1 승인 후에는 작업자별 브랜치(`rtt/w1-captions` 형식)와 worktree에서 작업한다. force push, 다른 작업자 브랜치 수정, `main` 직접 커밋을 하지 않는다.
4. `C:\Users\user\source` 루트에 파일을 만들지 않는다. 스크린샷 등 증거는 `C:\Users\user\source\evidence\rtt\`에, 임시 파일은 세션 임시 폴더에 둔다.
5. 사용자의 실행 중인 프로그램을 종료하거나 설정을 바꾸지 않는다. 예외는 자기가 띄운 `LiveCaptions.exe`와 `rtt.exe`뿐이다.

### C-REP 보고

작업자는 끝날 때 아래 형식으로 보고한다. 돌려 보지 않은 것은 "미검증"이라고 쓴다.

1. 완료한 작업 항목 번호와 미완료 항목
2. `check.ps1` 실행 결과(마지막 출력)
3. 인수 기준별 통과 여부와 측정값
4. 계약에서 벗어난 점, 임시 우회
5. 열린 질문

## 6. 인터페이스 계약 (`rtt-core`)

아래는 의미 계약이다. W0가 M0에서 컴파일되는 형태로 확정하되, 이름과 의미는 바꾸지 않는다. 확정본이 이 문서와 다르면 코드가 우선이고, W0가 이 문서를 고친다.

### 6.1 공용 기본 타입

```rust
pub const CONTRACT_VERSION: u32 = 1;

pub struct SentenceId(pub u64);          // 세션 안에서 1부터 증가
pub struct Timestamp(pub i64);           // Unix epoch milliseconds (UTC)
pub struct StopToken { /* Arc<AtomicBool> */ }   // is_stopped(), stop()
pub struct CancelToken { /* Arc<AtomicBool> */ } // is_cancelled(), cancel()
```

### 6.2 자막 (W1 → W4)

```rust
pub enum Phase { Open, Closed }

pub struct SentenceUpdate {
    pub id: SentenceId,
    pub text: String,
    pub phase: Phase,
    pub at: Timestamp,
}

pub enum SourceStatus {
    Starting,
    Ready,
    Lost { reason: String },         // 실행 중 끊김. 소스가 스스로 재시도한다
    Unavailable { reason: String },  // 복구 불가(라이브 캡션 없음 등). 재시도하지 않는다
}

pub enum CaptionEvent {
    Sentence(SentenceUpdate),
    Status(SourceStatus),
}

pub type CaptionSink = Box<dyn Fn(CaptionEvent) + Send>;

pub trait CaptionSource: Send {
    /// Blocks until stop is requested. Emits events through sink.
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken);
}
```

`SentenceUpdate`의 불변 조건 (W1이 보장하고 W4가 전제한다):

| # | 조건 |
|---|---|
| S1 | id는 처음 나타난 순서대로 1씩 증가한다 |
| S2 | 같은 id에 대해 (text, phase)가 직전 이벤트와 같으면 이벤트를 보내지 않는다 |
| S3 | 갱신될 수 있는 것은 가장 최근 id 두 개뿐이다. 그보다 오래된 id는 다시 나오지 않는다 |
| S4 | `Closed`였던 문장이 다시 `Open`이나 다른 text의 `Closed`로 바뀔 수 있다(음성 인식의 수정). S3 범위 안에서만 |
| S5 | text는 앞뒤 공백이 없고, 연속 공백이 없고, 비어 있지 않으며, 400자를 넘지 않는다. 넘으면 강제로 닫고 새 id로 잇는다 |
| S6 | `Status(Ready)` 이전에는 `Sentence`를 보내지 않는다 |
| S7 | 시작 시점에 라이브 캡션 창에 이미 있던 텍스트는 이벤트로 보내지 않는다 |

### 6.3 LLM (W4 → W2)

```rust
pub struct Usage {
    pub model: String,
    pub input_tokens: u64,          // 캐시 포함 전체 입력
    pub cached_input_tokens: u64,
    pub output_tokens: u64,
}

pub struct ContextPair { pub source: String, pub translation: String }

pub struct TranslateRequest {
    pub id: SentenceId,
    pub text: String,
    pub context: Vec<ContextPair>,  // 오래된 것부터. 비어 있을 수 있다
}
pub struct TranslateOutput { pub text: String, pub usage: Usage, pub latency_ms: u32 }

pub struct ReplyRequest { pub lines: Vec<String> }  // 오래된 것부터, 최대 8줄
pub struct ReplyPair { pub en: String, pub ko: String }
pub struct ReplySet { pub target_en: String, pub target_ko: String, pub replies: Vec<ReplyPair> }
pub struct ReplyOutput { pub raw: String, pub parsed: Option<ReplySet>, pub usage: Usage }

pub enum LlmError {
    Cancelled,
    Timeout,
    Network(String),
    RateLimited { retry_after_ms: Option<u64> },
    Api { status: u16, message: String },   // message는 300자로 자르고 key를 포함하지 않는다
    MissingKey,
    BadResponse(String),
}

pub trait Translator: Send + Sync {
    fn translate(&self, req: &TranslateRequest, cancel: &CancelToken) -> Result<TranslateOutput, LlmError>;
}
pub trait ReplySuggester: Send + Sync {
    /// on_delta receives the full text so far, not the increment.
    fn suggest(&self, req: &ReplyRequest, on_delta: &mut dyn FnMut(&str), cancel: &CancelToken)
        -> Result<ReplyOutput, LlmError>;
}
```

- 두 trait 모두 호출한 스레드를 막는 blocking 호출이다. 재시도는 구현 안에서 하지 않는다(끊긴 keep-alive 연결의 재연결 1회는 예외). 재시도 정책은 W4가 정한다.
- `cancel`이 켜지면 2초 안에 `LlmError::Cancelled`로 돌아온다.

### 6.4 비용 (순수 로직, W0가 `rtt-core`에 구현)

```rust
pub struct Price { pub input: f64, pub cached_input: f64, pub output: f64 }  // USD per 1M tokens
pub struct PriceTable { /* model name -> Price */ }
impl PriceTable {
    /// None when the model has no price configured.
    pub fn cost_usd(&self, usage: &Usage) -> Option<f64>;
}
```

계산식: `((input − cached) × input단가 + cached × cached단가 + output × output단가) / 1,000,000`

필수 테스트 벡터 (`gpt-5.4-mini`, 입력 0.75 / 캐시 0.075 / 출력 4.50):

| input | cached | output | 기대 비용 |
|---|---|---|---|
| 38 | 0 | 10 | 0.0000735 |
| 314 | 0 | 124 | 0.0007935 |
| 1,000,000 | 1,000,000 | 0 | 0.075 |
| 단가 없는 모델 | | | `None` |

### 6.5 UI (W4 ↔ W3)

```rust
pub enum EntryState { Open, Translating, Done, Failed }

pub struct LogEntry {
    pub id: SentenceId,
    pub at: Timestamp,
    pub source: String,
    pub translation: Option<String>,
    pub state: EntryState,
}

pub enum ReplyState {
    Idle,                                // 안내 문구 표시
    Generating { text: String },         // 지금까지 받은 전체 텍스트
    Done(ReplyOutput),
    Failed { message: String },
}

pub struct StatsSnapshot {
    pub session_usd: f64,
    pub today_usd: f64,
    pub hourly_usd: f64,                 // 최근 5분 사용량의 1시간 환산
    pub unpriced_model_seen: bool,
    pub translate_calls: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub errors: u64,
    pub partial_translation_on: bool,
}

pub enum UiUpdate {
    EntryUpsert(LogEntry),               // id가 있으면 교체, 없으면 끝에 추가
    HistoryLoaded(Vec<LogEntry>),        // 시작 시 1회, 오래된 것부터
    Reply(ReplyState),
    Stats(StatsSnapshot),                // 1초에 1회
    Source(SourceStatus),
    Notice(String),                      // 한 줄 알림(단축키 등록 실패 등)
}

pub enum UiCommand { RequestReply, Quit }

pub trait UiSink: Send + Sync {
    /// Callable from any thread. Never blocks.
    fn send(&self, update: UiUpdate);
}
pub type UiCommandSink = Box<dyn Fn(UiCommand) + Send>;
```

### 6.6 저장 (W4 내부이지만 형식은 계약)

`history\YYYY-MM-DD.jsonl` 한 줄 형식. 날짜는 로컬 시간 기준이다.

```json
{"id": 12, "at": "2026-11-24T20:45:12.345+09:00", "source": "Well, that was fast.", "translation": "와, 빠르네.", "model": "gpt-5.4-mini"}
```

- 닫힌 문장만 기록한다. 같은 id가 수정되면 새 줄을 덧붙이고, 읽을 때 같은 날짜·같은 세션의 마지막 줄을 쓴다(세션 구분용 `"session"` 필드를 추가한다).
- `usage.json`은 현재 형식 그대로다. 값은 소수 6자리로 반올림한다. 쓰기는 임시 파일에 쓴 뒤 이름을 바꾸는 방식으로 한다.

### 6.7 설정 (`config.json`, 전부 선택 항목)

| 키 | 기본값 | 의미 |
|---|---|---|
| `api_base` | `https://api.openai.com/v1` | 테스트 시 가짜 서버로 바꾼다 |
| `translate_model` | `gpt-5.4-mini` | |
| `translate_extra` | `{"reasoning_effort": "none"}` | 요청 본문에 그대로 합친다 |
| `reply_model` | `gpt-5.4-mini` | |
| `reply_extra` | `{"reasoning_effort": "none"}` | |
| `prices` | `{"gpt-5.4-mini": {"input": 0.75, "cached_input": 0.075, "output": 4.5}}` | 2026-11-24 OpenAI 모델 페이지 확인값 |
| `hotkey` | `ctrl+alt+r` | |
| `context_pairs` | 3 | 번역에 붙이는 이전 문장 쌍 수 |
| `reply_context_seconds` | 180 | 답변에 쓰는 자막의 최대 나이 |
| `reply_context_lines` | 8 | |
| `partial_translation` | true | 말하는 도중의 문장도 번역할지 |
| `partial_interval_ms` | 2000 | 같은 문장의 중간 번역 최소 간격 |
| `partial_min_chars` | 15 | 이보다 짧은 열린 문장은 중간 번역하지 않는다 |
| `max_hourly_usd` | 없음 | 넘으면 중간 번역을 자동으로 끈다 |
| `poll_interval_ms` | 50 | 자막 읽기 주기 |
| `hide_live_captions` | true | |
| `history_enabled` | true | |
| `history_retention_days` | 30 | |
| `always_on_top` | true | |

알 수 없는 키는 무시하고, 타입이 틀린 값은 기본값을 쓰면서 `Notice`로 알린다.

## 7. 작업자별 명세

### 7.0 W0 리드·통합

**M0 작업 (직렬, 다른 작업자보다 먼저)**

| # | 작업 | 완료 기준 |
|---|---|---|
| T0.1 | workspace 뼈대, `[workspace.dependencies]`, release 프로필(`lto`, `strip`, `panic = "abort"`는 넣지 않는다: 스레드 패닉을 상태로 바꿔야 한다) | `cargo build --workspace` 통과 |
| T0.2 | `rtt-core` 계약 구현(6장) + 비용 테스트 벡터 | 6.4의 벡터 4개 통과 |
| T0.3 | `rtt-testkit`: `ReplaySource`(fixture 재생), `FakeTranslator`, `FakeReplySuggester`(지연·오류 주입 가능), `RecordingUiSink` | 각 가짜 구현의 단위 테스트 |
| T0.4 | **게이트 G-UI**: 선택한 UI 툴킷으로 "기록 300개 + 답변 영역 + 한글 표시" 빈 창을 만들어 메모리 측정 | working set 60MB 이하. 초과하면 사용자에게 보고하고 결정을 받는다 |
| T0.5 | **게이트 G-UIA**: `windows` crate로 `CaptionsTextBlock` 텍스트를 50ms 주기로 5분 읽는 probe | 읽기 성공, probe의 CPU가 코어 하나의 2% 이하 |
| T0.6 | `scripts\check.ps1`, `scripts\measure.ps1`(지정 PID의 working set·private bytes·CPU를 N분간 기록) | 두 스크립트 실행 확인 |

**M2 작업 (통합)**

| # | 작업 | 완료 기준 |
|---|---|---|
| T0.7 | `rtt-app`: 설정 로드 → 구성 요소 생성 → 스레드 기동 → 종료 순서 | 8장 인수 기준 |
| T0.8 | 단일 실행(이름 있는 mutex). 두 번째 실행은 기존 창을 앞으로 가져오고 종료 | 수동 확인 |
| T0.9 | 로깅(`rtt.log`), 스레드 패닉을 잡아 `Notice`와 로그로 전환 | 패닉 주입 테스트 |
| T0.10 | key가 없으면 창에 안내를 띄우고 번역·답변만 비활성화(자막 기록은 계속) | 수동 확인 |

**M3 작업 (전환)**: 9장.

### 7.1 W1 자막 (`rtt-captions`)

**해야 할 일**

| # | 작업 |
|---|---|
| T1.1 | `LiveCaptionsController`: 창 찾기(클래스 `LiveCaptionsDesktopWindow`), 없으면 `LiveCaptions.exe` 실행 후 창이 뜰 때까지 대기(최대 15초) |
| T1.2 | 숨김: `hide_live_captions`가 true면 최소화하고 `WS_EX_TOOLWINDOW`를 붙인다. 창이 화면 밖이거나 100px보다 작으면 먼저 (800, 600, 600×200)으로 옮긴다 |
| T1.3 | 읽기: UI Automation으로 AutomationId `CaptionsTextBlock` 요소의 Name을 읽는다. 요소는 캐시하고, 오류가 나면 다시 찾는다 |
| T1.4 | 전처리: 약어 점 제거, 구두점 주변 공백 정리, 줄바꿈 치환(참조 구현의 정규식 4개와 `ReplaceNewlines`를 그대로 옮긴다) |
| T1.5 | `Segmenter`: 스냅샷 열을 `SentenceUpdate` 열로 바꾸는 순수 상태 기계. 시계는 인자로 받는다 |
| T1.6 | `LiveCaptionsSource`: T1.1~T1.5를 묶어 `CaptionSource` 구현 |
| T1.7 | `rtt-capture` 예제 바이너리: 실제 라이브 캡션의 스냅샷을 `{"t_ms": 0, "text": "..."}` 줄로 기록 |
| T1.8 | fixture 3개 이상(각 2분 이상, 공개 영상 소리)과 기대 출력 |

**동작 규칙**

- 문장 끝은 `.` `?` `!` 로 판정한다. 약어 전처리 후에 판정한다.
- 열린 꼬리(문장 끝 문자로 끝나지 않는 마지막 조각)는 `Open`, 그 앞의 완결된 문장은 `Closed`다.
- 라이브 캡션은 말이 멈추면 마침표를 찍었다가, 말이 이어지면 그 마침표를 지우고 문장을 늘린다. 창 맨 끝 문장(뒤에 다른 글자가 없는 문장)에 한해 문장 끝 구두점이 나타나도 바로 `Closed`를 내지 않고 정착 지연(400ms) 동안 글자가 그대로일 때 `Closed`를 낸다(기다리는 동안 `Open` 이벤트는 즉시 내며, 뒤 문장이 시작되면 즉시 `Closed`를 내고, 구두점이 지워지고 말이 이어지면 `Closed` 없이 `Open`을 이어 간다). 이미 `Closed`가 된 뒤 말이 이어지면 같은 id를 `Open`으로 되돌린다(S4). 새 id를 만들지 않는다.
- 같은 문장인지의 판정: 앞부분이 같거나, 같은 길이로 자른 두 텍스트의 편집 거리 유사도가 0.6을 넘으면 같은 문장으로 본다(참조 구현의 `IsOverwrite`와 같은 기준).
- 라이브 캡션 창은 최근 몇 줄만 보여 주고 오래된 텍스트는 위로 사라진다. 사라진 문장을 다시 내보내지 않는다.
- 우리가 띄운 `LiveCaptions.exe`만 종료 시 닫는다. 이미 떠 있던 것은 숨김만 원래대로 되돌린다. 다른 프로그램이 띄운 인스턴스를 죽이지 않는다(참조 구현은 시작 시 전부 죽이는데, 그 동작은 옮기지 않는다).
- 창이 사라지면 `Status(Lost)`를 보내고 2초, 5초, 10초, 이후 30초 간격으로 다시 띄운다. `LiveCaptions.exe`가 없으면 `Status(Unavailable)`를 보내고 끝낸다.

**인수 기준**

| # | 기준 |
|---|---|
| A1.1 | fixture 전부에서 `Segmenter` 출력이 기대 출력과 일치 |
| A1.2 | 임의 스냅샷 열에 대해 S1~S7이 깨지지 않음(속성 테스트 또는 fixture 전수 검사) |
| A1.3 | 실제 라이브 캡션으로 10분 실행: 문장 누락·중복이 눈으로 본 자막과 비교해 5% 이하(수동, 결과 보고) |
| A1.4 | `Open` 이벤트와 뒤 문장이 있는 문장의 `Closed`는 100ms 이하, 창 맨 끝 문장의 `Closed`는 정착 지연(400ms) + 100ms 이하(poll 50ms 기준) |
| A1.5 | 실행 중 `LiveCaptions.exe`를 강제 종료하면 30초 안에 다시 `Ready` |
| A1.6 | captions 스레드 CPU가 코어 하나의 2% 이하 |

### 7.2 W2 LLM (`rtt-llm`)

**해야 할 일**

| # | 작업 |
|---|---|
| T2.1 | `OpenAiClient`: `POST {api_base}/chat/completions`, keep-alive 연결 재사용, key 읽기(C-SEC-1) |
| T2.2 | `Translator` 구현. 본문은 `model` + `messages` + `translate_extra`만 보낸다(`temperature` 등 다른 필드를 넣지 않는다) |
| T2.3 | `ReplySuggester` 구현. `stream: true`, `stream_options: {"include_usage": true}`. SSE를 줄 단위로 읽어 `on_delta`에 누적 텍스트를 넘긴다 |
| T2.4 | `parse_reply(raw) -> Option<ReplySet>` |
| T2.5 | 프롬프트 파일 2개를 `prompts/`에 두고 `include_str!`로 넣는다 |
| T2.6 | 테스트용 가짜 HTTP 서버(표준 라이브러리 TCP)와 그 위의 테스트 |

**동작 규칙**

- 번역 messages: system(번역 프롬프트) → context 쌍마다 user(`🔤 원문 🔤`) / assistant(번역) → user(`🔤 대상 문장 🔤`). 응답에서 `🔤`와 앞뒤 공백을 지운다.
- 번역 프롬프트는 현재 번역기 `setting.json`의 `Prompt` 문자열을 그대로 쓴다. 답변 프롬프트는 `rtt_helper.py`의 `REPLY_SYSTEM`을 그대로 쓴다. 문구를 고치지 않는다.
- 답변 user 메시지: `Transcript (oldest first):` 다음 줄부터 `- 문장` 형식.
- `parse_reply`: 빈 줄을 버리고, 줄 머리의 `line 1:`, `reply 2)` 같은 라벨(정규식 `^(?:line|reply|option)\s*\d+\s*[:.)-]\s*`, 대소문자 무시)을 지운다. 첫 줄의 `▶`를 떼어 `target_en`, 둘째 줄이 `target_ko`, 이후 두 줄씩 `ReplyPair`. 쌍이 1개 미만이면 `None`(화면은 raw를 그대로 보여 준다).
- 시간 제한: 연결 5초, 번역 전체 10초, 답변 전체 30초.
- HTTP 429는 `RateLimited`(`Retry-After` 헤더 반영), 그 외 4xx/5xx는 `Api`.
- 사용량: 응답의 `usage.prompt_tokens`, `usage.prompt_tokens_details.cached_tokens`, `usage.completion_tokens`를 `Usage`로 옮긴다. 스트리밍은 마지막 청크의 `usage`를 쓴다.

**인수 기준**

| # | 기준 |
|---|---|
| A2.1 | 가짜 서버 테스트: 정상 번역, context 포함 본문 형태, 429, 500, 응답 지연에 의한 Timeout, 취소, 깨진 JSON |
| A2.2 | SSE 테스트: 여러 청크, 청크 경계가 줄 중간인 경우, usage 청크, `[DONE]` |
| A2.3 | `parse_reply` 테스트: 정상 8줄, 라벨 섞임, 빈 줄 섞임, 줄 부족, 한 줄 한국어 안내문 |
| A2.4 | 어떤 오류 경로에서도 반환 문자열과 로그에 key가 없음(가짜 key로 검사하는 테스트) |
| A2.5 | 실호출 스모크(`RTT_LIVE_TEST=1`): 번역 1회, 답변 1회 성공, 사용량이 0보다 큼 |

### 7.3 W3 UI (`rtt-ui`)

**해야 할 일**

| # | 작업 |
|---|---|
| T3.1 | 창: 제목 `RTT`, 기본 520×620, 항상 위(설정), 어두운 배경(`#1e1f22`), 글꼴 Malgun Gothic |
| T3.2 | 위쪽 기록 패널: 항목마다 시각(`HH:MM:SS`, 회색 작은 글씨) / 원문(`#c9ccd1`) / 번역(`#a5d8ff`). 세로 스크롤 |
| T3.3 | 아래쪽 답변 패널: 버튼 `답변 추천 (Ctrl+Alt+R)`, 오른쪽에 비용 줄(초록 `#69db7c`, 굵게)과 상태 줄(회색) |
| T3.4 | 두 패널 사이 경계를 끌어 비율 조절 |
| T3.5 | `UiSink` 구현: 어느 스레드에서 불러도 UI 스레드로 넘긴다 |
| T3.6 | 전역 단축키: 전용 스레드에서 `RegisterHotKey` + 메시지 루프. 등록 실패 시 상태 줄에 `단축키 등록 실패` |
| T3.7 | 창 위치·크기·패널 비율을 데이터 폴더의 `window.json`에 저장하고 복원 |
| T3.8 | `examples/demo.rs`: 가짜 데이터로 모든 상태를 보여 주는 실행 파일 |

**동작 규칙**

- 자동 따라가기: 스크롤이 맨 아래일 때만 새 항목을 따라 내려간다. 위로 올려 읽는 중에는 움직이지 않는다.
- `EntryUpsert`: 같은 id가 화면에 있으면 그 자리에서 내용만 바꾼다(위치·스크롤 유지). 없으면 끝에 추가한다.
- 항목 상태 표시: `Open`과 `Translating`은 번역 자리에 흐린 `…`, `Failed`는 번역 자리에 `(번역 실패)`.
- 메모리에 두는 항목은 2,000개까지. 넘으면 오래된 것부터 500개를 버린다.
- 답변 패널: `Idle`은 `버튼이나 단축키를 누르면 마지막 문장에 대한 답변을 추천합니다.` / `Generating`은 받은 텍스트 / `Done`에 `parsed`가 있으면 `▶ 대상 문장`(노랑 `#ffd43b`), 그 번역, 이어서 답변마다 영어(흰색 굵게)와 한국어(`#a5d8ff`), 답변 사이 빈 줄 / `parsed`가 없으면 raw 그대로 / `Failed`는 `오류: 메시지`.
- 비용 줄: `세션 $0.000 · 오늘 $0.000 · 시간당 ~$0.00`. `unpriced_model_seen`이면 뒤에 ` · 단가 없는 모델 제외`.
- 상태 줄: `번역 N회 · 토큰 입력/출력`(천 단위 쉼표), 오류가 있으면 ` · 오류 N`, 중간 번역이 꺼져 있으면 ` · 중간 번역 꺼짐`.
- `Source` 상태가 `Ready`가 아니면 기록 패널 맨 위에 한 줄로 표시한다(`라이브 캡션 연결 중…`, `라이브 캡션이 끊겼습니다. 다시 연결 중…`, `라이브 캡션을 사용할 수 없습니다: 이유`).
- 창을 닫으면 `UiCommand::Quit`을 보낸다. 버튼과 단축키는 `UiCommand::RequestReply`를 보낸다.
- UI 스레드에서 파일·네트워크 작업을 하지 않는다(`window.json` 저장은 종료 시 1회).

**인수 기준**

| # | 기준 |
|---|---|
| A3.1 | `demo`로 6.5의 모든 `UiUpdate`와 상태가 위 규칙대로 보임(스크린샷을 `evidence\rtt\`에 첨부) |
| A3.2 | 항목 2,000개 + 초당 20회 `EntryUpsert`에서 조작이 끊기지 않고, working set 60MB 이하 |
| A3.3 | 창이 가려지거나 최소화된 상태에서 CPU가 코어 하나의 0.5% 이하 |
| A3.4 | 다른 창에 포커스가 있을 때 단축키가 동작하고, 포커스를 빼앗지 않음 |
| A3.5 | 한글·영어·이모지(`▶` 포함)가 깨지지 않음 |
| A3.6 | 재실행 시 창 위치·크기·패널 비율 복원. 저장된 위치가 화면 밖이면 기본 위치 사용 |

### 7.4 W4 파이프라인·저장 (`rtt-pipeline`, `rtt-store`)

**해야 할 일**

| # | 작업 |
|---|---|
| T4.1 | `rtt-store`: 설정 로드(6.7), 기록 추가·최근 N개 읽기·보관 기간 정리(6.6), 비용 파일 읽기·쓰기 |
| T4.2 | `Pipeline`: 입력 하나(`CaptionEvent`, `UiCommand`, LLM 결과, 타이머를 묶은 enum)를 받는 단일 스레드 상태 기계 |
| T4.3 | 번역 스케줄러(아래 규칙) |
| T4.4 | 답변 흐름(아래 규칙) |
| T4.5 | `CostMeter`: 세션·오늘·시간당 계산, 1초마다 `Stats` 전송, 15초마다 저장 |
| T4.6 | 시작 시 최근 기록 300개를 `HistoryLoaded`로 전송 |

**번역 규칙**

| # | 규칙 |
|---|---|
| P1 | `Closed` 문장은 반드시 번역을 요청한다. 순서대로 한 번에 하나씩 처리한다 |
| P2 | `Closed` 번역의 context는 직전에 번역이 끝난 닫힌 문장 `context_pairs`개다 |
| P3 | `Open` 문장은 `partial_translation`이 켜져 있고, 길이가 `partial_min_chars` 이상이고, 같은 id의 직전 중간 번역 요청 후 `partial_interval_ms`가 지났고, 텍스트가 그때와 다를 때만 요청한다. context는 붙이지 않는다 |
| P4 | 중간 번역은 동시에 하나만 진행한다. 진행 중이면 새 요청을 만들지 않는다 |
| P5 | 같은 id에 대해 더 새로운 텍스트의 결과가 이미 반영됐으면 늦게 도착한 옛 결과는 버린다. 문장이 다시 열려(S4) 글자가 실제로 늘어난 뒤 요청한 중간 번역 결과는 반영한다. 문장이 닫힌 뒤 도착한 중간 번역은 닫힌 번역이 아직 반영되기 전이고 원문이 닫힌 글자와 끝 구두점(`. ? ! ,`)·공백만 다를 때만 화면에 반영하고(`EntryState::Translating` 유지, 기록·문맥 제외), 닫힌 번역이 오면 교체한다. 닫힌 번역 반영 후 도착한 중간 결과는 버리며, 이미 보이던 번역은 새 결과가 올 때까지 유지한다 |
| P6 | 문장이 닫히면 그 id의 진행 중인 중간 번역을 취소한다. 단, 진행 중인 중간 번역의 원문이 닫힌 글자와 끝 구두점(`. ? ! ,`)·공백만 다르면 취소하지 않는다 |
| P7 | 닫혔던 문장이 수정되면(S4) 다시 번역하고, 화면 항목과 기록(번역 요청에 보낸 원문 기준)을 새 결과로 바꾼다. 단, 앞뒤 공백만 무시해 이미 반영된 닫힌 번역 원문과 같은 글자로 다시 닫히면 재번역하지 않고 `Done`을 유지하며, 다시 열린 문장이 끝 구두점(`. ? ! ,`)·공백만 빠진 상태면 중간 번역을 요청하지 않는다 |
| P8 | `Closed` 번역 실패 시 500ms 뒤 1회 재시도한다. 또 실패하면 `Failed`로 표시하고 다음 문장으로 넘어간다. `RateLimited`는 `retry_after_ms`(최대 10초)만큼 기다린다 |
| P9 | 대기 중인 닫힌 문장이 5개를 넘으면 중간 번역을 멈추고, 3개 이하로 줄면 다시 시작한다 |
| P10 | `hourly_usd`가 `max_hourly_usd`를 넘으면 중간 번역을 끄고 `Notice`를 보낸다. 5분 뒤 다시 판단한다 |
| P11 | key가 없으면(`MissingKey`) 번역·답변을 요청하지 않고 자막 기록만 계속한다 |

**답변 규칙**

| # | 규칙 |
|---|---|
| R1 | `RequestReply`를 받으면, 생성 중이 아닐 때만 시작한다. 생성 중이면 무시한다 |
| R2 | 입력 줄: 나이가 `reply_context_seconds` 이내인 문장을 오래된 것부터 최대 `reply_context_lines`개. 지금 열려 있는 문장도 포함한다. 해당하는 것이 없으면 최근 6개를 나이와 무관하게 쓴다 |
| R3 | 문장이 하나도 없으면 호출하지 않고 `Failed { "최근 자막이 없습니다." }`를 보낸다 |
| R4 | `on_delta`는 100ms에 1회 이하로 `Reply(Generating)`으로 넘긴다 |
| R5 | 답변 호출은 번역과 별도 스레드에서 돈다. 답변 생성 중에도 번역은 멈추지 않는다 |

**인수 기준**

| # | 기준 |
|---|---|
| A4.1 | `ReplaySource` + `FakeTranslator`로 P1~P11 각각을 검증하는 테스트 |
| A4.2 | 지연·오류를 주입한 가짜 LLM에서 화면 항목의 최종 상태가 문장 순서와 일치(뒤바뀜 없음) |
| A4.3 | R1~R5 테스트 |
| A4.4 | 저장 테스트: 깨진 `config.json`, 깨진 `usage.json`, 쓰기 실패(읽기 전용 폴더)에서도 앱 로직이 계속 동작 |
| A4.5 | 자정을 넘기면 "오늘" 비용이 0에서 다시 시작하고 전날 값은 파일에 남음(시계 주입 테스트) |
| A4.6 | fixture 재생 10분 분량에서 번역 요청 수를 보고(중간 번역 켬/끔 각각) |

## 8. 통합 인수 기준 (M2, W0가 판정)

실제 라이브 캡션과 실제 OpenAI로 영어 방송 10분을 틀어 놓고 확인한다.

| # | 항목 | 기준 |
|---|---|---|
| I1 | 메모리 | `rtt.exe` working set 60MB 이하(목표 40MB), 10분 동안 증가 추세 없음 |
| I2 | CPU | `rtt.exe` 평균이 코어 하나의 3% 이하 |
| I3 | 자막 지연 | 라이브 캡션에 글자가 뜬 뒤 RTT 원문에 반영되기까지 200ms 이하 |
| I4 | 번역 지연 | 문장이 닫힌 뒤 번역이 보이기까지의 중앙값을 보고(목표 2초 이하, API 속도에 좌우됨) |
| I5 | 비용 | 10분 사용량의 시간당 환산을 보고(목표 $0.8 이하. 현재 구성은 약 $1.2로 추정) |
| I6 | 답변 | 버튼과 단축키로 답변 3쌍이 나오고, 첫 글자가 3초 안에 보임 |
| I7 | 복구 | `LiveCaptions.exe` 강제 종료 후 30초 안에 자막 재개 |
| I8 | 종료 | 창을 닫으면 3초 안에 프로세스가 끝나고, 우리가 띄운 라이브 캡션도 닫힘 |
| I9 | 재시작 | 다시 켜면 직전 기록과 "오늘" 비용이 이어짐 |
| I10 | 비밀 | 데이터 폴더와 로그를 key 앞 8자로 검색해 결과 없음 |
| I11 | 네트워크 | 실행 중 연결 대상이 `api.openai.com`뿐임(리소스 모니터로 확인) |

I5의 목표치는 추정이다. 근거: 현재 구성은 문장이 자랄 때마다 문맥 3쌍을 붙여 시간당 약 3,260회 호출했다. 새 규칙은 중간 번역을 2초 간격·문맥 없음으로 제한한다.

## 9. 일정과 전환

| 단계 | 내용 | 병렬성 | 종료 조건 |
|---|---|---|---|
| M0 | W0: T0.1~T0.6 | 직렬 | 계약 동결, G-UI·G-UIA 통과 |
| M1 | W1~W4: 각자 crate | 병렬 4 | 각 작업자의 인수 기준 통과 + C-REP 보고 |
| M2 | W0: T0.7~T0.10, 통합, 8장 판정 | 직렬 | I1~I11 |
| M3 | 전환 | 사용자 승인 후 | 아래 |

**M3 전환 절차 (각 단계는 사용자 승인 후 진행)**

1. `rtt.exe`를 `%LOCALAPPDATA%\Programs\RTT\`에 복사한다.
2. 기존 `C:\Users\user\source\RTT\usage.json`을 `%LOCALAPPDATA%\RTT\usage.json`으로 복사한다.
3. 시작 메뉴의 `RTT` 바로가기가 `rtt.exe`를 가리키게 바꾼다.
4. 일주일 사용 후 문제가 없으면: 기존 Python 파일은 `C:\Users\user\source\_trash\`로 옮기고(삭제하지 않는다), LiveCaptions Translator 제거 여부는 사용자가 정한다.

## 10. 미검증 가정과 위험

| # | 가정·위험 | 확인 시점 | 틀렸을 때 |
|---|---|---|---|
| U1 | Slint software renderer 창이 60MB 이하다 | M0 G-UI | 사용자에게 보고. 대안은 Win32 기본 컨트롤(더 가볍지만 구현량 증가) 또는 egui(구현 쉬우나 GPU 드라이버 메모리 가능성) |
| U2 | Slint 라이선스(GPLv3 또는 royalty-free 조건)가 개인 사용에 문제없다 | M0 전 사용자 확인 | 다른 툴킷 |
| U3 | `CaptionsTextBlock` 구조가 Windows 업데이트로 바뀌지 않는다 | 상시 | W1의 읽기 부분만 수정. 창 구조를 로그로 덤프하는 진단 옵션을 둔다 |
| U4 | 라이브 캡션의 수정 동작(마침표를 찍었다 지움)을 S3·S4로 다 담을 수 있다 | M1 W1 fixture | 계약 변경 요청(C-CCR) |
| U5 | `ureq`로 SSE 스트리밍과 2초 내 취소가 된다 | M1 W2 | 소켓 읽기 시간 제한을 짧게 두고 반복하는 방식으로 구현 |
| U6 | 중간 번역 제한으로 비용이 줄면서 체감 지연이 받아들일 만하다 | M2 I4·I5 | `partial_interval_ms` 조정. 설정값이라 코드 변경 없음 |
| U7 | 라이브 캡션이 처음 실행될 때의 동의·음성 팩 설치는 이미 끝나 있다 | 이 PC는 확인됨 | 다른 PC에서는 사용자가 먼저 라이브 캡션을 한 번 실행해야 한다 |

## 11. 허용 의존성 (M0에서 W0가 확정)

버전은 2026-11-24 `cargo search` 결과다.

| crate | 버전 | 쓰는 곳 |
|---|---|---|
| `windows` | 0.62.2 | captions, ui(단축키·창), app |
| `slint` | 1.19.1 | ui (G-UI 통과 시) |
| `slint-build` | 1.19.1 | ui (build-dependencies, `.slint` 컴파일) |
| `ureq` | 3.5.2 | llm |
| `serde`, `serde_json` | 1.x | core, store, llm |
| `regex` | 1.x | captions, llm |
| `thiserror` | 2.0.21 | core |
| `time` | 0.3.55 | store, ui |
| `log` | 0.4.x | 전체 |

이 표에 없는 crate는 C-CCR로 요청한다.

## 12. 실행 결정과 오케스트레이션 (2026-11-24 추가)

사용자가 "Stackbite Seat로 agy 작업자를 병렬로 띄워 진행"을 지시했다. 2장의 결정은 아래처럼 적용한다.

| # | 적용 |
|---|---|
| D1 | 진행. `RTT`를 git 저장소로 만들었다. 작업자별 브랜치와 worktree(`.worktrees/wN`)를 쓴다 |
| D2 | 5명. 전원 agy `gemini-4-neon-high`, Stackbite Seat |
| D3 | WorkBite Task는 만들지 않았다(사용자 확인 전). 따라서 C-ENV-2의 "Task ID 없음"에 해당한다: 각 worktree의 기본 `target/`를 쓰고 보고서에 그 경로를 적는다 |
| D4 | Slint로 잠정 진행. G-UI 결과로 확정한다 |
| D5 | 기본안(저장, 30일) |

**7장과 달라지는 점**

1. 게이트 재배정: T0.4(G-UI)는 W3가, T0.5(G-UIA)는 W1이 수행한다. 각각 `probes/g-ui/`, `probes/g-uia/`의 독립 crate(자체 `[workspace]`)로 만든다. 판정은 오케스트레이터가 한다.
2. W0는 M0에서 모든 crate의 stub(`Cargo.toml` + 빈 `lib.rs`)을 만든다. 이후 각 crate의 `Cargo.toml`은 그 crate 소유자가 고치되, 루트 `[workspace.dependencies]`에 있는 것만 쓴다. `Cargo.lock` 충돌은 통합 때 W0가 정리한다.
3. 루트 workspace는 `exclude = ["probes", ".worktrees"]`를 둔다.
4. `main` 병합은 오케스트레이터만 한다. 작업자는 자기 브랜치에만 커밋한다.
5. 단계: P1(W0 계약 crate, W1 G-UIA, W3 G-UI 병렬) → `main`에 계약 반영 → P2(W1~W4 각자 crate 병렬) → M2(W0 통합).
6. 실제 소리를 재생해야 하는 fixture 캡처(T1.8의 실측분)와 수동 인수(A1.3, 8장)는 사용자의 PC 사용을 방해하므로, 작업자가 임의로 하지 않고 오케스트레이터를 통해 사용자와 시간을 정한다.

작업자별 지시서는 `docs/tasks/`에 있다. 이 문서와 지시서가 다르면 이 문서의 5~7장과 12장이 우선한다.
