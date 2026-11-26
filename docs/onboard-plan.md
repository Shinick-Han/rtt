# RTT 받아서 바로 쓰기 구현 계획서 (onboard-plan)

대상: 터미널 앱 `rtt`(crate `rtt-tui`). 릴리스 `v0.3.0`.
작업자: W7(계약, npm 패키지, LLM·모델 목록, 설정 컨트롤러, 설정 파일), W9(자격 증명, 라이브 캡션 첫 설정, 엔진·조립), W6(화면). 오케스트레이터는 검증, 병합, 실기 확인, 설치, npm 공개, 릴리스를 맡는다.
문서끼리 다르면 이 문서의 3장(계약)과 4장(규칙)이 우선한다. 여기 없는 것은 `docs/lang-plan.md`, `docs/mic-plan.md`, `docs/live-clear-plan.md`, `docs/session-plan.md`, `docs/tasks/COMMON.md` 순서로 따른다. COMMON.md의 소유표는 이 문서 2.1이 대신한다.

## 1. 목표와 범위

배경(2026-11-26 사용자 결정)
- 코드 저장소는 비공개로 둔다. 실행 파일은 공개 npm 패키지 `@bitefoundry/rtt`로 배포한다. 받는 사람은 `npm i -g @bitefoundry/rtt` 한 줄로 설치하고 `npm update -g @bitefoundry/rtt`로 업데이트한다. 패키지 구조는 사용자의 기존 `@bitefoundry/notion`(`C:\Users\user\source\notion`)을 그대로 따른다.
- 받은 사람이 귀찮은 설정 없이 바로 쓰게 한다. 우리가 할 수 있는 설정은 `rtt`가 스스로 한다.
- API 키는 각자 자기 것을 쓴다. 키를 넣으면 그 키로 부를 수 있는 모델을 자동으로 찾아 목록에서 고르게 한다.

### 1.1 넣는 것
1. **런타임 내장**: Visual C++ 런타임을 실행 파일에 넣어 빌드한다(`crt-static`). 받는 PC에 아무것도 깔 필요가 없다.
2. **npm 배포**: 루트 패키지 `@bitefoundry/rtt`와 플랫폼 패키지 `@bitefoundry/rtt-win32-x64`. 설치 뒤 `postinstall`이 npm의 `rtt.cmd`·`rtt.ps1`·`rtt` 실행 연결을 `rtt.exe`로 바로 가게 고쳐서, 실행 중에 Node 프로세스가 남지 않는다. PATH는 Node.js 설치 때 등록된 npm 폴더를 쓰므로 rtt가 PATH를 건드리지 않는다. 제거는 `npm uninstall -g @bitefoundry/rtt`.
3. **환경 점검**: 라이브 캡션이 없는 Windows(Windows 11 22H2 미만 등)면 이유를 알리고 녹음·재생만 쓰게 한다. 종료하지 않는다.
4. **라이브 캡션 첫 설정 안내**: 라이브 캡션을 한 번도 쓰지 않은 사용자 계정이면 라이브 캡션 창을 숨기지 않고 화면에 띄워 동의·다운로드를 안내하고, 준비되면 자동으로 이어서 시작한다.
5. **API 키 설정**: 키를 붙여 넣으면 공급자를 판별하고, 모델 목록을 받아 고르게 하고, 고른 모델로 짧은 시험 호출을 한 뒤 저장한다. 키는 Windows 자격 증명 관리자에 저장한다.
6. **설정 탭**: 네 번째 탭 `설정`. API(공급자, 키, 번역 모델, 답변 모델), 언어(듣는 언어, 번역 언어 — F10과 같은 값), 버전과 설치 위치를 보여 주고 바꾼다.
7. **재시작 없는 적용**: 키나 모델을 바꾸면 다음 문장부터 바로 쓴다.
8. **버전**: workspace 버전을 `0.3.0`으로 올리고 `rtt --version`을 넣는다.
9. **문서**: `README.md`와 릴리스 설명에 "처음 쓰는 법"을 넣는다.

### 1.2 넣지 않는 것
- 저장소 공개, 코드 서명. SmartScreen 경고는 남는다.
- 라이브 캡션의 동의 버튼을 대신 누르기. 본인이 해야 하는 동의다.
- 음성 언어팩 자동 설치, rtt 안의 새 버전 알림(`npm update`가 맡는다).
- 자체 설치·제거 코드, PATH 수정, 시작 메뉴 바로가기(npm이 맡는다).
- `win32-arm64`, macOS, Linux 패키지. 라이브 캡션이 Windows에만 있어서 지금은 `win32-x64` 하나만 만든다.
- GitHub Actions 배포. 플랫폼이 하나라 이 PC에서 빌드해 올린다.
- 키를 환경 변수에 쓰기. 사용자 환경 변수 중 바꾸는 것은 `Path` 하나뿐이다.
- 공급자 전용 API(Anthropic Messages, Gemini native 등). 대화 호출은 모두 OpenAI 호환 Chat Completions로 한다.
- 클라우드 음성 인식(다국어 2단계). 다만 목록에서 음성 인식 모델은 따로 세어 보여 준다.
- 요금 자동 수집. OpenRouter만 목록에 요금이 오므로 그것만 쓴다.

### 1.3 알려진 제약
- 받는 사람에게 Node.js 18 이상이 필요하다.
- 패키지는 공개다. `rtt.exe`와 npm 페이지의 README는 누구나 받고 볼 수 있다(코드 저장소는 비공개 유지). 공개 72시간 뒤에는 내리기 어렵다.
- npm으로 받은 파일에는 인터넷 다운로드 표시(Mark of the Web)가 붙지 않아 SmartScreen 경고가 뜨지 않을 것으로 본다. P-O1에서 확인한다.
- 라이브 캡션 첫 동의와 음성 파일 다운로드는 받는 사람이 직접 하고, 인터넷이 필요하다.
- 모델 목록 API는 대부분 모델의 용도(대화, 음성, 임베딩)를 알려 주지 않는다. 이름 규칙(4.2 C-2)으로 거르고, 고를 때 시험 호출로 실제로 되는지 확인한다.
- Anthropic 호환 계층은 `reasoning_effort`를 무시하고, Claude 5 모델은 생각(thinking)이 기본으로 켜져 있어 번역이 느릴 수 있다(문서 확인). 시험 호출 시간을 보여 줘서 고르게 한다.
- Gemini의 `reasoning_effort: "none"`은 2.5 모델에서만 생각을 끈다. 3·4 모델은 끌 수 없다(문서 확인). 무료 등급은 입력이 제품 개선에 쓰인다고 가격 페이지에 적혀 있다.
- 이 PC에는 OpenAI, OpenRouter, Groq, NVIDIA 키만 있다. Gemini와 Anthropic은 가짜 서버 테스트로만 확인한다.
- 처음 쓰는 PC의 흐름(npm 설치, 라이브 캡션 첫 동의)은 이 PC의 지금 계정으로 재현할 수 없다. P-O1(6장)에서 다른 PC나 시험용 Windows 계정으로 확인한다.

## 2. 구조

### 2.1 crate와 소유

| 경로 | M0 (W7 혼자) | M1 (병렬) |
|---|---|---|
| 루트 `Cargo.toml`, `Cargo.lock`, `.cargo/config.toml`, `scripts/`, `README.md`, `LICENSE`, 루트 문서 | W7 | 새 의존성·기능 플래그가 필요하면 `question` |
| npm: 루트 `package.json`, `bin/rtt.js`, `npm/`, `tests/npm-*.test.mjs` | W7 | W7 |
| `crates/rtt-core`, `crates/rtt-session-core` | W7 (3장 계약) | 고정. 바꿔야 하면 `question` |
| `crates/rtt-llm`, `crates/rtt-store`, `crates/rtt-session`, `crates/rtt-testkit` | W7 | W7 |
| `crates/rtt-runtime`, `crates/rtt-captions`, `crates/rtt-pipeline` | W7 (자리와 배선, 기계적) | W9 |
| `crates/rtt-tui`, `crates/rtt-uicommon` | W7 (기계적, 배선) | W6 |

"기계적"은 새 계약에 맞춰 컴파일되게만 고치고 동작은 지금 그대로 두는 것이다. M1은 M0이 `main`에 병합된 뒤 시작한다. `windows` crate의 기능 플래그 추가(`Win32_Security_Credentials` 등 W9가 쓸 것)는 M0에서 W7이 `rtt-runtime`에 미리 넣는다. 새 외부 crate는 넣지 않는다.

### 2.2 흐름

```
npm i -g @bitefoundry/rtt → postinstall: rtt.cmd/rtt.ps1/rtt → rtt.exe 직접 실행
rtt.exe 실행 (main.rs: --version은 TUI 없이 처리하고 끝)
 └─ TUI 시작 → 첫 실행 단계(필요한 것만, 이 순서)
     1. 라이브 캡션    rtt-captions::first_run::live_captions_availability()
                       Missing → 알림 후 이번 실행은 녹음만 / NeedsConsent → 동의 안내(ConsentHelper)
     2. API 키         SettingsBackend.status().key == None    → 키 설정 / Esc 키 없이 시작
     → 런타임 시작(AssembledRuntime::start_gated) → 실시간 화면

키 설정·설정 탭(rtt-tui) ── SettingsCommand ──▶ SettingsController(rtt-session, 작업 스레드)
     rtt-llm::catalog::{list_models, probe_model} ── HTTPS ──▶ 판별된 공급자 한 곳
     Apply: config.json 병합 쓰기(rtt-store) → KeyStore.save(CredentialKeyStore, rtt-runtime) → LlmSwitch.replace
     ◀── SettingsUpdate
엔진(rtt-pipeline) ── 요청 직전마다 LlmAvailability.available() 를 읽는다 (LlmSwitch가 구현)
```

## 3. 계약

### 3.1 `rtt-core` (`CONTRACT_VERSION` 4 → 5)

새 모듈 `provider.rs`.

```rust
/// LLM API provider. serde value = code().
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Provider { OpenAi, Gemini, Anthropic, OpenRouter, Groq, Nvidia, Custom }

impl Provider {
    pub const PRESETS: [Provider; 6];               // Custom 제외, 아래 표 순서
    pub fn code(self) -> &'static str;
    pub fn from_code(s: &str) -> Option<Provider>;  // 대소문자 무시
    pub fn label(self) -> &'static str;             // 화면용
    pub fn base_url(self) -> Option<&'static str>;  // Custom은 None. 끝에 '/' 없음
    pub fn key_page(self) -> Option<&'static str>;  // 키 발급 안내 주소
    /// Guesses the provider from the key prefix (order below). Never contacts any server.
    pub fn detect(key: &str) -> Option<Provider>;
}
```

| 값 | code | label | base_url | 키 접두사 | key_page |
|---|---|---|---|---|---|
| OpenAi | `openai` | OpenAI | `https://api.openai.com/v1` | `sk-` | `https://platform.openai.com/api-keys` |
| Gemini | `gemini` | Google Gemini | `https://generativelanguage.googleapis.com/v1beta/openai` | `AIza` | `https://aistudio.google.com/apikey` |
| Anthropic | `anthropic` | Anthropic | `https://api.anthropic.com/v1` | `sk-ant-` | 작업자가 공식 문서로 확인해 넣는다 |
| OpenRouter | `openrouter` | OpenRouter | `https://openrouter.ai/api/v1` | `sk-or-` | `https://openrouter.ai/keys` |
| Groq | `groq` | Groq | `https://api.groq.com/openai/v1` | `gsk_` | `https://console.groq.com/keys` |
| Nvidia | `nvidia` | NVIDIA | `https://integrate.api.nvidia.com/v1` | `nvapi-` | `https://build.nvidia.com` |
| Custom | `custom` | 직접 입력 | — | — | — |

판별 순서는 `sk-ant-` → `sk-or-` → `gsk_` → `AIza` → `nvapi-` → `sk-`이고, 어느 것도 아니면 `None`이다(사용자가 고른다).

```rust
/// Where the active key came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum KeyOrigin { Stored, EnvVar }

/// Text that must never be printed or logged. No Display, no Serialize.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretText(String);
impl SecretText {
    pub fn new(raw: impl Into<String>) -> Option<Self>; // 앞뒤 공백 제거, 비면 None
    pub fn expose(&self) -> &str;
    pub fn last4(&self) -> String;                      // 마지막 4글자. 8글자 미만이면 "****"
}
impl fmt::Debug for SecretText { /* "SecretText([REDACTED])" */ }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModelKind { Chat, Speech, Other }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ModelPurpose { Translate, Reply }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ModelInfo {
    pub id: String,
    pub kind: ModelKind,
    /// USD per 1M tokens, only when the provider reports it (OpenRouter) or the built-in table has it.
    pub price: Option<Price>,
    /// Pre-selected default for this provider (4.2 C-3). At most one per list.
    pub suggested: bool,
}

/// Whether translation/reply calls can be made right now. Read on every request.
pub trait LlmAvailability: Send + Sync { fn available(&self) -> bool; }
pub struct FixedAvailability(pub bool);
impl LlmAvailability for FixedAvailability { /* self.0 */ }
```

`Config`에 필드 하나와 메서드 하나를 더한다.

```rust
    /// Active provider. Default OpenAi.
    pub provider: Provider,
impl Config {
    /// provider.base_url(), or api_base when provider == Custom.
    pub fn effective_api_base(&self) -> String;
}
```

`api_base`는 그대로 두고 Custom일 때만 쓴다. `config.json`에 `provider`가 없고 `api_base`가 OpenAI 기본값과 다르면 로더(rtt-store)가 `Custom`으로 읽는다(옛 설정 호환).

### 3.2 `rtt-llm` (M0에 자리, M1에 동작)

```rust
/// Persistent store for the user's own key. One key at a time.
pub trait KeyStore: Send + Sync {
    fn load(&self) -> Result<Option<StoredKey>, KeyStoreError>;
    fn save(&self, key: &StoredKey) -> Result<(), KeyStoreError>;
    fn delete(&self) -> Result<(), KeyStoreError>;   // 없으면 Ok
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredKey { pub provider: Provider, pub key: ApiKey }
/// User-facing Korean message; never contains the key.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct KeyStoreError(pub String);
/// In-memory store for tests.
pub struct MemoryKeyStore { /* Mutex<Option<StoredKey>> */ }

impl ApiKey {
    pub fn from_secret(s: &SecretText) -> ApiKey;
    /// For KeyStore implementations only (writing the key to secure storage). Never log it (K-2).
    pub fn expose(&self) -> &str;
}

/// Key resolution order (C-9).
pub struct ResolvedKey { pub key: Option<ApiKey>, pub origin: Option<KeyOrigin>, pub notices: Vec<String> }
pub fn resolve_key(store: &dyn KeyStore, env: &KeySource, config: &Config) -> ResolvedKey;

/// Hot-swappable translator/reply client. In-flight calls finish on the client they started with.
pub struct LlmSwitch { /* RwLock<Option<OpenAiClient>> */ }
impl LlmSwitch {
    pub fn new(client: Option<OpenAiClient>) -> Arc<Self>;
    pub fn replace(&self, client: Option<OpenAiClient>);
}
impl Translator for LlmSwitch {}       // client 없으면 LlmError::MissingKey
impl ReplySuggester for LlmSwitch {}   // client 없으면 LlmError::MissingKey
impl LlmAvailability for LlmSwitch {}  // 키가 있는 client가 있으면 true

pub mod catalog {
    pub struct ModelCatalog { pub chat: Vec<ModelInfo>, pub speech: Vec<ModelInfo>, pub other_count: usize }
    pub struct Probe { pub latency_ms: u64, pub extra: BTreeMap<String, serde_json::Value> }
    #[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
    pub enum CatalogError {
        #[error("키가 올바르지 않습니다.")] BadKey,
        #[error("{0}")] Denied(String),        // 403, 모델 권한
        #[error("{0}")] Limited(String),       // 429, 한도·잔액
        #[error("{0}")] NotFound(String),      // 모델 없음
        #[error("{0}")] Network(String),
        #[error("{0}")] Other(String),         // 그 밖의 HTTP 오류. 정리해서 300자 이내
    }
    pub fn list_models(provider: Provider, base: &str, key: &ApiKey) -> Result<ModelCatalog, CatalogError>;
    pub fn probe_model(provider: Provider, base: &str, key: &ApiKey, model: &str,
                       purpose: ModelPurpose, target: Lang) -> Result<Probe, CatalogError>;
}
```

`OpenAiClient::new`는 `config.effective_api_base()`를 쓴다. 실제 HTTP는 지금 `transport.rs`의 `ureq` Agent를 다시 쓴다.

### 3.3 `rtt-session-core` (`SESSION_CONTRACT_VERSION` 3 → 4)

```rust
/// Commands to the settings backend. No serde; Debug is hand-written and never prints the key.
#[derive(Clone, PartialEq)]
pub enum SettingsCommand {
    /// Validate the key and list its models. provider None = Provider::detect(key).
    SubmitKey { key: SecretText, provider: Option<Provider>, base_url: Option<String> },
    /// Probe `model` for `purpose` with the pending key (or the active key when none is pending).
    Choose { purpose: ModelPurpose, model: String },
    /// Persist: config.json, then key store, then swap the live client. All or nothing.
    Apply,
    /// Drop the pending key and choices.
    Cancel,
    /// Delete the stored key and fall back to OPENAI_API_KEY if present.
    RemoveKey,
    /// List models again with the active key.
    Refresh,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SettingsTask { Listing, Probing(ModelPurpose), Applying, Removing }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct KeyHint { pub provider: Provider, pub last4: String, pub origin: KeyOrigin }

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SettingsStatus {
    pub provider: Provider,
    pub base_url: String,
    pub key: Option<KeyHint>,
    pub translate_model: String,
    pub reply_model: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum SettingsUpdate {
    Status(SettingsStatus),
    Busy(SettingsTask),
    /// Result of SubmitKey/Refresh. `pending` = true when the key is not applied yet.
    Models { provider: Provider, last4: String, pending: bool, chat: Vec<ModelInfo>, speech: Vec<ModelInfo> },
    Probed { purpose: ModelPurpose, model: String, latency_ms: u64 },
    /// `reason` is user-facing Korean and never contains the key.
    Failed { task: SettingsTask, reason: String },
    Applied(SettingsStatus),
}

/// Non-blocking settings backend. Network work runs off the caller's thread.
pub trait SettingsBackend: Send {
    fn send(&mut self, cmd: SettingsCommand);
    fn poll(&mut self) -> Vec<SettingsUpdate>;
    fn status(&self) -> SettingsStatus;
}
```

`SessionCommand`, `SessionUpdate`는 바꾸지 않는다. 키는 `SessionCommand`를 지나가지 않는다.

### 3.4 `rtt-runtime`, `rtt-captions`, `rtt-pipeline` (M0에 자리, M1에 W9가 동작)

`rtt-runtime`에 `pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");`을 둔다(설정 탭 표시용).

```rust
// rtt-runtime::credential
/// Windows Credential Manager store (generic credential "RTT/api-key").
pub struct CredentialKeyStore;
impl rtt_llm::KeyStore for CredentialKeyStore {}

// rtt-captions::first_run
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LiveCaptionsAvailability { Ready, NeedsConsent, Missing }
pub fn live_captions_availability() -> LiveCaptionsAvailability;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConsentProgress { WaitingForUser, Preparing, Ready, Closed }
pub struct ConsentHelper { /* launched_by_us, process */ }
impl ConsentHelper {
    pub fn start() -> Result<Self, String>;
    pub fn poll(&mut self) -> ConsentProgress;
    /// Closes Live Captions only if this helper launched it.
    pub fn finish(self);
}

// rtt-pipeline
PipelineDeps.has_api_key: bool  →  PipelineDeps.llm_available: Arc<dyn LlmAvailability>
```

M0 구현(자리): `CredentialKeyStore`는 `load`가 `Ok(None)`이고 `save`·`delete`는 아무것도 하지 않고 `Ok`, `live_captions_availability`는 `Ready`, `ConsentHelper::poll`은 `Ready`. 엔진은 `llm_available`을 시작할 때 한 번 읽어 지금 동작을 유지한다. `SettingsController`는 `Status`만 돌려준다.

**배선(M0)**: `run_tui_app`에 `key_store: Arc<dyn KeyStore>`를 더한다(이름·순서는 M0이 정하고 보고서 맨 위에 적는다). 조립은 `resolve_key` → `LlmSwitch::new` → `PipelineDeps`의 `translator`, `reply_suggester`, `llm_available`에 같은 `LlmSwitch`를 넣는다. `SettingsController`는 같은 `LlmSwitch`, `KeyStore`, `data_dir`을 들고 있고, 러너는 런타임보다 먼저 만든다(첫 실행 단계에서 쓴다). `main.rs`는 `CredentialKeyStore`를 넘긴다. M1에서는 배선을 바꾸지 않는다(바꿔야 하면 `question`).

## 4. 규칙

### 4.1 빌드·버전·문서·npm (W7, M0)
- **B-1 런타임 내장**: `.cargo/config.toml`에 다음을 넣는다.
  ```toml
  [target.x86_64-pc-windows-msvc]
  rustflags = ["-C", "target-feature=+crt-static"]
  ```
  `scripts/check-imports.ps1 <exe>`를 만든다. PE import 표를 읽어 DLL 이름을 출력하고, `VCRUNTIME140.dll`·`VCRUNTIME140_1.dll`·`MSVCP140.dll`·`api-ms-win-crt-*`가 있으면 종료 코드 1이다. 릴리스 빌드한 `rtt.exe`가 통과해야 한다. 전후 파일 크기를 보고한다.
- **B-2 버전**: `[workspace.package] version = "0.3.0"`. `rtt --version`은 `rtt 0.3.0` 한 줄을 출력하고 종료 코드 0이다. 단일 실행 잠금, 터미널 확인, 로그 초기화보다 먼저 처리한다(설치본 버전 확인에 쓰인다).
- **B-3 README**: 루트 `README.md`(한국어). npm 페이지에 그대로 공개되므로 사용자 이름, 이 PC 경로, 비공개 저장소 주소를 넣지 않는다. 한 줄 소개, 필요한 것(Windows 11 22H2 이상, Node.js 18 이상), 처음 쓰는 법(`npm i -g @bitefoundry/rtt` → `rtt` → 라이브 캡션 첫 설정 → 키 붙여 넣고 모델 고르기), 업데이트(`npm update -g @bitefoundry/rtt`), 지원 공급자 표, 주요 키, 데이터가 저장되는 곳(`%LOCALAPPDATA%\RTT`, `문서\RTT`, 자격 증명 관리자 `RTT/api-key`), 지우는 법(설정 탭에서 키 지우기 → `npm uninstall -g @bitefoundry/rtt`). 배지나 이모지는 넣지 않는다.
- **N-1 기존 구조 재사용**: `C:\Users\user\source\notion`의 `package.json`, `bin/notion.js`, `scripts/build-npm.mjs`, `scripts/postinstall.mjs`, `scripts/sync-version.mjs`, `tests/npm-launcher.test.mjs`, `npm/notion-win32-x64/package.json`을 가져와 이름만 바꾸고 아래만 다르게 한다. 새로 짜지 않는다. 그 저장소는 읽기만 한다.
- **N-2 패키지**
  - 루트 `@bitefoundry/rtt`: `bin: { "rtt": "bin/rtt.js" }`, `os: ["win32"]`, `cpu: ["x64"]`, `engines.node: ">=18"`, `optionalDependencies: { "@bitefoundry/rtt-win32-x64": "<같은 버전>" }`, `scripts.postinstall: "node scripts/postinstall.mjs"`, `files`는 `bin/rtt.js`, `scripts/postinstall.mjs`, `README.md`, `LICENSE`만. `repository` 필드는 넣지 않는다(비공개 저장소).
  - 플랫폼 `npm/rtt-win32-x64/package.json`: `@bitefoundry/rtt-win32-x64`, `os: ["win32"]`, `cpu: ["x64"]`, `files: ["bin/rtt.exe", "LICENSE"]`. `bin/rtt.exe`는 git에 넣지 않는다(`.gitignore`).
  - `description`: "Real-time captions, translation and reply suggestions for Windows Live Captions (terminal app)". `license`: 9장 D-2 결정을 따른다. 정해지기 전에는 `UNLICENSED`.
- **N-3 버전 맞추기**: `sync-version.mjs`는 `[workspace.package] version`을 읽게 고친다(notion은 `[package]`). `--check`가 `scripts\check.ps1`에 들어간다.
- **N-4 빌드 스크립트**: `build-npm.mjs`는 `x86_64-pc-windows-msvc` 하나만 다루고 `target/release/rtt.exe`를 `npm/rtt-win32-x64/bin/rtt.exe`로 복사한다. 복사 전에 `scripts/check-imports.ps1`을 통과해야 한다.
- **N-5 postinstall**: `BIN_NAMES = ['rtt']`, 패키지 이름만 바꾼다. 개발 저장소 보호(`Cargo.toml`·`.git`가 있으면 아무것도 안 함), 실패해도 설치를 막지 않음, `.cmd`·`.ps1`·POSIX shim 다시 쓰기는 그대로 둔다.
- **N-6 연기 시험 스크립트** `scripts/npm-smoke.ps1`: 레지스트리에 올리지 않고 확인한다. `npm pack`으로 두 tarball을 만들고, 스크래치 폴더를 `npm_config_prefix`로 해서 전역 설치한 뒤 ① `rtt.cmd`가 `rtt.exe`를 바로 부르는지 ② 그 shim으로 `rtt --version`이 `rtt 0.3.0`인지 ③ `rtt.exe`가 Node 자식이 아닌지 확인하고, 끝에서 그 폴더를 지운다. 사용자의 실제 npm 전역 폴더는 건드리지 않는다. 루트 tarball이 아직 없는 플랫폼 패키지를 레지스트리에서 찾지 않게 하는 방법은 작업자가 찾아 보고서에 적는다.
- **N-7 공개 금지**: 작업자는 `npm publish`, `npm login`, `npm access`를 하지 않는다. 공개는 M2에서 오케스트레이터가 사용자 확인 후 한다.

### 4.2 LLM·모델 목록 (W7, M1)
- **C-1 목록 주소**

  | 공급자 | 요청 | 결과 |
  |---|---|---|
  | OpenAI, Gemini, Groq, NVIDIA, Custom | `GET {base}/models`, `Authorization: Bearer` | `data[].id`. Gemini가 `models/` 접두사를 주면 뗀다 |
  | Anthropic | `GET https://api.anthropic.com/v1/models?limit=1000`, `x-api-key`, `anthropic-version: 2023-06-01` | `data[].id`. 머리글은 https://platform.claude.com/docs/en/api/models/list 로 확인하고 보고서에 적는다 |
  | OpenRouter | 키 확인 `GET {base}/key`(Bearer), 목록 `GET {base}/models` | `architecture.output_modalities`에 `text`가 있으면 대화. `pricing.prompt`, `pricing.completion`(토큰당 USD)에 1,000,000을 곱해 `price` |

  401은 `BadKey`. 대화 모델이 하나도 없으면 `Other("이 키로 쓸 수 있는 대화 모델이 없습니다.")`.
- **C-2 용도 나누기** (OpenRouter·Anthropic 제외. id를 소문자로 바꿔 부분 일치, 위에서부터)
  1. Speech: `whisper`, `transcribe`, `realtime`, `audio`, `tts`, `speech`, `orpheus`, `live`
  2. Other: `embed`, `moderation`, `image`, `dall-e`, `imagen`, `veo`, `sora`, `guard`, `safety`, `rerank`, `retriev`, `clip`, `search`, `codex`, `computer-use`, `deep-research`, `starcoder`, `detector`, `pii`, `calibration`, 그리고 OpenAI에서 `-pro`로 끝나는 것
  3. 나머지는 Chat

  Anthropic은 전부 Chat이다. 같은 목록에 날짜 꼬리(`-YYYY-MM-DD`, `-YYYYMMDD`)를 뗀 이름이 있으면 날짜 붙은 것은 숨긴다.
- **C-3 기본 모델**: 대화 목록에서 하나만 `suggested`. ① 정확히 `gpt-5.4-mini` 또는 `openai/gpt-5.4-mini`(지금 쓰는 검증된 모델) ② 없으면 id에 `flash-lite`, `flash`, `haiku`, `mini`, `nano`, `instant`, `8b`, `20b`가 들어간 첫 모델(이 순서로 찾고, 같은 단어 안에서는 id 오름차순 첫 것) ③ 그래도 없으면 없음. 정렬은 suggested가 맨 위, 나머지는 id 오름차순.
- **C-4 시험 호출**: 문장은 고정 `Hello, can you hear me?` 하나만 쓴다(사용자 데이터 금지). Translate는 지금 번역 프롬프트(`target` 언어)로 스트리밍 없이, Reply는 지금 답변 프롬프트로 `stream: true`, `stream_options.include_usage: true`. 추가 필드 사다리 `{"reasoning_effort":"none"}` → `{"reasoning_effort":"minimal"}` → `{"reasoning_effort":"low"}` → `{}`를 차례로 시도한다. 400이고 오류 메시지에 `reasoning` 또는 `effort`가 있으면 다음 칸, 그 밖의 오류는 바로 실패. 성공 조건: 2xx이고 번역 결과(또는 답변 조각)가 비어 있지 않다. 성공한 추가 필드를 `Probe.extra`로 돌려준다. 한 번에 최대 4회 호출. `latency_ms`는 성공한 호출의 요청 시작부터 응답 완료까지.
- **C-5 대화 호출**: 모든 공급자를 `{effective_api_base}/chat/completions`, `Authorization: Bearer`로 부른다(Anthropic도 호환 계층). 요청 본문은 지금과 같고 모델별 추가 필드만 `translate_extra`·`reply_extra`에서 온다.
- **C-6 오류 문구**: 401 → "키가 올바르지 않습니다.", 403 → "이 키로는 이 모델을 쓸 수 없습니다.", 404 → "모델을 찾을 수 없습니다.", 429 → "요청 한도나 잔액을 확인해 주세요.", 연결 실패 → "인터넷 연결을 확인해 주세요.". 그 밖에는 응답 메시지를 `sanitize_message`로 정리해 300자 이내로 붙인다. 어떤 문구에도 키가 들어가지 않는다.
- **C-7 키 전송 범위**: 키는 판별되었거나 사용자가 고른 공급자 주소 한 곳에만 보낸다. 판별이 안 되면 여러 공급자에 차례로 보내 보지 않는다. Custom 주소는 `https://`만 받고, 예외로 `http://localhost`, `http://127.0.0.1`을 받는다.
- **C-8 LlmSwitch**: `replace`는 원자적이다. 호출은 시작할 때 client를 복제해 들고 가므로, 교체 중에 끝나는 호출은 옛 client로 끝난다.
- **C-9 키 찾는 순서**: ① `KeyStore`의 키(공급자가 `config.provider`와 같을 때) ② `config.provider == OpenAi`면 `OPENAI_API_KEY`(프로세스 → `HKCU\Environment`, 지금 동작) ③ 없음. 저장된 키의 공급자가 `config.provider`와 다르면 쓰지 않고 notice "저장된 키의 공급자가 설정과 달라 쓰지 않습니다. 설정 탭에서 다시 골라 주세요."를 낸다.
- **C-10 실제 호출 한도**: 이 PC 키로 목록 조회는 공급자마다 2회까지(OpenAI, OpenRouter, Groq, NVIDIA). 시험 호출은 OpenAI 4회, Groq 4회, OpenRouter 무료 모델 4회, NVIDIA 2회까지. 입력은 C-4 문장만. 키 값을 출력·기록·보고하지 않는다. 보고서에 공급자별 대화·음성·기타 모델 수, 기본 모델, 시험 결과(추가 필드, 시간)를 적는다.

### 4.3 설정 파일 (W7, M1)
- **F-1** `rtt-store`에 `update_config_keys(data_dir, &[(&str, serde_json::Value)]) -> Result<(), StoreError>`. `rtt-session::config::update_tui_config_key`처럼 모르는 키를 보존하고, 임시 파일에 쓴 뒤 바꿔 넣고, 파일이 손상됐거나 JSON 객체가 아니면 쓰지 않고 오류를 낸다. 파일이 없으면 만든다.
- **F-2** Apply가 쓰는 키: `provider`, `translate_model`, `translate_extra`, `reply_model`, `reply_extra`, Custom이면 `api_base`, OpenRouter면 고른 모델의 `prices.<model>`. 키 값은 절대 쓰지 않는다.
- **F-3** 로더: `provider`를 읽고, 없을 때는 3.1의 옛 설정 규칙을 따른다. 잘못된 값이면 기본값과 알림(다른 필드와 같은 방식).

### 4.4 설정 컨트롤러 (W7, M1)
- **SC-1** `rtt-session::SettingsController`가 `SettingsBackend`를 구현한다. 네트워크 일은 작업 스레드 하나에서 한 번에 하나씩 하고, 결과는 `poll`로 나온다. `send`는 막히지 않는다. 진행 중에 새 `SubmitKey`가 오면 이전 결과는 버린다.
- **SC-2** 제출된 키는 Apply나 Cancel 전까지 메모리에만 둔다. 로그·notice·오류 문구에 키가 나오지 않는다.
- **SC-3** Apply 순서: ① 지금 `config.json` 값 기억 → ② F-2 쓰기 → ③ 보류 중인 키가 있으면 `KeyStore.save` → ④ `LlmSwitch.replace(새 client)` → `Applied`. ③이 실패하면 ①의 값으로 되돌리고 `Failed`. 고른 모델이 시험을 통과하지 않았으면 Apply는 `Failed { reason: "먼저 모델 시험을 통과해야 합니다." }`.
- **SC-4** RemoveKey: `KeyStore.delete` → C-9로 다시 찾기(환경 변수가 있으면 그것) → `LlmSwitch.replace` → `Status`.
- **SC-5** 같은 공급자에서 키만 바꾸면 모델 선택은 유지하되, 목록에 없으면 기본 모델(C-3)을 제안한다.

### 4.5 자격 증명·조립 (W9, M1)
- **I-1 자격 증명**: `CredentialKeyStore`는 generic credential, target `RTT/api-key`, UserName = 공급자 code, CredentialBlob = 키 UTF-8, `CRED_PERSIST_LOCAL_MACHINE`. `unsafe`는 자격 증명 모듈에만 두고 블록마다 `// SAFETY:` 주석을 단다.
- **I-2 조립**: 3.4 배선대로. 시작할 때 키가 없으면 지금 notice를 공급자 중립 문구 "API 키가 없습니다. 설정 탭에서 키를 넣으면 번역과 답변 추천을 씁니다. 지금은 받아 적기만 합니다."로 바꾼다.
- **I-3 실기 금지**: 자격 증명 관리자는 왕복 테스트 하나만 허용하고, target을 `RTT/test-<난수>`로 바꿔 쓰고 끝에서 지운다. 그 테스트는 `#[ignore]`로 두고 오케스트레이터가 따로 돌린다.

### 4.6 라이브 캡션 첫 설정 (W9, M1)
- **L-1 판별**: `%SystemRoot%\System32\LiveCaptions.exe`가 없거나 Windows 빌드가 22621 미만이면 `Missing`. `HKCU\Software\Microsoft\LiveCaptions\UI\HasUserConsented`가 DWORD 1이 아니면(값 없음 포함) `NeedsConsent`. 아니면 `Ready`. 빌드는 `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\CurrentBuildNumber`로 읽는다. (이 PC: `HasUserConsented = 1` 확인됨.)
- **L-2 ConsentHelper**: 라이브 캡션이 떠 있지 않으면 보이게 띄운다(숨김·화면 밖 배치 없이). 이미 떠 있으면 띄우지 않고 지켜보기만 한다. `poll`은 500ms 간격 호출을 전제로: 동의 값이 1이 아니면 `WaitingForUser`, 1이지만 자막 글자 요소(UIA, 기존 탐색 재사용)가 아직 없으면 `Preparing`, 둘 다 되면 `Ready`, 프로세스가 사라지면 `Closed`. 제한 시간은 두지 않는다(화면이 경과 시간을 보여 주고 Esc로 그만둔다).
- **L-3** 라이브 캡션의 버튼을 대신 누르지 않는다. 마이크 옵션과 언어 값은 건드리지 않는다.
- **L-4** `finish`는 이 helper가 띄운 경우에만 라이브 캡션을 닫는다. 그 뒤 런타임이 평소처럼 숨겨서 다시 띄운다.
- **L-5** `Missing`이면 이번 실행은 녹음만 모드로 시작한다(`tui.json`에 저장하지 않는다). notice: "이 Windows에는 라이브 캡션이 없습니다(Windows 11 22H2 이상 필요). 녹음과 재생만 쓸 수 있습니다."

### 4.7 엔진 (W9, M1)
- **E-1** 엔진은 번역·답변 요청을 만들기 직전마다 `llm_available.available()`을 읽는다. false면 지금 키가 없을 때와 같이 요청하지 않는다(notice는 한 번만). false → true가 되면 그다음 문장부터 번역한다. 지난 문장을 다시 번역하지 않는다.
- **E-2** 엔진·런타임 안의 "OPENAI_API_KEY가 …" 문구들을 공급자 중립 문구("API 키가 없습니다." 등)로 바꾼다.

### 4.8 화면 (W6, M1)
디자인 원칙은 지금과 같다: 배경·테두리·장식 없음, 지금 고른 줄만 굵게, 보조 정보는 흐리게, 빨강은 오류에만, 좌우 한 칸 여백.

- **U-1 첫 실행 단계**: 2.2 순서로 필요한 단계만 전체 화면으로 보여 준다. 각 화면은 제목 한 줄, 설명 두세 줄, 맨 아래 키 안내 한 줄.
  ```
   라이브 캡션 첫 설정

   화면에 뜬 라이브 캡션 창에서 동의하면 음성 인식 파일을 받습니다(인터넷 필요).
   준비되면 자동으로 이어집니다.

   ⠋ 동의를 기다리는 중 · 0:42            (Preparing이면 "음성 파일을 받는 중")
   Esc 건너뛰기(이번에는 녹음만)
  ```
  ```
   API 키

   번역과 답변 추천에 쓸 API 키를 붙여 넣으세요. 키는 이 PC의 자격 증명 관리자에만 저장됩니다.
   OpenAI · Google Gemini · Anthropic · OpenRouter · Groq · NVIDIA

   키  ●●●●●●●●●●●●…f2a9   OpenAI 키로 보입니다

   Enter 확인   Esc 키 없이 시작(받아 적기만)
  ```
  키 확인 뒤에는 U-3 목록에서 번역 모델을 고른다. 첫 실행에서는 답변 모델도 같은 모델로 두고 두 시험(Translate, Reply)을 이어서 한 뒤 Apply한다. 실패하면 이유를 보이고 목록으로 돌아간다.
- **U-2 키 입력**: 붙여 넣기는 bracketed paste(`Event::Paste`)로 받고, 키 이벤트로 들어오는 글자도 받는다. 화면에는 `●`와 마지막 4글자만 보인다. ASCII가 아닌 글자가 들어오면 버리고 "영문 입력 상태에서 붙여 넣어 주세요."를 흐리게 보인다. `Provider::detect`가 `None`이면 Enter 때 공급자 고르기 줄(←→, 여섯 개와 직접 입력)을 보이고, 직접 입력이면 주소 입력 줄을 하나 더 받는다. 판별된 경우에도 ←→로 바꿀 수 있다. 키 입력 중 Backspace는 마지막 글자를, Ctrl+U는 전부 지운다.
- **U-3 모델 목록**: 고르는 줄 바로 아래에 펼친다.
  ```
   번역 모델  mini_                                    입력해서 거르기
     gpt-5.4-mini        기본      $0.75 / $4.50
     gpt-5.4-nano
     gpt-5-mini
     gpt-4.1-mini
   대화 모델 42개 · 음성 인식 모델 9개는 다국어 2단계에서 씁니다
   ↑↓ 고르기   Enter 시험 후 고르기   Esc 닫기
  ```
  거르기는 대소문자 무시 부분 일치. 요금은 알 때만(입력/출력, 1M 토큰당). Enter를 누르면 그 줄 옆에 스피너와 "시험 중", 성공하면 "시험 0.8초", 실패하면 빨간 한 줄 이유. 목록 높이는 화면에 맞추고 넘치면 스크롤한다.
- **U-4 설정 탭**: 탭 순서 실시간 → 세션 → (재생) → 설정.
  ```
   API
     공급자      OpenAI
     키          …f2a9   자격 증명 관리자          (환경 변수면 "환경 변수 OPENAI_API_KEY")
     번역 모델   gpt-5.4-mini   시험 0.8초
     답변 모델   gpt-5.4-mini

   언어
     듣는 언어   영어(미국)
     번역 언어   한국어

   rtt 0.3.0 · C:\Users\user\Tools\rtt\rtt.exe
   ↑↓ 줄   Enter 바꾸기   Del 키 지우기   Tab 화면
  ```
  공급자·키 줄 Enter → U-2(새 키). 모델 줄 Enter → U-3(그 목적만 시험하고, 성공하면 바로 Apply). 언어 줄은 F10 패널과 같은 명령(`SetCaptionLocale`, `SetTarget`)을 보낸다. Del은 키 줄에서 두 번 눌러야 지운다(세션 삭제와 같은 방식).
- **U-5 상태 줄·비용**: 단가를 모르는 모델이면 비용 자리에 `요금 미상`. 키가 없으면 상태 줄에 `키 없음`을 흐리게.
- **U-6 CLI**: `--version`(B-2). 사용법 문구에 더한다.
- **U-7** 첫 실행 단계와 설정 탭이 열린 동안에도 Ctrl+C는 종료다. 단계 화면에서는 다른 단축키(F2 등)를 무시한다.

## 5. 필수 테스트

계약·LLM·설정 파일·컨트롤러 (W7)
- **K-1** `Provider`: code 왕복(serde 포함), `PRESETS` 길이 6, `detect` 표 전부(`sk-ant-…`→Anthropic, `sk-or-…`→OpenRouter, `gsk_…`→Groq, `AIza…`→Gemini, `nvapi-…`→Nvidia, `sk-proj-…`→OpenAi, `xyz`→None).
- **K-2** `SecretText`·`ApiKey`·`StoredKey`·`SettingsCommand`의 `Debug`에 키가 없다. `last4`.
- **K-3** `effective_api_base`, 옛 `config.json`(`api_base`만 다름) → Custom.
- **C-T1** 목록 파싱: 공급자별 가짜 응답(OpenAI는 이 PC 목록과 같은 모양, Gemini `models/` 접두사, Anthropic 머리글, OpenRouter 요금·모달리티, Groq, NVIDIA)에서 C-2 나누기와 날짜 꼬리 숨기기.
- **C-T2** C-3 기본 모델과 정렬.
- **C-T3** 시험 사다리: `none` 400 → `minimal` 성공, 모두 400 → 실패, 401 → `BadKey` 즉시, 빈 응답 → 실패, 4회 상한.
- **C-T4** C-6 문구. 오류 본문에 키가 들어 있어도 문구에는 없다.
- **C-T5** C-7: Custom `http://example.com` 거부, `http://localhost:1234` 허용. 판별 실패 시 아무 요청도 나가지 않는다.
- **C-T6** `LlmSwitch`: 교체 전후 호출이 각 client로 간다, 없음 → `MissingKey`, `available()`.
- **C-T7** `resolve_key` C-9 세 경우와 notice.
- **F-T1** `update_config_keys`: 모르는 키 보존, 손상 파일 거부, 없는 파일 생성, F-2 키만 쓰고 키 값 없음.
- **SC-T1** Submit → Models(pending) → Choose ×2 → Probed ×2 → Apply → Applied. `KeyStore`·`config.json`·`LlmSwitch`가 바뀐다.
- **SC-T2** 저장 실패 → config 되돌림, `Failed`, `LlmSwitch` 그대로. 시험 안 한 모델로 Apply → `Failed`.
- **SC-T3** RemoveKey → 환경 변수 있음/없음.
- **SC-T4** 진행 중 새 SubmitKey → 이전 결과 버림. `send`가 막히지 않는다(가짜 전송이 2초 걸려도 즉시 돌아온다).
- **B-T1** `scripts/check-imports.ps1`가 릴리스 `rtt.exe`에서 통과(보고서에 import DLL 목록).
- **N-T1** `node --test tests/`: notion에서 가져온 launcher 테스트를 rtt 이름으로, postinstall이 가짜 전역 폴더(임시)에서 `rtt.cmd`·`rtt.ps1`·`rtt`를 `rtt.exe`로 다시 쓰는지, 개발 저장소에서는 아무것도 안 하는지, shim이 잠겨 있어도 설치가 실패하지 않는지.
- **N-T2** `node scripts/sync-version.mjs --check` 통과, 버전을 일부러 어긋나게 하면 실패.
- **N-T3** `scripts/npm-smoke.ps1` 통과(N-6 세 가지). 보고서에 두 tarball 크기와 파일 목록(`npm pack --dry-run`).

자격 증명·라이브 캡션·엔진 (W9)
- **I-T1** (`#[ignore]`) 자격 증명 왕복: 저장 → 읽기 → 지우기 → 없음, 공급자 code 보존.
- **L-T1** `live_captions_availability`: 가짜 레지스트리·파일 조합으로 세 값.
- **L-T2** `ConsentHelper` 상태 전이(가짜 백엔드): 띄운 경우만 닫는다, 이미 떠 있으면 띄우지 않는다, `Closed`.
- **E-T1** 시작할 때 없음 → 중간에 `available()` true → 다음 문장부터 번역, 지난 문장은 그대로.
- **E-T2** 바뀐 문구.

화면 (W6)
- **T-1** 첫 실행 단계 순서와 건너뛰기: 조건이 없으면 그 단계가 안 보인다, Esc 동작, Missing이면 녹음만.
- **T-2** 키 입력: Paste, 글자 입력, 가림 표시, 비ASCII 거르기, 판별 결과 표시, None일 때 공급자 고르기, Custom 주소 줄.
- **T-3** 모델 목록: 거르기, 스크롤, 요금 표시, 기본 표시, 음성 모델 수 줄, 시험 중·성공·실패 표시.
- **T-4** 설정 탭: 탭 순서, 줄 이동, Enter 동작, Del 두 번, 환경 변수 키 표시, 언어 줄이 F10과 같은 명령.
- **T-5** `요금 미상`, `키 없음` 상태 줄. 좁은 폭에서 빠지는 순서는 지금 규칙을 따른다.
- **T-6** CLI `--version` 파싱. 알 수 없는 옵션은 지금처럼 오류.
- **T-7** 단계·설정 화면에서 Ctrl+C 종료, 다른 단축키 무시.

모든 작업자: 기존 테스트 전부 통과(`scripts\check.ps1`). 문자열이 바뀐 기존 테스트는 고치고 보고서에 적는다.

## 6. 단계와 병합 순서
1. **M0** (W7 혼자): 4.1 B-1~B-3, N-1~N-7, 3장 계약, 3.4 자리와 배선, 기계적 수정, K-1~K-3, B-T1, N-T1~N-T3. 오케스트레이터가 검증 후 `main`에 병합한다.
2. **M1** (W7, W9, W6 병렬): 각자 `git merge main`으로 M0을 받고 4.2~4.8. 서로의 경로를 고치지 않는다. 서로의 결과가 필요하면 3장 계약과 가짜 구현으로 테스트한다.
3. **M2** (오케스트레이터)
   - W7 → W9 → W6 순서로 병합, `scripts\check.ps1`, diff 검토, `scripts\check-imports.ps1`, `scripts\npm-smoke.ps1`.
   - **P-O2** (창·소리 없이, 이 PC): 이 PC 키로 OpenAI·OpenRouter·Groq·NVIDIA 목록과 시험 호출(C-10 한도 안), I-T1 자격 증명 왕복, npm 연기 시험.
   - 이 PC 설치본 교체(지금처럼 `C:\Users\user\Tools\rtt\rtt.exe`, 이전 파일은 `_trash`). D-3 결정에 따라 npm 설치로 바꿀 수도 있다.
   - **npm 공개** (사용자 확인 후): `npm pack --dry-run` 목록을 사용자에게 보이고 확인을 받은 뒤 `npm publish ./npm/rtt-win32-x64 --access public` → `npm publish --access public` 순서. 공개 직후 스크래치 prefix에 `npm i -g @bitefoundry/rtt`로 받아 `rtt --version`을 확인한다.
   - **P-O1** (사용자 작업): 다른 PC나 시험용 Windows 계정에서 Node.js가 있는 상태로 `npm i -g @bitefoundry/rtt` → `rtt` → 라이브 캡션 첫 설정 → 키 붙여 넣기 → 실시간 화면까지. 막힌 곳, 누른 횟수, 걸린 시간, SmartScreen 경고 여부를 기록한다.
   - GitHub 릴리스 `v0.3.0`(비공개 저장소, `rtt.exe` 첨부, 설명에 npm 설치법), 부산물 정리.

## 7. 인수 기준
- `scripts\check.ps1` 통과, 5장 테스트가 모두 있고 통과한다.
- 릴리스 `rtt.exe`가 `scripts\check-imports.ps1`을 통과하고 `rtt --version`이 `rtt 0.3.0`이다.
- `scripts\npm-smoke.ps1` 통과: npm으로 설치한 `rtt`가 Node 없이 `rtt.exe`로 바로 실행된다.
- 이 PC의 지금 동작이 바뀌지 않는다: `OPENAI_API_KEY`로 `gpt-5.4-mini` 번역, 라이브 캡션 첫 설정 단계 없음, 키 단계 없음.
- 키와 모델을 설정 탭에서 바꾸면 재시작 없이 다음 문장부터 새 모델로 번역한다.
- 키가 로그(`rtt.log`), `config.json`, `tui.json`, 보고서, 화면, npm 패키지 어디에도 나오지 않는다(마지막 4글자 제외).
- npm 패키지에 `README.md`, `LICENSE`, `bin/rtt.js`, `scripts/postinstall.mjs`, `package.json`(루트)과 `bin/rtt.exe`, `LICENSE`, `package.json`(플랫폼) 외의 파일이 없다.
- P-O1: 받은 사람이 하는 일이 `npm i -g @bitefoundry/rtt`, `rtt`, 라이브 캡션 동의, 키 붙여 넣기와 모델 Enter뿐이다.

## 8. 정해 둔 것과 이유
- **npm 배포**: 사용자가 이미 `@bitefoundry` 패키지를 같은 구조로 배포하고 있어서 설치·업데이트 방법이 같고, 검증된 스크립트를 그대로 쓴다. PATH와 제거를 npm이 맡아서 rtt에 Windows 설치 코드가 필요 없다. `postinstall`이 shim을 `rtt.exe`로 바로 연결해서 Node 프로세스가 남지 않는다.
- **이 PC에서 공개**: 플랫폼이 `win32-x64` 하나이고 이 PC가 이미 `@bitefoundry` 계정으로 로그인되어 있어, GitHub Actions(비공개 저장소의 Windows 실행 시간) 없이 이 PC에서 빌드한 파일을 올린다.
- **런타임 내장은 유지**: Node.js가 있는 PC라도 Visual C++ 런타임이 있다는 보장은 없다.
- **키는 자격 증명 관리자**: 사용자별로 암호화되어 저장되고, 환경 변수와 달리 다른 프로그램의 환경에 퍼지지 않는다. 이미 쓰는 `windows` crate로 되므로 새 의존성이 없다.
- **OpenAI 호환 호출 하나로 통일**: 여섯 공급자 모두 Chat Completions 호환 주소가 있어(Anthropic·Gemini는 문서 확인) 지금 클라이언트를 그대로 쓴다. 공급자마다 다른 것은 목록 조회와 추가 필드뿐이다.
- **시험 호출 사다리**: 모델마다 `reasoning_effort`가 받는 값이 달라서(OpenAI 신형은 `none`, 옛 모델은 필드 자체를 거부, Gemini 3·4는 `none` 불가, Anthropic은 무시) 표로 관리하지 않고 실제로 보내 보고 되는 조합을 저장한다.
- **접두사로만 공급자 판별**: 판별이 안 될 때 여러 회사 서버에 키를 보내 보면 키가 엉뚱한 곳에 남는다.
- **첫 실행 단계는 런타임 시작 전**: 라이브 캡션 첫 동의는 창이 보여야 하므로, 평소처럼 숨겨서 띄우기 전에 끝낸다. 숨김 로직(오프스크린, P1b)은 건드리지 않는다.
- **설정 탭 추가, F10 유지**: 방송 중에 언어만 빨리 바꾸는 F10은 그대로 두고, 자주 안 바꾸는 키·모델은 탭에 둔다.

## 9. 사용자에게 필요한 것
- **D-1 지원 공급자**: OpenAI, Google Gemini, Anthropic, OpenRouter, Groq, NVIDIA와 직접 입력.
- **D-2 패키지 라이선스**: MIT로 결정(2026-11-26). 다른 `@bitefoundry` 패키지와 같은 문구다.
- **D-3 이 PC의 설치 방식**: npm 설치로 결정(2026-11-26). `C:\Users\user\Tools\rtt`는 PATH에서 빼고 비운다.
- **npm 공개 확인**: M2에서 올라갈 파일 목록을 보여 드리고 확인을 받은 뒤 공개한다.
- **P-O1**: Node.js가 있는 다른 PC나 시험용 Windows 사용자 계정에서 10분 정도 시험.
- 선택: Gemini·Anthropic 키를 주시면 그 두 공급자도 실제 호출로 확인한다.


## 10. 0.3.1 단일 패키지 (FIX2)

0.3.0을 공개한 뒤 확인한 것: npm 11.17은 레지스트리에서 받은 패키지의 설치 스크립트(`postinstall`)를 `--allow-scripts` 없이는 실행하지 않는다. 그러면 `rtt`가 `bin/rtt.js`(Node)를 거쳐 실행된다. 반면 `bin`이 `.exe`를 직접 가리키면 npm의 shim이 그 exe를 바로 부른다(오케스트레이터가 시험용 패키지로 확인: `rtt.cmd`·`rtt.ps1` 모두 exe 직접 호출, Node 없음). rtt는 Windows x64 전용이므로 패키지를 하나로 합치고 설치 스크립트를 없앤다. 이 장은 4.1의 N-2·N-4·N-5·N-6과 7장의 npm 파일 목록 기준을 대신한다.

### 10.1 규칙 (W7)
- **S-1 패키지 하나**: `@bitefoundry/rtt` 0.3.1만 만든다. `package.json`:
  - `"bin": { "rtt": "bin/rtt.exe" }`
  - `"files": ["bin/rtt.exe", "README.md", "LICENSE"]`
  - `scripts`에 `preinstall`·`install`·`postinstall`·`prepare`가 없다(개발용 `sync-version`, `build:npm`은 둬도 된다).
  - `optionalDependencies`가 없다. `os`, `cpu`, `engines`, `license: MIT`, `description`은 그대로.
- **S-2 지울 것**: `bin/rtt.js`, `scripts/postinstall.mjs`, `npm/rtt-win32-x64/`, `.gitignore`의 `npm/rtt-win32-x64/...` 두 줄. `.gitignore`에 `bin/rtt.exe`를 넣는다.
- **S-3 빌드 스크립트**: `build-npm.mjs`는 `scripts/check-imports.ps1`을 통과한 `target/release/rtt.exe`를 저장소 루트의 `bin/rtt.exe`로 복사하고, 루트 `LICENSE`는 그대로 쓴다.
- **S-4 버전**: `[workspace.package] version`을 0.3.1로 올리고 `sync-version.mjs`는 루트 `package.json` 하나만 맞춘다(`npm/`이 없어도 된다, CRLF 허용 유지). `rtt --version`은 `rtt 0.3.1`. Rust 코드는 버전 말고 바꾸지 않는다.
- **S-5 연기 시험** `scripts/npm-smoke.ps1`: 실제 npm 전역 폴더는 건드리지 않고 스크래치 `npm_config_prefix`·`npm_config_cache`만 쓴다.
  - ① 루트 tarball 하나를 `npm pack`해서 오프라인으로 전역 설치한다.
  - ② `rtt.cmd`·`rtt.ps1`·`rtt` shim이 `bin\rtt.exe`를 바로 부르고 `node`·`rtt.js`를 언급하지 않는다.
  - ③ `rtt.cmd --version`과 `rtt.ps1 --version`이 `rtt 0.3.1`, PATH에서 Node를 뺀 상태에서도 같다.
  - ④ tarball 안 `package.json`에 설치 스크립트가 없다.
  - ⑤ 업그레이드: 다른 스크래치 prefix에 레지스트리의 `@bitefoundry/rtt@0.3.0`을 `--allow-scripts=@bitefoundry/rtt`로 설치한 뒤(이 PC와 같은 상태), 0.3.1 tarball을 그 위에 설치한다. shim이 exe를 바로 부르고 `--version`이 `rtt 0.3.1`이며 `@bitefoundry/rtt-win32-x64`가 남지 않는다. 레지스트리는 읽기만 한다.
  - 끝에서 스크래치 폴더를 지운다.
- **S-6 README**: 설치는 `npm i -g @bitefoundry/rtt`(옵션 없음). 업데이트 전에 `rtt`를 닫으라는 한 줄을 넣는다(실행 중인 exe는 Windows가 잠근다). Node.js는 설치·업데이트에만 쓰인다고 적는다.
- **S-7 공개 금지**: `npm publish`, `npm deprecate`, `npm login`, `npm access`를 하지 않는다. 공개와 `@bitefoundry/rtt-win32-x64` 폐기 표시는 오케스트레이터가 한다.

### 10.2 테스트
- **S-T1** `node --test tests/`: `package.json` 모양(S-1), `build-npm.mjs`의 복사 대상이 `bin/rtt.exe`, `sync-version --check`가 루트 하나로 통과하고 어긋나면 실패, CRLF 매니페스트 통과. 지운 postinstall 테스트는 함께 지운다.
- **S-T2** `scripts/npm-smoke.ps1` 통과(S-5 ①~⑤). 보고서에 tarball 크기와 `npm pack --dry-run` 파일 목록.
- **S-T3** `scripts/check.ps1` 통과.

### 10.3 오케스트레이터
검증 후 `main`에 병합 → `npm publish --access public`(파일: `LICENSE`, `README.md`, `bin/rtt.exe`, `package.json`) → 레지스트리에서 스크래치 설치로 확인 → `npm deprecate @bitefoundry/rtt-win32-x64` → 이 PC `npm i -g @bitefoundry/rtt@0.3.1` → push, GitHub 릴리스 `v0.3.1`, 부산물 정리.
