# W1 지시서 — 키맵 뼈대·Live·틀·마무리 (screens)

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`, 브랜치 `rtt/w1-screens`
- 읽을 것: `docs/screens-plan.md` 전체, `docs/atlas-review.md` 2장, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 6장이 대신한다).

## 할 일

1. 시작 보고(문서를 다 읽었다는 것 + 이해한 범위 세 줄).
2. **M0** (계획서 5.1): 옮기기 → 필드 나누기 → `apply_session_update` 분배 → 키맵 뼈대(`Global`, `LiveIdle` 예시 전환) → `RenderCtx`. 단계별 커밋, 각 커밋에서 `check.ps1` 통과. `reports/W1-screens-M0.md`(옮긴 파일 표, 이름이 바뀐 테스트 표, 4.1 계약에서 다듬은 점) 작성 후 `completed` 보고. 그다음 지시를 기다린다.
3. **M1** (지시를 받은 뒤, 5.2 W1): Live 컨텍스트 전부 바인딩 전환, 작은 창 footer, `render_framed`·`render_status_bar`·Live 렌더 분할. 보고.
4. **M2** (지시를 받은 뒤, 5.3): 옛 코드 제거, 불변식 테스트 I-1~I-3, 크기 보고. 보고.

## 지킬 것

- 사용자에게 보이는 동작을 바꾸지 않는다. 판정: `reports/*-captures.md`와 `crates/rtt-tui/tests` 무변경, 기존 테스트 통과(계획서 9장).
- 소유 범위: M0은 `crates/rtt-tui/src` 전체, M1은 `keymap.rs`·`chrome/**`·`state/**`·`screens/live/**`, M2는 `crates/rtt-tui/src` 전체(계획서 6장). 밖을 고쳐야 하면 질문 보고(C-CCR).
- 함수 본문을 옮길 때 로직을 "개선"하지 않는다. 분할은 본문을 그대로 나눈 함수로만.
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. `npm publish`·`npm login` 금지.
- 보고 첫 줄: `[W1] SCREENS-<단계> <결과> commit=<hash>`.
