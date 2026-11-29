# W2 보고서 — pipeline 대기열·끝난 노트 helper (pipetidy)

- 작업자: W2 (`rtt/w2-pipetidy`, worktree `C:\Users\user\source\RTT\.worktrees\pp2`)
- 기준 커밋: `aad1e15` (`docs: finaltidy plan and W1-W3 task files`, `git merge-base main HEAD`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\pp2\target`

## 1. 완료한 작업 항목 번호와 미완료 항목

- **완료**:
  - **M1** (`70324b3` / `70324b307654dd9224b6cd21a3372f58e58e56a2`, `w2: pin pipeline queue and ended-note results with tests`):
    - `crates/rtt-pipeline/tests/pipeline_pin_tests.rs` 추가(2,746줄, 통합 테스트 25개, 모두 `pin_pipeline_` 접두어): 계획서 4.3의 P-P1~P-P5 전 사례를 오프라인 `PipelineEngine::handle`, OS 임시 폴더(`TempDir` Drop 정리), thread별 capture logger로 고정.
    - 제품 코드 변경: 0줄 (`git diff aad1e15..70324b3`은 `pipeline_pin_tests.rs` 단독).
  - **M2** (`6f1d819` / `6f1d81931c7422967bdf31fc8444630062003ef2`, `w2: share pipeline queue and ended-note helpers`):
    - `crates/rtt-pipeline/src/engine.rs` (+30/-81줄, 순감 -51줄):
      - **E-1**: `enforce_translation_disabled` 반복문 본문을 `self.complete_closed_without_translation(id)` 호출로 치환.
      - **E-2**: private 메서드 `drop_queued_closed(&mut self, id: SentenceId)` 도입, 3곳(`handle_skipped_me_sentence`, `handle_open_sentence_translation`, `handle_closed_sentence_translation`) 치환.
      - **E-3**: private 자유 함수 `job_id_allocator(next_job_id: &mut u64) -> impl FnMut() -> u64 + '_` 도입, 6곳(`on_clear_live`, `on_request_summary`, `on_note_lines_loaded`, `maybe_dispatch_notes_keynotes`, `on_summary_result`, `on_brief_result`)과 `alloc_job_id` 치환.
    - `crates/rtt-pipeline/src/notes.rs` (+25/-41줄, 순감 -16줄):
      - **N-1**: private 자유 함수 `ended_note_error_effect(err: LlmError, what: &str) -> NoteCallEffect` 도입(`notes.rs` 내부에 두어 target `rtt_pipeline::notes`와 warn 문구 `"{what} for ended note failed: {err}"` 유지), 3곳(`apply_ending_keynotes_result`, `apply_ending_summary_result`, `apply_ending_brief_result`) 치환.
      - **N-2**: private 메서드 `settle_ending(&mut self, pos: usize)` 도입(`emit_ended_if_needed` → `self.ending.remove(pos)` 순서 유지), 3곳 치환.
    - M1 테스트(`pipeline_pin_tests.rs`), 기존 통합 테스트 17개 파일, `engine.rs`/`notes.rs` 내 `#[cfg(test)]` 모듈은 0줄 변경.
- **미완료 항목**: 없음.

## 2. `check.ps1` 실행 결과 (마지막 출력)

`.\scripts\check.ps1` 실행 결과: **ALL CHECKS PASSED** (exit code 0)

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
==> cargo test --workspace
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.11.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 171 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

- `cargo test --workspace` 합계 (`check.ps1` 출력 합산): **997 passed, 0 failed, 17 ignored** (합계 1,014, doctest 0). 실제 API 호출(`--ignored`)이나 장치·창·소리 실행 없음.

## 3. 인수 기준별 통과 여부와 측정값

| 항목 | 결과 | 측정값 / 확인 방법 |
|---|---|---|
| M1 고정 테스트 사례 수 (4.3) | 통과 | 총 **25개** (`pin_pipeline_*` 접두어): P-P1 **2개**(in-flight 닫힘·열림·대기열 2개·기완료 2종·기록 쓰기 / 재시도 대기·대기열 2개·기록 쓰기), P-P2 **6개**(E-2 3자리 × 대기열/backlog guard·재시도), P-P3 **2개**(E-3 6자리 전체 + resumed 경로, `job_id` 리터럴 고정), P-P4 **12개**(끝난 노트 keynotes·summary·brief × Ok/Cancelled/MissingKey/Timeout, `NoteEvent`·`UiUpdate`·`cost_meter.errors()`·`rtt_pipeline::notes` 로그 고정), P-P5 **3개**(2개 job 완료 순서 3종: 첫 결과 `Ended` 없음, 둘째 `Ended` 있음, 이후 결과 무시). |
| M1 제품 코드 범위 (V-1) | 통과 | `git diff --stat aad1e15..70324b3`: `crates/rtt-pipeline/tests/pipeline_pin_tests.rs` (+2,746줄)만 추가, 제품 코드 0줄 변경. |
| M1→M2 테스트 무변경 (C-5, V-2) | 통과 | `git diff --stat 70324b3..6f1d819 -- crates/rtt-pipeline/tests` 비어 있음(0줄). `engine.rs` `#[cfg(test)]` 모듈 및 `notes.rs` `:1977` 이후 테스트 모듈 0줄 변경. |
| M2 `git diff --stat` | 통과 | `git diff --stat 70324b3..6f1d819`: `engine.rs` (+30/-81), `notes.rs` (+25/-41), 총 2파일 +55/-122(순감 -67줄). |
| M2 중복 제거 불변식 (4.4) | 통과 (비대상 2종 주석) | `rg -n` 검사 결과: `engine.rs` `closed_queue.retain(` **1곳**(`drop_queued_closed`:1119), `notes.rs` 제품 코드 `for ended note failed` **1곳**(`ended_note_error_effect`:804), job id 할당 증가 `*next_job_id = next_job_id.saturating_add(1)` **1곳**(`job_id_allocator`:99). 비변경 문턱값 계산 `let next_valid = self.next_job_id.saturating_add(1);` 2곳(`handle_skipped_me_sentence`:1316, `enforce_translation_disabled`:3077)과 `s.translation`을 지우지 않는 `flush_pending_without_key`(:3145)의 `s.completed_without_translation = true;`는 1.3/2.2 대상 외이며 동작이 달라 그대로 유지(아래 4항 참조). |
| 로그·순서·API 계약 (C-1~C-4, V-3) | 통과 | `ended_note_error_effect`를 `notes.rs`에 두어 target `rtt_pipeline::notes` 유지, `what`에 `"late keynotes update"` / `"summary"` / `"brief"`를 전달해 기존 warn 문구 3종과 글자 단위로 일치. `EntryUpsert` → `persist_closed_sentence` 순서와 `emit_ended_if_needed` → `self.ending.remove(pos)` 순서 유지. `pub`·`pub(crate)` 시그니처 변경 0건. |
| 테스트 이름 목록 비교 (4.7) | 통과 | `cargo test --workspace -q -- --list` 중 `: test$` 줄 비교: 기준 `main`(`aad1e15`) **989개** → M2(`6f1d819`) **1,014개**, 누락 **0개**, 증가 **25개** 전부 `pin_pipeline_*`, 그 외 증가 **0개**. |
| 소유 경로·금지 사항 (C-6, C-7, 4.7) | 통과 | `git diff --name-only main..HEAD`: `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-pipeline/src/notes.rs`, `crates/rtt-pipeline/tests/pipeline_pin_tests.rs`, `reports/W2-pipetidy.md`. W1(`rtt-session`/`rtt-store`)·W3(`rtt-tui`)·`rtt-testkit`·`Cargo.toml` 무변경. `#[allow(..)]` 추가 0건, 실제 API/키 읽기/장치 호출/push/merge 없음. |

## 4. 계약에서 벗어난 점, 임시 우회

- 없음.
- 4.4의 문자열 검색 항목에 대한 참고 사실:
  - `engine.rs`에서 `next_job_id.saturating_add(1)` 부분 문자열은 할당 함수 `job_id_allocator`(:99) 1곳 외에, `self.next_job_id`를 변경하지 않고 유효 job 하한만 계산하는 `let next_valid = self.next_job_id.saturating_add(1);` 2곳(`handle_skipped_me_sentence`:1316, `enforce_translation_disabled`:3077)에 기존 그대로 남아 있음.
  - `engine.rs`에서 `s.completed_without_translation = true;`는 `complete_closed_without_translation`(:2754) 1곳 외에 `flush_pending_without_key`(:3145) 1곳에 남아 있음. `flush_pending_without_key`는 `s.translation = None`으로 지우지 않고 `is_closed_translation_up_to_date`·`completed_without_translation` 검사도 하지 않아 1.3(h)·2.2 E-1 대상이 아니므로 C-1(동작 보존)에 따라 건드리지 않음.

## 5. 열린 질문

- 없음.
