# W6 지시서 — 언어 선택 (LANG) — M1 화면

너는 RTT 저장소의 작업자 W6다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w6`, 브랜치 `rtt/w6-lang`.

읽는 순서:
1. `docs/lang-plan.md` 전체. 이 작업의 구속력 있는 명세다. 3장(계약)과 4장(규칙)이 우선한다.
2. 여기 없는 규칙은 `docs/tasks/COMMON.md`를 따른다(커밋 형식, 보고 방식, 이 PC에서 지킬 것). 소유표는 계획서 2.1이 대신한다.
3. 이 파일.

시작할 때 `git merge main`으로 계획서를 받고, `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다(다르면 작업하지 말고 보고). 이해한 범위를 세 줄로 `progress` 보고한다.
커밋 메시지 끝에 `(LANG)`을 붙인다. 돌려 보지 않은 것은 보고서에 "미검증"이라고 쓴다.

보고 첫 줄 형식: `[W6] LANG <한 줄 결과> commit=<해시>`.
M0이 `main`에 병합된 뒤 시작한다. `git merge main` 후 `CONTRACT_VERSION`이 4, `SESSION_CONTRACT_VERSION`이 3인지 확인한다(아니면 보고하고 기다린다).

## 소유
`crates/rtt-tui`, `crates/rtt-uicommon`, `reports/W6-lang.md`.
M0이 만든 배선(3.4)은 바꾸지 않는다.

## 할 일
- 4.7 U-L1~U-L7. 테스트 T-1~T-8.
- 세션·게이트 동작은 가짜 백엔드로 시험한다. W7·W9의 결과를 기다리지 않는다.
- 디자인 규칙은 지금 화면 그대로 따른다: 배경 없음, 회색 단계, 빨강은 오류에만, 장식 없음.
- 실제 OpenAI 호출 0회.
- `reports/W6-lang.md`: 규칙 ↔ 테스트 표, 바꾼 파일, 상태 줄·패널의 TestBackend 출력 예(80열, 40열), 실행한 명령과 결과, 미검증 항목.
- `scripts\check.ps1` 통과 후 보고서를 커밋하고 `completed` 보고.

## 공통
- 계약(3장)의 이름·시그니처를 바꾸지 않는다. 바꿔야 하면 `question`을 보내고, 답이 필요 없는 부분부터 계속한다.
- 실제 장치(라이브 캡션, 마이크, 스피커)를 쓰는 실행과 창을 띄우는 실행을 하지 않는다. 화면 확인은 TestBackend 테스트로 한다.
- 실제 등록부(`HKCU\Software\Microsoft\LiveCaptions`)를 읽는 것은 괜찮지만 쓰지 않는다.
- 사용자가 실행 중인 `rtt-tui.exe`, `rtt.exe`, `LiveCaptions.exe`를 건드리지 않는다.
- push 금지.
