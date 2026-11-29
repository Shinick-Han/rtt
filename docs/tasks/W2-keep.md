# W2 지시서 — 기록 계약·옛 기록·이전 노트·Markdown 저장 (keep)

- worktree: `C:\Users\user\source\RTT\.worktrees\w3`, 브랜치 `rtt/w2-keep`
- 읽을 것: `docs/keep-plan.md` 전체, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 4장이 대신한다).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. 사용자 데이터 폴더를 건드리지 않는다. `npm publish`·`npm login`·push 금지.
- 단계별 커밋, 각 커밋에서 `scripts/check.ps1` 통과. 보고 첫 줄: `[Wn] KEEP-<단계> <결과> commit=<hash>`.

## 할 일

1. 시작 보고.
2. **M0** (3.1): 타입만 넣고, 다른 크레이트는 새 항목에 명시적 빈 갈래로 컴파일만 맞춘다. 커밋 후 **바로** `[W2] KEEP-M0 completed commit=…` 보고하고 기다리지 말고 M1을 계속한다.
3. **M1** (3.2): 엔진·저장소·노트 읽기·Markdown 쓰기·조립. 저장 폴더와 오늘 날짜 기준을 테스트에서 바꿀 수 있게 주입 지점을 둔다. 6장 W2 테스트. `reports/W2-keep-M1.md`(Markdown 예시 전문, 파일 이름 규칙, 새 테스트 목록) 후 보고.

## 지킬 것

- `rtt-tui`는 M0 컴파일 고침 외에는 고치지 않는다.
- history·노트 파일 형식과 기존 읽기·쓰기 동작을 바꾸지 않는다(읽기 함수 추가만).
