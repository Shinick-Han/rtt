# W1 지시서 — annot 엔진 (C0 먼저)

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- 브랜치: `rtt/w1-annot`. 지금 main에서 만든다: `git switch -c rtt/w1-annot main`.
- 읽을 것: `docs/annot-plan.md` 전체, `docs/clearprev-plan.md`, `docs/tasks/COMMON.md`
- 금지:
  - 창 띄우기
  - 실제 장치·LLM·노트 CLI(Obsidian·Notion) 호출
  - 사용자 데이터 폴더 건드리기
  - `npm publish`·`npm login`·push
- 단계마다 커밋하고, 커밋마다 `scripts/check.ps1`을 통과시킨다.
- 보고 첫 줄 형식: `[W1] ANNOT-<단계> <결과> commit=<hash>`
- 기존 테스트·캡처를 바꿔야 하면 **고치기 전에** 목록을 보고하고 답을 기다린다.

## 할 일

1. 시작 보고.
2. **C0** (6장 전부): 계약 타입, 빈 갈래, `RebindableAction::{Memo, Pin}`, `MouseInput::Hover`, `HitTarget::{NoteItem, TimelineMarker}`. 동작은 바뀌지 않는다.
   - `m`·`k` 기본 키가 Live/Global에서 겹치는지 확인해 보고에 적는다(겹치면 대안 키 제안).
   - 보고 `[W1] ANNOT-C0 ...`. 오케스트레이터가 바로 합친다.
3. **M1**: C0이 합쳐졌다는 알림 후, 같은 브랜치에서 main을 merge하고 진행한다. 7장 W1 행 전부:
   - A-1·A-2·A-3 엔진 쪽(메모·지정 추가, 노트가 없으면 시작, 이전 노트 표시 중이면 새 노트에), A-6
   - D-4 엔진 쪽(지금 노트 상태 수정, NotesView 재전송, `NoteEvent::ItemRemoved/ItemEdited` 발행, 이전 노트면 그 NoteId로)
   - H-1 `LoadAnnotations` IO(노트 폴더의 노트 파일을 읽어 시각 범위 안 키 포인트·메모를 `UiUpdate::Annotations`로)
   - `rtt-runtime` 연결, 새 테스트 `annot_engine_tests.rs`
   - `reports/W1-annot-M1.md` 작성 후 보고.
