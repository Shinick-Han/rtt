# W2 지시서 — 스크롤바 끌기: 공용 계약 + Live 칸 (sbdrag)

- worktree: `C:\Users\user\source\RTT\.worktrees\w3`. 브랜치 `rtt/w2-sbdrag`를 지금 main에서 새로 만든다.
- 읽을 것: `docs/sbdrag-plan.md` 전체, `docs/tasks/COMMON.md`
- 금지: 창 띄우기, 실제 장치·LLM·노트 CLI 호출, 사용자 데이터 폴더 건드리기, `npm publish`·`npm login`·push
- 단계마다 커밋하고, 커밋마다 `scripts/check.ps1`을 통과시킨다.
- 보고 첫 줄 형식: `[W2] SBDRAG-<단계> <결과> commit=<hash>`

## 할 일

1. **C0** (계획서 3장): 커밋하고 `[W2] SBDRAG-C0 completed`로 즉시 보고한다. 오케스트레이터가 합쳤다고 알려 주면 main을 받는다.
2. **M1** (2장 Live 칸, 5장 W2 테스트, README 한 줄): `reports/W2-sbdrag-M1.md`에 바뀐 함수, 새 테스트, 120×30 캡처 한 장을 적은 뒤 보고한다.

## 지킬 것

- 스크롤은 기존 스크롤 함수를 써서 차이만큼 움직인다(SB-4). `scroll_top`을 직접 덮어쓰지 않는다.
- 스크롤바 모양은 바꾸지 않는다(SB-8). 기존 캡처의 diff가 0이어야 한다.
