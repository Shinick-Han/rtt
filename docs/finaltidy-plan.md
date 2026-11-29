# 마지막 정리 묶음 (finaltidy)

기준: main `4ca04bc`. 출처: lizard `-Eduplicate` 재측정(2026-11-30), `docs/llm-plan.md` 6.3.

작업자 3명이 서로 다른 크레이트에서 병렬로 한다. 동작은 바꾸지 않는다.

- **W1** `rtt-session/src/controller.rs`, `rtt-store/src/history.rs`
- **W2** `rtt-pipeline/src/engine.rs`, `rtt-pipeline/src/notes.rs`
- **W3** `rtt-tui/src/chrome/status_bar.rs`, `rtt-tui/src/screens/live/render.rs`, `rtt-tui/src/screens/live/mouse.rs`

추천할 때는 2명(W2가 pipeline과 tui를 함께)으로 적었다. 두 크레이트의 테스트 기반이 서로 달라서 셋으로 나눴다.

---

## 1. 지금 있는 것 (확인한 사실)

줄 번호는 main `4ca04bc` 기준이다.

### 1.1 W1 — `controller.rs`

- **(a) 재생 위치 맞추기 15줄** — `player.position_ms()` → `current_part_max_pos_ms` → `position_ms`, `playing`, `finished`, `current_line` → `last_emitted_*` 다섯 개 → `state.status()`. 3곳.
  - `sync_player_after_seek_error` :1599 (:1601-1617)
  - `seek_to_cumulative` :1662 (:1702-1717)
  - `seek_to_line_index` :1726 (:1774-1789)
- **(b) seek 뒷부분** — `seek_to_cumulative` :1676-1723과 `seek_to_line_index` :1748-1795가 같다.
  - 순서: 필요하면 `switch_player_to_part` → `player.seek_to` → 재생 중이었고 끝나지 않았으면 `play()` → (a) → `manifest_updated`면 목록 갱신 → `Player` 보내기.
  - 다른 것은 seek 실패 문구의 앞부분뿐이다: `Could not seek: {err}` / `Could not jump to line: {err}`. 파트 전환 실패 문구 `Could not switch part: {err}`는 같다.
- **(c) 목록 갱신 두 줄** — `let _ = self.refresh_summaries();` 바로 다음 줄이 `updates.push(SessionUpdate::List(self.summaries.clone()));`인 곳이 9곳이다: :924, :1505, :1591, :1720, :1792, :1928, :1956, :2066, :2375.
  - 두 줄 사이에 다른 push가 끼는 :709, :1157, :1219와 notice를 쓰는 :1884는 대상이 아니다.
- 그대로 두는 것: `handle_play_pause`의 상태 갱신(:2058-2064, 위치를 다시 계산하지 않는다), `tick_check_part_finish`, `tick_emit_player_status`(throttle이 있다).

### 1.2 W1 — `history.rs`

- **(d) 기록 폴더 열기** — `data_dir.join("history")` → `fs::read_dir`. NotFound면 빈 결과, 다른 오류면 함수마다 다른 결과. 4곳.
  - `load_recent_history` :122 (:127-138): warn `failed to read history directory: {err}`, notice `Could not read history folder: {err}`
  - `load_older_history` :220 (:225-243): 위와 같은 warn·notice, `reached_start: true`
  - `load_history_in_range` :318 (:327-337), `prune_history` :408 (:418-428): `StoreError::Io { path: history_dir, source }`, 로그 없음
- **(e) 날짜 파일 고르기** — `dir_iter.flatten()`에서 `parse_history_filename`이 날짜를 돌려주는 경로만 모은다. 4곳(:140-146, :245-251, :347-356, :435-439).
  - `load_history_in_range`는 날짜 범위 밖을 건너뛴다(:351). `prune_history`는 모으지 않고 바로 지운다.
- **(f) 새 날짜부터 읽기** — `load_recent_history` :151-187과 `load_older_history` :255-298이 같은 모양이다.
  - 같은 것: 파일마다 `read_daily_file`, 실패하면 warn `failed to read history file {}: {err}`와 첫 실패만 notice `Could not read some history files: {err}`. 끝나면 warn `skipped {n} malformed history JSONL lines`와 notice `Skipped {n} corrupted history lines.`. 조각을 뒤집어 합치고 앞쪽을 잘라 `limit`개만 남긴다.
  - 다른 것: older는 `at < before`인 줄만 남기고, 남은 게 없는 파일은 넣지 않으며, `collected > limit`에서 멈춘다(recent는 `>= limit`). older는 자르기 전에 `reached_start = collected <= limit`을 계산한다.
- **(g) `LogEntry` 만들기** — `load_recent_history` :189-208이 이미 있는 `row_to_log_entry` :471과 같은 일을 한다.
- `load_history_in_range`의 읽기 반복문(:364-389, 다른 로그 문구와 세션 간 dedup)은 그대로 둔다.

### 1.3 W2 — `engine.rs`

- **(h)** `enforce_translation_disabled` :3108의 반복문 본문(:3144-3159)이 `complete_closed_without_translation` :2782의 본문과 글자까지 같다.
- **(i) 닫힌 문장 대기열에서 빼기** — `closed_queue.retain(..)` → 같은 id의 `pending_closed_retry` 지우기 → `update_backlog_guard()`. 3곳.
  - `handle_skipped_me_sentence` :1289 (:1317-1325)
  - `handle_open_sentence_translation` :1376 (:1384-1392)
  - `handle_closed_sentence_translation` :1404 (:1434-1442)
- **(j) job id 할당 closure** — `let next_job_id = &mut self.next_job_id; let mut alloc = || { *next_job_id = next_job_id.saturating_add(1); *next_job_id };`. 6곳(:1976, :2005, :2035, :2059, :2118, :2151). 받는 쪽 타입은 `&mut dyn FnMut() -> u64`(`notes.rs:573`, :581)다.

### 1.4 W2 — `notes.rs`

끝난 노트에 늦게 온 결과를 처리하는 함수 3개, `apply_ending_keynotes_result` :1497, `apply_ending_summary_result` :1688, `apply_ending_brief_result` :1842에서 반복된다.

- **(k) 오류 갈래** — `Cancelled` → `NoteCallEffect::None`, `MissingKey` → `MissingKey`, 나머지 → warn 뒤 `Error`. 3곳(:1527-1532, :1725-1730, :1874-1879).
  - warn 문구: `late keynotes update for ended note failed: {err}`, `summary for ended note failed: {err}`, `brief for ended note failed: {err}`
  - 진행 중인 노트의 같은 갈래(:1477-1490)는 실패 횟수를 세므로 대상이 아니다.
- **(l) 끝맺음** — 남은 job이 없으면 `emit_ended_if_needed`, 블록을 나온 뒤 남은 job이 없으면 `self.ending.remove(pos)`. 3곳(:1534-1541, :1732-1739, :1883-1890).
- :1977부터는 테스트 모듈이다. 그 안의 `alloc` closure는 건드리지 않는다.

### 1.5 W3 — `rtt-tui`

- **(m) `status_bar.rs` `build_mode_with_lang_spans` :19** — `Applying` 갈래(:73-105)와 `NeedsRestart | Failed` 갈래(:106-138)가 같다. 다른 것은 언어 글자뿐이다: `"{label}…"` / `"{label}"`.
- **(n) `render.rs` 기록 렌더링 끝부분** — `render_dialogue_history` :457 (:565-591)와 `render_history` :594 (:708-734)가 같다. 스크롤바 → `PaneViewport` → `sync_translation_selectable_lines` → `apply_selection_highlight` 순서다.
  - 대화형 화면은 화자가 있는 줄이 하나라도 있을 때만 쓴다(:620).
- **(o) `mouse.rs` 번역 칸을 목표 줄로 스크롤** — `apply_live_scrollbar_drag` :236의 Translation 갈래(:251-266)와 `jump_translation_to_timestamp` :783 (:801-814).
  - 스크롤바 쪽에만 갈래가 하나 더 있다: `target_top == max_scroll && !self.live.follow`면 `(self.scroll_down(0), TuiAction::None)`. 시간 이동 쪽은 이 경우 `(false, TuiAction::None)`이다.
- **(p) `mouse.rs` 선택 시작** — `mouse_live_selection` :402의 `SelectStart`(:414-434)와 `mouse_live_select_wheel` :468 (:480-500).
  - 다른 것은 head를 구하는 호출뿐이다: `scroll_and_map_selection_point(pane, x, y)` / `wheel_scroll_and_map_selection_point(pane, down, x, y)`.
  - 순서: 칸 찾기 → viewport 안인지 → anchor → Say면 복사 표시 지우기 → 노트 항목 선택 지우기 → head → 선택 저장, `dragging = true`.

### 1.6 테스트

- 위 오류 문구는 테스트 어디에도 없다: `Could not seek`, `Could not jump to line`, `Could not switch part`, `Could not read history folder`, `Could not read some history files`, `corrupted history lines`, `for ended note failed`. `CaptionLocaleState::Failed`도 테스트에 없다.
- rtt-session
  - `testing` feature의 `FakePlayer`(`src/testing.rs:263`)로 seek를 재현할 수 있다. `set_position_ms`, `mark_finished`, `fail_next_seek`, `fail_next_load`, `set_file_duration`이 있다.
  - seek 실패 테스트는 `r1_14_..`(`tests/r1_tests.rs:1040`) 하나다. `Player`와 `Error`가 있는지만 본다.
- rtt-store: 기록 테스트는 `store_tests.rs`의 3개(:353, :415, :457)와 `keep_store_tests.rs`다. 폴더나 파일을 읽지 못하는 경우와 로그는 보지 않는다.
- rtt-pipeline: `rtt-testkit`의 `ManualClock`, `RecordingUiSink`, `FakeTranslator`가 있다. 끝난 노트에 늦게 온 결과는 `brief_tests.rs`만 일부 본다.
- rtt-tui: `TuiState`(`state/mod.rs:344`)의 `live` 필드는 crate 밖에서 보이지 않는다. 그래서 render·mouse 고정 테스트는 crate 안에 둔다(4.5).
- `status_bar.rs`에는 단위 테스트가 없다.

## 2. 바뀌는 것

helper는 모두 각 파일 안의 private 항목이다. 이름은 바꿔도 되지만 역할은 이대로다.

### 2.1 W1

- **S-1** `fn resync_player_state(&mut self) -> Option<PlayerStatus>` — (a)를 하고 status를 돌려준다. `player_state`가 없으면 `None`. 3곳이 쓴다.
- **S-2** `fn finish_seek(..)` — (b) 전체. seek 실패 문구의 앞부분(`"Could not seek"` / `"Could not jump to line"`)을 인자로 받는다. 두 seek 함수는 목표 파트·오프셋을 구한 뒤 S-2를 부른다.
- **S-3** `fn push_refreshed_list(&mut self, updates: &mut Vec<SessionUpdate>)` — (c)의 두 줄. 9곳 중 S-2에 흡수되는 2곳을 빼면 7곳과 S-2가 쓴다.
- **H-1** `fn list_history_files(data_dir: &Path) -> Result<Option<Vec<(Date, PathBuf)>>, (PathBuf, std::io::Error)>` — (d)와 (e). NotFound면 `Ok(None)`, 다른 오류면 `Err((history_dir, err))`. 파일은 디렉터리가 돌려준 순서 그대로 두고, 정렬과 범위 거르기는 부르는 쪽이 한다. 4곳이 쓴다.
  - `prune_history`는 목록을 먼저 모은 뒤 지우게 된다. 지우는 파일의 집합과 순서, 반환값, 첫 오류는 지금과 같아야 한다.
- **H-2** `fn collect_newest_rows(..)` — (f). 남길 줄을 고르는 조건과 멈추는 기준(`>= limit` / `> limit`)을 인자로 받는다. 합쳐서 자른 줄, `collected`, notice를 돌려준다. 2곳이 쓴다.
- **H-3** `load_recent_history`가 (g)의 `row_to_log_entry`를 쓴다. 새 helper는 아니다.

### 2.2 W2

- **E-1** `enforce_translation_disabled`의 반복문이 `self.complete_closed_without_translation(id)`를 부른다.
- **E-2** `fn drop_queued_closed(&mut self, id: SentenceId)` — (i)의 세 줄 묶음. 3곳이 쓴다.
- **E-3** `fn job_id_allocator(next_job_id: &mut u64) -> impl FnMut() -> u64 + '_` — (j)의 closure를 만드는 자유 함수. `self.next_job_id`만 빌려서 `self.notes`와 동시에 쓸 수 있어야 한다. 6곳이 쓴다.
- **N-1** `fn ended_note_error_effect(err: LlmError, what: &str) -> NoteCallEffect` — (k). warn 문구는 `"{what} for ended note failed: {err}"`이고, `what`은 `late keynotes update` / `summary` / `brief`다. 3곳이 쓴다.
- **N-2** `fn settle_ending(&mut self, pos: usize)` — (l). 남은 job이 없으면 `emit_ended_if_needed` 다음 `remove(pos)`. 3곳이 쓴다.

### 2.3 W3

- **B-1** (m)의 두 갈래를 하나로 합친다. 언어 글자만 변형마다 만들고, mode별 span 조립은 한 번만 쓴다.
- **R-1** `fn finish_translation_pane(..)` — (n). 2곳이 쓴다.
- **U-1** `fn scroll_translation_toward(&mut self, target_top: usize, cur_top: usize, max_scroll: usize, refollow_at_bottom: bool) -> (bool, TuiAction)` — (o). 스크롤바는 `true`, 시간 이동은 `false`를 넘긴다.
- **U-2** `fn begin_live_selection(..)` — (p). head를 구하는 방법만 closure나 작은 enum으로 받는다.

## 3. 계약 (W1·W2·W3 공통)

- **C-1 결과가 같다.** 공개 API로 보이는 결과가 지금과 같다.
  - W1: 보내는 `SessionUpdate` 목록 전체, 그 뒤 tick의 결과, 디스크의 manifest와 기록 파일, 돌려주는 값
  - W2: UI 갱신과 `NoteEvent`의 목록 전체, 내보내는 action과 그 job id, 기록에 쓰는 내용
  - W3: 그린 buffer, 선택 줄, 선택 상태, 스크롤 상태, 돌려주는 `(bool, TuiAction)`
- **C-2 로그가 같다 (W1·W2).** (level, target, 문구)의 순서가 지금과 같다.
  - helper는 원래 함수와 같은 파일에 둔다. 다른 모듈로 옮기면 target이 바뀐다.
  - 새 로그를 더하지 않는다.
- **C-3 순서가 같다.**
  - W1: `List`가 `Player`보다 먼저, seek 실패면 `Player`가 `Error`보다 먼저다. 실패 문구 앞부분은 1.1 (b) 그대로다.
  - W2: `EntryUpsert` 보내기와 기록 쓰기의 순서, `emit_ended_if_needed`가 `remove`보다 먼저인 것
  - W3: Say 복사 표시 지우기 → 노트 항목 선택 지우기 → head 구하기 순서
- **C-4 공개 API가 그대로다.** `pub`·`pub(crate)` 항목의 이름과 시그니처를 바꾸지 않는다.
- **C-5 고정 테스트를 먼저 깐다.** M1에서 만든 테스트 파일은 M2에서 한 글자도 바꾸지 않는다. 기존 테스트 파일과 기존 `tests` 모듈도 바꾸지 않는다.
- **C-6 lint.** `#[allow(..)]` 없이 clippy `-D warnings`를 통과한다. helper 인자는 `self`를 포함해 7개 이하로 한다(`too_many_arguments`). 넘으면 튜플이나 작은 struct로 묶는다.
- **C-7 금지**
  - 자기 소유(지시서) 밖의 파일 수정. 특히 `rtt-session/src/testing.rs`, `rtt-tui/src/test_support.rs`, `crates/rtt-testkit`는 읽기만 한다.
  - `Cargo.toml` 변경, 의존성 추가
  - 오류 문구, 로그 문구, 화면 문구, 상수 값 변경
  - 실제 API 호출, 소리 재생, 창 띄우기. 테스트 파일과 폴더는 OS 임시 폴더 아래에 만들고 끝나면 지운다.
  - push, merge, `npm publish`, `npm login`

## 4. 단계

세 작업자 모두 M1(고정) → M2(helper) 순서다. 기대값은 지금 코드를 돌려 나온 값을 리터럴로 적는다. 검사할 코드로 기대값을 계산하지 않는다. 예외는 셋이다.

- OS 오류 문구가 들어간 값(W1 기록 폴더·파일 오류)은 테스트 안에서 같은 std 호출로 얻은 오류의 Display로 기대값을 만든다.
- `load_older_history`의 id는 전역 counter에서 나와 병렬 테스트에서 값이 정해지지 않는다. 범위(`HISTORY_OLDER_ID_BASE` 이상)와 증가 순서만 본다.
- W3의 style 기대값은 `Theme`의 공개 메서드(`body()`, `muted()` 등)로 만들어도 된다.

`SessionUpdate`처럼 `PartialEq`가 없는 값은 `{:?}` 문자열을 리터럴로 비교한다. 경로나 시간처럼 실행마다 바뀌는 부분은 정규화한다.

로그는 새 테스트 파일 안의 capture logger로 잡는다. 기록마다 thread id, level, target, 문구를 남기고, 테스트는 자기 thread의 기록만 본다. 테스트가 병렬로 돌기 때문이다.

기존 테스트의 준비 코드(harness, fake 설정)는 새 파일로 복사해 쓴다. 기존 파일에서 가져다 쓰도록 고치지 않는다.

사례를 만들 수 없는 분기가 있으면 억지로 만들지 않는다. 보고서에 "고정 못 함"으로 적는다.

### 4.1 W1 M1

- 새 파일 둘. 제품 코드는 바꾸지 않는다.
  - `crates/rtt-session/tests/session_pin_tests.rs`: 테스트 함수 이름은 모두 `pin_session_`으로 시작한다.
  - `crates/rtt-store/tests/history_pin_tests.rs`: 이름은 모두 `pin_history_`로 시작한다.
- 사례:

| 번호 | 대상 | 상황 | 비교 |
|---|---|---|---|
| S-P1 | `SeekTo` | 같은 파트 안, 재생 중 / 멈춤 | updates 전체, 바로 뒤 tick의 updates |
| S-P2 | `SeekTo` | 다른 파트로, 그 파트 길이를 처음 알게 됨(manifest 갱신) / 이미 앎 | updates 전체(`List` 포함 여부와 순서), manifest |
| S-P3 | `SeekToLine` | 같은 파트 / 다른 파트 / 없는 줄 번호 | updates 전체 |
| S-P4 | `SeekTo`, `SeekToLine` | `fail_next_seek` | `Player` 다음 `Error`, 문구 리터럴 |
| S-P5 | `SeekTo`, `SeekToLine` | 다른 파트로 가는데 `fail_next_load` | `Player` 다음 `Error("Could not switch part: ..")` |
| S-P6 | `SeekTo` | 마지막 파트 끝까지 재생한 뒤 앞으로 | `finished`, `playing`, updates |
| S-P7 | (c)의 자리 | 이름 바꾸기, 휴지통, 녹음 장치 대체(:924), 파트 길이를 알게 된 tick, `PlayPause`로 처음부터 다시, 기록이 바뀐 플레이어 닫기, 열기 | updates 전체 |
| H-P1 | `load_recent_history` | 폴더 없음 / `history`가 파일 / `limit` 0 | 반환값, 로그 |
| H-P2 | `load_recent_history` | 3일치, 파일 중간에서 `limit` 도달, 깨진 줄, 같은 id 여러 번, 기록이 아닌 파일 이름(`notes.txt`, `2026-13-01.jsonl`) | entries 전체, notices, 로그 |
| H-P3 | `load_recent_history` | 날짜 파일 둘이 디렉터리(읽기 실패) | notice 1개, warn 2개 |
| H-P4 | `load_older_history` | `before`와 같은 시각(제외), 걸러서 빈 파일, `collected`가 `limit`·`limit+1`일 때 `reached_start` | entries, `reached_start`, notices, 로그 |
| H-P5 | `load_older_history` | 폴더 없음 / `history`가 파일 | 반환값, 로그 |
| H-P6 | `load_history_in_range` | `from > to`, 폴더 없음, `history`가 파일, 날짜 범위 ±1일 경계, 세션 간 dedup, 읽을 수 없는 날짜 파일, 깨진 줄 | 반환값 또는 `StoreError::Io`의 path와 `kind()`, 로그 |
| H-P7 | `prune_history` | `retention_days` 0, 폴더 없음, `history`가 파일, 오래된 파일·새 파일 섞임, 지우기 실패(같은 이름의 디렉터리) | 반환값 또는 오류의 path와 `kind()`, 남은 파일 목록, 로그 |

- 커밋 메시지: `w1: pin session seek and history loading with tests`. 진행 보고에 커밋 해시와 사례 수를 적는다.

### 4.2 W1 M2

- 2.1의 S-1~S-3, H-1~H-3을 두고 1.1·1.2의 자리를 바꾼다.
- 다 바꾸고 나면 아래가 각각 한 곳에만 있어야 한다. 다른 곳에 남겨야 하면 이유를 보고서에 적는다.
  - `controller.rs`: `state.last_emitted_sec = actual_pos / 1_000;` (S-1), `"Could not switch part: {err}"` (S-2)
  - `history.rs`: `parse_history_filename(&path)` 호출 (H-1), `"Could not read some history files: {err}"` (H-2), `"Could not read history folder: {err}"`은 두 load 함수에 남아도 된다.
- 커밋 메시지: `w1: share session seek and history helpers`.

### 4.3 W2 M1

- 새 파일 `crates/rtt-pipeline/tests/pipeline_pin_tests.rs`. 테스트 함수 이름은 모두 `pin_pipeline_`으로 시작한다. 제품 코드는 바꾸지 않는다.
- 사례:

| 번호 | 대상 | 상황 | 비교 |
|---|---|---|---|
| P-P1 | 번역 끄기(E-1) | 처리 중인 닫힌 문장, 번역 중인 열린 문장, 재시도 대기, 대기열 2개, 이미 번역된 문장, 이미 번역 없이 끝낸 문장 | UI 갱신 목록, 기록 내용, 그 뒤 action |
| P-P2 | E-2 자리 셋 | 대기열·재시도에 있던 문장이 다시 열림 / 같은 글로 다시 닫힘 / 건너뛰는 Me 문장 | UI 갱신 목록, 그 뒤 번역 요청 action |
| P-P3 | E-3 자리 여섯 | 지우기, 이어서 요약 요청, 노트 줄 로드, 키 포인트 발송, 요약 결과 뒤 brief 발송, brief 결과 | action 목록과 job id 리터럴 |
| P-P4 | N-1 | 끝난 노트에 늦게 온 keynotes·summary·brief 결과 × `Ok` / `Cancelled` / `MissingKey` / 그 밖의 오류 = 12사례 | `NoteEvent` 목록, UI 갱신, 로그 |
| P-P5 | N-2 | 끝난 노트에 job이 둘 남음: 첫 결과에는 `Ended` 없음, 둘째에 있음. 그 뒤 같은 노트에 온 결과는 무시됨 | `NoteEvent` 목록 |

- 커밋 메시지: `w2: pin pipeline queue and ended-note results with tests`.

### 4.4 W2 M2

- 2.2의 E-1~E-3, N-1, N-2를 두고 1.3·1.4의 자리를 바꾼다.
- 다 바꾸고 나면 아래가 각각 한 곳에만 있어야 한다.
  - `engine.rs`: `closed_queue.retain(` (E-2), `next_job_id.saturating_add(1)` (E-3), `s.completed_without_translation = true;` (`complete_closed_without_translation`)
  - `notes.rs` 제품 코드: `for ended note failed` (N-1)
- 커밋 메시지: `w2: share pipeline queue and ended-note helpers`.

### 4.5 W3 M1

- 새 파일 둘. 제품 코드 변경은 `mod` 선언 두 줄뿐이다.
  - `crates/rtt-tui/src/chrome/status_bar/pin_tests.rs`: `status_bar.rs` 끝에 `#[cfg(test)] mod pin_tests;` 한 줄
  - `crates/rtt-tui/src/screens/live/pin_tests.rs`: `screens/live/mod.rs`에 `#[cfg(test)] mod pin_tests;` 한 줄
- `test_support.rs`가 `cfg(test)`에서 보이지 않으면 필요한 부분을 새 파일로 복사한다.
- 사례:

| 번호 | 대상 | 상황 | 비교 |
|---|---|---|---|
| B-P1 | `build_mode_with_lang_spans` | `CaptionLocaleState` 5가지 × `DisplayMode` 3가지 × 자막 언어와 번역 언어가 같음 / 다름 × hit 있음 / 없음 × Theme 3가지 | 반환값 전체(글, style, hit, 폭) |
| R-P1 | 기록 렌더링 | 일반 / 대화형 × 맨 아래 따라가기 / 위로 스크롤 × 여러 줄에 걸친 선택 있음 / 없음, 폭 2가지 | buffer 글 전체, 선택 하이라이트 칸 목록, 스크롤바 칸, 번역 칸 선택 줄과 viewport |
| U-P1 | 스크롤바 드래그(Translation) | 맨 위로, 중간, 따라가기가 꺼진 채 맨 아래, 지금 위치 그대로 | 반환값, `scroll_top`, `follow` |
| U-P2 | 시간 이동 | 앞으로, 뒤로, 맨 위, 따라가기가 꺼진 채 맨 아래, 맞는 줄 없음 | 반환값, `scroll_top`, `follow` |
| U-P3 | 선택 시작 | 드래그로 / 휠로 × 번역 칸, Say 칸(복사 표시가 켜진 상태), 노트 항목이 선택된 상태, viewport 밖, Live 탭이 아님 | 반환값, 선택 상태, `dragging`, Say 복사 표시, 노트 항목 선택 |

- 커밋 메시지: `w3: pin status bar and live pane behavior with tests`.

### 4.6 W3 M2

- 2.3의 B-1, R-1, U-1, U-2를 두고 1.5의 자리를 바꾼다.
- 다 바꾸고 나면 아래가 각각 한 곳에만 있어야 한다.
  - `render.rs`: `sync_translation_selectable_lines(` 호출 (R-1)
  - `mouse.rs`: `scroll_up_live(cur_top - target_top)` (U-1), `self.live.say.copied_id = None` (U-2)
  - `status_bar.rs`: `(p2, muted, lang_hit)` 같은 언어 span 조립이 변형마다 반복되지 않는다.
- 커밋 메시지: `w3: share status bar and live pane helpers`.

### 4.7 완료 조건 (각자)

- `scripts\check.ps1` 통과 (fmt, clippy `-D warnings`, test, sync-version, check-hangul, check-deps)
- 테스트 이름 목록(`cargo test --workspace -q -- --list`): main의 이름이 하나도 빠지지 않는다. 늘어난 이름은 자기 접두어뿐이다.
  - W1: `pin_session_`, `pin_history_`
  - W2: `pin_pipeline_`
  - W3: `chrome::status_bar::pin_tests::`, `screens::live::pin_tests::` 아래
- `git diff --stat main`에 소유 밖 파일이 없다.
- 보고서(`reports/W1-sessstore.md`, `reports/W2-pipetidy.md`, `reports/W3-tuitidy.md`)를 커밋한 뒤 완료 보고

## 5. 오케스트레이터 검증

- **V-1** M1 diff를 본다. 제품 코드 변경이 W1·W2는 0줄, W3은 `mod pin_tests;` 두 줄뿐이어야 한다. M1 커밋에서 pin 테스트를 직접 돌린다.
- **V-2** M1→M2에서 pin 테스트 파일과 기존 테스트가 0줄 바뀌었는지 본다.
- **V-3** 문자열 대조. main과 M2에서 대상 파일의 문자열 리터럴을 뽑는다. 사라진 리터럴마다 helper 인자로 같은 문구가 만들어지는지 읽어서 확인한다(C-2, C-3).
- **V-4** 뮤테이션. 별도 검증 checkout과 별도 `target`에서 하나씩 넣고, 매번 pin 테스트가 하나 이상 실패하는지 본다.
  - W1:
    - S-1에서 `last_emitted_sec`를 갱신하지 않음
    - `seek_to_line_index`가 `"Could not seek"`를 넘김
    - S-3에서 `refresh_summaries()`를 부르지 않음
    - H-2 older의 멈추는 기준을 `>= limit`으로 바꿈
    - H-1이 NotFound도 `Err`로 돌려줌
  - W2:
    - E-1 자리에서 기록 쓰기를 뺌
    - E-2에서 재시도 지우기를 뺌
    - E-3이 올리기 전 값을 돌려줌
    - N-1이 `MissingKey`를 `Error`로 바꿈
    - N-2에서 `emit_ended_if_needed`를 뺌
  - W3:
    - B-1에서 `…`를 뺌
    - R-1에서 하이라이트를 뺌
    - U-1의 `refollow_at_bottom`을 반대로 넘김
    - U-2에서 노트 항목 선택 지우기를 뺌
- **V-5** 작업 worktree마다 `check.ps1`과 테스트 이름 목록을 직접 확인한다. 세 브랜치를 merge한 뒤 main에서 `check.ps1`, 릴리스 빌드, `check-imports`(DLL 15개), `npm-smoke`(5/5)를 돌린다.

## 6. 범위 밖

### 6.1 남겨 둔 계획서 후보

- `docs/llm-plan.md` 6.1·6.2: 두 파일에 걸친 `json_message`와 응답 struct, 테스트 가짜 서버 7벌
- `docs/exporter-plan.md` 6.2: CLI 찾기와 cache 비우기 4벌

### 6.2 하지 않는 것

- `key_config.rs`, `lang.rs`: enum마다 쓰는 `match` 표라서 데이터에 가깝다.
- 오디오(`recorder.rs`, `meter.rs`, `convert.rs`): 샘플 형식마다 갈래가 나뉘는 구조다.
- 캡션 분할기(`segmenter.rs`): 캡션 로직을 바꿀 일이 생길 때 고정 테스트를 먼저 깔고 손댄다.
- `LiveScreen` 필드 80개 분리: 거의 모든 파일과 충돌한다.

이 묶음 뒤에 남는 중복은 위의 표와 형식별 갈래뿐이다. 정리 작업은 여기서 멈추고 제품 작업(다국어 자동 감지)으로 넘어간다.
