# W7 지시서 — ONBOARD-FIX2: 0.3.1 단일 npm 패키지

너는 RTT 저장소의 작업자 W7이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w7`, 브랜치 `rtt/w7-onboard`.

1. 시작할 때 `git merge main`. 구속력 있는 명세는 `docs/onboard-plan.md` 10장이다. 커밋·보고 형식은 `docs/tasks/COMMON.md`.
2. 범위: 10.1 S-1~S-7, 테스트 S-T1~S-T3. 소유: `package.json`, `bin/`, `scripts/build-npm.mjs`, `scripts/sync-version.mjs`, `scripts/npm-smoke.ps1`, `scripts/postinstall.mjs`(삭제), `npm/`(삭제), `tests/npm-launcher.test.mjs`, `.gitignore`, `README.md`, `Cargo.toml`(버전만)·`Cargo.lock`(버전 반영만), `reports/W7-onboard-fix2.md`.
3. 커밋 메시지 끝에 `(ONBOARD)`. 돌려 보지 않은 것은 보고서에 "미검증".
4. 보고 첫 줄: `[W7] ONBOARD-FIX2 <한 줄 결과> commit=<해시>`. 보고서에는 S-5 ①~⑤ 결과, tarball 크기와 파일 목록, 지운 파일 목록.

지킬 것: `npm publish`·`npm deprecate`·`npm login`·`npm access` 금지. 사용자 npm 전역 폴더(`%APPDATA%\npm`), 사용자 PATH, `%LOCALAPPDATA%\RTT`에 쓰지 않는다. 레지스트리는 S-5 ⑤에서 0.3.0을 받는 읽기만 한다. 창·소리 없이. push 금지. API 키 값을 출력·기록하지 않는다.
