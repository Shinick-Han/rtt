# W2 지시서 — 노트 칸 나누기 그리기·스크롤·초점·선택 (notesplit)

- worktree: `C:\Users\user\source\RTT\.worktrees\w3`, 브랜치 `rtt/w2-notesplit` (main에서 새로 만든다)
- 읽을 것: `docs/notesplit-plan.md` 전체, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 4장이 대신한다).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. 사용자 데이터 폴더를 건드리지 않는다. `npm publish`·`npm login`·push 금지.
- 단계별 커밋, 각 커밋에서 `scripts/check.ps1` 통과. 보고 첫 줄: `[Wn] NSPLIT-<단계> <결과> commit=<hash>`.

## 할 일

1. 시작 보고. 오케스트레이터가 C0이 main에 들어왔다고 알릴 때까지는 코드를 읽기만 한다.
2. 알림을 받으면 main을 합치고 **M1** (3.4): 6장 W2 테스트. 요약 있는 기존 캡처·테스트가 바뀌어야 하면 **고치기 전에** 목록을 보고한다. `reports/W2-notesplit-M1.md`(바뀐 함수, 새 테스트, 120×30·80×24 캡처) 후 보고.

## 지킬 것

- `layout.rs`·`config.rs`·`render.rs`·`hit.rs`는 고치지 않는다(W1 몫).
- `NotesSplit.summary == None` 경로는 지금 코드와 같은 화면이어야 한다.
