# W1 지시서 — Markdown 요약 렌더러 합치기 (mdrender)

- worktree는 `C:\Users\user\source\RTT\.worktrees\md1`이고 브랜치는 `rtt/w1-mdrender`다. 오케스트레이터가 main에서 미리 만든다.
- 읽을 것: `docs/mdrender-plan.md` 전체, `docs/tasks/COMMON.md`. COMMON.md에서는 "작업 위치", "이 PC에서 지킬 것", "커밋", "보고" 절을 따른다. "소유 경로" 절 대신 아래 "소유"를 따른다.
- 보고 첫 줄: `[W1] MDRENDER <결과> commit=<hash>`

## 소유

- `crates/rtt-tui/src/markdown.rs`(새 파일), `crates/rtt-tui/src/markdown_golden_tests.rs`(새 파일)
- `crates/rtt-tui/src/lib.rs`: `mod` 줄 두 개만
- `crates/rtt-tui/src/screens/live/notes.rs`, `crates/rtt-tui/src/screens/range_summary.rs`, `crates/rtt-tui/src/selection.rs`: Markdown 함수와 그 호출 줄, import만
- `reports/W1-mdrender.md`

## 할 일

1. 시작 보고를 보낸다.
2. 계획서 4장 M1을 하고 커밋한다. 제품 코드는 가시성만 바꾼다.
3. 계획서 4장 M2를 하고 커밋한다. 고정 출력 테스트의 기대값은 바꾸지 않는다.
4. 완료 조건을 확인한다. 보고서를 쓰고 커밋한 뒤 완료 보고를 보낸다.

## 지킬 것

- 계획서 C-3을 지킨다.
- 기존 테스트가 깨지거나, 지금 동작을 그대로 옮길 수 없는 경우가 있으면 고치지 않는다. 질문 보고를 보낸다.
