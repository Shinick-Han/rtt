# W2 지시서 — NOTES: 노트 저장과 Obsidian·Notion 내보내기

너는 RTT 저장소의 작업자 W2이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w2`, 브랜치 `rtt/w2-notes`. 이 worktree는 M0(계약과 `crates/rtt-notes` 뼈대)이 `main`에 병합된 뒤 만들어졌다.

1. 시작할 때 `git rev-parse --show-toplevel`, `git branch --show-current`로 위치를 확인하고, `crates/rtt-notes`가 있는지 본다. 구속력 있는 명세는 `docs/notes-plan.md` 전체(특히 3.4, 4장, 5.3). 커밋·보고 형식은 `docs/tasks/COMMON.md`(소유표는 계획서 6장이 대신한다). M0 결과는 `reports/W1-notes.md`의 M0 절에 있다.
2. **M1** 범위: 4.5 `NotesService`의 실제 동작, 5.3(N-X1~N-X10), 4.7의 N-C6·N-C12·N-C13, NT-5~NT-7, NI-2(만들기만). 4장 계약을 바꿔야 하면 `question` 보고.
3. **M2** 범위(오케스트레이터 알림 뒤): `git merge main`, 계획서 7장 3번의 README Notes 단락, 버전 0.5.0(`Cargo.toml`, `package.json`, `node scripts/sync-version.mjs`).
4. 커밋 메시지는 `w2: <무엇을> (NOTES)`. 돌려 보지 않은 것은 보고서에 "미검증".
5. 보고서: `reports/W2-notes.md`. 바꾼 파일, 새 `pub` 항목, 프로세스 실행 방식(창 없음·시간 초과 처리), 다시 보내기 규칙, 테스트 결과(숫자), 계획과 다르게 한 것.
6. 보고 첫 줄: `[W2] NOTES-M1 <한 줄 결과> commit=<해시>` / `[W2] NOTES-M2 …`. 시작할 때 한 번(이해한 범위 세 줄), 단계가 끝날 때 한 번.

지킬 것: 자기 소유 경로만 고친다(계획서 6장). push, `npm publish`/`npm login`/`npm access` 금지. 창·소리 없이. 테스트에서 네트워크를 쓰지 않는다. 실제 LLM 호출 금지(`#[ignore]` 테스트는 만들기만 하고 돌리지 않는다). API 키 값을 출력·기록하지 않는다. 사용자 npm 전역 폴더, PATH, `%LOCALAPPDATA%\RTT`(설정·기록·노트), 자격 증명 관리자의 `RTT/api-key`에 쓰지 않고, 사용자의 기록·노트 파일을 읽지 않는다. `crates/rtt-llm/prompts/translate_system.txt`·`reply_system.txt`를 고치지 않는다. 새 외부 의존성을 추가하지 않는다. 앱 코드와 주석은 영어(한글 검사 규칙: 남겨야 하는 한글은 `// hangul-ok: <이유>`). 테스트·캡처·예시에는 지어낸 글만 쓴다. 실제 `bitefoundry-obsidian`·`notion` CLI는 `--help`와 `--version`만 불러 본다. 사용자의 금고·Notion을 읽거나 쓰는 명령(`vaults list`, `pages list`, `notes create/append`, `pages create/append` 등)은 돌리지 않는다. 응답 모양은 계획서와 CLI 문서(`%APPDATA%\npm\node_modules\@bitefoundry\{obsidian,notion}\docs`, `README.md`)로 정하고, 테스트는 지어낸 JSON으로 한다.
