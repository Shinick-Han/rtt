# W6 지시서 — 실시간 화면 비우기 (LC)

너는 RTT 저장소의 작업자 W6다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w6`, 브랜치 `rtt/w6-tui`.

읽는 순서:
1. `docs/live-clear-plan.md` 전체. 이 작업의 구속력 있는 명세다. 3장(계약)과 4장(규칙)이 우선한다.
2. 여기 없는 규칙은 `docs/tasks/COMMON.md`를 따른다(커밋 형식, 보고 방식, 이 PC에서 지킬 것).
3. 이 파일.

시작할 때 `git merge main`으로 계획서를 받고, `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다(다르면 작업하지 말고 보고). 이해한 범위를 세 줄로 `progress` 보고한다.
보고 첫 줄 형식: `[W6] LC <한 줄 결과> commit=<해시>`. 돌려 보지 않은 것은 "미검증"이라고 쓴다. 커밋 메시지 끝에 `(LC)`를 붙인다.

## 소유 (이번 작업 한정)
- `crates/rtt-core`: `UiCommand::ClearLive` 추가와 `CONTRACT_VERSION` 변경만.
- `crates/rtt-pipeline`: `ClearLive` 처리와 그 테스트만.
- `crates/rtt-runtime`: `start_gated`의 `history_load_limit` 한 곳.
- `crates/rtt-uicommon`: 메서드 추가만. 창 버전 동작 불변.
- `crates/rtt-tui`, `reports/W6-clear.md`.

`crates/rtt-ui`, `crates/rtt-app`, `crates/rtt-session`, `crates/rtt-session-core`, `crates/rtt-captions`, `crates/rtt-audio`, `crates/rtt-store`는 고치지 않는다. 이 중 하나를 고쳐야 빌드가 된다면 고치기 전에 `question`을 보낸다.

## 할 일
- 계획서 L-1~L-5와 5장의 테스트 E-1~E-7, T-1~T-8, A-1.
- `crates/rtt-tui/examples/tui-demo.rs`의 명령 match에 `ClearLive`를 처리한다(가짜 백엔드에서도 비우기가 보이게).
- `reports/W6-clear.md`: 규칙 ↔ 테스트 표, 바꾼 파일, 실행한 명령과 결과, 미검증 항목.
- `scripts\check.ps1` 통과 후 보고서를 커밋하고 `completed` 보고.

## 공통
- 계약(3장)의 이름·시그니처를 바꾸지 않는다. 바꿔야 하면 `question`.
- 실제 장치(LiveCaptions, 마이크, 스피커)를 쓰는 실행과 창을 띄우는 실행을 하지 않는다. 화면 확인은 TestBackend 테스트로 한다.
- 사용자가 실행 중인 `rtt.exe`, `rtt-tui.exe`, `LiveCaptions.exe`를 건드리지 않는다. 실제 OpenAI 호출 0회.
- push 금지.
