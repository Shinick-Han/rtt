# W1 보고서 — Notes 칸 짝 맞추기 (notespane)

- 작업자: W1 (`rtt/w1-notespane`, worktree `C:\Users\user\source\RTT\.worktrees\np1`)
- 기준 커밋: `3660941` (`docs: tidy plan and W1/W2 tasks`, `git merge-base main HEAD`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\np1\target`

## 1. M1·M2 커밋 해시

| 단계 | 커밋 해시 | 커밋 메시지 | 내용 |
|---|---|---|---|
| M1 | `875bef4` (`875bef4e50a68f010c581821be9f6781457346a9`) | `w1: pin notes pane screen and selection lines with golden tests` | 제품 코드는 `screens/live/notes.rs`의 `KeynotesBuildCtx`(필드 포함) 및 화면 함수 셋 가시성 `pub(crate)` 변경과 `lib.rs`의 `#[cfg(test)] mod notes_golden_tests;`만 수정. `notes_golden_tests.rs` 추가 |
| M2 | `9fea715` (`9fea715681216bb13b1ce799802f28631f9b1e14`) | `w1: build notes pane lines once for screen and selection` | `notes_layout.rs`(C-A1) 추가, `notes.rs`·`selection.rs`의 세 쌍 함수를 layout 결과 변환(각각 private `style_notes_line`·`push_notes_lines`)으로 교체, 미사용 함수(`notes_empty_copy`, `keynote_prefix_text`, `keynote_prefix_spans`, `append_notes_markdown_selectable`) 및 import 정리, `markdown_golden_tests.rs` 선택 호출 경로만 `fill_summary_body_selectable`로 교체 (`notes_golden_tests.rs` 무변경) |

## 2. 사례 수

- **불변식 테스트 (`invariant_i1_i2_all_cases_all_themes`)**: 시나리오 **19종** × 폭 **11개**(`[1, 5, 10, 11, 12, 13, 15, 16, 20, 40, 80]`) = **209개 사례** × 테마 **3개**(`Dark`, `Light`, `Plain`) = **627건** (매 건마다 한 칸 Notes·나뉜 키 포인트·나뉜 Summary 본문 3쌍에 대해 I-1·I-2 검증).
- **고정 출력 기대값 테스트 (`Dark` 테마, 3쌍 화면+`item_ranges`+선택 6개 테이블)**: **48개 사례** (`GOLDEN_CASES`, 시나리오 19종 전부와 폭 11개 전부 포함, 파일 총 3,957줄).
  - 시나리오 19종 구성:
    - 안내문(두 분기): `id=None`/`id=Some` × `notes_enabled` true/false × `summary_key` 기본값(`"F8"`)/사용자 키(`"Ctrl+M"`) + `review=Drafting` 조합 2건 (총 7종)
    - 키 포인트 3종(`Auto`/`Pinned`/`Memo`): 짧은 글, 감싸지는 긴 글, 빈 글(`""`), 공백 없는 긴 한국어, 선행 개행(`"\nLeading newline"`), UTC 및 `+09:00` (2종)
    - `pending_delete`: `None`, 첫 키 포인트(`Some(0)`), 감싸지는 키 포인트(`Some(1)`), 빈 글 키 포인트(`Some(2)`) (3종)
    - 요약·검토 조합: `Generating`(빈 글, Markdown + `Drafting`), `Done`(빈 본문 + `Merged`, Markdown + `Failed` + 한국어 키 포인트 + `+09:00`), `Failed`(긴 메시지 + `Failed`), 경계 사례 2종(`Done` 빈 제목 `"#"` + `Merged`, `Failed` 빈 메시지 + `Drafting`) (7종)
- 추가된 테스트 4건 (`crates/rtt-tui/src/notes_golden_tests.rs`):
  - `notes_golden_tests::golden_single_notes_matches_expected`
  - `notes_golden_tests::golden_split_keynotes_matches_expected`
  - `notes_golden_tests::golden_split_summary_matches_expected`
  - `notes_golden_tests::invariant_i1_i2_all_cases_all_themes`
- M1→M2 변경 확인:
  - `crates/rtt-tui/src/notes_golden_tests.rs` 변경: **0줄**
  - `crates/rtt-tui/src/markdown_golden_tests.rs` 기대값 변경: **0줄** (선택 호출부만 교체)

## 3. C-A1에서 추가한 필드

- `NotesLineRole::KeynoteFirst`에 `has_body: bool` 필드 1개 추가:
  ```rust
  KeynoteFirst {
      kind: KeynoteKind,
      prefix_len: usize,
      has_body: bool,
  }
  ```
- **추가 이유**: 기존 `notes.rs`는 `wrap_text(&kn.text, text_w)`가 빈 벡터(`wrapped.is_empty()`, 예: `""` 또는 `"   "`)일 때 접두어 span만 내보내고, 비어 있지 않지만 첫 chunk가 `""`인 경우(예: `"\nLeading newline"`)에는 접두어 뒤에 빈 `("", body)` span을 하나 더 붙인다. `text[prefix_len..]`만으로는 두 경우를 구분할 수 없으므로 `has_body: !wrapped.is_empty()`로 바이트 단위 span 일치를 유지했다.

## 4. 발견한 경계 동작 (모두 기존 동작 그대로 유지)

1. **키 포인트 본문 `wrapped.is_empty()` vs 첫 줄이 `""`인 경우의 span 수 차이**: `kn.text = ""`는 접두어 span만 출력(`"0|18:15  :m"`)되지만, `kn.text = "\nLeading newline"`은 첫 chunk가 빈 문자열이어서 뒤에 빈 body span이 붙는다(`"3|18:15  :m|:b"`). 선택 줄은 둘 다 동일하게 접두어만 담긴 한 줄이다.
2. **안내문 두 분기의 `review` 검사 비대칭**: `id == None && keynotes.is_empty() && summary == Idle`인 첫째 분기는 `review`를 보지 않고 안내문을 출력한다(한 칸 Notes에서는 그 뒤에 빈 줄과 검토 줄이 이어짐). 반면 `id == Some(...)`인 둘째 분기는 `review == Idle`도 함께 확인하므로 `review != Idle`이면 안내문이 나오지 않는다.
3. **좁은 폭(`width <= prefix_w + 4`)에서 키 포인트 첫 줄 폭 초과**: `Auto`(접두어 폭 7)는 `width <= 11`, `Pinned`(폭 8)는 `width <= 12`, `Memo`(폭 11)는 `width <= 15`에서 `indent_w = 0`, `text_w = width`가 되어 첫 줄(`prefix + chunk`) 표시 폭이 최대 `width + prefix_w`까지 넘친다. 각각 `width = 12, 13, 16`부터 `indent_w = prefix_w`가 적용되어 둘째 줄부터 들여 쓰인다.
4. **빈 제목 Markdown(`"#"`) 뒤 연속 빈 줄**: 한 칸 Notes의 `Done`/`Generating`에서 `!text.trim().is_empty()`가 참이지만 `layout_markdown("#", width)` 결과가 0줄인 경우, 요약 머리줄 뒤에 빈 줄이 1개 들어가고 이어서 `review`가 있으면 `!lines.is_empty()`가 참이어서 빈 줄이 1개 더 붙어 연속 빈 줄 2개가 된다. 나뉜 Summary 본문에서는 본문이 0줄로 유지되어 검토 줄 앞에 빈 줄이 붙지 않는다.
5. **빈 실패 메시지(`Failed { message: "" }`)와 검토 줄**: 앞에 키 포인트가 없고 `Failed { message: "" }`이면 0줄이 추가되어 검토 줄 앞에 빈 줄이 붙지 않는다. 앞에 줄이 있을 때는 실패 구역 시작 빈 줄 1개 + 검토 구역 시작 빈 줄 1개가 붙는다.
6. **`SummaryDivider` 가로줄 임계값**: `"Summary · HH:MM"`(폭 15)에서 `label_w + 2 < width` 조건이므로 `width <= 17`에서는 라벨만 나오고, `width >= 18`부터 `" "`(muted) + `"─".repeat(width - label_w - 1)`(rule, 최소 2칸)가 붙는다.

## 5. M2 `git diff --stat`

`git diff --stat 875bef4..9fea715` 결과:

```text
 crates/rtt-tui/src/lib.rs                   |   1 +
 crates/rtt-tui/src/markdown_golden_tests.rs |  19 +-
 crates/rtt-tui/src/notes_layout.rs          | 317 ++++++++++++++++++++++++++
 crates/rtt-tui/src/screens/live/notes.rs    | 336 ++++++++++------------------
 crates/rtt-tui/src/selection.rs             | 202 ++++-------------
 5 files changed, 495 insertions(+), 380 deletions(-)
```

- W1 소유 경로 외 수정 없음 (`git diff --name-only 3660941..HEAD`: `lib.rs`, `markdown_golden_tests.rs`, `notes_golden_tests.rs`, `notes_layout.rs`, `screens/live/notes.rs`, `selection.rs` + 본 보고서).
- `Cargo.toml` 변경 없음, `#[allow(...)]` 추가 0건.

## 6. check 결과 및 완료 조건 검증

- `.\scripts\check.ps1`: **ALL CHECKS PASSED** (exit code 0)
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 경고 0, 오류 0
  - `cargo test --workspace`: **855 passed, 0 failed, 17 ignored** (합계 872, doctest 0)
  - `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.11.0`
  - `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 169 files`
  - `node scripts/check-deps.mjs`: `[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)`
- 테스트 이름 목록 검증 (`cargo test --workspace -q -- --list` 중 `: test$` 줄 비교):
  - 기준(`3660941`): **868개**
  - 현재(M2 `9fea715`): **872개**
  - 누락된 기존 테스트 이름: **0개**
  - 추가된 테스트 이름: **4개** (`notes_golden_tests::*`)
- `git diff --stat main -- crates/rtt-tui/tests`: **비어 있음** (변경 0건)
