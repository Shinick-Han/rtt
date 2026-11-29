# 다음 정리 + 키 바꾸기 계획서 (split)

- 날짜: 2026-11-29, 기준 main `f19ef74` (0.7.0, 화면 구조 개편 끝)
- 근거: `docs/atlas-review.md` 4장·10장, `docs/screens-plan.md` 12장(다음 후보)
- 작업자: agy (Gemini 4 Neon high) 3명. 오케스트레이터는 구현하지 않고 병합·검증만 한다.

## 1. 목표와 범위

1. **M1 (동작 그대로, 셋 병렬)** — 남은 거대 함수를 나눈다.
   - W1: 첫 실행 화면을 키맵으로 옮기고, `onboarding.rs`·`runner.rs`의 큰 함수를 나눈다.
   - W2: 엔진(`rtt-pipeline`)과 노트(`rtt-notes`)의 큰 함수와 `too_many_arguments`를 정리한다.
   - W3: 세션(`rtt-session`)과 저장소(`rtt-store`)의 큰 함수와 `too_many_arguments`를 정리한다.
2. **M2 (사용자 기능, W1)** — 키맵 덕분에 가능해진 **키 바꾸기**를 `tui.json`의 `"keys"`로 넣고, `rtt --keys`로 지금 키 배치를 보여 준다. README와 버전 0.8.0.

범위 밖(다음 후보, 12장): `rtt-captions`의 `Segmenter::apply_anchors`(195줄)·`align_with_anchors`(162)·`LiveCaptionsSource::run`(178) — 실제 라이브 캡션 동작과 묶여 있어 실기 확인 없이 나누면 위험하다. 설정 탭에서 키를 바꾸는 화면. `rtt-audio` `run_writer_loop`(153).

## 2. 지금 모습 (확인한 사실, main `f19ef74`, 테스트 제외 본문 줄 수)

| 크레이트 | 함수 | 줄 |
|---|---|---|
| rtt-pipeline | `PipelineEngine::on_sentence_update` (`engine.rs:740`) | 339 |
| rtt-pipeline | `NotesManager::on_summary_result` (`notes.rs:879`) | 158 |
| rtt-pipeline | `NotesManager::on_brief_result` (`notes.rs:1039`) | 142 |
| rtt-pipeline | `runtime::dispatch_action` (`runtime.rs:672`) | 147 |
| rtt-notes | `ReviewQueue::propose_obsidian` (`review.rs:594`) | 154 |
| rtt-notes | `propose_notion` 137, `merge_obsidian_proposal` 132, `merge_notion_proposal` 131 | |
| rtt-session | `<SessionController as SessionBackend>::handle` (`controller.rs:1700`) | 295 |
| rtt-session | `SessionController::start_recording_into` (`controller.rs:617`) | 277 |
| rtt-session | `SettingsController::handle_apply` (`settings.rs:565`) | 252 |
| rtt-session | `SessionStore::scan_sessions` (`storage.rs:672`) | 193 |
| rtt-session | `<SessionController as SessionBackend>::tick` (`controller.rs:2050`) | 190 |
| rtt-session | `open_manifest_in_player` 139, `SettingsController::poll` 131 | |
| rtt-store | `parse_config_str` (`config.rs:53`) | 145 |
| rtt-tui | `onboarding::render_onboarding_in_buffer` (`onboarding.rs:660`) | 273 |
| rtt-tui | `runner::run_tui_loop_on_terminal` (`runner.rs:596`) | 242 |
| rtt-tui | `runner::run_tui_app` 158, `run_onboarding_on_terminal` 133 | |

`#[allow(clippy::too_many_arguments)]` (제품 코드): `rtt-pipeline` engine 2·notes 4, `rtt-notes` review 1·exporter 3, `rtt-store` lib 1, `rtt-tui` runner 1 + 공개 어댑터 2(`render_settings_tab_content`, `render_model_picker`; 워크스페이스 안 호출자 0).

첫 실행 화면(`OnboardingState::handle_key`, `onboarding.rs:450`)은 키맵을 쓰지 않고 자체 `match`와 `render_hint_spans`로 안내 줄을 그린다(`screens-plan` D-2로 미뤘던 것).

`tui.json`은 `rtt-session/src/config.rs`의 `TuiConfig`가 읽는다(`parse_bool(obj, "mouse", …)` 식, 모르는 키 보존, 깨진 파일은 덮어쓰지 않음, 읽기 문제는 `notices`로 모음).

## 3. 공통 규칙 (M1)

- **P-1 공개 API 그대로**: 크레이트 밖에서 보이는 `pub` 항목의 이름·시그니처·의미를 바꾸지 않는다. 내부 `pub(crate)`·비공개 함수는 자유롭게 나눈다. 공개 함수의 인자를 줄이려면 그 공개 함수는 얇은 전달 함수로 두고 실제 구현을 `pub(crate)` 쪽에 둔다(`screens` 때와 같은 방식).
- **P-2 동작 그대로**: 분할은 본문을 그대로 잘라 옮긴 함수로만 한다. 로직 "개선", 순서 바꾸기, 에러 문구·로그 문구 변경 금지. 잠금(`Mutex`) 범위와 잡는 순서, 채널 보내는 순서, 파일 쓰기 순서를 바꾸지 않는다. 잠금을 잡은 채 부르던 코드는 나눈 뒤에도 같은 잠금 안에서 불린다(가드를 인자로 넘기거나 `&mut` 내부 상태를 넘긴다).
- **P-3 테스트**: 기존 테스트를 지우거나 단언을 고치지 않는다. 통합 테스트 폴더(`crates/*/tests/`)의 기존 파일과 `reports/*-captures.md`는 고치지 않는다(새 파일 추가는 됨). 나누기 전에 기존 테스트가 덮지 않는 갈래가 있으면 **먼저** 지금 동작을 고정하는 단위 테스트를 추가하고(나누기 전 코드에서 통과), 그다음 나눈다.
- **P-4 목표**: 자기 소유 파일의 제품 함수 150줄 이하, `too_many_arguments` 0개(P-1 때문에 남는 공개 전달 함수는 예외로 보고서에 적는다). `match` 하나뿐이라 나누면 더 읽기 어려운 함수는 예외로 두고 이유를 적는다. 인자 묶음 구조체는 그 크레이트 안 `pub(crate)`로 만든다.
- LLM 지시문(`prompts/`), 설정·기록 파일 형식, `tui.json`·`config.json` 키는 M1에서 바꾸지 않는다.

## 4. M1 영역별 내용

### 4.1 W1 — 첫 실행 화면과 실행 루프 (`rtt-tui`)

- 첫 실행 화면을 키맵으로 옮긴다: `KeyContext`에 첫 실행 단계별 컨텍스트(예: `OnboardingCaptions`, `OnboardingKey`, `OnboardingModel` — 실제 단계에 맞춰 정한다)를 추가하고, `BindingId::Onboarding(OnboardingBinding)`, 바인딩 표, `hint_candidates`, `perform`을 `screens`와 같은 방식으로 만든다. `render_hint_spans`의 직접 적은 안내 조각은 바인딩을 가리키게 바꾼다. 키 입력(붙여넣기 포함) 화면의 글자 입력은 지금처럼 바인딩 밖에서 처리한다.
- 키맵 불변식 I-1·I-2·I-3(`state/tests.rs` `keymap_invariants`)이 새 컨텍스트까지 전수로 돌게 한다.
- `render_onboarding_in_buffer`(273)를 단계별 그리기 함수로 나눈다.
- `runner.rs`: `run_tui_loop_on_terminal`(242, 인자 많음)을 루프 상태 구조체 + 이벤트 종류별 처리 함수로, `run_tui_app`(158), `run_onboarding_on_terminal`(133)을 나눈다. 터미널 원상복구(마우스 끄기, raw 모드 해제, 화면 복구)가 모든 종료 경로(정상 종료, 오류, 패닉)에서 지금과 같은 순서로 일어나야 한다.
- 공개 어댑터 2개(`render_settings_tab_content`, `render_model_picker`)는 그대로 둔다(P-1).

### 4.2 W2 — 엔진과 노트 (`rtt-pipeline`, `rtt-notes`)

- `on_sentence_update`(339)를 단계별 함수(문장 확정 판정, 번역 요청, 노트 큐, 화면 알림 등 실제 본문의 덩어리대로)로 나눈다. 번역 요청을 보내는 순서와 조건, `LlmAvailability` 판정, 비용 집계 순서를 바꾸지 않는다.
- `NotesManager::on_summary_result`·`on_brief_result`와 `notes.rs`의 `too_many_arguments` 4개, `engine.rs` 2개를 인자 묶음으로 정리한다.
- `rtt-notes`: `propose_obsidian`(154)과 `propose_notion`·`merge_*_proposal`의 공통 덩어리를 나누고, `exporter.rs` 3개·`review.rs` 1개 `too_many_arguments`를 정리한다. 외부 명령(`notion`, `bitefoundry-obsidian`) 인자 목록과 순서는 한 글자도 바꾸지 않는다 — 가짜 실행기 테스트가 받은 인자 목록을 그대로 비교한다.
- `dispatch_action`(147)은 150 이하라 그대로 둬도 된다.

### 4.3 W3 — 세션과 저장소 (`rtt-session`, `rtt-store`)

- `SessionController::handle`(295, 명령 32갈래): 명령 종류별 `handle_*` 메서드로 나누고 `handle`은 분배만 남긴다.
- `start_recording_into`(277), `tick`(190), `open_manifest_in_player`(139): 준비 → 장치 열기 → 기록 시작 등 본문 덩어리대로 나눈다. 실패했을 때 되돌리는 순서(이미 연 장치 닫기, 만든 파일 정리)를 바꾸지 않는다.
- `SettingsController::handle_apply`(252): 지금의 "한꺼번에 적용, 실패하면 되돌리기"가 그대로여야 한다. 나눈 함수가 중간에 실패하면 지금과 같은 지점에서 같은 되돌리기가 일어나는지 테스트로 고정한 뒤 나눈다.
- `SessionStore::scan_sessions`(193)를 나눈다. 깨진 세션 파일을 건너뛰는 동작과 정렬 순서를 바꾸지 않는다.
- `rtt-store` `lib.rs:215`의 `too_many_arguments`를 정리한다. `parse_config_str`(145)는 150 이하라 그대로 둬도 된다.
- `rtt-session/src/config.rs`는 M2에서 W1이 `"keys"` 읽기를 더한다. M1에서 W3이 이 파일을 고쳐야 하면 줄 범위를 보고서에 적는다.

## 5. M2 — 키 바꾸기 (W1, M1 셋 병합 뒤)

### 5.1 설정 형식

`tui.json`에 선택 항목 `"keys"`를 더한다. 없으면 지금과 똑같다.

```json
"keys": { "summary": "F7", "clear": "Ctrl+K", "notes": "m" }
```

바꿀 수 있는 동작 이름(기본 키):

| 이름 | 동작 | 기본 |
|---|---|---|
| `record` | 녹음 시작/정지 | F2 |
| `mode` | 모드 바꾸기 | F3 |
| `new_session` | 새 세션 | F4 |
| `summary` | 요약 | F8 |
| `mic` | 마이크 모드 | F9 |
| `language` | 언어 패널 | F10 |
| `clear` | 화면 지우기 | Ctrl+L |
| `notes` | 노트 영역 보이기/숨기기 | n |
| `reply` | 답변 후보 | Enter |

기본 키는 main `f19ef74` 바인딩 표에서 확인한 값이다. 이 9개 외(탭 이동, 종료, 화살표, Esc, 숫자, Sessions·Playback·Settings·첫 실행 화면 키)는 바꿀 수 없다.

키 표기(대소문자 무시): `F1`~`F12`, `Shift+F1`~`Shift+F12`, `Ctrl+<영문자>`, 영문자·숫자 한 글자(`m`, `7`). 영문자 한 글자로 바꾸면 그 자판 위치의 두벌식 자모를 대체 키로 같이 건다(기본 키 `q`→`ㅂ`과 같은 규칙, 기존 자모 표를 그대로 쓴다). 바꾼 동작의 원래 키와 원래 자모 대체 키는 더 이상 그 동작을 하지 않는다.

### 5.2 검사

시작할 때 한 번 검사한다. 다음은 그 항목만 무시하고 기본 키를 쓰며, 이유를 알림 한 줄로 보여 준다(`TuiConfig` 읽기 알림과 같은 경로).

- 모르는 동작 이름, 읽을 수 없는 키 표기, 문자열이 아닌 값.
- 그 동작이 쓰이는 어느 컨텍스트에서든 다른 바인딩(바꿀 수 없는 키 포함, 다른 사용자 지정 포함)과 겹치는 키. 둘이 서로 겹치면 둘 다 무시한다.

알림 문구(영어, 문체는 `en-plan` 규칙): `Key setting ignored: summary = "Tab" (already used by Next tab)`, `Key setting ignored: foo (unknown action)`, `Key setting ignored: clear = "Ctrl+Alt+K" (unsupported key)`.

### 5.3 동작

- 안내 줄, 클릭 대상, 상태 줄 안내에 바뀐 키가 나온다(바인딩 한 곳에서 오므로 자동). 키 이름이 길어져 안내 줄 폭이 넘치면 지금의 후보 줄이기 순서를 그대로 따른다.
- 런타임 키맵은 시작할 때 한 번 만든다. 그리는 매 프레임마다 할당하지 않는다. 기본 표(`&'static`)는 그대로 두고, 사용자 지정이 있는 바인딩만 덮어쓴 표를 만든다(방법은 W1이 정하고 보고서에 적는다).
- 불변식 I-1·I-2·I-3을 기본 키맵과 사용자 지정 예시 키맵(예: `summary=F7`, `notes=m`, `clear=Ctrl+K`) 둘 다에 돌린다.
- `rtt --keys`: 지금 적용되는 키 배치(동작 이름, 키, 기본 키)와 무시된 항목 알림을 출력하고 끝난다. 창이나 TTY가 없어도 된다(`--version`처럼). `--help`에 한 줄 더한다.
- 설정 탭에서 키를 바꾸는 화면은 이번에 넣지 않는다.

### 5.4 문서와 버전

- README에 `Keys` 절: 바꿀 수 있는 동작 표, 키 표기, 예시, `rtt --keys`.
- 버전 0.8.0: workspace `Cargo.toml` → `node scripts/sync-version.mjs`로 `package.json`. 캡처의 버전 표기는 이미 `rtt <version>`이라 깨지지 않는다.

## 6. 소유

| 단계 | 작업자 | worktree / 브랜치 | 소유 |
|---|---|---|---|
| M1 | W1 | `.worktrees/w1` / `rtt/w1-split` | `crates/rtt-tui/src/**`, `reports/W1-split-M1.md` |
| M1 | W2 | `.worktrees/w3` / `rtt/w2-split` | `crates/rtt-pipeline/src/**`, `crates/rtt-notes/src/**`, `reports/W2-split.md` |
| M1 | W3 | `.worktrees/w4` / `rtt/w3-split` | `crates/rtt-session/src/**`, `crates/rtt-store/src/**`, `reports/W3-split.md` |
| M2 | W1 | `.worktrees/w1` / `rtt/w1-split` | `crates/rtt-tui/**`(새 통합 테스트 파일 포함), `crates/rtt-session/src/config.rs`(`"keys"` 읽기만), `README.md`, 버전(`Cargo.toml`, `Cargo.lock`, `package.json`), `reports/W1-split-M2.md` |

(`.worktrees/w2`는 오케스트레이터 세션 위치라 쓰지 않는다.) 소유 밖을 고쳐야 하면 질문 보고(C-CCR)를 보내고, 답이 필요 없는 부분부터 계속한다. M1의 세 영역은 크레이트가 달라 서로 파일이 겹치지 않는다.

## 7. 단계

| 단계 | 작업자 | 끝나는 조건 |
|---|---|---|
| M1 | W1·W2·W3 병렬 | 셋 모두 main 병합, 4장 목표 달성 또는 예외 보고 |
| M2 | W1 | 키 바꾸기, `--keys`, README, 0.8.0, main 병합 |
| 확인 | 사용자 | 이 PC 설치본으로 써 보기 → 승인 시 npm·GitHub 0.8.0 |

## 8. 테스트

- 테스트 수는 589개 이상(`cargo test --workspace` 합계). 나누며 테스트 이름이 바뀌면 보고서에 표로 적는다.
- M2 새 테스트: 키 표기 읽기(맞는 것·틀린 것), 겹침 검사(바꿀 수 없는 키와, 사용자 지정끼리), 자모 대체 키, 바뀐 키로 동작·안내 줄·클릭이 같은 바인딩을 가리킴, 원래 키가 더 이상 동작하지 않음, `"keys"` 없을 때 기존 캡처 그대로, `rtt --keys` 출력.
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지(`COMMON.md`).

## 9. 수용 기준

1. `scripts\check.ps1` 통과(fmt, clippy `-D warnings`, test, sync-version, 한글 검사, check-deps).
2. M1: `git diff main -- reports/*-captures.md crates/*/tests`에서 기존 파일 변경 없음(새 파일 추가만 허용). `prompts/` 변경 없음.
3. `cargo build --release -p rtt-tui` 통과.
4. 자기 단계 소유 범위 안.
5. M1 끝: 소유 파일 제품 함수 150줄 초과 0개(예외는 보고), `too_many_arguments` 0개(P-1 전달 함수 예외는 보고).
6. M2 끝: `"keys"` 없는 `tui.json`에서 캡처·통합 테스트 그대로, 8장 M2 테스트 통과, `rtt --keys` 동작.

## 10. 결정 (기본값, 사용자 확인 대상)

- **D-1** 작업자 3명: M1 셋 병렬(크레이트별), M2는 W1.
- **D-2** 라이브 캡션 쪽(`rtt-captions`) 큰 함수는 이번에 빼고 다음 후보로 둔다.
- **D-3** 바꿀 수 있는 키는 Live·공통 9개 동작만. 설정 탭 키 바꾸기 화면은 다음 후보.
- **D-4** 겹치는 키는 거부하고 기본 키 유지 + 알림(조용히 덮어쓰지 않음).
- **D-5** 0.8.0으로 낸다(1단계 정리·화면 개편·이번 작업 포함). 이 PC 설치본으로 확인받은 뒤 npm·GitHub.

## 11. 오케스트레이터 확인

- 병합마다 `check.ps1`, 테스트 수, 9장 2항 `git diff`, 소유 범위.
- 나눈 함수 표본을 전후 비교(본문 덩어리가 그대로 옮겨졌는지, 잠금·순서 변화 없는지). 특히 `handle_apply` 되돌리기, `start_recording_into` 실패 경로, 노트 CLI 인자.
- M2: `--keys` 출력, 임시 데이터 폴더의 `tui.json`으로 사용자 지정·겹침·잘못된 표기를 headless로 확인.
- M2 뒤 repo-atlas 재실행, `docs/atlas-review.md`에 11장 전후 표.
- 이 PC 설치본 교체 → 사용자 확인 → npm(웹 승인)·GitHub release.

## 12. 다음 후보

- `rtt-captions` 큰 함수(실기 확인 계획과 함께).
- 설정 탭에서 키 바꾸기.
- `rtt-audio` `run_writer_loop`(153).
