# W2 지시서 — 선택 중 휠 스크롤 (wheelsel)

- worktree: `C:\Users\user\source\RTT\.worktrees\w3`, 브랜치 `rtt/w2-wheelsel` (지금 main에서 새로 만든다)
- 읽을 것: `docs/wheelsel-plan.md` 전체, `docs/tasks/COMMON.md`(작업 위치, 이 PC 규칙, 커밋, 보고). 소유표는 계획서 4장이 대신한다.
- 금지: 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출, 사용자 데이터 폴더 건드리기, `npm publish`·`npm login`·push.
- 단계별로 커밋하고, 각 커밋에서 `scripts/check.ps1`이 통과해야 한다. 보고 첫 줄 형식: `[W2] WHEELSEL-<단계> <결과> commit=<hash>`.

## 할 일

1. 시작 보고.
2. **M1**: 계획서 2·3장과 5장 테스트를 하고, README에 한 줄을 더한다. `reports/W2-wheelsel-M1.md`에 다음을 적은 뒤 보고한다.
   - C-1에서 고른 방식
   - 바뀐 함수
   - 새 테스트
   - 할당 없음 근거

## 지킬 것

- 기존 테스트와 캡처는 바꾸지 않는다. 바꿔야 하면 고치기 전에 목록을 보고한다.
- 선택 중이 아닐 때의 휠과 경계 끌기 동작은 지금과 같아야 한다.
