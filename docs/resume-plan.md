# 옛 기록으로 답장 · 이전 노트 이어 쓰기 계획서 (resume)

- 날짜: 2026-11-29, 기준 main `27a75ed` (0.10.0, 이 PC 설치, **아직 게시 전**)
- 작업자: agy (Gemini 4 Neon high) 2명. 오케스트레이터는 구현하지 않고 계약·병합·검증만 한다.
- 사용자 보고: 다시 켠 직후 `Enter`(답장) → `Error: No recent captions.`, `F8` → `No captions to summarize yet.` 옛 기록은 화면에 보이는데 재료로 안 쓰인다.

## 1. 목표

1. **답장(`Enter`)이 옛 기록도 쓴다**: 이번 실행의 자막이 모자라면, 그 앞에 화면에 보이는 가장 최근 옛 기록을 이어 붙여 답장 문맥으로 쓴다. `Ctrl+L`로 지운 기록은 쓰지 않는다. 자막이 들어오고 있을 때는 지금과 똑같다.
2. **이전 노트 이어 쓰기(`F8`)**: `Previous note`가 보일 때 `F8`을 누르면 그 노트를 이어 쓰기로 연다. 그 노트 시간대의 자막을 기록 파일에서 가져와 요약을 다시 만들고, 그 뒤로 들어오는 자막도 그 노트에 붙는다. `F8`을 누르지 않으면 지금처럼 새 노트로 시작한다.
3. 버전은 0.10.0 그대로(아직 게시 전).

범위 밖: 번역 문맥(번역 요청에 붙는 앞 문장)에 옛 기록 넣기, 더 오래된 노트 골라 이어 쓰기, 선택한 부분만 요약하기, Say 문맥.

## 2. 지금 모습 (확인한 사실)

- TUI 경로는 `history_load_limit = 0`(`rtt-runtime/src/assembly.rs:284`)이라 엔진의 문장 표(`sentences`/`sentence_order`)는 빈 채로 시작한다. 화면의 옛 기록은 TUI가 `LoadOlderHistory`로 받은 읽기 전용 묶음이다(keep-plan K-1·K-2).
- 답장: `engine.rs` `collect_reply_lines()`가 `reply_floor` 이후 문장만 모은다. `reply_context_seconds` 안의 문장이 있으면 끝에서 `reply_context_lines`개, 없으면 끝에서 `REPLY_FALLBACK_LINES`(6)개. 화자 구분이 켜져 있으면 끝의 Me 줄을 잘라 낸다(SP-7). 비면 `NO_CAPTIONS_MESSAGE`.
- 노트: `rtt-pipeline/src/notes.rs` `ActiveNote`는 첫 닫힌 문장에서 생긴다(`record_closed_sentence`의 `get_or_insert_with`). 요약 재료는 메모리의 `lines`뿐이고, 노트 파일(`notes/<id>.json`, `NoteRecord`)에는 키 포인트·요약 블록만 있고 자막 원문은 없다. `total_lines == 0`이거나 노트가 없으면 `NO_CAPTIONS_TO_SUMMARIZE_MESSAGE`.
- `NoteEvent::Started`는 첫 키 포인트·요약 직전에 한 번 나가고, 노트 작업자(`rtt-notes/src/lib.rs` `handle_item`)는 이를 받으면 `NoteRecord::new`로 **새 기록을 만든다**(같은 id면 덮어씀). `Keynotes`·`Summary`는 `ensure_note_loaded`로 디스크의 기록을 읽어 이어 붙인다.
- 이전 노트: 엔진 `start()`가 `rtt_notes::load_previous_note(...) -> Option<NotesView>`(7일 안, 내용 있는 가장 최근 노트)를 `UiUpdate::PreviousNote`로 보낸다. TUI는 `previous_note`를 들고 `!has_notes_content()`일 때 `Previous note · 시각` 머리말과 함께 보여 준다. 지금은 `Ctrl+L`로 현재 노트가 끝나 화면이 비면 이전 노트가 다시 보인다.
- 기록 파일 읽기: `DataStore::load_older_history(before, limit)`, `DataStore::load_history_in_range(from, to) -> Result<Vec<LogEntry>, StoreError>`(양끝 포함, 시간순, 같은 문장 수정본은 마지막 것). `LogEntry`에 `at`, `source`, `translation`, `speaker`가 있다.

## 3. 계약

### 3.1 공용 타입 (W1이 C0에서 넣는다)

```rust
// rtt-core/src/notes.rs  NoteEvent에 한 갈래 추가
/// Reopens an existing persisted note so later Keynotes/Summary/Brief/Ended events continue it
/// (`resume-plan` 3.3). Never creates or overwrites the note file.
Resumed {
    /// Identifier of the note to continue.
    id: NoteId,
},
```

```rust
// rtt-notes/src/storage.rs (lib.rs에서 다시 내보낸다)
/// Same selection rule as load_previous_note, but returns the full record.
pub fn load_previous_note_record(
    data_dir: &Path,
    now: Timestamp,
    max_age_ms: i64,
    exclude_id: Option<&NoteId>,
) -> Option<NoteRecord>;
// load_previous_note는 이 함수 결과를 note_record_to_view로 바꾼 것과 같아야 한다(기존 테스트 그대로 통과).
```

- C0은 이 두 가지와, 다른 크레이트가 새 갈래 때문에 깨지는 곳의 **명시적 빈 갈래**만 넣는다. 노트 작업자의 `Resumed` 실제 처리는 M1에서 한다.
- C0 커밋 직후 보고하고 기다리지 말고 M1을 계속한다. 오케스트레이터가 C0을 main에 합치고 W2에게 알린다.

### 3.2 답장 문맥에 옛 기록 (W2)

- 엔진 `start()`에서 기록이 켜져 있고 `store`가 있으면 `store.load_older_history(now, REPLY_SEED_LIMIT)`로 **가장 최근 옛 기록**을 한 번 읽어 `reply_seed: Vec<ReplySeedLine { at, speaker, text }>`로 들고 있는다. `REPLY_SEED_LIMIT = 40`(상수). `text`는 원문(`source`), 빈 줄은 뺀다. 이 읽기는 알림을 새로 만들지 않는다(같은 파일 문제는 TUI 쪽 첫 불러오기가 이미 알린다).
- `collect_reply_lines()`: 후보 목록을 `reply_seed`(오래된 것부터) + 지금 규칙의 이번 실행 문장 순서로 만든다. 그 뒤 고르는 규칙(`reply_context_seconds` 안 문장 우선, 없으면 끝에서 `REPLY_FALLBACK_LINES`)과 SP-7 화자 규칙은 **그대로** 적용한다. 옛 줄도 실제 `at`으로 판정한다.
  - 결과: 이번 실행에 최근 자막이 있으면 지금과 같은 결과(옛 줄은 시간 창 밖이라 안 뽑힌다). 이번 실행에 아무것도 없거나 오래된 것뿐이면 끝에서 6줄이 옛 기록에서 나온다.
- `ClearLive`를 받으면 `keep_from`과 상관없이 `reply_seed`를 비우고 다시 채우지 않는다(TUI도 옛 기록 묶음을 지운다).
- 번역 문맥·노트·저장 등 다른 곳에는 `reply_seed`를 쓰지 않는다. `history_load_limit`와 `HistoryLoaded`는 그대로.

### 3.3 이전 노트 이어 쓰기 (W2 파이프라인, W1 노트 작업자)

**엔진·NotesManager (W2)**

- `start()`: 지금 `load_previous_note` 자리에서 `load_previous_note_record`를 불러 `resume_candidate: Option<NoteRecord>`로 들고, 화면에는 지금처럼 `UiUpdate::PreviousNote(note_record_to_view(&rec))`를 보낸다(보내는 값 그대로).
- **후보가 없어지는 때**: 현재 노트에 내용이 생긴 때(키 포인트가 하나라도 생기거나, 요약·브리프 상태가 Idle이 아니게 된 때). 이것은 TUI의 `has_notes_content()`와 같은 조건이다. 노트 기능이 꺼져 있으면 처음부터 후보 없음.
- `RequestSummary`(F8)에서, LLM 사용 가능 확인(지금 자리 그대로) 뒤 **후보가 있으면 이어 쓰기**를 한다. 후보가 없으면 지금 동작 그대로.
  1. 새 `ActiveNote`를 후보의 `id`·`title`·`started_at`으로 만든다. `keynotes`는 기록의 모든 키 포인트, `has_summary`·`last_done_summary`는 마지막 요약 블록으로 채운다. `started_emitted = true`(Started를 다시 보내지 않는다).
  2. 지금 `current`가 있으면(내용 없는 새 노트) 그 줄들을 **이어 쓰는 노트 뒤쪽에 옮겨** 붙이고, 그 노트는 버린다(Started를 보낸 적 없으므로 파일도 없다). 옮긴 줄은 아직 키 포인트로 보내지 않은 줄로 남는다.
  3. `NoteEvent::Resumed { id }`를 보낸다.
  4. `PipelineAction::LoadNoteLines { store, note_id, from: 후보.started_at, to: 이번 실행 시작 시각 }`을 낸다. 런타임은 `spawn_io`에서 `store.load_history_in_range(from, to)`를 불러 `PipelineInput::NoteLinesLoaded { note_id, result }`로 돌려준다(`LoadOlderHistory`와 같은 모양).
  5. 화면에 그 노트를 `summary: Generating { text: "" }`로 바로 보낸다(이전 노트 머리말이 사라지고 현재 노트로 보인다).
  6. `NoteLinesLoaded`를 받으면(같은 `note_id`가 아직 현재 노트일 때만) 받은 줄을 **이번 실행 줄보다 앞에** 시간순으로 넣는다. 번역도 붙인다(`set_translation`과 같은 효과, 브리프 재료). 옛 줄은 키 포인트로 이미 보낸 줄로 친다(`sent_up_to_seq`를 옛 줄의 마지막 번호로). 글자 수 제한(`NOTES_MAX_TRANSCRIPT_CHARS`)은 지금 규칙대로 오래된 줄부터 버린다. 그다음 **지금의 요약 요청 경로를 그대로** 탄다.
  7. 옛 줄과 이번 실행 줄이 둘 다 0이면(기록 꺼짐, 보관 기간 지나 지워짐, 읽기 실패) 요약을 `Failed { message: NO_SAVED_CAPTIONS_FOR_NOTE_MESSAGE }`로 둔다. 새 상수 `"No saved captions for this note."`. 읽기 실패는 `log::warn`만. 노트는 이어 쓰는 상태로 남는다(뒤 자막은 붙는다).
- 불러오는 동안 다시 F8은 무시(지금의 "요약 진행 중이면 무시"와 같은 자리). 불러오는 동안 들어온 자막은 지금처럼 노트에 붙고, 불러온 줄은 그 앞에 들어간다. 불러오는 동안 `ClearLive`·종료가 오면 지금의 노트 끝내기 규칙대로 하고, 늦게 온 `NoteLinesLoaded`는 버린다.
- 이어 쓰는 노트의 끝내기(`Ctrl+L`·새 세션·종료)는 지금 규칙 그대로 `Ended`를 보낸다. 이어 쓰기는 실행당 한 번(후보는 이어 쓰기를 시작하면 없어진다).
- 자동 키 포인트: 이어 쓴 뒤로는 새 줄만 지금 규칙대로 보낸다(`last_keynote_ref_at = now`).

**노트 작업자 (W1)**

- `Resumed { id }`: `ensure_note_loaded(&id)`. 없으면 `log::warn` 후 무시(뒤의 Keynotes·Summary는 지금처럼 "unknown note id"로 무시된다). 있으면 `ended = false`로 `save_note_json`, `current_note_id = Some(id)`, 내보내기 상태를 지금 `Started`와 같은 규칙으로 화면에 알린다(기록의 `export.target`이 Off면 `ExportState::Local`). **파일 내용(블록·제목·started_at·export 커서)은 바꾸지 않는다.**
- 그 뒤 `Keynotes`·`Summary`·`Brief`·`Ended`는 지금 코드 그대로 같은 기록에 이어 붙고 `.md`도 다시 쓰고, 내보내기는 export 커서부터 이어서 한다. 같은 id의 브리프 재제안은 지금 "한 노트에서 F8을 두 번" 경우와 같은 경로다.

**TUI (W1)**

- 이전 노트 머리말 뒤에 이어 쓰기 키를 덧붙인다: `Previous note · Nov 28 14:36 · F8 continue`. 키 이름은 `RuntimeKeymap`에서 `summary`에 묶인 키(바꾸면 바뀐 키). 머리말이 칸보다 길면 지금처럼 잘린다(시각보다 뒤가 먼저 잘린다).
- `previous_note`는 **현재 노트에 내용이 한 번이라도 생기면 버리고 다시 보이지 않는다**(엔진 후보 규칙과 같다). 그래서 `Ctrl+L` 뒤에 낡은 이전 노트가 다시 나타나지 않는다.
- F8 키 처리는 그대로(`UiCommand::RequestSummary`).
- README의 `History` 절에 두 줄: 다시 켠 직후 답장이 옛 기록을 쓴다는 것, `Previous note`에서 F8로 이어 쓴다는 것. `crates/rtt-tui/README.md`는 키 표가 바뀌지 않으므로 손대지 않아도 된다.

## 4. 단계와 소유

| 단계 | 작업자 | 내용 | 소유 파일 |
|---|---|---|---|
| C0 | W1 | 3.1 | `rtt-core/src/notes.rs`, `rtt-notes/src/{storage,lib}.rs`, 컴파일 고침에 한해 다른 크레이트의 빈 갈래 |
| M1 | W1 | 3.3 노트 작업자·TUI, README | `rtt-notes`, `rtt-tui/src/screens/live/{mod,notes}.rs`, README.md |
| M1 | W2 | 3.2, 3.3 엔진·런타임 | `rtt-pipeline`, `rtt-runtime`, `rtt-testkit` |

- W2는 C0이 main에 들어올 때까지 3.2(답장)부터 한다. 오케스트레이터가 알리면 main을 합치고 3.3을 한다.

## 5. 규칙

- 기존 테스트를 지우거나 단언을 고치지 않는다. 기존 캡처는 바뀌면 안 된다(이전 노트 머리말이 나오는 캡처만 예외: 그런 캡처가 있으면 고치기 전에 보고). 기존 테스트가 이 계획의 바뀐 동작(예: 다시 켠 직후 답장 실패, 이전 노트가 Ctrl+L 뒤 다시 보임)을 고정하고 있으면 **고치지 말고 파일·테스트 이름을 보고**하고 기다린다.
- `Started` 처리와 노트 파일 형식은 바꾸지 않는다. history 파일 형식도 그대로.
- 제품 함수 150줄 이하, `too_many_arguments` 새로 추가 금지, 매 프레임 할당 새로 만들지 않기.
- 사용자 `%LOCALAPPDATA%\RTT`·`Documents\RTT`를 테스트에서 건드리지 않는다(임시 폴더만). 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. `npm publish`·`npm login`·push 금지.

## 6. 테스트 (최소)

- W2 답장: 옛 기록만 있고 이번 실행 자막 없음 → 답장 요청에 옛 기록 끝 6줄(순서·원문), LLM 1번. 이번 실행 최근 자막 있음 → 지금과 같은 줄(옛 줄 안 섞임). 이번 실행 자막이 오래된 것뿐 → 옛 줄 + 이번 줄 끝 6줄. `ClearLive` 뒤 → 옛 줄 없음(실패 메시지 그대로). 기록 끔 → 지금과 같음. 화자 구분 켬 + 옛 기록 끝이 Me 줄 → SP-7 잘라 내기.
- W2 이어 쓰기: 후보 있음 + F8 → `Resumed` 1번, `Started` 0번, `LoadNoteLines` 범위 정확, 불러온 뒤 요약 요청 줄 = 옛 줄 + 이번 실행 줄(시간순). 옛 줄로 키 포인트 다시 안 보냄, 뒤 자막은 키 포인트로 감. 내용 없는 새 노트 줄 옮기기. 0줄 → 새 실패 메시지. 불러오는 중 F8 무시. 불러오는 중 ClearLive → 늦은 결과 버림. 현재 노트에 내용 생긴 뒤 F8 → 지금 동작(현재 노트 요약). 노트 끔. 키 없음 경로 그대로.
- W1 노트 작업자: 임시 폴더에 기록 → `Resumed` → `Keynotes`·`Summary` → 같은 파일에 블록이 **이어 붙고** 앞 블록·제목·started_at이 그대로, `ended` false→Ended 뒤 true, `.md` 갱신. 없는 id → 무시. 가짜 CLI 실행기로 내보내기가 커서부터 이어짐. `load_previous_note_record`가 `load_previous_note`와 같은 노트를 고름.
- W1 TUI: 머리말에 `F8 continue`, `summary` 키를 바꾸면 그 키, 좁은 칸에서 잘림. 내용 있는 NotesView를 받은 뒤 빈 NotesView(Ctrl+L 뒤)를 받아도 이전 노트가 다시 안 보임.

## 7. 오케스트레이터 확인

- 병합마다 `check.ps1`, 테스트 수, 소유 범위, 기존 캡처·기존 테스트 파일 무변경.
- headless: 임시 데이터 폴더에 history 파일과 노트 하나를 만들고 가짜 번역기로 엔진을 돌려, 답장 요청 줄과 이어 쓰기 후 노트 파일(블록이 이어 붙었는지)을 직접 확인.
- 릴리스 빌드·`check-imports`·`npm-smoke` → 이 PC 설치 → 사용자 확인 → 0.10.0 게시.

## 8. 정한 것

- R-1: 답장 문맥은 옛 기록 중 가장 최근 40줄까지만 들고 있고, 고르는 규칙은 지금 그대로.
- R-2: 이어 쓰기는 `Previous note`가 보일 때 F8로만 한다. 자동으로 이어 쓰지 않는다.
- R-3: 이어 쓰는 노트의 자막 범위는 그 노트 시작 시각 ~ 이번 실행 시작 시각. 그 사이에 내용 없이 `Ctrl+L`로 끝난 구간이 있었다면 그 줄도 들어간다(기록 파일에 구간 표시가 없음).
- R-4: 0.10.0 번호 그대로(아직 게시 전).
