# W2 지시서 — 엔진·노트 정리 (split)

- worktree: `C:\Users\user\source\RTT\.worktrees\w3`, 브랜치 `rtt/w2-split`
- 읽을 것: `docs/split-plan.md` 전체, `docs/atlas-review.md` 4장·10장, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 6장이 대신한다).

## 할 일

1. 시작 보고(문서를 다 읽었다는 것 + 이해한 범위 세 줄).
2. **M1** (계획서 4.2): `on_sentence_update` 분할, `NotesManager` 결과 처리 분할, `rtt-pipeline`·`rtt-notes`의 `too_many_arguments` 정리, `propose_*`·`merge_*_proposal` 공통 덩어리 분리. 나누기 전 덮이지 않는 갈래는 고정 테스트 먼저(P-3). 단계별 커밋, 각 커밋에서 `check.ps1` 통과. 보고 전에 `git merge main`. `reports/W2-split.md`(나눈 함수 표: 전 줄 수 → 후, 새 인자 묶음 구조체, 이름이 바뀐 테스트, 예외) 작성 후 `completed` 보고.

## 지킬 것

- 사용자에게 보이는 동작을 바꾸지 않는다(계획서 3장 P-1~P-4, 9장 2항). 번역 요청 순서·조건, 비용 집계, 노트 CLI 인자 목록과 순서를 한 글자도 바꾸지 않는다.
- `prompts/` 금지. 공개 `pub` 시그니처 변경 금지(P-1).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. `npm publish`·`npm login` 금지. push 금지.
- 보고 첫 줄: `[W2] SPLIT-M1 <결과> commit=<hash>`.
