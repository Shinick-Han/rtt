# W1 지시서 — 공용 타입·노트 작업자 이어 쓰기·이전 노트 머리말 (resume)

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`, 브랜치 `rtt/w1-resume` (main에서 새로 만든다)
- 읽을 것: `docs/resume-plan.md` 전체, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 4장이 대신한다).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. 사용자 데이터 폴더를 건드리지 않는다. `npm publish`·`npm login`·push 금지.
- 단계별 커밋, 각 커밋에서 `scripts/check.ps1` 통과. 보고 첫 줄: `[Wn] RESUME-<단계> <결과> commit=<hash>`.

## 할 일

1. 시작 보고.
2. **C0** (3.1): `NoteEvent::Resumed`, `load_previous_note_record`(그리고 `load_previous_note`를 그 위에 다시 쓰기), 다른 크레이트는 새 갈래에 명시적 빈 갈래로 컴파일만 맞춘다. 커밋 후 **바로** `[W1] RESUME-C0 completed commit=…` 보고하고 기다리지 말고 M1을 계속한다.
3. **M1** (3.3 노트 작업자·TUI, README): 6장 W1 테스트. `reports/W1-resume-M1.md`(바뀐 함수, 새 테스트 목록, 머리말 캡처 120×30·80×24) 후 보고.

## 지킬 것

- `rtt-pipeline`·`rtt-runtime`은 C0 컴파일 고침 외에는 고치지 않는다.
- `Started` 처리, 노트 파일 형식, 내보내기 코드는 바꾸지 않는다(`Resumed` 갈래 추가만).
