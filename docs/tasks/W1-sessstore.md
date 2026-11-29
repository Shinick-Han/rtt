# W1 지시서 — session seek·기록 읽기 helper (sessstore)

- worktree는 `C:\Users\user\source\RTT\.worktrees\ss1`이고 브랜치는 `rtt/w1-sessstore`이다. 오케스트레이터가 main에서 미리 만든다.
- 읽을 것: `docs/finaltidy-plan.md`의 1.1, 1.2, 1.6, 2.1, 3장, 4장 머리말, 4.1, 4.2, 4.7. `docs/tasks/COMMON.md`에서는 "작업 위치", "이 PC에서 지킬 것", "커밋", "보고" 절을 따른다. "소유 경로" 절 대신 아래 "소유"를 따른다.
- 같은 시간에 W2가 `rtt-pipeline`을, W3이 `rtt-tui`를 고친다. 그쪽 파일은 건드리지 않는다. `rtt-session/src/testing.rs`는 읽기만 한다.
- 보고 첫 줄: `[W1] SESSSTORE <결과> commit=<hash>`

## 소유

- `crates/rtt-session/src/controller.rs` (`#[cfg(test)]` 모듈은 바꾸지 않는다)
- `crates/rtt-session/tests/session_pin_tests.rs` (새 파일)
- `crates/rtt-store/src/history.rs`
- `crates/rtt-store/tests/history_pin_tests.rs` (새 파일)
- `reports/W1-sessstore.md` (새 파일)

## 할 일

1. 시작 보고를 보낸다.
2. 4.1 M1을 하고 커밋한 뒤 진행 보고를 보낸다. 보고에는 커밋 해시와 사례 수를 적는다.
3. 4.2 M2를 하고 커밋한다.
4. 4.7 완료 조건을 확인한다. 보고서를 쓰고 커밋한 뒤 완료 보고를 보낸다.

## 지킬 것

- 계획서 3장을 지킨다. 특히 C-3(`List`·`Player`·`Error` 순서)과 4.2의 "한 곳에만" 목록.
- 기존 테스트가 깨지거나, 지금 동작을 그대로 옮길 수 없는 경우가 있으면 고치지 않는다. 질문 보고를 보낸다.
- 테스트 파일과 폴더는 OS 임시 폴더 아래에 만들고 끝나면 지운다. 사용자의 실제 데이터 폴더(`%APPDATA%` 아래 rtt 폴더 등)를 읽거나 쓰지 않는다.
