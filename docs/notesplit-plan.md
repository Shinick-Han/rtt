# 노트 칸 나누기 계획서 (키 포인트 | 요약, 따로 스크롤·경계 끌기) (notesplit)

- 날짜: 2026-11-29, 기준 main (0.10.0 이 PC 설치·사용자 확인 "다 잘되네")
- 작업자: agy (Gemini 4 Neon high) 2명. 오케스트레이터는 구현하지 않고 계약·병합·검증만 한다.
- 사용자 요청: 요약(summary)과 2분마다 자동으로 적히는 키 포인트 칸을 스크롤도 따로, 경계도 끌어서 조절.

## 1. 목표

1. Live 노트 칸을 **키 포인트 칸**과 **요약 칸** 둘로 나눈다. 각자 스크롤한다.
2. 두 칸 사이 경계를 끌어 크기를 바꾸고, 놓을 때 `tui.json` `"layout"`에 저장한다. 두 번 누르면 기본 크기로. (지난 say 라운드 경계와 같은 규칙)
3. 요약이 없을 때(요약·브리프 상태가 둘 다 Idle)는 **지금 모습 그대로** 한 칸. 공간이 모자랄 때도 지금 모습(한 목록)으로 돌아간다.
4. 버전 0.11.0 (0.10.0은 이 라운드 전에 따로 게시, 8장 N-5). 같은 라운드에 `docs/setpop-plan.md`(Settings 팝업, W3)가 함께 간다. 버전 올리기는 W1만 한다.

범위 밖: 요약 여러 개 목록으로 보기, Notes 탭 화면, 저장(Ctrl+S)에 요약 넣기.

## 2. 지금 모습 (확인한 사실)

- `screens/live/notes.rs` `render_notes_content`: 머리말(`render_notes_header` 또는 `render_previous_note_header`) 아래에 `build_notes_keynotes_lines` + `append_notes_summary_and_review`를 **한 줄 목록**으로 만들어 `notes_scroll_top`/`notes_follow` 하나로 스크롤한다. 요약 머리줄은 `Summary · 14:36 ───`, 쓰는 중은 `NOTES_WRITING_SUMMARY_TEXT`, 실패는 위험색, 그 아래 브리프 검토 상태 줄.
- `layout.rs`: `Splitter::{NotesWidth, NotesHeight, SayHeight}`, `PaneSizes`(퍼센트 + `*_custom`), `live_layout(interior, &PaneSizes, LiveLayoutFlags) -> LiveLayout { translation, notes, say, splitters }`. 넓은 화면(`WIDE_LAYOUT_MIN_WIDTH` 100 이상)은 번역|노트 좌우, 좁으면 위아래.
- `rtt-session/src/config.rs`: `"layout"`의 `notes_width`·`notes_height`·`say_height`(10..=90) 읽기·쓰기, 잘못된 값은 알림 후 무시.
- 초점: `LiveFocus::{Translation, Notes, Say}`, `←` 번역, `→` 노트, `i` Say. 노트 초점일 때 `↑↓ PgUp PgDn Home End`가 노트를 스크롤(`keys.rs`). 휠은 커서 아래 칸(`mouse.rs`).
- 선택: `SelectablePane::{Translation, Notes, Say}`, 노트 칸 선택 줄은 `sync_notes_selectable_lines`.

## 3. 계약

### 3.1 공용 타입 (W1이 C0에서 넣는다)

```rust
// layout.rs
pub enum Splitter { NotesWidth, NotesHeight, SayHeight,
    /// 넓은 화면: 노트 칸 안 키 포인트(위) / 요약(아래) 사이 가로 경계. 요약 칸 첫 줄이 경계다.
    SummaryHeight,
    /// 좁은 화면: 노트 칸 안 키 포인트(왼쪽) | 요약(오른쪽) 사이 세로 경계 `│`.
    SummaryWidth,
}
pub const DEFAULT_SUMMARY_HEIGHT_PCT: u8 = 50; // 노트 칸 높이 중 요약 칸 몫
pub const DEFAULT_SUMMARY_WIDTH_PCT: u8 = 50;  // 노트 칸 폭 중 요약 칸 몫
pub const MIN_NOTES_SUB_HEIGHT: u16 = 3;       // 넓은 화면, 각 칸 최소(요약은 머리줄 포함)
pub const MIN_NOTES_SUB_WIDTH: u16 = 24;       // 좁은 화면, 각 칸 최소
// PaneSizes에 summary_height_pct, summary_width_pct, summary_height_custom, summary_width_custom 추가.
// set_pct / reset_splitter / pct / is_custom 새 갈래. from_optional·to_optional은 5개로 넓힌다(호출부 함께 고침).

/// 노트 칸 안 나누기 결과.
pub struct NotesSplit {
    pub keynotes: Rect,              // 머리말 포함 위(또는 왼쪽) 칸. 안 나누면 노트 칸 전체.
    pub summary: Option<Rect>,       // 요약 칸(넓은 화면은 첫 줄이 경계 줄). None이면 안 나눔.
    pub splitter: Option<(Rect, Splitter)>,
}
/// notes: 노트 칸 바깥 사각형, wide: 번역|노트 좌우 배치인지, has_summary: 요약/브리프가 Idle이 아님.
#[must_use]
pub fn notes_split(notes: Rect, wide: bool, has_summary: bool, prefs: &PaneSizes) -> NotesSplit;
```

- `LiveLayoutFlags`에 `has_summary: bool` 추가(기본 false). `live_layout`은 노트 칸이 있으면 `notes_split`을 불러 `LiveLayout`에 `notes_split: Option<NotesSplit>`을 넣고, 경계가 있으면 `splitters`에도 넣는다(지금 경계 끌기·두 번 누르기·저장 경로를 그대로 탄다).
- `LiveFocus::Summary`, `SelectablePane::Summary` 추가. C0에서는 새 갈래를 쓰는 곳마다 **명시적 빈 갈래**(지금 Notes와 같은 동작이 필요하면 W2가 M1에서)만.
- C0 커밋 직후 `[W1] NSPLIT-C0 completed commit=…` 보고, 기다리지 말고 M1을 계속한다. 오케스트레이터가 main에 합치고 W2에게 알린다.

### 3.2 나누는 규칙 (W1, `notes_split`)

- `has_summary == false` → 안 나눔(`summary: None`). 지금 모습.
- 넓은 화면(번역|노트 좌우): 위아래로 나눈다. 요약 높이 = 노트 높이 × `summary_height_pct` / 100(반올림), 그다음 양쪽 최소 `MIN_NOTES_SUB_HEIGHT`로 맞춘다. 키 포인트 칸 최소는 머리말 줄 수 + 2(머리말이 2줄이면 4). 둘 다 못 맞추면 안 나눔.
- 좁은 화면(번역/노트 위아래): 좌우로 나눈다. 가운데 1칸이 `│` 경계. 요약 폭 = (노트 폭 − 1) × `summary_width_pct` / 100, 양쪽 최소 `MIN_NOTES_SUB_WIDTH`. 못 맞추면 안 나눔.
- 경계 끌기 계산은 지금 `NotesWidth`/`SayHeight`와 같은 함수 모양(마우스 위치 → 퍼센트, 10..=90, 최소 크기 지킴).

### 3.3 설정 (W1, `rtt-session/src/config.rs`)

- `"layout"`에 `"summary_height"`, `"summary_width"`(10..=90). 읽기·쓰기·알림 규칙은 지금 세 값과 똑같다. 모르는 키 보존, 깨진 파일 덮어쓰지 않음.

### 3.4 그리기·스크롤·초점·선택 (W2)

- `render_notes_content`는 `NotesSplit`을 받는다. `summary: None`이면 **지금 코드 경로 그대로**(한 목록, `notes_scroll_top`). 이 경로의 화면은 한 글자도 바뀌면 안 된다.
- 나눴을 때:
  - 키 포인트 칸: 머리말 + `build_notes_keynotes_lines`만. 스크롤은 지금 `notes_scroll_top`/`notes_follow`(새 키 포인트가 오면 맨 아래 따라가기, 지금 규칙).
  - 요약 칸(넓은 화면): 첫 줄이 경계 줄. 지금 요약 머리줄 문구를 그대로 쓴다: `Summary · 14:36 ───`(끝까지 `─`), 쓰는 중은 `NOTES_WRITING_SUMMARY_TEXT`, 실패는 `Summary` 머리줄 + 아래에 위험색 문구. 좁은 화면은 `│` 경계 열 + 요약 칸 첫 줄에 같은 머리줄. 그 아래 요약 Markdown과 브리프 검토 상태 줄. 스크롤은 새 `summary_scroll_top`(맨 위에서 시작). 새 요약이 끝나면(`Done`의 `at`이 바뀌면) 맨 위로. 쓰는 중에는 사용자가 움직이지 않은 한 맨 위 유지. 노트가 바뀌면(id 변경, 이전 노트 → 현재 노트) 둘 다 처음 상태로.
  - 각 칸 넘치면 각자 스크롤바.
- 이전 노트(`Previous note` 머리말)도 같은 규칙으로 나눈다.
- 초점: 요약 칸이 보이고 노트 초점일 때 `→` → `LiveFocus::Summary`, 요약 초점에서 `←` → 노트. 노트에서 `←`는 지금처럼 번역. 요약 칸이 사라지면 초점은 노트로. 초점 표시는 지금 노트 칸 초점 표시와 같은 방식.
- 요약 초점일 때 `↑↓ PgUp PgDn Home End`는 요약 칸을 스크롤. 휠은 커서 아래 칸. 칸을 누르면 그 칸 초점.
- 선택: 요약 칸은 `SelectablePane::Summary`(경계 줄 제외). 선택은 칸 하나에만(지금 규칙). 키 포인트 칸 선택 줄은 나눴을 때 키 포인트 줄만.
- 매 프레임 할당 새로 만들지 않기(선택 줄은 내용이 바뀔 때만 다시 만든다, 지금 규칙).

### 3.5 Live 배치 연결 (W1)

- `render.rs`에서 `LiveLayoutFlags.has_summary`를 `TuiState`(보이는 노트: 이전 노트 또는 현재 노트의 summary·review가 Idle이 아님)로 채우고, `LiveLayout.notes_split`을 `render_notes_content`에 넘긴다(C0에서 인자만 넘기고 W2가 쓴다).
- 경계 끌기·두 번 누르기·저장은 지금 `Splitter` 경로에 새 갈래만 더한다.
- README `Layout`(또는 경계 끌기 설명이 있는 절)에 한 줄 + `"layout"` 키 표에 두 키. 버전 0.11.0(`sync-version.mjs`).

## 4. 단계와 소유

| 단계 | 작업자 | 내용 | 소유 파일 |
|---|---|---|---|
| C0 | W1 | 3.1 | `rtt-tui/src/layout.rs`, `selection.rs`·`screens/live/mod.rs`의 enum 갈래, 컴파일 고침에 한해 다른 파일의 빈 갈래, `render_notes_content` 인자 추가 |
| M1 | W1 | 3.2, 3.3, 3.5, README, 버전 | `layout.rs`, `rtt-session/src/config.rs`(layout 두 키만), `hit.rs`, `screens/live/{render,mouse}.rs`의 경계 끌기 부분, README, 버전 파일 |
| M1 | W2 | 3.4 | `screens/live/notes.rs`, `screens/live/{keys,mod}.rs`의 초점·스크롤, `screens/live/mouse.rs`의 휠·누르기·선택 갈래, `selection.rs` |

- `mouse.rs`는 둘이 만진다: W1은 경계 끌기 갈래만, W2는 휠·누르기·선택 갈래만. 충돌은 오케스트레이터가 둘 다 살린다.
- W2는 C0이 main에 들어온 뒤 시작한다(그 전에는 시작 보고와 코드 읽기만).

## 5. 규칙

- 요약이 Idle인 화면은 한 글자도 바뀌면 안 된다(기존 캡처 그대로). 요약이 있는 기존 캡처·테스트는 바뀔 수 있다: **고치기 전에** 파일·테스트 이름과 바뀌는 단언을 보고하고, 단언을 지우지 말고 새 배치에 맞게 옮긴다(say 라운드와 같은 예외).
- 제품 함수 150줄 이하, `too_many_arguments` 새로 추가 금지(인자가 늘면 구조체로).
- 사용자 `%LOCALAPPDATA%\RTT`를 테스트에서 건드리지 않는다. 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. `npm publish`·`npm login`·push 금지.

## 6. 테스트 (최소)

- W1: `notes_split` 넓은·좁은 화면 기본 50%, 퍼센트 10·90, 최소 크기, 못 맞추면 안 나눔, 머리말 2줄. 끌기 → 퍼센트, 놓을 때 저장 1번, 두 번 누르기 복원. 설정 읽기·쓰기(범위 밖 값 알림, 모르는 키 보존). `has_summary` false면 `LiveLayout`이 지금과 같음.
- W2: 요약 Idle 화면 기존 캡처 그대로. 나눴을 때 각 칸 따로 스크롤(키 포인트 따라가기 유지, 요약 맨 위 시작, 새 요약 Done에서 맨 위). 초점 `→`/`←` 이동, 요약 칸 사라지면 노트로. 휠·누르기 칸별. 선택이 칸 경계를 넘지 않음, 요약 경계 줄 제외. 이전 노트 나누기. 120×30·80×24 캡처(요약 있음)를 보고서에.

## 7. 오케스트레이터 확인

- 병합마다 `check.ps1`, 테스트 수, 소유 범위, 요약 Idle 캡처 무변경.
- 가짜 화면으로 120×30·80×24에서 요약 있는 노트 칸을 찍어 확인, 임시 `tui.json`으로 `summary_height` 저장·읽기 확인.
- 릴리스 빌드·`check-imports`·`npm-smoke` → 이 PC 설치 → 사용자 확인 → 0.11.0 게시.

## 8. 정할 것 (기본안)

- N-1: 요약 칸은 요약이 생겼을 때만 나타난다(없으면 지금처럼 한 칸).
- N-2: 넓은 화면은 위(키 포인트)·아래(요약), 좁은 화면은 왼쪽(키 포인트)|오른쪽(요약). 기본 반반.
- N-3: 요약 칸 스크롤은 맨 위에서 시작하고, 새 요약이 끝나면 맨 위로 돌아간다.
- N-4: 초점 이동은 `→`(노트 → 요약), `←`(요약 → 노트 → 번역).
- N-5: 확인받은 0.10.0은 이 라운드 전에 지금 게시한다. 이번 것은 0.11.0.
