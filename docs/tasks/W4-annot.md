# W4 지시서 — annot 메모 입력·노트 칸 고르기·지우기 (M1)

- worktree: `C:\Users\user\source\RTT\.worktrees\w5`
- 브랜치: `rtt/w4-annot`. C0이 main에 합쳐졌다는 알림을 받은 뒤 main에서 만든다: `git switch -c rtt/w4-annot main`. 그 전에는 코드를 읽기만 한다.
- 읽을 것: `docs/annot-plan.md` 전체, `docs/clearprev-plan.md`, `docs/tasks/COMMON.md`
- 금지:
  - 창 띄우기
  - 실제 장치·LLM·노트 CLI(Obsidian·Notion) 호출
  - 사용자 데이터 폴더 건드리기
  - `npm publish`·`npm login`·push
- 단계마다 커밋하고, 커밋마다 `scripts/check.ps1`을 통과시킨다.
- 보고 첫 줄 형식: `[W4] ANNOT-<단계> <결과> commit=<hash>`
- 기존 테스트·캡처를 바꿔야 하면 **고치기 전에** 목록을 보고하고 답을 기다린다.

## 할 일

1. 시작 보고.
2. **M1** (7장 W4 행, A-1·A-2 화면 쪽, A-5, D-1~D-3):
   - 새 `screens/live/memo_input.rs`: Say 입력 줄 자리, `Memo · HH:MM  _`, 500자, 글자 키 차단·붙여넣기는 Say와 같은 규칙. `e` 고치기는 지금 글을 채워 연다.
   - `k` 지정: 선택이 없으면 `Select lines to pin first.`
   - 노트 칸: 항목 클릭 고르기(반전), 고른 상태의 `↑↓`, `Del` → `Delete? Enter / Esc`, `Esc` 해제. 끌어서 선택은 그대로.
   - `keymap.rs`·`key_config.rs`(15개), README Keys.
   - 새 테스트 `annot_ui_tests.rs`.
   - `reports/W4-annot-M1.md`(캡처 포함) 작성 후 보고.
