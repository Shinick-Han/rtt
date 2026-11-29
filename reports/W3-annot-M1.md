# W3 annot M1 Report — 노트 저장·내보내기 (A-4, D-4, D-5)

- Branch: `rtt/w3-annot` (branched from `main` `469491f`)
- Code commit: `f4b310b`
- Owned scope: `crates/rtt-notes/` only (`format.rs`, `exporter.rs`, `lib.rs`, `tests/annot_notes_tests.rs`)
- Existing tests/captures modified: **none**

## 1. CLI `--help` 인자 형식 확인 결과 (실행은 `--help`만)

- **Obsidian** (`bitefoundry-obsidian.exe notes replace --help`):
  - `notes replace [OPTIONS] --find <FIND> --replace <REPLACE> <NOTE>`
  - 옵션: `--vault <VAULT>`, `--find <FIND>`, `--replace <REPLACE>`, `--json`
  - 정확히 한 번 일치할 때만 치환하며, `--replace ""`로 삭제.
  - 호출 형식: `["notes", "replace", "--vault", vault, "--json", "--find", old_line, "--replace", "" | new_line, "--", rel_path]`
- **Notion** (`notion.exe blocks list/edit/delete --help`):
  - `blocks list [OPTIONS] <BLOCK_ID>` (`--limit <LIMIT>` 최대 100, `--cursor <CURSOR>`, `--json`)
  - `blocks edit [OPTIONS] --text <TEXT> <BLOCK_ID>` (`--text <TEXT>`, `--json`)
  - `blocks delete [OPTIONS] <BLOCK_ID>` (`--json`)
  - 호출 형식:
    - 목록 조회(페이지네이션 최대 50회): `["blocks", "list", "--json", "--limit", "100", ("--cursor", cursor)?, "--", page_id]`
    - 삭제: `["blocks", "delete", "--json", "--", block_id]`
    - 수정: `["blocks", "edit", "--json", "--text", new_content, "--", block_id]`

## 2. 변경된 파일과 함수

### `crates/rtt-notes/src/format.rs`
- `format_keynote_content`, `format_keynote_line` (A-4):
  - `KeynoteKind::Auto` → `HH:MM {text}` / `- HH:MM {text}`
  - `KeynoteKind::Pinned` → `HH:MM ★ {text}` / `- HH:MM ★ {text}`
  - `KeynoteKind::Memo` → `HH:MM Memo: {text}` / `- HH:MM Memo: {text}`
- `RemovedNoteItem`, `EditedNoteItem`, `NoteRecord::remove_item`, `NoteRecord::edit_item` (D-4):
  - `blocks`의 `NoteBlock::Keynotes { items }`에서 `item.at == at && item.text == text`인 첫 항목을 찾아 삭제 또는 수정(`kind` 유지, `Summary` 블록 무변경 D-6).
  - 삭제 전 `is_item_exported(block_idx, item_idx)`로 이미 내보낸 항목인지 판정.
  - 내보내기 커서 조정:
    - 같은 `Keynotes` 블록의 내보낸 범위 안(`item_idx < exported_items_in_block`)을 지우면 `exported_items_in_block`을 1 줄임.
    - 블록의 마지막 항목을 지워 빈 `Keynotes` 블록이 되면 블록을 제거하고, `block_idx < exported_blocks`면 `exported_blocks`를 1 줄이며 `block_idx == exported_blocks`면 `exported_items_in_block`/`exported_summary_chars`를 0으로 정리.
    - 이어 `normalize_export_cursor()`로 정규화.

### `crates/rtt-notes/src/exporter.rs`
- `ItemMutationAction`, `format_item_mutation_notice` (D-5):
  - `Removed locally. Obsidian copy unchanged: <reason>`
  - `Edited locally. Obsidian copy unchanged: <reason>`
  - `Removed locally. Notion copy unchanged: <reason>`
  - `Edited locally. Notion copy unchanged: <reason>`
- `sync_remote_item_mutation`, `mutate_obsidian_item`, `mutate_notion_item`, `find_unique_notion_list_block`, `collect_matching_notion_blocks`, `extract_notion_block_text`:
  - `NotesExport::Off`이거나 `remote_handle`이 없으면 원격 CLI를 호출하지 않음.
  - Obsidian: `notes replace` 호출 후 `parse_json_cli_output`으로 검증.
  - Notion: `blocks list` 페이지네이션으로 목록 블록(`bulleted_list_item` / `numbered_list_item` / `list_item`, archived/in_trash 제외) 중 `old_content` 또는 `old_line`과 일치하는 항목을 수집해 **정확히 1건**일 때만 `blocks delete` / `blocks edit` 실행(0건이면 `matching item not found`, 2건 이상이면 `multiple matching items found`).

### `crates/rtt-notes/src/lib.rs`
- `WorkerContext::handle_item`에 `NoteEvent::ItemRemoved` / `NoteEvent::ItemEdited` 연결 (`handle_item_removed`, `handle_item_edited`, `apply_remote_mutation`).
- `ensure_note_loaded(&id)`로 현재 노트뿐 아니라 디스크의 이전 노트 파일도 불러와 수정·삭제 후 `save_note`로 `.json`/`.md` 원자적 저장.
- 아직 내보내지 않은 항목(`!was_exported`)은 로컬만 바꾸고 원격 CLI를 호출하지 않음.
- 이미 내보낸 항목의 원격 반영 실패 시 로컬 변경을 유지하고 D-5 형식 `UiUpdate::Notice` 전송.
- 종료(`shutdown`) 중 수신된 원격 변경은 로컬 저장을 먼저 마친 뒤 `flush_pending_exports_on_shutdown`에서 데드라인 내에 처리.

## 3. 새 테스트 (`crates/rtt-notes/tests/annot_notes_tests.rs`, 11개 — 모두 가짜 CLI)

1. `a4_markdown_formats_auto_pinned_and_memo_lines_and_export_chunks` — Auto/Pinned(`★`)/Memo(`Memo:`) 렌더링 및 `next_export_chunk`.
2. `a3_legacy_note_json_without_kind_loads_as_auto_and_renders_unchanged` — `kind` 없는 옛 JSON 읽기 및 기존 형식 렌더링.
3. `d4_remove_and_edit_adjust_cursor_across_block_boundaries` — 중복 첫 항목만 삭제, 커서 앞/뒤 삭제, 빈 `Keynotes` 블록 제거 후 `Summary` 커서 유지, `edit_item`의 `kind` 보존.
4. `d4_local_remove_and_edit_persist_previous_note_loaded_from_disk_without_cli` — 디스크에서 불러온 이전 노트의 삭제·수정 및 `Summary` 보존(CLI 미호출).
5. `d5_obsidian_remove_and_edit_call_notes_replace_and_keep_append_cursor_valid` — Obsidian `notes replace` 삭제·수정 정확한 인자 검증 및 삭제 후 후속 `notes append` 커서 검증.
6. `d5_obsidian_failures_keep_local_change_and_emit_exact_notices` — Obsidian not-found / multiple-matches / timeout 시 로컬 유지 및 정확한 D-5 알림.
7. `d5_obsidian_unexported_item_skips_remote_replace` — 아직 내보내지 않은 항목 삭제·수정 시 `notes replace` 미호출.
8. `d5_notion_remove_and_edit_paginate_blocks_list_and_call_delete_or_edit` — Notion `blocks list` 페이지네이션(`--cursor`), `heading_2` 무시, nested `rich_text`/단순 `text` 매칭, `blocks delete`/`blocks edit` 인자 검증.
9. `d5_notion_not_found_duplicate_and_cli_failure_emit_exact_notices` — Notion 0건/2건 중복(`blocks edit` 미호출)/CLI 실패 시 로컬 유지 및 정확한 D-5 알림.
10. `d5_notion_unexported_item_skips_remote_blocks_calls` — 미내보내기 Notion 노트 삭제·수정 시 `blocks` CLI 미호출.
11. `d5_previous_exported_obsidian_note_reloaded_from_disk_mirrors_remove` — 디스크에서 다시 읽은 이전 Obsidian 노트의 내보낸 항목 삭제 원격 반영.

## 4. 검증 결과

- `pwsh -File scripts/check.ps1`: **ALL CHECKS PASSED**
  - `cargo fmt --check`: pass
  - `cargo clippy --workspace --all-targets -- -D warnings`: pass (새 `too_many_arguments` 없음, 제품 함수 모두 150줄 이하)
  - `cargo test --workspace`: **815 passed, 0 failed** (`annot_notes_tests`: 11/11 pass)
  - `node scripts/sync-version.mjs --check`: `0.11.0` pass
  - `node scripts/check-hangul.mjs`: pass
  - `node scripts/check-deps.mjs`: pass
