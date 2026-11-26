# W7 Report — LANG-M0 (창 버전 제거, 실행 파일 `rtt` 개명, 3장 계약, 3.4 자리·배선)

## 0. M1 작업자용 배선·시그니처 변경 요약 (`lang-plan` 3.4)

M1(W7·W9·W6 병렬)에서는 아래 배선과 시그니처를 그대로 사용한다.

- **`AssembledRuntime::start_gated` (`crates/rtt-runtime/src/assembly.rs`)**:
  - 외부 시그니처는 그대로 유지:
    `pub fn start_gated(cfg: AssemblyConfig, make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send>, ui_sink: Arc<dyn UiSink>, gate: Arc<SharedEngineGate>) -> io::Result<(Self, UiCommandSink)>`
  - 내부에서 `PipelineDeps::production(...).with_languages(gate.language_view())`로 `gate.language_view()`를 `PipelineDeps.languages`에 연결함.
  - 창 전용 경로 `AssembledRuntime::start`는 제거됨.
- **`PipelineDeps` (`crates/rtt-pipeline/src/runtime.rs`)**:
  - 필드 추가: `pub languages: Arc<dyn LanguageView>` (`PipelineDeps::production` 기본값: `Arc::new(FixedLanguages(LanguageSettings::default()))`).
  - 빌더 추가: `pub fn with_languages(mut self, languages: Arc<dyn LanguageView>) -> Self`.
  - `spawn_pipeline_with_speaker`와 `PipelineDriver::new_with_speaker`가 `deps.languages`를 `PipelineEngine::with_languages`로 전달함.
- **`SessionControllerConfig` (`crates/rtt-session/src/controller.rs`)**:
  - 필드 추가:
    - `pub installed_caption_locales: Vec<CaptionLocale>` (`new`·`from_tui_config`에서는 빈 `Vec`, 러너가 채움)
    - `pub target_language: Lang` (`new`: `Lang::Ko`, `from_tui_config`: `tui.target_language`)
- **러너 (`crates/rtt-tui/src/runner.rs`, `crates/rtt-tui/src/main.rs`)**:
  - `prepare_tui_session_with_deps`: `ctrl_cfg.installed_caption_locales = rtt_captions::installed_caption_locales();` 연결.
  - `run_tui_app`의 `make_caption_source` 클로저 시그니처에 `Arc<CaptionLocaleSwitch>` 추가:
    `make_caption_source: impl Fn(&Config, Arc<dyn Clock>, Arc<MicCaptionsSwitch>, Arc<CaptionLocaleSwitch>) -> Box<dyn CaptionSource> + Send + 'static`
  - `run_tui_app` 내부에서 `prepared.gate.locale_switch()`를 `make_caption_source`에 전달하고, `crates/rtt-tui/src/main.rs`에서 `LiveCaptionsSource::from_config(config).with_clock(clock).with_mic_switch(mic_switch).with_locale_switch(locale_switch)`로 연결함.
- **`SharedEngineGate` (`crates/rtt-runtime/src/gate.rs`)**:
  - 추가 메서드: `pub fn language_view(&self) -> Arc<dyn LanguageView>` (M0: 고정 영어→한국어), `pub fn locale_switch(&self) -> Arc<CaptionLocaleSwitch>`.
- **`rtt-captions` (`crates/rtt-captions/src/lib.rs`, `src/source.rs`)**:
  - 추가 항목: `pub fn current_caption_locale() -> Option<CaptionLocale>` (M0: `Some(EnUs)`), `pub fn installed_caption_locales() -> Vec<CaptionLocale>` (M0: `vec![EnUs]`), `LiveCaptionsSource::with_locale_switch(self, Arc<CaptionLocaleSwitch>) -> Self` (M0: 저장만).

---

## 1. 변경 요약

### 1.1 창 버전 제거와 실행 파일 이름 `rtt` (4.1 R-1~R-8)
- **삭제한 crate (R-1)**: `crates/rtt-ui`, `crates/rtt-app`. 루트 `Cargo.toml`에서 `slint`, `slint-build`, `rtt-ui`, `rtt-app` 의존성 제거, `Cargo.lock` 갱신.
- **`rtt-runtime` 창 전용 경로 정리 (R-2)**:
  - `AssembledRuntime::start` 삭제 (`gate` 필드를 `Option<Arc<SharedEngineGate>>`에서 `Arc<SharedEngineGate>`로 단순화).
  - `single_instance::{focus_existing_window, DEFAULT_WINDOW_TITLE}` 삭제 및 `crates/rtt-runtime/Cargo.toml`에서 `Win32_UI_WindowsAndMessaging` feature 제거.
  - 공통 동작 테스트를 `AssembledRuntime::start_gated`로 이전:
    - `crates/rtt-runtime/tests/assembly_tests.rs` 3건 전부 이전.
    - `crates/rtt-tui/tests/integration_tests.rs`: `replay_source_and_fake_translator_through_assembled_runtime_render_expected_tui_screen` 이전, `a1_start_gated_loads_zero_history_while_start_loads_existing_history`에서 창 경로 후반부 제거(`start_gated` 검증 유지).
- **`rtt-uicommon` 정리 (R-3)**:
  - crate 유지. 창 버전 전용이던 `format::REPLY_BUTTON_TEXT`, `format::format_reply_button` 삭제.
- **문서 이동 및 주석 정리 (R-4, R-5)**:
  - `git mv`로 `DESIGN.md`, `PRODUCT.md`, `docs/ui-improvement-plan.md`, `docs/reference/ui-r4/`를 `docs/archive/gui/` 아래로 이동.
  - `docs/implementation-plan.md` 맨 위에 창 버전 제거 안내 단락 추가.
  - `Speaker`, `LogEntry.speaker`, `rtt-uicommon`, `rtt-runtime`, `rtt-pipeline`, `rtt-testkit`, `rtt-tui`의 `window app`/`rtt-ui`/`rtt-app` 언급 주석 정리.
- **유지한 이름 (R-6)**: 로그 target(`rtt_app::*`, `rtt_tui`), 단일 실행 잠금(`Local\RTT_SingleInstance_Mutex_v1`), 데이터 폴더(`%LOCALAPPDATA%\RTT`) 변경 없음.
- **실행 파일 이름 `rtt` (R-8)**:
  - `crates/rtt-tui/Cargo.toml`: `[[bin]] name = "rtt"` (패키지명 `rtt-tui` 유지).
  - `cli.rs`, `theme.rs`, `main.rs`, `terminal.rs`, `README.md`의 명령·사용법·오류 문구·문서 주석을 `rtt`로 변경, `main.rs`의 창 버전 잠금 공유 설명 제거.
  - `crates/rtt-tui/tests/integration_tests.rs`: `CARGO_BIN_EXE_rtt-tui` → `CARGO_BIN_EXE_rtt`.

### 1.2 바뀐 계약 목록 (3.1~3.3)
- **`crates/rtt-core` (`CONTRACT_VERSION`: 3 → 4, 3.1)**:
  - 새 모듈 `lang.rs` 및 루트 재수출: `Lang`(14개, `ALL`, `code`, `from_code`, `english_name`, `label`, `style_hint`, `dense`), `CaptionLocale`(21개, `ALL`, `tag`, `from_tag`, `lang`, `label`), `LanguageSettings`(`heard`, `target`, `same_language`, `Default = En → Ko`), `LanguageView: Send + Sync`, `FixedLanguages`.
  - `llm.rs`: `TranslateRequest.{source: Option<Lang>, target: Lang}`, `ReplyRequest.{conversation: Option<Lang>, gloss: Lang}`, `ReplyPair.{text: String, gloss: Option<String>}`, `ReplySet.{target_text: String, target_gloss: Option<String>}`, `ContextPair` 주석 일반화.
  - `ui.rs`: `LogEntry.lang: Option<Lang>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`), `source`/`translation`/`speaker` 주석 일반화. `UiCommand`·`UiUpdate` 변경 없음.
- **`crates/rtt-session-core` (`SESSION_CONTRACT_VERSION`: 2 → 3, 3.2)**:
  - 신규 타입: `CaptionLocaleState`, `CaptionLocaleSwitch`(`new`, `request`, `desired`, `set_state`, `state`), `LanguageStatus`.
  - `SessionCommand::{SetCaptionLocale(CaptionLocale), SetTarget(Lang)}`, `SessionUpdate::Languages(LanguageStatus)` (`SessionBackend::snapshot()`에 포함).
  - `EngineGate::{request_caption_locale, caption_locale_state, set_target_language, target_language}`.
  - `TranscriptLine.lang: Option<Lang>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`).
- **`crates/rtt-session` (3.3)**:
  - `TuiConfig.target_language: Lang` (기본 `Ko`, 잘못된 값 시 기본값 + 알림).
  - `SessionControllerConfig.{installed_caption_locales, target_language}`.
  - `SessionController::snapshot()`에 `SessionUpdate::Languages` 포함, `SetCaptionLocale`/`SetTarget`은 M0 no-op, `FakeEngineGate`에 4개 메서드 구현.

### 1.3 기계적 보충 (3.4)
- `rtt-llm`: `parse_reply`와 테스트를 `target_text`/`target_gloss`/`text`/`gloss` 및 새 요청 필드에 맞게 수정(프롬프트는 M1).
- `rtt-pipeline`, `rtt-store`, `rtt-testkit`, `rtt-uicommon`, `rtt-tui`(및 `examples/tui-demo.rs`): 새 필드명 보충, `SessionUpdate::Languages` 무시 arm, `NoopSessionBackend`/`FakeSessionBackend` `snapshot()`에 `Languages` 포함. 동작은 영어→한국어 그대로 유지.

---

## 2. 규칙 / 계약 ↔ 테스트 표 및 테스트 수 변화

### 2.1 신규·변경 테스트
| 항목 | 테스트 이름 | 결과 |
|---|---|---|
| K-1 `Lang`(14)·`CaptionLocale`(21) 왕복(serde 포함), `from_code("ZH_hans")`, `lang()` 포함 | `rtt_core::lang::tests::k1_lang_and_caption_locale_roundtrip_and_invariants` | 통과 |
| K-2 `lang` 없는 옛 `LogEntry` JSON 읽기 및 `Some` 왕복 | `rtt_core::tests::k2_log_entry_reads_legacy_json_without_lang_and_roundtrips_with_lang` | 통과 |
| K-2 `lang` 없는 옛 `TranscriptLine` JSON 읽기 및 `Some` 왕복 | `rtt_session_core::tests::k2_transcript_line_reads_legacy_json_without_lang_and_roundtrips_with_lang` | 통과 |
| 3.1 `CONTRACT_VERSION == 4` | `rtt_core::tests::contract_version_is_four_and_speaker_and_clear_live_roundtrip` | 통과 |
| 3.2 `SESSION_CONTRACT_VERSION == 3`, `CaptionLocaleSwitch` 왕복 | `rtt_session_core::tests::defaults_match_contract`, `rtt_session_core::tests::caption_locale_switch_roundtrip` | 통과 |
| R-8 `CARGO_BIN_EXE_rtt` 실행 파일 검증 | `non_tty_stdout_exits_with_code_one_without_entering_tui`, `invalid_theme_flag_exits_with_code_one_and_error_line`, `u10_invalid_mode_and_missing_play_file_exit_with_code_one` | 통과 |

### 2.2 테스트 수 변화 (R-7)
- **이전 (`72e8be8`)**: 총 **382**개 (실행 373, ignored 9)
- **이후**: 총 **378**개 (실행 369 전부 통과, ignored 9) — 순변화 **-4** (-8 삭제, +4 추가)
- **지운 테스트 (8개)**:
  - `rtt-ui` (crate 삭제, 6개):
    1. `bridge::tests::accepts_concurrent_sends_from_multiple_threads`
    2. `bridge::tests::buffers_before_attach_and_coalesces_wakeups`
    3. `chrome::tests::converts_rgb_to_win32_bgr_colorref`
    4. `window_state::tests::round_trips_window_state_and_survives_corrupt_json`
    5. `window_state::tests::sanitizes_invalid_dimensions_and_split_ratio`
    6. `window_state::tests::validates_on_screen_and_rejects_off_screen_positions`
  - `rtt-runtime` (창 전용 `focus_existing_window` 삭제, 1개):
    7. `single_instance::tests::focus_existing_window_returns_false_for_unknown_title`
  - `rtt-uicommon` (창 전용 `format_reply_button` 삭제, 1개):
    8. `format::tests::formats_button_without_hotkey_hint`
- **추가한 테스트 (4개)**:
  1. `rtt_core::lang::tests::k1_lang_and_caption_locale_roundtrip_and_invariants`
  2. `rtt_core::tests::k2_log_entry_reads_legacy_json_without_lang_and_roundtrips_with_lang`
  3. `rtt_session_core::tests::k2_transcript_line_reads_legacy_json_without_lang_and_roundtrips_with_lang`
  4. `rtt_session_core::tests::caption_locale_switch_roundtrip`

---

## 3. 실행한 명령과 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w7\target`
- `cargo fmt` → 종료 코드 0
- `.\scripts\check.ps1`:
  - `cargo fmt --check` → 통과
  - `cargo clippy --workspace --all-targets -- -D warnings` → 통과 (경고 0)
  - `cargo test --workspace` → **369 passed, 0 failed, 9 ignored** (`ALL CHECKS PASSED`)
- `cargo build --release -p rtt-tui` → 통과 (42.01s)
  - 산출물 확인: `target\release\rtt.exe` (8,206,848 bytes) 생성, `rtt-tui.exe` 미생성.
- 실제 OpenAI 호출, 라이브 캡션/마이크/스피커 실행, 창 표시: **0회**.

---

## 4. 의존성 변화

- 신규 외부 의존성 추가: **없음**.
- 제거: `Cargo.toml`에서 `slint`, `slint-build` 제거 및 `Cargo.lock`에서 관련 Slint/GUI 의존성 트리 전체 제거. `crates/rtt-runtime/Cargo.toml`에서 `Win32_UI_WindowsAndMessaging` feature 제거.

---

## 5. 미검증 항목

- **미검증**: 실제 터미널(TTY)에서 `target\release\rtt.exe` 인터랙티브 실행, 실제 라이브 캡션/오디오 장치/OpenAI API 호출 (M0 규칙상 미실행; 실제 동작 검증은 M1/M2 범위).
- **미검증**: `probes/` 디렉터리 하위 독립 프로브 크레이트(워크스페이스 `exclude` 대상, M0 범위 외).
