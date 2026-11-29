# 죽은 함수 87개 지우기 (deadcode)

기준: main `bb079a6`. 판정 근거: `C:\Users\user\Downloads\repo-atlas-defect-report-2026-11-29.md` 3장, 부록 C.

## 1. 확인한 사실

- 판정 방법: 후보 함수에 `#[cfg(any())]`를 붙여 없앤 뒤 `cargo check`가 참조 오류를 내는 것만 되살렸다. 87개는 제품, 테스트, example 어느 target에서도 참조가 없다.
- 87개를 한꺼번에 없앤 dry run 결과(`bb079a6`, 2026-11-29):
  - `cargo clippy --workspace --all-targets`: 오류 0, 경고 32줄. 경고는 부록 B에 원문으로 있고, 전부 사용하지 않게 된 import와 필드 1개다.
  - `cargo test --workspace`: 848 passed, 0 failed, 17 ignored. 지금과 같다.
  - `cargo test --workspace -- --list`: 865개. 지금과 같다.
- 판정 범위:
  - Windows, 기본 feature, dev-dependency로 켜지는 `testing` feature, 모든 target(lib, bin, tests, examples).
  - doctest는 없다.
  - `cfg(not(windows))` 블록 7곳은 87개 중 어느 것도 참조하지 않는다.
  - doc 주석에서 87개를 가리키는 링크도 없다.
- 모든 crate가 `publish = false`이고 배포물은 `rtt.exe` 하나다. 외부에서 이 함수들을 쓰는 사용자는 없다.
- 87개끼리 호출하는 곳은 rtt-tui 안 3건뿐이다:
  - `render_destination_picker` → `DestinationPickerState::problems`
  - `render_review_db_picker` → `ReviewDbPickerState::problems`
  - `render_review_db_picker` → `render_review_db_rows`

  crate를 넘는 의존은 없다. 그래서 4장처럼 crate 단위로 나누면 각 브랜치가 따로 컴파일된다.

## 2. 범위

- 지우는 것: 부록 A의 87개. 함수 본문만 약 820줄이다.
  - 제품 코드 69개. 가장 큰 덩어리는 0.11 Settings 팝업 개편 뒤 남은 옛 렌더러 6개(약 420줄)다: `render_settings_tab_content`, `render_destination_picker`, `render_review_db_picker`, `render_review_db_rows`, `render_review_menu`, `render_model_picker`. 나머지는 대부분 쓰이지 않는 getter와 builder다.
  - 테스트 보조 18개: `crates/rtt-session/src/testing.rs` 9개, `crates/rtt-tui/src/fake_backend.rs` 9개.
- 이번에 하지 않는 것:
  - `#[allow(dead_code)]` 3곳: `crates/rtt-tui/src/keymap.rs:18`, `crates/rtt-tui/src/chrome/ctx.rs:16`, `crates/rtt-captions/src/mic_menu.rs:65`.
  - `crates/rtt-pipeline/src/notes.rs:942`의 `#[cfg_attr(not(test), allow(dead_code))]`.
  - 테스트에서만 쓰이는 제품 함수 159개.
  - 타입, 상수, trait method 수준의 죽은 코드. 이번 판정은 함수만 다뤘다.
  - `docs/` 아래 과거 계획서에 남은 함수 이름.
- 동작, 화면, 문구, 저장 형식은 바뀌지 않는다.

## 3. 계약

- **C-1 지우는 단위**
  - 함수 정의 전체를 지운다. 위에 붙은 doc 주석과 속성(`#[must_use]` 등)도 함께 지운다.
  - 부록의 줄 번호는 `bb079a6` 기준이다. 함수는 이름과 파일로 찾는다.
  - 지우기 전에 `rg -n -w <이름> crates`로 한 번 더 확인한다. 정의, 재수출(C-2), 다른 타입의 같은 이름 말고 호출이 보이면 그 함수는 지우지 않고 질문 보고한다.
  - 함수를 지워서 비게 된 `impl` 블록은 블록째 지운다.
- **C-2 재수출 정리**
  - 지운 이름을 `pub use` 목록에서 뺀다. 고칠 곳은 지시서에 적힌 곳뿐이다.
  - 목록에 남은 이름은 그대로 둔다.
- **C-3 연쇄 정리**
  - 부록 B의 경고가 전부다. 사용하지 않게 된 import를 지운다.
  - 필드 1개를 지운다: `StreamingFlacWriter`의 `sample_rate` 필드(`crates/rtt-audio/src/encoder.rs:59`)와 그 초기화 `sample_rate,`(같은 파일 :162).
  - `StreamingFlacWriter::new(writer, sample_rate, channels)`의 시그니처는 그대로다. 인자는 `StreamInfo::new`에 계속 쓰인다.
- **C-4 금지**
  - 다음 항목은 지우지도 고치지도 않는다:
    - 부록 A, C-2, C-3 밖의 함수, 타입, 필드, 상수, import.
    - 남는 함수의 본문.
  - `#[allow(...)]`나 `#[expect(...)]`를 추가하지 않는다. 이름에 `_`를 붙이지 않는다. `pub`을 `pub(crate)`로 바꾸지 않는다.
  - 다음 경로는 손대지 않는다. 자기 보고서는 예외다.
    - `tests/`, `examples/`, `#[cfg(test)] mod`
    - `Cargo.toml`, `Cargo.lock`, `scripts/`, `docs/`, README
  - 부록 B에 없는 경고나 오류가 나오면 고치지 않는다. 원문을 붙여 질문 보고한다.
  - 다음은 하지 않는다: 실제 장치·라이브 캡션·LLM·노트 CLI 호출, 창 띄우기, push, `npm publish`, `npm login`.
- **C-5 완료 조건**
  - `scripts\check.ps1`가 통과한다(fmt, clippy `-D warnings`, test, sync-version, check-hangul, check-deps).
  - `cargo test --workspace -q -- --list`의 `: test` 줄이 865개다.
  - diff에서 추가된 줄은 rustfmt가 다시 감싼 `use` 문뿐이다.
- **C-6 보고서** `reports/WN-deadcode.md`에 다음을 쓴다:
  - 파일별로 지운 함수 수.
  - C-2와 C-3에서 고친 줄 목록.
  - `git diff --stat main`.
  - check 결과와 테스트 수.
  - 지우지 않고 보고한 항목.

## 4. 소유와 진행

| 작업자 | worktree / 브랜치 | 소유 | 대상 |
|---|---|---|---|
| W1 | `.worktrees\dc1` / `rtt/w1-deadcode` | `crates/rtt-tui/src` | 부록 A.1: 34개, 16개 파일 |
| W2 | `.worktrees\dc2` / `rtt/w2-deadcode` | `crates/{rtt-audio, rtt-captions, rtt-notes, rtt-pipeline, rtt-runtime, rtt-session, rtt-store}/src` | 부록 A.2: 53개, 22개 파일 |

두 작업자는 같은 main에서 동시에 시작한다. 고치는 파일이 겹치지 않으므로 합칠 때 충돌이 없다.

`.worktrees\w2`는 지난 세션이 남긴 폴더라서 쓰지 않는다.

진행 순서:

1. 오케스트레이터: 이 계획과 지시서 두 개를 main에 커밋한다. 그다음 W1과 W2를 시작한다.
2. 작업자: 완료 보고를 보낸다. 막히면 질문 보고를 보낸다.
3. 오케스트레이터: 브랜치마다 5장의 V-1~V-3을 확인한 뒤 main에 합친다.
4. 합친 뒤 오케스트레이터가 V-4를 확인한다. 그다음 worktree와 빌드 출력을 지운다.
5. 버전: 동작 변화가 없으므로 따로 릴리스하지 않고 다음 릴리스에 포함한다.

## 5. 오케스트레이터 검증

- **V-1** 지워진 함수 집합이 부록 A의 해당 목록과 이름과 파일 기준으로 정확히 같다. `main`과 브랜치의 함수 목록을 비교한다.
- **V-2** diff에서 추가된 줄이 모두 `use` 문 안에 있다. 지운 줄은 다음 중 하나다: 부록 A 함수의 본문·doc 주석·속성, 빈 `impl` 블록, C-2/C-3 줄.
- **V-3** `scripts\check.ps1`가 통과하고, `cargo test -- --list`의 테스트 이름 865개가 `bb079a6`와 같다.
- **V-4** 두 브랜치를 합친 main에서 다음을 확인한다:
  - `scripts\check.ps1`
  - release build
  - `scripts\check-imports.ps1 -ExePath <exe>`에서 DLL 15개
  - `scripts\npm-smoke.ps1` 5단계
  - lizard로 본 NLOC 변화. `docs/atlas-review.md` 12장에 기록한다.

## 부록 A. 지울 함수

줄 번호와 줄 수는 `bb079a6`의 정의 기준이다. 줄 수에 doc 주석은 들어가지 않는다.

### A.1 W1 — rtt-tui (34개)

- `crates/rtt-tui/src/explorer.rs` (3)
  - `AudioFileExplorer::supported_extensions` :94 (4줄)
  - `AudioFileExplorer::drives` :106 (4줄)
  - `AudioFileExplorer::error_message` :191 (4줄)
- `crates/rtt-tui/src/fake_backend.rs` (9)
  - `FakeSessionBackend::empty` :81 (16줄)
  - `FakeSessionBackend::with_languages` :256 (12줄)
  - `FakeSettingsBackend::with_models` :1129 (6줄)
  - `FakeSettingsBackend::set_list_error` :1143 (3줄)
  - `FakeSettingsBackend::set_probe_error` :1148 (3줄)
  - `FakeSettingsBackend::set_apply_error` :1153 (3줄)
  - `FakeSettingsBackend::set_review_db_error` :1189 (3줄)
  - `FakeSettingsBackend::set_save_notes_error` :1194 (3줄)
  - `FakeFirstRunCaptions::start_counter` :1543 (4줄)
- `crates/rtt-tui/src/onboarding.rs` (3)
  - `OnboardingState::theme` :573 (4줄)
  - `OnboardingState::throbber_state_mut` :605 (3줄)
  - `OnboardingState::mouse_enabled` :622 (4줄)
- `crates/rtt-tui/src/runner.rs` (1)
  - `runner::run_tui_loop` :306 (12줄)
- `crates/rtt-tui/src/screens/live/mod.rs` (2)
  - `TuiState::say_pane_enabled` :487 (4줄)
  - `TuiState::copied_until` :953 (4줄)
- `crates/rtt-tui/src/screens/sessions/mod.rs` (1)
  - `TuiState::last_open_dir` :109 (4줄)
- `crates/rtt-tui/src/screens/settings/destination_picker.rs` (2)
  - `DestinationPickerState::problems` :107 (4줄)
  - `destination_picker::render_destination_picker` :264 (129줄)
- `crates/rtt-tui/src/screens/settings/dropdown.rs` (1)
  - `SettingsDropdownState::kind` :673 (4줄)
- `crates/rtt-tui/src/screens/settings/mod.rs` (1)
  - `SettingsTabState::captures_all_keys` :291 (4줄)
- `crates/rtt-tui/src/screens/settings/model_picker.rs` (2)
  - `ModelPickerState::purpose` :219 (4줄)
  - `model_picker::render_model_picker` :678 (19줄)
- `crates/rtt-tui/src/screens/settings/render.rs` (1)
  - `render::render_settings_tab_content` :354 (47줄)
- `crates/rtt-tui/src/screens/settings/review_db_picker.rs` (4)
  - `ReviewDbPickerState::problems` :124 (4줄)
  - `ReviewDbPickerState::enable_after_select` :142 (4줄)
  - `review_db_picker::render_review_db_picker` :332 (99줄)
  - `review_db_picker::render_review_db_rows` :432 (74줄)
- `crates/rtt-tui/src/screens/settings/review_menu.rs` (1)
  - `review_menu::render_review_menu` :202 (54줄)
- `crates/rtt-tui/src/selection.rs` (1)
  - `Selection::line_count` :79 (5줄)
- `crates/rtt-tui/src/state/mod.rs` (1)
  - `TuiState::throbber_state_mut` :951 (3줄)
- `crates/rtt-tui/src/terminal.rs` (1)
  - `TerminalGuard<O>::mouse_capture_enabled` :126 (4줄)

### A.2 W2 — 나머지 crate (53개)

- `crates/rtt-audio/src/encoder.rs` (2)
  - `StreamingFlacWriter<W>::frames_written` :319 (5줄)
  - `StreamingFlacWriter<W>::sample_rate` :326 (4줄)
- `crates/rtt-audio/src/meter.rs` (2)
  - `WasapiActivityMeter::with_frame_observer` :138 (11줄)
  - `WasapiActivityMeter::device_format` :151 (9줄)
- `crates/rtt-audio/src/ring.rs` (2)
  - `AudioRingConsumer::total_dropped_frames` :153 (4줄)
  - `AudioRingConsumer::is_abandoned` :159 (4줄)
- `crates/rtt-audio/src/timing.rs` (1)
  - `SilencePadder::written_frames` :128 (4줄)
- `crates/rtt-captions/src/locale_reg.rs` (1)
  - `locale_reg::current_caption_locale` :407 (4줄)
- `crates/rtt-captions/src/uia.rs` (1)
  - `UiaCaptionReader::read_ready_guidance` :243 (17줄)
- `crates/rtt-notes/src/lib.rs` (2)
  - `NotesService::review_poll_s` :212 (4줄)
  - `NotesService::review_queue` :218 (9줄)
- `crates/rtt-notes/src/review.rs` (3)
  - `ReviewQueue::runner` :424 (4줄)
  - `ReviewQueue::settings` :436 (4줄)
  - `ReviewQueue::path_override` :442 (4줄)
- `crates/rtt-pipeline/src/cost.rs` (1)
  - `CostMeter::shared_prices` :80 (4줄)
- `crates/rtt-pipeline/src/engine.rs` (1)
  - `PipelineEngine::with_saved_dir` :760 (5줄)
- `crates/rtt-pipeline/src/runtime.rs` (2)
  - `PipelineDriver<S>::spawner` :804 (4줄)
  - `PipelineDriver<S>::shutdown_requested` :816 (4줄)
- `crates/rtt-runtime/src/assembly.rs` (3)
  - `AssembledRuntime::notes_service` :349 (4줄)
  - `AssembledRuntime::stop_token` :373 (4줄)
  - `AssembledRuntime::request_stop` :378 (5줄)
- `crates/rtt-runtime/src/lib.rs` (1)
  - `rtt_runtime::default_data_dir` :81 (4줄)
- `crates/rtt-runtime/src/logging.rs` (1)
  - `RotatingFileWriter::path` :75 (4줄)
- `crates/rtt-runtime/src/panic_guard.rs` (1)
  - `GuardedThread::name` :33 (4줄)
- `crates/rtt-runtime/src/runtime.rs` (1)
  - `AppRuntime::request_stop` :112 (3줄)
- `crates/rtt-session/src/config.rs` (1)
  - `config::resolve_default_sessions_dir` :177 (5줄)
- `crates/rtt-session/src/controller.rs` (1)
  - `SessionController::startup_notice` :410 (4줄)
- `crates/rtt-session/src/settings.rs` (9)
  - `SettingsController::shared_prices` :317 (4줄)
  - `SettingsController::notes_settings` :339 (4줄)
  - `SettingsController::destination_lister` :345 (4줄)
  - `SettingsController::review_db_lister` :359 (4줄)
  - `SettingsController::review_trigger` :373 (4줄)
  - `SettingsController::data_dir` :416 (4줄)
  - `SettingsController::key_store` :422 (4줄)
  - `SettingsController::key_source` :428 (4줄)
  - `SettingsController::llm_switch` :434 (4줄)
- `crates/rtt-session/src/storage.rs` (4)
  - `SessionManifest::cumulative_ms` :54 (10줄)
  - `SessionStore::sessions_dir` :253 (4줄)
  - `SessionStore::utc_offset` :259 (4줄)
  - `SessionStore::part_path` :310 (7줄)
- `crates/rtt-session/src/testing.rs` (9)
  - `FakeRecorder::set_create_stub_files` :79 (3줄)
  - `FakeRecorder::advance_elapsed_ms` :97 (4줄)
  - `FakeRecorder::set_sample_rate` :108 (3줄)
  - `FakeRecorder::fail_next_stop` :118 (3줄)
  - `FakePlayer::set_default_duration_ms` :318 (3줄)
  - `FakePlayer::advance_position_ms` :343 (13줄)
  - `FakePlayer::loaded_paths` :391 (4줄)
  - `FakeEngineGate::history` :628 (7줄)
  - `FakeEngineGate::mic_captions_history` :637 (7줄)
- `crates/rtt-store/src/lib.rs` (4)
  - `DataStore::session_id` :213 (4줄)
  - `DataStore::load_config` :219 (4줄)
  - `DataStore::save_usage_map` :235 (3줄)
  - `DataStore::save_live_range` :361 (5줄)

## 부록 B. dry run 경고 원문

87개를 없앤 뒤 `cargo clippy --workspace --all-targets --message-format short`가 낸 경고다. 같은 경고가 lib과 lib test에서 한 번씩 나와 두 줄로 보이는 것도 있다.

### B.1 W1 (rtt-tui)

```
crates\rtt-tui\src\screens\sessions\mod.rs:9:17: warning: unused import: `Path`
crates\rtt-tui\src\screens\settings\destination_picker.rs:3:5: warning: unused import: `ratatui::buffer::Buffer`
crates\rtt-tui\src\screens\settings\destination_picker.rs:5:5: warning: unused import: `ratatui::layout::Rect`
crates\rtt-tui\src\screens\settings\destination_picker.rs:6:24: warning: unused imports: `ScrollbarOrientation`, `ScrollbarState`, and `Scrollbar`
crates\rtt-tui\src\screens\settings\destination_picker.rs:9:5: warning: unused import: `crate::chrome::SCROLLBAR_THUMB_SYMBOL`
crates\rtt-tui\src\screens\settings\destination_picker.rs:10:18: warning: unused imports: `HitMap`, `HitTarget`, and `ScrollTarget`
crates\rtt-tui\src\screens\settings\destination_picker.rs:14:40: warning: unused imports: `StyledSpanLine` and `render_settings_subview_hints`
crates\rtt-tui\src\screens\settings\destination_picker.rs:15:5: warning: unused import: `crate::theme::Theme`
crates\rtt-tui\src\screens\settings\destination_picker.rs:16:19: warning: unused imports: `render_span_line_clipped`, `truncate_to_width`, and `wrap_text`
crates\rtt-tui\src\screens\settings\model_picker.rs:3:5: warning: unused import: `std::time::Instant`
crates\rtt-tui\src\screens\settings\model_picker.rs:11:5: warning: unused import: `throbber_widgets_tui::ThrobberState`
crates\rtt-tui\src\screens\settings\model_picker.rs:15:18: warning: unused import: `HitMap`
crates\rtt-tui\src\screens\settings\review_db_picker.rs:3:5: warning: unused import: `ratatui::buffer::Buffer`
crates\rtt-tui\src\screens\settings\review_db_picker.rs:5:5: warning: unused import: `ratatui::layout::Rect`
crates\rtt-tui\src\screens\settings\review_db_picker.rs:6:24: warning: unused imports: `ScrollbarOrientation`, `ScrollbarState`, and `Scrollbar`
crates\rtt-tui\src\screens\settings\review_db_picker.rs:9:5: warning: unused import: `crate::chrome::SCROLLBAR_THUMB_SYMBOL`
crates\rtt-tui\src\screens\settings\review_db_picker.rs:10:18: warning: unused imports: `HitMap`, `HitTarget`, and `ScrollTarget`
crates\rtt-tui\src\screens\settings\review_db_picker.rs:14:40: warning: unused imports: `StyledSpanLine` and `render_settings_subview_hints`
crates\rtt-tui\src\screens\settings\review_db_picker.rs:16:5: warning: unused import: `crate::theme::Theme`
crates\rtt-tui\src\screens\settings\review_db_picker.rs:17:19: warning: unused imports: `render_span_line_clipped`, `truncate_to_width`, and `wrap_text`
crates\rtt-tui\src\screens\settings\review_menu.rs:3:5: warning: unused import: `ratatui::buffer::Buffer`
crates\rtt-tui\src\screens\settings\review_menu.rs:5:5: warning: unused import: `ratatui::layout::Rect`
crates\rtt-tui\src\screens\settings\review_menu.rs:8:18: warning: unused imports: `HitMap` and `HitTarget`
crates\rtt-tui\src\screens\settings\review_menu.rs:12:40: warning: unused imports: `StyledSpanLine` and `render_settings_subview_hints`
crates\rtt-tui\src\screens\settings\review_menu.rs:14:5: warning: unused import: `crate::theme::Theme`
crates\rtt-tui\src\screens\settings\review_menu.rs:15:19: warning: unused imports: `render_span_line_clipped` and `truncate_to_width`
crates\rtt-tui\src\screens\settings\review_db_picker.rs:6:73: warning: unused import: `StatefulWidget`
crates\rtt-tui\src\screens\settings\destination_picker.rs:6:73: warning: unused import: `StatefulWidget`
crates\rtt-tui\src\screens\settings\destination_picker.rs:6:24: warning: unused imports: `ScrollbarOrientation`, `ScrollbarState`, `Scrollbar`, and `StatefulWidget`
crates\rtt-tui\src\screens\settings\review_db_picker.rs:6:24: warning: unused imports: `ScrollbarOrientation`, `ScrollbarState`, `Scrollbar`, and `StatefulWidget`
```

### B.2 W2

```
crates\rtt-store\src\lib.rs:13:5: warning: unused import: `std::collections::BTreeMap`
crates\rtt-audio\src\encoder.rs:59:5: warning: field `sample_rate` is never read
```
