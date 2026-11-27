# W2 Notes 보고서 (`rtt/w2-notes`)

## M1 — `rtt-notes` 로컬 저장·Obsidian/Notion 내보내기·목록 조회 (N-X1~N-X10, N-C6·N-C12·N-C13, NT-5~NT-7, NI-2)

### 1. 완료 항목 / 미완료 항목

- **완료**:
  - 4.5 `NotesService` 실제 구현(`start`, `start_with_runner`, `shutdown`, `wait_idle`, `impl NoteSink`, `impl DestinationLister`)
  - 5.3 N-X1~N-X10 전부 구현:
    - N-X1: 단일 배경 작업 스레드(`rtt-notes`) 순차 처리, `NoteSink::send` 비차단 큐 적재
    - N-X2: `<data_dir>\notes\<id>.json` 및 `<id>.md` 원자적 저장(같은 폴더 임시 파일 `sync_all` + `rename`), 연속 키노트 블록 병합, 키노트·요약이 없는 노트는 파일·내보내기 미생성(3.1)
    - N-X3 / N-C13: 로컬 `# {title}` + `## Key points` / `- HH:MM {text}`(지역 시각) / `## Summary · HH:MM`(펜스 코드 블록 밖 `##`→`###` 등 제목 단계 낮춤) / 블록 사이 빈 줄 하나, 원격 전송 청크 합본과 로컬 본문 1:1 일치
    - N-X4 / N-C6: 노트 시작 시점의 `NotesExport` 고정(3.4), 블록·항목·요약 오프셋 커서 기반 증분 내보내기, 실패 시 다음 이벤트 및 다음 앱 시작 시(최근 7일 이내 수정된 노트) 재시도, 노트당 첫 실패에 N-C6(`Could not export notes to {target}: {err}`, 120자 제한) 1회 알림, 현재 노트의 `UiUpdate::NotesExport` 전송
    - N-X5: PATH 폴더마다 `<dir>\node_modules\@bitefoundry\<pkg>\bin\<exe>` 우선, 다음 `<dir>\<exe>` 탐색, `--version` 5초 확인(`bitefoundry-obsidian ` / `notion ` 접두사), `.cmd`/`.bat`/`.ps1`/`cmd.exe` 금지
    - N-X6: `CREATE_NO_WINDOW`, null stdin, piped stdout/stderr, 30s/5s 타임아웃 강제 종료, 종료 코드 0 및 `"ok": false` 부재 판정, 로그에는 명령 이름·종료 코드·`error.code`만 기록(노트 본문·인자 금지)
    - N-X7: Obsidian `notes create`/`notes append`, 파일 이름용 제목(`:` 제거), `rel_path` 추출 및 `<folder>/<title>.md` 폴백, 이름 충돌 시 ` (2)`..` (20)` 재시도, 8,000자 줄 경계 분할
    - N-X8: Notion `pages create`/`pages append`, OS 임시 폴더 `.md` 파일 RAII 생성·자동 삭제, 핸들 `id` → `page.id` → 제목 폴백(종료 코드 0이면 중복 생성 방지)
    - N-X9 / N-C12: `DestinationLister::list` — Obsidian `vaults list --json`(`exists == true`, `folder: "RTT"`) 및 Notion `pages list --json --limit 100`(`archived == false`) 응답 순서 유지, 문제 문구 N-C12 적용
    - N-X10: `CliRunner` trait 주입으로 모든 기본 테스트를 가짜 실행기 기반으로 작성
  - 8장 NT-5, NT-6, NT-7 테스트 13개 작성 및 통과, `#[ignore]` NI-2 테스트 작성(실행하지 않음)
- **미완료**:
  - M2 항목(README Notes 단락, 버전 0.5.0): 오케스트레이터 알림 대기.
  - **미검증**: 실제 `bitefoundry-obsidian` / `notion` 쓰기·목록 호출 및 `#[ignore]` NI-2(지시서상 실행 금지, 오케스트레이터 검증 대상). 실제 CLI는 `--version`과 각 서브커맨드 `--help`만 확인함(`bitefoundry-obsidian 0.4.8`, `notion 0.4.8`).

### 2. 바꾼 파일

- `crates/rtt-notes/src/lib.rs` (수정: `NotesService` 작업 스레드·큐·종료 플러시·시작 재시도 구현 및 재수출)
- `crates/rtt-notes/src/cli.rs` (신규: `CliRunner`, `SystemCliRunner`, `find_cli`, JSON 응답/오류 파싱 및 120자 정제)
- `crates/rtt-notes/src/format.rs` (신규: `NoteRecord`/`NoteBlock`/`NoteExportRecord`, N-X3/N-C13 렌더링, 제목 단계 낮춤, 8,000자 분할, 증분 커서 청크 생성)
- `crates/rtt-notes/src/storage.rs` (신규: 임시 파일 + `sync_all` + `rename` 원자적 저장, 최근 7일 `.json` 스캔)
- `crates/rtt-notes/src/exporter.rs` (신규: Obsidian/Notion 내보내기, 충돌 재시도, Notion 임시 파일 RAII, `list_destinations`, N-C6/N-C12 문구)
- `crates/rtt-notes/tests/notes_tests.rs` (신규: NT-5~NT-7 13개 테스트 및 `#[ignore]` NI-2)
- `reports/W2-notes.md` (신규: 이 보고서)

### 3. 새 `pub` 항목 (`crates/rtt-notes`)

- 모듈: `pub mod cli`, `pub mod exporter`, `pub mod format`, `pub mod storage`
- 서비스(`lib.rs`): `NotesService::start_with_runner`, `NotesService::wait_idle` (기존 4.5 계약 `NotesService::start`, `shutdown`, `NoteSink`, `DestinationLister`, `UtcOffset` 그대로 유지)
- CLI(`cli.rs`): `CLI_TIMEOUT`, `VERSION_TIMEOUT`, `MAX_ERROR_CHARS`, `CliKind`, `CliOutput`, `CliError`, `CliRunner`, `SystemCliRunner`, `ParsedCliFailure`, `find_cli`, `is_disallowed_wrapper`, `parse_json_cli_output`, `sanitize_error_message`
- 형식(`format.rs`): `KEY_POINTS_HEADING`, `SUMMARY_HEADING_PREFIX`, `OBSIDIAN_MAX_CHUNK_CHARS`, `NoteBlock`, `NoteExportRecord`, `NoteRecord`, `filename_safe_title`, `format_local_hhmm`, `format_keynote_line`, `demote_summary_headings`, `render_summary_block`, `render_body`, `render_local_markdown`, `split_chunks`, `next_export_chunk`
- 저장(`storage.rs`): `STARTUP_RETRY_MAX_AGE`, `NotesStorageError`, `notes_dir`, `safe_note_stem`, `note_json_path`, `note_md_path`, `save_note`, `save_note_json`, `load_note_from_path`, `scan_recent_note_json_files`
- 내보내기(`exporter.rs`): `PROBLEM_OBSIDIAN_NOT_FOUND`, `PROBLEM_NOTION_NOT_FOUND`, `DEFAULT_OBSIDIAN_FOLDER`, `format_export_notice`, `format_obsidian_list_problem`, `format_notion_list_problem`, `list_destinations`

### 4. 프로세스 실행 방식(창 없음·시간 초과 처리)

- `SystemCliRunner::run`(`crates/rtt-notes/src/cli.rs`):
  - Windows에서 `std::os::windows::process::CommandExt::creation_flags(0x0800_0000)`(`CREATE_NO_WINDOW`) 지정으로 콘솔 창 미생성.
  - `stdin(Stdio::null())`, `stdout(Stdio::piped())`, `stderr(Stdio::piped())`.
  - 파이프 버퍼 데드락 방지를 위해 `stdout`/`stderr`를 별도 스레드에서 최대 4 MiB까지 병행 읽기.
  - 본 스레드는 `child.try_wait()`를 짧은 백오프(2 ms → 최대 15 ms)로 확인하며 `timeout`(일반 호출 `30 s`, `--version` 확인 `5 s`, 종료 플러시 시 남은 `wait`와 `30 s` 중 작은 값)을 초과하면 `child.kill()` + `child.wait()` 후 `CliError::Timeout` 반환.
  - `.cmd`/`.bat`/`.ps1`/`cmd.exe`는 `is_disallowed_wrapper`로 차단하고, Windows에서 Obsidian 탐색 시 데스크톱 앱(`obsidian.exe`)을 실행하지 않도록 `bitefoundry-obsidian.exe`만 탐색.

### 5. 다시 보내기 규칙

- 노트 시작(`NoteEvent::Started`) 시점의 `SharedNotesSettings::snapshot().export`를 `send()` 호출 순간에 스냅샷하여 `NoteRecord.export.target`에 고정한다(노트 도중 설정 변경은 다음 노트부터 적용).
- `NoteExportRecord`에 `(remote_handle, exported_blocks, exported_items_in_block, exported_summary_chars, failure_notified, last_error)`를 저장하고, 매 원격 CLI 호출이 성공할 때마다 즉시 `<id>.json`을 원자적으로 갱신해 중복 전송을 방지한다.
- 실패 시 커서를 유지한 채 `last_error`를 기록하고, 노트당 첫 실패에만 `UiUpdate::Notice`(N-C6)를 1회 발행하며 현재 노트에는 `UiUpdate::NotesExport(ExportState::Pending { .. })`를 보낸다.
- 이후 같은 노트의 다음 이벤트(`Keynotes`, `Summary`, `Ended`)가 오면 남은 미전송 구간부터 이어서 다시 보내고, 성공 시 `ExportState::Saved`로 전환한다.
- 앱이 다시 시작되면 `NotesService` 작업 스레드가 `<data_dir>\notes\*.json` 중 수정 시각이 7일(`STARTUP_RETRY_MAX_AGE`) 이내이고 미전송 구간이 남은 노트를 파일명 오름차순으로 한 번씩 다시 보낸다(과거 노트 재시도는 현재 화면 `UiUpdate::NotesExport`를 덮어쓰지 않음).
- `shutdown(wait)` 호출 시 큐에 남은 모든 로컬 `.json`/`.md` 쓰기를 먼저 끝낸 뒤, 남은 `wait` 한도 안에서 미전송 내보내기를 플러시한다.

### 6. 테스트 결과 및 검증

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w2\target`
- `cargo test -p rtt-notes`: **13 passed, 0 failed, 1 ignored** (`ni2_real_obsidian_temp_vault_create_append_and_registry_invariant`)
  - NT-5 (3개): `nt5_local_markdown_json_and_remote_body_parity`, `nt5_empty_note_with_no_keynotes_or_summary_writes_no_files`, `nt5_summary_first_and_repeated_summaries_match_local_body`
  - NT-6 (6개): `nt6_obsidian_collision_fallback_handle_and_8000_char_split`, `nt6_notion_args_handle_fallbacks_and_temp_file_cleanup`, `nt6_retry_preserves_cursor_no_duplicates_single_nc6_and_mid_note_target_pinning`, `nt6_startup_retry_replays_recent_pending_and_skips_notes_older_than_7_days`, `nt6_json_ok_false_and_fallback_exit_code_never_leak_stderr`, `nt6_shutdown_flushes_all_local_writes_before_export_deadline`
  - NT-7 (4개): `nt7_cli_discovery_npm_layout_order_and_version_rejection`, `nt7_destination_lister_filters_and_formats_nc12_problems`, `nt7_split_chunks_and_render_helpers`, `nt7_system_cli_runner_success_and_timeout_without_window` (`where.exe` 성공 1건 + `waitfor.exe` 타임아웃 1건, 창·네트워크 없음)
  - NI-2 (1개, `#[ignore]`, 미검증): `ni2_real_obsidian_temp_vault_create_append_and_registry_invariant`
- `pwsh -File scripts/check.ps1`: **ALL CHECKS PASSED**
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과(경고 0)
  - `cargo test --workspace`: **481 passed, 0 failed, 14 ignored** (M0 469에서 뼈대 단위 테스트 1건 제거 + 통합 테스트 13건 추가, `#[ignore]` NI-2 1건 추가)
  - `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.4.1`
  - `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 112 files`
- `git diff main -- crates/rtt-llm/prompts/translate_system.txt crates/rtt-llm/prompts/reply_system.txt`: 비어 있음.

### 7. 계획과 다르게 한 것

- **CLI 옵션 위치와 `--` 구분자**: 계획서 N-X7/N-X8 표기는 `notes append "<rel_path>" "<글>" --vault "<vault>" --json` 순으로 적혀 있으나, 실제 `bitefoundry-obsidian`·`notion` CLI는 `clap` 기반이므로 `- HH:MM ...`이나 `---`처럼 하이픈으로 시작하는 키노트/요약 청크가 옵션 플래그로 오인되지 않도록 옵션을 앞에 두고 `--` 뒤에 위치 인자(`-- <rel_path> <글>`, `-- <handle>`, `-- <title>`)를 전달하도록 했다(실제 `--help`의 `[OPTIONS] <ARGS>` 문법과 일치).
- **`NotesService::send` 시점의 대상 스냅샷**: 비동기 작업 스레드가 `Started`를 꺼내기 전에 설정이 바뀌는 경합을 막기 위해 `NoteEvent::Started`를 큐에 넣는 즉시 `SharedNotesSettings::snapshot().export`를 캡처했다(3.4 "노트가 시작될 때의 대상" 요구와 일치).
- **M0 뼈대 단위 테스트 대체**: 기존 `crates/rtt-notes/src/lib.rs`의 M0 뼈대 테스트(`PathBuf::from(".")` 사용)를 제거하고, 임시 디렉터리 기반 통합 테스트 13건(`crates/rtt-notes/tests/notes_tests.rs`)으로 확장 대체했다.

### 8. 열린 질문

- 없음. M2 지시 대기 중.

---

## M2 — `main` 병합·NI-2 기대값 수정·README Notes 단락·버전 0.5.0

### 1. 완료 항목 / 미완료 항목

- **완료**:
  - `git merge main` (`195a2aa`, W1·W2·W3 M1 병합본) fast-forward 병합 완료.
  - **NI-2 테스트 기대값 수정** (`crates/rtt-notes/tests/notes_tests.rs`만 수정, `crates/rtt-notes/src/exporter.rs` 미수정):
    - 실제 `bitefoundry-obsidian 0.4.8`의 `notes create`가 선두 YAML frontmatter(`---\n...\n---\n\n`)와 `# <파일용 제목>\n\n`을 `--content` 앞에 추가하는 동작에 맞춰 `extract_obsidian_heading_and_body` 헬퍼로 교체.
    - 선두 YAML frontmatter(있으면) 제거 → 정확히 한 줄의 `# <filename_safe_title>` + 이어지는 빈 줄 1개 확인 → 제목이 `filename_safe_title(title)`과 일치하는지 단언 → 남은 본문이 로컬 `.md` 본문(`strip_local_title(&local_md)`)과 정확히 일치하는지 단언.
    - `vaults list --json` 전후 비교(레지스트리 불변 검사)는 본문 단언보다 먼저 실행되도록 유지.
    - `extract_obsidian_heading_and_body` 단위 테스트(`nt7_extract_obsidian_heading_and_body_handles_frontmatter_and_single_heading`) 1건 추가(프로브 출력, tags+CRLF, frontmatter 없음, 빈 줄 누락 거부, 중복 제목/여분 빈 줄 거부).
  - **README Notes 단락** (`README.md`, 영어 전용·한글 없음·개인 정보 없음):
    - `## Notes` 절 추가: 라이브 키노트·`F8` 요약·`Ctrl+L` 자동 요약 및 `Settings -> Notes` 동작, 로컬 저장 위치(`%LOCALAPPDATA%\RTT\notes\`, 자동 삭제 없음), Obsidian/Notion 연결용 전역 설치(`npm i -g @bitefoundry/obsidian`, `npm i -g @bitefoundry/notion`) 및 `notion login`, Notion 선택 시 생성 노트가 Notion 서버에 저장된다는 안내, `config.json` 키 6개(`notes_enabled`, `notes_model`, `notes_extra`, `notes_interval_s`, `notes_auto_summary`, `notes_export`) 표.
    - 상단 한 줄 소개, `## Key bindings`(`Tab`에 `Notes` 탭, `F8` 요약), `## Data locations`(`notes\`)도 Notes 기능에 맞게 갱신.
  - **버전 0.5.0**: 루트 `Cargo.toml` `[workspace.package].version = "0.5.0"` 변경 후 `node scripts/sync-version.mjs` 실행으로 `package.json`을 `0.5.0`으로 동기화(`Cargo.lock`의 워크스페이스 13개 크레이트 버전도 `0.4.1 -> 0.5.0` 갱신, 새 외부 의존성 없음). `npm publish`/`login`/`access` 미실행.
- **미완료 / 미검증**:
  - **미검증**: `#[ignore]` 테스트 NI-2(`ni2_real_obsidian_temp_vault_create_append_and_registry_invariant`) 및 NI-1은 지시서에 따라 직접 실행하지 않음(오케스트레이터 실행 대상).

### 2. 바꾼 파일

- `crates/rtt-notes/tests/notes_tests.rs` (수정: NI-2 기대값을 `extract_obsidian_heading_and_body` 기반으로 변경, `filename_safe_title` 제목 단언 추가, 파서 단위 테스트 1건 추가)
- `README.md` (수정: `## Notes` 절과 `config.json` 키 표 추가, `Tab`/`F8` 및 `notes\` 데이터 위치 반영)
- `Cargo.toml` (수정: `[workspace.package].version` `0.4.1` → `0.5.0`)
- `package.json` (수정: `node scripts/sync-version.mjs`로 `0.4.1` → `0.5.0` 동기화)
- `Cargo.lock` (수정: 워크스페이스 13개 크레이트 버전 `0.4.1` → `0.5.0` 갱신, 외부 의존성 변경 없음)
- `reports/W2-notes.md` (수정: M2 절 추가)

### 3. 새 `pub` 항목

- 없음 (`exporter.rs` 및 모든 `src/` 파일 미수정).

### 4. 테스트 결과 및 검증

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w2\target`
- `pwsh -NoProfile -File scripts/check.ps1`: **ALL CHECKS PASSED** (종료 코드 0)
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과(경고 0)
  - `cargo test --workspace`: **503 passed, 0 failed, 15 ignored** (`main` `195a2aa`의 502에서 새 단위 테스트 1건 추가; `rtt-notes` 14 passed, 0 failed, 1 ignored)
  - `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.5.0`
  - `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 113 files`
- `git diff main -- crates/rtt-llm/prompts/translate_system.txt crates/rtt-llm/prompts/reply_system.txt`: 비어 있음.
- `git diff main -- crates/rtt-notes/src/exporter.rs`: 비어 있음.

### 5. 계획과 다르게 한 것

- 없음.

### 6. 열린 질문

- 없음. 오케스트레이터의 NI-2 검증 및 최종 병합 대기 중.
