# W3 지시서 — 세션·저장소 정리 (split)

- worktree: `C:\Users\user\source\RTT\.worktrees\w4`, 브랜치 `rtt/w3-split`
- 읽을 것: `docs/split-plan.md` 전체, `docs/atlas-review.md` 4장·10장, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 6장이 대신한다).

## 할 일

1. 시작 보고(문서를 다 읽었다는 것 + 이해한 범위 세 줄).
2. **M1** (계획서 4.3): `SessionController::handle`을 명령별 메서드로, `start_recording_into`·`tick`·`open_manifest_in_player`·`SettingsController::handle_apply`·`SessionStore::scan_sessions` 분할, `rtt-store` `too_many_arguments` 정리. `handle_apply` 되돌리기와 `start_recording_into` 실패 경로는 나누기 전에 고정 테스트부터(P-3). 단계별 커밋, 각 커밋에서 `check.ps1` 통과. 보고 전에 `git merge main`. `reports/W3-split.md`(나눈 함수 표: 전 줄 수 → 후, 잠금·되돌리기 순서를 어떻게 지켰는지, 이름이 바뀐 테스트, 예외) 작성 후 `completed` 보고.

## 지킬 것

- 사용자에게 보이는 동작을 바꾸지 않는다(계획서 3장 P-1~P-4, 9장 2항). 잠금 범위·순서, 실패 시 되돌리는 순서, 파일 쓰기 순서, 정렬 순서를 바꾸지 않는다.
- `tui.json`·`config.json`·세션 파일 형식 변경 금지. `rtt-session/src/config.rs`는 M2에서 W1이 고칠 예정이니, 고쳐야 하면 줄 범위를 보고서에 적는다.
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. `npm publish`·`npm login` 금지. push 금지.
- 보고 첫 줄: `[W3] SPLIT-M1 <결과> commit=<hash>`.
