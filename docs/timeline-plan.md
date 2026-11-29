# Timeline 막대와 구간 요약 (timeline, 1차) — 0.11.0에 포함

사용자 결정 (2026-11-29):
- 두 번에 나누어 진행한다.
- 1차에서 할 일
  - 끌어서 선택한 부분을 요약한다.
  - Live 아래쪽에 얇은 가로 timeline 막대를 둔다.
  - 막대 위에서 구간을 골라 요약한다.
  - 요약 결과는 따로 보는 칸에 띄운다.
- 막대가 보여 주는 범위는 **불러온 기록의 처음부터 지금까지**다.
- 막대를 클릭하면 번역 기록도 그 위치로 이동한다.
- 2차에서 할 일(7장)
  - 메모 붙이기와 키 포인트 지정
  - 메모는 노트 파일과 Obsidian·Notion 내보내기에 포함한다.
  - 마우스를 올렸을 때만 표시(hover)한다.
- 0.11.0은 1차와 2차를 모두 마친 뒤에 낸다.

## 1. 지금 있는 부품 (확인한 사실)

- `rtt-store` `load_history_in_range(data_dir, from, to)`는 기록 파일에서 `[from, to]` 사이 줄을 오래된 순서로 가져온다. 이 함수는 keep 라운드의 `SaveLive`가 쓴다.
- `rtt-core` `SaveRange::Between { from, to }`와 `UiCommand::SaveLive`가 있다. 엔진의 `on_save_live`/`resolve_save_range`와 `PipelineAction::SaveLive`가 처리하며, 저장 폴더는 `Documents\RTT\Saved`다.
- `TuiState::selection_time_range()`는 번역 칸에서 선택한 줄의 시작·끝 시각을 준다.
- 요약 지시문, `SummaryRequest`, 30만 자 상한(`NOTES_MAX_TRANSCRIPT_CHARS`), 비용 집계, 노트 모델 선택이 이미 있다.
- 번역 칸의 기록 줄은 각각 시각을 가진다. 위로 올려 옛 기록을 더 불러오면 그 줄들도 앞에 붙는다.
- 마우스 처리에는 경계선·스크롤바 끌기 경로와 `chrome::scrollbar_scroll_top`이 있다.
- 팝업에는 Settings 팝업의 그리기와 모달 규칙(키가 뒤 화면으로 새지 않음)이 있다.

## 2. 구간 요약 (엔진)

- R-1: 새 명령 `UiCommand::RequestRangeSummary { from: Timestamp, to: Timestamp }`.
- R-2: 엔진이 기록 저장을 확인하고 `load_history_in_range`로 그 구간 줄을 불러온다. `SaveLive`처럼 IO 작업으로 처리한다(`PipelineAction::LoadRangeLines`와 `PipelineInput::RangeLinesLoaded`, 이름은 W1이 정한다).
  - 기록 저장이 꺼져 있으면 `History is off. Nothing to summarize.`를 낸다.
  - 줄이 0개면 `No saved captions in this range.`를 낸다.
- R-3: 불러온 줄로 `SummaryRequest`를 만든다.
  - `title` = `Range 14:02–14:35` 형식이다. 날짜가 오늘이 아니면 `Nov 28 14:02–14:35`, 이틀 이상에 걸치면 양쪽에 날짜를 붙인다.
  - `keynotes` = 빈 목록.
  - 30만 자 상한은 노트 요약과 같은 규칙으로 지킨다(최근 줄 우선, `truncated`).
  - 노트 요약 모델과 지시문을 그대로 쓴다. 비용은 지금 통계에 합친다.
- R-4: 구간 요약은 **현재 노트와 완전히 분리**한다. 노트 파일, Obsidian·Notion 내보내기, 브리프 검토, 노트 칸의 요약 상태를 건드리지 않는다.
- R-5: 한 번에 하나만 돈다. 새 요청이 오면 이전 작업 결과는 job id로 버린다. `Ctrl+L`은 구간 요약에 영향이 없다.
- R-6: 결과 알림은 `UiUpdate::RangeSummary(RangeSummaryView)`로 보낸다. `RangeSummaryView`에는 `from`, `to`, `title`, `state`가 들어간다. `state`는 `Loading`, `Writing(text)`, `Done { text, at }`, `Failed(message)` 중 하나다. 노트 요약처럼 스트리밍한다.
- R-7: 새 명령 `UiCommand::SaveRangeSummary`는 마지막으로 끝난 구간 요약을 `Documents\RTT\Saved\Summary 2026-11-29 1402-1435.md`로 저장한다. 결과는 기존 `SaveOutcome` 알림 경로로 알린다. 파일에는 다음이 들어간다.
  - 제목
  - 구간
  - 만든 시각
  - 모델
  - 요약 본문

## 3. Timeline 막대 (화면)

- T-1 위치: Live 탭 안쪽 맨 아래, Say 칸 아래에 1줄을 둔다. 폭은 화면 전체다. 프레임 없는 작은 화면 모드에서는 그리지 않는다.
  - 높이가 모자라면 노트 칸(지금 규칙)이 먼저 숨고, 그다음 timeline, 그다음 Say 순서로 숨는다.
  - 기록 줄이 하나도 없으면 막대는 `─` 선만 그린다. 클릭해도 아무 일이 없다.
- T-2 범위: 번역 칸에 불러온 기록의 첫 줄 시각부터 지금까지다. 옛 기록을 더 불러오면 시작이 앞으로 늘어난다. `Ctrl+L`로 화면을 지우면 남은 줄 기준으로 다시 계산한다.
- T-3 시간 압축: 비어 있는 시간이 **10분보다 길면** 그 간격을 1칸 `┊`로 줄인다. 밤사이처럼 긴 공백 때문에 막대 대부분이 비는 것을 막기 위해서다. 남은 칸은 기록이 있는 시간에 비례해 나눈다. 칸 → 시각, 시각 → 칸 계산은 `timeline.rs`의 순수 함수 한 곳에서 하고 단위 테스트를 붙인다.
- T-4 모양: 꾸밈 없이 글자만 쓴다.
  - 왼쪽 끝에는 시작 시각 `09:12`를 둔다. 날짜가 오늘이 아니면 `Nov 28`을 쓴다.
  - 오른쪽 끝에는 `now`를 둔다.
  - 그 사이 트랙은 흐린 `─`이다.
  - 번역 칸에 지금 보이는 줄 구간은 `━`(theme rule 색)로 그린다.
  - 막대에서 고른 구간은 선택 색으로 그린다.
  - 키 포인트와 메모 표시는 2차에서 넣는다.
- T-5 클릭: 막대를 누르고 움직이지 않은 채 떼면 그 칸 시각에 가장 가까운 기록 줄이 번역 칸 맨 위에 오도록 이동한다. 따라가기는 풀린다. 맨 오른쪽 칸(`now`)을 누르면 따라가기로 돌아간다. 이동은 기존 스크롤 함수로 차이만큼 한다(sbdrag SB-4와 같은 규칙). 선택과 초점은 그대로다.
- T-6 끌기: 막대 위에서 누른 채 움직이면 구간을 고른다. 끄는 동안 고른 구간이 선택 색으로 바로 보인다. 떼면 구간이 정해지고, 막대 오른쪽 `now` 앞에 `Shift+F8 Summarize 14:02–14:35 · Esc` 안내가 나온다. 폭이 모자라면 `Shift+F8 Summarize`만 나온다. `Esc`를 누르거나 막대를 다시 클릭하면 고른 구간이 풀린다.
- T-7 휠: 막대 위에서 굴린 휠은 번역 칸 휠과 같다.

## 4. 구간 요약 열기와 요약 칸 (화면)

- S-1 새 동작 `range_summary`: 기본 키는 `Shift+F8`이고 `"keys"`에서 바꿀 수 있다. 바꿀 수 있는 동작은 13개가 된다. 누르면 다음 순서로 처리한다.
  1. 번역 칸에 선택이 있으면 `selection_time_range()` 구간을 요약한다.
  2. 그렇지 않고 막대에서 고른 구간이 있으면 그 구간을 요약한다.
  3. 둘 다 없고 마지막 구간 요약이 있으면 그 칸을 다시 연다.
  4. 아무것도 없으면 `Select lines or drag on the timeline first.`를 알린다.
- S-2 안내 줄: 번역 칸에 선택이 있을 때 아래 안내 줄에 `Shift+F8 Summarize`가 나오고, 클릭할 수 있다. F8(노트 요약)의 동작은 그대로다.
- S-3 요약 칸: Settings 팝업과 같은 가운데 팝업이고 모달 규칙도 같다.
  - 머리줄은 `Summary · Nov 29 14:02–14:35`이다.
  - 본문은 노트 요약과 같은 Markdown 줄 그리기를 쓰고, 스트리밍을 그대로 보여 준다.
  - 스크롤은 `↑↓ PgUp PgDn Home End`, 휠, 스크롤바 끌기로 한다(`ScrollTarget`에 `RangeSummary`를 추가한다).
  - 아래 안내 줄은 `Ctrl+S Save · c Copy · Esc Close`이다.
    - `c`는 본문 전체를 클립보드에 복사한다.
    - `Ctrl+S`는 `SaveRangeSummary`를 보내며, 요약이 `Done`일 때만 동작한다.
  - 실패하면 본문에 오류 문구를 쓰고 `Shift+F8 Retry`를 보여 준다.
- S-4: `Esc`나 팝업 밖 클릭으로 닫아도 결과는 남는다. 다음 구간 요약을 시작할 때까지 S-1의 3번 경로로 다시 열 수 있다. 쓰는 중에 닫으면 계속 받아 두었다가 다시 열 때 보여 준다.
- S-5: 요약 칸이 열려 있을 때 `Shift+F8`은 새 요청을 보내지 않고 칸을 닫는다.

## 5. 계약 (C0, W1이 먼저 넣고 오케스트레이터가 바로 main에 합친다)

- C0-1 `rtt-core`:
  - `UiCommand::RequestRangeSummary { from, to }`, `UiCommand::SaveRangeSummary`
  - `UiUpdate::RangeSummary(RangeSummaryView)`, `RangeSummaryView`, `RangeSummaryState`
  - serde 왕복 테스트
- C0-2 엔진: 새 명령 갈래는 비워 두고 아무 일도 하지 않는다.
- C0-3 `rtt-tui`:
  - `KeyAction::RangeSummary`(이름 `range_summary`, 기본 `Shift+F8`)와 `Action` 갈래를 넣는다. 갈래는 비워 둔다.
  - `ScrollTarget::RangeSummary`를 넣는다.
  - `HitTarget::Timeline`을 넣는다.
  - `LiveScreen`에 `timeline_range: Option<(Timestamp, Timestamp)>` 필드와 `pub(crate) fn timeline_range(&self)`를 넣는다. W2가 채운다.
  - `TuiState`에 `range_summary: Option<RangeSummaryView>` 저장과 `UiUpdate::RangeSummary` 반영을 넣는다. 반영은 값만 저장한다.
- C0-4 `layout.rs`: `LiveLayout`에 `timeline: Option<Rect>`를 넣는다. 지금은 항상 `None`이므로 화면은 바뀌지 않는다.
- 공통:
  - 프레임마다 새로 할당하지 않는다.
  - 제품 함수는 150줄 이하로 한다.
  - `too_many_arguments`를 새로 만들지 않는다.
  - Live 캡처와 좌표 테스트는 timeline 1줄 때문에 바뀔 수밖에 없다. **고치기 전에** 바뀌는 파일·테스트 목록을 보고하고, 단언은 지우지 말고 같은 뜻으로 옮긴다. Sessions·Player·Settings 캡처는 바뀌면 안 된다.

## 6. 소유와 진행

| 작업자 | 단계 | 파일 |
|---|---|---|
| W1 | C0 | 5장 전부(`rtt-core`, 엔진 빈 갈래, `hit.rs`·`keymap.rs`·`key_config.rs` 갈래, `layout.rs` 필드, `state/mod.rs` 저장) |
| W1 | M1 | 2장 엔진: `rtt-pipeline`, `rtt-runtime`의 IO 연결, 저장 파일(`SaveLive` 모듈 옆) 테스트. 새 테스트 `crates/rtt-pipeline/tests/range_summary_tests.rs` |
| W2 | M1 | 3장 timeline: 새 `crates/rtt-tui/src/timeline.rs`, `layout.rs` timeline 배치, `screens/live/` 그리기·클릭·끌기·휠, 새 테스트 `timeline_tests.rs`, Live 캡처 이전 |
| W3 | M1 | 4장 요약 칸: 새 `screens/range_summary.rs`(팝업), `keymap.rs`·`key_config.rs` `range_summary`, 안내 줄, 모달, 새 테스트 `range_summary_ui_tests.rs` |

- `state/mod.rs`에서 마우스와 키를 나눠 보내는 곳은 각자 자기 갈래만 넣는다. 충돌은 오케스트레이터가 푼다.
- README에는 Live 절에 timeline과 구간 요약 설명을 넣고, Keys 표에 `range_summary`를 넣는다. W3가 맡는다.
- 진행 순서
  1. W1이 C0을 하고 보고한다.
  2. 오케스트레이터가 **바로** main에 합치고 셋에게 알린다.
  3. W1·W2·W3가 M1을 병렬로 한다.
  4. 오케스트레이터가 합친 뒤 check, 배포 빌드, check-imports, npm-smoke, `--keys` 확인을 하고 이 PC에 설치해 사용자 확인을 받는다.

## 7. 2차 미리보기 (이번에는 만들지 않는다)

- 메모: 번역 칸에서 줄을 고르고 키를 누르면 그 줄 시각에 짧은 메모가 붙는다.
  - 기록 폴더 옆에 날짜별 메모 파일을 두어 다시 켜도 남게 한다.
  - 노트 파일과 Obsidian·Notion 내보내기에 `Memos` 부분으로 넣는다.
- 키 포인트 지정: 고른 줄을 사람이 지정한 키 포인트로 노트에 넣는다.
- timeline 표시: 키 포인트와 메모 위치를 점으로 찍는다.
  - 마우스를 올리면 근처 내용이 작은 칸으로 뜬다.
  - 마우스 이동 신호가 오지 않는 터미널에서는 클릭으로 열고 닫는다.
  - 2차 시작 전에 이동 신호가 오는지 확인하는 작은 시험 빌드를 사용자에게 드린다.
