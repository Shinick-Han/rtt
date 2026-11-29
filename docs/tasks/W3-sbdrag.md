# W3 지시서 — 스크롤바 끌기: Sessions·Player·Settings (sbdrag)

- worktree: `C:\Users\user\source\RTT\.worktrees\w4`. 브랜치 `rtt/w3-sbdrag`는 **C0이 main에 합쳐졌다는 알림을 받은 뒤** main에서 만든다. 그 전에는 코드를 읽기만 한다.
- 읽을 것: `docs/sbdrag-plan.md` 전체, `docs/tasks/COMMON.md`
- 금지: 창 띄우기, 실제 장치·LLM·노트 CLI 호출, 사용자 데이터 폴더 건드리기, `npm publish`·`npm login`·push
- 단계마다 커밋하고, 커밋마다 `scripts/check.ps1`을 통과시킨다.
- 보고 첫 줄 형식: `[W3] SBDRAG-<단계> <결과> commit=<hash>`

## 할 일

1. 시작 보고: 스크롤바가 있는 화면과 각 화면의 스크롤 함수 목록을 적는다.
2. 알림을 받으면 **M1**을 한다(2장 W3 화면, 5장 W3 테스트). `reports/W3-sbdrag-M1.md`에 바뀐 함수, 새 테스트, Settings 드롭다운 캡처 한 장을 적은 뒤 보고한다.

## 지킬 것

- `screens/live/`와 `hit.rs`는 W2 몫이다. 계약에 빠진 것이 있으면 고치지 말고 질문한다.
- 설정 값을 저장·검증·적용하는 코드는 건드리지 않는다.
- 기존 캡처의 diff가 0이어야 한다.
