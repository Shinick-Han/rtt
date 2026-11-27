# RTT Live 탭 노트 합치기·마우스 조작 계획서 (liveui-plan)

상태: 초안(2026-11-27). 버전 목표 0.6.0. 구속력 있는 명세. 작업자 지시서: `docs/tasks/W1-liveui.md`, `W2-liveui.md`, `W3-liveui.md`. 커밋·보고 형식은 `docs/tasks/COMMON.md`(소유표는 이 문서 6장이 대신한다).

## 1. 목표

1. 키노트와 요약을 실시간 번역과 **같은 Live 탭 안에서** 본다. 별도 `Notes` 탭은 없앤다.
2. 모든 화면을 **마우스로도** 조작할 수 있다: 탭, 아래 안내 줄의 키, 목록 줄, 답변 후보, 설정 줄, 고르기 목록, 첫 실행 화면, 재생 위치.
3. 키보드 동작은 그대로 둔다. 마우스는 이미 있는 키 동작을 같은 결과로 부르는 두 번째 입구다.

범위 밖: 노트 생성·저장·내보내기 엔진(`rtt-llm`, `rtt-pipeline`, `rtt-notes`), 번역·답변 프롬프트, 지난 세션의 노트 보기(11장 후보), 마우스 올림(hover) 효과, 오른쪽 클릭 메뉴, 드래그.

## 2. 지금 구조 (확인한 사실)

- 화면은 `crates/rtt-tui` 한 crate. `render.rs`(4,664줄)와 `state.rs`(4,406줄)가 크고 여러 화면이 함께 산다.
- 입력은 `runner.rs`의 두 루프(첫 실행 `OnboardingState`, 본 화면 `TuiState`)가 `Event::Key`·`Paste`·`Resize`만 받는다. 마우스 이벤트는 켜지 않았다(`terminal.rs`는 `EnableBracketedPaste`만).
- 탭: `Live · Sessions · (Playback) · Notes · Settings`(`TuiState::visible_tabs`). F8은 요약을 요청하고 Notes 탭으로 옮긴다(notes-plan N-U4).
- Live 탭 배치(`render_live_content`): 위에서부터 기록(`render_history`), F10 언어 패널 또는 답변 후보, 알림. 40×10보다 작으면 테두리 없는 Live만(`render_frameless_live`).
- Notes 탭 그리기는 `render_notes_content`, 스크롤 상태는 `notes_follow`·`notes_scroll_top`·`sync_notes_scroll_metrics`.
- 재생에는 `SessionCommand::SeekTo(ms)`·`SeekToLine(i)`가 이미 있다.
- `tui.json`은 `rtt-session/src/config.rs`의 `TuiConfig`(필드별로 기본값을 채우는 관대한 읽기).
- crossterm 0.29(`Cargo.lock`)는 마우스 이벤트를 지원한다. 새 외부 의존성은 필요 없다.

## 3. Live 탭 배치 (L 규칙)

- **L-1** 탭: `Live · Sessions · (Playback) · Settings`. `ActiveTab::Notes`를 없앤다(M0).
- **L-2 나란히 배치**: Live 테두리 안쪽 폭이 **100칸 이상**이면 번역 영역(왼쪽)과 노트 영역(오른쪽)을 나란히 그린다. 노트 폭 = `max(36, 안쪽 폭의 40%)`. 사이에 세로선 `│` 한 칸(테두리와 같은 흐린 색).
- **L-3 위아래 배치**: 100칸 미만이면 노트 영역을 아래에 둔다. 높이 = `clamp(안쪽 높이 × 35%, 5, 12)`줄, 위에 가로선 한 줄. 이 가로선 왼쪽에 ` Notes ` 글자(흐린 색, 초점이 있으면 굵게). 번역 영역이 6줄보다 작아지면 노트 영역을 그리지 않는다.
- **L-4 번역 영역 안의 것**: 답변 후보, F10 언어 패널, 알림은 번역 영역 아래쪽에 지금 규칙(R4-3 빈 줄 포함) 그대로 붙는다. 위아래 배치에서 답변 후보나 언어 패널이 열려 있는 동안은 노트 영역을 잠시 숨긴다(닫으면 다시 보인다).
- **L-5 노트 영역 내용**: 지금 Notes 탭 내용 그대로(머리줄, 키노트, `Summary · HH:MM`, 요약 스트리밍, N-C1/N-C2 안내, 내보내기 상태). 좁은 폭 처리도 지금 규칙(머리줄 두 줄로 나누기) 그대로.
- **L-6 보이기/숨기기**: `n`(한글 입력 상태 `ㅜ`, `// hangul-ok`)로 노트 영역을 켜고 끈다. 값은 `tui.json`의 `notes_pane`(기본 `true`)에 저장한다. 노트가 꺼져 있고(`Live notes Off`) 보여 줄 키노트·요약이 없으면 `notes_pane`이 `true`여도 자리를 차지하지 않는다. 이때 `n`을 누르면 N-C2 안내와 함께 보인다(다시 누르면 숨김).
- **L-7 초점**: Live 탭에서 `←`/`→`로 번역/노트 영역 초점을 옮긴다(답변 후보·언어 패널이 열려 있을 때는 지금 동작 그대로). ↑↓ PgUp PgDn End는 초점 영역을 스크롤한다. Home은 노트 영역에서만(지금 Notes 탭 규칙). 초점 표시는 노트 영역 이름 ` Notes `(위아래 배치) 또는 노트 머리줄 제목(나란히 배치)을 굵게 하는 것 하나뿐. 노트 영역이 안 보이면 초점은 번역 영역.
- **L-8 F8**: Live에서는 요약을 요청하고 노트 영역을 보이게 하며(`notes_pane`을 `true`로 저장하지는 않는다 — 이번 실행 동안만) 노트 영역이 요약을 따라가게 한다. 초점은 그대로. Sessions·Playback에서는 요약을 요청하고 Live로 옮긴다. Settings·첫 실행·이름 바꾸기·파일 탐색기 안에서는 무시(지금과 같다).
- **L-9 지우기**: Ctrl+L, F4는 지금 그대로. 노트 영역은 새 `NotesView`를 따라간다.
- **L-10 작은 창**: 40×10 미만 테두리 없는 Live에는 노트 영역이 없다.
- **L-11 안내 줄**: 안쪽 폭 100칸 이상일 때만 Live 안내 줄 맨 앞 후보에 `F8 Summary · n Notes`를 덧붙인다. 100칸 미만 후보 목록과 문구는 바꾸지 않는다(80×24에서 지금 줄 그대로).

## 4. 마우스 (M 규칙)

- **M-1 같은 결과**: 마우스로 하는 모든 일은 이미 있는 키 동작과 결과(`(bool, TuiAction)`과 상태 변화)가 같아야 한다. 마우스에만 있는 동작은 세 가지뿐: 휠 스크롤 위치, 영역 초점 옮기기, 재생 막대 위치 클릭(`SeekTo`, 이미 있는 명령).
- **M-2 받는 입력**: 왼쪽 버튼 누름(`MouseEventKind::Down(Left)`), 같은 대상 더블클릭(첫 클릭 뒤 400ms 안, 같은 칸 ±1), 휠 위/아래. 오른쪽·가운데 버튼, 드래그, 이동, 놓기는 무시한다. 수정키(Shift/Ctrl/Alt)가 눌린 마우스 이벤트도 무시한다.
- **M-3 휠**: 포인터 아래 영역에 ↑/↓ 키를 3번 보낸 것과 같다(목록이면 선택이 움직인다). Live에서는 포인터 아래 영역(번역/노트)을 스크롤하고 초점은 바꾸지 않는다.
- **M-4 클릭 대상 지도**: 그리는 쪽이 매 프레임 `HitMap`에 (사각형, `HitTarget`)을 등록한다. 마우스 처리는 가장 최근 프레임의 지도만 본다. 겹치면 나중에 등록한 것이 이긴다. 어디에도 안 맞으면 아무것도 안 한다.
- **M-5 안내 줄 버튼**: 아래 테두리 안내 줄의 각 `키 설명` 묶음(예: `F2 Record`)이 버튼이다. 클릭하면 그 키(`HitTarget::Key`)를 누른 것과 똑같이 처리한다. 첫 실행 화면의 안내 줄도 같다.
- **M-6 탭**: 위 테두리의 탭 이름을 클릭하면 그 탭으로 옮긴다(Tab 순환과 같은 정리: `pending_trash`, `pending_key_remove` 해제).
- **M-7 상태 줄**: Live 탭에서 상태 줄의 모드 글자 = F3, 마이크 글자 = F9, 언어 글자 = F10. 비용 글자는 대상 아님.
- **M-8 모달**: 키 입력을 다 가져가는 상태(이름 바꾸기, 파일 탐색기, F10 언어 패널, 설정 하위 화면)에서는 그 상태가 등록한 대상과 안내 줄 버튼만 받는다. 바깥을 클릭해도 닫지 않는다.
- **M-9 키 입력 화면에서는 마우스를 끈다**: 첫 실행 키 입력 단계와 설정의 키 입력 화면이 떠 있는 동안 마우스 캡처를 끈다(오른쪽 클릭 붙여넣기와 글자 선택이 터미널 기본 동작대로 되도록). `TuiState::wants_mouse_capture()`·`OnboardingState::wants_mouse_capture()`가 알려 주고 runner가 프레임마다 맞춰 켜고 끈다.
- **M-10 설정으로 끄기**: `tui.json`의 `mouse`(기본 `true`). `false`면 캡처를 켜지 않고 지도도 쓰지 않는다. 설정 탭에는 넣지 않는다.
- **M-11 모양**: 올림 효과·밑줄·새 색 없음. 화면 모양은 L-7 초점 표시 말고는 바뀌지 않는다.
- **M-12 터미널 복구**: 종료·오류·panic 때 `DisableMouseCapture`를 `DisableBracketedPaste`와 같은 자리에서 반드시 보낸다(`terminal.rs`의 세 곳).

### 4.1 화면별 대상

| 화면 | 클릭 | 더블클릭 | 휠 |
|---|---|---|---|
| 탭, 안내 줄, 상태 줄 | M-5·M-6·M-7 | — | — |
| Live 번역 영역 | 초점 | — | 번역 스크롤 |
| Live 노트 영역 | 초점 | — | 노트 스크롤 |
| 답변 후보 `1`~`3` | 그 번호 키(복사) | — | — |
| F10 언어 패널 | 줄 클릭 = 그 줄로 이동, 값의 `‹`/`›` = ←/→ | — | ↑/↓ |
| Sessions 목록 | 그 줄 선택 | Enter(열기) | 선택 이동 |
| 파일 탐색기 | 그 줄 선택 | Enter | 선택 이동 |
| Playback 대본 | 그 줄 선택 | Enter(그 줄로 이동) | 선택 이동 |
| Playback 진행 막대 | 클릭한 칸 비율로 `SeekTo(ms)` | — | — |
| Settings 목록 | 그 줄 선택, 이미 선택된 줄이면 Enter | Enter | 선택 이동 |
| 언어 편집(설정) | 값 클릭 = → | — | — |
| 모델·내보내기 대상 고르기 | 그 줄 선택 | Enter | 선택 이동 |
| 첫 실행 화면 | 안내 줄 버튼, 모델 목록 줄 | 모델 줄 Enter | 선택 이동 |

값의 `‹`/`›` 표시가 지금 없는 곳에는 새로 그리지 않는다(그 경우 값 클릭 = →).

## 5. 계약 (M0이 `main`에 넣는다)

### 5.1 새 파일 `crates/rtt-tui/src/hit.rs`

```rust
/// What a screen cell does when clicked (liveui-plan 4장).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HitTarget {
    Tab(ActiveTab),
    /// Same as pressing this key (hint-bar buttons, status bar, ‹ ›).
    Key(KeyCode),
    LivePane,
    NotesPane,
    ReplyOption(usize),
    LangPanelRow(LangPanelRow),
    SessionRow(usize),
    ExplorerRow(usize),
    PlayerLine(usize),
    /// Progress bar cells: `x0` is the first cell, `width` the bar width.
    PlayerProgress { x0: u16, width: u16 },
    SettingsRow(usize),
    PickerRow(usize),
}

#[derive(Debug, Default)]
pub struct HitMap { /* Vec<(Rect, HitTarget)> */ }
impl HitMap {
    pub fn clear(&mut self);
    pub fn push(&mut self, area: Rect, target: HitTarget);
    /// Last pushed match wins.
    pub fn hit(&self, x: u16, y: u16) -> Option<HitTarget>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseInput {
    Click { target: HitTarget, x: u16, y: u16 },
    DoubleClick { target: HitTarget, x: u16, y: u16 },
    Wheel { target: HitTarget, down: bool },
}

/// Turns raw crossterm events into [`MouseInput`] (M-2, double-click timing).
#[derive(Debug, Default)]
pub struct MouseTracker { /* last click (target, x, y, Instant) */ }
impl MouseTracker {
    pub fn classify(&mut self, ev: MouseEvent, map: &HitMap, now: Instant) -> Option<MouseInput>;
}

pub const DOUBLE_CLICK_MS: u64 = 400;
pub const WHEEL_STEP: usize = 3;
```

`Key(KeyCode)`은 수정키 없는 `KeyEvent::new(code, KeyModifiers::NONE)`(Press)로 바꿔 `handle_key`에 넘긴다. 수정키가 필요한 버튼(`Ctrl+L`, `Shift+Tab`)은 `HitTarget::Key` 대신 M0이 `Key` 옆에 `KeyWith(KeyCode, KeyModifiers)`를 더해도 된다 — 더하면 보고서에 적는다.

### 5.2 `TuiState`와 `OnboardingState`

```rust
impl TuiState {
    pub fn hit_map_mut(&mut self) -> &mut HitMap;   // renderers push here
    pub fn handle_mouse(&mut self, ev: MouseEvent, now: Instant) -> (bool, TuiAction);
    pub fn select_tab(&mut self, tab: ActiveTab) -> bool; // M-6, same cleanup as cycle_tab
    pub fn wants_mouse_capture(&self) -> bool;           // M-9, M-10
}
impl OnboardingState {
    pub fn hit_map_mut(&mut self) -> &mut HitMap;
    pub fn handle_mouse(&mut self, ev: MouseEvent, now: Instant) -> (bool, OnboardingAction);
    pub fn wants_mouse_capture(&self) -> bool;
}
```

`TuiState::handle_mouse` 순서(M0이 쓰고 이후 고정):
1. `mouse`가 꺼져 있으면 `(false, None)`.
2. `MouseTracker::classify`. `None`이면 끝.
3. `Key`/`KeyWith` → `handle_key`와 똑같이. `Tab` → `select_tab`.
4. M-8 모달 거르기.
5. 나머지는 대상 종류에 따라 `self.mouse_live(input, now)`, `self.mouse_browse(input, now)`, `self.mouse_settings(input, now)`로 보낸다. 세 함수는 각각 새 파일 `mouse_live.rs`, `mouse_browse.rs`, `mouse_settings.rs`의 `impl TuiState` 블록에 있고, M0에서는 `(false, TuiAction::None)`을 돌려주는 빈 함수다.

| 함수 | 받는 대상 |
|---|---|
| `mouse_live` | `LivePane`, `NotesPane`, `ReplyOption`, `LangPanelRow` |
| `mouse_browse` | `SessionRow`, `ExplorerRow`, `PlayerLine`, `PlayerProgress` |
| `mouse_settings` | `SettingsRow`, `PickerRow`(설정 탭 안) |

`OnboardingState::handle_mouse`는 W3 몫(M0은 `Key`만 처리하고 나머지는 빈 처리).

### 5.3 `tui.json` (`rtt-session/src/config.rs`)

```rust
/// Mouse input (liveui-plan M-10).
#[serde(default = "default_true")] pub mouse: bool,
/// Notes pane shown in the Live tab (liveui-plan L-6).
#[serde(default = "default_true")] pub notes_pane: bool,
```
옛 `tui.json`(두 키 없음)은 둘 다 `true`로 읽힌다. `notes_pane` 저장은 이미 있는 `tui.json` 쓰기 경로를 쓴다.

### 5.4 runner·terminal

- `terminal.rs`: 들어갈 때 `EnableMouseCapture`는 하지 않는다(runner가 `wants_mouse_capture`에 맞춰 켠다). 나갈 때·panic 복구 때는 항상 `DisableMouseCapture`(M-12).
- `runner.rs` 두 루프: `Event::Mouse(ev)` → `handle_mouse`. 그리기 직전에 `hit_map_mut().clear()`. 그린 뒤 `wants_mouse_capture()`가 바뀌었으면 `EnableMouseCapture`/`DisableMouseCapture`.

### 5.5 테스트 도우미 (`crates/rtt-tui/src/test_support.rs`, `#[doc(hidden)] pub`)

`render_to_buffer(state, w, h) -> Buffer`, `find_text(buf, "Settings") -> Option<(u16, u16)>`, `click(state, x, y, now)`, `double_click(...)`, `wheel(state, x, y, down, now)`, 같은 것을 `OnboardingState`용으로도. 마우스 테스트는 실제 좌표를 쓰지 않고 `find_text`로 찾은 좌표를 쓴다.

### 5.6 M0의 Notes 탭 정리

M0은 `ActiveTab::Notes`를 없애고 Live 안쪽 아래에 지금 `render_notes_content`를 고정 높이(L-3 공식)로 그리는 **임시 배치**까지만 한다. F8은 Live로 옮기게 바꾼다. 나머지 L 규칙(나란히 배치, 숨기기, 초점, 휠)은 W1 M1. 기존 Notes 탭 테스트는 같은 내용이 Live 노트 영역에 보이는지로 고친다.

## 6. 소유

| 작업자 | M0 | M1 / M2 |
|---|---|---|
| W1 | `hit.rs`(새), `test_support.rs`(새), `mouse_live.rs`·`mouse_browse.rs`·`mouse_settings.rs` 빈 함수, `terminal.rs`, `runner.rs`, `lib.rs`, `state.rs`의 `handle_mouse`·`select_tab`·`wants_mouse_capture`·`ActiveTab`·`visible_tabs`·F8, `render.rs`의 `render_tui`·`render_framed`·`render_top_border_tabs`·`render_bottom_border_hints`(버튼 등록 포함), 5.6, `rtt-session/src/config.rs`, `onboarding.rs`의 `handle_mouse` 뼈대와 안내 줄 버튼 등록 | M1: `mouse_live.rs`, `render.rs`의 Live 쪽(`render_live_content`, `render_history*`, `render_dialogue_*`, `render_notes_content`, `build_notes_markdown_lines`, `build_reply_lines`, `build_lang_panel_lines`, `build_alert_lines`, `render_status_bar`, `render_frameless_*`), `state.rs`의 Live·노트 키 처리와 스크롤 |
| W2 | — | M1: `mouse_browse.rs`, `render.rs`의 `render_sessions_content`·`render_player_content`·`render_player_progress_bar`, `explorer.rs`, `state.rs`의 Sessions·Playback·탐색기·이름 바꾸기 키 처리 |
| W3 | — | M1: `mouse_settings.rs`, `settings_ui.rs`, `onboarding.rs`(M0 뼈대 이후), `state.rs`의 `handle_settings_key`. M2: `README.md`(마우스·노트 영역 단락), 버전 0.6.0(`Cargo.toml`, `package.json`, `node scripts/sync-version.mjs`) |

- `render.rs`·`state.rs`는 함수 단위로 나눠 가진다. 남의 함수는 고치지 않고, 파일 전체 재정렬·포맷 변경도 하지 않는다(`cargo fmt`가 바꾸는 것만 허용). 병합 충돌은 오케스트레이터가 푼다.
- 남의 함수나 5장 계약을 바꿔야 하면 `question` 보고(C-CCR). 새 외부 의존성 없음. 다른 crate는 고치지 않는다(`rtt-session/src/config.rs`는 W1 M0만).

## 7. 단계

1. **M0** (W1 혼자): 5장 전부. 앱 동작 변화는 Notes 탭이 Live 아래로 들어간 것(5.6), 탭·안내 줄 버튼 클릭, M-9·M-10·M-12뿐. 오케스트레이터가 `check.ps1`로 확인하고 `main`에 병합한다.
2. **M1** (W1·W2·W3 병렬): 각자 `git merge main`으로 M0을 받고 자기 범위. 오케스트레이터가 하나씩 병합하고 병합마다 `check.ps1`.
3. **M2** (W3): README, 버전 0.6.0.
4. 오케스트레이터 확인(9장) → 사용자 확인(실제 터미널에서 마우스) → 공개(이 PC에서 `npm publish`, 웹 승인).

## 8. 테스트 (창 없이 `TestBackend`)

- **UT-1** (W1 M0) `HitMap`·`MouseTracker`: 겹침, 더블클릭 400ms·칸 ±1, 오른쪽 버튼·드래그·수정키 무시.
- **UT-2** (W1 M0) 버튼 = 키: 80×24와 120×30에서 각 탭의 안내 줄에 등록된 모든 `Key` 대상에 대해, 같은 방법으로 만든 두 상태에 클릭과 키를 각각 보내 `(bool, TuiAction)`과 `active_tab`이 같은지 본다. 첫 실행 화면도.
- **UT-3** (W1 M0) 탭 클릭, `mouse: false`, M-9(키 입력 화면에서 `wants_mouse_capture() == false`), M-12(가짜 `TerminalOps`로 나갈 때·panic 때 `DisableMouseCapture`가 불림), `tui.json` 옛 파일 읽기.
- **UT-4** (W1 M1) 120×30 나란히, 80×24 위아래, 52×16 위아래, 6줄 규칙, `n` 숨기기와 저장, Live notes Off일 때 자리 없음, ←→ 초점, 휠이 포인터 아래 영역만 스크롤, F8(Live·Sessions에서), 답변 후보 클릭 = 복사, 언어 패널 클릭, 상태 줄 클릭, L-11 안내 줄.
- **UT-5** (W2 M1) Sessions·탐색기·대본 클릭/더블클릭/휠, 진행 막대 클릭 → `SeekTo` 값(처음 칸 0, 끝 칸 길이, 중간 비율), 이름 바꾸기 중 목록 클릭 무시.
- **UT-6** (W3 M1) 설정 줄 클릭/두 번 클릭/휠, 모델·대상 고르기 클릭, 언어 편집 값 클릭, 키 입력 화면 M-9, 첫 실행 각 단계 버튼과 모델 목록 클릭.
- **캡처**: W1이 Live(노트 없음, 키노트 여러 개, 요약 중, 답변 후보 열림)를 120×30·80×24·52×16으로 `reports/W1-liveui-captures.md`에. 지어낸 글만.

## 9. 수용 기준과 확인

1. `scripts/check.ps1` 통과(fmt, clippy `-D warnings`, 테스트, 버전, 한글 검사).
2. 80×24 Live 안내 줄과 문구는 지금과 같다(L-11). Notes 탭 문구(N-C1, N-C2, N-C7, N-C8)는 노트 영역에서 그대로.
3. 오케스트레이터 확인: 캡처 검토, 릴리스 빌드, `check-imports`, `npm-smoke`. 실제 터미널 마우스 확인은 사용자(창을 띄우는 일이라 오케스트레이터가 하지 않는다): 탭·안내 줄 클릭, 휠, 더블클릭, 키 입력 화면 오른쪽 클릭 붙여넣기, 종료 후 터미널에서 마우스 글자 선택이 다시 되는지.

## 10. 결정 (기본값, 사용자 확인 대상)

- **D-1** 100칸 이상 나란히, 미만 위아래(노트 영역 35%, 5~12줄).
- **D-2** Notes 탭을 완전히 없앤다.
- **D-3** `n` 보이기/숨기기, `←`/`→` 초점.
- **D-4** 마우스 기본 켬. 켜져 있으면 rtt 화면에서 글자를 드래그로 고르려면 Windows Terminal에서 Shift+드래그. `tui.json` `"mouse": false`로 끈다.
- **D-5** 왼쪽 클릭·더블클릭·휠만. 올림 효과·오른쪽 클릭 메뉴·드래그 없음.
- **D-6** 0.6.0, 이 PC에서 올리기(웹 승인).

## 11. 다음 후보

- 지난 세션 노트를 Playback에서 보기.
- 스크롤 막대 드래그, 노트 영역 폭 조절.
- 설정 탭에 `Mouse`, `Notes pane` 줄.
