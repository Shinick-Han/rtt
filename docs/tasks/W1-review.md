# W1 지시서 — REVIEW: 브리프 계약(M0)과 브리프 생성(M1)

너는 RTT 저장소의 작업자 W1이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\r1`, 브랜치 `rtt/w1-review`.

1. 시작할 때 `git rev-parse --show-toplevel`, `git branch --show-current`로 위치를 확인한다. 구속력 있는 명세는 `docs/review-plan.md` 전체. 커밋·보고 형식은 `docs/tasks/COMMON.md`(소유표는 계획서 6장).
2. **M0** 범위: 계획서 4장 전부(4.1~4.6의 타입·설정 키·명령·빈 함수·화면 전달 길), 6장 W1 M0 경로. 앱 동작은 그대로. 끝나면 `completed` 보고 후 기다린다.
3. **M1** 범위(알림을 받은 뒤): `git merge main`, 5.1(R-L1·R-L2), 5.2(R-E1), 4.4·4.5, RT-1, RT-2.
4. 커밋 메시지는 `w1: <무엇을> (REVIEW)`. 돌려 보지 않은 것은 보고서에 "미검증".
5. 보고서: `reports/W1-review.md`(M0·M1 절). M0 절 맨 위에 W2·W3가 쓸 것: 상태를 화면에 보내는 함수, `ReviewQueue`를 만드는 곳, 새 `SettingsCommand`와 `ReviewDbLister` 쓰는 법.
6. 보고 첫 줄: `[W1] REVIEW-M0 <한 줄 결과> commit=<해시>` / `[W1] REVIEW-M1 …`. 시작할 때 한 번(이해한 범위 세 줄), 단계가 끝날 때 한 번.

지킬 것: 자기 소유 경로만 고친다(계획서 6장). push, `npm publish`/`npm login`/`npm access` 금지. 창·소리 없이(rtt를 실제 창으로 띄우지 않는다). 테스트에서 네트워크를 쓰지 않는다. 실제 LLM 호출 금지(`#[ignore]` 테스트는 만들기만). API 키·토큰 값을 출력·기록하지 않는다. 사용자 npm 전역 폴더, PATH, `%LOCALAPPDATA%\RTT`(설정·기록·노트), 자격 증명 관리자의 `RTT/api-key`에 쓰지 않고, 사용자의 기록·노트 파일을 읽지 않는다. **실제 Obsidian 금고·Notion에 쓰지 않는다.** `bitefoundry-obsidian init`, `vaults add/use/remove`, `notion login/logout/workspaces`를 실행하지 않는다(계획서 5.5). 기존 프롬프트 네 개(`translate_system.txt`, `reply_system.txt`, `keynotes_system.txt`, `summary_system.txt`)를 고치지 않는다. 새 외부 의존성을 추가하지 않는다. 앱 코드와 주석은 영어(남겨야 하는 한글은 `// hangul-ok: <이유>`). 테스트·캡처·예시에는 지어낸 글만 쓴다.
