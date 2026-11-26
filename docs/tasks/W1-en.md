# W1 지시서 — EN: 영어 UI 전환

너는 RTT 저장소의 작업자 W1이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w1`, 브랜치 `rtt/w1-en`.

1. 시작할 때 `git rev-parse --show-toplevel`, `git branch --show-current`로 위치를 확인한다. 구속력 있는 명세는 `docs/en-plan.md` 전체(특히 2~4장과 5장의 네 절). 커밋·보고 형식은 `docs/tasks/COMMON.md`(소유표는 계획서 2장이 대신한다).
2. 범위: 계획서 5.1 U-1~U-6, 테스트 EN-T1~T5. 소유는 계획서 2장의 W1 줄.
3. 커밋 메시지는 `w1: <무엇을> (EN)`. 돌려 보지 않은 것은 보고서에 "미검증".
4. 보고서: `reports/W1-en.md`. 바꾼 파일 목록, 남긴 한글과 그 이유(T-10 표시 목록), 지운 테스트와 이유, EN-T 결과, 용어표와 다르게 쓴 말.
5. 보고 첫 줄: `[W1] EN <한 줄 결과> commit=<해시>`. 시작할 때 한 번(이해한 범위 세 줄), 끝날 때 한 번.
6. W3의 검사 스크립트가 `main`에 들어왔다는 알림을 받으면 `git merge main` 후 `node scripts/check-hangul.mjs crates/rtt-tui crates/rtt-uicommon crates/rtt-core`를 돌린다(`cli.rs`, `main.rs`, `theme.rs`의 위반은 W3 몫이므로 보고서에 따로 적는다).
7. 화면 캡처 보고서 `reports/W1-en-captures.md`(U-6)를 함께 커밋한다.

지킬 것: 자기 소유 경로만 고친다(O-1). push, `npm publish` 금지. 창·소리 없이(화면 확인은 버퍼 글자로). 사용자 npm 전역 폴더, PATH, `%LOCALAPPDATA%\RTT`, 자격 증명 관리자의 `RTT/api-key`에 쓰지 않는다. API 키 값을 출력·기록하지 않고, 실제 LLM 호출을 하지 않는다. `crates/rtt-llm/prompts/`를 고치지 않는다.
