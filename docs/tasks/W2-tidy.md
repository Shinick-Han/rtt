# W2 지시서 — 작은 정리 (tidy)

- worktree는 `C:\Users\user\source\RTT\.worktrees\td2`이고 브랜치는 `rtt/w2-tidy`이다. 오케스트레이터가 main에서 미리 만든다.
- 읽을 것: `docs/tidy-plan.md`의 2장, 3장, 4장. `docs/tasks/COMMON.md`에서는 "작업 위치", "이 PC에서 지킬 것", "커밋", "보고" 절을 따른다. "소유 경로" 절 대신 아래 "소유"를 따른다.
- 보고 첫 줄: `[W2] TIDY <결과> commit=<hash>`
- 같은 시간에 W1이 다른 worktree에서 `docs/tidy-plan.md` 1장을 한다. W1의 파일(`notes.rs`, `selection.rs`, `lib.rs` 등)은 건드리지 않는다.

## 소유

`docs/tidy-plan.md` 4장의 W2 줄을 따른다.

## 할 일

1. 시작 보고를 보낸다.
2. T-1, T-2, T-3을 이 순서로 하고, 하나 끝날 때마다 커밋한다.
3. 2.1의 조건을 확인한다. 조건은 셋이다.
   - `scripts\check.ps1`가 통과한다.
   - 테스트 이름 목록이 main과 같다.
   - `cargo check --workspace --all-targets`에 경고가 없다.
4. 보고서를 쓰고 커밋한 뒤 완료 보고를 보낸다.

## 지킬 것

- 계획서 2.1과 3장을 지킨다.
- 기존 테스트가 깨지거나, 표에 없는 곳을 고쳐야 하는 경우가 있으면 고치지 않는다. 질문 보고를 보낸다.
