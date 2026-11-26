# RTT 언어 선택 구현 계획서 (lang-plan)

대상: 터미널 앱(crate `rtt-tui`, 이번 작업부터 실행 파일 이름 `rtt`). 창 버전 `rtt`(crate `rtt-ui`, `rtt-app`)는 이 작업에서 없앤다.
작업자: W7(계약, 창 버전 제거, LLM, 세션), W9(자막, 게이트, 엔진), W6(화면). 오케스트레이터는 검증, 병합, 실기 시험, 설치, 릴리스를 맡는다.
문서끼리 다르면 이 문서의 3장(계약)과 4장(규칙)이 우선한다. 여기 없는 것은 `docs/mic-plan.md`, `docs/live-clear-plan.md`, `docs/session-plan.md`, `docs/tasks/COMMON.md` 순서로 따른다. COMMON.md의 소유표는 이 문서 2.1이 대신한다.

## 1. 목표와 범위

배경(2026-11-26 사용자 결정)
- 창 버전은 쓰지 않는다. 앞으로 TUI만 진행한다.
- 모바일·프롬프터보다 다국어가 먼저다. 최종 목표는 들어오는 말의 언어를 자동으로 감지해 원하는 언어로 번역하는 것이다. 라이브 캡션은 자동 감지를 못 하므로 그것은 2단계(클라우드 음성 인식 비교 측정 후 별도 계획)로 미룬다. 이번 1단계는 손으로 고르는 다국어다.

### 1.1 넣는 것
1. **듣는 언어 선택**: 라이브 캡션이 받아 적는 언어를 `rtt-tui` 안에서 바꾼다. 라이브 캡션이 지원하는 21개 지역 설정 중 이 PC에 음성 언어팩이 있는 것만 고를 수 있다.
2. **번역 언어 선택**: 지금 한국어로 고정된 번역 언어(답변 해설 포함)를 14개 중에서 고른다. 고른 값은 저장되어 다음 실행에도 쓴다.
3. **프롬프트 일반화**: 번역·답변 프롬프트에서 영어·한국어 고정을 없앤다. 답변은 대화 언어로 쓰고, 해설은 번역 언어로 단다.
4. **같은 언어면 번역하지 않음**: 듣는 언어와 번역 언어가 같으면 번역 호출을 하지 않는다. 답변은 해설 없이 대화 언어로만 낸다.
5. **문장마다 언어 기록**: 각 문장을 어느 언어로 받아 적었는지 기록 파일과 세션 `transcript.jsonl`에 남긴다. 화면에는 보이지 않는다. 2단계(문장마다 자동 감지)와 "나중에 번역하기"의 바탕이다.
6. **창 버전 제거**: `rtt-ui`, `rtt-app`, Slint 의존성, 창 전용 코드와 문서를 정리한다.
7. **실행 파일 이름 `rtt`**: 터미널 앱의 실행 파일 이름을 `rtt-tui`에서 `rtt`로 바꾼다(2026-11-26 사용자 결정). crate 이름과 폴더(`crates/rtt-tui`)는 그대로 둔다.

### 1.2 넣지 않는 것
- 자동 언어 감지, 클라우드 음성 인식(2단계).
- 언어팩 설치 자동화. 없는 언어는 안내 문구만 보인다.
- 화면 문구의 다국어화. 화면은 계속 한국어다.
- 이미 번역된 문장을 새 언어로 다시 번역하기.
- 라이브 캡션 자체 번역 기능(Copilot+ PC 전용이라 이 PC에서 안 됨).
- 내 말(마이크) 번역 규칙 변경. 지금처럼 `translate_me = false`면 번역하지 않는다.
- 로그 target 이름 `rtt_app::*`, 단일 실행 잠금 이름, 데이터 폴더(`%LOCALAPPDATA%\RTT`) 변경.

### 1.3 알려진 제약
- 라이브 캡션은 한 번에 한 언어만 받아 적는다. 고른 언어와 다른 말은 엉뚱한 글자로 나오거나 빠진다.
- 라이브 캡션 언어는 등록부 `HKCU\Software\Microsoft\LiveCaptions\UI\CaptionLanguage`(REG_SZ, 예: `en-US`)에 저장된다. 켤 때만 읽는 것으로 보고, 바꿀 때는 껐다 켠다. 이 가정은 P-L1(4.6)에서 확인한다.
- 껐다 켜는 동안(목표 5초 이내) 들어온 말은 놓치고, 말하던 문장은 끊긴 채로 끝날 수 있다.
- 라이브 캡션의 "마이크 오디오 포함" 옵션은 켤 때마다 꺼진다. 마이크 전사 중이었다면 다시 켠다(기존 CAP-2 경로).
- 사용자가 직접 켠 라이브 캡션(rtt가 띄우지 않은 것)은 끄지 않는다. 이때는 등록부만 바꾸고 "라이브 캡션을 껐다 켜면 바뀝니다"라고 알린다.
- 언어팩 설치 여부는 등록부 `HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages` 아래 `MicrosoftWindows.Speech.<태그>.1_…` 키로 판단한다(이 PC: `en-US`, `ko-KR`). 관리자 권한이 필요 없다.

## 2. 구조

### 2.1 crate와 소유

| 경로 | M0 (W7 혼자) | M1 (병렬) |
|---|---|---|
| 루트 `Cargo.toml`, `Cargo.lock`, `scripts/`, 루트 문서, `docs/archive/` | W7 | 새 의존성이 필요하면 `question` |
| `crates/rtt-core`, `crates/rtt-session-core` | W7 (3장 계약) | 고정. 바꿔야 하면 `question` |
| `crates/rtt-llm`, `crates/rtt-session`, `crates/rtt-testkit` | W7 (기계적) | W7 |
| `crates/rtt-captions`, `crates/rtt-pipeline`, `crates/rtt-runtime`, `crates/rtt-store`, `probes/lc-lang/` | W7 (기계적, 3.4 자리와 배선) | W9 |
| `crates/rtt-tui`, `crates/rtt-uicommon` | W7 (기계적, 3.4 배선) | W6 |
| `crates/rtt-ui`, `crates/rtt-app` | W7이 삭제 | — |

"기계적"은 새 계약에 맞춰 컴파일되게만 고치고 동작은 지금 그대로 두는 것이다(듣는 언어 영어, 번역 한국어). M1은 M0이 `main`에 병합된 뒤 시작한다.

### 2.2 흐름

```
F10 패널(rtt-tui) ── SessionCommand::SetCaptionLocale / SetTarget ──▶ SessionController(rtt-session)
                                                                        │ tui.json target_language 저장
                                                                        ▼
                                  EngineGate (SharedEngineGate, rtt-runtime)
      CaptionLocaleSwitch.desired ──▶ LiveCaptionsSource(rtt-captions): 등록부 쓰기, rtt가 띄운 것만 껐다 켜기
                                  ◀── state: Set / Applying / NeedsRestart / Failed
      LanguageView.current() ──▶ PipelineEngine(rtt-pipeline): 요청마다 source·target, 같은 언어면 번역 안 함
SessionController가 상태 변화를 폴링 ──▶ SessionUpdate::Languages ──▶ 상태 줄, F10 패널
```

## 3. 계약

### 3.1 `rtt-core` (`CONTRACT_VERSION` 3 → 4)

새 모듈 `lang.rs`. 두 enum 모두 `Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize`이고, serde 값은 아래 표의 code·tag 문자열이다.

```rust
pub enum Lang { En, Ko, Ja, ZhHans, ZhHant, Fr, De, Es, Pt, It, Da, Vi, Id, Ru }

impl Lang {
    pub const ALL: [Lang; 14];                       // 아래 표 순서
    pub fn code(self) -> &'static str;               // serde 값과 같다
    pub fn from_code(s: &str) -> Option<Lang>;       // 대소문자 무시, '_'는 '-'로 본다
    pub fn english_name(self) -> &'static str;       // 프롬프트용
    pub fn label(self) -> &'static str;              // 화면용
    pub fn style_hint(self) -> Option<&'static str>; // 번역·해설 말투 지시
    pub fn dense(self) -> bool;                      // 글자당 정보가 많은 문자
}

pub enum CaptionLocale {
    EnUs, EnGb, EnAu, EnCa, EnIn, EnIe, EnNz, ZhCn, ZhHk, ZhTw,
    FrFr, FrCa, PtBr, PtPt, EsEs, EsMx, KoKr, JaJp, DeDe, ItIt, DaDk,
}

impl CaptionLocale {
    pub const ALL: [CaptionLocale; 21];              // 아래 표 순서
    pub fn tag(self) -> &'static str;                // 등록부 값, serde 값과 같다
    pub fn from_tag(s: &str) -> Option<Self>;        // 대소문자 무시
    pub fn lang(self) -> Lang;
    pub fn label(self) -> &'static str;              // 화면용
}
```

`Lang` 표

| 값 | code | english_name | label | style_hint | dense |
|---|---|---|---|---|---|
| En | `en` | English | 영어 | — | 아니오 |
| Ko | `ko` | Korean | 한국어 | `Use casual 반말 consistently.` | 예 |
| Ja | `ja` | Japanese | 일본어 | — | 예 |
| ZhHans | `zh-Hans` | Simplified Chinese | 중국어(간체) | — | 예 |
| ZhHant | `zh-Hant` | Traditional Chinese | 중국어(번체) | — | 예 |
| Fr | `fr` | French | 프랑스어 | — | 아니오 |
| De | `de` | German | 독일어 | — | 아니오 |
| Es | `es` | Spanish | 스페인어 | — | 아니오 |
| Pt | `pt` | Portuguese | 포르투갈어 | — | 아니오 |
| It | `it` | Italian | 이탈리아어 | — | 아니오 |
| Da | `da` | Danish | 덴마크어 | — | 아니오 |
| Vi | `vi` | Vietnamese | 베트남어 | — | 아니오 |
| Id | `id` | Indonesian | 인도네시아어 | — | 아니오 |
| Ru | `ru` | Russian | 러시아어 | — | 아니오 |

`CaptionLocale` 표 (표 순서 = `ALL` 순서: 왼쪽 열 위에서 아래, 이어서 오른쪽 열)

| tag | lang | label | tag | lang | label |
|---|---|---|---|---|---|
| `en-US` | En | 영어(미국) | `fr-FR` | Fr | 프랑스어(프랑스) |
| `en-GB` | En | 영어(영국) | `fr-CA` | Fr | 프랑스어(캐나다) |
| `en-AU` | En | 영어(호주) | `pt-BR` | Pt | 포르투갈어(브라질) |
| `en-CA` | En | 영어(캐나다) | `pt-PT` | Pt | 포르투갈어(포르투갈) |
| `en-IN` | En | 영어(인도) | `es-ES` | Es | 스페인어(스페인) |
| `en-IE` | En | 영어(아일랜드) | `es-MX` | Es | 스페인어(멕시코) |
| `en-NZ` | En | 영어(뉴질랜드) | `ko-KR` | Ko | 한국어 |
| `zh-CN` | ZhHans | 중국어(간체) | `ja-JP` | Ja | 일본어 |
| `zh-HK` | ZhHant | 중국어(홍콩) | `de-DE` | De | 독일어 |
| `zh-TW` | ZhHant | 중국어(대만) | `it-IT` | It | 이탈리아어 |
| | | | `da-DK` | Da | 덴마크어 |

중국어 세 태그가 라이브 캡션 등록부 값과 정확히 같은지는 이 PC에 언어팩이 없어 확인하지 못했다. 다르게 확인되면 tag 문자열만 고치고 enum 이름은 그대로 둔다.

엔진이 읽는 언어 설정:

```rust
/// Languages the pipeline uses when it builds a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageSettings {
    /// Language Live Captions is recognizing now; `None` while unknown or changing.
    pub heard: Option<Lang>,
    /// Translation and reply-gloss language.
    pub target: Lang,
}
impl LanguageSettings {
    /// `heard == Some(target)`.
    pub fn same_language(&self) -> bool;
}
impl Default for LanguageSettings { /* heard: Some(Lang::En), target: Lang::Ko */ }

/// Read side of the current language settings. Callable from any thread; never blocks long.
pub trait LanguageView: Send + Sync {
    fn current(&self) -> LanguageSettings;
}

/// A fixed [`LanguageView`] for tests and defaults.
pub struct FixedLanguages(pub LanguageSettings);
impl LanguageView for FixedLanguages { /* returns self.0 */ }
```

LLM 계약(`llm.rs`). 필드 이름에서 en·ko를 없앤다.

```rust
pub struct TranslateRequest {
    pub id: SentenceId,
    pub text: String,
    pub context: Vec<ContextPair>,
    /// Language the sentence was heard in; `None` lets the model detect it.
    pub source: Option<Lang>,
    /// Language to translate into.
    pub target: Lang,
}

pub struct ReplyRequest {
    pub lines: Vec<String>,
    /// Conversation language; replies are written in it. `None` = the transcript's own language.
    pub conversation: Option<Lang>,
    /// Language of the glosses (translations of the target sentence and of each reply).
    pub gloss: Lang,
}

pub struct ReplyPair {
    /// Suggested reply in the conversation language.
    pub text: String,
    /// Its translation into the gloss language; `None` when no gloss was requested.
    pub gloss: Option<String>,
}

pub struct ReplySet {
    /// The last sentence the replies answer, in the conversation language (without `▶`).
    pub target_text: String,
    /// Its translation into the gloss language; `None` when no gloss was requested.
    pub target_gloss: Option<String>,
    pub replies: Vec<ReplyPair>,
}
```

"해설을 요청하지 않은 경우"는 `conversation == Some(gloss)`일 때다.

`LogEntry`에 필드 하나를 더한다.

```rust
    /// Language the sentence was heard in (the `heard` value when the sentence first
    /// appeared); `None` if unknown. Stored, not displayed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lang: Option<Lang>,
```

`source`, `translation`, `ContextPair`의 문서 주석에서 English·Korean을 "원문"·"번역" 뜻으로 고친다. `UiCommand`, `UiUpdate`는 바꾸지 않는다.

### 3.2 `rtt-session-core` (`SESSION_CONTRACT_VERSION` 2 → 3)

```rust
/// Applied state of the Live Captions recognition language.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CaptionLocaleState {
    /// Not read yet.
    Unknown,
    /// Live Captions uses (or will use on its next start) this language.
    Set(CaptionLocale),
    /// Restarting Live Captions to switch to `to`.
    Applying { to: CaptionLocale },
    /// Saved, but the running Live Captions was not started by RTT; applies when the user restarts it.
    NeedsRestart { to: CaptionLocale },
    /// Switching failed; `reason` is user-facing Korean.
    Failed { to: CaptionLocale, reason: String },
}

/// Shared desired/applied caption language, used like [`MicCaptionsSwitch`]:
/// the gate writes `desired`, the caption source writes `state`.
pub struct CaptionLocaleSwitch { /* desired: Mutex<Option<CaptionLocale>>, state: Mutex<CaptionLocaleState> */ }
impl CaptionLocaleSwitch {
    pub fn new(initial: CaptionLocaleState) -> Self;
    pub fn request(&self, locale: CaptionLocale);
    pub fn desired(&self) -> Option<CaptionLocale>;
    pub fn set_state(&self, state: CaptionLocaleState);
    pub fn state(&self) -> CaptionLocaleState;
}

/// Language status pushed to the UI.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageStatus {
    pub caption: CaptionLocaleState,
    /// Caption locales with an installed speech pack, in `CaptionLocale::ALL` order.
    pub installed: Vec<CaptionLocale>,
    pub target: Lang,
}
```

더하는 것
- `SessionCommand::SetCaptionLocale(CaptionLocale)`, `SessionCommand::SetTarget(Lang)`
- `SessionUpdate::Languages(LanguageStatus)`. `SessionBackend::snapshot()`에 포함한다.
- `EngineGate`에 네 메서드:
  ```rust
  fn request_caption_locale(&self, locale: CaptionLocale);
  fn caption_locale_state(&self) -> CaptionLocaleState;
  fn set_target_language(&self, lang: Lang);
  fn target_language(&self) -> Lang;
  ```
- `TranscriptLine.lang: Option<Lang>`(`#[serde(default, skip_serializing_if = "Option::is_none")]`). `LogEntry.lang`을 그대로 옮긴다.

### 3.3 `rtt-session` (M0에 자리, M1에 동작)
- `TuiConfig.target_language: Lang`(`#[serde(default)]`, 기본 `Ko`). 다른 필드처럼 값이 잘못되면 기본값과 알림.
- `SessionControllerConfig`에 `installed_caption_locales: Vec<CaptionLocale>`, `target_language: Lang`. `from_tui_config`가 `target_language`를 채우고, 설치 목록은 러너가 넣는다.

### 3.4 M0에 자리와 배선만 만드는 것 (M1 담당자가 동작을 채운다)
- `rtt-captions`: `pub fn current_caption_locale() -> Option<CaptionLocale>`, `pub fn installed_caption_locales() -> Vec<CaptionLocale>`, `LiveCaptionsSource::with_locale_switch(self, Arc<CaptionLocaleSwitch>) -> Self`. M0 구현은 각각 `Some(EnUs)`, `vec![EnUs]`, 저장만.
- `rtt-runtime`: `SharedEngineGate`가 새 `EngineGate` 메서드를 값 저장으로 구현하고, `pub fn language_view(&self) -> Arc<dyn LanguageView>`(M0: 고정 영어 → 한국어)와 `pub fn locale_switch(&self) -> Arc<CaptionLocaleSwitch>`를 제공한다.
- `rtt-pipeline`: `PipelineDeps.languages: Arc<dyn LanguageView>`. M0에서는 받기만 하고 요청에는 `source: Some(En)`, `target: Ko`, `conversation: Some(En)`, `gloss: Ko`를 넣는다.
- **배선**: TUI 조립 경로(`AssembledRuntime::start_gated`와 `rtt-tui` 러너)가 `installed_caption_locales()`를 `SessionControllerConfig`에, `gate.language_view()`를 `PipelineDeps.languages`에, `gate.locale_switch()`를 `LiveCaptionsSource::with_locale_switch`에 연결한다. 시그니처를 어떻게 바꿨는지 M0 보고서 맨 위에 적는다. M1에서는 배선을 바꾸지 않는다(바꿔야 하면 `question`).
- `rtt-llm`: 새 필드 이름에 맞춰 파서만 고친다. 프롬프트는 M1.
- `rtt-tui`, `rtt-uicommon`: 새 필드 이름, `SessionUpdate::Languages`는 무시하는 match arm만.

## 4. 규칙

### 4.1 창 버전 제거와 실행 파일 이름 (W7, M0)
- **R-1** `crates/rtt-ui`, `crates/rtt-app`를 지우고 워크스페이스 의존성에서 `slint`, `slint-build`, `rtt-ui`, `rtt-app`을 뺀다. `Cargo.lock`은 cargo가 다시 쓴 그대로 커밋한다.
- **R-2** `rtt-runtime`의 창 전용 경로(`AssembledRuntime::start`와 그것만 쓰는 코드)를 지운다. 그 경로로 공통 동작을 확인하던 테스트는 `start_gated`로 옮기고, 창 동작만 확인하던 테스트는 지운다. 지운 테스트 이름을 보고서에 적는다.
- **R-3** `rtt-uicommon`은 남긴다. 창 버전만 쓰던 항목이 있으면 지우고 보고서에 적는다.
- **R-4** 문서: `DESIGN.md`, `PRODUCT.md`, `docs/ui-improvement-plan.md`, `docs/reference/ui-r4/`를 `git mv`로 `docs/archive/gui/` 아래로 옮긴다. `docs/implementation-plan.md` 맨 위에 "창 버전(`rtt-ui`, `rtt-app`)은 2026-11-26에 제거됨. 5~7장 계약은 현재 코드 기준으로 계속 유효하고, 창 UI 절은 기록으로만 남긴다"는 단락을 넣는다.
- **R-5** "window app"을 언급하는 문서 주석(`Speaker`, `LogEntry.speaker` 등)을 고친다.
- **R-6** 1.2의 이름들(로그 target, 잠금, 데이터 폴더)은 바꾸지 않는다.
- **R-8 실행 파일 이름**: `crates/rtt-tui/Cargo.toml`의 `[[bin]] name`을 `rtt`로 바꾼다(패키지 이름 `rtt-tui`는 그대로). 사용법·오류 문구·문서 주석의 명령 이름 `rtt-tui`를 `rtt`로 바꾼다(`rtt play <file>` 포함). 테스트의 `CARGO_BIN_EXE_rtt-tui`는 `CARGO_BIN_EXE_rtt`로. `main.rs` 머리 주석처럼 창 버전 `rtt`와 잠금을 같이 쓴다는 설명은 지운다. 로그 target `rtt_tui`와 단일 실행 잠금 이름은 그대로 둔다.
- **R-7** M0 끝에 `cargo build --release -p rtt-tui`와 `scripts\check.ps1`이 통과하고, 테스트 수 변화(전·후, 지운 것)를 보고한다.

### 4.2 LLM (W7, M1)
- **L-1 번역 프롬프트**: `TranslateRequest`의 `source`, `target`으로 시스템 프롬프트를 만든다.
  - "casual English voice chat"을 "casual voice chat"으로 바꾼다.
  - `source`가 있으면 `The speech is in <source.english_name>.`을 넣는다. 없으면 원문 언어를 말하지 않는다.
  - "into natural spoken Korean"은 `into natural spoken <target.english_name>`.
  - `target.style_hint()`가 있으면 그 문장을 넣는다(한국어면 지금의 반말 지시).
  - 나머지 지시(한 줄, 끊긴 말을 채우거나 설명하지 않기, 고유명사·용어 유지, 🔤 제거, 번역만 출력)는 그대로 둔다. "Keep … in English"는 "in their original form"으로.
- **L-2 답변 프롬프트**: `conversation`, `gloss`로 만든다.
  - 첫 문장: `You help a <gloss.english_name> speaker join a casual voice chat`, `conversation`이 있으면 뒤에 ` held in <conversation.english_name>`.
  - 해설이 있을 때(`conversation != Some(gloss)`): 지금의 8줄 형식. "in English"는 대화 언어로, "Korean translation … in casual 반말"은 `<gloss> translation`과 style_hint로.
  - 해설이 없을 때: 4줄 형식 — `▶ <마지막 문장>`, 답변 1, 답변 2, 답변 3.
  - "If nothing intelligible was said, say so in one Korean line"은 gloss 언어로.
  - `conversation`이 `None`이면 대화 언어 자리에 "the language of the transcript"를 쓴다.
- **L-3 파서**: `parse_reply(raw: &str, glossed: bool) -> Option<ReplySet>`.
  - `glossed = true`: 지금 규칙 그대로(1줄 대상, 2줄 해설, 이후 두 줄씩 한 쌍). `target_gloss`·`gloss`는 `Some`.
  - `glossed = false`: 1줄 대상, 이후 한 줄이 답변 하나. `target_gloss`·`gloss`는 `None`.
  - 라벨 제거 규칙은 둘 다 같다. 답변이 하나도 없으면 `None`.
- **L-4** en → ko일 때 렌더된 두 프롬프트는 지금 프롬프트의 지시를 하나도 빠뜨리지 않는다(L-T1).
- **L-5** 실제 OpenAI 호출은 8회까지 허용한다. 입력은 직접 지은 문장만 쓴다(자막 기록 사용 금지). 보고서에 입력, 출력, 비용 추정을 적는다.

### 4.3 세션 (W7, M1)
- **S-L1** `SetTarget(lang)`: `gate.set_target_language(lang)`, `tui.json`의 `target_language`를 `update_tui_config_key`로 저장, `Languages` 업데이트.
- **S-L2** `SetCaptionLocale(loc)`: `installed`에 없으면 `Error("<label> 음성 언어팩이 이 PC에 없습니다")`만 보내고 게이트는 건드리지 않는다. 있으면 `gate.request_caption_locale(loc)` 후 `Languages`.
- **S-L3** 마이크 상태를 폴링하는 곳(`poll_mic_captions_state`)과 같은 시점에 `gate.caption_locale_state()`를 폴링하고, 바뀌었을 때만 `Languages`를 보낸다.
- **S-L4** `on_ui_update`에서 `TranscriptLine.lang`을 `LogEntry.lang`에서 옮긴다.
- **S-L5** 시작할 때 `gate.set_target_language(config.target_language)`.

### 4.4 자막 (W9, M1)
- **C-L1** `current_caption_locale()`: 등록부 `HKCU\Software\Microsoft\LiveCaptions\UI\CaptionLanguage`를 읽는다. 없거나 모르는 값이면 `None`(로그만).
- **C-L2** `installed_caption_locales()`: 1.3의 Packages 키 아래에서 이름이 `MicrosoftWindows.Speech.<tag>.1_`로 시작하는 하위 키를 찾아 `CaptionLocale::ALL` 순서로 돌려준다. `current_caption_locale()` 값이 목록에 없으면 넣는다. 읽기에 실패하면 현재 값 하나(없으면 빈 목록)와 로그.
- **C-L3** 등록부 읽기·쓰기는 trait 뒤에 둔다. 테스트는 가짜만 쓰고 실제 등록부를 쓰지 않는다.
- **C-L4** 소스는 연결될 때 `Set(현재 등록부 값)`을 쓴다. 폴링 중 `desired`가 현재 값과 다르면:
  - rtt가 띄운 라이브 캡션: `Applying{to}` → 라이브 캡션을 닫는다 → 등록부에 쓴다 → 기존 재연결 경로로 다시 띄운다 → 연결되고 등록부 값이 `to`면 `Set(to)`. 10초 안에 안 되면 `Failed`.
  - 사용자가 띄운 라이브 캡션: 등록부만 쓰고 `NeedsRestart{to}`. 닫지 않는다.
  - 등록부 쓰기 실패: `Failed`.
  - 반드시 닫은 다음에 쓴다(라이브 캡션이 꺼질 때 자기 값을 다시 쓸 수 있다).
- **C-L5** 다시 띄울 때 숨김은 지금 경로(Offscreen + P1b)를 그대로 쓴다. 새 창 처리 코드를 만들지 않는다.
- **C-L6** 다시 띄운 뒤 마이크 전사가 요청돼 있으면 CAP-2(`on_connected`)가 마이크 옵션을 다시 켠다.
- **C-L7** 다시 띄운 뒤 라이브 캡션 창에 남은 이전 줄이 새 문장으로 나오면 안 된다(시작 기준 처리를 재사용). 말하던 문장은 지금의 연결 끊김 경로대로 끝난다.
- **C-L8** 자막이 꺼져 있을 때(녹음만 모드, 재생 중 등): 요청은 등록부만 쓰고 바로 `Set(to)`. 게이트와 소스 중 어디서 처리할지는 W9가 정한다.

### 4.5 게이트·엔진 (W9, M1)
- **G-L1** `SharedEngineGate::language_view().current()`: `heard`는 자막 상태가 `Set(loc)`일 때만 `Some(loc.lang())`, 그 밖에는 `None`. `target`은 `target_language()`.
- **E-L1** 번역 요청의 `source`·`target`, 답변 요청의 `conversation`·`gloss`는 요청을 만들 때 `languages.current()`에서 읽는다. 이미 보낸 요청은 그대로 두고, 화면에 있는 번역을 다시 번역하지 않는다.
- **E-L2** `same_language()`이면 번역 요청(문장 끝·중간 모두)을 만들지 않는다. 문장은 번역 꺼짐 경로처럼 `translation: None`으로 끝난다.
- **E-L3** 번역 문맥 쌍은 지금 요청과 `(source, target)`이 같은 쌍만 붙인다.
- **E-L4** `LogEntry.lang`은 문장이 처음 나타날 때의 `heard`이고 그 뒤로 바뀌지 않는다.
- **E-L5** 중간 번역 최소 글자 수는 `heard`가 `dense()`이면 `ceil(partial_min_chars / 2)`.
- **E-L6** 기록 파일(일일 JSONL)에 `lang`이 저장된다. `lang`이 없는 옛 기록도 그대로 읽힌다.

### 4.6 사전 시험 P-L1 (W9가 만들고, 오케스트레이터가 사용자 허락을 받아 돌린다)
`probes/lc-lang/`에 1.3의 가정을 실제 라이브 캡션으로 재는 도구를 만든다. W9는 가짜 모드(`--dry`)만 돌린다.
- 대상 언어는 이 PC에 있는 `en-US`, `ko-KR`. 끝나면(실패·중단 포함) 원래 등록부 값으로 되돌린다.
- 재는 것
  1. 꺼진 상태에서 등록부를 `ko-KR`로 쓰고 띄우면 한국어로 받아 적는가. 판정은 시작 안내 문구(언어 이름이 들어 있다)로 한다.
  2. 켜진 상태에서 등록부만 바꾸면 반영되는가(5초 대기). 닫은 뒤에도 등록부 값이 유지되는가.
  3. 닫기 → 쓰기 → 띄우기에서 안내 문구가 나오기까지의 시간, 5회.
  4. 그동안 라이브 캡션 창이 화면 안에 들어온 적이 있는가(창 위치 기록).
  5. 마이크 옵션을 켜 둔 상태에서 바꾼 뒤 다시 켜지는가.
- 기록은 OS 임시 폴더에 JSONL로 남긴다. 안내 문구 외의 자막 글자는 남기지 않는다. 소리를 내지 않는다.
- 통과: 1 성공, 3의 중앙값 5초 이하, 4는 0회, 5 성공. 1이 실패하면 라이브 캡션 메뉴로 바꾸는 방식(플랜 B)을 따로 계획한다.

### 4.7 화면 (W6, M1)
- **U-L1 F10 언어 패널**: 실시간 탭에서 F10. 답변 칸 자리에 열린다(답변 칸이 열려 있으면 닫는다).
  ```
   듣는 언어   영어(미국)
   번역 언어   한국어

   ↑↓ 항목 · ←→ 바꾸기 · Enter 적용 · Esc 닫기
  ```
  - 테두리·배경·화살표 장식이 없다. 고른 줄의 값만 흰색 굵게, 다른 줄의 값은 옅은 회색, 이름표와 안내는 흐린 색. 키 이름은 설명보다 밝게.
  - 듣는 언어: `installed`만 돈다. 하나뿐이면 아래에 흐린 한 줄 `다른 언어는 Windows에서 그 언어의 음성 언어팩을 받으면 나옵니다`.
  - 번역 언어: `Lang::ALL`을 돈다.
  - Enter: 바뀐 것만 `SetCaptionLocale`·`SetTarget`으로 보내고 닫는다. Esc: 보내지 않고 닫는다.
  - 패널이 열린 동안 ↑↓←→, Enter, Esc, Ctrl+C만 받는다. 글자 키를 쓰지 않으므로 한글 입력 상태와 무관하다.
  - 녹음만 모드에서도 열린다(다음에 자막을 켤 때 적용).
- **U-L2 상태 줄**: 모드 이름 뒤에 언어를 붙인다. 이름은 `CaptionLocale::lang().label()`과 `Lang::label()`.
  - 번역: `번역 영어→한국어`
  - 전사: `전사 영어`
  - 녹음만: `녹음만`(지금 그대로)
  - 같은 언어(번역 모드): `번역 한국어→한국어`를 흐린 색으로. 적용 순간 알림 한 번 `듣는 언어와 번역 언어가 같아 번역하지 않습니다`.
  - `Applying`: 듣는 언어 자리에 `<to 이름>…` 흐린 색.
  - `NeedsRestart`: 알림 한 번 `라이브 캡션을 껐다 켜면 <to 이름>(으)로 바뀝니다`. 상태 줄은 `<to 이름>` 흐린 색.
  - `Failed`: 빨간 알림 한 번 `<to 이름>(으)로 바꾸지 못했습니다: <reason>`. 상태 줄은 `<to 이름>` 흐린 색.
  - `Unknown`: 언어 부분을 비운다.
  - 폭이 좁으면 언어 부분이 다른 항목보다 먼저 빠진다(모드 이름은 남는다).
- **U-L3 안내**: 실시간 탭 하단 안내에서 `Tab 화면` 뒤, `Ctrl+L 비우기` 앞에 ` · F10 언어`. 좁을 때는 `Ctrl+L 비우기`, 그다음 `F10 언어` 순서로 빠진다.
- **U-L4 답변 표시**: `gloss`가 `None`이면 답변 문장만 보인다. 1~3 복사는 지금처럼 답변 문장(`text`).
- **U-L5 CLI**: `--to <code>`(예: `ko`, `en`, `ja`, `zh-Hans`)는 이번 실행만 번역 언어를 바꾸고 저장하지 않는다. `--from <tag>`(예: `en-US`, `ko-KR`)는 시작하자마자 `SetCaptionLocale`을 보낸다. 잘못된 값이면 가능한 값을 보여 주고, 지금 `--mode` 오류와 같은 방식으로 끝난다.
- **U-L6** 배선은 M0 것을 그대로 쓴다(3.4).
- **U-L7** 가짜 백엔드와 `examples/tui-demo.rs`가 두 명령과 `Languages`를 처리한다.

## 5. 필수 테스트

계약·LLM·세션 (W7)
- **K-1** `Lang`·`CaptionLocale`: code·tag ↔ 값 왕복(serde 포함), `ALL` 길이 14·21, 모든 `CaptionLocale::lang()`이 `Lang::ALL`에 있다, `from_code("ZH_hans") == Some(ZhHans)`.
- **K-2** `lang`이 없는 옛 `LogEntry`·`TranscriptLine` JSON이 읽힌다. 있으면 왕복한다.
- **L-T1** en → ko 번역 프롬프트에 지금 지시가 다 있다: 한 줄, 끊긴 말 그대로, 고유명사 유지, 반말, 🔤 제거, 번역만 출력.
- **L-T2** ja → ko 프롬프트에 Japanese·Korean이 들어간다. `source = None`이면 원문 언어를 말하지 않는다. 대상이 en이면 반말 지시가 없다.
- **L-T3** 답변 프롬프트: en/ko는 8줄 형식, ko/ko는 4줄 형식, 알아들을 수 없을 때의 한 줄은 gloss 언어.
- **L-T4** 파서: 해설 있는 형식(기존 테스트 이전), 해설 없는 형식, 라벨 섞인 형식, 줄 부족 → `None`.
- **L-T5** 가짜 전송으로 요청 본문의 시스템 프롬프트가 요청의 언어로 만들어진다.
- **S-T1** `SetTarget` → 게이트 값, `tui.json` 저장, `Languages`.
- **S-T2** 설치된 언어의 `SetCaptionLocale` → 게이트 요청. 없는 언어 → `Error`만.
- **S-T3** 게이트 상태가 바뀔 때만 `Languages`가 한 번 나간다.
- **S-T4** `TranscriptLine.lang` 복사. **S-T5** `tui.json`의 `target_language`가 없거나 잘못되면 `Ko`와 알림. **S-T6** `snapshot()`에 `Languages`.

자막·게이트·엔진 (W9)
- **C-T1** 등록부 값 → `CaptionLocale`, 모르는 값 → `None`.
- **C-T2** 설치 목록: 가짜 키 이름(버전 꼬리, 다른 패키지 섞임, 현재 값 누락)에서 올바른 목록.
- **C-T3** rtt가 띄운 경우의 전환 순서 `Applying` → 닫기 → 쓰기 → 다시 띄우기 → `Set`를 가짜 백엔드 기록으로 확인. 마이크 요청 중이면 다시 켠다.
- **C-T4** 사용자가 띄운 경우: 닫지 않고 `NeedsRestart`.
- **C-T5** 쓰기 실패·10초 초과 → `Failed`. **C-T6** 다시 띄운 뒤 이전 줄이 새 문장으로 나오지 않는다. **C-T7** 자막이 꺼져 있으면 쓰기만 하고 `Set`.
- **G-T1** `language_view()`: `Set`일 때만 `heard`가 있다.
- **E-T1** 두 문장 사이에 보기가 바뀌면 두 번째 요청만 새 `target`.
- **E-T2** 같은 언어: 번역 요청 0회(끝·중간), 문장은 `translation: None`으로 끝난다.
- **E-T3** 문맥 쌍 거르기. **E-T4** 답변 요청의 `conversation`·`gloss`. **E-T5** `LogEntry.lang`은 처음 값 그대로. **E-T6** dense 최소 글자 수. **E-T7** 기록 파일 `lang` 저장, 옛 파일 읽기.
- **P-T1** `probes/lc-lang --dry`가 가짜 백엔드로 끝까지 돌고 기록 형식이 맞다.

화면 (W6)
- **T-1** F10으로 열림, 답변 칸 닫힘, Esc는 명령 없이 닫음.
- **T-2** ←→가 설치된 언어만 돈다. 번역 언어는 14개를 돈다. Enter는 바뀐 명령만 보낸다.
- **T-3** 패널이 열린 동안 다른 키는 무시, Ctrl+C는 종료.
- **T-4** 상태 줄: 번역·전사·녹음만·같은 언어·`Applying`·`NeedsRestart`·`Failed`·`Unknown` 문자열. 좁은 폭에서 언어부터 빠진다.
- **T-5** 안내에 `F10 언어`, 빠지는 순서.
- **T-6** 답변: 해설 있음·없음 표시, 복사는 `text`.
- **T-7** CLI `--to`·`--from` 정상·오류, `--to`는 `tui.json`에 저장되지 않는다.
- **T-8** 설치 언어가 하나면 안내 줄이 보인다.

모든 작업자: 기존 테스트 전부 통과(`scripts\check.ps1`). 문자열이 바뀐 기존 테스트는 고치고 보고서에 적는다.

## 6. 단계와 병합 순서
1. **M0** (W7 혼자): 4.1 창 버전 제거와 실행 파일 이름 변경, 3장 계약, 3.4 자리와 배선, 기계적 수정, K-1·K-2. 오케스트레이터가 검증 후 `main`에 병합한다.
2. **M1** (W7, W9, W6 병렬): 각자 `git merge main`으로 M0을 받고 4.2~4.7. 서로의 경로를 고치지 않는다. 서로의 결과가 필요하면 3장 계약과 가짜 구현으로 테스트한다.
3. **M2** (오케스트레이터): W7 → W9 → W6 순서로 병합, `scripts\check.ps1`, diff 검토. P-L1을 사용자 허락을 받아 돌린다. 설치본 교체(`C:\Users\user\Tools\rtt\rtt.exe`를 새 터미널 앱으로 바꾸고, 창 버전 `rtt.exe`와 `rtt-tui.exe`는 `_trash`로), 사용자 실사용 확인, 릴리스 `v0.2.0`, 부산물 정리.

## 7. 인수 기준
- `crates/rtt-ui`, `crates/rtt-app`, Slint 의존성이 없고 `scripts\check.ps1`이 통과한다.
- 빌드 결과가 `target/release/rtt.exe`이고 `rtt-tui.exe`는 만들어지지 않는다.
- 기본 설정(영어(미국) → 한국어)에서 지금과 같은 동작을 한다. 번역 프롬프트 지시가 빠지지 않았다.
- 5장 테스트가 모두 있고 통과한다.
- P-L1 통과 기준(4.6)을 실제 PC에서 만족한다. 못 하면 숫자와 함께 보고하고 플랜 B를 결정한다.
- 사용자 확인: 한국어 말을 한국어로 받아 적기, 영어 → 다른 번역 언어, F10 패널 조작.

## 8. 정해 둔 것과 이유
- **언어 전환은 등록부 + 껐다 켜기**: 메뉴를 눌러 바꾸는 방식(CAP-1처럼)보다 단순하고 덜 깨진다. P-L1이 실패할 때만 메뉴 방식을 검토한다.
- **언어 목록은 enum**: 계약이 분명하고 match가 빠짐없이 검사된다. 언어를 더하려면 enum 값 하나와 표 한 줄이면 된다.
- **번역 언어 14개**: 라이브 캡션 언어 11개에 베트남어·인도네시아어·러시아어를 더했다. 터미널에서 글자 폭·조합 문제가 큰 아랍어·힌디어·태국어는 뺐다.
- **같은 언어면 번역 안 함**: 비용 0, 의미 없는 호출 방지.
- **원문 언어를 프롬프트에 알려 줌**: 인식 오류가 섞인 짧은 문장에서 언어 추측이 틀리는 것을 줄인다. 모를 때(`None`)는 모델이 판단한다. 2단계 자동 감지에서도 같은 필드를 쓴다.
- **엔진은 `LanguageView`로 읽기만**: 지금 `TranslationSwitch`처럼 공유 값을 읽는 방식이라 `UiCommand`(Copy)를 바꾸지 않는다.
- **M0에서 배선까지**: M1 세 작업자가 서로의 결과를 기다리지 않게, crate 사이 연결은 M0에서 끝낸다.

## 9. 사용자에게 필요한 것
- **D-1 실행 파일 이름**: `rtt`로 바꾸기로 정했다(2026-11-26). M0의 R-8.
- **P-L1 실행 허락**: 라이브 캡션을 화면 밖에 띄워 1~2분 재고 원래 언어로 되돌린다. 소리는 나지 않는다.
- 일본어 등 다른 언어를 실제로 쓰려면 그 언어의 음성 언어팩이 필요하다. 시험은 이미 있는 영어·한국어로 한다.
