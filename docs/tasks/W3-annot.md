# W3 지시서 — annot 노트 저장·내보내기 (M1)

- worktree: `C:\Users\user\source\RTT\.worktrees\w4`
- 브랜치: `rtt/w3-annot`. C0이 main에 합쳐졌다는 알림을 받은 뒤 main에서 만든다: `git switch -c rtt/w3-annot main`. 그 전에는 `rtt-notes`를 읽기만 한다.
- 읽을 것: `docs/annot-plan.md` 전체, `docs/clearprev-plan.md`, `docs/tasks/COMMON.md`
- 금지:
  - 창 띄우기
  - 실제 장치·LLM·노트 CLI(Obsidian·Notion) 호출
  - 사용자 데이터 폴더 건드리기
  - `npm publish`·`npm login`·push
- 단계마다 커밋하고, 커밋마다 `scripts/check.ps1`을 통과시킨다.
- 보고 첫 줄 형식: `[W3] ANNOT-<단계> <결과> commit=<hash>`
- 기존 테스트·캡처를 바꿔야 하면 **고치기 전에** 목록을 보고하고 답을 기다린다.

## 할 일

1. 시작 보고.
2. **M1** (7장 W3 행, A-4, D-4 저장 쪽, D-5):
   - `format.rs`: 지정 `- HH:MM ★ text`, 메모 `- HH:MM Memo: text`. 자동 형식은 그대로.
   - `ItemRemoved`/`ItemEdited`: 레코드에서 `at`과 `text`가 같은 첫 항목을 찾아 바꾸고 `save_note`, 내보내기 커서 조정.
   - 이미 내보낸 항목: Obsidian `notes replace`, Notion `blocks list` → `blocks delete`/`blocks edit`. 실제 CLI 인자 형식은 각 CLI의 `--help`로 확인한다(실행은 `--help`만).
   - 실패·중복·못 찾음이면 로컬만 바꾸고 `Removed locally. Obsidian copy unchanged: <이유>`(고치기는 `Edited locally…`, Notion도 같은 형식) 알림.
   - 새 테스트 `annot_notes_tests.rs`: 가짜 CLI로 지우기·고치기·실패 경로, 커서 조정, 옛 JSON(kind 없음) 읽기.
   - `reports/W3-annot-M1.md` 작성 후 보고.
