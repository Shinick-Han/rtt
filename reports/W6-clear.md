# W6 LC 보고서 — 실시간 화면 비우기 (live-clear-plan)

- 작업자: W6 (`rtt-tui` + LC 한정 `rtt-core`, `rtt-pipeline`, `rtt-runtime`, `rtt-uicommon`)
- 브랜치: `rtt/w6-tui` (기반: `main` `550dd34` fast-forward 병합)
- 명세: `docs/live-clear-plan.md`, `docs/tasks/W6-clear.md`

## 1. 바꾼 파일

| 파일 | 변경 요약 |
|---|---|
| `crates/rtt-core/src/ui.rs` | `UiCommand::ClearLive { keep_from: SentenceId }` 추가 (기존 derive 유지, `UiUpdate` 변경 없음) |
| `crates/rtt-core/src/lib.rs` | `CONTRACT_VERSION` `2 → 3` 및 라운드트립 단위 테스트 갱신 |
| `crates/rtt-pipeline/src/engine.rs` | `reply_floor: SentenceId` 추가, `on_clear_live` 구현(C-1 단조 바닥값, C-2 `collect_reply_lines` 필터, C-3 `completed_closed_context` 정리 및 비우기 전 문장의 사후 문맥 유입 차단, C-4 진행 중 답변 취소 + `ReplyState::Idle` 및 늦은 델타/결과 드롭, C-5 자막 기준·`SentenceId`·번역 진행·저장·화자/비용/가드 불변) |
| `crates/rtt-pipeline/tests/clear_live_tests.rs` | 엔진 필수 테스트 E-1 ~ E-7 신규 추가 |
| `crates/rtt-runtime/src/assembly.rs` | `AssembledRuntime::start_gated`(TUI 경로, 221행)에만 `deps.history_load_limit = 0` 설정; 창 버전 `AssembledRuntime::start`(135행)는 `DEFAULT_HISTORY_LOAD_LIMIT`(=300) 유지 |
| `crates/rtt-uicommon/src/history.rs` | `HistoryIndex::retain_from(&mut self, min_id: SentenceId) -> usize` 메서드 및 단위 테스트 추가 (창 버전 동작 불변) |
| `crates/rtt-tui/src/state.rs` | `TuiAction::CommandAndSession`, `TuiState`의 `row_meta`/`max_seen_id`/`live_floor`/`clear_live()` 추가, `EntryUpsert` 바닥값 필터(3.3), 실시간 탭 `Ctrl+l`/`L`/`ㅣ`(Alt 제외, L-2), 전역 `F4` 비우기 → `ClearLive` → `NewSession`(L-3), T-1~T-6·T-8 테스트 추가 |
| `crates/rtt-tui/src/runner.rs` | `TuiAction::CommandAndSession` 처리(`ClearLive` 후 `NewSession` 순서), `backend.on_ui_update(&update)` 선행 전달 유지(L-5) |
| `crates/rtt-tui/src/render.rs` | 실시간 탭 하단 키 안내 끝에 ` · Ctrl+L 비우기` 추가(3개 모드 모두, 좁은 폭에서 최우선 생략, L-4), T-7 테스트 추가 |
| `crates/rtt-tui/examples/tui-demo.rs` | `UiCommand::ClearLive { .. }` 처리(생성 중 시연 답변 취소 및 `ReplyState::Idle` 전송) |
| `crates/rtt-tui/tests/integration_tests.rs` | 조립 테스트 A-1(`start_gated` = 0 vs `start` = 300) 추가 |

소유 외 크레이트(`rtt-ui`, `rtt-app`, `rtt-session`, `rtt-session-core`, `rtt-captions`, `rtt-audio`, `rtt-store`)는 수정하지 않음.

## 2. 규칙 ↔ 테스트 매핑

| 규칙 / 테스트 ID | 검증 내용 | 테스트 위치 및 이름 |
|---|---|---|
| 3.1 계약 | `CONTRACT_VERSION == 3`, `UiCommand::ClearLive` 직렬화/역직렬화 | `crates/rtt-core/src/lib.rs`: `tests::contract_version_is_three_and_speaker_and_clear_live_roundtrip` |
| 3.2 C-1·C-2 / **E-1** | `ClearLive` 뒤 `RequestReply`에서 `id < keep_from` 제외(`fresh`·`all` 폴백 모두), 남은 문장 없으면 `NO_CAPTIONS_MESSAGE` 실패 | `crates/rtt-pipeline/tests/clear_live_tests.rs`: `e1_clear_live_excludes_older_sentences_from_reply_and_fails_with_no_captions_when_empty` |
| 3.2 C-3 / **E-2** | `ClearLive` 뒤 번역 요청 `context`에 `id < keep_from` 쌍 없음(진행 중이던 이전 문장 완료분 포함), 이후 새 쌍 정상 누적 | `crates/rtt-pipeline/tests/clear_live_tests.rs`: `e2_clear_live_drops_pre_clear_pairs_from_translation_context` |
| 3.2 C-5 / **E-3** | `ClearLive` 시 진행 중 번역이 취소되지 않고 완료되어 `EntryUpsert(Done)` 송출 및 기록 파일 저장 | `crates/rtt-pipeline/tests/clear_live_tests.rs`: `e3_clear_live_keeps_in_flight_translation_emitting_done_upsert_and_persisting_history` |
| 3.2 C-5 / **E-4** | `ClearLive` 뒤 동일 자막 스냅샷 재입력 시 재번역/중복 생성 없음, 이후 새 문장 id 단조 증가 | `crates/rtt-pipeline/tests/clear_live_tests.rs`: `e4_clear_live_does_not_reemit_already_seen_snapshot_and_keeps_increasing_ids` |
| 3.2 C-4 / **E-5** | 생성 중 답변에 `ClearLive` → `CancelToken` 취소 + `ReplyState::Idle`, 늦은 델타/결과는 추가 UI 업데이트 0건 | `crates/rtt-pipeline/tests/clear_live_tests.rs`: `e5_clear_live_cancels_in_flight_reply_emits_idle_and_drops_late_deltas_and_result` |
| 4.1 L-1 / **E-6** | `history_load_limit = 0`에서 `load_recent_history(0)` 알림 0건 + `HistoryLoaded([])` 송출, 오래된 기록 파일 정리(prune) 정상 실행 | `crates/rtt-pipeline/tests/clear_live_tests.rs`: `e6_history_load_limit_zero_emits_empty_history_loaded_without_notices_and_still_prunes` |
| 3.2 C-1 / **E-7** | 더 작은 `keep_from`이 와도 `reply_floor`가 내려가지 않는 단조성 확인 | `crates/rtt-pipeline/tests/clear_live_tests.rs`: `e7_clear_live_floor_is_monotonic_and_never_decreases` |
| 3.3 / **T-1** | `[Done, Done, Open]`에서 `Ctrl+L` → `Open` 줄만 유지, `ClearLive { keep_from: Open id }` | `crates/rtt-tui/src/state.rs`: `state::tests::t1_ctrl_l_keeps_trailing_open_entries_and_sends_keep_from_open_id` |
| 3.3 / **T-2** | 모두 완료된 상태(`Done`/`Translating`) → 빈 화면 + `keep_from = max_id + 1`, 빈 화면에서도 `ClearLive { keep_from: 0 }` 송출 | `crates/rtt-tui/src/state.rs`: `state::tests::t2_ctrl_l_clears_all_completed_entries_and_still_sends_command_when_empty` |
| 3.3 / **T-3** | 비운 뒤 `id < live_floor` `EntryUpsert` 드롭(화면 불변), `id >= live_floor` 정상 표시 | `crates/rtt-tui/src/state.rs`: `state::tests::t3_after_clear_upserts_below_floor_are_dropped_and_at_or_above_floor_appear` |
| 4.2 L-2 / **T-4** | `Ctrl+ㅣ`(한글 IME) 동작; `Ctrl+Alt+L`, 세션·재생 탭, 이름 입력, 탐색기에서 무반응 | `crates/rtt-tui/src/state.rs`: `state::tests::t4_ctrl_l_supports_korean_ime_and_ignores_other_tabs_overlays_and_alt` |
| 4.3 L-3 / **T-5** | 세 탭 각각에서 `F4` → 화면 비우기 + `ClearLive` → `NewSession` 순서 발행 | `crates/rtt-tui/src/state.rs`: `state::tests::t5_f4_clears_live_and_emits_clear_live_before_new_session_on_all_tabs` |
| 4.2 L-2 / **T-6** | 답변 칸이 열려 있고 스크롤이 올라가 있을 때 `Ctrl+L` → 답변 칸 닫힘·선택 초기화·맨 아래 따라가기 복귀 | `crates/rtt-tui/src/state.rs`: `state::tests::t6_ctrl_l_closes_open_reply_panel_and_resets_scroll_to_follow` |
| 4.4 L-4 / **T-7** | 세 모드 모두 `Ctrl+L 비우기` 및 기존 안내 유지, 좁은 폭에서 `Ctrl+L 비우기` 최우선 생략, 비운 뒤 알림 없이 빈 화면 유지 | `crates/rtt-tui/src/render.rs`: `render::tests::t7_live_hints_include_ctrl_l_clear_in_all_modes_and_drop_it_first_when_narrow` |
| 4.5 L-5 / **T-8** | 가짜 백엔드로 비운 뒤 `id < live_floor` `EntryUpsert`가 화면에는 숨겨지되 세션 백엔드에 그대로 전달됨 | `crates/rtt-tui/src/state.rs`: `state::tests::t8_runner_style_dispatch_still_forwards_sub_floor_upserts_to_fake_backend` |
| 4.1 L-1 / **A-1** | `AssembledRuntime::start_gated`(`crates/rtt-runtime/src/assembly.rs` 221행)는 `history_load_limit = 0` + prune 실행, `AssembledRuntime::start`(135행)는 기존 300 로드 유지 | `crates/rtt-tui/tests/integration_tests.rs`: `a1_start_gated_loads_zero_history_while_start_loads_existing_history` |
| 2장 `rtt-uicommon` | `HistoryIndex::retain_from`이 `id < min_id` 항목 제거 후 인덱스 맵 정합성 유지 | `crates/rtt-uicommon/src/history.rs`: `history::tests::retain_from_removes_older_ids_and_rebuilds_lookup_map` |

## 3. 실행한 명령과 결과

- `cargo fmt` → 통과
- `.\scripts\check.ps1` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`) → **ALL CHECKS PASSED**
  - 전체 테스트: **373 passed / 0 failed / 9 ignored**
  - `rtt-ui` (6 passed), `rtt-app` (컴파일·체크 통과) 무수정 통과
  - `output filename collision` 경고: **0건**
- 비-테스트 안전성 감사(수정한 5개 크레이트 비-테스트 소스 전체):
  - `unwrap` / `expect` / `panic!` / `unsafe`: **0건**
- `cargo tree -p rtt-tui -e normal` 의존성 감사:
  - `slint` / `winit`: **0건**

## 4. 미검증 항목

- **미검증**: 실제 Windows Terminal에서 실행 중인 `rtt-tui` 및 `tui-demo` 인터랙티브 키 입력(`Ctrl+L`, `Ctrl+ㅣ`, `F4`) 실화면 확인(실행 제한으로 `TestBackend` 단위·통합 테스트로만 검증).
- **미검증**: 실제 `LiveCaptions.exe` · 마이크 · 스피커 · OpenAI 호출 연동 실행(0회 수행).
