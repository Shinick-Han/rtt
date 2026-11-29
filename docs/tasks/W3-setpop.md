# W3 지시서 — Settings 팝업·드롭다운 (setpop)

- worktree: `C:\Users\user\source\RTT\.worktrees\w4`, 브랜치 `rtt/w3-setpop` (main에서 새로 만든다)
- 읽을 것: `docs/setpop-plan.md` 전체, `docs/notesplit-plan.md` 4장(같은 라운드의 다른 작업자 소유), `docs/tasks/COMMON.md`.
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. 사용자 데이터 폴더를 건드리지 않는다. `npm publish`·`npm login`·push 금지.
- 단계별 커밋, 각 커밋에서 `scripts/check.ps1` 통과. 보고 첫 줄: `[W3] SETPOP-<단계> <결과> commit=<hash>`.

## 할 일

1. 시작 보고.
2. 지금 Settings 흐름(특히 Provider Enter 뒤)을 읽고, 바뀔 기존 테스트·캡처 목록을 만든다. `[W3] SETPOP-LIST` 로 **보고하고 계속한다**(목록이 계획 5장 범위 안이면 기다리지 않아도 된다. 범위 밖 변경이 필요하면 기다린다).
3. **M1** (3.1~3.3, README): 6장 테스트. `reports/W3-setpop-M1.md`(바뀐 함수, 옮긴 테스트 목록, Provider 흐름 설명, 캡처) 후 보고.

## 지킬 것

- 설정 값 저장·검증·적용 코드는 바꾸지 않는다.
- `screens/live/`·`layout.rs`·`rtt-session/src/config.rs`는 고치지 않는다(notesplit 몫). 버전 파일도 손대지 않는다.
