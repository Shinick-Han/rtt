# W1 RESUME-M1 완료 보고서

- 작업자: W1 (`rtt/w1-resume`, worktree `C:\Users\user\source\RTT\.worktrees\w1`)
- 기준 `main`: `c744aeb` (`docs: resume plan (reply from earlier history, continue previous note)`)
- C0 커밋: `6e97f65` (`w1: add NoteEvent::Resumed and load_previous_note_record (resume C0)`)
- M1 구현 커밋: `5a37ab2` (`w1: handle NoteEvent::Resumed, previous note continue header, and History docs (resume M1)`)

---

## 1. 구현 요약 및 바뀐 함수

### 1.1 C0 — 공용 타입 및 이전 노트 기록 로더 (`docs/resume-plan.md` 3.1)
- `crates/rtt-core/src/notes.rs`
  - `NoteEvent::Resumed { id: NoteId }` 갈래 추가(기존 파일 덮어쓰기 없이 이어 쓰기 열기).
- `crates/rtt-notes/src/storage.rs`, `crates/rtt-notes/src/lib.rs`
  - `load_previous_note_record(data_dir, now, max_age_ms, exclude_id) -> Option<NoteRecord>` 추가 및 `rtt_notes` 루트 재내보내기.
  - `load_previous_note(...)`를 `load_previous_note_record(...).map(|record| note_record_to_view(&record))`로 재작성(기존 선택 규칙·테스트 그대로 유지).

### 1.2 M1 — 노트 작업자 이어 쓰기 (`docs/resume-plan.md` 3.3)
- `crates/rtt-notes/src/lib.rs`
  - `WorkerContext::handle_item`: `QueuedItem::Other(NoteEvent::Resumed { id })` 처리 추가.
    - `ensure_note_loaded(&id)`가 `false`면 `log::warn` 후 무시(파일 미생성, UI 미전송).
    - 로드되면 기존 `blocks`·`title`·`started_at`·`export`(대상·커서·`remote_handle`)를 건드리지 않고 `rec.ended = false`만 반영해 `save_note_json` 저장, `current_note_id = Some(id)` 설정, 기록의 `export.target == NotesExport::Off`일 때만 `UiUpdate::NotesExport(ExportState::Local)` 전송(`Started`와 동일 규칙).
    - `Started` 처리, 노트 파일 형식, 내보내기 코드는 변경 없음.

### 1.3 M1 — TUI 이전 노트 머리말·버림 규칙 및 README (`docs/resume-plan.md` 3.3)
- `crates/rtt-tui/src/screens/live/notes.rs`
  - `format_previous_note_header(notes, local_offset, summary_key) -> String`: 시각 뒤에 ` · {summary_key} continue` 덧붙임(예: `Previous note · Nov 28 14:36 · F8 continue`, 시각 미존재 시 `Previous note · {summary_key} continue`).
  - `render_previous_note_header(...)`: `summary_key`를 전달하고 `truncate_to_width`로 칸 너비에 맞춰 오른쪽부터 잘라 시각보다 뒤(`· F8 continue`)가 먼저 잘리도록 유지.
  - `render_notes_content(...)`: `state.keymap().active_key_label(RebindableAction::Summary)`를 조회해 이전 노트 머리말과 빈 안내 문구에 공유.
- `crates/rtt-tui/src/screens/live/mod.rs`
  - `TuiState::apply_notes_update`: 현재 노트에 내용이 생기면(`self.has_notes_content()`) `self.live.previous_note = None`으로 영구 폐기해 `Ctrl+L`로 빈 `NotesView`가 와도 낡은 이전 노트가 다시 보이지 않도록 처리.
  - `TuiState::apply_update`: `UiUpdate::NotesReview`로 비-Idle 상태가 될 때도 동일하게 `previous_note` 폐기, `UiUpdate::PreviousNote` 수신 시 이미 `has_notes_content()`이면 무시.
- `README.md`
  - `## History` 절에 두 항목 반영(영문 전용): 재실행 직후 답장(`Enter`)이 최근 저장 기록을 문맥으로 쓰며 `Ctrl+L`로 비워진다는 점, `Previous note · Nov 29 14:36 · F8 continue` 상태에서 `F8`로 이전 노트를 이어 쓰고 저장 자막으로 요약을 다시 만들 수 있다는 점. `crates/rtt-tui/README.md`는 변경 없음.

---

## 2. 새 테스트 목록 (기존 테스트 파일·캡처 무변경)

총 8개 신규 테스트 추가 (`rtt-notes` 4개, `rtt-tui` 4개):

| 크레이트 / 파일 | 테스트 이름 | 검증 내용 | 결과 |
|---|---|---|---|
| `rtt-notes` (`tests/resume_notes_tests.rs`) | `w1_resume_reopens_persisted_note_appends_blocks_preserves_metadata_and_updates_md` | 임시 폴더 저장 기록 → `Resumed` (`ended=false`, `ExportState::Local`, 메타/블록 유지) → `Keynotes`·`Summary` 이어 붙이기 및 `.md` 갱신 → `Ended` (`ended=true`) | 통과 |
| `rtt-notes` (`tests/resume_notes_tests.rs`) | `w1_resume_unknown_note_id_is_ignored_without_creating_files` | 존재하지 않는 `NoteId`로 `Resumed`/`Keynotes`/`Summary`/`Ended` 전송 시 무시·파일 미생성·UI 미전송 | 통과 |
| `rtt-notes` (`tests/resume_notes_tests.rs`) | `w1_resume_continues_remote_export_from_saved_cursor_with_fake_cli` | 가짜 Obsidian CLI(`FakeCliRunner`)로 `remote_handle`·`exported_blocks=2` 기록 이어 쓰기 시 `notes create` 미호출, 기존 블록 재전송 없이 신규 블록만 `notes append`, `ExportState::Saved` 수신 | 통과 |
| `rtt-notes` (`tests/resume_notes_tests.rs`) | `w1_load_previous_note_record_matches_load_previous_note_selection` | 만료(>7일)·빈 노트·`reviews.json`·손상 JSON 건너뛰기, `exclude_id` 폴백, 음수 `max_age_ms`에서 `load_previous_note_record`와 `load_previous_note` 선택 일치 | 통과 |
| `rtt-tui` (`src/screens/live/notes.rs`) | `w1_previous_note_header_shows_f8_continue_and_respects_rebound_summary_key` | 기본 `Previous note · Nov 28 14:36 · F8 continue`(흐림), `summary` 키 `F12` 재지정 시 `F12 continue` 반영, `id`/시각 폴백 형식 | 통과 |
| `rtt-tui` (`src/screens/live/notes.rs`) | `w1_previous_note_header_truncates_after_timestamp_in_narrow_pane` | 31칸·19칸 좁은 칸에서 시각을 남기고 뒤쪽 `F8 continue`가 먼저 잘리며 너비를 넘지 않음 | 통과 |
| `rtt-tui` (`src/screens/live/notes.rs`) | `w1_previous_note_is_discarded_after_current_content_and_stays_gone_after_clear` | 키 포인트·`SummaryState::Generating`·`NotesReview`로 현재 노트 내용이 생긴 뒤 빈 `NotesView`(`Ctrl+L`)를 받아도 이전 노트가 다시 보이지 않음 | 통과 |
| `rtt-tui` (`src/screens/live/notes.rs`) | `w1_resume_previous_note_header_captures_120x30_and_80x24` | `120×30`·`80×24` `TestBackend` 렌더링에서 `Previous note · Nov 28 14:36 · F8 continue` 머리말 검증 및 캡처 출력 | 통과 |

---

## 3. 이전 노트 머리말 캡처 (`120×30`, `80×24`)

`RTT_PRINT_RESUME_CAPTURES=1 cargo test -p rtt-tui --lib screens::live::notes::tests -- --nocapture` 실행 결과:

### 3.1 `120×30` (가로 분할)

```text
╭ Live · Sessions · Settings ──────────────────────────────────────────────────────────────────────────────────────────╮
│                                                                      │ Previous note · Nov 28 14:36 · F8 continue    │
│                                                                      │                                               │
│                                                                      │ 14:38  Agreed on v0.10.0 release checklist.   │
│                                                                      │ 14:42  Resume continues persisted notes on    │
│                                                                      │        F8.                                    │
│                                                                      │                                               │
│                                                                      │ Summary · 14:45 ───────────────────────────── │
│                                                                      │                                               │
│                                                                      │ Decisions                                     │
│                                                                      │ - Ship resume support in 0.10.0.              │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│ Start of saved history                                               │                                               │
│                                                                      │                                               │
│ We will revisit this topic tomorrow.                                 │                                               │
│ Let us pick this up again tomorrow afternoon.                        │                                               │
│─ Say · Korean → English ─────────────────────────────────────────────────────────────────────────────────────────────│
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ i  Type what you want to say in Korean, Enter to translate                                                           │
╰─────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes ─╯
                                                                                 Translate English→Korean · Today $0.04
```

### 3.2 `80×24` (세로 쌓기)

```text
╭ Live · Sessions · Settings ──────────────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ Start of saved history                                                       │
│                                                                              │
│ We will revisit this topic tomorrow.                                         │
│ Let us pick this up again tomorrow afternoon.                                │
│─ Notes ──────────────────────────────────────────────────────────────────────│
│ Previous note · Nov 28 14:36 · F8 continue                                   │
│                                                                              │
│                                                                              │
│ Decisions                                                                    │
│ - Ship resume support in 0.10.0.                                            ││
│─ Say · Korean → English ─────────────────────────────────────────────────────│
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ i  Type what you want to say in Korean, Enter to translate                   │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.04
```

---

## 4. `unsafe` 사용량

- 변경·추가된 모든 코드의 `unsafe` 사용: **0줄** (`rtt-core`, `rtt-notes`, `rtt-tui` 모두 `#![forbid(unsafe_code)]` 유지).

---

## 5. `scripts/check.ps1` 결과 및 빌드 산출물

`pwsh -NoProfile -File .\scripts\check.ps1` 실행 결과:

| 검사 | 결과 | 상세 |
|---|---|---|
| `cargo fmt --check` | 통과 | 위반 0건 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 통과 | 경고 0건 |
| `cargo test --workspace` | 통과 | **717 passed**, 0 failed, 17 ignored (+8 신규) |
| `node scripts/sync-version.mjs --check` | 통과 | `package.json` `0.10.0` 일치 |
| `node scripts/check-hangul.mjs` | 통과 | 158개 파일 한글 위반 0건 |
| `node scripts/check-deps.mjs` | 통과 | `rtt-tui` 정상 의존성 일치 |

- 빌드 산출물 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`
- 소유 범위 외 파일 변경 없음 (`rtt-pipeline`, `rtt-runtime`, 기존 테스트 파일·기존 캡처 파일 무변경).

---

## 6. 미검증 항목

- 실제 터미널 창 실행, 실제 오디오 장치·Windows Live Captions·LLM API·외부 노트 CLI(`bitefoundry-obsidian`/`notion`) 호출, 사용자 데이터 폴더(`%LOCALAPPDATA%\RTT`, `Documents\RTT`) 실기록, W2 엔진 이어 쓰기 결합(headless 통합 검증), 릴리스 빌드·`check-imports`·`npm-smoke`는 지시서 규칙상 수행하지 않았으며 오케스트레이터 통합 검증(계획서 7장) 대상입니다.
