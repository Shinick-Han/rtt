# W1 지시서 — 노트 칸 나누기 배치·경계 끌기·설정 (notesplit)

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`, 브랜치 `rtt/w1-notesplit` (main에서 새로 만든다)
- 읽을 것: `docs/notesplit-plan.md` 전체, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 4장이 대신한다).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. 사용자 데이터 폴더를 건드리지 않는다. `npm publish`·`npm login`·push 금지.
- 단계별 커밋, 각 커밋에서 `scripts/check.ps1` 통과. 보고 첫 줄: `[Wn] NSPLIT-<단계> <결과> commit=<hash>`.

## 할 일

1. 시작 보고.
2. **C0** (3.1): 타입·`notes_split` 함수(3.2 규칙까지 넣어도 된다)·enum 갈래·`render_notes_content` 인자. 커밋 후 **바로** `[W1] NSPLIT-C0 completed commit=…` 보고하고 M1을 계속한다.
3. **M1** (3.2·3.3·3.5, README, 0.11.0): 6장 W1 테스트. `reports/W1-notesplit-M1.md`(바뀐 함수, 새 테스트, 경계 위치 캡처) 후 보고.

## 지킬 것

- `screens/live/notes.rs`의 그리기 본문, 초점·스크롤 키는 W2 몫이다. C0의 인자 추가 외에는 손대지 않는다.
- 요약이 Idle일 때 `live_layout` 결과가 지금과 같아야 한다.
