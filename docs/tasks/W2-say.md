# W2 지시서 — Say 번역 계약·엔진·지시문 (say)

- worktree: `C:\Users\user\source\RTT\.worktrees\w3`, 브랜치 `rtt/w2-say`
- 읽을 것: `docs/say-plan.md` 전체, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 4장이 대신한다).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. `npm publish`·`npm login`·push 금지.
- 단계별 커밋, 각 커밋에서 `scripts/check.ps1` 통과. 보고 첫 줄: `[Wn] SAY-<단계> <결과> commit=<hash>`.

## 할 일

1. 시작 보고.
2. **M0** (계획서 3.1): `rtt-core` 타입만 넣고 `UiCommand`에서 `Copy` 제거, 깨지는 곳은 `.clone()`이나 참조로만 고친다(동작 변화 없음). 다른 크레이트의 `UiCommand::Compose` 처리는 M0에서는 무시(`_ => {}` 대신 명시적 빈 갈래). 커밋 후 **바로** `[W2] SAY-M0 completed commit=…` 보고하고, 기다리지 말고 M1을 계속한다.
3. **M1** (3.2·3.3): 엔진 처리(`on_compose`, 대기열·동시 2개·우선순위·재시도·비용), `rtt-llm` `compose_system_prompt`와 클라이언트·스위치의 `compose`, `rtt-testkit` 가짜 번역기가 `ComposeRequest`를 기록, 조립(`rtt-runtime`). 6장 W2 테스트. `reports/W2-say-M1.md`(지시문 전문, 언어 표, 새 테스트 목록) 후 보고.

## 지킬 것

- `rtt-tui`는 M0의 컴파일 고침 외에는 고치지 않는다.
- 자막 번역·답장·요약 동작과 지시문은 바꾸지 않는다. 기존 `prompts/` 파일은 그대로, 새 지시문만 추가.
- Say 문장을 history·노트·세션 파일에 쓰지 않는다.
