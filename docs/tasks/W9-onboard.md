# W9 지시서 — 받아서 바로 쓰기 (ONBOARD) — M1 자격 증명·라이브 캡션 첫 설정·엔진

너는 RTT 저장소의 작업자 W9이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w9`, 브랜치 `rtt/w9-onboard`.

읽는 순서:
1. `docs/onboard-plan.md` 전체. 이 작업의 구속력 있는 명세다. 3장(계약)과 4장(규칙)이 우선한다.
2. 여기 없는 규칙은 `docs/tasks/COMMON.md`를 따른다(커밋 형식, 보고 방식, 이 PC에서 지킬 것). 소유표는 계획서 2.1이 대신한다.
3. 이 파일.

시작할 때 `git merge main`으로 계획서를 받고, `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다(다르면 작업하지 말고 보고). 이해한 범위를 세 줄로 `progress` 보고한다.
커밋 메시지 끝에 `(ONBOARD)`를 붙인다. 돌려 보지 않은 것은 보고서에 "미검증"이라고 쓴다.

보고 첫 줄 형식: `[W9] ONBOARD-M1 <한 줄 결과> commit=<해시>`.

## M1 (M0 병합 후, W7·W6와 병렬)
소유: `crates/rtt-runtime`, `crates/rtt-captions`, `crates/rtt-pipeline`, `reports/W9-onboard-M1.md`.
- 4.5 I-1~I-3, 4.6 L-1~L-5, 4.7 E-1~E-2. 테스트 I-T1, L-T1~L-T2, E-T1~E-T2.
- 배선(3.4)은 M0이 만든 그대로 쓴다. 바꿔야 하면 `question`.
- I-3을 지킨다: 자격 증명 왕복 테스트(I-T1)는 `#[ignore]`로 두고, 한 번 직접 돌려 결과를 보고서에 적는다(target은 `RTT/test-<난수>`, 끝에서 지움).
- `ConsentHelper`는 실제로 라이브 캡션을 띄워 보지 않는다(창이 뜬다). 가짜 백엔드 테스트만 하고, 실제 동작은 보고서에 "미검증(P-O1)"으로 적는다.
- 보고서: 규칙 ↔ 테스트 표, `unsafe` 블록 목록과 SAFETY 근거, 실제로 돌린 것과 미검증 항목.

## 공통
- 계약(계획서 3장)의 이름·시그니처를 바꾸지 않는다. 바꿔야 하면 `question`을 보내고, 답이 필요 없는 부분부터 계속한다.
- 실제 장치(라이브 캡션, 마이크, 스피커)를 쓰는 실행과 창을 띄우는 실행을 하지 않는다. 화면 확인은 TestBackend 테스트로 한다.
- 실제 사용자 PATH(`HKCU\Environment`), npm 전역 폴더(`%APPDATA%\npm`), `%LOCALAPPDATA%\RTT`에 쓰지 않는다. 등록부는 읽기만 한다.
- API 키 값을 출력·기록·커밋·보고하지 않는다. 마지막 4글자까지만 써도 된다.
- 사용자가 실행 중인 `rtt.exe`, `LiveCaptions.exe`를 건드리지 않는다.
- push 금지.
