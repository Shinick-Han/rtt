# W7 지시서 — 언어 선택 (LANG) — M0 계약·창 버전 제거, M1 LLM·세션

너는 RTT 저장소의 작업자 W7이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w7`, 브랜치 `rtt/w7-lang`.

읽는 순서:
1. `docs/lang-plan.md` 전체. 이 작업의 구속력 있는 명세다. 3장(계약)과 4장(규칙)이 우선한다.
2. 여기 없는 규칙은 `docs/tasks/COMMON.md`를 따른다(커밋 형식, 보고 방식, 이 PC에서 지킬 것). 소유표는 계획서 2.1이 대신한다.
3. 이 파일.

시작할 때 `git merge main`으로 계획서를 받고, `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다(다르면 작업하지 말고 보고). 이해한 범위를 세 줄로 `progress` 보고한다.
커밋 메시지 끝에 `(LANG)`을 붙인다. 돌려 보지 않은 것은 보고서에 "미검증"이라고 쓴다.

보고 첫 줄 형식: `[W7] LANG-M0 <한 줄 결과> commit=<해시>`, M1은 `[W7] LANG-M1 …`.

## M0 (혼자 먼저 한다)
소유: 계획서 2.1 표의 M0 열 전부(저장소 전체의 기계적 수정 포함).
- 4.1 R-1~R-8 (창 버전 제거, 문서 이동, 실행 파일 이름 `rtt`).
- 3.1, 3.2, 3.3 계약을 적힌 그대로 만든다. `CONTRACT_VERSION` 4, `SESSION_CONTRACT_VERSION` 3.
- 3.4 자리와 배선. 동작은 지금 그대로(영어 → 한국어). 바꾼 시그니처(`start_gated`, `PipelineDeps`, `SessionControllerConfig`, 러너)를 보고서 맨 위에 적는다.
- 테스트 K-1, K-2.
- `reports/W7-lang-M0.md`: 지운 crate·테스트, 바뀐 계약 목록, 테스트 수 전후, 실행한 명령과 결과, 미검증 항목.
- `scripts\check.ps1`과 `cargo build --release -p rtt-tui` 통과 후 보고서를 커밋하고 `completed` 보고. M1 지시를 기다린다.

## M1 (M0 병합 후, W9·W6와 병렬)
소유: `crates/rtt-llm`, `crates/rtt-session`, `crates/rtt-testkit`, `reports/W7-lang-M1.md`.
- 시작할 때 다시 `git merge main`.
- 4.2 L-1~L-5, 4.3 S-L1~S-L5. 테스트 L-T1~L-T5, S-T1~S-T6.
- 실제 OpenAI 호출은 8회까지(L-5). 키 값을 출력하거나 기록하지 않는다.
- 보고서: 규칙 ↔ 테스트 표, 렌더된 en → ko 번역·답변 프롬프트 전문, ko → ko 답변 프롬프트 전문, 실제 호출 입력·출력·비용 추정, 미검증 항목.

## 공통
- 계약(3장)의 이름·시그니처를 바꾸지 않는다. 바꿔야 하면 `question`을 보내고, 답이 필요 없는 부분부터 계속한다.
- 실제 장치(라이브 캡션, 마이크, 스피커)를 쓰는 실행과 창을 띄우는 실행을 하지 않는다. 화면 확인은 TestBackend 테스트로 한다.
- 실제 등록부(`HKCU\Software\Microsoft\LiveCaptions`)를 읽는 것은 괜찮지만 쓰지 않는다.
- 사용자가 실행 중인 `rtt-tui.exe`, `rtt.exe`, `LiveCaptions.exe`를 건드리지 않는다.
- push 금지.
