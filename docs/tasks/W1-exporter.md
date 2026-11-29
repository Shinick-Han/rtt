# W1 지시서 — export 결과 처리 helper (exporter)

- worktree는 `C:\Users\user\source\RTT\.worktrees\ex1`이고 브랜치는 `rtt/w1-exporter`이다. 오케스트레이터가 main에서 미리 만든다.
- 읽을 것: `docs/exporter-plan.md`의 1~4장. `docs/tasks/COMMON.md`에서는 "작업 위치", "이 PC에서 지킬 것", "커밋", "보고" 절을 따른다. "소유 경로" 절 대신 아래 "소유"를 따른다.
- 보고 첫 줄: `[W1] EXPORTER <결과> commit=<hash>`

## 소유

- `crates/rtt-notes/src/exporter.rs`
- `crates/rtt-notes/src/exporter/pin_tests.rs` (새 파일)
- `reports/W1-exporter.md` (새 파일)

## 할 일

1. 시작 보고를 보낸다.
2. 4장 M1을 하고 커밋한 뒤 진행 보고를 보낸다. 보고에는 커밋 해시와 사례 수를 적는다.
3. 4장 M2를 하고 커밋한다.
4. 완료 조건을 확인한다. 보고서를 쓰고 커밋한 뒤 완료 보고를 보낸다.

## 지킬 것

- 계획서 3장을 지킨다.
- 기존 테스트가 깨지거나, 지금 동작을 그대로 옮길 수 없는 경우가 있으면 고치지 않는다. 질문 보고를 보낸다.
- 실제 Obsidian·Notion CLI를 실행하지 않는다. 모든 테스트는 가짜 runner로 한다.
