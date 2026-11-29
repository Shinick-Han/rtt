# 메모·키 포인트 지정·지우기와 timeline 표시 (annot, timeline 2차) — 0.11.0에 포함

사용자 결정 (2026-11-29): 2차는 다음을 넣는다.

- 중요한 지점에 키 포인트를 지정하거나 개인 메모를 붙인다.
- 메모는 노트 파일과 Obsidian·Notion 내보내기에도 넣는다.
- timeline에는 마우스를 올렸을 때만 내용이 보이게 한다.
- 키 포인트를 지우는 기능을 넣는다. 지금은 지울 방법이 없다.

0.11.0은 이 2차까지 마친 뒤에 낸다.

## 1. 지금 있는 부품 (확인한 사실)

- 노트 저장(`rtt-notes`)
  - `NoteRecord.blocks`에는 `Keynotes { items }`와 `Summary`가 순서대로 쌓인다.
  - `save_note`는 `<id>.json`과 `<id>.md`를 통째로 다시 쓴다(원자적).
- 내보내기(`exporter.rs`)
  - `ExportCursor`(`exported_blocks`, 블록 안 항목 수)까지 보낸 다음부터 덧붙인다.
  - Obsidian은 `notes create`와 `notes append`를 쓴다.
  - Notion은 `pages create`와 `pages append`를 쓴다.
- 고치거나 지울 수 있는 CLI 명령(`--help`로 확인)
  - Obsidian: `bitefoundry-obsidian notes replace`는 본문에 정확히 한 번 나오는 글자를 바꾼다.
  - Notion: `notion blocks list`, `notion blocks edit`(블록 한 개의 글), `notion blocks delete`가 있다.
- `Keynote { at, text }`에는 시각이 있다. 그래서 timeline에 위치를 찍을 수 있다.
- 마우스: 터미널의 마우스 이동 보고는 이미 켜져 있다. 하지만 `hit.rs`가 버튼 없는 이동(`MouseEventKind::Moved`)을 버리고, 테스트(`liveui_m0_tests`)도 그렇게 확인한다.
- timeline 1차(`timeline.rs`)에는 칸↔시각 계산과 `TimelineCache`가 있다.

## 2. 메모와 키 포인트 지정

- A-1 메모 (`memo`, 기본 `m`, `"keys"`에서 바꿀 수 있음)
  - Live에서 누르면 Say 입력 줄 자리에 `Memo · 14:36  _` 입력 줄이 열린다.
  - 시각은 번역 칸에 선택이 있으면 선택의 시작 시각이고, 없으면 가장 최근 기록 줄의 시각이다.
  - Enter를 누르면 저장하고, Esc를 누르면 취소한다. 길이는 500자까지다.
  - 입력 중 글자 키는 Say와 같은 규칙으로 막는다. 붙여넣기도 된다.
  - 기본 키 `m`이 Live의 다른 키와 겹치면 W4가 보고한다.
- A-2 키 포인트 지정 (`pin`, 기본 `k`)
  - 번역 칸에 선택이 있으면 선택한 글(공백 정리, 300자까지)을 그 시작 시각의 키 포인트로 넣는다.
  - 선택이 없으면 `Select lines to pin first.` 알림을 띄운다.
- A-3 저장 위치: 메모와 지정한 키 포인트는 **지금 노트**에 들어간다.
  - `Keynote`에 `kind: KeynoteKind { Auto, Pinned, Memo }`를 넣는다. serde 기본값은 `Auto`라서 옛 파일도 읽힌다.
  - 지금 노트가 없으면 엔진이 노트를 시작한다(`Started`). Live notes가 Off여도 시작하지만, 자동 키 포인트와 요약은 지금처럼 돌지 않는다.
  - 이전 노트가 보이는 중이면 이전 노트가 아니라 새 노트에 넣는다.
- A-4 노트 파일 Markdown
  - 지정: `- 14:36 ★ text`
  - 메모: `- 14:36 Memo: text`
  - 자동 키 포인트는 지금 형식 그대로다.
  - 모두 시간순으로 같은 Keynotes 블록에 들어가므로 내보내기의 덧붙이기 경로를 그대로 탄다.
- A-5 노트 칸 표시
  - 지정은 시각 뒤에 `★`를 붙인다.
  - 메모는 흐린 `Memo` 글자 뒤에 본문을 붙인다.
  - 꾸밈은 더하지 않는다.
- A-6 다음 자동 키 포인트를 만들 때 지정한 키 포인트도 "이미 있는 키 포인트"로 넘긴다(중복 방지). 메모는 넘기지 않는다.

## 3. 지우기·고치기

- D-1 노트 칸 항목 고르기
  - 노트 칸 키 포인트 줄을 클릭하면 그 항목이 골라진다(반전 표시).
  - 노트 칸에 초점이 있을 때 `↑↓`는 지금처럼 스크롤한다.
  - 항목이 골라진 상태에서는 `↑↓`가 항목을 옮긴다. `Esc`를 누르면 고르기가 풀린다.
  - 끌어서 선택하기(keep 3.5)는 그대로 동작한다.
- D-2 지우기
  - 항목을 고른 상태에서 `Del`을 누르면 그 줄에 `Delete? Enter / Esc`가 나온다.
  - Enter를 누르면 지운다. 자동, 지정, 메모 모두 지울 수 있다.
  - 이전 노트가 보이는 중이면 그 이전 노트 파일에서 지운다.
- D-3 고치기
  - 메모와 지정한 키 포인트는 `e`로 고칠 수 있다. 메모 입력 줄이 지금 글을 채운 채 열린다.
  - 자동 키 포인트는 고치기 대상이 아니다(지우기만 된다).
- D-4 엔진·노트 저장
  - `UiCommand::RemoveNoteItem { note: NoteId, at, text }`를 보낸다.
  - `UiCommand::EditNoteItem { note, at, old_text, new_text }`를 보낸다.
  - 엔진은 이를 `NoteEvent::ItemRemoved`와 `NoteEvent::ItemEdited`로 바꿔 보낸다.
  - 노트 저장은 레코드에서 항목을 찾아(`at`과 `text`가 같은 첫 항목) 바꾸고 `save_note`로 다시 쓴다.
  - 내보내기 커서가 그 항목을 지났으면 커서를 하나 줄인다.
  - 지금 노트면 엔진의 노트 상태도 바꾸고 `NotesView`를 다시 보낸다.
- D-5 이미 내보낸 항목
  - Obsidian: 그 항목의 Markdown 줄 한 개를 `notes replace`로 빈 글자(지우기) 또는 새 줄(고치기)로 바꾼다.
  - Notion: `blocks list`로 같은 글의 목록 블록을 찾은 뒤 `blocks delete` 또는 `blocks edit`를 한다.
  - 같은 줄이 둘 이상이거나 찾지 못하거나 CLI가 실패하면 로컬에서만 바꾼다. 그때 `Removed locally. Obsidian copy unchanged: <이유>` 알림을 낸다. 고칠 때는 `Edited locally…`, Notion도 같은 형식이다.
  - 아직 내보내지 않은 항목은 로컬만 바꾸면 된다.
- D-6 요약, 브리프, 검토 상태는 바꾸지 않는다.

## 4. timeline 표시와 마우스 올리기

- H-1 표시 범위: timeline 범위(불러온 기록 처음~지금) 안의 키 포인트와 메모다.
  - 지금 노트와 이전 노트 표시분은 화면에 이미 있다.
  - 더 옛 노트는 엔진이 기록 폴더 옆 노트 파일에서 불러온다(`UiCommand::LoadAnnotations { from, to }`, 결과는 `UiUpdate::Annotations(Vec<Annotation>)`).
  - timeline 범위가 넓어질 때마다 요청한다. 같은 구간은 다시 요청하지 않는다.
- H-2 모양
  - 지정과 메모가 있는 칸은 `•`, 자동 키 포인트만 있는 칸은 `·`로 표시한다. 색은 흐린 글자색이다.
  - 표시가 시각 글자나 안내 글과 겹치면 글자가 이긴다.
- H-3 마우스 올리기: `hit.rs`가 버튼 없는 이동을 `MouseInput::Hover { x, y }`로 넘긴다.
  - timeline 표시 칸 위에 커서가 있을 때만 막대 바로 위에 작은 칸을 띄운다. 그 근처 칸(±1)의 항목을 최대 5개 보여 주며, 각 줄은 `14:36 ★ text` 형식이고 폭에 맞춰 자른다.
  - 커서가 벗어나면 바로 닫는다.
  - 다른 곳에서의 이동은 아무것도 바꾸지 않고, 다시 그리지도 않는다(`changed = false`).
- H-4 클릭 대체
  - 표시 칸을 누르면 T-5처럼 번역 칸이 이동하고, 같은 작은 칸이 고정으로 열린다.
  - 다시 누르거나 Esc를 누르면 닫힌다.
  - 이동 신호가 오지 않는 터미널에서도 이렇게 쓸 수 있다.
- H-5 작은 칸에서 항목을 누르면 번역 칸이 그 시각으로 이동한다.

## 5. 마우스 이동 확인용 시험 프로그램 (M0, 먼저)

- `crates/rtt-tui/examples/mouse-probe.rs`를 만든다.
  - rtt와 같은 터미널 설정(`LiveTerminal`, 마우스 보고)을 켠다.
  - 들어온 마우스 이벤트 종류와 좌표를 화면 한 줄에 계속 갱신해 보여 준다.
  - `q`로 끝난다.
- 오케스트레이터가 빌드해서 사용자에게 실행 경로를 알려 준다. 사용자는 자기 터미널에서 마우스를 움직여 `Moved`가 찍히는지 본다.
- 결과와 상관없이 H-3과 H-4를 둘 다 만든다. 결과는 기본으로 무엇을 쓸지 README에 적는 데만 쓴다.

## 6. 계약 (C0, W1이 먼저 넣고 오케스트레이터가 바로 main에 합친다)

- C0-1 `rtt-core`
  - `KeynoteKind`, `Keynote.kind`(serde default)
  - `UiCommand::{AddMemo { at, text }, PinKeynote { at, text }, RemoveNoteItem{..}, EditNoteItem{..}, LoadAnnotations{..}}`
  - `NoteEvent::{ItemRemoved{..}, ItemEdited{..}}`
  - `Annotation { at, kind, text, note: NoteId }`, `UiUpdate::Annotations`
  - serde 왕복 테스트를 붙인다.
- C0-2: 엔진, 노트 저장, 화면에 빈 갈래를 넣는다. 동작은 바뀌지 않는다.
- C0-3 `rtt-tui`
  - `RebindableAction::{Memo, Pin}`(15개가 된다)
  - `MouseInput::Hover`(지금은 만들지 않음)
  - `HitTarget::NoteItem(usize)`, `HitTarget::TimelineMarker`
- 공통 규칙
  - 프레임마다 할당하지 않는다.
  - 제품 함수는 150줄 이하로 한다.
  - `too_many_arguments`를 새로 만들지 않는다.
  - 기존 테스트와 캡처를 바꿔야 하면 **고치기 전에** 목록을 보고한다. `Moved`를 버린다는 기존 단언은 `Hover`로 옮기는 것을 허용한다(목록 보고 후).

## 7. 소유와 진행

| 작업자 | 단계 | 파일 |
|---|---|---|
| W1 | C0 | 6장 전부 |
| W1 | M1 | 엔진: `rtt-pipeline`(메모·지정 추가, 노트 시작, 지우기·고치기, 지금 노트 상태, `LoadAnnotations` IO), `rtt-runtime` 연결, 새 테스트 `annot_engine_tests.rs` |
| W3 | M1 | 노트 저장: `rtt-notes`(`format.rs`의 Markdown 형식, `storage.rs`, `lib.rs`의 이벤트 처리, `exporter.rs`의 Obsidian replace·Notion blocks, 커서 조정), 가짜 CLI를 쓰는 새 테스트 `annot_notes_tests.rs` |
| W2 | M0, M1 | `examples/mouse-probe.rs`(M0 먼저), timeline 표시·Hover·클릭 고정·작은 칸(`timeline.rs`, `screens/live/timeline_bar.rs`, `hit.rs`의 Hover), 새 테스트 `annot_timeline_tests.rs` |
| W4 | M1 | 메모 입력 줄·지정 키·노트 칸 항목 고르기·지우기 확인·고치기(`screens/live/notes.rs`·`keys.rs`·`mouse.rs`·`say.rs` 옆 새 `memo_input.rs`), `keymap.rs`·`key_config.rs`, README, 새 테스트 `annot_ui_tests.rs` |

- `state/mod.rs`에서 키와 마우스를 나눠 보내는 곳은 각자 자기 갈래만 넣는다. 충돌은 오케스트레이터가 푼다.
- 진행 순서
  1. clearprev를 먼저 끝내고 main에 합친다.
  2. W1이 C0을 하고, 그동안 W2가 M0을 한다.
  3. 오케스트레이터가 C0을 바로 합치고 넷에게 알린다. M0 빌드는 사용자에게 건넨다.
  4. 넷이 M1을 병렬로 한다.
  5. 오케스트레이터가 합친 뒤 다음을 한다.
     - check, 배포 빌드, check-imports, npm-smoke
     - `--keys` 확인(15개)
     - 가짜 CLI 기준으로 지우기가 내보낸 문서에 반영되는지 확인
  6. 이 PC에 설치하고 사용자 확인을 받은 뒤 0.11.0을 게시한다.
- 실제 Obsidian vault와 Notion에 대한 쓰기는 작업자도 오케스트레이터도 하지 않는다. 사용자가 직접 확인한다.
