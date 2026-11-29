# W1 지시서 — 작은 정리 (refactor M1)

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`, 브랜치 `rtt/w1-refactor`
- 읽을 것: `docs/refactor-plan.md` 전체(특히 3.1, 4, 5, 8장), `docs/atlas-review.md` 5장, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 5장이 대신한다).

## 할 일

1. 시작 보고(문서를 다 읽었다는 것 + 이해한 범위 세 줄).
2. 4장 C-1: 죽은 함수 12개를 하나씩 `rg -w`로 다시 확인하고 지운다. 참조가 있으면 지우지 말고 보고서에 적는다.
3. 4장 C-2: 중복 3쌍 통합. 본문이 다르면 합치지 말고 보고.
4. 3.1 T-1~T-5: `testing` feature. `rtt-session`, `rtt-tui`. 이 모듈을 쓰는 모든 크레이트(`rtt-session`, `rtt-tui`, 그리고 `rtt-runtime`이 쓰게 되면 W2가 맡음)의 테스트가 그대로 돌아야 한다.
5. 4장 C-3: 캡처 버전 분리. `0.7.9` 임시 확인 후 되돌림.
6. 8장 수용 기준 확인 후 `reports/W1-refactor.md` 작성, 보고: `[W1] REFACTOR-M1 <결과> commit=<hash>`.

## 지킬 것

- 동작·문구·화면을 바꾸지 않는다. 바꿔야 할 것 같으면 질문 보고.
- 소유 범위(계획서 5장) 밖을 고치지 않는다. 특히 `rtt-runtime`, `rtt-tui/src/{main.rs, runner.rs}`, `rtt-tui/Cargo.toml`의 `[dependencies]`는 W2 몫이다.
- 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. 창 띄우기 금지. `npm publish`·`npm login` 금지.
