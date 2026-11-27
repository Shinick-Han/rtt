# W3 지시서 — NOTES: Notes 탭, F8, 설정 Notes 구역

너는 RTT 저장소의 작업자 W3이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w3`, 브랜치 `rtt/w3-notes`. 이 worktree는 M0(계약과 배선)이 `main`에 병합된 뒤 만들어졌다.

1. 시작할 때 `git rev-parse --show-toplevel`, `git branch --show-current`로 위치를 확인한다. 구속력 있는 명세는 `docs/notes-plan.md` 전체(특히 3장, 4장, 5.4, 5.5). 커밋·보고 형식은 `docs/tasks/COMMON.md`(소유표는 계획서 6장이 대신한다). M0 결과는 `reports/W1-notes.md`의 M0 절에 있다.
2. **M1** 범위: 5.4(N-S1~N-S4), 5.5(N-U1~N-U7), 4.7의 N-C1·N-C2·N-C7~N-C10, NT-8, NT-9, 캡처 `reports/W3-notes-captures.md`. 엔진·내보내기 결과는 4장 계약 타입과 가짜 구현(`fake_backend`, 가짜 `DestinationLister`)으로 테스트한다. 4장 계약이나 배선을 바꿔야 하면 `question` 보고.
3. 기존 화면의 배치와 문구는 바꾸지 않는다(Live 탭 아래 안내 줄 포함). 디자인은 지금처럼 장식 없이 글자 위주로.
4. 커밋 메시지는 `w3: <무엇을> (NOTES)`. 돌려 보지 않은 것은 보고서에 "미검증".
5. 보고서: `reports/W3-notes.md`. 바꾼 파일, 새 `pub` 항목, 키 동작 표, 52×16에서 설정 줄을 보이게 한 방법, 테스트 결과(숫자), 계획과 다르게 한 것.
6. 보고 첫 줄: `[W3] NOTES-M1 <한 줄 결과> commit=<해시>`. 시작할 때 한 번(이해한 범위 세 줄), 끝날 때 한 번.

지킬 것: 자기 소유 경로만 고친다(계획서 6장). push, `npm publish`/`npm login`/`npm access` 금지. 창·소리 없이. 테스트에서 네트워크를 쓰지 않는다. 실제 LLM 호출 금지(`#[ignore]` 테스트는 만들기만 하고 돌리지 않는다). API 키 값을 출력·기록하지 않는다. 사용자 npm 전역 폴더, PATH, `%LOCALAPPDATA%\RTT`(설정·기록·노트), 자격 증명 관리자의 `RTT/api-key`에 쓰지 않고, 사용자의 기록·노트 파일을 읽지 않는다. `crates/rtt-llm/prompts/translate_system.txt`·`reply_system.txt`를 고치지 않는다. 새 외부 의존성을 추가하지 않는다. 앱 코드와 주석은 영어(한글 검사 규칙: 남겨야 하는 한글은 `// hangul-ok: <이유>`). 테스트·캡처·예시에는 지어낸 글만 쓴다. 화면 확인은 `TestBackend` 글자 캡처로만 한다(rtt를 실제 창으로 띄우지 않는다).
