# 기록 이어 보기 · Live 저장 · 칸별 선택 복사 계획서 (keep)

- 날짜: 2026-11-29, 기준 main (0.9.0, 이 PC 설치·확인 완료)
- 작업자: agy (Gemini 4 Neon high) 3명. 오케스트레이터는 구현하지 않고 계약·병합·검증만 한다.
- 사용자 답: 다시 켰을 때 아쉬운 것 = **Live 번역 기록, 노트 칸**. 저장 위치 = **Markdown 파일**.

## 1. 목표

1. **옛 기록 이어 보기**: Live 번역 칸을 맨 위에서 더 올리면 그 전 기록을 날짜를 넘어(보관 기간 안에서) 계속 불러온다. 지금은 시작할 때 최근 300줄만 보인다.
2. **이전 노트 보이기**: 다시 켰을 때 노트 칸이 비어 있지 않게, 새 노트에 내용이 생기기 전까지 바로 전 노트를 `Previous note · 14:36` 머리말과 함께 읽기 전용으로 보여 준다.
3. **Live 저장**: `Ctrl+S`(바꿀 수 있는 동작 `save`)로 저장 칸을 열고 범위를 골라 Markdown 파일로 저장한다. 범위: 선택한 부분 / 최근 10분 / 30분 / 1시간 / 마지막 지우기(Ctrl+L) 이후 / 오늘.
4. **칸별 끌어서 선택 + Ctrl+C·Ctrl+V**: 번역·노트·Say 목록 칸 안에서 마우스로 끌면 그 칸 안에서만 글자가 선택되고, `Ctrl+C`로 복사한다. `Ctrl+V`는 Say 입력 줄에 붙여 넣는다.
5. 버전 0.10.0.

범위 밖: 답장 제안·Say 목록 저장, 노트 이어 쓰기(이전 노트에 새 키 포인트를 더하기), 저장 파일을 Obsidian·Notion으로 보내기, 단어 두 번 눌러 선택, 키보드로 선택.

## 2. 지금 모습 (확인한 사실)

- 번역 기록은 `%LOCALAPPDATA%\RTT\history\YYYY-MM-DD.jsonl`에 쌓이고(보관 기간 `history_retention_days`), 엔진 `start()`가 `load_recent_history(300)`을 `UiUpdate::HistoryLoaded`로 보낸다. TUI는 `rtt-uicommon` `history.rs` 색인으로 줄 수를 제한한다.
- 노트는 `notes\<id>.json/.md`로 저장되지만 엔진은 시작할 때 새 노트를 만들고 옛 노트를 화면에 보내지 않는다.
- 마우스는 앱이 잡고 있어서 터미널 자체 선택은 `Shift`+끌기로만 되고, 그때는 칸 경계를 무시하고 화면 전체 줄이 잡힌다.
- `Ctrl+C`는 고정 종료 키(`key_config.rs`). 붙여넣기는 `Event::Paste`가 설정 탭(키 입력)에서만 쓰인다. 클립보드 쓰기는 `rtt_uicommon::copy_text_to_clipboard`, 읽기 함수는 없다.
- 문장 번호(`SentenceId`)가 실행마다 이어지는지 보장되지 않으므로, 이번 계약은 **시각(`Timestamp`)** 으로 범위를 말한다.

## 3. 계약 (모든 작업자가 이대로 쓴다)

### 3.1 rtt-core 타입 (W2가 M0에서 넣는다)

```rust
// ui.rs
pub enum SaveRange {                         // Debug, Clone, PartialEq, Eq, Serialize, Deserialize
    LastMinutes(u32),                        // 지금부터 거꾸로
    SinceClear,                              // 이번 실행의 마지막 ClearLive 이후, 없으면 이번 실행 시작 이후
    Today,                                   // 로컬 날짜 오늘 0시 이후
    Between { from: Timestamp, to: Timestamp }, // 양끝 포함 (선택한 부분)
}
pub enum SaveOutcome {                       // Debug, Clone, PartialEq, Eq, Serialize, Deserialize
    Saved { path: String, lines: usize },
    Empty,                                   // 범위에 줄이 없음 (파일 안 만듦)
    Failed { message: String },
}
pub enum UiCommand { /* 기존 */
    LoadOlderHistory { before: Timestamp, limit: u32 },
    SaveLive { range: SaveRange },
}
pub enum UiUpdate { /* 기존 */
    HistoryOlder { entries: Vec<LogEntry>, reached_start: bool }, // 오래된 것부터, 모두 at < before
    PreviousNote(NotesView),
    SaveResult(SaveOutcome),
}
```

기존 타입·항목은 바꾸지 않는다. `lib.rs`에서 다시 내보낸다.

### 3.2 엔진 동작 (W2)

- **LoadOlderHistory**: history 파일들을 날짜 거꾸로 읽어 `at < before`인 항목 중 가장 새 `limit`개(최대 500)를 오래된 것부터 보낸다. 더 오래된 항목이 없으면 `reached_start: true`. 깨진 줄은 지금 읽기와 같은 규칙으로 건너뛴다. 기록 끄기(`history_enabled = false`)면 빈 목록 + `reached_start: true`. 파일 읽기는 엔진 스레드를 막지 않게 작업 스레드에서 한다.
- **PreviousNote**: `start()`에서 이번 실행 노트가 아닌 가장 최근 노트 기록을 읽어, 키 포인트나 요약이 하나라도 있고 7일 안에 끝난 것이면 `UiUpdate::PreviousNote(view)`를 한 번 보낸다. 노트 끄기면 보내지 않는다. 노트 파일은 바꾸지 않는다.
- **SaveLive**: history 파일에서 범위의 줄을 모아(화면에 불러온 것과 상관없이) Markdown으로 쓴다.
  - 경로: `<Documents>\RTT\Saved\Live <YYYY-MM-DD> <HHMM>-<HHMM>.md`(첫 줄·끝 줄의 로컬 시각). 같은 이름이 있으면 ` (2)`, ` (3)`…. `Saved` 폴더가 없으면 만든다. `<Documents>`는 세션 폴더가 쓰는 것과 같은 방법으로 구한다. 임시 파일 + 이름 바꾸기로 쓴다.
  - 형식:
    ```markdown
    # Live 2026-11-29 14:36–15:10

    - **14:36:05** That's a great point about the build.
      빌드에 대해 좋은 지적이에요.
    - **14:36:12** (Me) 나는 내일 다시 해 볼게.
    ```
    번역이 없거나 실패한 줄은 원문만. 화자 정보가 `Me`면 `(Me) `, `Them`·없음은 표시 안 함. 같은 문장 여러 번 기록된 것은 마지막 것만.
  - 결과 `SaveResult`. 범위에 줄이 없으면 `Empty`.
- 지금 있는 번역·답장·노트·Say 동작은 바꾸지 않는다.

### 3.3 옛 기록·이전 노트 화면 (W1)

- 번역 칸이 맨 위에 있을 때 위로 더 가면(휠·↑·PgUp) `LoadOlderHistory { before: 맨 위 항목의 at, limit: 300 }`를 보내고 맨 위에 흐린 `Loading earlier…` 줄. 받으면 위에 붙이고 **보던 위치가 움직이지 않게** 스크롤 위치를 옮긴다. `reached_start`면 맨 위에 흐린 `Start of saved history` 줄. 받는 중에는 다시 보내지 않는다.
- 날짜가 바뀌는 곳에 흐린 날짜 줄(`── Nov 28 ──`)을 넣는다(불러온 옛 기록에만, 오늘 기록 안에는 넣지 않는다).
- TUI가 들고 있는 줄은 최대 20,000줄. 넘으면 가장 오래된 것부터 버리고 다시 올라가면 다시 불러온다.
- `Ctrl+L`로 지운 뒤에는 옛 기록을 불러오지 않는다(지운 화면은 그대로 비어 있게). 다시 켜면 지금처럼 최근 300줄이 보인다.
- **이전 노트**: 현재 노트에 키 포인트도 요약도 없을 때만 `PreviousNote`를 그린다. 머리말 `Previous note · Nov 29 14:36`(흐림), 아래는 지금 노트 그리기와 같은 모양, 내보내기 상태 줄은 그리지 않는다. 현재 노트에 첫 내용이 생기면 바로 현재 노트로 바뀐다.

### 3.4 저장 칸 (W1)

- `Ctrl+S`(새 바꿀 수 있는 동작 `save`, 11개째)로 Live 탭에서 연다. F10 언어 칸과 같은 모양의 작은 칸, 새 `KeyContext::LiveSave`.
- 줄: `Selection (N lines)`(번역 칸에 선택이 있을 때만, 맨 위·기본 선택) / `Last 10 minutes` / `Last 30 minutes` / `Last hour` / `Since last clear` / `Today`. ↑/↓·클릭으로 고르고 Enter(또는 두 번 누름)로 저장, Esc로 닫기.
- 저장하면 칸을 닫고 알림: `Saved 128 lines to <경로>` / `Nothing to save in that range` / 실패 메시지. 저장 중에는 다시 보내지 않는다.
- 선택 범위는 W3의 `TuiState::selection_time_range() -> Option<(Timestamp, Timestamp)>`(번역 칸 선택일 때만 `Some`)로 얻는다. M1에서는 이 함수가 아직 없으므로 `Selection` 줄 없이 만들고, M2에서 연결한다.

### 3.5 칸별 선택·복사·붙여넣기 (W3)

- 대상 칸: 번역, 노트(이전 노트 포함), Say 목록. 입력 줄·안내 줄·상태 줄·탭 줄·답장 칸은 제외.
- 선택은 **내용 기준**: `Selection { pane, anchor: (line, col), head: (line, col) }`, `line`은 그 칸이 그리는 전체 줄 목록의 번호, `col`은 표시 칸 수(한글 2칸). 새 자막이 들어오거나 스크롤해도 선택한 글자가 그대로 선택돼 있다.
- 각 칸의 그리기 코드는 그릴 줄 목록을 만들 때 `SelectableLines`(줄 글자 + 앞 줄에서 이어진 줄인지 + 이을 때 공백을 넣을지)를 함께 채운다. 줄 목록이 바뀔 때만 다시 만든다(매 프레임 할당 금지).
- 마우스: 칸 안에서 왼쪽 누른 채 **한 칸 이상 움직이면** 선택 시작(그냥 누르기는 지금 동작 그대로: 초점·복사·클릭 대상). 끄는 동안 그 칸 밖으로 나가면 칸 가장자리에 고정, 위·아래로 나가면 한 번에 한 줄씩 스크롤. `hit.rs`에 `MouseInput::SelectStart/SelectMove/SelectEnd` 추가(경계 끌기와 겹치지 않게, 경계 위 누름은 지금처럼 경계 끌기). Shift/Ctrl/Alt는 지금처럼 무시(터미널 자체 선택 유지).
- 그리기: 선택된 칸은 테마의 반전 스타일. 선택은 칸 하나에만 있다.
- `Ctrl+C`: 선택이 있으면 복사하고(이어진 줄은 줄바꿈 없이, 원래 공백이 있던 곳만 공백) 선택을 지우고 상태 줄에 1.5초 `Copied`. 선택이 없으면 아무 일도 하지 않는다. **메인 탭(Live·Sessions·Playback·Settings)에서 `Ctrl+C`는 더 이상 종료하지 않는다**(종료는 `q`). 글자 입력 중인 화면(첫 실행 화면, 설정의 키·주소 입력, Say 입력, 이름 바꾸기)에서는 `q`가 글자라서 지금 `Ctrl+C` 동작을 그대로 둔다. `key_config.rs` 고정 키 표·안내 줄·README Key bindings를 함께 맞추고, 키맵 불변식에 이 갈래를 테스트로 고정한다.
- `Esc`·다른 곳 클릭·탭 바꾸기는 선택을 지운다(Esc는 선택이 있을 때 선택 지우기만 하고 다른 Esc 동작은 하지 않는다).
- 붙여넣기: Live 탭에서 `Event::Paste` 또는 `Ctrl+V` 키(터미널이 붙여넣기로 바꾸지 않을 때, 새 `rtt_uicommon::read_text_from_clipboard() -> Option<String>`)는 Say 입력 줄에 넣고 Say에 초점. 줄바꿈은 공백으로, 500자 제한. 설정 탭 붙여넣기는 지금 그대로.
- `TuiState::selection_time_range()`: 번역 칸 선택의 첫 줄·끝 줄이 속한 항목의 `at`.

## 4. 단계와 소유

| 단계 | 작업자 | 내용 | 소유 파일 |
|---|---|---|---|
| M0 | W2 | 3.1 타입만, 다른 크레이트는 새 항목에 명시적 빈 갈래 | `rtt-core`, 컴파일 고침에 한해 다른 크레이트 |
| M1 | W2 | 3.2 | `rtt-core`, `rtt-pipeline`, `rtt-store`, `rtt-notes`, `rtt-runtime`, `rtt-testkit` |
| M1 | W1 | 3.3·3.4(선택 줄 제외) | `rtt-tui/src/screens/live/{mod,keys,notes,render}.rs`, 새 `screens/live/save.rs`, `keymap.rs`, `key_config.rs`, `rtt-uicommon/src/history.rs` |
| M1 | W3 | 3.5 | 새 `rtt-tui/src/selection.rs`, `hit.rs`, `screens/live/{mouse,say}.rs`, `state/`, `runner.rs`(붙여넣기), `rtt-uicommon/src/clipboard.rs`, 각 칸 그리기 코드에는 `SelectableLines` 채우기와 강조만 |
| M2 | W1 | 저장 칸 `Selection` 줄 연결, README(`History`·`Saving`·`Selecting and copying` 절, Keys 표), 0.10.0, Live 캡처 | `rtt-tui`, README, 버전 파일 |

- W1·W3가 같은 파일(`screens/live/notes.rs`, `render.rs`, `state/mod.rs`)을 만질 수 있다. W3는 그 파일들에서 **선택 줄 채우기·강조 호출만** 더하고 다른 줄은 고치지 않는다. 충돌은 오케스트레이터가 둘 다 살린다.
- 새 `UiUpdate`·`UiCommand` 처리는 W1(`HistoryOlder`·`PreviousNote`·`SaveResult`)이 맡는다.

## 5. 규칙

- 기존 테스트를 지우거나 단언을 고치지 않는다. 기존 캡처는 바뀌면 안 된다(이전 노트·선택은 기본 화면에 안 보인다). M2의 Live 캡처는 새 절로 **추가**만 한다.
- 제품 함수 150줄 이하, `too_many_arguments` 새로 추가 금지, 매 프레임 할당 새로 만들지 않기.
- 사용자 `%LOCALAPPDATA%\RTT`·`Documents\RTT`를 테스트에서 건드리지 않는다(임시 폴더만).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. `npm publish`·`npm login`·push 금지.

## 6. 테스트 (최소)

- W2: 여러 날짜 파일에 걸친 LoadOlderHistory(경계 시각, limit, reached_start, 깨진 줄, 기록 끔), PreviousNote(있음·없음·내용 없음·7일 넘음·노트 끔), SaveLive 범위 6종(경계 포함), 파일 이름·중복 번호·폴더 생성·형식 스냅샷·Empty·쓰기 실패.
- W1: 위로 스크롤 → 명령 1번(받는 중 다시 안 보냄) → 붙인 뒤 보던 줄 그대로, 날짜 줄, reached_start 줄, 20,000줄 제한, Ctrl+L 뒤 불러오지 않음, 이전 노트 → 현재 노트 전환, 저장 칸 키·클릭·결과 알림, `save` 키 바꾸기·충돌, 불변식 I-1~I-3에 LiveSave.
- W3: 끌기 선택(한 칸 움직여야 시작, 그냥 누르기 동작 유지), 칸 경계 고정·끌어서 스크롤, 새 자막 들어와도 선택 유지, 한글 폭, 이어진 줄 복사 규칙(영어 공백·한글), Ctrl+C 선택 있음/없음, Esc, 붙여넣기(Paste 이벤트·Ctrl+V·줄바꿈·500자), `selection_time_range`.

## 7. 오케스트레이터 확인

- 병합마다 `check.ps1`, 테스트 수, 소유 범위, 기존 캡처·통합 테스트 파일 무변경.
- headless: 임시 `RTT_DATA_DIR`에 여러 날짜 history와 노트를 만들어 가짜 화면으로 옛 기록 불러오기·이전 노트·저장 파일 내용 확인(저장 폴더도 임시로 바꿀 수 있게 엔진에 주입 지점이 있어야 한다).
- 릴리스 빌드·`check-imports`·`npm-smoke` → 이 PC 설치 → 사용자 확인 → 게시.

## 8. 정할 것 (기본안)

- D-1: 이전 노트는 보여 주기만 하고 이어 쓰지 않는다.
- D-2: `Ctrl+C`는 복사 전용(메인 탭에서 종료하지 않음, 종료는 `q`). 사용자 결정.
- D-3: 저장 파일은 `Documents\RTT\Saved`. Say 문장은 저장 파일에 넣지 않는다.
- D-4: 0.9.0은 지금 따로 게시한다(사용자 확인 완료). 이번 것은 0.10.0.


## 9. 고친 사실과 결정 (작업 중 확인, 2026-11-29)

- 2장 정정: 지금은 시작할 때 **0줄**을 불러온다(`rtt-runtime/src/assembly.rs` `history_load_limit = 0`, live-clear-plan L-1 "빈 화면으로 시작"). 사용자가 말한 "다시 켜면 날아가는 기록"이 바로 이것이다.
- 문장 번호는 실행마다 1부터 다시 시작한다(`rtt-captions` segmenter `next_id: 1`). 그래서 옛 기록을 새 번역과 같은 번호 표에 넣으면 새 문장이 옛 줄을 덮어쓴다.
- 결정 K-1: 엔진의 L-1(0줄, 문맥·답장에 옛 줄 안 섞임)과 기존 테스트는 그대로 둔다. 대신 **TUI가 시작할 때 `LoadOlderHistory { before: 지금, limit: 300 }`을 한 번 보내** 지난 기록을 번역 칸 위쪽에 보여 준다.
- 결정 K-2: `HistoryOlder`로 받은 줄은 **읽기 전용 옛 기록 묶음**으로 따로 들고, `SentenceId`로 찾는 표(갱신·번역 도착)에 넣지 않는다. 옛 기록과 이번 실행 기록 사이에 흐린 `── Earlier ──`(또는 날짜 줄) 구분선. `Ctrl+L`은 옛 기록 묶음도 지우고 그 뒤로는 불러오지 않는다(3.3 그대로).
