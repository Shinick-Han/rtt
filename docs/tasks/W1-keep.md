# W1 지시서 — 옛 기록 이어 보기·이전 노트·저장 칸 (keep)

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`, 브랜치 `rtt/w1-keep`
- 읽을 것: `docs/keep-plan.md` 전체, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 4장이 대신한다).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. 사용자 데이터 폴더를 건드리지 않는다. `npm publish`·`npm login`·push 금지.
- 단계별 커밋, 각 커밋에서 `scripts/check.ps1` 통과. 보고 첫 줄: `[Wn] KEEP-<단계> <결과> commit=<hash>`.

## 할 일

1. 시작 보고.
2. **M1** (3.3, 3.4에서 `Selection` 줄 제외): 3.1 타입은 계획서 정의대로 쓰고, W2 M0가 main에 들어왔다는 지시가 오면 `git merge main`. 6장 W1 테스트. `reports/W1-keep-M1.md` 후 보고, 지시를 기다린다.
3. **M2** (지시 후): `git merge main`, 저장 칸 `Selection` 줄을 `selection_time_range()`로 연결, README 절과 Keys 표, 0.10.0, Live 캡처 새 절 추가. `reports/W1-keep-M2.md` 후 보고.

## 지킬 것

- W3 소유(`selection.rs`, `hit.rs`, `screens/live/{mouse,say}.rs`, 붙여넣기)는 고치지 않는다.
- `HistoryOlder`를 붙일 때 보던 줄이 움직이지 않는다는 것을 테스트로 고정한다.
