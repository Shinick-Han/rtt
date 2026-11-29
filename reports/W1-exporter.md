# W1 보고서 — export 결과 처리 helper (exporter)

- 작업자: W1 (`rtt/w1-exporter`, worktree `C:\Users\user\source\RTT\.worktrees\ex1`)
- 기준 커밋: `c1d2e55` (`docs: exporter plan and W1 task`, `git merge-base main HEAD`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\ex1\target`

## 1. 완료한 작업 항목 번호와 미완료 항목

- **완료**:
  - **M1** (`6042127` / `60421276538610b956671f8a035cad3a12f6822d`, `w1: pin exporter results with tests`): `crates/rtt-notes/src/exporter/pin_tests.rs` 추가(2,171줄, 테스트 함수 38개), 제품 코드는 `crates/rtt-notes/src/exporter.rs` 끝의 `#[cfg(test)] mod pin_tests;` 선언만 추가.
  - **M2** (`f79b683` / `f79b6836c53a5436266f934b4200fd03ce031d53`, `w1: share exporter result handling helpers`): `crates/rtt-notes/src/exporter.rs`에 private helper 4개(**E-1** `cli_run_failure`, **E-2** `cli_json_result`, **E-3** `commit_export_chunk`, **E-4** `fail_export`)를 도입하고 1.1(7곳), 1.2(6곳), 1.3(4곳), 1.4(10곳)의 반복을 교체. `pin_tests.rs`와 기존 `tests` 모듈은 0줄 변경.
- **미완료 항목**: 없음.
- **고정 못 함 (계획서 4장 M1 예외)**:
  - `flush_notion` 내 `TempMarkdownFile::create(&chunk)` 실패 분기(`Err(err)`): OS 임시 디렉터리 쓰기 실패는 가짜 `CliRunner`로 결정적 재현이 어려워 억지로 만들지 않고 "고정 못 함"으로 남김. M2에서는 기존 `record.export.last_error = Some(msg.clone()); return ExportOutcome::Failed(msg);`를 `return fail_export(record, sanitize_error_message(&err.to_string()))`로 동일 동작 치환함.

## 2. `check.ps1` 실행 결과 (마지막 출력)

`.\scripts\check.ps1` 실행 결과: **ALL CHECKS PASSED** (exit code 0)

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
==> cargo test --workspace
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.11.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 170 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

- `cargo test --workspace` 합계 (`check.ps1` 전체 출력 합산): **893 passed, 0 failed, 17 ignored** (합계 910, doctest 0).

## 3. 인수 기준별 통과 여부와 측정값

| 항목 | 결과 | 측정값 / 확인 방법 |
|---|---|---|
| M1 고정 테스트 사례 수 | 통과 | 총 **38개** 테스트 함수 (`exporter::pin_tests::*`): 계획서 최소 30종(`P-O1`~`P-O12`, `P-N1`~`P-N11`, `P-R1`~`P-R7`) 전부 포함 + 세부 분기(`P-O8a`/`P-O8b`, `P-O11b`, `P-R1a`/`P-R1b`, `P-R4a`/`P-R4b`, `P-R5a`/`P-R5b`, `P-R7a`/`P-R7b`) 및 `flush_pending_export_with_cache` CLI 미발견(`P-F1`, `P-F2`). 모든 사례가 반환값·`record.export` 전체·`spawn_failed`·`on_progress` 횟수 및 스냅샷·runner 인자 목록 전체를 리터럴 기대값으로 검증. |
| M1 제품 코드 범위 (V-1) | 통과 | `git diff c1d2e55..6042127 -- crates/rtt-notes/src/exporter.rs`는 파일 끝 `#[cfg(test)] mod pin_tests;` (+3/-0줄)뿐. |
| M1→M2 테스트 무변경 (C-5, V-2) | 통과 | `git diff --stat 6042127..f79b683 -- crates/rtt-notes/src/exporter/pin_tests.rs` 비어 있음(0줄). `exporter.rs`의 `mod tests` 블록 변경 0줄. |
| M2 `git diff --stat` | 통과 | `git diff --stat 6042127..f79b683`: `crates/rtt-notes/src/exporter.rs \| 220 ++++++++++-----------` (99 insertions, 121 deletions, 순감 -22줄). |
| M2 중복 제거 불변식 | 통과 | `rg -n 'spawn_failed = true\|exported_items_in_block =\|ExportOutcome::Failed\(' crates/rtt-notes/src/exporter.rs`: 제품 코드에서 `*spawn_failed = true` 1곳(`cli_run_failure`), `record.export.exported_items_in_block =` 1곳(`commit_export_chunk`), `ExportOutcome::Failed(` 1곳(`fail_export`). `*ctx.spawn_failed = true` 0곳. |
| label 문자열 리터럴·임시 파일 순서 (C-2, C-3, V-3) | 통과 | `exporter.rs`의 CLI label 리터럴 10종(`obsidian vaults list`, `notion pages list`, `obsidian notes append`, `obsidian notes create`, `notion pages append`, `notion pages create`, `obsidian notes replace`, `notion blocks delete`, `notion blocks edit`, `notion blocks list`)이 `main`과 동일. `flush_notion` append·create 두 곳 모두 `let res = ctx.runner.run(...); drop(tmp); match cli_json_result(...)` 순서 유지. |
| 테스트 이름 목록 비교 | 통과 | `cargo test --workspace -q -- --list` 중 `: test$` 줄 비교: 기준 `main`(`c1d2e55`) **872개** → M2(`f79b683`) **910개**, 누락 **0개**, 증가 **38개** 전부 `exporter::pin_tests::*` (그 외 증가 **0개**). |
| `crates/rtt-notes/tests` 무변경 | 통과 | `git diff --stat main -- crates/rtt-notes/tests`: 비어 있음(0건). |
| 소유 경로·금지 사항 (C-4, C-6) | 통과 | `git diff --name-only main..HEAD`: `crates/rtt-notes/src/exporter.rs`, `crates/rtt-notes/src/exporter/pin_tests.rs`, `reports/W1-exporter.md`. `Cargo.toml` 변경 0건, `#[allow(..)]` 추가 0건, 공개/`pub(crate)` 시그니처 무변경, 실제 CLI·네트워크 호출 없음. |

## 4. 계약에서 벗어난 점, 임시 우회

- 없음.
- 모든 `pin_tests.rs` 테스트는 가짜 runner(`PinRunner`)와 OS 임시 폴더(`TempMarkdownFile`)만 사용했으며 실제 Obsidian·Notion CLI 실행이나 vault·Notion 쓰기를 수행하지 않음.

## 5. 열린 질문

- 없음.
