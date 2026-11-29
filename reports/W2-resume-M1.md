# W2 RESUME-M1 완료 보고서

- 작업자: W2 (`rtt/w2-resume`, worktree `C:\Users\user\source\RTT\.worktrees\w3`)
- 기준 `main`: `bafacc8` (`Merge rtt/w1-resume: Resumed event, note worker resume, previous note hint (RESUME C0+M1)`)
- M1a 커밋: `cc5e4b4` (`w2: seed reply context from recent persisted history (RESUME-M1a)`)
- `main` 병합 커밋: `4b27f46` (`Merge branch 'main' into rtt/w2-resume`)
- M1b 커밋: `162c069` (`w2: continue previous note on F8 with LoadNoteLines (RESUME-M1b)`)

---

## 1. 구현 요약 및 바뀐 함수

### 1.1 M1a — 답장 옛 기록 문맥 (`docs/resume-plan.md` 3.2)
- `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-pipeline/src/lib.rs`
  - `REPLY_SEED_LIMIT = 40` 상수 추가 및 `rtt_pipeline` 루트 재내보내기.
  - `PipelineEngine::start()`: `history_enabled && store` 존재 시 `store.load_older_history(now, REPLY_SEED_LIMIT)`로 가장 최근 옛 기록을 1회 읽어 빈 원문을 제외한 `reply_seed: Vec<ReplySeedLine { at, speaker, text }>`로 보관(추가 `UiUpdate::Notice` 미발행, 기존 `history_load_limit`·`HistoryLoaded` 무변경).
  - `PipelineEngine::collect_reply_lines()`: 후보 목록을 `reply_seed`(오래된 순) + 이번 실행 문장(`id >= reply_floor`) 순으로 결합하고 기존 시간 창(`reply_context_seconds`, 옛 줄도 실제 `at`으로 판정)·폴백(`REPLY_FALLBACK_LINES = 6`)·SP-7 화자 규칙을 그대로 적용. 번역 문맥(`completed_closed_context`)·노트·저장(`SaveLive`)에는 미사용.
  - `PipelineEngine::on_clear_live()`: `keep_from` 값과 무관하게 `self.reply_seed.clear()` 호출(재충전 없음).

### 1.2 M1b — 이전 노트 이어 쓰기 엔진·런타임 (`docs/resume-plan.md` 3.3)
- `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-pipeline/src/runtime.rs`, `crates/rtt-pipeline/src/lib.rs`
  - `PipelineAction::LoadNoteLines { store, note_id, from, to }` 및 `PipelineInput::NoteLinesLoaded { note_id, result: Result<Vec<LogEntry>, String> }` 추가.
  - `PipelineEngine::start()`: `notes.is_enabled()`이고 `store`가 있으면 `rtt_notes::load_previous_note_record(...)`를 읽어 `notes.set_resume_candidate(rec)`로 보관하고 `UiUpdate::PreviousNote(rtt_notes::note_record_to_view(&rec))` 전송.
  - `PipelineEngine::on_request_summary()`, `PipelineEngine::on_note_lines_loaded()`: `history_enabled`·`store` 유무에 따라 `(store, started_at)` 이어 쓰기 소스를 전달하고 `NoteLinesLoaded` 결과를 `NotesManager`로 위임.
  - `runtime::dispatch_action()`: `PipelineAction::LoadNoteLines`를 `spawner.spawn_io`에서 실행해 `store.load_history_in_range(from, to)` 결과를 `PipelineInput::NoteLinesLoaded`로 반환.
  - `NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE = "No saved captions for this note."` 추가 및 `rtt_pipeline` 루트 재내보내기.
- `crates/rtt-pipeline/src/notes.rs`
  - `notes_view_has_content(view)`: 키 포인트 존재 또는 `summary != Idle` 또는 `review != Idle` 판정(TUI의 `has_notes_content()`와 동일). `push_current_view_now()`와 키 없음 `None` 분기에서 참이면 `resume_candidate = None`으로 영구 폐기.
  - `ActiveNote::from_resumed_record(record, now)`: 후보의 `id`·`title`·`started_at`·모든 키 포인트·마지막 비공백 요약(`has_summary`, `last_done_summary`)으로 초기화하고 `started_emitted = true`, `last_keynote_ref_at = now` 설정.
  - `ActiveNote::absorb_lines_from(other)`: 내용 없는 현재 노트(`current`)의 이번 실행 줄을 이어 쓰는 노트 뒤쪽에 옮겨 붙이고(`seq > sent_up_to_seq` 유지) 기존 진행 중 키 포인트 작업이 있으면 취소.
  - `ActiveNote::prepend_historical_lines(entries)`: 로드된 옛 줄(번역 포함, 빈 줄 제외, `HISTORY_ID_BASE` 합성 ID)을 이번 실행 줄 앞에 시간순 삽입하고 기존 줄 `seq`와 `sent_up_to_seq`를 옛 줄 개수만큼 이동해 옛 줄이 키 포인트로 재전송되지 않도록 처리하며 `NOTES_MAX_TRANSCRIPT_CHARS` 초과 시 오래된 줄부터 제거.
  - `NotesManager::on_request_summary_with_resume()`, `start_resumed_note()`, `on_note_lines_loaded()`, `finish_resumed_note_lines()`, `dispatch_current_summary()`: LLM 가용 확인 후 후보가 있으면 이어 쓰기 시작, 로딩 중 중복 F8 무시 및 `maybe_dispatch_keynotes` 대기, 0줄 시 `NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE` 실패 처리(읽기 오류는 `log::warn`만), `ClearLive`/종료 후 늦게 도착한 `NoteLinesLoaded` 무시.

---

## 2. 이어 쓰기 순서도 (한 단락)

엔진 `start()`가 노트 기능 활성화 상태에서 `load_previous_note_record`로 7일 이내의 내용 있는 최근 노트를 `resume_candidate`로 저장하고 화면에 `PreviousNote`를 보낸 뒤, 현재 노트에 내용(`keynotes`·비-Idle `summary`/`review`)이 생기기 전에 사용자가 `F8`(`RequestSummary`)을 누르고 LLM이 사용 가능하면 후보를 소비해 이어 쓰기를 시작한다. `NotesManager`는 후보 메타·키 포인트·마지막 요약과 `started_emitted = true`로 새 `ActiveNote`를 만들고 내용 없는 기존 `current`의 이번 실행 줄을 뒤쪽에 옮긴 뒤 `NoteEvent::Resumed { id }`를 발행하며, 화면에는 `SummaryState::Generating { text: "" }`를 즉시 보내고(`Previous note` 머리말 제거) 기록이 켜져 있으면 `PipelineAction::LoadNoteLines { store, note_id, from: 후보.started_at, to: started_at }`을 `spawn_io`로 내보낸다. 로딩 중 들어오는 추가 F8은 무시되고 새 닫힌 자막은 이어 쓰는 노트 뒤쪽에 계속 쌓이며, 그 사이 `ClearLive`/종료가 오면 기존 규칙대로 `NoteEvent::Ended`를 보내고 늦은 `NoteLinesLoaded`는 버린다. IO 스레드에서 `load_history_in_range(from, to)` 결과가 `PipelineInput::NoteLinesLoaded`로 돌아와 현재 노트와 일치하면, 옛 줄(번역 포함)을 이번 실행 줄 앞에 시간순으로 넣고 `sent_up_to_seq`를 옛 줄 끝으로 맞춰 자동 키 포인트 재전송을 막은 뒤 `NOTES_MAX_TRANSCRIPT_CHARS` 상한을 적용하며, 합산 줄이 0이면 `NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE`로 요약만 실패 처리한 채 이어 쓰기 상태를 유지하고, 1줄 이상이면 기존 `dispatch_current_summary` 경로로 요약을 생성해 같은 `id`로 `Summary`/`Brief`/종료 시 `Ended`를 이어 보낸다.

---

## 3. 새 테스트 목록 (기존 테스트 파일·캡처 무변경)

총 14개 신규 테스트 추가 (`resume_reply_tests.rs` 7개, `resume_notes_tests.rs` 7개):

| 파일 | 테스트 이름 | 검증 내용 | 결과 |
|---|---|---|---|
| `crates/rtt-pipeline/tests/resume_reply_tests.rs` | `reply_from_history_only_uses_last_six_source_lines_in_order_and_calls_llm_once` | 옛 기록만 있고 이번 실행 자막 없음(`history_load_limit=0`) → 답장 요청에 옛 원문 끝 6줄(시간순), LLM 1회, 빈 줄 제외, 손상 줄에서도 추가 Notice 없음 | 통과 |
| `crates/rtt-pipeline/tests/resume_reply_tests.rs` | `reply_with_recent_current_run_captions_excludes_stale_history_and_keeps_translation_context_clean` | 이번 실행 최근 자막 있음 → 답장은 이번 실행 줄만 사용(옛 줄 미혼입), 번역 문맥에도 옛 줄 미혼입 | 통과 |
| `crates/rtt-pipeline/tests/resume_reply_tests.rs` | `reply_with_only_stale_current_run_captions_combines_history_and_current_last_six` | 이번 실행 자막이 `reply_context_seconds` 밖 오래된 것뿐 → 옛 줄 + 이번 줄 끝 6줄(시간순) | 통과 |
| `crates/rtt-pipeline/tests/resume_reply_tests.rs` | `reply_clear_live_clears_history_seed_regardless_of_keep_from` | `ClearLive { keep_from: 0 }` 뒤 옛 줄 완전 제거 → `NO_CAPTIONS_MESSAGE`, LLM 0회 | 통과 |
| `crates/rtt-pipeline/tests/resume_reply_tests.rs` | `reply_history_disabled_does_not_seed_from_disk` | `history_enabled = false` → 디스크 기록 미로드, `NO_CAPTIONS_MESSAGE`, LLM 0회 | 통과 |
| `crates/rtt-pipeline/tests/resume_reply_tests.rs` | `reply_speaker_attribution_trims_trailing_me_lines_from_history_seed` | 화자 구분 활성 + 옛 기록 끝 `Me` 줄 → SP-7 잘라내기 및 `Them:`/`Me:` 접두, 전부 `Me`일 때 실패·LLM 0회 | 통과 |
| `crates/rtt-pipeline/tests/resume_reply_tests.rs` | `reply_fresh_history_uses_actual_timestamps_and_respects_seed_limit` | 옛 줄도 실제 `at`으로 시간 창 판정(`reply_context_lines=8`) 및 `REPLY_SEED_LIMIT=40` 적용 | 통과 |
| `crates/rtt-pipeline/tests/resume_notes_tests.rs` | `resume_previous_note_emits_resumed_loads_exact_range_and_summarizes_chronologically` | 후보 있음 + F8 → `Resumed` 1회, `Started` 0회, `LoadNoteLines` 범위 `[started_at, run_start]` 일치, 요약 줄 = 옛 줄 + 이번 실행 줄(시간순), 브리프에 옛 번역 포함, `ClearLive` 시 `Ended` 및 재개 1회 제한 | 통과 |
| `crates/rtt-pipeline/tests/resume_notes_tests.rs` | `resume_never_resends_historical_lines_for_keynotes_but_sends_moved_and_subsequent_live_lines` | 옛 10줄은 키 포인트 재전송 안 됨, 내용 없는 새 노트에서 옮긴 2줄 + 이후 3줄만 키 포인트 요청에 포함(`Started` 0회) | 통과 |
| `crates/rtt-pipeline/tests/resume_notes_tests.rs` | `resume_during_load_ignores_repeat_f8_keeps_incoming_lines_after_history_and_drops_late_after_clear` | 로딩 중 중복 F8 무시, 로딩 중 도착한 자막은 옛 줄 뒤에 배치, 로딩 중 `ClearLive` 시 `Ended` 발행 및 늦은 `NoteLinesLoaded` 폐기 | 통과 |
| `crates/rtt-pipeline/tests/resume_notes_tests.rs` | `resume_zero_lines_fails_with_no_saved_captions_message_and_keeps_note_continued` | 저장 자막 없음(보관 만료)·`history_enabled=false`·읽기 오류(`Err`, Notice 없음) 시 `NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE`, 노트는 이어 쓰기 상태 유지 후 뒤 자막 요약 가능 | 통과 |
| `crates/rtt-pipeline/tests/resume_notes_tests.rs` | `resume_candidate_cleared_after_current_note_content_and_respects_notes_off_and_missing_key` | 현재 노트에 키 포인트 생성 뒤 F8은 현재 노트 요약(`ClearLive` 후에도 후보 미부활), 노트 꺼짐(`notes.enabled=false`)·키 없음(`llm_available=false`) 기존 경로 유지 | 통과 |
| `crates/rtt-pipeline/tests/resume_notes_tests.rs` | `resume_end_to_end_with_notes_service_appends_summary_to_existing_note_file` | 실제 `NotesService` 연동(임시 폴더)으로 기존 `.json`/`.md`의 제목·`started_at`·기존 블록을 보존한 채 새 요약 블록 이어 붙이기 및 종료 시 `ended=true` 확인 | 통과 |
| `crates/rtt-pipeline/tests/resume_notes_tests.rs` | `resume_prepending_historical_lines_enforces_transcript_char_cap` | 옛 줄 합산이 `NOTES_MAX_TRANSCRIPT_CHARS`(300,000자)를 초과하면 오래된 줄부터 버리고 `truncated=true` 설정 | 통과 |

---

## 4. `unsafe` 사용량 및 규칙 준수

- 변경·추가된 코드의 `unsafe` 사용: **0줄** (`rtt-pipeline` `#![forbid(unsafe_code)]` 유지).
- 신규 `#[allow(clippy::too_many_arguments)]` 추가 0건, 변경·추가된 모든 제품 함수 150줄 이하.
- 소유 범위 외 파일 변경 없음(`rtt-tui`·`rtt-notes`·기존 테스트 파일·기존 캡처 파일 무변경, 번역 문맥·`history_load_limit`·`HistoryLoaded`·`SaveLive` 동작 무변경).

---

## 5. `scripts/check.ps1` 결과 및 빌드 산출물

`pwsh -NoProfile -File scripts/check.ps1` 실행 결과:

| 검사 | 결과 | 상세 |
|---|---|---|
| `cargo fmt --check` | 통과 | 위반 0건 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 통과 | 경고 0건 |
| `cargo test --workspace` | 통과 | **731 passed**, 0 failed, 17 ignored (+14 W2 신규) |
| `node scripts/sync-version.mjs --check` | 통과 | `package.json` `0.10.0` 일치 |
| `node scripts/check-hangul.mjs` | 통과 | 158개 파일 한글 위반 0건 |
| `node scripts/check-deps.mjs` | 통과 | `rtt-tui` 정상 의존성 일치 |

- 빌드 산출물 경로: `C:\Users\user\source\RTT\.worktrees\w3\target`

---

## 6. 미검증 항목

- 실제 터미널 창 실행, 실제 오디오 장치·Windows Live Captions·LLM API·외부 노트 CLI 호출, 사용자 데이터 폴더(`%LOCALAPPDATA%\RTT`, `Documents\RTT`) 실기록, 릴리스 빌드·`check-imports`·`npm-smoke`는 지시서 규칙상 수행하지 않았으며 오케스트레이터 통합 검증(계획서 7장) 대상입니다.
