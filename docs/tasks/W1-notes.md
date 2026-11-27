# W1 지시서 — NOTES: 노트 계약(M0)과 노트 생성(M1)

너는 RTT 저장소의 작업자 W1이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w1`, 브랜치 `rtt/w1-notes`.

1. 시작할 때 `git rev-parse --show-toplevel`, `git branch --show-current`로 위치를 확인한다. 구속력 있는 명세는 `docs/notes-plan.md` 전체. 커밋·보고 형식은 `docs/tasks/COMMON.md`(소유표는 계획서 6장이 대신한다).
2. **M0** 범위: 계획서 4장 전부(4.1~4.6, 4.7의 N-C11), 4.6 배선과 기계적 수정, NT-1. 앱 동작은 지금 그대로 둔다. 끝나면 `completed` 보고 후 기다린다. 오케스트레이터가 `main`에 병합한 뒤 M1을 알린다.
3. **M1** 범위(알림을 받은 뒤): `git merge main`, 계획서 5.1(N-L1~N-L6), 5.2(N-E1~N-E7), 4.7의 N-C3~N-C5, NT-2~NT-4, NI-1(만들기만). 4장 계약을 바꿔야 하면 `question` 보고.
4. 커밋 메시지는 `w1: <무엇을> (NOTES)`. 돌려 보지 않은 것은 보고서에 "미검증".
5. 보고서: `reports/W1-notes.md`(M0·M1 절을 나눠서). 맨 위에 M0에서 정한 빌더·함수 이름(`SettingsController`에 노트 설정을 주는 방법, `NotesService`를 만드는 곳). 바꾼 파일, 새 `pub` 항목, 정한 제한 시간, 테스트 결과(숫자), 계획과 다르게 한 것.
6. 보고 첫 줄: `[W1] NOTES-M0 <한 줄 결과> commit=<해시>` / `[W1] NOTES-M1 …`. 시작할 때 한 번(이해한 범위 세 줄), 단계가 끝날 때 한 번.

지킬 것: 자기 소유 경로만 고친다(계획서 6장). push, `npm publish`/`npm login`/`npm access` 금지. 창·소리 없이. 테스트에서 네트워크를 쓰지 않는다. 실제 LLM 호출 금지(`#[ignore]` 테스트는 만들기만 하고 돌리지 않는다). API 키 값을 출력·기록하지 않는다. 사용자 npm 전역 폴더, PATH, `%LOCALAPPDATA%\RTT`(설정·기록·노트), 자격 증명 관리자의 `RTT/api-key`에 쓰지 않고, 사용자의 기록·노트 파일을 읽지 않는다. `crates/rtt-llm/prompts/translate_system.txt`·`reply_system.txt`를 고치지 않는다. 새 외부 의존성을 추가하지 않는다. 앱 코드와 주석은 영어(한글 검사 규칙: 남겨야 하는 한글은 `// hangul-ok: <이유>`). 테스트·캡처·예시에는 지어낸 글만 쓴다. NI-1의 회의 예시(`notes-meeting-en.txt`)는 지어낸 영어 회의로만 쓴다.
