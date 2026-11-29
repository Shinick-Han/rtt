# Markdown 요약 렌더러 하나로 합치기 (mdrender)

기준: main `ef8187e`. 동기: `docs/atlas-review.md` 12.4의 중복 첫 항목.

## 1. 지금 있는 것 (확인한 사실)

요약 Markdown을 줄로 바꾸는 코드가 `crates/rtt-tui` 안에 세 벌 있다. 세 벌 모두 같은 규칙을 따로 구현한다.

| | 위치 | 출력 | 쓰는 곳 |
|---|---|---|---|
| A | `screens/live/notes.rs:938` `build_notes_markdown_lines` (67줄) | `Vec<StyledSpanLine>` (화면) | `build_summary_body_lines`(나뉜 Summary 칸), `append_notes_summary_and_review`(한 칸 Notes) |
| B | `screens/range_summary.rs:386` `build_markdown_lines` (60줄) | `Vec<StyledSpanLine>` (화면) | `RangeSummaryLineCache` (구간 요약 팝업) |
| C | `selection.rs:1253` `append_notes_markdown_selectable` (75줄) | `SelectableLines` (드래그 선택·복사) | `fill_summary_body_selectable`, `append_notes_summary_selectable` |

공통 규칙:

- 앞뒤 공백을 잘라 낸 줄을 하나씩 처리한다.
- 빈 줄: 연속된 빈 줄은 하나로 줄인다. 맨 앞과 맨 뒤의 빈 줄은 버린다.
- 제목: `#` 1~6개 뒤에 공백이나 탭이 오거나 줄이 끝나면 제목이다. `#` 표시는 숨긴다. 내용이 비면 그 줄을 버린다.
- 글머리표: `- `, `* `, `• `는 표시를 남긴다. `width > 표시 폭 + 4`이면 두 번째 줄부터 표시 폭만큼 들여 쓴다. 아니면 들여 쓰지 않는다.
- 나머지는 일반 줄로 감싼다.

차이:

- A와 B는 변수 이름만 다르고 논리는 같다.
- C는 같은 규칙으로 `SelectableLine`을 만든다.
  - 들여 쓴 줄의 앞쪽 공백을 `text`에 넣지 않고 `x_offset`으로 둔다.
  - 감싼 줄마다 `annotate_wrapped_lines`로 `continued`와 `join_with_space`를 계산한다. 복사할 때 줄을 다시 이어 붙이는 데 쓰는 값이다.

화면 줄(A)과 선택 줄(C)은 줄 번호가 1:1로 맞아야 한다. 맞지 않으면 드래그 하이라이트가 엉뚱한 줄에 칠해지고, 복사한 글이 화면과 달라진다. 지금은 두 코드가 같은 규칙을 따로 구현해서 맞는다. 한쪽만 고치면 바로 어긋난다.

범위 밖인 비슷한 코드:

- `rtt-notes/src/format.rs`의 `demote_summary_headings`: 내보내기용 Markdown 변환이다.
- `rtt-llm/src/parse.rs`: LLM 응답의 글머리표를 파싱한다.

둘 다 목적이 다르므로 이번에 다루지 않는다.

## 2. 바뀌는 것

- MD-1 새 모듈 `crates/rtt-tui/src/markdown.rs`에 파서를 하나 둔다. 이 파서가 Markdown을 "보이는 줄" 목록으로 바꾸고, 세 곳이 모두 그 결과를 쓴다.
- MD-2 A와 B는 지운다. 호출하던 곳은 화면용 변환 함수 하나를 부른다.
- MD-3 C는 같은 파서의 결과를 `SelectableLine`으로 옮기는 짧은 변환 함수가 된다.
- MD-4 동작은 바뀌지 않는다. 같은 입력과 폭이면 화면 줄(글자, 스타일, 줄 수)과 선택 줄(`text`, `x_offset`, `continued`, `join_with_space`, `copyable`)이 지금과 바이트 단위로 같다. 이상해 보이는 경계 동작도 그대로 둔다. 예를 들어 `####### x`는 일반 줄이고 `1. x`는 글머리표가 아니다.

## 3. 계약

### C-1 인터페이스 (`crates/rtt-tui/src/markdown.rs`, `lib.rs`에 `pub(crate) mod markdown;`)

```rust
/// One visual line of a wrapped Markdown summary (`mdrender-plan` MD-1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MarkdownLine {
    pub(crate) kind: MarkdownLineKind,
    /// Visible text without the hanging indent (empty for `Blank`).
    pub(crate) text: String,
    /// Hanging indent in cells (non-zero only on wrapped bullet continuation lines).
    pub(crate) x_offset: usize,
    /// Same meaning as `SelectableLine::continued` / `join_with_space`.
    pub(crate) continued: bool,
    pub(crate) join_with_space: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MarkdownLineKind {
    Heading,
    Body,
    Blank,
}

/// Wraps `markdown` to `width` cells using the summary rules (section 1).
pub(crate) fn layout_markdown(markdown: &str, width: usize) -> Vec<MarkdownLine>;

/// Screen lines: `Heading` → `theme.primary_bold()`, `Body` → `theme.body()`, `Blank` → empty line.
/// Text is `" ".repeat(x_offset) + text` as one span.
pub(crate) fn markdown_styled_lines(markdown: &str, width: usize, theme: Theme) -> Vec<StyledSpanLine>;
```

- 선택 줄 변환은 `selection.rs`에 둔다. `append_notes_markdown_selectable(out, markdown, width)`는 이름과 시그니처를 유지하고, 본문만 `layout_markdown` 결과를 `SelectableLine`으로 옮기는 코드로 바꾼다. `Blank`는 `push_blank()`와 같은 줄이 되고, 나머지는 `copyable: true`, `timestamp: None`, `row_index: None`이다.
- `continued`와 `join_with_space`는 지금 C가 계산하는 방식을 그대로 따른다.
  - 제목: `annotate_wrapped_lines(제목 글, 감싼 줄)`.
  - 일반 줄: `annotate_wrapped_lines(줄 글, 감싼 줄)`.
  - 글머리표: 첫 줄은 `(false, false)`, 나머지는 `annotate_wrapped_lines(항목 글, 감싼 줄)`.
  - 표시만 있는 줄: `(false, false)`.
- 모듈 밖으로 공개하는 것은 위 두 함수와 두 타입뿐이다.

### C-2 불변식 (테스트로 고정)

- I-1 같은 `(markdown, width)`에서 `markdown_styled_lines`와 `append_notes_markdown_selectable`의 줄 수가 같다. i번째 줄끼리 다음 관계가 성립한다.
  - 화면 줄이 비어 있음(span 0개) ⇔ 선택 줄의 `text`가 비어 있고 `x_offset == 0`.
  - 그렇지 않으면 화면 줄은 span 1개이고, 그 글은 `" ".repeat(x_offset) + text`와 같다.
- I-2 출력이 1장의 지금 함수와 같다(MD-4). 4장 M1의 고정 출력 테스트로 확인한다.

### C-3 금지

- 고정 출력 테스트의 기대값은 M1에서 정한 뒤 M2에서 바꾸지 않는다. M2에서 그 파일에서 바꿀 수 있는 것은 부르는 함수 경로뿐이다.
- `crates/rtt-tui/tests/`의 기존 파일과 기존 `#[cfg(test)] mod`의 기대값을 바꾸지 않는다. 깨지면 고치지 말고 질문 보고한다.
- 다음은 이번에 하지 않는다:
  - 노트 칸의 나머지 줄(키 포인트, Summary 머리줄, 검토 상태 줄)을 화면과 선택에서 합치는 일. 5장 참고.
  - 구간 요약 팝업에 선택 기능을 붙이는 일.
  - 문구, 스타일, 감싸기 규칙 변경.
- `#[allow(...)]` 추가, `Cargo.toml` 변경, 새 의존성 추가를 하지 않는다.
- 다음은 하지 않는다: 실제 장치·라이브 캡션·LLM·노트 CLI 호출, 창 띄우기, push, `npm publish`, `npm login`.

## 4. 단계 (W1 혼자, 단계마다 커밋을 나눈다)

- **M1 고정 출력 테스트 (제품 동작 변경 없음)**
  - A, B, C의 가시성만 `pub(crate)`로 올린다. 본문은 그대로 둔다.
  - `lib.rs`에 `#[cfg(test)] mod markdown_golden_tests;`를 넣고 `crates/rtt-tui/src/markdown_golden_tests.rs`를 만든다.
  - 사례 목록 `CASES: &[(&str, usize)]`에는 최소한 아래가 들어간다. 폭은 각 사례에 1, 5, 6, 7, 20, 40, 80을 모두 돌린다.
    - 빈 문자열, 빈 줄만 있는 입력
    - 제목: `#`~`######`, `####### seven`, `#nospace`, `#` 하나, `##` 뒤에 탭
    - 세 종류 글머리표의 긴 항목. 폭 5(들여 쓰기 없음)와 폭 20(들여 쓰기)
    - 공백 없는 긴 한국어, 공백 있는 한국어
    - 연속 빈 줄, 앞뒤 빈 줄, 앞에 공백이 있는 글머리표(`   - x`)
    - CRLF, `1. x`
    - `crates/rtt-tui/tests/notes_ui_tests.rs`의 `sample_summary_markdown()` 같은 실제 요약 모양
  - 출력을 글자로 바꾸는 dump를 둔다.
    - 화면 줄: `H|글`(primary_bold), `B|글`(body), 빈 줄은 ``. 다른 스타일이나 span 2개 이상이면 실패한다.
    - 선택 줄: `x_offset|continued(0/1)join(0/1)|글`. `copyable`이 `false`이면 실패한다.
  - 테스트는 세 가지다.
    - A와 B의 dump가 각각 기대값과 같다. A와 B의 기대값은 같은 상수를 쓴다.
    - C의 dump가 기대값과 같다.
    - I-1이 성립한다.
  - 기대값은 지금 코드의 출력을 그대로 적는다. 이상해 보여도 고치지 않는다. 눈에 띄는 경계 동작은 보고서에 적는다.
  - 커밋: `w1: pin markdown summary rendering with golden tests`
- **M2 합치기**
  - `markdown.rs`(C-1)를 추가한다.
  - A와 B를 지우고 호출하던 곳을 `markdown_styled_lines`로 바꾼다.
  - C의 본문을 `layout_markdown` 변환으로 바꾼다.
  - 고정 출력 테스트는 부르는 함수 경로만 바꾼다. A와 B 자리에 `markdown_styled_lines`를 부른다.
  - 쓰지 않게 된 import를 지운다.
  - 커밋: `w1: share one markdown summary layout for screen and selection`
- **완료 조건**
  - `scripts\check.ps1`가 통과한다.
  - `cargo test --workspace -q -- --list`에 지금 있는 865개 이름이 모두 있고, 새 테스트만 늘었다.
  - `git diff --stat main -- crates/rtt-tui/tests`가 비어 있다.
- **보고서** `reports/W1-mdrender.md`에 다음을 쓴다:
  - M1과 M2의 커밋 해시.
  - 사례 수.
  - 발견한 경계 동작.
  - M2의 `git diff --stat`.
  - check 결과.

## 5. 오케스트레이터 검증

- **V-1** M1 커밋에서 다음을 확인한다.
  - 제품 코드 diff가 세 함수의 가시성 변경뿐이다.
  - 고정 출력 테스트가 지금 코드에서 통과한다. M1 커밋을 직접 테스트한다.
- **V-2** `git diff M1..M2`에서 고정 출력 테스트 파일의 기대값 줄이 바뀌지 않았다.
- **V-3** 무작위 대조 테스트를 별도 worktree에서 돌린다.
  - main의 A와 C 본문을 `old_*` 함수로 옮겨 놓는다.
  - 무작위 Markdown 2만 개 이상, 폭 1~60에서 새 함수와 출력이 같은지 확인한다. 무작위 입력은 제목, 글머리표, 빈 줄, 탭, 한국어, 긴 단어, CRLF를 섞어 만든다.
- **V-4** 합친 main에서 다음을 확인한다:
  - `check.ps1`
  - 테스트 이름 목록
  - 릴리스 빌드
  - `check-imports` DLL 15개
  - `npm-smoke` 5/5
- 동작 변화가 없으므로 따로 릴리스하지 않고 다음 릴리스에 포함한다. 끝나면 worktree와 빌드 출력을 지운다.

## 6. 다음 후보 (이번 범위 밖)

노트 칸은 Markdown 밖에서도 화면 줄(`screens/live/notes.rs`)과 선택 줄(`selection.rs`의 `fill_notes_keynotes_selectable_lines`, `append_notes_summary_selectable`, `fill_summary_body_selectable`)을 따로 만든다. 키 포인트 접두어와 들여 쓰기, Summary 머리줄, 검토 상태 줄이 여기에 들어간다.

이번 `MarkdownLine` 방식을 노트 칸 전체로 넓히면 이 짝 맞추기도 한 곳으로 모인다. 그 작업은 이번 결과를 본 뒤 따로 계획한다.
