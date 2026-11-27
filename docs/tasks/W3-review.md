# W3 지시서 — REVIEW: 노트 영역 상태·설정 Review 줄

너는 RTT 저장소의 작업자 W3이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\r3`, 브랜치 `rtt/w3-review`. 이 worktree는 M0(계약)이 `main`에 병합된 뒤 만들어졌다.

1. 시작할 때 위치를 확인한다. 구속력 있는 명세는 `docs/review-plan.md` 전체(특히 3.4, 4.1, 4.3, 4.6, 5.4). 화면 규칙은 `docs/liveui-plan.md`(마우스 4장)도 따른다. M0 결과는 `reports/W1-review.md`의 M0 절.
2. **M1** 범위: 5.4(R-U1), R-17~R-20, 설정 명령 처리, 데이터베이스 고르기, RT-7, 캡처 `reports/W3-review-captures.md`. 엔진·검토 결과는 계약 타입과 가짜 구현으로 테스트한다.
3. 기존 화면의 배치·문구는 바꾸지 않는다(80×24 Live 안내 줄 포함). 디자인은 장식 없이 글자 위주로.
4. 커밋 메시지는 `w3: <무엇을> (REVIEW)`. 돌려 보지 않은 것은 보고서에 "미검증".
5. 보고서: `reports/W3-review.md`. 바꾼 파일, 키·마우스 동작 표, 테스트 결과(숫자), 계획과 다르게 한 것.
6. 보고 첫 줄: `[W3] REVIEW-M1 <한 줄 결과> commit=<해시>`. 시작할 때 한 번, 끝날 때 한 번.

지킬 것: 자기 소유 경로만 고친다(계획서 6장). push, `npm publish`/`npm login`/`npm access` 금지. 창·소리 없이(rtt를 실제 창으로 띄우지 않는다). 테스트에서 네트워크를 쓰지 않는다. 실제 LLM 호출 금지(`#[ignore]` 테스트는 만들기만). API 키·토큰 값을 출력·기록하지 않는다. 사용자 npm 전역 폴더, PATH, `%LOCALAPPDATA%\RTT`(설정·기록·노트), 자격 증명 관리자의 `RTT/api-key`에 쓰지 않고, 사용자의 기록·노트 파일을 읽지 않는다. **실제 Obsidian 금고·Notion에 쓰지 않는다.** `bitefoundry-obsidian init`, `vaults add/use/remove`, `notion login/logout/workspaces`를 실행하지 않는다(계획서 5.5). 기존 프롬프트 네 개(`translate_system.txt`, `reply_system.txt`, `keynotes_system.txt`, `summary_system.txt`)를 고치지 않는다. 새 외부 의존성을 추가하지 않는다. 앱 코드와 주석은 영어(남겨야 하는 한글은 `// hangul-ok: <이유>`). 테스트·캡처·예시에는 지어낸 글만 쓴다.
