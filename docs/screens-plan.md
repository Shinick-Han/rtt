# RTT 화면 모듈 분리 + 키맵 표 계획서 (screens-plan)

상태: 초안(2026-11-29). 기준 main `35aaf4c`(0.7.0, 구조 정리 1단계 뒤). 구속력 있는 명세. 근거: `docs/atlas-review.md` 2장. 작업자 지시서: `docs/tasks/W1-screens.md`, `W2-screens.md`, `W3-screens.md`. 커밋·보고 형식은 `docs/tasks/COMMON.md`(소유표는 이 문서 6장이 대신한다).

## 1. 목표와 범위

**사용자에게 보이는 동작을 하나도 바꾸지 않고** 화면 크레이트(`rtt-tui`)를 화면별 모듈로 나누고, 키 정의를 화면마다 **키맵 표 하나**로 모은다. 키 하나의 동작·안내 줄 문구·클릭 대상이 한 곳에서 나온다.

- 화면, 문구, 키(한글 입력 대체 키 포함), 마우스, 안내 줄이 줄어드는 순서, 설정 파일, 저장 형식, 로그 문구가 전부 그대로다.
- **판정 기준:** 커밋된 화면 캡처(`reports/*-captures.md`)가 한 글자도 바뀌지 않고, 기존 테스트가 검증 내용 수정 없이 통과한다.

범위 밖: 첫 실행 화면(`onboarding.rs`, 이미 따로 있음)의 키맵 전환, 엔진·세션 거대 함수(atlas-review 4장), 새 기능, 버전 올리기·배포(10장 D-3).

## 2. 지금 구조 (확인한 사실)

- 파일 줄 수(테스트 포함): `render.rs` 5,429(테스트는 3,354줄부터), `state.rs` 4,898(테스트는 3,431줄부터), `settings_ui.rs` 3,361, `onboarding.rs` 966, `explorer.rs` 837, `mouse_live.rs` 107, `mouse_browse.rs` 186, `mouse_settings.rs` 150, `hit.rs` 234.
- `TuiState`(`state.rs:351`) 필드 76개: 공통(탭, 테마, 모드, 마이크, 언어 상태, 녹음 표시, 알림, 마우스), Live(행, 답변 후보, 스크롤, 언어 패널, 노트 영역), Sessions(목록, 이름 바꾸기, 휴지통 확인, 파일 탐색기), Playback(재생 상태, 대본), Settings(`SettingsTabState`)가 섞여 있다.
- **키 처리**: `TuiState::handle_key`(`state.rs:2185`)가 우선순위대로 나눈다: Ctrl+C → 이름 바꾸기 입력 → 파일 탐색기 → F10 언어 패널 → Settings(하위 화면은 모든 키를 가로챔, 개요는 Tab만 공통 처리) → 공통 키(Tab, Shift+Tab, F2, F3, F4, F8, F9, `q`/`ㅂ`) → 화면별 `handle_live_key`·`handle_sessions_key`·`handle_player_key`·`handle_settings_key`(421줄). Settings 하위 화면(키 입력, 모델 고르기, 내보내기 대상, 검토 메뉴, 검토 DB 고르기)은 `settings_ui.rs`의 각 `handle_key`.
- **안내 줄**: `render_bottom_border_hints`(`render.rs:678`, 515줄, 인자 13개)가 화면·상태·폭마다 **후보 목록**(넓은 것부터 차례로, 들어가는 첫 후보를 그린다)을 `(글자, 강조, 클릭 대상)` 조각으로 직접 적는다. 같은 키가 여러 후보에 반복된다(예: `F8` 조각이 4곳). `render_frameless_footer`(작은 창용)에도 따로 있다.
- **마우스**: `TuiState::handle_mouse`(`state.rs:844`)가 `HitTarget`(`hit.rs:18`)으로 나눈다. `HitTarget::Key`/`KeyWith`는 같은 키를 누른 것처럼 `handle_key`를 부른다. 나머지는 `mouse_live`/`mouse_browse`/`mouse_settings`.
- `#[allow(clippy::too_many_arguments)]` 8곳(`render.rs` 4, `settings_ui.rs` 3, `runner.rs` 1).
- 공개 API: `lib.rs`의 `pub use` 목록(통합 테스트 `crates/rtt-tui/tests/*.rs`가 쓴다).

## 3. 목표 구조

```
crates/rtt-tui/src/
  keymap.rs            키맵 타입(4.1), 공통 키 표(Global)
  chrome/              모든 화면이 쓰는 틀
    mod.rs             render_tui, render_framed, render_frameless_live 진입
    tabs.rs            위쪽 탭 줄
    hints.rs           안내 줄 그리기(키맵 후보 → 조각 → 클릭 대상), 작은 창 footer
    status_bar.rs      상태 줄
    ctx.rs             RenderCtx(4.3)
  state/
    mod.rs             TuiState(공통 필드 + 화면 상태), 키·마우스 분배(4.2), SessionUpdate 분배
    tests.rs           공통 테스트
  screens/
    live/      mod.rs(LiveScreen 상태) keys.rs render.rs mouse.rs notes.rs lang_panel.rs reply.rs tests.rs
    sessions/  mod.rs(SessionsScreen) keys.rs render.rs mouse.rs tests.rs
    player/    mod.rs(PlayerScreen) keys.rs render.rs mouse.rs tests.rs
    settings/  mod.rs(SettingsTabState) keys.rs render.rs mouse.rs
               key_input.rs model_picker.rs destination_picker.rs review_menu.rs review_db_picker.rs tests.rs
  explorer.rs hit.rs wrap.rs theme.rs terminal.rs runner.rs onboarding.rs cli.rs …  (그대로)
```

- 파일 이름·하위 모듈 구성은 M0 작업자가 조정할 수 있다. 단 위 경계(키맵, 틀, 화면 4개)와 6장 소유는 지킨다. 바꾸면 보고서에 표로 적는다.
- `render.rs`, `state.rs`, `settings_ui.rs`, `mouse_*.rs`는 M0 끝에 없어진다(내용은 위로 옮겨짐).

## 4. 계약 (M0이 main에 넣는다)

### 4.1 키맵 (`keymap.rs`)

```rust
/// One key binding: the keys that trigger it, its hint text and the action it performs.
pub(crate) struct Binding {
    pub id: BindingId,                  // unique per crate, e.g. BindingId::LiveSummary
    pub keys: &'static [KeyMatch],      // first entry is the click target; IME aliases go here
    pub hint_key: &'static str,         // "F8", "Ctrl+L", "1-3"
    pub hint_label: &'static str,       // " Summary" (leading space as rendered today), "" if none
    pub clickable: bool,                // false for "1-3"-style groups
    pub action: Action,                 // screen-level semantic action (4.2)
}

pub(crate) struct KeyMatch { pub code: KeyCode, pub mods: ModMatch }   // ModMatch: None, NoCtrlAlt, CtrlOnly, Shift, Any …

/// One hint-bar segment, referring to a binding instead of repeating its text.
pub(crate) enum HintItem {
    Full(BindingId),     // key + label, both clickable when the binding is
    KeyOnly(BindingId),  // key only
    Sep,                 // " · "
    Text(&'static str),  // fixed text, e.g. "Suggesting… · "
}

/// Hint candidates for one context: widest first, the first that fits is drawn.
pub(crate) type HintCandidates = &'static [&'static [HintItem]];

/// Which binding table and hint candidates apply right now (resolution order as today, 2장).
pub(crate) enum KeyContext {
    Global, LiveIdle, LiveRecordOnly, LiveReplyOpen, LiveReplyGenerating, LangPanel,
    Sessions, SessionsRename, Explorer, Player,
    SettingsOverview, SettingsKeyInput, SettingsModelPicker, SettingsDestinationPicker,
    SettingsReviewMenu, SettingsReviewDbPicker,
}

pub(crate) fn bindings(ctx: KeyContext) -> &'static [Binding];
pub(crate) fn hint_candidates(ctx: KeyContext, inner_w: usize) -> HintCandidates; // width bands as today (e.g. >= 100)
pub(crate) fn lookup(ctx: KeyContext, key: &KeyEvent) -> Option<&'static Binding>;
```

- **K-1** 한 키의 `hint_key`·`hint_label`·클릭 대상은 그 `Binding` 한 곳에만 적는다. 안내 줄 후보는 `HintItem`으로 바인딩을 가리킨다. 후보의 순서·폭 구간·줄어드는 단계는 지금 그대로 옮긴다(캡처 동일).
- **K-2** 각 화면의 표(`bindings`, `hint_candidates`)는 그 화면 모듈의 `keys.rs`에 둔다. `keymap.rs`는 타입, 분배 함수, `Global` 표만 갖는다.
- **K-3** 한글 입력 대체 키(`ㅂ`, `ㄱ`, `ㅣ`, `ㅜ` 등)는 `keys`에 그대로 넣고 `hangul-ok` 표시를 유지한다.
- **K-4** 바인딩으로 옮기기 어려운 키(값 입력, 문자 입력 칸, 드라이브 목록 등 상태에 따라 뜻이 달라지는 키)는 화면의 `keys.rs`에 코드로 남겨도 된다. 단 **안내 줄에 나오는 키는 모두 바인딩**이어야 한다(M2 불변식 테스트 I-1).
- 이름·필드는 M0이 다듬을 수 있다. M1이 시작된 뒤 바꾸려면 오케스트레이터에게 계약 변경 요청(C-CCR).

### 4.2 동작과 분배

- **A-1** `Action`은 화면 수준의 뜻이다(예: `ToggleRecording`, `CycleMode`, `ClearLive`, `RequestSummary`, `CycleMic`, `Quit`, `NextTab`, `PrevTab`, `Reply`, `Copy(usize)`, `ToggleNotesPane`, `Focus(LiveFocus)`, `ScrollUp(Step)`, `ScrollDown(Step)`, `Home`, `End`, `Close` …). 화면마다 `fn perform(&mut TuiState, Action, Instant) -> (bool, TuiAction)`이 지금 `handle_*_key`의 해당 분기 본문을 그대로 실행한다.
- **A-2** `TuiState::handle_key`의 우선순위(2장)와 키 종류 거르기(Press/Repeat), Ctrl+C 전역 종료는 그대로다. 순서는 `state/mod.rs`의 한 함수가 `KeyContext` 목록으로 정한다.
- **A-3** 마우스 `HitTarget::Key`/`KeyWith`는 지금처럼 `handle_key`로 간다. 안내 줄의 클릭 대상은 `chrome/hints.rs`가 바인딩의 `keys[0]`에서 만든다(`clickable == false`면 대상 없음).
- **A-4** `TuiState`의 필드는 `common`(또는 그대로 최상위)과 `live: LiveScreen`, `sessions: SessionsScreen`, `player: PlayerScreen`, `settings: SettingsTabState`로 나눈다. 크레이트 안에서는 `pub(crate)`로 연다. 어느 화면에도 속하지 않는 것(알림, 녹음 표시, 언어 상태, 마우스, 테마)은 공통.
- **A-5** `apply_session_update`(260줄)는 M0에서 화면별 `apply_*`로 나눠 각 화면 모듈에 둔다. `state/mod.rs`에는 분배만 남는다.

### 4.3 `RenderCtx` (`chrome/ctx.rs`)

```rust
pub(crate) struct RenderCtx<'a> {
    pub theme: Theme,
    pub hit_map: &'a mut HitMap,
    pub throbber: &'a mut ThrobberState,
    pub now: Instant,
}
```

- **R-1** 긴 인자 목록은 `RenderCtx`와 화면 상태 참조(`&LiveScreen` 등)로 묶는다. M2가 끝나면 `rtt-tui`의 `too_many_arguments` 허용은 0(`runner.rs` 1곳은 이번 범위 밖이면 이유를 적고 남겨도 됨).

### 4.4 공개 API

- **P-1** `lib.rs`의 `pub use` 이름과 시그니처는 그대로 둔다(경로만 새 모듈로). 통합 테스트(`crates/rtt-tui/tests`)는 고치지 않는다. 고쳐야 하면 C-CCR.

## 5. 영역별 규칙

### 5.1 M0 (W1 혼자) — 옮기기와 뼈대

1. 3장 구조로 **기계적으로 옮긴다**(함수 본문은 그대로, 경로·가시성·import만). 인라인 테스트는 대상 코드와 같은 모듈의 `tests.rs`로 옮긴다.
2. `TuiState` 필드를 A-4대로 나누고 접근 경로를 고친다(`self.rows` → `self.live.rows` 등). 테스트도 같은 규칙으로만 고친다(검증 내용 불변).
3. A-5 `apply_session_update` 분배.
4. 4.1 키맵 타입과 `chrome/hints.rs`의 후보 렌더러를 넣고, **공통 키(`Global`)와 Live 안내 줄 한 가지(`LiveIdle`)를 예시로 바인딩 전환**한다. 나머지 화면은 옛 방식 그대로 동작하게 둔다(옛 조각 표와 새 후보 렌더러가 잠시 공존).
5. 4.3 `RenderCtx` 타입을 넣고 `render_bottom_border_hints`의 인자를 `RenderCtx` + 상태 묶음으로 바꾼다.
6. 커밋을 단계별로 나눈다(옮기기 / 필드 나누기 / 키맵 뼈대). 각 커밋에서 `check.ps1` 통과.

### 5.2 M1 (병렬)

- **W1 Live + 틀**: Live의 모든 컨텍스트(`LiveIdle`, `LiveRecordOnly`, `LiveReplyOpen`, `LiveReplyGenerating`, `LangPanel`)를 바인딩으로 전환. `handle_live_key`·`handle_lang_panel_key`를 `perform`으로. 작은 창 footer도 키맵 후보로. 거대 함수 분할: `render_framed`(286), `render_status_bar`(397), Live 렌더.
- **W2 Sessions + Playback + 파일 탐색기**: `Sessions`, `SessionsRename`, `Explorer`, `Player` 바인딩 전환. `handle_sessions_key`·`handle_player_key`·`handle_rename_key`·`handle_explorer_key`를 `perform`으로. `render_player_content`(265) 분할, `render_player_progress_bar` 인자 묶기.
- **W3 Settings**: `SettingsOverview`와 하위 화면 다섯 개 바인딩 전환. `handle_settings_key`(421) 분할, `render_settings_tab_content`(662) 분할, `settings_ui`의 `too_many_arguments` 3곳 정리.
- 모두: 자기 화면의 옛 조각 표를 지운다. 자기 화면 `perform`에서 지금 분기 본문을 그대로 옮긴다.

### 5.3 M2 (W1) — 마무리

- 옛 조각 표·옛 분배 코드가 남았으면 지운다.
- **불변식 테스트** `keymap_invariants`(`state/tests.rs` 또는 `keymap.rs`):
  - **I-1** 모든 컨텍스트의 모든 후보에서 `Full`/`KeyOnly`가 가리키는 바인딩이 그 컨텍스트 표에 있다.
  - **I-2** 한 컨텍스트 안에서 같은 `KeyMatch`가 두 바인딩에 겹치지 않는다.
  - **I-3** 클릭 가능한 안내 줄 조각마다, 그 컨텍스트 상태를 만든 `TuiState`에서 그 키를 눌렀을 때 `lookup`이 같은 바인딩을 돌려준다.
- 크기 보고: 파일별 줄 수(테스트 제외), 150줄 넘는 함수 목록, `too_many_arguments` 수를 `reports/W1-screens-M2.md`에.

## 6. 소유

| 단계 | 작업자 | 소유 |
|---|---|---|
| M0 | W1 | `crates/rtt-tui/src` 전체, `reports/W1-screens-M0.md` |
| M1 | W1 | `keymap.rs`, `chrome/**`, `state/**`, `screens/live/**`, `reports/W1-screens-M1.md` |
| M1 | W2 | `screens/sessions/**`, `screens/player/**`, `explorer.rs`, `reports/W2-screens.md` |
| M1 | W3 | `screens/settings/**`, `reports/W3-screens.md` |
| M2 | W1 | `crates/rtt-tui/src` 전체, `reports/W1-screens-M2.md` |

- M1에서 남의 파일(특히 `keymap.rs`의 `KeyContext`·`Action`, `state/mod.rs`의 분배 순서)을 바꿔야 하면 C-CCR. `Action`에 변형을 더하는 것은 자기 화면 전용이면 W2·W3도 `keymap.rs`의 `Action`에 **한 줄 추가**만 할 수 있다(줄 끝에 `// W2`, `// W3` 표시). 충돌은 나중에 병합하는 쪽이 `git merge main`으로 푼다.
- 화면 캡처 파일(`reports/*-captures.md`)과 통합 테스트(`crates/rtt-tui/tests`)는 누구도 고치지 않는다.

## 7. 단계

| 단계 | 작업자 | 내용 | 끝나는 조건 |
|---|---|---|---|
| M0 | W1 | 5.1 | main 병합, 캡처 무변경 |
| M1 | W1·W2·W3 병렬 | 5.2 | 셋 모두 병합 |
| M2 | W1 | 5.3 | 불변식 테스트, 크기 보고 |

## 8. 테스트

- 기존 테스트를 지우지 않는다. 테스트 수 570개 이상(`cargo test --workspace` 합계). 인라인 테스트를 옮기며 이름이 바뀌면 보고서에 표로 적는다.
- 각 바인딩 전환마다: 그 컨텍스트의 안내 줄 캡처가 그대로인지는 기존 캡처 테스트가 판정한다. 캡처 테스트가 덮지 않는 컨텍스트(예: `LiveReplyGenerating`, Settings 하위 화면)는 전환 전 버퍼를 고정 문자열로 남기는 테스트를 **먼저** 추가하고(전환 전 코드에서 통과), 그다음 전환한다.
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지(COMMON.md).

## 9. 수용 기준

1. `scripts\check.ps1` 통과(fmt, clippy `-D warnings`, test, sync-version, 한글 검사, check-deps).
2. `git diff main -- reports/*-captures.md crates/rtt-tui/tests`가 비어 있다.
3. `cargo build --release -p rtt-tui` 통과.
4. 자기 단계의 소유 범위 안.
5. M2 끝: `render.rs`·`state.rs`·`settings_ui.rs` 없음, 테스트 제외 1,500줄 넘는 파일 없음, 안내 줄 문구가 바인딩 한 곳에만 있음(`rg '" Summary"' crates/rtt-tui/src` 결과가 바인딩 정의 1곳 + 테스트).

## 10. 결정 (기본값, 사용자 확인 대상)

- **D-1** 작업자 3명, M0(W1 혼자) → M1(셋 병렬) → M2(W1).
- **D-2** 첫 실행 화면은 이번에 키맵으로 바꾸지 않는다(이미 따로 있고 키가 적음).
- **D-3** 버전 0.7.0 유지, 배포 안 함. 1단계 정리와 함께 다음 기능 버전에 포함.
- **D-4** 함수 150줄을 목표로 하되, 분할이 오히려 읽기 어려워지는 `match` 하나짜리는 예외로 두고 보고서에 적는다.

## 11. 오케스트레이터 확인

- 병합마다 `check.ps1`, 테스트 수, 캡처·통합 테스트 무변경(`git diff`).
- M0 뒤 옮긴 함수 본문 표본 비교(필드 경로 외 차이 없음).
- M2 뒤 repo-atlas 재실행, `docs/atlas-review.md`에 전후 표 추가(파일·함수 크기, `TuiState` 필드·메서드 수).
- 이 PC 설치본 교체 후 사용자 확인(키·마우스·안내 줄이 전과 같은지).

## 12. 다음 후보

- 첫 실행 화면 키맵 전환.
- 엔진·세션 거대 함수 분할(atlas-review 4장).
- 사용자가 키를 바꿀 수 있는 설정(키맵이 생기면 가능해짐).
