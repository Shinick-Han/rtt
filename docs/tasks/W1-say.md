# W1 지시서 — 칸 배치 계산·경계 끌기·크기 저장 (say)

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`, 브랜치 `rtt/w1-say`
- 읽을 것: `docs/say-plan.md` 전체, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 4장이 대신한다).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. `npm publish`·`npm login`·push 금지.
- 단계별 커밋, 각 커밋에서 `scripts/check.ps1` 통과. 보고 첫 줄: `[Wn] SAY-<단계> <결과> commit=<hash>`.

## 할 일

1. 시작 보고(이해한 범위 세 줄).
2. **M1** (계획서 3.5, 4장 W1 M1 줄): `layout.rs` 순수 계산(화면에 아직 붙이지 않는다), `hit.rs` 끌기 제스처와 `HitTarget::Splitter`, `rtt-session/src/config.rs`에 `layout` 읽기·쓰기(`TuiConfig::layout`, 알림). 6장 W1(M1) 테스트. `reports/W1-say-M1.md` 후 `completed` 보고, 지시를 기다린다.
3. **M2** (지시를 받은 뒤): `git merge main` 후 `render_framed_live`를 `live_layout`으로 바꾸고 W3의 Say 칸 임시 자리를 대체, 끌기·저장(뗄 때 1회)·두 번 누름 되돌리기·창 크기 변경 연결, README `Pane sizes` 절, 0.9.0(`scripts/sync-version` 대상 전부). 6장 W1(M2) 테스트와 Live 캡처(80×24·120×32·52×16). `reports/W1-say-M2.md`(사용자 값 없을 때 노트 크기가 전과 같다는 근거 포함) 후 보고.

## 지킬 것

- `config.rs`는 `layout`만 더한다. 기존 키 읽기·모르는 키 보존·깨진 파일 덮어쓰지 않기를 그대로 둔다.
- M1에서는 `chrome/`·`screens/`를 고치지 않는다(W3 소유).
- 끄는 동안 `tui.json`을 쓰지 않는다.
