# export 결과 처리 helper (exporter)

기준: main `00ab568`. 출처: `docs/atlas-review.md` 12.4, `docs/tidy-plan.md` 6장.

작업자 1명(W1)이 `crates/rtt-notes/src/exporter.rs` 한 파일에서 한다. 동작은 바꾸지 않는다.

같이 검토했던 "좁은 칸 넘침 수정"은 실제 앱에서 생길 수 없어서 뺐다. 근거는 6장에 있다.

---

## 1. 지금 있는 것 (확인한 사실)

`exporter.rs`는 노트를 Obsidian·Notion CLI로 내보낸다. CLI를 한 번 부를 때마다 결과를 처리하는 코드가 거의 같은 모양으로 여러 번 반복된다. 줄 번호는 main `00ab568` 기준이다.

### 1.1 CLI 실행 실패 처리 (7곳)

실행 자체가 실패하면(`CliError`) 모두 같은 일을 한다.

1. `CliError::Spawn`이면 `*ctx.spawn_failed = true`
2. `format_cli_run_error(label, &err)`로 메시지를 만든다. 이 함수는 `log::warn!`도 남긴다.

| 위치 (`spawn_failed = true` 줄) | 함수 | label |
|---|---|---|
| :458 | `flush_obsidian` append | `obsidian notes append` |
| :534 | `obsidian_create_with_collision_retry` | `obsidian notes create` |
| :650 | `flush_notion` append | `notion pages append` |
| :691 | `flush_notion` create | `notion pages create` |
| :866 | `mutate_obsidian_item` | `obsidian notes replace` |
| :914 | `mutate_notion_item` | `notion blocks delete` / `notion blocks edit` |
| :952 | `find_unique_notion_list_block` | `notion blocks list` |

### 1.2 실행 결과를 JSON으로 판정 (6곳)

위 7곳 중 `obsidian_create_with_collision_retry`를 뺀 6곳은 이어서 `parse_json_cli_output(label, &out)`을 부르고, 실패하면 `fail.message`를 쓴다. 생성 재시도 함수는 실패 내용(`ParsedCliFailure`)을 보고 이름 충돌인지 가려야 해서 이 모양이 아니다.

- `flush_obsidian` append :441-464, `flush_notion` append :633-656, `flush_notion` create :671-697은 `match`로 풀어 쓴 모양이다. 성공하면 커서를 옮기고(1.3), 실패하면 기록하고 끝낸다(1.4).
- `mutate_obsidian_item` :864-872, `mutate_notion_item` :912-920, `find_unique_notion_list_block` :950-957은 `map_err`와 `?`로 쓴 모양이다.
- Notion 두 곳은 `let res = ctx.runner.run(..); drop(tmp); match res` 순서다. 임시 파일을 CLI가 끝난 직후, 결과를 보기 전에 지운다.

### 1.3 내보내기 커서 전진 (4곳)

한 조각이 원격에 들어가면 아래 6줄을 그대로 반복한다.

```rust
record.export.exported_blocks = next_blocks;
record.export.exported_items_in_block = next_items;
record.export.exported_summary_chars = next_summary_chars;
record.export.last_error = None;
record.normalize_export_cursor();
on_progress(record);
```

위치: :444-449 (Obsidian append), :469-474 (Obsidian create, 앞 :468에서 `remote_handle` 설정), :636-641 (Notion append), :677-682 (Notion create, 앞 :674-676에서 `remote_handle` 설정).

### 1.4 실패 기록 (10곳)

`record.export.last_error = Some(msg.clone()); return ExportOutcome::Failed(msg);` 두 줄이 :352-354, :391-393, :452-453, :461-462, :477-479, :614-616, :644-645, :653-654, :685-686, :694-695에 있다.

### 1.5 테스트

- `exporter.rs` 안의 테스트는 2개다(:1215 `pin_obsidian_empty_folder_omits_folder_flag_and_append_args_exact`, :1283 `pin_spawn_error_clears_cli_cache_for_obsidian_and_notion`). `ScriptedRunner`(:1143)가 정해진 응답을 차례로 돌려준다.
- `crates/rtt-notes/tests/annot_notes_tests.rs`의 d5 테스트들이 `NotesService`를 거쳐 원격 수정 경로의 성공·실패 알림 문구를 확인한다.
- 실패 분기 하나하나(실행 실패 종류별, JSON 실패, 여러 조각 중간 실패, 임시 파일 삭제)를 직접 고정한 테스트는 없다.

## 2. 바뀌는 것

`exporter.rs`에 private helper 넷을 두고, 1장의 반복을 이것으로 바꾼다. 이름은 바꿔도 되지만 역할은 이대로다.

- **E-1** `fn cli_run_failure(label: &str, err: &CliError, spawn_failed: &mut bool) -> String`
  - `Spawn`이면 `*spawn_failed = true`, 그다음 `format_cli_run_error(label, err)`를 돌려준다.
  - 1.1의 7곳 전부가 쓴다.
- **E-2** `fn cli_json_result(label: &str, res: Result<CliOutput, CliError>, spawn_failed: &mut bool) -> Result<Value, String>`
  - `Ok(out)`이면 `parse_json_cli_output(label, &out).map_err(|fail| fail.message)`, `Err(err)`이면 `Err(cli_run_failure(..))`.
  - 1.2의 6곳이 쓴다. 실행 결과를 인자로 받으므로 Notion 두 곳은 `run` → `drop(tmp)` → `cli_json_result` 순서를 그대로 지킨다.
- **E-3** `fn commit_export_chunk<F: FnMut(&NoteRecord)>(record: &mut NoteRecord, next: (usize, usize, usize), on_progress: &mut F)`
  - 1.3의 6줄을 같은 순서로 한다. 4곳이 쓴다. `remote_handle` 설정은 지금처럼 부르는 쪽에서 먼저 한다.
- **E-4** `fn fail_export(record: &mut NoteRecord, msg: String) -> ExportOutcome`
  - `last_error = Some(msg.clone())` 뒤 `ExportOutcome::Failed(msg)`. 1.4의 10곳이 `return fail_export(record, msg)`로 쓴다.

## 3. 계약

- **C-1 결과가 같다.** 어떤 입력에서도 아래가 지금과 같다.
  - `flush_obsidian`, `flush_notion`, `flush_pending_export_with_cache`가 돌려주는 `ExportOutcome`
  - 함수가 끝났을 때의 `record.export` 전체(`remote_handle`, 커서 세 값, `failure_notified`, `last_error`)
  - `spawn_failed` 값, `on_progress`가 불리는 횟수와 그때의 `record` 상태
  - runner에 넘기는 인자 목록과 호출 순서
  - `mutate_obsidian_item`, `mutate_notion_item`, `find_unique_notion_list_block`, `sync_remote_item_mutation`이 돌려주는 `Result`
- **C-2 로그가 같다.** `parse_json_cli_output`과 `format_cli_run_error`에 넘기는 label 문자열과, 두 함수를 부르는 순서가 지금과 같다. label 문자열 리터럴의 종류와 개수가 바뀌면 안 된다.
- **C-3 임시 파일 순서.** Notion의 임시 파일은 CLI가 도는 동안 있고, 결과를 판정하기 전에 지운다(`drop(tmp)`가 `run` 바로 뒤).
- **C-4 공개 API가 그대로다.** `pub`·`pub(crate)` 항목의 이름과 시그니처를 바꾸지 않는다. 새 helper는 private `fn`이다.
- **C-5 고정 테스트를 먼저 깐다.** M1에서 만든 테스트 파일은 M2에서 한 글자도 바꾸지 않는다. 기존 테스트 2개와 `crates/rtt-notes/tests/`도 바꾸지 않는다.
- **C-6 금지**
  - `exporter.rs`와 4장의 새 테스트 파일, `reports/W1-exporter.md` 밖의 파일 수정
  - `Cargo.toml` 변경, 의존성 추가, `#[allow(..)]` 추가
  - 오류 문구, label, CLI 인자 변경
  - 실제 Obsidian·Notion CLI 실행, 실제 vault·Notion 쓰기, `bitefoundry-obsidian init`
  - push, merge, `npm publish`, `npm login`

## 4. 단계 (W1)

### M1 — 지금 동작을 고정한다

- 새 파일 `crates/rtt-notes/src/exporter/pin_tests.rs`를 만들고, `exporter.rs` 끝에 `#[cfg(test)] mod pin_tests;` 한 줄을 더한다. 제품 코드는 그 밖에 바꾸지 않는다.
- 이 파일은 `exporter`의 자식 모듈이라 private 항목을 `use super::*;`로 부를 수 있다. 기존 `tests` 모듈의 `ScriptedRunner`는 private이므로 이 파일 안에 같은 역할의 runner를 따로 둔다.
- 사례마다 아래를 모두 리터럴 기대값과 비교한다. 기대값은 지금 코드를 돌려 나온 값을 그대로 적고, 검사할 코드로 기대값을 계산하지 않는다.
  - 돌려준 값(`ExportOutcome` 또는 `Result`)
  - `record.export` 전체
  - `spawn_failed`
  - `on_progress` 횟수
  - runner가 받은 인자 목록 전체
- 사례 (최소):

| 번호 | 대상 | 상황 |
|---|---|---|
| P-O1 | `flush_obsidian` | 생성 성공, 응답에 `rel_path` 있음 |
| P-O2 | `flush_obsidian` | 생성 성공, `rel_path` 없음 (대체 경로) |
| P-O3 | `flush_obsidian` | 이름 충돌 뒤 두 번째 제목으로 성공 |
| P-O4 | `flush_obsidian` | 생성 실패, 충돌 아님 (`"ok":false`) |
| P-O5 | `flush_obsidian` | 생성 중 `Spawn` 오류 |
| P-O6 | `flush_obsidian` | 생성 중 `Timeout` 오류 (`spawn_failed`는 false로 남음) |
| P-O7 | `flush_obsidian` | append 성공 |
| P-O8 | `flush_obsidian` | append JSON 실패 (종료 코드 1, `"ok":false` 각각) |
| P-O9 | `flush_obsidian` | append 중 `Spawn` 오류 |
| P-O10 | `flush_obsidian` | append 중 `Wait` 오류 |
| P-O11 | `flush_obsidian` | 여러 조각 중 첫 조각 성공, 둘째 실패 (첫 조각의 커서가 남음) |
| P-O12 | `flush_obsidian` | deadline이 이미 지남 (runner 호출 없음) |
| P-N1 | `flush_notion` | 생성 성공, 응답에 `id` |
| P-N2 | `flush_notion` | 생성 성공, 응답에 `page.id` |
| P-N3 | `flush_notion` | 생성 성공, id 없음 (제목을 handle로) |
| P-N4 | `flush_notion` | 생성 JSON 실패 |
| P-N5 | `flush_notion` | 생성 중 `Spawn` 오류 |
| P-N6 | `flush_notion` | 생성 중 `Timeout` 오류 |
| P-N7 | `flush_notion` | append 성공 |
| P-N8 | `flush_notion` | append JSON 실패 |
| P-N9 | `flush_notion` | append 중 `Spawn` 오류 |
| P-N10 | `flush_notion` | deadline이 이미 지남 |
| P-N11 | `flush_notion` | `--file` 임시 파일이 runner 안에서는 있고, 성공·실패 모두 함수가 끝난 뒤에는 없음 |
| P-R1 | `mutate_obsidian_item` | replace 성공 (Remove, Edit 각각) |
| P-R2 | `mutate_obsidian_item` | replace JSON 실패 |
| P-R3 | `mutate_obsidian_item` | replace 중 `Spawn` 오류 |
| P-R4 | `mutate_notion_item` | list 한 건 일치 뒤 edit 성공, delete 성공 |
| P-R5 | `find_unique_notion_list_block` | list 중 `Spawn` 오류 |
| P-R6 | `mutate_notion_item` | edit JSON 실패 |
| P-R7 | `mutate_notion_item` | delete 중 `Timeout` 오류 |

- 사례를 만들 수 없는 분기가 있으면(예: `TempMarkdownFile::create` 실패) 억지로 만들지 말고 보고서에 "고정 못 함"으로 적는다.
- 커밋 메시지: `w1: pin exporter results with tests`. 진행 보고에 커밋 해시와 사례 수를 적는다.

### M2 — helper로 바꾼다

- 2장의 E-1~E-4를 두고 1장의 자리를 바꾼다.
- `pin_tests.rs`는 바꾸지 않는다. 기존 `tests` 모듈도 바꾸지 않는다.
- 다 바꾸고 나면 `exporter.rs`의 제품 코드에서 `*ctx.spawn_failed = true`와 `*spawn_failed = true`는 E-1 안 한 곳에만 있어야 한다. `record.export.exported_items_in_block = `는 E-3 안 한 곳에만 있어야 한다. 다른 곳에 남겨야 하면 이유를 보고서에 적는다.
- 커밋 메시지: `w1: share exporter result handling helpers`.

### 완료 조건

- `scripts\check.ps1` 통과 (fmt, clippy `-D warnings`, test, sync-version, check-hangul, check-deps)
- 테스트 이름 목록(`cargo test --workspace -q -- --list`): main의 이름이 하나도 빠지지 않고, 늘어난 것은 `exporter::pin_tests::` 아래 이름뿐
- `git diff --stat main -- crates/rtt-notes/tests`가 비어 있음
- 보고서 `reports/W1-exporter.md` 커밋 뒤 완료 보고

## 5. 오케스트레이터 검증

- **V-1** M1 diff에서 제품 코드 변경이 `mod pin_tests;` 선언뿐인지 본다. M1 커밋에서 pin 테스트를 직접 돌린다.
- **V-2** M1→M2에서 `pin_tests.rs`와 기존 `tests` 모듈이 0줄 바뀌었는지 본다.
- **V-3** label 문자열 리터럴(`"obsidian notes append"` 등)의 종류와 개수가 main과 M2에서 같은지 센다(C-2). Notion 두 곳에서 `drop(tmp)`가 `run` 바로 뒤에 있는지 읽는다(C-3).
- **V-4** 뮤테이션: 별도 검증 checkout과 별도 `target`에서 아래를 하나씩 넣고, 매번 pin 테스트가 하나 이상 실패하는지 본다.
  - E-1에서 `spawn_failed`를 켜지 않음
  - E-3에서 `on_progress`를 부르지 않음
  - E-4에서 `last_error`를 기록하지 않음
  - E-2에서 JSON 실패 메시지 대신 빈 문자열을 돌려줌
- **V-5** 작업 worktree에서 `check.ps1`과 테스트 이름 목록을 직접 확인한다. merge 뒤 main에서 `check.ps1`, 릴리스 빌드, `check-imports`(DLL 15개), `npm-smoke`(5/5)를 돌린다.

## 6. 범위 밖

### 6.1 좁은 칸 넘침 — 하지 않음

작업자들이 찾은 기존 동작이다. 들여 쓸 공간이 모자라면 첫 줄이 칸 폭보다 넓어진다. 생기는 폭은 Markdown 글머리표 6 이하, 키 포인트 Auto 11 이하, Pinned 12 이하, Memo 15 이하다. 실제 앱에서는 그 폭까지 좁아지지 않는다.

- **Notes 칸**
  - 폭 40칸 미만 화면(frameless)에서는 Notes 칸을 그리지 않는다(`chrome/mod.rs:393` `set_notes_pane_rendered(false)`).
  - 넓은 배치에서 Notes 칸은 `MIN_NOTES_WIDTH` = 24 이상이다(`layout.rs:38`, `:672-679`).
  - 나뉜 칸은 각각 `MIN_NOTES_SUB_WIDTH` = 24 이상이다(`layout.rs:59`, `:352-361`).
  - 글 폭은 칸 폭에서 2를 뺀 값이다(한 칸: `chrome/mod.rs:240` `pane_text_rect`, 나뉜 칸: `notes.rs:76` `subpane_text_rect`). 그래서 Notes 칸의 글 폭은 22 이상이다.
- **구간 요약 팝업**
  - 화면 폭이 40 이상이면 팝업 폭이 36 이상이다(`range_summary.rs:298`).
  - 40 미만이면 화면 전체를 쓴다. 글머리표 넘침이 생기려면 터미널 폭이 10칸 안팎 이하여야 한다.

### 6.2 다음 후보

- 대상 고르기 중복: `flush_pending_export_with_cache`(:336-411)와 `sync_remote_item_mutation`(:784-831)는 Obsidian·Notion 갈래마다 `resolve_cli` → ctx 만들기 → `spawn_failed`이면 cache 비우기를 반복한다(4벌). ctx 타입이 둘(`ExportRunCtx`, `RemoteExecCtx`)이고 호출 함수가 갈래마다 달라서 closure를 받는 generic helper가 필요하다. 이번 diff를 작게 두려고 뺐다.
