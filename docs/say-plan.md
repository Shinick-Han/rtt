# 내가 할 말 번역 + 칸 크기 드래그 계획서 (say)

- 날짜: 2026-11-29, 기준 main `fb50ff7` (0.8.0, 이 PC 설치·미게시)
- 작업자: agy (Gemini 4 Neon high) 3명. 오케스트레이터는 구현하지 않고 계약·병합·검증만 한다.

## 1. 목표

1. **Say 칸**: Live 탭 아래쪽에 입력 칸을 둔다. 사용자가 하고 싶은 말을 한국어(내 언어)로 쓰고 Enter를 누르면 대화 언어(영어)로 바꾼 문장이 바로 위 목록에 나온다.
2. **칸 크기 조절**: Live 탭의 칸(번역·노트·Say) 사이 경계선을 마우스로 끌어 크기를 바꾼다. 크기는 `tui.json`에 남아 다음 실행에도 유지된다.
3. 버전 0.9.0.

범위 밖: 키보드로 칸 크기 바꾸기, Say 문장을 노트·세션 기록·요약에 넣기, 음성으로 읽어 주기(TTS), 다른 탭의 칸 크기.

## 2. 지금 모습 (확인한 사실)

- Live 칸 배치는 `rtt-tui/src/chrome/mod.rs` `render_framed_live`가 정한다. 안쪽 폭 100 이상이면 번역|노트 좌우(노트 폭 40%, 최소 36칸, 경계 `│` 한 칸), 100 미만이면 위아래(노트 높이 35%, 5~12줄, 경계 줄에 ` Notes ` 표시). 창이 아주 작으면(폭 40 미만 또는 높이 10 미만) 틀 없는 화면.
- 답장 제안(Enter)은 번역 칸 아래쪽에 붙는다. 칸 초점은 `LiveFocus::{Translation, Notes}`, ←/→와 클릭으로 바꾼다.
- 마우스: `hit.rs` `MouseTracker::classify`는 왼쪽 누름·두 번 누름·휠만 다루고 끌기·떼기는 버린다. Shift/Ctrl/Alt를 누른 이벤트는 버린다(Shift+끌기는 터미널 글자 선택).
- 번역: `rtt_core::Translator::translate(TranslateRequest)`, 엔진(`rtt-pipeline/src/engine.rs`)이 키 확인·비용 집계·예산 제한을 거쳐 작업을 보낸다. 답장 요청은 `UiCommand::RequestReply` → `on_request_reply`, 대화 언어는 `self.languages.current().heard`, 내 언어는 `.target`.
- `UiCommand`는 지금 `Copy`다(글자열을 담을 수 없다).
- `tui.json` 쓰기는 `rtt_session::update_tui_config_key`(한 키만 바꾸고 나머지 보존). 노트 칸 보이기 설정이 `pending_notes_pane_save` → runner에서 저장하는 방식을 이미 쓴다.
- Live에서 `i` 키(와 두벌식 `ㅑ`)는 비어 있다.

## 3. 계약 (모든 작업자가 이대로 쓴다)

### 3.1 rtt-core 타입 (W2가 M0에서 넣는다)

```rust
// ui.rs
pub struct ComposeId(pub u64);              // Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize
pub enum UiCommand {                        // derive에서 Copy만 뺀다 (Clone, PartialEq, Eq, Hash, Serialize, Deserialize 유지)
    /* 기존 항목 그대로 */
    /// Translate what the user wants to say (Say pane).
    Compose { id: ComposeId, text: String },
}
pub enum ComposeState {                     // Debug, Clone, PartialEq, Eq, Serialize, Deserialize
    Translating,
    Done { text: String, target: Lang },
    Failed { message: String },
}
pub enum UiUpdate { /* 기존 그대로 */ Compose { id: ComposeId, state: ComposeState } }

// llm.rs
pub struct ComposeRequest {                 // Debug, Clone, PartialEq, Eq, Serialize, Deserialize
    pub text: String,                       // 사용자가 쓴 문장
    pub context: Vec<String>,               // 최근 자막 원문, 오래된 것부터 최대 4줄 (말투·용어 맞추기용)
    pub source: Lang,                       // 내 언어 (languages.target)
    pub target: Lang,                       // 대화 언어
}
pub trait Translator {
    /* 기존 그대로 */
    /// 기본 구현: TranslateRequest { id: SentenceId(0) 상당, text, context: [], source: Some(source), target } 로 translate를 부른다.
    fn compose(&self, req: &ComposeRequest, cancel: &CancelToken) -> Result<TranslateOutput, LlmError> { … }
}
```

`lib.rs`에서 새 타입을 다시 내보낸다. `TranslateRequest`·`ReplyRequest` 등 기존 타입은 바꾸지 않는다.

### 3.2 언어 정하기 (C-1)

- `source` = 내 언어(`languages.target`, 보통 Korean).
- `target` = 대화 언어(`languages.heard`)가 있고 내 언어와 다르면 그것, 아니면 English.
- 내 언어가 English이고 대화 언어도 없거나 English면: 요청을 보내지 않고 `Failed { message: "Set the listening language in F10 first." }`.

### 3.3 엔진 동작 (C-2)

- 키가 없으면 답장과 같은 방식으로 알리고 `Failed { message: MISSING_KEY 문구 }`. 예산 제한에 걸려 있으면 번역과 같은 문구로 `Failed`.
- 받자마자 `UiUpdate::Compose { id, Translating }`, 끝나면 `Done` 또는 `Failed`(실패 1회는 번역과 같은 규칙으로 한 번 다시 시도).
- 동시에 최대 2개까지 보내고 나머지는 차례를 기다린다. 자막 번역보다 먼저 보낸다(사용자가 기다리는 요청).
- 비용·토큰은 지금 통계(`StatsSnapshot`, `usage.json`)에 더한다. 자막 기록(history), 노트, 세션 녹음 파일에는 넣지 않는다.
- `ClearLive`는 Say 목록에 영향을 주지 않는다(Say 목록은 TUI 쪽 상태).
- 지시문(rtt-llm `compose_system_prompt(source, target)`): 음성 채팅에서 내가 **소리 내어 말할** 문장을 자연스러운 구어체 대상 언어 한 줄로. 짧고 말하기 쉽게. 고유명사·게임 이름·기술 용어는 원래대로. 설명·따옴표 없이 번역만. context가 있으면 "최근 대화(참고용, 번역하지 말 것)"로 붙인다. 번역 지시문과 같은 `style_hint`를 쓴다.

### 3.4 Say 칸 UI (C-3)

- 위치: 틀 있는 Live 화면의 **맨 아래, 좌우 전체 폭**. 경계 줄 ` Say · Korean → English `(언어 이름은 3.2 결과, 초점이면 강조).
- 안쪽: 위는 Say 목록(오래된 것부터, 최근 것이 아래), 맨 아래 한 줄은 입력 줄 `› ` + 글자. 빈 입력이고 초점이 없으면 흐린 안내 `i  Type what you want to say in Korean, Enter to translate`(키 이름은 런타임 키맵에서).
- 목록 한 항목: 내가 쓴 문장(흐리게) 아래에 번역(본문 색). 진행 중이면 번역 자리에 `Translating…`, 실패면 `danger` 색 메시지. 최대 30항목, 넘으면 오래된 것부터 버린다. 앱을 끄면 사라진다.
- 초점: `LiveFocus::Say` 추가. 들어가기 = `i`(새 바꿀 수 있는 동작 `say`, 두벌식 별칭 포함) 또는 Say 칸 클릭. 나가기 = `Esc`(번역 칸으로). ←/→ 초점 이동 바인딩은 Say 초점에서는 글자 커서 이동이다.
- 새 `KeyContext::LiveSay` (Global 상속). 여기서는 **글자 키가 모두 입력**이다(`n`, 숫자, 두벌식 별칭 바인딩이 먹지 않는다). 바인딩: Enter 보내기, Esc 나가기, ←/→/Home/End 커서, Backspace/Delete, Ctrl+U 줄 지우기, ↑/↓ 목록 스크롤. F키(녹음 F2 등)는 Global로 그대로 동작.
- Enter: 앞뒤 공백을 뗀 문장이 비어 있으면 무시. 500자(char) 초과는 잘라서 보낸다. 보내면 입력 줄을 비우고 목록에 `Translating…` 항목을 바로 추가하고 `UiCommand::Compose`를 보낸다(`ComposeId`는 TUI가 1부터 매긴다).
- 한글 입력: 글자 폭은 `display_width`로 계산(한글 2칸). 입력 줄에 초점이 있으면 `Frame::set_cursor_position`으로 커서를 입력 위치에 둔다(윈도우 터미널의 한글 조합 글자가 그 자리에 보이게). 줄보다 길면 커서가 보이도록 가로로 민다.
- 마우스: 번역 항목 클릭 = 번역 문장을 클립보드에 복사(답장 복사와 같은 방식, `Copied` 표시). 휠 = 목록 스크롤.
- `keys`의 바꿀 수 있는 동작에 `say`(기본 `i`)를 더한다(10개). `rtt --keys` 표와 README Keys 표에도 나온다.

### 3.5 칸 배치와 경계 끌기 (C-4)

- 새 순수 모듈 `rtt-tui/src/layout.rs`: `live_layout(interior, prefs: &PaneSizes, flags: LiveLayoutFlags) -> LiveLayout`. 화면에 그리지 않고 사각형만 계산한다. `LiveLayout { translation, notes: Option<Rect>, say: Option<Rect>, splitters: Vec<(Rect, Splitter)> }`.
- `Splitter::{NotesWidth, NotesHeight, SayHeight}`. `PaneSizes { notes_width_pct: u8, notes_height_pct: u8, say_height_pct: u8 }`. 기본값 40 / 35 / 25.
- 넓은 화면(안쪽 폭 ≥ 100): 맨 아래 Say(경계 줄 1 + 안쪽), 그 위를 번역|노트 좌우로 나눈다. 좁은 화면: 위에서부터 번역 / 노트 / Say.
- 최소 크기: 번역 폭 30칸·높이 6줄, 노트 폭 24칸·높이 4줄, Say 안쪽 3줄(목록 2 + 입력 1). 공간이 모자라면 노트를 먼저 숨기고, 그다음 Say를 숨긴다(번역이 6줄을 못 받으면). 언어 칸(F10)·답장이 열린 좁은 화면에서 노트를 숨기는 지금 규칙은 그대로.
- 사용자 값이 없으면(`tui.json`에 `layout`이 없으면) 노트 크기는 **지금 계산과 똑같다**(40%·최소 36, 35%·5~12줄). 사용자가 한 번 끌면 그 값만 쓰고 5~12줄 제한은 없앤다(최소 크기만 지킨다).
- 끌기: 경계(세로 경계 `│` 칸, 가로 경계 줄 전체)에 `HitTarget::Splitter(Splitter)`. `MouseTracker`에 `MouseInput::DragStart { splitter, x, y }`, `DragMove { x, y }`, `DragEnd` 추가: 경계 위에서 왼쪽 누름 → 끄는 중(포인터가 경계 밖으로 나가도 유지) → 떼면 끝. 끄는 동안 화면은 바로 바뀌고, **뗄 때 한 번만** `tui.json`에 쓴다. 경계를 두 번 누르면 그 값만 기본으로 되돌린다(쓰기 1회). 경계 위 클릭은 칸 초점을 바꾸지 않는다. Shift/Ctrl/Alt 누름은 지금처럼 무시.
- `tui.json`: `"layout": { "notes_width": 40, "notes_height": 35, "say_height": 25 }`(퍼센트, 정수). 숫자가 아니거나 10~90 밖이면 그 항목만 기본값 + 시작 알림 `Layout setting ignored: say_height = 120 (expected 10–90)`. 모르는 키 보존, 깨진 파일 덮어쓰지 않기 그대로. 마우스를 끈 사용자(`mouse: false`)는 끌 수 없고 저장 값만 쓴다.
- 창 크기가 바뀌면 퍼센트를 다시 적용하고 최소 크기로 맞춘다(저장 값은 바꾸지 않는다).

## 4. 단계와 소유

| 단계 | 작업자 | 내용 | 소유 파일 |
|---|---|---|---|
| M0 | W2 | 3.1 타입만, `Copy` 제거로 깨지는 곳 `.clone()` | `rtt-core`, 컴파일 고침에 한해 다른 크레이트 |
| M1 | W2 | 3.2·3.3 엔진·지시문·가짜 번역기·조립 | `rtt-core`, `rtt-llm`, `rtt-pipeline`, `rtt-runtime`, `rtt-testkit` |
| M1 | W3 | 3.4 Say 칸 (임시로 Live 맨 아래 고정 6줄에 붙인다) | `rtt-tui/src/screens/live/say.rs`(새), `screens/live/{keys,mod,mouse}.rs`, `keymap.rs`, `key_config.rs`, `state/`, `chrome/mod.rs`의 Say 자리 한 곳, README `Say` 절 |
| M1 | W1 | 3.5 중 화면에 붙이지 않는 부분: `layout.rs` 순수 계산과 테스트, `hit.rs` 끌기, `tui.json` `layout` 읽기·쓰기 | `rtt-tui/src/layout.rs`(새), `rtt-tui/src/hit.rs`, `rtt-session/src/config.rs`(`layout`만) |
| M2 | W1 | M1 셋 병합 뒤: `render_framed_live`를 `live_layout`으로 바꾸고 끌기·저장·되돌리기 연결, README `Pane sizes` 절, 0.9.0 | `rtt-tui` 전체(`chrome/`, `runner.rs`, `state/`), README, 버전 파일 |

- W3는 M0 병합 전에 3.1 정의 그대로 코드를 쓰고, M0가 main에 들어오면 `git merge main`으로 맞춘다. W1·W3는 M1에서 `hit.rs`의 `HitTarget`에 각자 변형을 끝에 추가한다(충돌은 오케스트레이터가 둘 다 살린다).
- `HitTarget`·`MouseInput`이 공개 타입이면 변형 추가는 허용한다(이번 라운드 P-1 예외).

## 5. 규칙

- 기존 테스트를 지우거나 단언을 고치지 않는다. 단 Live 화면 캡처는 Say 칸 때문에 바뀐다: **Live 캡처만** 새로 찍고 보고서에 전후를 적는다. 다른 탭 캡처·통합 테스트 기존 파일은 그대로.
- 제품 함수 150줄 이하, `too_many_arguments` 새로 추가 금지.
- 매 프레임 할당을 새로 만들지 않는다(목록 줄 계산은 바뀔 때만 다시 하거나 기존 방식 수준).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. `npm publish`·`npm login`·push 금지.

## 6. 테스트 (작업자별 최소)

- W2: 가짜 번역기로 Compose 왕복(Translating→Done), 키 없음, 예산 제한, 실패 후 재시도, 동시 2개 + 대기, 자막 번역보다 먼저, 비용 통계 증가, history·노트에 안 들어감, 3.2 언어 표 6가지, 지시문 스냅샷.
- W3: 입력 편집(한글 폭·커서·밀기·500자), Enter 빈 줄 무시, 목록 30개 제한, LiveSay에서 `n`·`1`·`ㅜ`가 입력이 됨, Esc·클릭 초점, 커서 위치 설정, 복사, 키맵 불변식 I-1~I-3에 LiveSay 포함, `say` 키 바꾸기와 충돌.
- W1(M1): `live_layout` 표 테스트(넓음/좁음 × 노트 있음/없음 × 사용자 값 있음/없음 × 최소 크기 경계), 사용자 값 없을 때 지금 계산과 같음, 끌기 제스처(누름·이동·경계 밖·떼기·두 번 누름·Shift 무시), `layout` 읽기·잘못된 값 알림·보존.
- W1(M2): 끌기 → 화면 갱신 → 떼면 쓰기 1회, 두 번 누름 되돌리기, 창 크기 변경, 80×24·120×32·52×16 Live 캡처.

## 7. 오케스트레이터 확인

- 병합마다 `check.ps1`, 테스트 수, 소유 범위, 기존 캡처·통합 테스트 파일 무변경(Live 캡처만 예외).
- headless: 가짜 백엔드로 Say 왕복 화면, 임시 `RTT_DATA_DIR`의 `tui.json` `layout` 값(정상·범위 밖·문자열)과 `rtt --keys`의 `say`.
- 릴리스 빌드·`check-imports`·`npm-smoke` → 이 PC 설치 → 사용자 확인 → 게시.

## 8. 정할 것 (기본안)

- D-1: Say 칸은 Live 맨 아래 전체 폭. 숨기는 설정은 두지 않는다(끌어서 최소 3줄까지 줄인다).
- D-2: Say 문장은 기록하지 않는다(앱을 끄면 사라짐). 비용만 집계.
- D-3: 번역 결과는 자동 복사하지 않고 클릭하면 복사.
- D-4: 0.8.0(키 바꾸기)은 따로 게시하지 않고 이번 것과 묶어 0.9.0으로 낸다.
