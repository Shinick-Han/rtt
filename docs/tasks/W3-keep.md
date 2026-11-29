# W3 지시서 — 칸별 끌어서 선택·Ctrl+C·Ctrl+V (keep)

- worktree: `C:\Users\user\source\RTT\.worktrees\w4`, 브랜치 `rtt/w3-keep`
- 읽을 것: `docs/keep-plan.md` 전체, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 4장이 대신한다).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. 사용자 데이터 폴더를 건드리지 않는다. `npm publish`·`npm login`·push 금지.
- 단계별 커밋, 각 커밋에서 `scripts/check.ps1` 통과. 보고 첫 줄: `[Wn] KEEP-<단계> <결과> commit=<hash>`.

## 할 일

1. 시작 보고.
2. **M1** (3.5): `selection.rs`, 끌기 선택 제스처, 칸별 `SelectableLines`, 강조, `Ctrl+C` 복사 갈래, Esc, 붙여넣기(`Event::Paste`·`Ctrl+V`·`read_text_from_clipboard`), `selection_time_range()`. W2 M0가 main에 들어왔다는 지시가 오면 `git merge main`. 6장 W3 테스트. `reports/W3-keep-M1.md` 후 보고.

## 지킬 것

- W1 소유 파일(`screens/live/{mod,keys,notes,render}.rs` 등)에서는 `SelectableLines` 채우기와 강조 호출만 더한다.
- 그냥 누르기(움직이지 않은 클릭)의 지금 동작, 경계 끌기, Shift+끌기 터미널 선택을 그대로 둔다.
- `Ctrl+C`는 메인 탭에서 복사 전용이다(선택 없으면 아무 일 없음, 종료하지 않음). 글자 입력 화면의 `Ctrl+C`는 그대로 둔다(계획서 3.5). 기존 테스트 중 메인 탭 `Ctrl+C` 종료를 단언하는 것이 있으면 지우지 말고 보고서에 적고 질문한다.
