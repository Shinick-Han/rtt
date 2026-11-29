# W3 지시서 — status bar·live 칸 helper (tuitidy)

- worktree는 `C:\Users\user\source\RTT\.worktrees\tu3`이고 브랜치는 `rtt/w3-tuitidy`이다. 오케스트레이터가 main에서 미리 만든다.
- 읽을 것: `docs/finaltidy-plan.md`의 1.5, 1.6, 2.3, 3장, 4장 머리말, 4.5, 4.6, 4.7. `docs/tasks/COMMON.md`에서는 "작업 위치", "이 PC에서 지킬 것", "커밋", "보고" 절을 따른다. "소유 경로" 절 대신 아래 "소유"를 따른다.
- 같은 시간에 W1이 `rtt-session`·`rtt-store`를, W2가 `rtt-pipeline`을 고친다. 그쪽 파일은 건드리지 않는다. `rtt-tui/src/test_support.rs`는 읽기만 한다.
- 보고 첫 줄: `[W3] TUITIDY <결과> commit=<hash>`

## 소유

- `crates/rtt-tui/src/chrome/status_bar.rs`
- `crates/rtt-tui/src/chrome/status_bar/pin_tests.rs` (새 파일)
- `crates/rtt-tui/src/screens/live/render.rs`
- `crates/rtt-tui/src/screens/live/mouse.rs`
- `crates/rtt-tui/src/screens/live/pin_tests.rs` (새 파일)
- `crates/rtt-tui/src/screens/live/mod.rs`: `#[cfg(test)] mod pin_tests;` 한 줄만
- `reports/W3-tuitidy.md` (새 파일)

## 할 일

1. 시작 보고를 보낸다.
2. 4.5 M1을 하고 커밋한 뒤 진행 보고를 보낸다. 보고에는 커밋 해시와 사례 수를 적는다.
3. 4.6 M2를 하고 커밋한다.
4. 4.7 완료 조건을 확인한다. 보고서를 쓰고 커밋한 뒤 완료 보고를 보낸다.

## 지킬 것

- 계획서 3장을 지킨다. 특히 C-3(선택 시작 순서)과 U-1의 스크롤바·시간 이동 차이.
- 기존 테스트가 깨지거나, 지금 동작을 그대로 옮길 수 없는 경우가 있으면 고치지 않는다. 질문 보고를 보낸다.
- 테스트 파일과 폴더는 OS 임시 폴더 아래에 만들고 끝나면 지운다. 사용자의 실제 데이터 폴더(`%APPDATA%` 아래 rtt 폴더 등)를 읽거나 쓰지 않는다.
