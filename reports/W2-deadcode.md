# W2 보고서 — 죽은 함수 지우기, rtt-tui 밖 crate (deadcode)

- 작업자: W2 (`rtt/w2-deadcode`, worktree `C:\Users\user\source\RTT\.worktrees\dc2`)
- 기준 커밋: `main` `2573d3f`
- 코드 커밋: `de1fb3a` (`w2: remove 53 dead functions outside rtt-tui`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\dc2\target` (WorkBite Task ID가 없어 worktree 기본 `target/` 사용)

## 1. 파일별로 지운 함수 수 (부록 A.2 — 22개 파일, 총 53개)

| 파일 | 지운 수 | 함수 목록 |
|---|---:|---|
| `crates/rtt-audio/src/encoder.rs` | 2 | `StreamingFlacWriter<W>::frames_written`, `StreamingFlacWriter<W>::sample_rate` |
| `crates/rtt-audio/src/meter.rs` | 2 | `WasapiActivityMeter::with_frame_observer`, `WasapiActivityMeter::device_format` |
| `crates/rtt-audio/src/ring.rs` | 2 | `AudioRingConsumer::total_dropped_frames`, `AudioRingConsumer::is_abandoned` |
| `crates/rtt-audio/src/timing.rs` | 1 | `SilencePadder::written_frames` |
| `crates/rtt-captions/src/locale_reg.rs` | 1 | `locale_reg::current_caption_locale` |
| `crates/rtt-captions/src/uia.rs` | 1 | `UiaCaptionReader::read_ready_guidance` |
| `crates/rtt-notes/src/lib.rs` | 2 | `NotesService::review_poll_s`, `NotesService::review_queue` |
| `crates/rtt-notes/src/review.rs` | 3 | `ReviewQueue::runner`, `ReviewQueue::settings`, `ReviewQueue::path_override` |
| `crates/rtt-pipeline/src/cost.rs` | 1 | `CostMeter::shared_prices` |
| `crates/rtt-pipeline/src/engine.rs` | 1 | `PipelineEngine::with_saved_dir` |
| `crates/rtt-pipeline/src/runtime.rs` | 2 | `PipelineDriver<S>::spawner`, `PipelineDriver<S>::shutdown_requested` |
| `crates/rtt-runtime/src/assembly.rs` | 3 | `AssembledRuntime::notes_service`, `AssembledRuntime::stop_token`, `AssembledRuntime::request_stop` |
| `crates/rtt-runtime/src/lib.rs` | 1 | `rtt_runtime::default_data_dir` |
| `crates/rtt-runtime/src/logging.rs` | 1 | `RotatingFileWriter::path` |
| `crates/rtt-runtime/src/panic_guard.rs` | 1 | `GuardedThread::name` |
| `crates/rtt-runtime/src/runtime.rs` | 1 | `AppRuntime::request_stop` |
| `crates/rtt-session/src/config.rs` | 1 | `config::resolve_default_sessions_dir` |
| `crates/rtt-session/src/controller.rs` | 1 | `SessionController::startup_notice` |
| `crates/rtt-session/src/settings.rs` | 9 | `SettingsController::shared_prices`, `notes_settings`, `destination_lister`, `review_db_lister`, `review_trigger`, `data_dir`, `key_store`, `key_source`, `llm_switch` |
| `crates/rtt-session/src/storage.rs` | 4 | `SessionManifest::cumulative_ms`, `SessionStore::sessions_dir`, `SessionStore::utc_offset`, `SessionStore::part_path` |
| `crates/rtt-session/src/testing.rs` | 9 | `FakeRecorder::set_create_stub_files`, `advance_elapsed_ms`, `set_sample_rate`, `fail_next_stop`, `FakePlayer::set_default_duration_ms`, `advance_position_ms`, `loaded_paths`, `FakeEngineGate::history`, `mic_captions_history` |
| `crates/rtt-store/src/lib.rs` | 4 | `DataStore::session_id`, `DataStore::load_config`, `DataStore::save_usage_map`, `DataStore::save_live_range` |

- 모든 대상 함수는 삭제 전 `git grep -n -w <이름> -- crates`로 참조가 없음을 확인했다(`rg` 미설치 환경이라 `git grep` 사용).
- 각 함수의 doc 주석과 속성(`#[must_use]` 등)을 함께 삭제했고, 빈 `impl` 블록은 발생하지 않았다.

## 2. C-2와 C-3에서 고친 줄 목록

### C-2 재수출 정리 (3건)

- `crates/rtt-captions/src/source.rs:16`: `pub use crate::locale_reg::{current_caption_locale, installed_caption_locales};` → `pub use crate::locale_reg::installed_caption_locales;` (`installed_caption_locales` 유지)
- `crates/rtt-captions/src/lib.rs:31-36`: `pub use locale_reg::{ ... }`에서 `current_caption_locale` 제거 (`current_caption_locale_with` 등 나머지 유지, rustfmt 재줄바꿈)
- `crates/rtt-session/src/lib.rs:18-23`: `pub use config::{ ... }`에서 `resolve_default_sessions_dir` 제거 (`default_sessions_dir` 등 나머지 유지, rustfmt 재줄바꿈)

### C-3 연쇄 정리 (부록 B.2 — 2건)

- `crates/rtt-store/src/lib.rs:13`: `use std::collections::BTreeMap;` 제거
- `crates/rtt-audio/src/encoder.rs:59`, `:162`: `StreamingFlacWriter<W>`의 `sample_rate: u32,` 필드 정의(:59)와 `StreamingFlacWriter::new` 내부 초기화 `sample_rate,`(:162) 제거 (`new` 시그니처와 `AudioFileWriter::sample_rate` 필드는 유지)

## 3. `git diff --stat main` (코드 커밋 `de1fb3a` 기준)

```text
 crates/rtt-audio/src/encoder.rs       | 15 --------
 crates/rtt-audio/src/meter.rs         | 24 -------------
 crates/rtt-audio/src/ring.rs          | 12 -------
 crates/rtt-audio/src/timing.rs        |  6 ----
 crates/rtt-captions/src/lib.rs        |  7 ++--
 crates/rtt-captions/src/locale_reg.rs |  7 ----
 crates/rtt-captions/src/source.rs     |  2 +-
 crates/rtt-captions/src/uia.rs        | 22 ------------
 crates/rtt-notes/src/lib.rs           | 17 ---------
 crates/rtt-notes/src/review.rs        | 18 ----------
 crates/rtt-pipeline/src/cost.rs       |  6 ----
 crates/rtt-pipeline/src/engine.rs     |  7 ----
 crates/rtt-pipeline/src/runtime.rs    | 12 -------
 crates/rtt-runtime/src/assembly.rs    | 19 ----------
 crates/rtt-runtime/src/lib.rs         |  6 ----
 crates/rtt-runtime/src/logging.rs     |  6 ----
 crates/rtt-runtime/src/panic_guard.rs |  6 ----
 crates/rtt-runtime/src/runtime.rs     |  5 ---
 crates/rtt-session/src/config.rs      |  7 ----
 crates/rtt-session/src/controller.rs  |  6 ----
 crates/rtt-session/src/lib.rs         |  7 ++--
 crates/rtt-session/src/settings.rs    | 54 -----------------------------
 crates/rtt-session/src/storage.rs     | 33 ------------------
 crates/rtt-session/src/testing.rs     | 65 -----------------------------------
 crates/rtt-store/src/lib.rs           | 25 --------------
 25 files changed, 7 insertions(+), 387 deletions(-)
```

- 코드 diff에서 추가된 7줄은 전부 `pub use` 문(C-2 3개 파일의 rustfmt 재감싸기)이다.

## 4. check 결과와 테스트 수

- 실행 명령: `.\scripts\check.ps1` (worktree `C:\Users\user\source\RTT\.worktrees\dc2`)
  - `cargo fmt --check`: PASS
  - `cargo clippy --workspace --all-targets -- -D warnings`: PASS (경고 0, 오류 0)
  - `cargo test --workspace`: PASS (`848 passed, 0 failed, 17 ignored`; `check.ps1` 로그의 `test result: ok.` 행 합산)
  - `node scripts/sync-version.mjs --check`: PASS (`0.11.0`)
  - `node scripts/check-hangul.mjs`: PASS (`no Hangul in 165 files`)
  - `node scripts/check-deps.mjs`: PASS (`rtt-tui normal rtt-* deps OK`)
  - 최종 출력: `ALL CHECKS PASSED`
- 테스트 목록 수 측정: `cargo test --workspace -q -- --list | Select-String ': test$' | Measure-Object`
  - 결과: **865개** (계획서 C-5 기준 865개와 일치)

## 5. 지우지 않고 보고한 항목

- 없음. 부록 A.2의 53개 모두 호출자가 없음을 확인해 삭제했고, 부록 B.2 외 경고나 오류는 발생하지 않았다.
