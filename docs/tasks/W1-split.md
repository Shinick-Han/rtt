# W1 지시서 — 첫 실행 화면·실행 루프 정리, 키 바꾸기 (split)

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`, 브랜치 `rtt/w1-split`
- 읽을 것: `docs/split-plan.md` 전체, `docs/atlas-review.md` 4장·10장, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 6장이 대신한다).

## 할 일

1. 시작 보고(문서를 다 읽었다는 것 + 이해한 범위 세 줄).
2. **M1** (계획서 4.1): 첫 실행 화면 키맵 전환(새 컨텍스트, 바인딩, 안내 줄, 불변식 전수), `render_onboarding_in_buffer` 분할, `runner.rs` 큰 함수와 `too_many_arguments` 정리. 나누기 전 덮이지 않는 갈래는 고정 테스트 먼저(P-3). 단계별 커밋, 각 커밋에서 `check.ps1` 통과. `reports/W1-split-M1.md`(나눈 함수 표: 전 줄 수 → 후, 이름이 바뀐 테스트, 예외) 작성 후 `completed` 보고. 그다음 지시를 기다린다.
3. **M2** (지시를 받은 뒤, 계획서 5장): `git merge main` 후 키 바꾸기, `rtt --keys`, README `Keys` 절, 0.8.0. `reports/W1-split-M2.md`(런타임 키맵 방식, 알림 문구 목록, 새 테스트 목록, 80×24·52×16에서 사용자 지정 예시 안내 줄 캡처를 보고서 안에 텍스트로) 작성 후 보고.

## 지킬 것

- M1은 사용자에게 보이는 동작을 바꾸지 않는다(계획서 3장 P-1~P-4, 9장 2항).
- 터미널 원상복구 순서를 모든 종료 경로에서 지킨다(4.1).
- M2에서 `crates/rtt-session/src/config.rs`는 `"keys"` 읽기만 더한다. 기존 키 읽기, 모르는 키 보존, 깨진 파일 덮어쓰지 않기를 그대로 둔다.
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. `npm publish`·`npm login` 금지. push 금지.
- 보고 첫 줄: `[W1] SPLIT-<단계> <결과> commit=<hash>`.
