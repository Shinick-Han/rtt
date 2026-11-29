# W1 지시서 — rtt-llm 호출 helper (llmclient)

- worktree는 `C:\Users\user\source\RTT\.worktrees\lc1`이고 브랜치는 `rtt/w1-llmclient`이다. 오케스트레이터가 main에서 미리 만든다.
- 읽을 것: `docs/llm-plan.md`의 1장, 2.1, 3장, 4.1, 4.2, 4.5. `docs/tasks/COMMON.md`에서는 "작업 위치", "이 PC에서 지킬 것", "커밋", "보고" 절을 따른다. "소유 경로" 절 대신 아래 "소유"를 따른다.
- 같은 크레이트에서 W2가 `catalog.rs`를 동시에 고친다. W2의 파일은 건드리지 않는다.
- 보고 첫 줄: `[W1] LLMCLIENT <결과> commit=<hash>`

## 소유

- `crates/rtt-llm/src/client.rs`
- `crates/rtt-llm/src/client/pin_tests.rs` (새 파일)
- `crates/rtt-llm/tests/client_pin_tests.rs` (새 파일)
- `reports/W1-llmclient.md` (새 파일)

## 할 일

1. 시작 보고를 보낸다.
2. 4.1 M1을 하고 커밋한 뒤 진행 보고를 보낸다. 보고에는 커밋 해시와 사례 수를 적는다.
3. 4.2 M2를 하고 커밋한다.
4. 4.5 완료 조건을 확인한다. 보고서를 쓰고 커밋한 뒤 완료 보고를 보낸다.

## 지킬 것

- 계획서 3장을 지킨다. 특히 C-3(로그 문구와 target)과 C-4(키·취소 확인 순서, timeout 필드).
- 기존 테스트가 깨지거나, 지금 동작을 그대로 옮길 수 없는 경우가 있으면 고치지 않는다. 질문 보고를 보낸다.
- 실제 API를 부르지 않는다. 모든 테스트는 `127.0.0.1` 가짜 서버로 하고, 테스트 키는 가짜 문자열을 쓴다. `--ignored`로 돌리지 않는다.
