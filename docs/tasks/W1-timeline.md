# W1 지시서 — 공용 계약 + 구간 요약 엔진 (timeline 1차)

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`. 브랜치 `rtt/w1-timeline`을 지금 main에서 새로 만든다.
- 읽을 것: `docs/timeline-plan.md` 전체, `docs/tasks/COMMON.md`
- 금지:
  - 창 띄우기
  - 실제 장치·라이브 캡션·LLM·노트 CLI 호출
  - 사용자 데이터 폴더 건드리기
  - `npm publish`·`npm login`·push
- 단계마다 커밋하고, 커밋마다 `scripts/check.ps1`을 통과시킨다.
- 보고 첫 줄 형식: `[W1] TIMELINE-<단계> <결과> commit=<hash>`

## 할 일

1. **C0** (계획서 5장): 커밋하고 `[W1] TIMELINE-C0 completed`로 즉시 보고한다. 화면은 바뀌면 안 된다(캡처 diff 0). 오케스트레이터가 합쳤다고 알려 주면 main을 받는다.
2. **M1** (2장 엔진, 테스트): 다음 경우를 테스트한다.
   - 정상 구간
   - 기록 저장 꺼짐
   - 빈 구간
   - 30만 자 상한
   - 새 요청이 오면 옛 결과를 버림
   - 노트 파일·내보내기·노트 요약 상태가 변하지 않음
   - 저장 파일 내용과 이름

   `reports/W1-timeline-M1.md`를 쓴 뒤 보고한다.

## 지킬 것

- 노트 요약(F8)과 이어 쓰기 경로는 바꾸지 않는다.
- 요약 지시문 파일(`prompts/`)은 바꾸지 않는다.
