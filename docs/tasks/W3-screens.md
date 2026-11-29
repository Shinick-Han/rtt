# W3 지시서 — Settings (screens)

- worktree: `C:\Users\user\source\RTT\.worktrees\w4`, 브랜치 `rtt/w3-screens`
- 읽을 것: `docs/screens-plan.md` 전체, `docs/atlas-review.md` 2장, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 6장이 대신한다).

## 할 일

1. 시작 보고. M0이 main에 병합됐다는 지시를 받은 뒤 시작한다(그 전에는 계획서와 지금 코드를 읽기만 한다).
2. `git merge main`으로 M0을 받는다.
3. 계획서 5.2 W3: `SettingsOverview`와 하위 화면 다섯 개 바인딩 전환과 `perform`, `handle_settings_key`(421줄)·`render_settings_tab_content`(662줄) 분할, `too_many_arguments` 3곳 정리. 하위 화면 안내 줄은 화면 안에 그려지므로(지금 바닥 안내 줄은 비어 있음) 그 안쪽 안내 문구도 바인딩에서 만든다. 캡처가 덮지 않는 상태는 전환 전에 고정 테스트를 먼저 추가(계획서 8장).
4. 보고 전에 `git merge main`. `reports/W3-screens.md` 작성 후 `completed` 보고.

## 지킬 것

- 사용자에게 보이는 동작을 바꾸지 않는다. 판정: `reports/*-captures.md`와 `crates/rtt-tui/tests` 무변경, 기존 테스트 통과(계획서 9장).
- 소유 범위: `screens/settings/**`, `keymap.rs`의 `Action`에 `// W3` 표시 한 줄 추가(계획서 6장). 밖을 고쳐야 하면 질문 보고(C-CCR).
- 함수 본문을 옮길 때 로직을 "개선"하지 않는다. 분할은 본문을 그대로 나눈 함수로만.
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. `npm publish`·`npm login` 금지.
- 보고 첫 줄: `[W3] SCREENS-<단계> <결과> commit=<hash>`.
