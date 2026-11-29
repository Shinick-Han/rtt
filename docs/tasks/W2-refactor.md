# W2 지시서 — 조립 코드를 rtt-runtime으로 (refactor M1)

- worktree: `C:\Users\user\source\RTT\.worktrees\w3` (the `w2` folder is in use by the orchestrator session), 브랜치 `rtt/w2-refactor`
- 읽을 것: `docs/refactor-plan.md` 전체(특히 2, 3.2, 5, 7, 8장), `docs/atlas-review.md` 3장, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 5장이 대신한다).

## 할 일

1. 시작 보고(문서를 다 읽었다는 것 + 이해한 범위 세 줄).
2. 3.2 표의 항목을 `rtt_runtime::app`으로 옮긴다. 시그니처·동작·로그 문구는 그대로(A-3).
3. `rtt-tui`가 하위 크레이트 대신 `rtt_runtime::app`을 쓰게 하고, `rtt-tui/Cargo.toml` `[dependencies]`를 A-1의 넷으로 줄인다. 옛 이름은 `pub use` 별칭으로 남긴다(A-2).
4. 옮긴 함수의 단위 테스트를 `rtt-runtime`으로 옮긴다(A-4).
5. `scripts/check-deps.mjs`를 만들고 `check.ps1`에 넣는다(A-5). 실패 경로 한 번 확인(7장).
6. 보고 전에 `git merge main`(W1이 먼저 병합됐을 수 있음).
7. 8장 수용 기준 확인 후 `reports/W2-refactor.md` 작성, 보고: `[W2] REFACTOR-M1 <결과> commit=<hash>`. 보고서에 `rtt-tui` 일반 의존 전후 목록을 적는다.

## 지킬 것

- 동작·문구·시작 순서를 바꾸지 않는다. 바꿔야 할 것 같으면 질문 보고.
- 소유 범위(계획서 5장) 밖을 고치지 않는다. 특히 `testing` feature 정의, 죽은 함수 삭제, 중복 통합, 캡처 테스트는 W1 몫이다.
- 테스트 파일은 import 줄만 고친다.
- 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. 창 띄우기 금지. `npm publish`·`npm login` 금지.
