# W1 보고서 — Markdown 요약 렌더러 합치기 (mdrender)

- 작업자: W1 (`rtt/w1-mdrender`, worktree `C:\Users\user\source\RTT\.worktrees\md1`)
- 기준 커밋: `main` `11cddcf` (`docs: mdrender plan and W1 task`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\md1\target`

## 1. 커밋 해시

| 단계 | 커밋 해시 | 커밋 메시지 | 내용 |
|---|---|---|---|
| M1 | `374dc9a` (`374dc9a40017abf2a39f836a2911d3f89458a931`) | `w1: pin markdown summary rendering with golden tests` | A(`notes.rs`)·B(`range_summary.rs`)·C(`selection.rs`) 가시성만 `pub(crate)`로 올리고 `markdown_golden_tests.rs` 추가 |
| M2 | `32f5e5d` (`32f5e5db0a62e867a2c1ed24198340be887004e8`) | `w1: share one markdown summary layout for screen and selection` | `markdown.rs`(C-1) 추가, A·B 제거 및 호출부 교체, C를 `layout_markdown` 변환으로 교체, 미사용 `display_width` import 정리(`range_summary.rs`), 고정 출력 테스트 호출 경로만 교체 |

## 2. 고정 출력 테스트 사례 수

- 총 **112개** (`CASES: &[(&str, usize)]` — 14종 입력 × 폭 8개 `[0, 1, 5, 6, 7, 20, 40, 80]`).
  - 입력 14종:
    1. 빈 문자열 (`""`)
    2. 빈 줄만 있는 입력 (`"   \n\t\n\n  "`)
    3. 제목 `#`~`######`
    4. 제목 경계 (`####### seven`, `#nospace`, `#` 단독, `##\tTabbed heading`)
    5. 빈 제목과 연속 빈 줄 혼합 (`"Before\n\n#\n\n##   \nAfter\n\n#"`)
    6. `- ` 긴 글머리표
    7. `* ` 긴 글머리표
    8. `• ` 긴 글머리표
    9. 표시만 있거나 뒤 공백이 여러 개인 글머리표 (`"-\n-   \n-   extra spaces after marker"`)
    10. 공백 없는 긴 한국어
    11. 공백 있는 한국어 + 한국어 글머리표
    12. 연속 빈 줄, 앞뒤 빈 줄, 앞에 공백이 있는 글머리표 (`"   - indented bullet wraps nicely"`)
    13. CRLF + 번호 목록 (`1. First numbered item`) + 글머리표
    14. `notes_ui_tests.rs`의 `sample_summary_markdown()`과 같은 실제 요약 모양
- 추가된 테스트 3건 (`crates/rtt-tui/src/markdown_golden_tests.rs`):
  - `markdown_golden_tests::golden_screen_matches_expected` (M1에서 A·B 모두 동일 `EXPECTED_SCREEN`과 대조, M2에서 `markdown_styled_lines`로 경로만 교체)
  - `markdown_golden_tests::golden_selectable_matches_expected` (`append_notes_markdown_selectable`과 `EXPECTED_SELECTABLE` 대조)
  - `markdown_golden_tests::invariant_i1_screen_and_selectable_lockstep` (C-2 I-1 불변식 전 사례 검증)
- M1→M2에서 `crates/rtt-tui/src/markdown_golden_tests.rs` 기대값 변경 줄 수: **0줄** (호출 함수 경로 3곳만 교체, `+3/-4`).

## 3. 발견한 경계 동작 (모두 기존 동작 그대로 유지)

1. **`width == 0`에서의 비대칭**: 제목과 일반 본문은 `wrap_text(..., 0)`이 빈 벡터를 돌려주어 0줄이 되지만, 글머리표는 `text_w = width.saturating_sub(indent_w).max(1)` 때문에 `text_w == 1`로 감싸져 글자 단위로 출력된다. (화면·선택 양쪽이 동일하게 동작하며 I-1 유지.)
2. **`width <= marker_w + 4` (`width <= 6`)에서 글머리표 첫 줄 폭 초과**: `width <= 6`이면 `indent_w = 0`, `text_w = width`가 되어 항목 본문을 `width`에 맞춰 감싼 뒤 첫 줄 앞에 `marker`(폭 2)를 붙인다. 이 때문에 첫 줄 표시 폭이 최대 `width + 2`가 된다(예: `width = 5`에서 `"- First"`는 7셀). `width = 7`부터 `indent_w = 2`, `text_w = 5`로 전환되어 둘째 줄부터 2셀 들여 쓰기(`x_offset = 2`)가 적용된다.
3. **표시만 있는 글머리표 줄(`"-   "`)과 표시 뒤 다중 공백(`"-   extra ..."`)**: `raw_line.trim_end().trim_start()`가 먼저 실행되므로 `"-   "`는 `"-"`가 되어 글머리표 분기(`strip_prefix("- ")`)를 타지 않고 일반 본문 `"B|-"`로 처리된다. `"-   extra ..."`는 `strip_prefix("- ")` 뒤 남은 선행 공백을 `wrap_text`의 `split(' ')`가 건너뛰어 `"- extra ..."`로 정규화된다.
4. **빈 제목(`"#"`, `"##   "`)과 빈 줄 합치기**: 내용이 빈 제목 줄은 출력 줄을 만들지 않으며 직전 빈 줄 상태를 초기화하지 않는다. 따라서 `"Before\n\n#\n\n##   \nAfter\n\n#"`는 빈 줄 1개로 합쳐지고 끝의 빈 줄도 제거되어 `["B|Before", "", "B|After"]`가 된다.
5. **제목 비매칭 및 번호 목록**: `#` 7개(`"####### seven"`), 공백 없는 `#` (`"#nospace"`), 번호 목록(`"1. First numbered item"`)은 모두 일반 본문(`Body`)으로 처리되고, `"##\tTabbed heading"`은 탭 구분 제목(`Heading`)으로 처리된다.
6. **선행 공백이 있는 글머리표(`"   - x"`)**: `trim_start()`로 앞 공백이 제거된 뒤 글머리표로 인식되므로 `"- x"`와 동일하게 처리된다.
7. **공백 없는 한국어 `width == 1`**: 2셀 한글이 글자당 1줄씩 배치되며 연속 줄은 `continued = 1, join_with_space = 0`이 된다.

## 4. M2 `git diff --stat`

`git diff --stat 374dc9a..32f5e5d` 결과:

```text
 crates/rtt-tui/src/lib.rs                   |   1 +
 crates/rtt-tui/src/markdown.rs              | 176 ++++++++++++++++++++++++++++
 crates/rtt-tui/src/markdown_golden_tests.rs |   7 +-
 crates/rtt-tui/src/screens/live/notes.rs    |  83 +------------
 crates/rtt-tui/src/screens/range_summary.rs |  71 +----------
 crates/rtt-tui/src/selection.rs             |  84 ++-----------
 6 files changed, 201 insertions(+), 221 deletions(-)
```

- 소유 경로 외 수정 없음(`git diff --name-only main` 6개 파일 전부 W1 소유 경로).
- `Cargo.toml` 변경 없음, `#[allow(...)]` 추가 0건.

## 5. check 결과 및 완료 조건 검증

- `.\scripts\check.ps1`: **ALL CHECKS PASSED** (exit code 0)
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 경고 0, 오류 0
  - `cargo test --workspace`: **851 passed, 0 failed, 17 ignored** (합계 868, doctest 0)
  - `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.11.0`
  - `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 167 files`
  - `node scripts/check-deps.mjs`: `[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)`
- 테스트 이름 검증 (`cargo test --workspace -q -- --list` 중 `: test$` 줄 비교):
  - 기준(main `11cddcf`): **865개**
  - 현재(M2 `32f5e5d`): **868개**
  - 누락된 기존 테스트 이름: **0개**
  - 추가된 테스트 이름: **3개** (`markdown_golden_tests::*`)
- `git diff --stat main -- crates/rtt-tui/tests`: **비어 있음** (변경 0건)
