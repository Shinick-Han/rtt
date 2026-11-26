# W3 지시서 — EN: 영어 UI 전환

너는 RTT 저장소의 작업자 W3이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w3`, 브랜치 `rtt/w3-en`.

1. 시작할 때 `git rev-parse --show-toplevel`, `git branch --show-current`로 위치를 확인한다. 구속력 있는 명세는 `docs/en-plan.md` 전체(특히 2~4장과 5장의 네 절). 커밋·보고 형식은 `docs/tasks/COMMON.md`(소유표는 계획서 2장이 대신한다).
2. 범위: 계획서 5.3 L-1~L-5, 테스트 EN-T1~T3, EN-T7. 소유는 계획서 2장의 W3 줄. L-6은 3단계(E2)이므로 오케스트레이터의 지시를 받은 뒤에 한다.
3. 커밋 메시지는 `w3: <무엇을> (EN)`. 돌려 보지 않은 것은 보고서에 "미검증".
4. 보고서: `reports/W3-en.md`. 바꾼 파일 목록, 남긴 한글과 그 이유(T-10 표시 목록), 지운 테스트와 이유, EN-T 결과, 용어표와 다르게 쓴 말.
5. 보고 첫 줄: `[W3] EN <한 줄 결과> commit=<해시>`. 시작할 때 한 번(이해한 범위 세 줄), 끝날 때 한 번.
6. 검사 스크립트(L-4)를 첫 커밋으로 내고 `[W3] EN-GUARD ready commit=<해시>`를 보낸 뒤 나머지를 한다(L-5).
7. 끝나면 `node scripts/check-hangul.mjs crates/rtt-llm crates/rtt-captions crates/rtt-testkit crates/rtt-tui/src/cli.rs crates/rtt-tui/src/main.rs crates/rtt-tui/src/theme.rs crates/rtt-tui/examples`가 통과해야 한다.

지킬 것: 자기 소유 경로만 고친다(O-1). push, `npm publish` 금지. 창·소리 없이(화면 확인은 버퍼 글자로). 사용자 npm 전역 폴더, PATH, `%LOCALAPPDATA%\RTT`, 자격 증명 관리자의 `RTT/api-key`에 쓰지 않는다. API 키 값을 출력·기록하지 않고, 실제 LLM 호출을 하지 않는다. `crates/rtt-llm/prompts/`를 고치지 않는다.
