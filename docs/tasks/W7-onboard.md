# W7 지시서 — 받아서 바로 쓰기 (ONBOARD) — M0 계약·빌드·npm, M1 LLM·설정

너는 RTT 저장소의 작업자 W7이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w7`, 브랜치 `rtt/w7-onboard`.

읽는 순서:
1. `docs/onboard-plan.md` 전체. 이 작업의 구속력 있는 명세다. 3장(계약)과 4장(규칙)이 우선한다.
2. 여기 없는 규칙은 `docs/tasks/COMMON.md`를 따른다(커밋 형식, 보고 방식, 이 PC에서 지킬 것). 소유표는 계획서 2.1이 대신한다.
3. 이 파일.

시작할 때 `git merge main`으로 계획서를 받고, `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다(다르면 작업하지 말고 보고). 이해한 범위를 세 줄로 `progress` 보고한다.
커밋 메시지 끝에 `(ONBOARD)`를 붙인다. 돌려 보지 않은 것은 보고서에 "미검증"이라고 쓴다.

보고 첫 줄 형식: `[W7] ONBOARD-M0 <한 줄 결과> commit=<해시>`, M1은 `[W7] ONBOARD-M1 …`.

## M0 (혼자 먼저 한다)
소유: 계획서 2.1 표의 M0 열 전부(저장소 전체의 기계적 수정 포함).
- 4.1 B-1~B-3 (런타임 내장, `scripts/check-imports.ps1`, 버전 0.3.0과 `--version`, README).
- 4.1 N-1~N-7 (npm 패키지). `C:\Users\user\source\notion`의 스크립트를 가져와 이름만 바꾼다. 그 저장소는 읽기만 한다. `npm publish`·`npm login`·`npm access` 금지. 사용자의 실제 npm 전역 폴더(`%APPDATA%\npm`)에 설치하지 않는다.
- 3.1~3.4 계약을 적힌 그대로 만든다. `CONTRACT_VERSION` 5, `SESSION_CONTRACT_VERSION` 4.
- 3.4 자리와 배선. 동작은 지금 그대로(`OPENAI_API_KEY`로 `gpt-5.4-mini`). `windows` crate 기능 플래그를 `rtt-runtime`에 미리 넣는다. 바꾼 시그니처(`run_tui_app`, `PipelineDeps`, `AssembledRuntime::start_gated`, `SettingsController` 생성)를 보고서 맨 위에 적는다.
- 테스트 K-1~K-3, B-T1, N-T1~N-T3.
- `reports/W7-onboard-M0.md`: 바뀐 계약 목록, 시그니처, 테스트 수 전후, `crt-static` 전후 `rtt.exe` 크기와 import DLL 목록, notion에서 가져온 파일과 바꾼 점, 두 tarball의 크기와 파일 목록, npm 연기 시험 결과, 실행한 명령과 결과, 미검증 항목.
- `scripts\check.ps1`, `cargo build --release -p rtt-tui`, `scripts\check-imports.ps1 target\release\rtt.exe`, `node --test tests/`, `scripts\npm-smoke.ps1` 통과 후 보고서를 커밋하고 `completed` 보고. M1 지시를 기다린다.

## M1 (M0 병합 후, W9·W6와 병렬)
소유: `crates/rtt-llm`, `crates/rtt-store`, `crates/rtt-session`, `crates/rtt-testkit`, `reports/W7-onboard-M1.md`.
- 시작할 때 다시 `git merge main`.
- 4.2 C-1~C-10, 4.3 F-1~F-3, 4.4 SC-1~SC-5. 테스트 C-T1~C-T7, F-T1, SC-T1~SC-T4.
- Anthropic 목록 머리글과 `key_page`는 공식 문서로 확인하고 출처 주소를 보고서에 적는다.
- 실제 호출은 C-10 한도 안에서만 한다. 키는 `OPENAI_API_KEY` 등 이 PC 사용자 환경 변수에서 읽고(이름은 `C:\Users\user\.secrets\README.md`에 있다), 값을 출력하지 않는다. 실제 호출 테스트는 `#[ignore]`로 둔다.
- 보고서: 규칙 ↔ 테스트 표, 공급자별 목록 결과(대화·음성·기타 수, 기본 모델), 시험 호출 결과(추가 필드, 시간), 미검증 항목.

## 공통
- 계약(계획서 3장)의 이름·시그니처를 바꾸지 않는다. 바꿔야 하면 `question`을 보내고, 답이 필요 없는 부분부터 계속한다.
- 실제 장치(라이브 캡션, 마이크, 스피커)를 쓰는 실행과 창을 띄우는 실행을 하지 않는다. 화면 확인은 TestBackend 테스트로 한다.
- 실제 사용자 PATH(`HKCU\Environment`), npm 전역 폴더(`%APPDATA%\npm`), `%LOCALAPPDATA%\RTT`에 쓰지 않는다. 등록부는 읽기만 한다.
- API 키 값을 출력·기록·커밋·보고하지 않는다. 마지막 4글자까지만 써도 된다.
- 사용자가 실행 중인 `rtt.exe`, `LiveCaptions.exe`를 건드리지 않는다.
- push 금지.
