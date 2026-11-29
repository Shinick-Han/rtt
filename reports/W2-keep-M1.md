# W2 Report — KEEP-M1 (기록 계약·옛 기록·이전 노트·Markdown 저장)

## 1. 구현 요약

- **기준 커밋**: M0 `e9a9430` (브랜치 `rtt/w2-keep`, worktree `C:\Users\user\source\RTT\.worktrees\w3`)
- **소유 경로 변경**:
  - `crates/rtt-core` (M0 `e9a9430`):
    - `src/ui.rs`, `src/lib.rs`: `SaveRange`, `SaveOutcome`, `UiCommand::{LoadOlderHistory, SaveLive}`, `UiUpdate::{HistoryOlder, PreviousNote, SaveResult}` 추가 및 재내보내기, serde 왕복 단위 테스트 추가.
  - `crates/rtt-store`:
    - `src/history.rs`: 기존 `append_history`·`load_recent_history`·`prune_history`와 파일 형식을 변경하지 않고 읽기 함수 추가:
      - `load_older_history(data_dir, before, limit) -> OlderHistoryLoadResult`: 날짜 거꾸로 읽어 `at < before`인 최신 `limit`개를 오래된 순으로 반환. `limit + 1`개 이상 수집 여부로 `reached_start` 정확 판정. `HISTORY_OLDER_ID_BASE`와 원자적 카운터로 라이브 ID·`HistoryLoaded` ID·페이지 간 충돌 없는 고유 합성 `SentenceId` 부여. 깨진 줄은 기존 `read_daily_file`과 같은 규칙으로 건너뜀.
      - `load_history_in_range(data_dir, from, to) -> Result<Vec<LogEntry>, StoreError>`: `[from, to]` 양끝 포함 범위 읽기. UTC 날짜 ±1일 가드로 모든 시간대 커버, 같은 `(session, id)` 중복 수정은 일자 내·자정 경계 모두 마지막 것만 유지(레거시 `session: None`은 일자 간 오합병 방지).
    - `src/saved.rs` (신규): `default_saved_dir`, `resolve_default_saved_dir`, `live_save_file_stem`, `render_live_markdown`, `write_live_markdown`, `save_live_entries`. `<Documents>` 해석은 세션 폴더(`rtt-session/src/config.rs`)와 동일한 `%USERPROFILE%\Documents\RTT\Saved`(없으면 `<data_dir>\Saved`) 규칙 적용. 빈 범위는 폴더/파일 미생성 후 `SaveOutcome::Empty`. 임시 파일(`.live-save.tmp.<pid>.<seq>`) + `flush` + `rename`(권한 오류 재시도 및 실패 시 임시 파일 정리)로 원자적 쓰기.
    - `src/lib.rs`: `local_day_bounds(now, offset)` 추가, `DataStore::with_saved_dir`, `DataStore::saved_dir`, `DataStore::load_older_history`, `DataStore::load_history_in_range`, `DataStore::save_live_range`, `DataStore::save_live_range_to` 추가 및 재내보내기.
    - `tests/keep_store_tests.rs` (신규).
  - `crates/rtt-notes`:
    - `src/format.rs`: `note_record_has_content`, `note_record_last_activity_at`, `note_record_to_view` 추가(읽기 전용 변환, 기존 형식·렌더링 무변경).
    - `src/storage.rs`, `src/lib.rs`: `PREVIOUS_NOTE_MAX_AGE_MS`(7일), `load_previous_note(data_dir, now, max_age_ms, exclude_id) -> Option<NotesView>` 추가 및 재내보내기. `<data_dir>/notes/*.json`만 읽기 전용 스캔(`reviews.json`·손상 JSON 건너뜀, 키 포인트/요약 유무 및 `now` 기준 7일 이내 활동 여부 확인).
    - `tests/previous_note_tests.rs` (신규).
  - `crates/rtt-pipeline`:
    - `Cargo.toml` (+ `Cargo.lock` 1줄): 내부 크레이트 `rtt-notes` 의존성 추가(외부 의존성 추가 없음).
    - `src/notes.rs`: `NotesManager::is_enabled()`, `NotesManager::current_id()` 추가.
    - `src/engine.rs`, `src/lib.rs`:
      - `MAX_OLDER_HISTORY_LIMIT`(=500) 추가 및 재내보내기.
      - `PipelineInput::{OlderHistoryLoaded, SaveLiveFinished}`, `PipelineAction::{LoadOlderHistory, SaveLive}` 추가.
      - `PipelineEngine::with_saved_dir` 주입 지점 추가, `started_at`·`last_clear_at` 기록(오늘 날짜·시각 기준은 주입된 `Clock` + `utc_offset` 사용).
      - `start()`에서 노트 켜짐 시 `load_previous_note`로 `UiUpdate::PreviousNote(view)` 1회 송신(노트 끄기면 미송신).
      - `LoadOlderHistory`: `history_enabled = false` 또는 저장소 없음이면 즉시 빈 목록 + `reached_start: true`; 아니면 `limit.min(500)`으로 IO 작업 스레드 디스패치.
      - `SaveLive`: 6종 범위(`LastMinutes(10/30/60)`, `SinceClear`, `Today`, `Between { from, to }`)를 주입된 `Clock`·`utc_offset`으로 해석 후 IO 작업 스레드에서 디스크 history 읽어 Markdown 저장 및 `UiUpdate::SaveResult` 송신.
    - `src/runtime.rs`: `WorkerSpawner::spawn_io` 기본 메서드, `ThreadSpawner` 전용 `"rtt-io"` 워커 스레드, `ManualSpawner` IO 레인 헬퍼(`pending_io_count`, `run_next_io`), `PipelineDeps::with_saved_dir` 추가 및 `dispatch_action` 연결.
    - `tests/keep_engine_tests.rs` (신규).
  - `crates/rtt-runtime`:
    - `src/lib.rs`: `SAVED_DIR_ENV` (`RTT_SAVED_DIR`), `resolve_saved_dir_override`, `resolve_saved_dir_override_from` 추가.
    - `src/assembly.rs`: `AssembledRuntime::start_gated_with_prices`에서 `RTT_SAVED_DIR` 반영, 테스트·헤드리스용 `AssembledRuntime::start_gated_with_saved_dir` 주입 지점 추가(`AssemblyConfig` 필드 무변경으로 기존 통합 테스트 무수정).
    - `tests/keep_assembly_tests.rs` (신규).
  - `crates/rtt-testkit`:
    - `src/ui.rs`: `RecordingUiSink::{history_older_updates, previous_notes, save_results}` 헬퍼 추가.
  - `crates/rtt-tui`: M0 컴파일 고침 외 M1 수정 0건.

---

## 2. Markdown 예시 전문 · 파일 이름 규칙 · 새 테스트 목록

### 2.1 Markdown 예시 전문 (`render_live_markdown` 스냅샷 검증 결과)

```markdown
# Live 2026-11-29 14:36–15:10

- **14:36:05** That's a great point about the build.
  빌드에 대해 좋은 지적이에요.
- **14:36:12** (Me) 나는 내일 다시 해 볼게.
- **14:38:00** Sounds good to me.
  좋아요.
- **14:40:10** Could not translate this line.
- **15:10:00** Line with newline.
```

규칙 요약:
- 머리말: `# Live <YYYY-MM-DD> <HH:MM>–<HH:MM>` (첫 줄·끝 줄의 로컬 시각, en-dash `U+2013` `–`, 뒤 빈 줄 1줄).
- 각 줄: `- **<HH:MM:SS>** <화자><원문>` (`Speaker::Me`만 `(Me) `, `Them`·`Unknown`·없음은 미표시).
- 번역: 번역이 있고 비어 있지 않으며 실패(`EntryState::Failed`)가 아닐 때만 다음 줄에 공백 2칸 들여쓰기(`  <번역>`)로 출력.
- 같은 문장 중복 기록(`(session, id)`)은 마지막 수정본만 출력. 줄바꿈이 포함된 텍스트는 공백 1칸으로 정리.

### 2.2 파일 이름 규칙 및 주입 지점

- **기본 저장 폴더**:
  - `%USERPROFILE%\Documents` 폴더가 존재하면 `%USERPROFILE%\Documents\RTT\Saved`
  - 없으면 `<data_dir>\Saved`
  - 폴더가 없으면 쓰기 직전에 자동 생성(단, `SaveOutcome::Empty`일 때는 폴더도 파일도 생성하지 않음).
- **파일 이름**:
  - 기본: `Live <YYYY-MM-DD> <HHMM>-<HHMM>.md` (첫 줄 로컬 날짜·시각, 끝 줄 로컬 시각, ASCII 하이픈 `-`).
    - 예: `Live 2026-11-29 1436-1510.md`
  - 중복 충돌 시: `Live <YYYY-MM-DD> <HHMM>-<HHMM> (2).md`, `… (3).md`, …
- **원자적 쓰기**: 같은 폴더에 `.live-save.tmp.<pid>.<seq>` 임시 파일 작성 + `flush` 후 최종 이름으로 `rename`(오류 시 임시 파일 삭제).
- **테스트·헤드리스 주입 지점**:
  - 저장 폴더: `DataStore::with_saved_dir(dir)`, `PipelineDeps::with_saved_dir(dir)`, `PipelineEngine::with_saved_dir(dir)`, `AssembledRuntime::start_gated_with_saved_dir(..., dir)`, 환경변수 `RTT_SAVED_DIR`.
  - 오늘 날짜·시각 기준: `Clock` (`ManualClock`) + `UtcOffset` (`PipelineDeps.clock`, `PipelineDeps.utc_offset`, `DataStore::with_offset`, `load_previous_note(..., now, ...)`, `local_day_bounds(now, offset)`).

### 2.3 새 테스트 목록 (M0 +1, M1 +13 = 총 14개)

| 크레이트 / 파일 | 테스트 이름 | 검증 항목 | 결과 |
|---|---|---|---|
| `rtt-core` (`src/lib.rs`, M0) | `tests::keep_contract_types_roundtrip` | 3.1 `SaveRange`·`SaveOutcome`·`UiCommand`·`UiUpdate` serde 왕복 | 통과 |
| `rtt-store` (`tests/keep_store_tests.rs`) | `load_older_history_spans_multiple_days_with_boundary_limit_corrupt_lines_and_reached_start` | 여러 날짜 `LoadOlderHistory`, `at < before` 경계, `limit`, `reached_start`, 깨진 줄 건너뜀, 중복 수정 정리, 고유 ID, `limit=0`, 폴더 없음 | 통과 |
| `rtt-store` (`tests/keep_store_tests.rs`) | `load_history_in_range_includes_exact_boundaries_dedups_and_skips_corrupt` | `[from, to]` 양끝 경계 포함, 자정 경계 `(session, id)` 중복 정리, 레거시 `session: None` 보존, 역전 범위, 깨진 줄 | 통과 |
| `rtt-store` (`tests/keep_store_tests.rs`) | `render_live_markdown_matches_spec_snapshot_and_rules` | Markdown 형식 스냅샷(머리말 `–`, `(Me) `, `Them`/`Unknown`/`None`, 번역 없음/실패/공백, 줄바꿈 정리) | 통과 |
| `rtt-store` (`tests/keep_store_tests.rs`) | `save_live_file_naming_duplicates_folder_creation_empty_and_write_failure` | `Saved` 폴더 생성, 파일명 규칙, `(2)`·`(3)` 중복 번호, 임시 파일 잔류 없음, `Empty` 무생성, 쓰기 실패 `Failed` | 통과 |
| `rtt-store` (`tests/keep_store_tests.rs`) | `default_saved_dir_and_local_day_bounds` | `<Documents>\RTT\Saved` vs `<data_dir>\Saved` 폴백, 로컬 `00:00:00.000..=23:59:59.999` 경계 | 통과 |
| `rtt-notes` (`tests/previous_note_tests.rs`) | `load_previous_note_picks_most_recent_valid_note_and_never_modifies_files` | 가장 최근 유효 노트 선택, `reviews.json`·손상 JSON 건너뜀, `exclude_id` 폴백, 파일 무변경(바이트 동일) | 통과 |
| `rtt-notes` (`tests/previous_note_tests.rs`) | `load_previous_note_edge_cases_missing_empty_summary_only_and_7_day_boundary` | 없음·빈 노트·요약만 있는 노트·7일 정확 경계(포함) 및 7일+1ms(제외) | 통과 |
| `rtt-pipeline` (`tests/keep_engine_tests.rs`) | `load_older_history_runs_on_io_worker_clamps_to_500_and_respects_history_disabled` | IO 워커 비동기 디스패치(`ManualSpawner`), 500 상한 클램프, 다일자 페이징, `history_enabled=false` 즉시 빈 결과 + `reached_start=true` | 통과 |
| `rtt-pipeline` (`tests/keep_engine_tests.rs`) | `load_older_history_k1_strictly_applies_at_lt_before_with_current_run_entries_on_same_day` | K-1(`history_load_limit=0`): 같은 날 이번 실행 줄 기록 후 `before=첫 줄 시각` 제외 / `before=지금` 포함(`at < before` 엄격 준수, 세션 간 `SentenceId(1)` 비충돌) | 통과 |
| `rtt-pipeline` (`tests/keep_engine_tests.rs`) | `previous_note_startup_present_absent_empty_expired_and_notes_disabled` | `start()` PreviousNote 5종(있음·없음·내용 없음·7일 넘음·노트 끔) | 통과 |
| `rtt-pipeline` (`tests/keep_engine_tests.rs`) | `save_live_covers_all_six_ranges_boundaries_empty_and_write_failure` | `SaveLive` 범위 6종(`LastMinutes(10/30/60)`, `SinceClear` 비우기 전/후, `Today`, `Between` 양끝 포함), `history_load_limit=0` 무관 읽기, `Empty`, 쓰기 실패 | 통과 |
| `rtt-runtime` (`tests/keep_assembly_tests.rs`) | `resolve_saved_dir_override_handles_missing_blank_and_set` | `RTT_SAVED_DIR` 미설정·공백·경로 해석 | 통과 |
| `rtt-runtime` (`tests/keep_assembly_tests.rs`) | `assembled_runtime_emits_previous_note_loads_older_history_and_saves_to_injected_dir` | `AssembledRuntime::start_gated_with_saved_dir` 헤드리스 종단간 검증(PreviousNote·다일자 LoadOlderHistory·Today Markdown 저장) | 통과 |

---

## 3. 새로 추가한 `unsafe` 블록 목록과 SAFETY 근거

0건 (`rtt-core`, `rtt-store`, `rtt-notes`, `rtt-pipeline`, `rtt-testkit` 모두 `#![forbid(unsafe_code)]` 유지, `rtt-runtime` 신규 `unsafe` 없음).

---

## 4. 실제로 돌린 검증과 결과

- **빌드 출력 경로**: `C:\Users\user\source\RTT\.worktrees\w3\target`
- **테스트 수 변화** (`cargo test --workspace` 출력의 `test result: ok.` 합산):
  - M0 (`e9a9430`): `670 passed, 0 failed, 17 ignored` (총 687)
  - M1: **`683 passed, 0 failed, 17 ignored`** (총 700, M0 대비 **+13**, 기준 `61a7d3e` 대비 **+14**)
- **실행한 명령**:
  - `cargo fmt` → exit 0
  - `pwsh -NoProfile -File scripts/check.ps1`:
    - `cargo fmt --check` → 통과
    - `cargo clippy --workspace --all-targets -- -D warnings` → 통과 (경고 0)
    - `cargo test --workspace` → 통과 (`683 passed, 0 failed, 17 ignored`)
    - `node scripts/sync-version.mjs --check` → 통과 (`0.9.0`)
    - `node scripts/check-hangul.mjs` → 통과 (`no Hangul in 156 files`)
    - `node scripts/check-deps.mjs` → 통과 (`rtt-tui` 의존성 경계 유지)
- **규칙 준수 확인**:
  - `rtt-tui`는 M0 컴파일 고침 외 M1에서 수정 0건.
  - `crates/rtt-runtime/src/assembly.rs:240`의 `deps.history_load_limit = 0`(L-1 / K-1) 및 기존 테스트 2건 무변경 유지.
  - 기존 history·노트 파일 형식 및 기존 읽기·쓰기 함수 무변경(읽기 함수 및 Markdown 저장 모듈만 추가).
  - 기존 테스트 파일 및 기존 캡처 파일 무변경(신규 테스트 파일 4개만 추가).
  - 사용자 `%LOCALAPPDATA%\RTT` 및 `Documents\RTT` 무접촉(OS 임시 폴더만 사용).
  - 제품 함수 150줄 이하, `too_many_arguments` 신규 추가 0건.
  - 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI·`npm publish`/`login`·`git push` 호출 0건.

---

## 5. 미검증 항목

- **미검증**: W1(`rtt-tui` 옛 기록 스크롤·시작 시 `LoadOlderHistory { before: now, limit: 300 }`·이전 노트 표시·저장 칸) 및 W3(칸별 선택 복사·`selection_time_range`)와의 병합 후 TUI 화면 통합 동작(M2 및 오케스트레이터 병합 검증 대상).
