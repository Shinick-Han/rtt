# W1 지시서 — Notes 칸 짝 맞추기 (notespane)

- worktree는 `C:\Users\user\source\RTT\.worktrees\np1`이고 브랜치는 `rtt/w1-notespane`이다. 오케스트레이터가 main에서 미리 만든다.
- 읽을 것: `docs/tidy-plan.md`의 1장, 3장, 4장. `docs/tasks/COMMON.md`에서는 "작업 위치", "이 PC에서 지킬 것", "커밋", "보고" 절을 따른다. "소유 경로" 절 대신 아래 "소유"를 따른다.
- 보고 첫 줄: `[W1] NOTESPANE <결과> commit=<hash>`
- 같은 시간에 W2가 다른 worktree에서 `docs/tidy-plan.md` 2장을 한다. W2의 파일은 건드리지 않는다.

## 소유

`docs/tidy-plan.md` 4장의 W1 줄을 따른다.

## 할 일

1. 시작 보고를 보낸다.
2. 1.4 M1을 하고 커밋한 뒤 진행 보고를 보낸다. 보고에는 커밋 해시와 사례 수를 적는다.
3. 1.4 M2를 하고 커밋한다.
4. 완료 조건을 확인한다. 보고서를 쓰고 커밋한 뒤 완료 보고를 보낸다.

## 지킬 것

- 계획서 1.3과 3장을 지킨다.
- 기존 테스트가 깨지거나, 지금 동작을 그대로 옮길 수 없는 경우가 있으면 고치지 않는다. 질문 보고를 보낸다.
