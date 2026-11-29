# W2 지시서 — annot timeline 표시·Hover (M1)

- worktree: `C:\Users\user\source\RTT\.worktrees\w3`
- 브랜치: `rtt/w2-annot`. C0이 main에 합쳐졌다는 알림을 받은 뒤 main에서 만든다: `git switch -c rtt/w2-annot main`.
- 읽을 것: `docs/annot-plan.md` 전체, `docs/clearprev-plan.md`, `docs/tasks/COMMON.md`
- 금지:
  - 창 띄우기
  - 실제 장치·LLM·노트 CLI(Obsidian·Notion) 호출
  - 사용자 데이터 폴더 건드리기
  - `npm publish`·`npm login`·push
- 단계마다 커밋하고, 커밋마다 `scripts/check.ps1`을 통과시킨다.
- 보고 첫 줄 형식: `[W2] ANNOT-<단계> <결과> commit=<hash>`
- 기존 테스트·캡처를 바꿔야 하면 **고치기 전에** 목록을 보고하고 답을 기다린다.

## 할 일

1. **M1** (4장 H-1 화면 쪽, H-2~H-5): `timeline.rs`, `screens/live/timeline_bar.rs`, `hit.rs`의 `Hover`.
   - `Moved`를 버린다는 기존 단언(`liveui_m0_tests`)을 `Hover`로 옮기는 것은 허용하되, 고치기 전에 목록을 보고한다.
   - Hover가 표시 칸 밖이면 `changed = false`(다시 그리지 않음).
   - 새 테스트 `annot_timeline_tests.rs`: 표시 기호, Hover 열기·닫기, 클릭 고정·해제, 작은 칸 항목 클릭 이동, `LoadAnnotations` 요청이 같은 구간에 대해 한 번만 나가는지.
   - `reports/W2-annot-M1.md`(120×30·80×24 캡처 포함) 작성 후 보고.
