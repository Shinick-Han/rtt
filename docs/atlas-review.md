# RTT 구조 분석 (repo-atlas + 수동 검수)

상태: 2026-11-29, main `7f9dcd3`(0.7.0). 도구: `repo-atlas 0.1.0`(rust-analyzer SCIP). 지도: `C:\Users\user\source\evidence\rtt\atlas\rtt-atlas-0.7.0.html`.

atlas 수치는 그대로 믿지 않았다. 아래 "검수 결과"의 모든 항목은 실제 코드(`cargo metadata`, 소스 검색, 함수 본문 비교)로 다시 확인했고, atlas가 틀린 부분은 7장에 따로 적었다.

## 1. 한눈에

- 크레이트 12개(+`rtt-testkit`), 함수 1,762개, 호출 엣지 3,132개. 실제 크레이트 의존 그래프는 순환이 없고 방향이 깔끔하다(`rtt-core` ← 계약 크레이트 ← 기능 크레이트 ← `rtt-runtime` ← `rtt-tui`).
- 제품 코드(테스트 제외) 약 52,000줄 중 `rtt-tui`가 16,900줄(33%)이다. 문제는 거의 전부 화면 쪽과 몇 개의 거대 함수에 몰려 있다.

| 크레이트 | 제품 줄 | 통합 테스트 줄 |
|---|---|---|
| rtt-tui | 16,873 | 8,359 |
| rtt-session | 6,501 | 6,268 |
| rtt-pipeline | 4,827 | 7,742 |
| rtt-captions | 4,783 | 669 |
| rtt-notes | 4,693 | 3,218 |
| rtt-audio | 3,683 | 461 |
| rtt-llm | 3,455 | 3,416 |

## 2. 우선순위 1 — 화면 크레이트(`rtt-tui`)가 세 파일에 몰려 있다

- `state.rs` 3,436줄, `settings_ui.rs` 3,382줄, `render.rs` 3,376줄(테스트 빼고).
- `TuiState` 하나에 필드 76개, 메서드 142개. Live·Sessions·Playback·Settings·첫 실행·언어 패널·파일 탐색기 상태가 전부 한 구조체에 있다.
- 거대 함수(본문 줄 수):

| 줄 | 함수 |
|---|---|
| 662 | `settings_ui::render_settings_tab_content` |
| 515 | `render::render_bottom_border_hints` (인자 13개, `too_many_arguments` 허용) |
| 421 | `state::TuiState::handle_settings_key` |
| 397 | `render::render_status_bar` |
| 286 | `render::render_framed` |
| 269 | `onboarding::render_onboarding_in_buffer` |
| 265 | `render::render_player_content` |
| 260 | `state::TuiState::apply_session_update` |

- **키 정의가 세 곳에 흩어져 있다.** 키 동작은 `state.rs`의 `handle_*_key`, 안내 줄 문구와 클릭 대상은 `render.rs`의 화면별 표(예: `F8`이 표 4곳에 따로 적힘), 마우스는 `mouse_*.rs`. 새 키 하나를 넣을 때 세 곳을 맞춰야 하고, 지금까지 작업자 병렬 작업 때마다 이 파일들이 충돌 지점이었다.

**제안:** 화면별 모듈로 나눈다(`screens/{live,sessions,player,settings,onboarding}`). 각 모듈이 자기 상태·키 처리·그리기를 갖고, `TuiState`는 공통 상태(탭, 테마, 상태 줄)와 화면들만 가진다. 키는 화면별 **키맵 표 하나**(키 → 동작 → 안내 문구 → 클릭 대상)에서 처리·안내 줄·마우스를 모두 만든다. 그리기 함수의 긴 인자 목록은 `RenderCtx` 구조체로 묶는다(`too_many_arguments` 허용 20곳 중 7곳이 rtt-tui).

## 3. 우선순위 2 — 조립 코드가 두 곳에 나뉘어 있다

- `rtt-runtime`(`AssembledRuntime`)이 조립 담당인데, `rtt-tui`의 `main.rs`·`runner.rs`도 직접 `WasapiRecorder`, `RodioPlayer`, `WasapiActivityMeter`, `LiveCaptionsSource`, `ReviewQueue`, `load_config`를 만든다.
- 그래서 `rtt-tui`가 크레이트 10개에 직접 의존한다(`rtt-audio`, `rtt-captions`, `rtt-notes`, `rtt-store`, `rtt-llm` 포함).

**제안:** 실제 장치·저장소·노트 서비스 생성을 `rtt-runtime`으로 옮겨, `rtt-tui`는 `rtt-runtime`·`rtt-session-core`·`rtt-uicommon`·`rtt-core`만 보게 한다. 화면 코드가 장치나 CLI 구현을 몰라도 되고, 다른 OS용 화면/소스를 붙일 때(앞서 논의한 macOS·Linux) 바꿀 곳이 `rtt-runtime` 하나가 된다.

## 4. 우선순위 3 — 엔진·세션의 거대 함수

| 줄 | 함수 |
|---|---|
| 339 | `rtt_pipeline::engine::PipelineEngine::on_sentence_update` |
| 295 | `rtt_session::controller::SessionController::handle` (명령 32갈래) |
| 277 | `SessionController::start_recording_into` |
| 252 | `rtt_session::settings::SettingsController::handle_apply` |
| 195 | `rtt_captions::segmenter::Segmenter::apply_anchors` |
| 193 | `rtt_session::storage::SessionStore::scan_sessions` |

`engine.rs` 2,417줄, `controller.rs` 2,340줄, `review.rs` 2,080줄. 기능은 테스트로 잘 덮여 있으니(파이프라인 통합 테스트 7,742줄), 동작을 바꾸지 않고 단계별 함수로 쪼개는 리팩터링이 안전하다. `handle`은 명령 종류별로 `handle_recording`/`handle_playback`/`handle_session_files` 등으로 나누면 된다.

## 5. 우선순위 4 — 작은 정리

- **테스트용 가짜 구현이 제품 모듈로 공개되어 있다:** `rtt-tui/src/fake_backend.rs`(1,724줄), `rtt-session/src/testing.rs`(805줄), `rtt-tui/src/test_support.rs`(211줄)가 `pub mod`로 항상 컴파일된다. 배포 exe에는 링커가 빼서 들어가지 않지만(문자열 확인), 매 빌드에 컴파일되고 공개 API를 넓힌다. `#[cfg(any(test, feature = "testing"))]`로 묶는다.
- **똑같은 함수 3쌍(본문 일치 확인):** `render_span_line_clipped`(render.rs, settings_ui.rs), `is_hwnd_alive`(captions mic_menu.rs, uia.rs), `sleep_with_stop`(captions source.rs, uia.rs). `ComGuard::init_mta`도 두 벌(서로 다름). 한 곳으로 모은다.
- **아무도 쓰지 않는 함수 12개(정의 말고 참조 0):** `ActivityTimeline::latest_at`, `WasapiActivityMeter::with_frame_observer`, `WasapiActivityMeter::device_format`, `Segmenter::with_guidance_filter`, `UiaCaptionReader::read_ready_guidance`, `PriceTable::from_map`, `exporter::flush_pending_export`, `NoteRecord::has_exported_any`, `PipelineHandle::send_notice`(README에만 언급), `SessionManifest::next_part_index`, `OnboardingState::step_mut`, `TuiState::set_supported_extensions`. 지운다.
- **테스트에서만 쓰는 제품 함수 25개**(`TuiState::set_active_tab` 등 설정자, `ManualSpawner::run_next_of` 등): 테스트 편의용이면 `#[cfg(test)]`나 위의 `testing` feature로 옮긴다.

## 6. 문제가 아니었던 것

- 크레이트 의존 방향: 순환 없음, 계약 크레이트(`rtt-core`, `rtt-session-core`) 중심 구조가 의도대로 지켜짐.
- `rtt-core` 크기(2,020줄)와 `UiUpdate` 변형 10개: 기능이 늘어도 아직 적당함.
- 테스트: 통합 테스트 약 32,000줄, `check.ps1` 565개 통과. 다만 `rtt-audio`(461줄), `rtt-captions`(669줄)는 Windows API에 묶여 통합 테스트가 얇다(단위 테스트는 파일 안에 있음).

## 7. atlas가 틀렸거나 과장한 것 (수동으로 바로잡음)

| atlas 결과 | 실제 |
|---|---|
| 거꾸로 된 의존: `rtt-pipeline → rtt-tui` 26, `rtt-notes → rtt-tui` 6, `rtt-session → rtt-audio` 44, `rtt-session → rtt-runtime`, `rtt-llm → rtt-runtime` 등 | 전부 `dyn` 엣지(trait 호출을 구현체에 연결한 것: `UiSink`, `EngineGate`, `KeyStore`, `Recorder`). 아래 층이 trait을 정의하고 위 층이 구현하는 의도된 의존 역전이다. `cargo metadata`의 실제 의존에는 없다 |
| 어느 커맨드에서도 닿지 않는 함수 245개 | 71개는 테스트 도우미 파일, 137개는 실제 참조가 있음(클로저·콜백 경로를 atlas가 못 따라감, 일부는 이름이 흔해 확정 못 함), 25개는 테스트에서만 사용, **진짜 안 쓰는 것은 12개** |
| 커맨드 3개(`rtt` 실행 파일 + 타이머 2개) | 이 앱의 진입점은 키 입력이라 atlas의 커맨드별 보기는 이 저장소에서 쓸모가 적다 |
| 선언됐지만 안 쓰는 의존: `rtt-tui → rtt-llm` | 함수 호출이 없을 뿐 타입(`KeySource`, `KeyStore`)으로 쓴다. atlas는 호출만 센다 |
| 해석 못 한 호출 223개 | 거의 전부 derive된 `clone`/`default`. 무해 |
| 테스트가 닿는 함수 비율 74~96% | 호출 그래프상 도달 여부라 실제 커버리지가 아니다(가짜 구현 대신 실제 Win32 구현까지 `dyn`으로 닿은 것으로 셈). 근거로 쓰지 않음 |

## 8. 권하는 순서

1. 5장 작은 정리(죽은 코드 12개, 중복 3쌍, 테스트 가짜 구현 feature로 묶기) — 작업자 1명, 동작 변화 없음.
2. 3장 조립 코드를 `rtt-runtime`으로 — 작업자 1명.
3. 2장 화면 모듈 분리 + 키맵 표 — 가장 크고 효과도 가장 큼. 먼저 키맵 표와 `RenderCtx` 계약을 정하고(M0), 화면별로 작업자를 나눈다. 이후 화면 작업 병렬 충돌이 크게 줄어든다.
4. 4장 엔진·세션 거대 함수 분할 — 기능 추가 때마다 조금씩.

## 9. 1단계 정리 뒤 (2026-11-29, main `38f4bac`)

계획: `docs/refactor-plan.md`. 작업자 W1(작은 정리), W2(조립 코드 이동), 오케스트레이터가 병합마다 `check.ps1` 재확인.

| 항목 | 전 (`7f9dcd3`) | 후 (`38f4bac`) | 확인 방법 |
|---|---|---|---|
| `rtt-tui` 일반 의존 워크스페이스 크레이트 | 10 | 4 (`rtt-core`, `rtt-runtime`, `rtt-session-core`, `rtt-uicommon`) | `cargo metadata`, `scripts/check-deps.mjs`(이제 `check.ps1`에서 강제) |
| 아무도 안 쓰는 함수 | 12 | 3 (`probes/`가 부르므로 유지: `WasapiActivityMeter::with_frame_observer`, `device_format`, `UiaCaptionReader::read_ready_guidance`) | `rg -w` |
| 똑같은 함수 쌍 | 3 | 0 | 본문 비교 |
| 일반 빌드에 테스트 가짜 구현 | 컴파일됨 | 안 됨(`testing` feature, dev-dependency에서만) | `cargo tree -e features --edges normal`에 `testing` 0건 |
| 캡처 테스트의 버전 결합 | 버전마다 깨짐 | `rtt <version>`으로 비교 | 임시 `0.7.9`에서 통과 |
| atlas 함수 수 / 닿지 않는 함수 | 1,762 / 245 | 1,756 / 238 | `repo-atlas build` |
| 테스트 | 565 통과 | 570 통과, 0 실패, 17 무시 | `cargo test --workspace` |

동작 변화 없음: 옮긴 함수 본문을 전후로 비교(`prepare_session_with_overrides`는 이름과 같은 동작의 시각 함수 `rtt_store::local_utc_offset`만 다름), 릴리스 빌드·`check-imports`(DLL 15개)·`npm-smoke` 5/5 통과.

남은 것: 2장(화면 모듈 분리 + 키맵 표), 4장(엔진·세션 거대 함수), 테스트에서만 쓰는 제품 함수 25개.

## 10. 화면 구조 개편 뒤 (2026-11-29, main `16b6eff`)

계획: `docs/screens-plan.md`. M0(W1) → M1(W1 Live·공통 틀, W2 Sessions·Playback·탐색기, W3 Settings 병렬) → M2(W1). 병합마다 `check.ps1`와 캡처·통합 테스트 무변경(`git diff main -- reports/*-captures.md crates/rtt-tui/tests` 0줄)을 오케스트레이터가 확인.

| 항목 | 전 (`35aaf4c`) | 후 (`16b6eff`) | 확인 방법 |
|---|---|---|---|
| `render.rs` / `state.rs` / `settings_ui.rs` | 5,429 / 4,898 / 3,361줄 | 없음(`screens/{live,sessions,player,settings}`, `chrome/`, `state/`, `keymap.rs`로 나눔) | `ls` |
| 테스트 제외 가장 큰 제품 파일 | `render.rs` 5,429줄 | `state/mod.rs` 1,252줄 | `wc -l`, W1 M2 보고서 |
| `TuiState` 필드 | 76 | 30 (화면 상태는 `LiveScreen`·`SessionsScreen`·`PlayerScreen`·`SettingsTabState` 4개 필드로 묶음) | 구조체 정의 |
| 개편 대상 모듈의 150줄 넘는 함수 | 설정 화면 그리기 662, 안내 줄 515 등 | 0 (범위 밖 `onboarding`·`runner` 3개 남음) | W1 M2 보고서, 표본 확인 |
| `too_many_arguments` | 여럿 | 3 (`runner.rs` 1, 공개 시그니처 유지용 어댑터 2) | `rg` |
| 안내 줄 문구 위치 | 화면·폭마다 직접 적은 표(`F8` 4곳) | 바인딩 한 곳(`keymap.rs:302` `" Summary"`) | `rg '" Summary"'` |
| 키맵 불변식 | 없음 | I-1·I-2·I-3, 17개 컨텍스트 전수 | `state/tests.rs` `keymap_invariants` |
| atlas 함수 수 / 닿지 않는 함수 | 1,756 / 238 | 1,870 / 247 | `repo-atlas build` |
| 테스트 | 570 통과 | 589 통과, 0 실패, 17 무시 | `cargo test --workspace` |

동작 변화 없음: 커밋된 화면 캡처와 통합 테스트가 한 글자도 바뀌지 않은 채 통과, M0 뒤 옮긴 함수 본문 표본 비교(필드 경로 외 차이 없음), 릴리스 빌드·`check-imports`(DLL 15개)·`npm-smoke` 5/5 통과. 이 PC 설치본을 이 빌드(SHA256 `BDD388CE…9954`)로 교체.

닿지 않는 함수가 238 → 247로 는 것은 키맵 `perform`·바인딩 표를 거치는 호출을 atlas가 따라가지 못한 탓으로 보이며(7장과 같은 한계), 실제로 안 쓰는 함수가 늘었다는 뜻이 아니다.

남은 것: 첫 실행 화면 키맵 전환, `runner.rs`·`onboarding.rs`의 큰 함수, 4장(엔진·세션 거대 함수).

## 11. 남은 큰 함수 정리와 키 바꾸기 뒤 (2026-11-29, main `5572a8d`, 0.8.0)

계획: `docs/split-plan.md`. M1(W1 첫 실행·실행 루프, W2 엔진·노트, W3 세션·저장소 병렬) → M2(W1 키 바꾸기). 병합마다 `check.ps1`, 기존 캡처·통합 테스트 파일 무변경, 소유 범위를 오케스트레이터가 확인.

| 항목 | 전 (`f19ef74`) | 후 (`5572a8d`) | 확인 방법 |
|---|---|---|---|
| 제품 함수 150줄 초과 (워크스페이스) | 15개 (최대 `on_sentence_update` 339) | 4개, 모두 이번 범위 밖: `apply_anchors` 195, `LiveCaptionsSource::run` 178, `align_with_anchors` 162, `run_writer_loop` 153 | atlas 함수 본문 줄 수 |
| `too_many_arguments` (제품 코드) | 14 | 3, 모두 공개 시그니처 유지용 전달 함수(`append_history_with_meta`, `render_settings_tab_content`, `render_model_picker`) | `rg` |
| 첫 실행 화면 키 | 자체 `match` + 직접 적은 안내 줄 | 키맵(컨텍스트 5개), 불변식 I-1~I-3 22개 컨텍스트 전수 | `state/tests.rs` |
| 키 바꾸기 | 없음 | `tui.json` `"keys"` 9개 동작, `rtt --keys` | headless 확인(아래) |
| atlas 함수 수 / 닿지 않는 함수 | 1,870 / 247 | 1,996 / 250 | `repo-atlas build` |
| 테스트 | 589 통과 | 623 통과, 0 실패, 17 무시 | `cargo test --workspace` |

동작 변화 확인(M1): 나눈 함수 본문을 전후로 대조했다 — `handle_apply`의 되돌리기 순서와 오류 문구, `run_tui_loop_on_terminal`의 종료 순서(단축키 정지 → 세션 정리 → `Quit` → 터미널 복구)와 복구 지점 5곳, `on_sentence_update`의 화면 갱신 조건, 노트 CLI 인자·제목·파일 이름 형식(`… — Brief`, `… (2)`)이 같다. `exporter.rs`·`engine.rs`·`notes.rs`는 제품 코드 문자열 리터럴이 전후로 같다.

키 바꾸기 headless 확인(`RTT_DATA_DIR` 임시 폴더, 사용자 `tui.json` 무변경): 사용자 지정(`summary=F12`, `clear=Ctrl+K`, `notes=m`) 반영, 겹침(`summary="Tab"` → Next tab, `summary="F7"` → Sessions의 File), 모르는 동작, 지원하지 않는 키, 문자열이 아닌 값, 사용자 지정끼리 겹침(둘 다 무시)이 모두 알림과 함께 기본 키로 남는다. 릴리스 빌드·`check-imports`(DLL 15개)·`npm-smoke` 5/5 통과.

남은 것: `rtt-captions` 큰 함수 3개(실기 확인 계획 필요), `rtt-audio` `run_writer_loop`, 설정 탭에서 키 바꾸기.

## 12. 0.11.0 점검과 죽은 함수 정리 (2026-11-29, main `bb079a6` → `40fa2bc`)

### 12.1 0.8.0 → 0.11.0

기능을 몰아서 추가한 뒤 다시 쟀다. 늘어난 양은 대부분 `rtt-tui`에서 나왔다. audio, captions, session은 거의 그대로다.

| 항목 | 0.8.0 (`5572a8d`) | 0.11.0 (`bb079a6`) | 확인 방법 |
|---|---|---|---|
| 제품 함수 / NLOC | 1,963 / 37.9k | 2,484 / 48.6k | lizard. `crates/*/src` 중 테스트 파일·`#[cfg(test)] mod`·example 제외 |
| CCN 15 초과 / 20 초과 | 44 / 11 | 62 / 18 | lizard |
| 100줄 넘는 함수 | 45 | 61 | lizard |
| `rtt-tui` NLOC / CCN 15 초과 | 12.4k / 13 | 21.0k / 30 | lizard |
| `LiveScreen` 필드 | 33 | 80 | 소스 |
| `state/mod.rs` `handle_mouse` CCN | 7 | 28 | lizard |
| atlas 함수 / 닿지 않는 함수 | 1,996 / 250 | 2,554 / 308 | `repo-atlas build` |
| 테스트 NLOC / 제품 NLOC | 1.13 | 1.30 | lizard |

### 12.2 atlas 결과 검증

repo-atlas 0.1.0에서 정확했던 것:

- 호출 edge 4,816개 중 거짓 edge는 0개였다.
- 테스트 865개는 `cargo test -- --list`와 이름까지 같았다.

도달성 판정에는 결함이 있다. 함수에 `#[cfg(any())]`를 붙여 제거한 뒤 `cargo check`로 되살리는 방식으로, "어디서도 닿지 않음" 308개를 컴파일러로 다시 판정했다.

| 판정 | 개수 |
|---|---|
| 어떤 target에서도 참조 없음 (dead) | 87 |
| 테스트·example에서만 사용 | 209 |
| 제품에서 실제로 사용 | 4 |
| trait method라 판정 불가 | 8 |

- 제품에서 실제로 쓰는 4개는 클립보드 함수다. `runner.rs`의 const `SYSTEM_CLIPBOARD`에 함수 포인터로 들어가 있다.
- 따라서 "닿지 않는 함수" 수는 dead code 지표로 쓰지 않는다.
- 결함 7건(D1~D7)의 상세는 저장소 밖 보고서에 있다: `C:\Users\user\Downloads\repo-atlas-defect-report-2026-11-29.md`.

### 12.3 죽은 함수 87개 삭제

- 계획: `docs/deadcode-plan.md`.
- 작업: W1(`rtt-tui`, 34개)과 W2(나머지 crate, 53개)가 병렬로 했다. 병합 커밋은 `017dc4b`, `40fa2bc`.
- 오케스트레이터 검증:
  - 지워진 함수 집합이 계획 목록과 정확히 같다.
  - 추가된 줄은 모두 `use` 문 안에 있다.
  - 지운 줄은 모두 목록의 함수, import, 필드 1개 중 하나다.

| 항목 | 전 (`2573d3f`) | 후 (`40fa2bc`) | 확인 방법 |
|---|---|---|---|
| 함수 / NLOC (crates 전체) | 4,312 / 111,585 | 4,225 / 110,861 | lizard |
| 제품 CCN 15 초과 | 56 | 54 | lizard. `render_destination_picker` 18, `render_review_db_picker` 16이 빠졌다 |
| `too_many_arguments` (제품 코드) | 3 | 1 (`append_history_with_meta`) | `rg` |
| 테스트 | 865개, 848 통과, 17 무시 | 같음. 이름 목록도 같다 | `cargo test --workspace` |

`check.ps1`, 릴리스 빌드, `check-imports`(DLL 15개), `npm-smoke` 5/5가 모두 통과했다.

### 12.4 남은 것

- 중복:
  - Markdown 줄 만들기가 3벌이다: `live/notes.rs`, `range_summary.rs`, `selection.rs`. 화면 줄과 선택 줄이 어긋날 위험이 있다.
  - "자막 언어 = 번역 언어" 경고가 2벌이다: `live/mod.rs`, `state/mod.rs`.
  - `PipelineEngine` 생성 체인이 2벌이다: `runtime.rs`.
  - export 결과 처리가 3벌이다: `exporter.rs`.
- 구조:
  - `LiveScreen` 필드가 80개다.
  - `handle_mouse`(CCN 28)와 `handle_live_context_key`(27)가 크다.
- 작은 것:
  - `#[allow(dead_code)]` 3곳: `keymap.rs`, `chrome/ctx.rs`, `mic_menu.rs`.
  - 테스트에서만 쓰는 제품 함수가 159개다.
