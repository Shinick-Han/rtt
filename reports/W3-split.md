# W3 보고서 — 세션·저장소 정리 (SPLIT-M1)

- 작업자: W3
- worktree: `C:\Users\user\source\RTT\.worktrees\w4`
- 브랜치: `rtt/w3-split`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w4\target`
- 기준 `main`: `d9a1884` (`git merge main` 완료 — 이미 최신)

## 1. 완료한 작업 항목과 미완료 항목

**완료 (계획서 4.3 전체):**
- P-3 분할 전 고정 단위 테스트 8건 추가 및 분할 전 코드 통과 확인 (`c09fd0a`):
  - `crates/rtt-session/src/settings.rs` (`apply_rollback_pinning_tests`, 3건): `config.json` 부재 상태에서 `KeyStore::save` 실패 시 생성된 `config.json` 삭제 롤백, Step 1 읽기/Step 2 손상 JSON 쓰기 실패 시 `KeyStore` 미호출 및 메모리 불변, translate 프로브 후 미프로브 reply/notes 거부.
  - `crates/rtt-session/src/controller.rs` (`start_recording_pinning_tests`, 5건): 외부 세션 이어녹음 거부, 부분 파일 생성 뒤 실패 시 `complete: false` 파트 유지 및 마이크 미시작, FLAC→WAV 폴백 후 WAV 재시도 실패 시 매니페스트 롤백 및 마이크 미시작, FLAC→WAV 폴백 + 마이크 시작 실패 시 `Recording → List → Notice → Error` exact 순서, `create_session` 실패 시 idle 유지.
- `crates/rtt-store/src/lib.rs` `too_many_arguments` 정리 (`8972eb3`): `pub(crate) struct HistoryEntryInput`과 `pub(crate) fn append_history_entry` 도입, 공개 메서드 3개(`append_history`, `append_history_with_speaker`, `append_history_with_meta`)를 얇은 전달 함수로 통일.
- `crates/rtt-session/src/storage.rs` `SessionStore::scan_sessions` 분할 (`8972eb3`).
- `crates/rtt-session/src/settings.rs` `SettingsController::handle_apply` 분할 (`22708e9`).
- `crates/rtt-session/src/controller.rs` `SessionController::start_recording_into`·`open_manifest_in_player` 분할 (`dfff522`).
- `crates/rtt-session/src/controller.rs` `SessionController::handle`(명령별 `handle_*` 메서드)·`tick` 분할 (`a319af2`).

**미완료 항목:** 없음.

## 2. 나눈 함수 표 (테스트 제외 본문 줄 수, AST/중괄호 기준 측정)

| 파일 | 대상 함수 | 전(줄) | 후(줄) | 분리한 내부 함수(줄) |
|---|---|---:|---:|---|
| `crates/rtt-session/src/controller.rs` | `<SessionController as SessionBackend>::handle` | 295 | 26 | `handle_toggle_recording`(12), `handle_new_session`(28), `handle_continue_session`(25), `handle_refresh_list`(5), `handle_rename`(49), `handle_trash`(27), `handle_open_session`(17), `handle_open_file`(31), `handle_play_pause`(55), `handle_seek_by`(11) |
| `crates/rtt-session/src/controller.rs` | `SessionController::start_recording_into` | 277 | 103 | `prepare_recording_manifest`(49), `should_record_separate_mic_track`(18), `allocate_recording_part_paths`(26), `persist_pending_part`(43), `start_system_recorder_with_fallback`(70), `start_mic_track_for_recording`(60) |
| `crates/rtt-session/src/controller.rs` | `<SessionController as SessionBackend>::tick` | 190 | 18 | `tick_poll_failures`(38), `tick_recording_progress`(43), `tick_player_progress`(32), `tick_check_part_finish`(38), `tick_emit_player_status`(42) |
| `crates/rtt-session/src/controller.rs` | `SessionController::open_manifest_in_player` | 139 | 95 | `validate_manifest_part_paths`(28), `load_transcript_for_player`(30) |
| `crates/rtt-session/src/settings.rs` | `SettingsController::handle_apply` | 252 | 43 | `validate_and_build_apply_plan`(64), `snapshot_config_bytes`(8), `build_apply_config_updates`(115), `persist_apply_changes`(37), `commit_applied_settings`(38) |
| `crates/rtt-session/src/storage.rs` | `SessionStore::scan_sessions` | 192 | 56 | `scan_session_dir`(66), `recover_incomplete_parts`(64), `build_session_summary`(30) |
| `crates/rtt-store/src/lib.rs` | `DataStore::append_history_with_meta` | 22 | 20 | `append_history_entry`(13) + `HistoryEntryInput` |

측정 방법: `crates/rtt-session/src/**` (`testing.rs` 제외) 및 `crates/rtt-store/src/**`의 `#[cfg(test)]` 이전 모든 제품 `fn` 선언 시작 줄부터 닫는 `}` 줄까지 전수 스크립트 측정. 최대 제품 함수는 `rtt-store/src/config.rs::parse_config_str`(144줄)이며 **150줄 초과 함수 0개**.

## 3. 잠금·되돌리기·파일 쓰기·정렬 순서 보존 내역

- **`SettingsController::handle_apply` (`settings.rs`)**:
  1. `validate_and_build_apply_plan`: 프로브 검증 통과 전까지 파일·키저장소·메모리 무변경.
  2. `snapshot_config_bytes`: `config.json` 원본 바이트(또는 부재=`None`) 스냅샷을 `update_config_keys` 전에 먼저 읽음.
  3. `build_apply_config_updates`: 비-OpenRouter 경로에서 `self.cached_public_prices()`가 `public_prices_cache` `Mutex`를 기존과 동일한 시점·최소 범위로 잠그고 해제함.
  4. `persist_apply_changes`: `rtt_store::update_config_keys` 실패 시 `KeyStore::save` 미호출. `KeyStore::save` 실패 시에만 `rollback_config_file(&self.data_dir, previous_bytes)`로 원본 바이트 복구(또는 신규 파일 삭제) 후 즉시 오류 반환.
  5. `commit_applied_settings`: 디스크·키저장소 모두 성공한 뒤에만 `self.config` 갱신 → `shared_prices.replace` → `active_key`/`key_hint` 갱신 → `llm_switch.replace` → `pending`/`models` 초기화 → `SettingsUpdate::Applied` 순서로 반영.
- **`SessionController::start_recording_into` (`controller.rs`)**:
  - `prepare_recording_manifest`에서 세션 로드/생성 직후 `self.active_session` 설정(R1-13 유지) 및 디렉터리 검증.
  - `persist_pending_part`가 반드시 `recorder.start` 호출 전에 `complete: false` 파트(및 마이크 트랙)를 `session.json`에 선저장(R1-11, MS-4).
  - `start_system_recorder_with_fallback`: `Flac` `Unsupported` 시 `Wav` 경로 재할당 → `manifest.parts.last_mut()` 갱신 및 `save_manifest` → `sys_start_ts` 재측정 → `recorder.start` 재시도. 최종 실패 시 `!part_path.exists() && !orig_path.exists()`일 때만 `manifest.parts.pop()` + `save_manifest` 롤백(부분 파일이 디스크에 남았으면 복구용 `complete: false` 유지), 이후 `refresh_summaries` → `List` → `Error` 순서로 반환하며 마이크 녹음기는 호출하지 않음.
  - 시스템 녹음 성공 후에만 `start_mic_track_for_recording` 실행, 실패 시 `last.mic = None` 저장 후 시스템 녹음은 유지. 알림 순서 `Recording → List → (FLAC Notice) → (Mic Error)` 동일.
- **`SessionController::handle` / `tick` / `open_manifest_in_player` (`controller.rs`)**:
  - `handle`의 모드/마이크/언어 6개 명령은 기존과 동일하게 `return self.set_*` 즉시 반환, 나머지 13개 명령은 헬퍼 실행(조기 반환 포함) 후 말미의 `self.poll_mic_captions_state(false, &mut updates)`를 동일하게 1회 호출.
  - `tick`은 실패 폴링(`recorder` → `mic_recorder` → `player`) → `clock.now()` → 녹음 진행 → 파트 종료/전환/플레이어 상태 emit → `list_needs_refresh` → `poll_mic_captions_state` 순서 유지.
  - `open_manifest_in_player`는 경로 검증(실패 시 기존 플레이어 닫기 + `Closed`) → 기존 플레이어 닫기 → `load_part_in_player`(실패 시 `sync_gate` + `Transcript([])` + `Closed` + `Error`) → 트랜스크립트 로드 → `OpenPlayer` 생성 및 `tap`/`sync_gate` 갱신 → `List`/`Transcript`/`Player` 순서를 유지.
- **`SessionStore::scan_sessions` (`storage.rs`)**:
  - 비디렉터리·유효하지 않은 세션 ID·`session.json` 미존재 건너뛰기, 읽기/파싱 실패 시 `corrupt_manifests` 증가 후 건너뛰기, 폴더명 기준 `m.id` 덮어쓰기(R1-9), `recover_incomplete` 시 파트/마이크 복구 후 `save_manifest` 및 누락된 `transcript.txt` 생성(R1-6), 마지막 `b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id))` 최신순 정렬을 그대로 유지.

## 4. 테스트 및 `scripts/check.ps1` 실행 결과

- **이름이 바뀐 테스트:** 없음 (기존 테스트 589개 이름·단언·통합 테스트 파일 전부 무변경).
- **추가한 단위 테스트 (8건, P-3):**
  - `settings::apply_rollback_pinning_tests::handle_apply_rollback_removes_newly_created_config_when_absent_and_keystore_fails`
  - `settings::apply_rollback_pinning_tests::handle_apply_fails_at_config_read_and_write_before_touching_keystore`
  - `settings::apply_rollback_pinning_tests::handle_apply_rejects_unprobed_reply_or_notes_even_when_translate_probed`
  - `controller::start_recording_pinning_tests::start_recording_into_rejects_external_session_without_mutating_state`
  - `controller::start_recording_pinning_tests::start_recording_into_keeps_pending_part_when_partial_file_created_before_error`
  - `controller::start_recording_pinning_tests::start_recording_into_flac_fallback_to_wav_retry_failure_rolls_back_manifest_and_skips_mic`
  - `controller::start_recording_pinning_tests::start_recording_into_flac_fallback_with_mic_failure_emits_updates_in_exact_order`
  - `controller::start_recording_pinning_tests::start_recording_into_create_session_failure_emits_error_and_leaves_idle`
- **`scripts/check.ps1` 결과:**
  - `cargo fmt --check`: PASS
  - `cargo clippy --workspace --all-targets -- -D warnings`: PASS
  - `cargo test --workspace`: **597 passed, 0 failed, 17 ignored** (목표 589 이상 달성)
  - `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.7.0`
  - `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 152 files`
  - `node scripts/check-deps.mjs`: `[check-deps] rtt-tui normal rtt-* deps OK`
  - 마지막 출력: `ALL CHECKS PASSED`
- **`cargo build --release -p rtt-tui`:** PASS (`Finished release profile [optimized] target(s) in 1m 14s`).

## 5. 수용 기준별 통과 여부와 예외 / 열린 질문

| 기준 (`split-plan.md` 9장) | 결과 | 근거 |
|---|---|---|
| 1. `scripts\check.ps1` 통과 | PASS | 전 커밋 및 최종 상태 `ALL CHECKS PASSED` (597 passed, 0 failed, 17 ignored) |
| 2. `reports/*-captures.md`, `crates/*/tests`, `prompts/` 무변경 | PASS | `git diff main -- reports/*-captures.md crates/*/tests prompts/` 출력 0줄 |
| 3. `cargo build --release -p rtt-tui` 통과 | PASS | 종료 코드 0 |
| 4. 소유 범위 준수 | PASS | 변경 파일: `crates/rtt-session/src/{controller,settings,storage}.rs`, `crates/rtt-store/src/lib.rs`, `reports/W3-split.md` |
| 5. 제품 함수 150줄 초과 0개, `too_many_arguments` 0개(P-1 예외 보고) | PASS | 150줄 초과 0개(최대 144줄), `too_many_arguments`는 아래 P-1 예외 1건만 유지 |

**계약 예외 및 참고 사항:**
- **`#[allow(clippy::too_many_arguments)]` 예외 1건 (P-1):** `crates/rtt-store/src/lib.rs:243` `pub fn DataStore::append_history_with_meta`는 `rtt-pipeline` 및 통합 테스트에서 호출되는 공개 API(`&self` + 인자 7개)이므로 P-1에 따라 시그니처를 유지하는 얇은 전달 어댑터로 남기고, 실제 구현과 내부 호출은 `pub(crate) struct HistoryEntryInput` / `pub(crate) fn append_history_entry`로 분리했습니다(`screens`의 공개 렌더 어댑터와 동일 방식).
- **`crates/rtt-session/src/config.rs`:** M1에서 수정하지 않았습니다(변경 0줄 — M2 W1 작업과 충돌 없음).

**열린 질문:** 없음.
