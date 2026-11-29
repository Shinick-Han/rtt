# W3 지시서 — Say 칸 화면·입력·키 (say)

- worktree: `C:\Users\user\source\RTT\.worktrees\w4`, 브랜치 `rtt/w3-say`
- 읽을 것: `docs/say-plan.md` 전체, `docs/tasks/COMMON.md`(작업 위치·이 PC 규칙·커밋·보고. 소유표는 계획서 4장이 대신한다).
- 창 띄우기, 실제 장치·라이브 캡션·LLM·노트 CLI 호출 금지. `npm publish`·`npm login`·push 금지.
- 단계별 커밋, 각 커밋에서 `scripts/check.ps1` 통과. 보고 첫 줄: `[Wn] SAY-<단계> <결과> commit=<hash>`.

## 할 일

1. 시작 보고.
2. **M1** (계획서 3.4): `screens/live/say.rs`(입력 상태·목록·그리기), `LiveFocus::Say`, `KeyContext::LiveSay`와 바인딩·안내 줄, 바꿀 수 있는 동작 `say`(기본 `i`), `UiUpdate::Compose` 반영, 클릭 복사·휠, 커서 위치 설정. 화면 자리는 **임시로** `render_framed_live` 안에서 맨 아래 고정 6줄(경계 1 + 안쪽 5)에 붙인다 — 이 자리는 M2에서 W1이 바꾸므로 한 함수 호출로만 붙인다(`render_say_content(text: Rect, sb: Rect, state, buf)`). 3.1 타입은 계획서 정의대로 쓰고, W2의 M0가 main에 들어왔다는 지시가 오면 `git merge main`. 6장 W3 테스트, README `Say` 절과 Keys 표의 `say` 줄, Live 캡처 갱신(전후를 보고서에). `reports/W3-say-M1.md` 후 보고.

## 지킬 것

- `hit.rs`는 `HitTarget` 변형 추가만(끝에). `layout.rs`·`rtt-session`은 고치지 않는다(W1 소유).
- 다른 탭 캡처·기존 통합 테스트 파일은 그대로.
- 글자 입력은 바인딩 밖에서 처리하되, LiveSay에서 Live 글자 바인딩이 먹지 않는 것을 불변식 테스트로 고정한다.
