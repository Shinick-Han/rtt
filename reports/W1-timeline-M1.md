# W1 보고서 — 공용 계약 + 구간 요약 엔진 (TIMELINE-C0 / TIMELINE-M1)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- Branch: `rtt/w1-timeline`
- Base / Merged `main`: `30221ab` (C0 합침 포함)
- C0 commit: `f49cec1` — `w1: add timeline C0 shared contracts across rtt-core, rtt-pipeline, and rtt-tui`
- M1 code commit: `e537d9c` — `w1: implement range summary engine, IO dispatch, Markdown save, and M1 tests`
- `main` merge commit: `ea19e4a` — `Merge branch 'main' into rtt/w1-timeline`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`

---

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (`docs/timeline-plan.md` 2장 R-1..R-7, 5장 C0, 6장 W1 및 `docs/tasks/W1-timeline.md`)

1. **C0 공용 계약 (`f49cec1`, `main` `30221ab` 병합 완료)**:
   - `crates/rtt-core/src/ui.rs`·`lib.rs`: `UiCommand::{RequestRangeSummary { from, to }, SaveRangeSummary}`, `UiUpdate::RangeSummary(RangeSummaryView)`, `RangeSummaryView`, `RangeSummaryState::{Loading, Writing(String), Done { text, at }, Failed(String)}` 및 serde 왕복 테스트(`timeline_range_summary_contract_types_roundtrip`).
   - `crates/rtt-pipeline/src/engine.rs`: C0 시점 빈 갈래 추가 후 M1에서 구현.
   - `crates/rtt-tui`: `RebindableAction::RangeSummary`(`range_summary`, `Shift+F8`, `COUNT = 13`), `Action::RangeSummary`, `LiveBinding::RangeSummary`, `ScrollTarget::RangeSummary`, `HitTarget::Timeline`, `LiveScreen.timeline_range` + `pub(crate) fn timeline_range(&self)`, `TuiState.range_summary` + `UiUpdate::RangeSummary` 저장, `LiveLayout.timeline: Option<Rect>`(항상 `None`, 화면 변경 0).
2. **M1 구간 요약 엔진·IO 연결·저장 파일 (`e537d9c`)**:
   - `crates/rtt-pipeline/src/range_summary.rs` (신규):
     - `format_range_summary_title`: 오늘(`Range 14:02–14:35`), 다른 날 하루(`Range Nov 28 14:02–14:35`), 이틀 이상(`Range Nov 28 23:40–Nov 29 00:15`), 역전 구간 정규화.
     - `build_range_summary_request`: 공백 줄 제외, `keynotes = []`, `NOTES_MAX_TRANSCRIPT_CHARS`(300,000자) 최근 줄 우선 상한 및 `truncated` 플래그 설정.
     - `RangeSummaryController`:
       - R-2: 기록 저장 꺼짐 → `"History is off. Nothing to summarize."`, 빈 구간 → `"No saved captions in this range."`, API 키 없음 → `MISSING_KEY_REPLY_MESSAGE`.
       - R-4: `NotesManager`·`NoteSink`·노트 파일·Obsidian/Notion 내보내기·브리프 검토·`UiUpdate::Notes*`와 완전 분리.
       - R-5: 단일 실행 + `job_id` 검증으로 새 요청 시 이전 `Loading`/`Summarizing` 취소(`CancelToken`) 및 늦은 결과/델타/비용 폐기. `Ctrl+L`(`ClearLive`) 무영향.
       - R-6: `Loading` → `Writing(text)`(100 ms 스로틀 + `Tick` 플러시) → `Done { text, at }` / `Failed(message)` 스트리밍, 비용은 `cost_meter.record_usage`로 기존 통계에 합산.
       - R-7: 마지막 완료 구간 요약(`from`, `to`, `title`, `created_at`, `model`, `markdown`) 보관.
   - `crates/rtt-pipeline/src/engine.rs`·`runtime.rs`·`lib.rs`:
     - `PipelineAction::{LoadRangeLines, StartRangeSummary, SaveRangeSummary}`, `PipelineInput::{RangeLinesLoaded, RangeSummaryDelta, RangeSummaryResult}` 추가.
     - `LoadRangeLines`·`SaveRangeSummary`는 `spawner.spawn_io`에서 `DataStore::load_history_in_range`·`save_range_summary_markdown` 실행, `StartRangeSummary`는 `WorkerKind::Notes`에서 `NoteTaker::summarize` 스트리밍 실행.
     - `SaveRangeSummary` 완료 결과는 기존 `PipelineInput::SaveLiveFinished(outcome)` → `UiUpdate::SaveResult(SaveOutcome)` 경로로 전달.
     - F8 노트 요약(`on_request_summary`)·이어 쓰기(`LoadNoteLines`)·`prompts/` 무변경.
   - `crates/rtt-store/src/saved.rs`·`lib.rs`:
     - `RangeSummaryFile`, `range_summary_file_stem`(`Summary YYYY-MM-DD HHMM-HHMM`, 다중 일자는 양쪽 날짜 포함), `render_range_summary_markdown`(제목·구간·만든 시각·모델·요약 본문), `write_range_summary_markdown`(원자적 쓰기 + ` (2).md` 중복 회피), `save_range_summary_markdown` 추가.

### 미완료 / 미검증 항목

- Timeline 막대(W2) 및 구간 요약 팝업(W3): 계획서 6장 다른 작업자 몫.
- 실제 창/TTY·장치·라이브 캡션·LLM·노트 CLI 실행, 릴리스 빌드/게시: **미검증**(지시서 금지).

---

## 2. `scripts/check.ps1` 실행 결과

`main` (`30221ab`) 병합(`ea19e4a`) 기준 `pwsh -NoProfile -File scripts/check.ps1`:

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.63s
==> cargo test --workspace
    Total: 783 passed, 0 failed, 17 ignored
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.11.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 160 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

---

## 3. 인수 기준별 통과 여부와 측정값

### 3.1 수용 기준 요약

| 기준 | 결과 | 측정값 / 근거 |
|---|---|---|
| `scripts/check.ps1` 통과 | **통과** | fmt 0 diff, clippy `-D warnings` 0 warnings, `cargo test --workspace` **783 passed, 0 failed, 17 ignored** (main `30221ab` 776건 대비 M1 +7건; C0 +1건 포함 총 +8건), `sync-version` `0.11.0`, `check-hangul` 160 files clean, `check-deps` OK |
| 함수 길이 ≤ 150줄 / `too_many_arguments` 신규 0건 | **통과** | `range_summary.rs` 최대 함수 `on_request`/`on_lines_loaded`/`on_result` 각 ≤ 75줄, `saved.rs` `render_range_summary_markdown` 60줄; 신규 `too_many_arguments` 0건 |
| F8 노트 요약·이어 쓰기·`prompts/` 무변경 | **통과** | `git diff main -- prompts/ crates/rtt-pipeline/src/notes.rs` 0줄 변경; `w1_range_summary_is_isolated_from_notes_files_export_review_and_note_summary_state`에서 구간 요약 후 F8 노트 요약 정상 동작 확인 |
| 지시서 7개 필수 시나리오 테스트 | **통과** | 아래 3.2 목록 7건 전부 통과 |

### 3.2 새 테스트 목록 (M1 +7건, C0 +1건)

- `crates/rtt-core/src/lib.rs` (C0 +1건):
  1. `timeline_range_summary_contract_types_roundtrip` — `UiCommand::{RequestRangeSummary, SaveRangeSummary}`, `RangeSummaryState`, `RangeSummaryView`, `UiUpdate::RangeSummary` serde 왕복.
- `crates/rtt-store/tests/keep_store_tests.rs` (M1 +1건):
  1. `range_summary_markdown_filename_contents_collision_and_multiday` — 파일명 `Summary 2026-11-29 1402-1435.md`·다중 일자 파일명·제목/구간/만든 시각/모델/요약 본문 5요소·` (2).md` 중복 회피 검증.
- `crates/rtt-pipeline/tests/range_summary_tests.rs` (M1 +6건, 신규):
  1. `w1_format_range_summary_title_covers_today_other_day_and_multiday` — 오늘/다른 날/이틀 이상/역전 구간 제목 형식.
  2. `w1_normal_range_streams_summary_records_cost_and_saves_markdown_file` — 정상 구간 `Loading` → `Writing` 스트리밍 → `Done`, 빈 `keynotes`, 비용(`today_usd`, 토큰) 통계 합산, 저장 전 `Empty`, 저장 후 `Summary 2026-11-29 1402-1435.md` 경로·내용 5요소 검증.
  3. `w1_history_off_and_empty_range_emit_exact_failure_messages` — 기록 저장 꺼짐(`History is off. Nothing to summarize.`) 및 빈 구간(`No saved captions in this range.`) 실패 메시지와 LLM 미호출 검증.
  4. `w1_transcript_300k_char_cap_keeps_newest_lines_and_marks_truncated` — 400,000자 입력에서 최근 300,000자(`NOTES_MAX_TRANSCRIPT_CHARS`) 유지 및 `truncated = true` 검증.
  5. `w1_newer_request_discards_stale_load_and_summary_results_and_clear_live_preserves_range_summary` — `Loading`·`Summarizing` 중 새 요청 도착 시 이전 `CancelToken` 취소 및 늦은 로드/델타/결과/토큰 비용 완전 폐기, `Ctrl+L` 무영향 검증.
  6. `w1_range_summary_is_isolated_from_notes_files_export_review_and_note_summary_state` — Obsidian 내보내기·리뷰 활성 상태에서 구간 요약·저장 시 `NoteEvent` 0건, 노트 파일 미생성, `UiUpdate::Notes*` 0건, 이후 F8 노트 요약 정상 동작 검증.

---

## 4. 남은 위험과 가정

- `RangeSummaryState::Done { text, at }`의 모델명은 `SummaryOutput.usage.model`을 우선 사용하고, 비어 있으면 `Config::effective_notes_model().0`으로 폴백한다.
- `SaveRangeSummary`의 `SaveOutcome::Saved { path, lines }`에서 `lines`는 저장된 Markdown 파일의 줄 수를 채워 기존 `format_save_outcome` 알림 경로와 호환되도록 했다.

---

## 5. 다음 단계 / 병합 참고

- W2(timeline 막대)·W3(요약 팝업) M1 브랜치와 소유 파일이 겹치지 않는다(`rtt-store/src/saved.rs`, `rtt-pipeline/src/{range_summary,engine,runtime,lib}.rs`).
- `rtt-runtime/src/assembly.rs`는 이미 `DataStore::with_saved_dir`·`NoteTaker`·`UiCommandSink`를 `PipelineRuntime`에 연결하므로 추가 배선 없이 동작한다.
