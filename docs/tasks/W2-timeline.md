# W2 지시서 — Timeline 막대 (timeline 1차)

- worktree: `C:\Users\user\source\RTT\.worktrees\w3`. 브랜치 `rtt/w2-timeline`은 **C0이 main에 합쳐졌다는 알림을 받은 뒤** main에서 만든다. 그 전에는 코드를 읽기만 한다.
- 읽을 것: `docs/timeline-plan.md` 전체, `docs/tasks/COMMON.md`
- 금지:
  - 창 띄우기
  - 실제 장치·LLM·노트 CLI 호출
  - 사용자 데이터 폴더 건드리기
  - `npm publish`·`npm login`·push
- 단계마다 커밋하고, 커밋마다 `scripts/check.ps1`을 통과시킨다.
- 보고 첫 줄 형식: `[W2] TIMELINE-<단계> <결과> commit=<hash>`

## 할 일

1. 시작 보고.
2. **M1** (3장): 다음 순서로 한다.
   1. `timeline.rs` 계산 함수와 단위 테스트를 만든다. 시간 압축과 칸↔시각 왕복을 확인한다.
   2. 배치, 그리기, 클릭 이동, 끌어서 구간 고르기, 휠을 만든다.
   3. Live 캡처와 좌표 테스트는 **고치기 전에** 목록을 보고한다.
   4. `reports/W2-timeline-M1.md`에 바뀐 함수, 새 테스트, 120×30·80×24 캡처를 적은 뒤 보고한다.

## 지킬 것

- 이동은 기존 스크롤 함수로 차이만큼 한다. 따라가기·옛 기록 불러오기·선택 유지 규칙이 휠과 같아야 한다.
- Sessions·Player·Settings 캡처 diff는 0이어야 한다.
