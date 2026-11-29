# RTT 구조 정리 1단계 계획서 (refactor-plan)

상태: 초안(2026-11-29). 기준 main `7f9dcd3`(0.7.0). 구속력 있는 명세. 근거: `docs/atlas-review.md` 3장·5장. 작업자 지시서: `docs/tasks/W1-refactor.md`, `docs/tasks/W2-refactor.md`. 커밋·보고 형식은 `docs/tasks/COMMON.md`(소유표는 이 문서 5장이 대신한다).

## 1. 목표와 범위

**동작을 하나도 바꾸지 않는** 구조 정리다. 화면, 문구, 키, 저장 형식, 설정 파일, 로그 문구, LLM 프롬프트가 전부 그대로여야 한다.

- A. 작은 정리 (atlas-review 5장): 아무도 쓰지 않는 함수 12개 삭제, 똑같은 함수 3쌍 통합, 테스트용 가짜 구현을 `testing` feature로 묶기, 화면 캡처 테스트가 버전 번호에 묶이지 않게 하기.
- B. 조립 코드를 `rtt-runtime`으로 (atlas-review 3장): 실제 장치·라이브 캡션·저장소·노트 서비스·세션 준비 코드를 `rtt-runtime`으로 옮겨, `rtt-tui`의 일반 의존을 4개 크레이트로 줄인다.

범위 밖: 화면 모듈 분리·키맵 표(atlas-review 2장, 다음 단계), 엔진·세션 거대 함수 분할(4장), 테스트에서만 쓰는 제품 함수 25개 이동, 버전 올리기·배포(9장).

## 2. 지금 구조 (확인한 사실)

- `rtt-tui` `[dependencies]`의 워크스페이스 크레이트 10개: `rtt-audio`, `rtt-captions`, `rtt-core`, `rtt-llm`, `rtt-notes`, `rtt-runtime`, `rtt-session`, `rtt-session-core`, `rtt-store`, `rtt-uicommon`.
- `rtt-runtime` `[dependencies]`: `rtt-core`, `rtt-llm`, `rtt-notes`, `rtt-pipeline`, `rtt-session-core`, `rtt-store`. `rtt-audio`·`rtt-captions`·`rtt-session`은 `rtt-runtime`에 의존하지 않으므로, `rtt-runtime`이 이들에 의존해도 순환이 생기지 않는다(`Cargo.toml` 확인).
- `rtt-tui`가 하위 크레이트를 직접 부르는 곳:
  - `main.rs`: `rtt_captions::LiveCaptionsSource`(캡션 소스 생성 클로저), `rtt_llm::KeySource`, `--merge-reviews` 블록(`rtt_store::load_config`, `rtt_notes::{ReviewStore, ReviewQueue, run_merge_reviews}`).
  - `runner.rs`: `rtt_audio::{RodioPlayer, WasapiActivityMeter, WasapiRecorder}`, `rtt_captions::installed_caption_locales`, `rtt_llm::{KeySource, KeyStore}`, `rtt_session::{load_tui_config, save_tui_config, SessionController, SessionControllerConfig, SettingsController}`. `PreparedTuiSession`, `TuiSessionDeps`, `ActivityMeterFactory`, `prepare_tui_session{,_with_deps,_with_overrides}`, `run_tui_app`의 조립 부분.
  - `onboarding.rs`: `rtt_captions::first_run`(`ConsentHelper`, `live_captions_availability`), 트레잇 `ConsentSession`·`FirstRunCaptions`, 실제 구현 `RealConsentSession`·`SystemFirstRunCaptions`.
  - `explorer.rs`: `rtt_audio::SUPPORTED_EXTENSIONS`.
  - `fake_backend.rs`: `rtt_captions::first_run`의 타입.
- 테스트 가짜 구현: `rtt-session/src/testing.rs`(805줄, `pub mod testing`), `rtt-tui/src/fake_backend.rs`(1,724줄), `rtt-tui/src/test_support.rs`(211줄). 셋 다 `pub mod`로 항상 컴파일된다. 쓰는 곳: `rtt-session/tests` 5개 파일, `rtt-tui/tests` 6개 파일, `rtt-tui` 안의 `#[cfg(test)]` 모듈들.
- 캡처 테스트: `review_ui_tests.rs`(→ `reports/W3-review-captures.md`) 등이 생성 결과를 커밋된 파일과 글자 그대로 비교한다. 캡처에 `rtt 0.7.0`이 들어 있어 버전을 올릴 때마다 깨진다.
- 워크스페이스 `resolver = "2"`: dev-dependency의 feature는 일반 빌드(`cargo build --release`)에 섞이지 않는다.

## 3. 계약

### 3.1 `testing` feature (W1)

- **T-1** `rtt-session`과 `rtt-tui`에 `[features] testing = []`를 둔다. 기본 feature에 넣지 않는다.
- **T-2** `rtt_session::testing`, `rtt_tui::fake_backend`, `rtt_tui::test_support`와 그 `pub use`는 `#[cfg(any(test, feature = "testing"))]`일 때만 존재한다. 이름·경로·내용은 바꾸지 않는다(테스트 import가 그대로 동작해야 한다).
- **T-3** 이 모듈들을 쓰는 크레이트는 `[dev-dependencies]`에서만 feature를 켠다. 자기 크레이트의 통합 테스트용으로는 자기 자신을 dev-dependency로 넣는다(`rtt-tui = { path = ".", features = ["testing"] }` 꼴). 다른 방법을 쓰려면 질문 보고.
- **T-4** `cargo build --release -p rtt-tui`는 이 모듈들을 컴파일하지 않는다(확인 방법: 9장 V-3).
- **T-5** `scripts/check.ps1`의 `cargo test` 명령은 바꾸지 않아도 전부 돌아야 한다. 바꿔야 한다면 질문 보고.

### 3.2 `rtt_runtime::app` (W2)

새 모듈 `crates/rtt-runtime/src/app.rs`(필요하면 `app/` 디렉터리). `rtt-tui`가 하위 크레이트 대신 이 모듈만 본다. 아래 이름은 고정이고, 시그니처는 지금 `rtt-tui`의 것을 그대로 옮긴다(인자를 더하거나 빼려면 질문 보고).

| 이름 | 내용 | 원래 위치 |
|---|---|---|
| `PreparedSession`, `SessionDeps`, `ActivityMeterFactory`, `SessionOverrides` | 지금의 `PreparedTuiSession`, `TuiSessionDeps`, `ActivityMeterFactory`, `TuiSessionOverrides` | `rtt-tui/runner.rs` |
| `prepare_session`, `prepare_session_with_deps`, `prepare_session_with_overrides` | 지금의 `prepare_tui_session*` | `rtt-tui/runner.rs` |
| `system_session_deps(clock) -> SessionDeps` | 실제 `WasapiRecorder` 둘, `RodioPlayer`, `WasapiActivityMeter` 팩토리 | `run_tui_app` 안 |
| `live_captions_source(config, clock, mic_switch, locale_switch) -> Box<dyn CaptionSource>` | 지금 `main.rs`의 클로저 본문 | `rtt-tui/main.rs` |
| `run_merge_reviews_cli(data_dir, out) -> io::Result<bool>` | 지금 `main.rs`의 `--merge-reviews` 블록(종료 코드 판단은 `main.rs`에 남김) | `rtt-tui/main.rs` |
| `FirstRunCaptions`, `ConsentSession`, `SystemFirstRunCaptions` | 트레잇과 실제 구현 | `rtt-tui/onboarding.rs` |
| `new_settings_controller(...)` 또는 `SettingsController` 재노출 | `run_tui_app`이 만드는 설정 컨트롤러 | `run_tui_app` 안 |
| 재노출(`pub use`) | `load_tui_config`, `save_tui_config`, `TuiConfig` 등 `rtt-tui`가 쓰는 `rtt_session` 항목, `KeySource`, `KeyStore`, `ConsentProgress`, `LiveCaptionsAvailability`, `SUPPORTED_EXTENSIONS`, `installed_caption_locales` | 하위 크레이트 |

- **A-1** `rtt-tui`의 `[dependencies]` 워크스페이스 크레이트는 `rtt-core`, `rtt-runtime`, `rtt-session-core`, `rtt-uicommon` 넷만 남는다. `[dev-dependencies]`에는 테스트가 쓰는 하위 크레이트를 둬도 된다.
- **A-2** 호환: `rtt-tui`는 옛 이름(`PreparedTuiSession`, `prepare_tui_session*`, `TuiSessionDeps`, `onboarding::FirstRunCaptions` 등)을 `pub use` 별칭으로 남겨 기존 테스트 import가 그대로 동작하게 한다. 테스트 파일은 import 줄만 고칠 수 있고 검증 내용은 바꾸지 않는다.
- **A-3** 옮긴 코드의 동작·로그 문구·오류 문구는 글자 그대로 유지한다. `run_tui_app`의 시작 순서(설정 컨트롤러 → 첫 실행 → 세션 준비 → 런타임 시작 → 화면 루프 → 종료)도 그대로다.
- **A-4** 옮긴 함수의 단위 테스트는 함께 `rtt-runtime`으로 옮긴다. `rtt-runtime`의 dev-dependency에 `rtt-session`의 `testing` feature를 켜도 된다(T-3과 같은 방식).
- **A-5** `scripts/check-deps.mjs`를 새로 만들어 `check.ps1`에 넣는다. `cargo metadata --format-version 1 --no-deps`로 `rtt-tui`의 일반 의존(kind가 null인 것) 중 `rtt-` 크레이트가 A-1 목록 밖에 있으면 이름을 출력하고 exit 1.

## 4. 작은 정리 (W1)

- **C-1 삭제(12개)**: `ActivityTimeline::latest_at`, `WasapiActivityMeter::with_frame_observer`, `WasapiActivityMeter::device_format`, `Segmenter::with_guidance_filter`, `UiaCaptionReader::read_ready_guidance`, `PriceTable::from_map`, `exporter::flush_pending_export`, `NoteRecord::has_exported_any`, `PipelineHandle::send_notice`(README의 언급도 지운다), `SessionManifest::next_part_index`, `OnboardingState::step_mut`, `TuiState::set_supported_extensions`. 지우기 전에 `rg -w <이름> crates scripts`로 참조가 정의뿐인지 다시 확인한다. 참조가 있으면 지우지 말고 보고서에 적는다. 지운 뒤 생기는 `dead_code` 경고(그 함수만 쓰던 필드 등)는 같이 지운다.
- **C-2 중복 통합(3쌍)**: `render_span_line_clipped`(`rtt-tui` `render.rs`·`settings_ui.rs`) → `rtt-tui` 안의 한 곳(예: `wrap.rs`)에 `pub(crate)`로. `is_hwnd_alive`(`rtt-captions` `mic_menu.rs`·`uia.rs`), `sleep_with_stop`(`source.rs`·`uia.rs`) → `rtt-captions` 안의 한 곳에. 본문이 지금도 똑같은지 먼저 비교하고, 다르면 합치지 말고 보고. `ComGuard::init_mta` 두 벌은 서로 달라서 이번에 건드리지 않는다.
- **C-3 캡처 버전 분리**: 캡처를 만드는 테스트(`review_ui_tests.rs`, `liveui_m1_tests.rs`, `notes_ui_tests.rs`, `en_ui_tests.rs` 중 버전이 들어가는 것)가 생성 결과의 `rtt <APP_VERSION>`을 `rtt <version>`으로 바꿔 비교·기록하게 한다. 커밋된 캡처 파일(`reports/*-captures.md`)도 같은 규칙으로 다시 만든다. 화면 자체는 바꾸지 않는다. 확인: 워크스페이스 버전을 임시로 `0.7.9`로 바꿔도 캡처 테스트가 통과(확인 뒤 되돌림).

## 5. 소유

| 작업자 | 소유 |
|---|---|
| W1 | `rtt-session/src/{lib.rs,testing.rs}`, `rtt-tui/src/{lib.rs의 fake_backend·test_support 관련 줄, fake_backend.rs, test_support.rs, render.rs, settings_ui.rs, wrap.rs, state.rs}`, C-1 대상 함수가 있는 파일, `rtt-captions/src`, 각 `Cargo.toml`의 `[features]`와 `testing`용 `[dev-dependencies]` 줄, `rtt-tui/tests`의 캡처 테스트, `reports/*-captures.md`, `reports/W1-refactor.md` |
| W2 | `rtt-runtime` 전체(`Cargo.toml` 포함), `rtt-tui/src/{main.rs, runner.rs, onboarding.rs, explorer.rs}`, `rtt-tui/Cargo.toml`의 `[dependencies]`, `rtt-tui/src/lib.rs`의 `runner`·`onboarding` 재노출 줄, `rtt-tui/tests`의 import 줄, `scripts/check-deps.mjs`, `scripts/check.ps1`, `reports/W2-refactor.md` |

- 겹치는 파일: `OnboardingState::step_mut`(`onboarding.rs`) 삭제는 W1이 하되, 그 한 함수만 지운다. `rtt-tui/src/lib.rs`와 `rtt-tui/Cargo.toml`은 줄 단위로 나눴다. 충돌이 나면 나중에 병합하는 쪽이 `git merge main`으로 푼다.
- 병합 순서: **W1 먼저**(작고 빠름), W2는 보고 전에 `git merge main`. 순서가 바뀌어도 되게 각자 자기 줄만 고친다.

## 6. 단계

| 단계 | 작업자 | 내용 |
|---|---|---|
| M1 | W1 | 4장 C-1~C-3, 3.1 T-1~T-5 |
| M1 | W2 | 3.2 A-1~A-5 |

M0(계약 선행)은 없다. 두 작업자가 서로의 새 이름을 쓰지 않기 때문이다. 버전은 올리지 않는다(`0.7.0` 유지).

## 7. 테스트

- 기존 테스트를 지우지 않는다. 테스트 수는 565개 이상(`check.ps1` 출력 기준). 줄어들면 이유를 보고서에 적는다.
- W2: `check-deps.mjs`의 실패 경로를 한 번 확인한다(임시로 의존을 하나 넣어 exit 1이 나는지 보고 되돌림). 보고서에 출력 인용.
- 창을 띄우는 테스트, 실제 장치·라이브 캡션·LLM·노트 CLI 호출은 하지 않는다(이 PC 사용자 작업 보호, COMMON.md).

## 8. 수용 기준 (작업자)

1. `scripts\check.ps1` 통과(fmt, clippy `-D warnings`, test, sync-version, 한글 검사, W2 이후 check-deps).
2. `cargo build --release -p rtt-tui` 통과.
3. 화면 캡처 파일은 C-3의 버전 표기 외에 바뀌지 않는다(`git diff --stat reports/*-captures.md`로 보고).
4. `git diff main --stat`이 5장 소유 범위 안.

## 9. 오케스트레이터 확인

- **V-1** 각 병합 뒤 `check.ps1`, 테스트 수.
- **V-2** `cargo metadata`로 `rtt-tui` 일반 의존이 4개인지. repo-atlas를 다시 돌려 크레이트 의존 그래프 전후 비교(`docs/atlas-review.md`에 덧붙임).
- **V-3** `cargo tree -p rtt-tui -e features --edges normal`에 `testing` feature가 없는지. 릴리스 빌드 뒤 `check-imports.ps1`, `npm-smoke.ps1`.
- **V-4** 이 PC 설치본으로 바꿔 사용자가 평소처럼 써 보고 이상 없음을 확인(동작 변화 없음이 목표라, 첫 실행·키·노트·검토가 전과 같아야 한다).
- 배포: 사용자에게 보이는 변화가 없으므로 이번 단계만으로는 npm에 올리지 않는다. 다음 기능 버전과 함께 낸다(10장 D-2).

## 10. 결정 (기본값, 사용자 확인 대상)

- **D-1** 작업자 2명 병렬, M0 없음.
- **D-2** 버전 유지, 배포 안 함(다음 기능 배포에 포함).
- **D-3** 하위 크레이트 타입은 `rtt-runtime` 재노출로 감싼다. 새 래퍼 타입은 만들지 않는다.

## 11. 다음 후보

- 화면 모듈 분리 + 키맵 표(atlas-review 2장).
- 엔진·세션 거대 함수 분할(4장).
- 테스트에서만 쓰는 제품 함수 25개를 `testing` feature로.
