# Notes 칸 짝 맞추기와 작은 정리 (tidy)

기준: main `c6e59e5`. 출처: `docs/atlas-review.md` 12.4, `docs/mdrender-plan.md` 6장.

작업은 둘이고 서로 다른 파일을 건드린다. 작업자 2명이 병렬로 한다.

- **작업 A (W1)** Notes 칸에서 화면 줄과 선택 줄을 한 곳에서 만든다.
- **작업 B (W2)** 중복 두 곳과 `#[allow(dead_code)]` 네 곳을 정리한다.

두 작업 모두 동작을 바꾸지 않는다.

---

## 1. 작업 A — Notes 칸 짝 맞추기 (W1)

### 1.1 지금 있는 것 (확인한 사실)

Notes 칸은 줄 목록을 두 번 만든다. 한 번은 화면에 그리려고, 한 번은 드래그 선택과 복사에 쓰려고 만든다. 둘은 줄 번호가 1:1로 맞아야 한다. 지금은 같은 규칙을 두 파일에 따로 구현해서 맞추고 있다. Markdown 부분만 `mdrender`에서 하나로 합쳤다.

| 칸 | 화면 (`screens/live/notes.rs`) | 선택 (`selection.rs`) |
|---|---|---|
| 한 칸 Notes | `build_notes_keynotes_lines`(:758) + `append_notes_summary_and_review`(:864) | `sync_notes_selectable_lines` → `fill_notes_keynotes_selectable_lines`(:1100) + `append_notes_summary_selectable`(:1206) |
| 나뉜 칸의 키 포인트 | `build_notes_keynotes_lines` | `sync_notes_keynotes_selectable_lines` → `fill_notes_keynotes_selectable_lines` |
| 나뉜 칸의 Summary 본문 | `build_summary_body_lines`(:514) | `sync_summary_selectable_lines` → `fill_summary_body_selectable`(:1178) |

양쪽이 같이 지키는 규칙은 아래와 같다.

- **안내문** (`notes_empty_copy`): 두 경우에 나온다.
  - `id`가 없고, 키 포인트도 없고, 요약이 `Idle`일 때. 안내문만 나오고 키 포인트 쪽은 거기서 끝난다.
  - `id`는 있지만 키 포인트가 없고, 요약과 검토가 모두 `Idle`일 때. 키 포인트 자리 뒤에 안내문이 나온다.
- **키 포인트**
  - 접두어는 `keynote_prefix_text`(:685)로 만든다: Auto `HH:MM  `, Pinned `HH:MM ★ `, Memo `HH:MM Memo `.
  - `width > 접두어 폭 + 4`이면 둘째 줄부터 접두어 폭만큼 들여 쓴다. 아니면 들여 쓰지 않는다.
  - 본문이 감싸서 0줄이 되면 접두어만 한 줄로 낸다.
- **요약 구역** (한 칸 Notes)
  - 앞에 줄이 있으면 빈 줄을 하나 넣고 시작한다.
  - Generating: `NOTES_WRITING_SUMMARY_TEXT` 줄. 본문이 있으면 빈 줄 뒤에 Markdown.
  - Done: `Summary · HH:MM` 줄. 본문이 있으면 빈 줄 뒤에 Markdown.
  - Failed: 메시지를 감싼 줄들.
- **검토 줄**: `format_review_state`가 `Some`이면 나온다. 앞에 줄이 있으면 빈 줄 하나 뒤에 감싼 줄들이 온다.
- **나뉜 Summary 본문**: 머리줄 없이 Markdown 또는 실패 메시지가 오고, 그 뒤에 검토 줄이 온다.

화면에만 있는 것도 있다. 지금도 의도된 차이이고, 이번에도 그대로 둔다.

- **스타일**
  - 시각은 muted, Pinned의 `★ `는 body, Memo 접두어는 muted, 본문은 body.
  - 키 포인트의 들여쓰기는 muted span으로 따로 그린다.
  - 실패 메시지는 danger. 검토 줄은 오류이면 danger, 아니면 muted.
- **Summary 가로줄**: `label_w + 2 < width`이면 `Summary · HH:MM` 뒤에 ` ───` 가로줄을 붙인다. 선택 줄에는 라벨 글만 있다.
- **지우기 확인 중** (`pending_delete == Some(i)`)
  - 화면: i번 키 포인트의 첫 줄을 `NOTE_DELETE_CONFIRM_TEXT`(폭에 맞게 자름, danger)로 바꾸고, 나머지 줄은 muted로 그린다.
  - 선택 줄: 원래 글 그대로다. 선택 캐시의 fingerprint에도 `pending_delete`는 들어가지 않는다.
- **hit 영역**: 화면 줄마다 키 포인트 번호 `Option<usize>`가 붙고, `item_ranges`가 만들어진다.

### 1.2 바뀌는 것

- **NP-1** 새 모듈 `crates/rtt-tui/src/notes_layout.rs`가 Notes 칸의 "보이는 줄" 목록을 만든다. 이 모듈은 Theme과 `pending_delete`를 모른다.
- **NP-2** `notes.rs`의 화면 함수 셋(`build_notes_keynotes_lines`, `append_notes_summary_and_review`, `build_summary_body_lines`)은 이름과 시그니처를 유지한다. 본문만 "layout 결과에 스타일 입히기"로 바뀐다.
- **NP-3** `selection.rs`의 선택 함수 셋(`fill_notes_keynotes_selectable_lines`, `append_notes_summary_selectable`, `fill_summary_body_selectable`)은 layout 결과를 `SelectableLine`으로 옮기는 코드가 된다.
- **NP-4** `keynote_prefix_text`는 `notes_layout.rs`로 옮긴다.
- **NP-5** 동작은 바뀌지 않는다. 같은 입력이면 다음이 모두 지금과 바이트 단위로 같다.
  - 화면: span의 글자와 `Style`, 키 포인트 번호, `item_ranges`
  - 선택 줄: `text`, `x_offset`, `continued`, `join_with_space`, `copyable`, `timestamp`, `row_index`

### 1.3 계약

**C-A1 인터페이스** (`notes_layout.rs`, `lib.rs`에 `pub(crate) mod notes_layout;`)

아래 모양을 기본으로 한다. 바이트 단위로 같게 만드는 데 필드가 더 필요하면 추가해도 된다(예: 키 포인트 본문이 비었는지 여부). 추가했으면 보고서에 적는다.

```rust
/// One visual line of the Notes list or the split Summary body (`tidy-plan` NP-1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NotesLine {
    pub(crate) role: NotesLineRole,
    /// Same text as the selectable line: no hanging indent, label only for `SummaryDivider`.
    pub(crate) text: String,
    /// Hanging indent in cells (wrapped key point / bullet continuation lines only).
    pub(crate) x_offset: usize,
    /// Same meaning as `SelectableLine::continued` / `join_with_space`.
    pub(crate) continued: bool,
    pub(crate) join_with_space: bool,
    /// Owning key point index (`Some` only on key point lines).
    pub(crate) item: Option<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotesLineRole {
    Blank,
    EmptyCopy,
    /// `text` = prefix + first chunk; `prefix_len` is the prefix length in bytes.
    KeynoteFirst { kind: KeynoteKind, prefix_len: usize },
    KeynoteCont,
    WritingSummary,
    /// `Summary · HH:MM`; the screen adds the trailing rule.
    SummaryDivider,
    /// Heading or Body only; Markdown blank lines become `Blank`.
    Markdown(MarkdownLineKind),
    SummaryFailed,
    Review { is_error: bool },
}

pub(crate) struct NotesLayoutCtx<'a> {
    pub(crate) notes: &'a NotesView,
    pub(crate) notes_enabled: bool,
    pub(crate) summary_key: &'a str,
    pub(crate) local_offset: UtcOffset,
    pub(crate) width: usize,
}

/// Moved from `screens/live/notes.rs`.
pub(crate) fn keynote_prefix_text(hm: &str, kind: KeynoteKind) -> String;
/// Key points, or the empty-pane copy (section 1.1).
pub(crate) fn layout_keynotes(ctx: &NotesLayoutCtx<'_>) -> Vec<NotesLine>;
/// Summary section and review line for the single Notes pane. `after_content` is true when
/// lines already precede it, which adds the leading blank line.
pub(crate) fn layout_summary_section(
    notes: &NotesView,
    local_offset: UtcOffset,
    width: usize,
    after_content: bool,
) -> Vec<NotesLine>;
/// Split Summary sub-pane body (no divider line).
pub(crate) fn layout_summary_body(notes: &NotesView, width: usize) -> Vec<NotesLine>;
```

- `continued`와 `join_with_space`는 지금 선택 코드가 계산하는 방식을 그대로 따른다.
  - `push_single`이던 줄(`KeynoteFirst`, `WritingSummary`, `SummaryDivider`, 접두어만 있는 키 포인트)은 `(false, false)`다.
  - `push_wrapped`이던 줄(안내문, 실패 메시지, 검토 줄)과 키 포인트 둘째 줄부터는 `annotate_wrapped_lines` 값을 쓴다.
  - Markdown 줄은 `layout_markdown` 값을 쓴다.
- layout 함수는 `Theme`, `pending_delete`, ratatui 타입을 받지도 쓰지도 않는다.
- 화면 쪽 스타일 입히기와 선택 쪽 옮기기는 각각 `notes.rs`와 `selection.rs`에 private 함수로 둔다.
- `append_notes_markdown_selectable`이 제품 코드에서 쓰이지 않게 되면 지운다. 그 경우 `markdown_golden_tests.rs`에서는 선택 쪽 호출만, 같은 결과를 내는 새 경로로 바꾼다. 기대값은 바꾸지 않는다.

**C-A2 불변식** (테스트로 고정한다)

- **I-1** 세 쌍 모두 같은 입력에서 화면 줄 수와 선택 줄 수가 같다. `pending_delete` 값과는 상관없다.
- **I-2** 화면 줄의 span 글을 이어 붙이면 `" ".repeat(x_offset) + text`와 같다. 예외는 둘이다.
  - `SummaryDivider`: 화면은 `text`이거나 `text + " " + 가로줄`이다.
  - `pending_delete` 대상 키 포인트의 첫 줄: 화면은 확인 문구다.
- **I-3** NP-5. 아래 M1의 고정 출력 테스트로 확인한다.

### 1.4 단계 (W1)

**M1 고정 출력 테스트** (제품 동작 변경 없음)

- 제품 코드에서는 `KeynotesBuildCtx`와 그 필드, 화면 함수 셋을 `pub(crate)`로 바꾼다. 그 밖에는 손대지 않는다.
- 선택 쪽은 이미 `pub(crate)`인 `sync_notes_selectable_lines`, `sync_notes_keynotes_selectable_lines`, `sync_summary_selectable_lines`를 `PaneSelectionCache::default()`로 부른다. viewport는 폭 = width, 높이 1 이상으로 준다.
- `lib.rs`에 `#[cfg(test)] mod notes_golden_tests;`를 넣고 `crates/rtt-tui/src/notes_golden_tests.rs`를 만든다.
- 사례에 최소한 아래를 넣는다.
  - 안내문 두 경우. `notes_enabled` true/false, `summary_key` 기본값과 다른 키.
  - 세 종류 키 포인트. 짧은 것, 감싸지는 긴 것, 빈 글, 공백 없는 긴 한국어.
  - Generating: 빈 글과 Markdown. Done: 빈 본문과 Markdown. Failed: 긴 메시지.
  - 검토: `Idle`, `Drafting`, `Failed`(오류), `Merged`.
  - `pending_delete`: `None`, 첫 키 포인트, 감싸지는 키 포인트.
  - 폭 1, 5, 10, 11, 12, 13, 15, 16, 20, 40, 80. 접두어 폭 7, 8, 11의 들여쓰기 경계가 들어간다.
  - `local_offset`: UTC와 +09:00.
- dump 형식
  - 화면: `item|글:스타일|글:스타일…`. 스타일 글자는 muted `m`, body `b`, primary_bold `B`, danger `d`, rule `r`. 그 밖의 스타일이 나오면 실패한다.
  - 함께 dump할 것: `item_ranges`.
  - 선택: `x_offset|continued join|text`.
- 테스트
  - 화면 세 쌍과 선택 세 쌍의 dump가 각각 기대값과 같다. Theme은 Dark다.
  - 모든 사례를 Dark, Light, Plain 세 Theme에서 돌려 I-1과 I-2를 확인한다. 이 부분은 기대값 없이 불변식만 확인한다.
- 기대값은 지금 코드의 출력을 그대로 적는다. 기대값이 5,000줄을 넘으면 기대값 쪽 사례를 줄인다. 불변식 테스트는 전체 사례로 돈다.
- 눈에 띄는 경계 동작은 고치지 말고 보고서에 적는다.
- 커밋: `w1: pin notes pane screen and selection lines with golden tests`

**M2 합치기**

- `notes_layout.rs`(C-A1)를 추가한다.
- 화면 함수 셋과 선택 함수 셋의 본문을 layout 결과 변환으로 바꾼다.
- 쓰지 않게 된 함수와 import를 지운다.
- `notes_golden_tests.rs`는 바꾸지 않는다.
- 커밋: `w1: build notes pane lines once for screen and selection`

**완료 조건**

- `scripts\check.ps1`가 통과한다.
- `cargo test --workspace -q -- --list`에 지금 있는 868개 이름이 모두 있다. 새 테스트만 늘었다.
- `git diff --stat main -- crates/rtt-tui/tests`가 비어 있다.

**보고서** `reports/W1-notespane.md`에 다음을 적는다.

- M1과 M2의 커밋 해시
- 사례 수
- C-A1에서 추가한 필드
- 발견한 경계 동작
- M2의 `git diff --stat`
- check 결과

---

## 2. 작업 B — 작은 정리 (W2)

### T-1 "같은 언어" 경고를 한 곳으로

- **지금**: 같은 블록이 두 곳에 있다. `state/mod.rs:1136-1154`(`apply_mode_update`)와 `screens/live/mod.rs:339-354`(`apply_languages_update`의 `Set` 갈래)다. 블록은 문구 `"Caption language and target language are the same, so nothing is translated"`로 경고를 켜고 `lang_alert_active`를 세운다. 언어가 달라지면 경고를 끈다.
- **바꿈**: `state/mod.rs`의 `impl TuiState`에 helper 하나를 두고, 두 곳 모두 그것을 부른다.

```rust
/// Shows the one-shot same-language alert when Translate mode newly has equal caption and
/// target languages, or clears it once they differ (`tidy-plan` T-1). Returns `true` if it changed.
pub(crate) fn refresh_same_language_alert(&mut self, prev_same: bool) -> bool;
```

- 문구는 상수 하나로 둔다. 두 호출처는 `if self.refresh_same_language_alert(prev_same) { changed = true; }` 모양이 된다.
- `Applying`/`Unknown` 갈래에서 경고를 끄는 코드는 그대로 둔다.
- 지금 이 동작을 덮는 테스트는 `state/tests.rs:577`과 `:1286`이다.

### T-2 `PipelineEngine` 생성 체인을 한 곳으로

- **지금**: `rtt-pipeline/src/runtime.rs:619-637`(`spawn_pipeline_with_prices`)과 `:740-758`(`PipelineDriver::new_with_prices`)에 같은 19줄이 있다. `PipelineEngine::new(...)` 뒤에 `.with_*` 7개가 붙고, 이어서 `speaker_attribution`을 붙인다.
- **바꿈**: 같은 파일에 private 함수를 하나 둔다. 이 함수는 `start()`를 부르지 않는다.

```rust
/// Builds the engine wiring shared by the threaded runtime and [`PipelineDriver`]
/// (`tidy-plan` T-2). Does not call `start()`.
fn build_engine(
    deps: PipelineDeps,
    translation_switch: TranslationSwitch,
    speaker_attribution: Option<SpeakerAttribution>,
    shared_prices: SharedPriceTable,
) -> PipelineEngine;
```

- `new_with_prices`는 `translator`, `reply_suggester`, `note_taker`를 `Arc::clone`으로 먼저 꺼내 둔 뒤 `build_engine`을 부른다. `spawn_pipeline_with_prices`는 지금도 그렇게 한다.
- `with_*`의 순서와 인자는 바꾸지 않는다.
- `tests/`와 `engine.rs`의 테스트에서 `PipelineEngine::new`를 직접 부르는 11곳은 범위 밖이다.

### T-3 `#[allow(dead_code)]` 네 곳

main에서 allow를 떼고 `cargo check --workspace --lib --bins`와 `--all-targets`를 돌리면 네 곳 모두 경고가 났다(`never used` / `never constructed` / `never read`).

| | 위치 | 쓰임 | 처리 |
|---|---|---|---|
| a | `rtt-tui/src/keymap.rs:18` `ModMatch::None` | 어디서도 만들지 않는다. match 패턴에만 나온다 | variant를 지운다. 함께 지우는 것: `matches`의 `Self::None` 갈래(:37), `keymap.rs:82`, `state/tests.rs:1559`, `screens/settings/tests.rs:594`의 `ModMatch::None |` 패턴 |
| b | `rtt-tui/src/chrome/ctx.rs:17` `RenderCtx.now` | 값은 넣지만 어디서도 읽지 않는다 | 필드와 그 위 주석을 지운다. `RenderCtx { … }`를 만드는 7곳에서 `now:` 줄도 지운다: `onboarding.rs:1048`, `chrome/mod.rs:133`, `:420`, `screens/range_summary.rs:441`, `screens/settings/render.rs:203`, `screens/player/tests.rs:377`, `screens/sessions/tests.rs:289`. 이 때문에 쓰지 않게 된 `Instant` import도 지운다 |
| c | `rtt-pipeline/src/notes.rs:942` `on_request_summary` | 제품은 `on_request_summary_with_resume`만 부른다. 이 함수는 단위 테스트 4곳에서만 쓴다 | `#[cfg_attr(not(test), allow(dead_code))]`를 `#[cfg(test)]`로 바꾼다 |
| d | `rtt-captions/src/mic_menu.rs:65` `RevealStrategy::Restore` | 제품은 `Offscreen`만 쓴다(P-1 측정으로 고름). 단위 테스트는 두 전략을 모두 돌리고, 실제 Win32 `reveal`에도 갈래가 있다 | 남긴다. allow를 `#[cfg_attr(not(test), allow(dead_code))]`로 좁히고, variant에 "P-1에서 기본값에서 뺀 대안이고, 테스트에서만 만든다"는 한 줄 doc을 단다. 지우면 전략 인자 전체가 무의미해져서, 손대기 조심스러운 Live Captions 창 코드를 크게 고쳐야 한다 |

### 2.1 계약 (W2)

- 동작은 바뀌지 않는다. 테스트를 더하거나 빼지 않는다. `cargo test --workspace -q -- --list`의 이름 목록이 main과 같다.
- 테스트 파일에서 고칠 수 있는 것은 T-3 a의 패턴 두 곳과 T-3 b의 `now:` 두 곳뿐이다.
- 끝나면 `cargo check --workspace --all-targets`에서 경고가 없다. 제품 코드의 dead_code 허용은 T-3 d 한 곳만 남는다.
- 단계마다 커밋을 나눈다.
  - `w2: share the same-language alert helper`
  - `w2: build the pipeline engine in one place`
  - `w2: drop or narrow dead_code allows`
- **보고서** `reports/W2-tidy.md`에 다음을 적는다.
  - 커밋 해시 셋
  - 지점별 diff 요약
  - 테스트 이름 목록 비교
  - check 결과

---

## 3. 공통 금지 (W1, W2)

- 기존 테스트의 기대값을 바꾸지 않는다. 깨지면 고치지 말고 질문 보고한다.
- 문구, 스타일, 감싸기 규칙을 바꾸지 않는다. 폭 6 이하에서 글머리표 첫 줄이 넘치는 문제도 이번에는 고치지 않는다.
- 다음을 하지 않는다.
  - `Cargo.toml` 변경, 새 의존성 추가
  - T-3 d 말고 `#[allow(...)]` 추가
- 다음도 하지 않는다.
  - 실제 장치, Live Captions, LLM, 노트 CLI 호출
  - 창 띄우기
  - push, `npm publish`, `npm login`

## 4. 소유

두 작업자의 파일은 겹치지 않는다.

| 작업자 | 파일 |
|---|---|
| W1 | `crates/rtt-tui/src/notes_layout.rs`(새 파일)<br>`crates/rtt-tui/src/notes_golden_tests.rs`(새 파일)<br>`crates/rtt-tui/src/lib.rs`의 `mod` 줄 두 개<br>`screens/live/notes.rs`, `selection.rs`<br>`markdown_golden_tests.rs`의 선택 쪽 호출 경로(C-A1의 경우만)<br>`reports/W1-notespane.md` |
| W2 | `state/mod.rs`<br>`screens/live/mod.rs`(`apply_languages_update`만)<br>`rtt-pipeline/src/runtime.rs`<br>`keymap.rs`, `chrome/ctx.rs`, `chrome/mod.rs`, `onboarding.rs`<br>`screens/range_summary.rs`, `screens/settings/render.rs`<br>`screens/player/tests.rs`, `screens/sessions/tests.rs`, `state/tests.rs`, `screens/settings/tests.rs`(T-3의 지점만)<br>`rtt-pipeline/src/notes.rs`(:942만), `rtt-captions/src/mic_menu.rs`(:65만)<br>`reports/W2-tidy.md` |

## 5. 오케스트레이터 검증

- **V-1 (W1)** M1의 제품 코드 diff가 가시성 변경뿐인지 본다. M1 커밋에서 고정 출력 테스트를 직접 돌린다.
- **V-2 (W1)** M1→M2에서 `notes_golden_tests.rs`가 바뀌지 않았는지 본다. `markdown_golden_tests.rs`의 기대값 줄도 바뀌지 않았는지 본다.
- **V-3 (W1)** 무작위 대조를 별도 worktree와 별도 `target`에서 돌린다.
  - main의 화면 함수 셋(`keynote_prefix_spans`, `notes_empty_copy` 포함)과 선택 함수 셋을 `old_*`로 옮겨 둔다.
  - 무작위 `NotesView` 2만 개 이상을 폭 1~60, `pending_delete` 여러 값, Theme 셋에서 새 코드와 비교한다.
  - 대조 테스트가 차이를 잡는지 뮤테이션으로 한 번 확인한다.
- **V-4 (W2)**
  - T-1: helper 본문이 지운 두 블록과 같은 논리인지 본다.
  - T-2: `build_engine`의 체인 줄이 지운 줄과 같은 순서·인자인지 diff로 본다.
  - T-3: 표의 지점만 바뀌었는지 본다.
  - 테스트 이름 목록이 main과 같은지 본다.
- **V-5 (main)** 두 브랜치를 merge한 뒤 다음을 확인한다.
  - `check.ps1`
  - 테스트 이름 목록
  - 릴리스 빌드
  - `check-imports` DLL 15개
  - `npm-smoke` 5/5
- 동작 변화가 없으므로 다음 릴리스에 같이 넣는다. 끝나면 worktree와 빌드 출력을 지운다.

## 6. 범위 밖 (다음 후보)

- Say 칸도 화면 줄과 선택 줄을 따로 만든다(`selection.rs`의 `build_say_selectable_lines`). 이번 결과를 보고 같은 방식으로 넓힐지 정한다.
- 폭 6 이하에서 글머리표 첫 줄이 넘치는 문제는 동작 변경이라 따로 승인을 받는다.
- 아래는 `docs/atlas-review.md` 12.4의 나머지다.
  - `handle_mouse`(28)와 `handle_live_context_key`(27)를 나누는 일
  - export 결과 처리 3벌
  - `LiveScreen`의 필드 80개
