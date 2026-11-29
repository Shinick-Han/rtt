# W2 지시서 — 답장 옛 기록 문맥·이전 노트 이어 쓰기 엔진 (resume)

- worktree: `C:\Users\user\source\RTT\.worktrees\w3`, 브랜치 `rtt/w2-resume` (main에서 새로 만든다)
- 읽을 것: `docs/resume-plan.md` 전체, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 4장이 대신한다).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. 사용자 데이터 폴더를 건드리지 않는다. `npm publish`·`npm login`·push 금지.
- 단계별 커밋, 각 커밋에서 `scripts/check.ps1` 통과. 보고 첫 줄: `[Wn] RESUME-<단계> <결과> commit=<hash>`.

## 할 일

1. 시작 보고.
2. **M1a** (3.2 답장): 6장 W2 답장 테스트. 커밋 후 `[W2] RESUME-M1a completed commit=…` 보고하고 계속한다.
3. 오케스트레이터가 C0이 main에 들어왔다고 알리면 main을 합친다. 그 전에는 3.3 코드에 손대지 않는다(타입이 아직 없다).
4. **M1b** (3.3 엔진·런타임): `PipelineAction::LoadNoteLines`·`PipelineInput::NoteLinesLoaded`, NotesManager 이어 쓰기. 6장 W2 이어 쓰기 테스트. `reports/W2-resume-M1.md`(바뀐 함수, 새 테스트 목록, 이어 쓰기 순서도 한 단락) 후 보고.

## 지킬 것

- `rtt-tui`·`rtt-notes`는 고치지 않는다.
- 번역 문맥·`history_load_limit`·`HistoryLoaded`·저장(SaveLive) 동작을 바꾸지 않는다.
