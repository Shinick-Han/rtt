# W3 지시서 — 구간 요약 칸과 range_summary 키 (timeline 1차)

- worktree: `C:\Users\user\source\RTT\.worktrees\w4`. 브랜치 `rtt/w3-timeline`은 **C0이 main에 합쳐졌다는 알림을 받은 뒤** main에서 만든다. 그 전에는 코드를 읽기만 한다.
- 읽을 것: `docs/timeline-plan.md` 전체, `docs/tasks/COMMON.md`
- 금지:
  - 창 띄우기
  - 실제 장치·LLM·노트 CLI 호출
  - 사용자 데이터 폴더 건드리기
  - `npm publish`·`npm login`·push
- 단계마다 커밋하고, 커밋마다 `scripts/check.ps1`을 통과시킨다.
- 보고 첫 줄 형식: `[W3] TIMELINE-<단계> <결과> commit=<hash>`

## 할 일

1. 시작 보고.
2. **M1** (4장):
   - `range_summary` 동작과 S-1 순서를 만든다. 막대 구간은 `timeline_range()`를 쓴다. W2가 채우기 전에는 None이므로, 테스트에서는 필드를 직접 넣는다.
   - 요약 칸 팝업, 스크롤·스크롤바 끌기, `c` 복사, `Ctrl+S` 저장 명령, 실패·다시 시도, 닫아도 결과 유지를 만든다.
   - 안내 줄과 README를 고친다.
   - `reports/W3-timeline-M1.md`에 요약 칸 캡처(쓰는 중, 완료, 실패)를 적은 뒤 보고한다.

## 지킬 것

- `screens/live/`의 timeline 부분과 `timeline.rs`는 W2 몫이고, 엔진은 W1 몫이다. 계약에 빠진 것이 있으면 고치지 말고 질문한다.
- Sessions·Player·Settings 캡처 diff는 0이어야 한다.
