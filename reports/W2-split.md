# W2 보고서 — 엔진·노트 정리 (SPLIT-M1)

- 작업자: W2
- worktree: `C:\Users\user\source\RTT\.worktrees\w3`
- 브랜치: `rtt/w2-split`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w3\target`
- 기준 `main`: `55603e2` (`git merge main` 완료 → 병합 커밋 `91cb81f`, 충돌 없음)
- 코드 커밋:
  - `04f4a23` — `w2: split on_sentence_update and group translate result args`
  - `1daed74` — `w2: split NotesManager result handlers and group dispatch args`
  - `12ca5d0` — `w2: group exporter args and split review propose and merge helpers`

---

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (`docs/split-plan.md` 4.2 전체)

1. **`rtt-pipeline/src/engine.rs` (`04f4a23`)**:
   - P-3 분할 전 고정 단위 테스트 4건 추가 및 분할 전 코드 통과 확인(`!llm_available` vs `!translation_enabled` 기존 번역 보존 차이, 재개방·수정 마감 시 `pending_closed_retry` 제거, P6 문장부호 제외 일치 시 partial 유지/불일치 시 취소, 동일 closed 진행 중 중복 취소·재큐잉 방지).
   - `PipelineEngine::on_sentence_update`(339줄 → 39줄)를 단계별 내부 메서드로 분할(`upsert_sentence_state`, `record_sentence_phase`, `handle_skipped_me_sentence`, `handle_translation_off_sentence`, `handle_open_sentence_translation`, `handle_closed_sentence_translation`).
   - `#[allow(clippy::too_many_arguments)]` 2건(`on_translate_result`, `apply_translation_success`)을 `pub(crate)` 인자 묶음 구조체(`TranslateResultInput`, `TranslationSuccess`)로 제거.
2. **`rtt-pipeline/src/notes.rs` (`1daed74`)**:
   - P-3 분할 전 고정 단위 테스트 3건 추가 및 분할 전 코드 통과 확인(`current`/`ending`의 `on_summary_result`·`on_brief_result` 취소·`MissingKey`·`superseded` 브리프 후속 실행·`Ended` 발송 경로).
   - `NotesManager::on_summary_result`(157줄 → 36줄), `on_brief_result`(141줄 → 34줄), `on_keynotes_result`(118줄 → 43줄)를 `current` / `ending` 처리 메서드 및 공통 브리프 스케줄 도우미(`schedule_or_supersede_brief`, `dispatch_pending_brief`)로 분할.
   - `#[allow(clippy::too_many_arguments)]` 4건(`maybe_dispatch_keynotes`, `on_keynotes_result`, `on_summary_result`, `on_brief_result`)을 `pub(crate)` 인자 묶음 구조체(`NotesDispatchCtx`, `BriefDispatchCtx`, `KeynotesResultInput`, `SummaryResultInput`, `BriefResultInput`)로 제거.
3. **`rtt-notes/src/exporter.rs` · `crates/rtt-notes/src/review.rs` (`12ca5d0`)**:
   - P-3 분할 전 고정 단위 테스트 5건 추가 및 분할 전 코드 통과 확인(Obsidian 빈 폴더 `--folder` 생략 및 append CLI 인자 순서, `CliError::Spawn` 시 `CliCache` 비우기, 잘못된 Obsidian 폴더 경로의 로컬 브리프 선저장, Notion 중복 제목 `(2)` 접미사·`row_id` 누락·CLI 인자 순서, Obsidian/Notion 병합 중 `NOT_FOUND` 시 `Gone` 처리 및 Notion export JSON 폴백 본문 + CLI 인자 순서).
   - `exporter.rs`의 `#[allow(clippy::too_many_arguments)]` 3건(`flush_obsidian`, `obsidian_create_with_collision_retry`, `flush_notion`)을 `pub(crate)` 인자 묶음 구조체(`ExportRunCtx`, `ObsidianTarget`)로 제거.
   - `review.rs`의 `propose_obsidian`(154줄 → 64줄), `propose_notion`(136줄 → 68줄, `too_many_arguments` 1건 제거), `merge_obsidian_proposal`(132줄 → 48줄), `merge_notion_proposal`(131줄 → 33줄)에서 공통 덩어리(`write_local_brief`, `find_review_cli`, `run_cli_json`, `record_cli_json_failure`, `persist_new_proposal`, `numbered_title`)와 백엔드별 단계 함수를 분리.
   - 외부 명령(`bitefoundry-obsidian`, `notion`) 인자 목록·순서 및 임시 파일(`TempMarkdownFile`) 삭제 시점을 한 글자도 바꾸지 않음.

### 미완료 / 미검증 항목
- 없음(계획서 4.2 전 항목 완료).
- 실제 장치·라이브 캡션·LLM·외부 노트 CLI 호출: **미검증** (지시서 금지).

---

## 2. 나눈 함수 표 및 새 인자 묶음 구조체

### 2.1 나눈 함수 표 (테스트 제외 본문 줄 수)

측정 방법: Python 렉서/중괄호 파서 스크립트로 `crates/rtt-pipeline/src/**` 및 `crates/rtt-notes/src/**`의 `#[cfg(test)]` 블록을 제외한 모든 제품 `fn` 선언 시작 줄부터 닫는 `}` 줄까지 전수 측정.

| 파일 | 대상 함수 | 전(줄) | 후(줄) | 분리한 내부 함수(줄) |
|---|---|---:|---:|---|
| `crates/rtt-pipeline/src/engine.rs` | `PipelineEngine::on_sentence_update` | 339 | 39 | `upsert_sentence_state`(89), `record_sentence_phase`(36), `handle_skipped_me_sentence`(64), `handle_translation_off_sentence`(21), `handle_open_sentence_translation`(27), `handle_closed_sentence_translation`(95) |
| `crates/rtt-pipeline/src/engine.rs` | `PipelineEngine::on_translate_result` | 122 | 125 | `too_many_arguments` 제거(`TranslateResultInput` 도입, 로직 무변경) |
| `crates/rtt-pipeline/src/engine.rs` | `PipelineEngine::apply_translation_success` | 89 | 89 | `too_many_arguments` 제거(`TranslationSuccess` 도입, 로직 무변경) |
| `crates/rtt-pipeline/src/notes.rs` | `NotesManager::on_summary_result` | 157 | 36 | `apply_current_summary_result`(67), `apply_ending_summary_result`(54), `schedule_or_supersede_brief`(26) |
| `crates/rtt-pipeline/src/notes.rs` | `NotesManager::on_brief_result` | 141 | 34 | `apply_current_brief_result`(62), `apply_ending_brief_result`(51), `dispatch_pending_brief`(22) |
| `crates/rtt-pipeline/src/notes.rs` | `NotesManager::on_keynotes_result` | 118 | 43 | `apply_current_keynotes_result`(56), `apply_ending_keynotes_result`(46) |
| `crates/rtt-pipeline/src/notes.rs` | `NotesManager::maybe_dispatch_keynotes` | 57 | 53 | `too_many_arguments` 제거(`NotesDispatchCtx` 도입, 로직 무변경) |
| `crates/rtt-notes/src/review.rs` | `ReviewQueue::propose_obsidian` | 154 | 64 | `existing_pending_obsidian_paths`(15), `create_obsidian_brief_with_retry`(64) + 공통(`write_local_brief`(25), `find_review_cli`(10), `run_cli_json`(12), `persist_new_proposal`(22), `numbered_title`(7)) |
| `crates/rtt-notes/src/review.rs` | `ReviewQueue::propose_notion` | 136 | 68 | `pick_unique_notion_proposal_title`(28) + 위 공통 헬퍼 (`too_many_arguments` 제거) |
| `crates/rtt-notes/src/review.rs` | `ReviewQueue::merge_obsidian_proposal` | 132 | 48 | `move_obsidian_proposal_with_retry`(51), `best_effort_mark_obsidian_merged`(41) + 공통(`run_cli_json`(12), `record_cli_json_failure`(20), `numbered_title`(7)) |
| `crates/rtt-notes/src/review.rs` | `ReviewQueue::merge_notion_proposal` | 131 | 33 | `export_notion_row_to_temp_file`(68), `create_notion_merged_page`(44) + 공통(`run_cli_json`(12), `record_cli_json_failure`(20)) |
| `crates/rtt-notes/src/exporter.rs` | `flush_obsidian` | 88 | 74 | `too_many_arguments` 제거(`ExportRunCtx`, `ObsidianTarget` 도입) |
| `crates/rtt-notes/src/exporter.rs` | `obsidian_create_with_collision_retry` | 68 | 64 | `too_many_arguments` 제거(`ExportRunCtx`, `ObsidianTarget` 도입) |
| `crates/rtt-notes/src/exporter.rs` | `flush_notion` | 113 | 109 | `too_many_arguments` 제거(`ExportRunCtx` 도입) |

- 소유 크레이트(`crates/rtt-pipeline/src/**`, `crates/rtt-notes/src/**`) 전체에서 **150줄 초과 제품 함수: 0개** (최대 `crates/rtt-pipeline/src/runtime.rs::dispatch_action` 147줄, 계획서 4.2 유지 허용 범위).
- 소유 크레이트 전체에서 **`#[allow(clippy::too_many_arguments)]`: 0개** (기존 10개 → 0개).

### 2.2 새 인자 묶음 구조체 (`pub(crate)`)

| 크레이트 / 파일 | 구조체 | 용도 |
|---|---|---|
| `rtt-pipeline/src/engine.rs` | `pub(crate) struct TranslateResultInput` | `on_translate_result` 입력 묶음 |
| `rtt-pipeline/src/engine.rs` | `pub(crate) struct TranslationSuccess` | `apply_translation_success` 입력 묶음 |
| `rtt-pipeline/src/notes.rs` | `pub(crate) struct NotesDispatchCtx<'a>` | `maybe_dispatch_keynotes`, `on_request_summary`, `on_clear_live`, `on_summary_result` 공통 컨텍스트 |
| `rtt-pipeline/src/notes.rs` | `pub(crate) struct BriefDispatchCtx<'a>` | `on_brief_result` 컨텍스트(`sync_llm_availability` 추가 호출 없이 시그니처 보존) |
| `rtt-pipeline/src/notes.rs` | `pub(crate) struct KeynotesResultInput` | `on_keynotes_result` 결과 페이로드 |
| `rtt-pipeline/src/notes.rs` | `pub(crate) struct SummaryResultInput` | `on_summary_result` 결과 페이로드 |
| `rtt-pipeline/src/notes.rs` | `pub(crate) struct BriefResultInput` | `on_brief_result` 결과 페이로드 |
| `rtt-notes/src/exporter.rs` | `pub(crate) struct ExportRunCtx<'a>` | `flush_obsidian`, `obsidian_create_with_collision_retry`, `flush_notion` 실행 컨텍스트 |
| `rtt-notes/src/exporter.rs` | `pub(crate) struct ObsidianTarget<'a>` | Obsidian vault/folder 대상 정보 |
| `rtt-notes/src/review.rs` | `pub(crate) struct BriefProposalInput<'a>` | `propose_obsidian`, `propose_notion`, `write_local_brief`, `persist_new_proposal` 브리프 페이로드 |
| `rtt-notes/src/review.rs` | `pub(crate) struct NotionReviewTarget<'a>` | `propose_notion` 대상 정보 |
| `rtt-notes/src/review.rs` | `pub(crate) struct ObsidianMoveTarget<'a>` | `move_obsidian_proposal_with_retry` 이동 경로 정보 |

---

## 3. `scripts/check.ps1` 실행 결과 및 테스트

### 이름이 바뀐 테스트
- **없음** (기존 테스트 이름·단언·통합 테스트 파일 전부 무변경).

### 추가한 P-3 선고정 단위 테스트 (12건)
- `rtt-pipeline::engine::tests` (4건):
  - `pin_on_sentence_update_llm_unavailable_vs_disabled_existing_translation`
  - `pin_on_sentence_update_reopen_and_revised_close_clear_pending_retry`
  - `pin_on_sentence_update_closed_cancels_partial_only_when_stripped_text_differs`
  - `pin_on_sentence_update_same_closed_in_flight_does_not_cancel_or_requeue`
- `rtt-pipeline::notes::tests` (3건):
  - `pin_on_summary_result_current_cancelled_restores_previous_or_idle_and_missing_key`
  - `pin_on_summary_result_ending_supersedes_brief_and_handles_missing_key_and_cancel`
  - `pin_on_brief_result_current_and_ending_superseded_cancel_and_missing_key`
- `rtt-notes::exporter::tests` (2건):
  - `pin_obsidian_empty_folder_omits_folder_flag_and_append_args_exact`
  - `pin_spawn_error_clears_cli_cache_for_obsidian_and_notion`
- `rtt-notes::review::tests` (3건):
  - `pin_propose_obsidian_invalid_folder_still_writes_local_brief`
  - `pin_propose_notion_duplicate_title_suffix_and_missing_row_id`
  - `pin_merge_obsidian_and_notion_not_found_marks_gone_and_notion_fallback_body`

### 최종 검증 결과 (`91cb81f`, `git merge main` 이후)
- `pwsh -NoProfile -File .\scripts\check.ps1`: **통과** (`ALL CHECKS PASSED`)
  - `cargo fmt --check`: PASS
  - `cargo clippy --workspace --all-targets -- -D warnings`: PASS (0 warnings)
  - `cargo test --workspace`: **617 passed, 0 failed, 17 ignored** (목표 589 이상 달성; 각 단계 커밋마다도 `check.ps1` 통과 확인)
  - `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.7.0`
  - `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 152 files`
  - `node scripts/check-deps.mjs`: `[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)`
- `cargo build --release -p rtt-tui`: **통과** (`Finished release profile [optimized] target(s) in 1m 09s`, exit 0).

### 수용 기준 (`docs/split-plan.md` 9장)

| 기준 | 결과 | 근거 |
|---|---|---|
| 9.1 `scripts\check.ps1` 통과 | **PASS** | 각 커밋 및 `git merge main` 후 최종 `ALL CHECKS PASSED` (617 passed, 0 failed, 17 ignored) |
| 9.2 `reports/*-captures.md`, `crates/*/tests`, `prompts/` 무변경 | **PASS** | `git diff main -- reports/*-captures.md crates/*/tests prompts` 출력 0줄 |
| 9.3 `cargo build --release -p rtt-tui` 통과 | **PASS** | exit 0 (`1m 09s`) |
| 9.4 소유 범위 준수 | **PASS** | `git diff --stat main` 변경 파일: `crates/rtt-pipeline/src/{engine,notes}.rs`, `crates/rtt-notes/src/{exporter,review}.rs`, `reports/W2-split.md` |
| 9.5 제품 함수 150줄 초과 0개, `too_many_arguments` 0개 | **PASS** | 150줄 초과 **0개**(최대 147줄 `dispatch_action`), `too_many_arguments` **0개** |

---

## 4. 계약에서 벗어난 점, 임시 우회, 예외

- **없음.** 공개 `pub` 시그니처 변경 0건, 예외 0건(`too_many_arguments` 0개, 150줄 초과 제품 함수 0개).
- `engine.rs::on_brief_result`는 원래 `sync_llm_availability()`를 호출하지 않으므로(`last_llm_available`·`latched_missing_key` 부작용 시점 보존), `NotesDispatchCtx` 대신 `BriefDispatchCtx`를 분리해 P-2 동작 불변을 지킴.

---

## 5. 열린 질문

- 없음. SPLIT-M1 완료; 병합 및 다음 지시를 대기한다.
