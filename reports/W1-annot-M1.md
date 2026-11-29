# W1 ANNOT-M1 보고서

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- 브랜치: `rtt/w1-annot` (기준 `main`: `469491f`, 구현 커밋: `7655959`)
- 빌드 산출물 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`

## 1. 무엇을 바꿨는가

- `crates/rtt-pipeline/src/notes.rs`
  - 상수 추가: `MEMO_MAX_CHARS` (500), `PIN_MAX_CHARS` (300).
  - **A-1 / A-2 / A-3**: `NotesManager::on_add_memo`, `NotesManager::on_pin_keynote`, `NotesManager::add_user_note_item`, `sanitize_memo_text`, `sanitize_pin_text`.
    - 공백·개행 정리 및 길이 상한(메모 500자, 지정 300자) 적용, 빈 입력 무시.
    - 지금 노트가 없으면 `ActiveNote`를 새로 만들고 `NoteEvent::Started` + `NoteEvent::Keynotes`를 발행하며 `UiUpdate::Notes`를 전송.
    - `Live notes`가 Off여도 노트를 시작하지만, 자동 키 포인트(`maybe_dispatch_keynotes`)와 자동 요약(`on_clear_live`)은 기존 설정 규칙 그대로 돌지 않음.
    - 이전 노트(`resume_candidate`)가 표시 중이면 이전 노트를 재개하지 않고 `resume_candidate`를 비운 뒤 새 `NoteId`로 노트를 시작(동일 초 충돌 시 `+1000ms` 보정).
  - **A-6**: `ActiveNote::build_keynote_batch`에서 다음 자동 키 포인트 요청의 `KeynoteRequest.existing`에 `KeynoteKind::Auto | KeynoteKind::Pinned`만 포함하고 `KeynoteKind::Memo`는 제외(40개 상한 슬롯도 소모하지 않음).
  - **D-4 / D-6**: `NotesManager::on_remove_note_item`, `NotesManager::on_edit_note_item`, `EditNoteItemInput`, `remove_item_from_record`, `edit_item_in_record`.
    - 지금 노트와 `NoteId`가 일치하면 `(at, text)` 첫 일치 항목을 삭제/수정(`KeynoteKind::Auto` 수정은 D-3 규칙에 따라 무시), `NoteEvent::ItemRemoved` / `NoteEvent::ItemEdited` 발행 후 `UiUpdate::Notes` 재전송. 요약(`summary`)과 검토(`review`) 상태는 변경하지 않음(D-6).
    - 이전 노트(또는 종료 진행 중/디스크 노트) `NoteId`이면 해당 `NoteId`로 `NoteEvent::ItemRemoved` / `NoteEvent::ItemEdited`를 발행하고, 메모리 내 `resume_candidate`·`ending`에도 일관성 반영(이후 F8 재개 시에도 변경 유지, 불필요한 `UiUpdate::Notes`로 `PreviousNote`를 덮어쓰지 않음).
  - **H-1**: `load_annotations_in_range(data_dir, from, to)` — `<data_dir>/notes/*.json`을 읽어(`reviews.json`, `.tmp.*`, 손상 JSON 건너뜀) `from <= item.at <= to` 범위의 모든 키 포인트·메모를 `Annotation`으로 수집하고 시각순 정렬.
- `crates/rtt-pipeline/src/engine.rs`
  - `PipelineInput::AnnotationsLoaded { annotations }`, `PipelineAction::LoadAnnotations { data_dir, from, to }` 추가.
  - `UiCommand::{AddMemo, PinKeynote, RemoveNoteItem, EditNoteItem, LoadAnnotations}` 처리 연결 및 `PipelineEngine::on_load_annotations` 구현(`from > to` 또는 `store == None`이면 즉시 빈 `UiUpdate::Annotations` 발행).
- `crates/rtt-pipeline/src/runtime.rs`
  - `dispatch_action`에서 `PipelineAction::LoadAnnotations`를 `spawner.spawn_io`로 오프스레드 실행해 `PipelineInput::AnnotationsLoaded`로 반환.
  - `dispatch_notes_action`에 `PipelineAction::LoadAnnotations` 무시 갈래 추가.
- `crates/rtt-pipeline/src/lib.rs`
  - `load_annotations_in_range`, `MEMO_MAX_CHARS`, `PIN_MAX_CHARS` 재수출.
- `rtt-runtime` 연결 확인
  - `AssembledRuntime::start_gated_with_saved_dir`는 이미 `DataStore`(`data_dir`), `NotesService`(`NoteSink`), `UiCommandSink` 전체 명령을 `PipelineDeps::production`으로 직접 연결하고 있으며, 새 통합 테스트로 `AddMemo`, `PinKeynote`, `EditNoteItem`, `RemoveNoteItem`, `LoadAnnotations` 종단 간 동작을 검증.

## 2. 실행한 테스트 및 검증

- `crates/rtt-pipeline/tests/annot_engine_tests.rs` (신규 8건 전부 통과):
  1. `a1_a2_a3_memo_and_pin_start_note_when_none_and_sanitize_caps`
  2. `a3_memo_and_pin_start_note_when_live_notes_off_without_auto_keynotes_or_summary`
  3. `a3_memo_and_pin_while_previous_note_shown_start_new_note_instead_of_resuming`
  4. `a6_next_auto_keynotes_passes_pinned_as_existing_and_excludes_memos`
  5. `d4_d6_remove_and_edit_current_note_updates_view_emits_events_and_preserves_summary`
  6. `d4_remove_and_edit_previous_note_emits_events_with_previous_id_and_updates_resume_candidate`
  7. `h1_load_annotations_scans_notes_folder_off_thread_filters_bounds_and_skips_bad_files`
  8. `h1_load_annotations_handles_missing_store_or_missing_notes_dir`
- `crates/rtt-runtime/tests/annot_assembly_tests.rs` (신규 1건 통과):
  1. `assembled_runtime_handles_memo_pin_edit_remove_and_load_annotations`
- `pwsh -NoProfile -File scripts/check.ps1`: **ALL CHECKS PASSED**
  - `cargo fmt --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - `cargo test --workspace`
  - `node scripts/sync-version.mjs --check` (`0.11.0`)
  - `node scripts/check-hangul.mjs` (`no Hangul in 164 files`)
  - `node scripts/check-deps.mjs`

## 3. 테스트하지 못한 것 / 다른 작업자·사용자 몫

- `rtt-notes`의 Markdown 출력(`★`, `Memo:`), `ItemRemoved`/`ItemEdited` 디스크 반영, `ExportCursor` 조정, Obsidian/Notion CLI replace·delete·edit (W3 몫).
- timeline 표시·Hover·클릭 고정 팝업 (W2 몫).
- 메모 입력 줄, 지정 키 알림, 노트 칸 항목 고르기·삭제 확인·편집 UI 및 README 갱신 (W4 몫).
- 실제 오디오 장치, Live Captions, LLM API, 실제 Obsidian vault / Notion 호출은 규칙에 따라 실행하지 않음(사용자 직접 확인).

## 4. 남은 위험 및 참고 사항

- 기존 테스트·캡처 수정 없음(M1에서 추가 파일과 W1 소유 경로만 변경).
- `rtt-notes`의 `ItemRemoved`/`ItemEdited` 처리는 현재 C0 빈 갈래 상태이므로, `annot_assembly_tests.rs`에서는 엔진의 `NotesView` 갱신과 `AddMemo`/`PinKeynote`의 디스크 저장(`NoteEvent::Started`/`Keynotes`)까지 검증했으며, 디스크 삭제/수정 반영은 W3 합병 후 전체 통합 검증에서 확인된다.
