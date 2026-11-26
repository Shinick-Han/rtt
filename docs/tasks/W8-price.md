# W8 지시서 — PRICE: 모델 가격 표시·자동 채우기

너는 RTT 저장소의 작업자 W8이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w8`, 브랜치 `rtt/w8-price`.

1. 시작할 때 `git rev-parse --show-toplevel`, `git branch --show-current`로 위치를 확인한다. 구속력 있는 명세는 `docs/price-plan.md` 전체. 커밋·보고 형식은 `docs/tasks/COMMON.md`(소유표는 계획서 4장이 대신한다).
2. 범위: 계획서 3장 P-1~P-12, 테스트 PT-1~PT-8. 새 화면 문구를 만들지 않는다. 새 의존성을 추가하지 않는다.
3. 커밋 메시지는 `w8: <무엇을> (PRICE)`. 돌려 보지 않은 것은 보고서에 "미검증".
4. 보고서: `reports/W8-price.md`. 바꾼 파일, P-8 방식 설명, 새 `pub` 항목, 테스트 결과(숫자), 계획과 다르게 한 것.
5. 보고 첫 줄: `[W8] PRICE <한 줄 결과> commit=<해시>`. 시작할 때 한 번(이해한 범위 세 줄), 끝날 때 한 번.

지킬 것: 자기 소유 경로만 고친다. push, `npm publish`/`npm login`/`npm access` 금지. 창·소리 없이. 테스트에서 네트워크를 쓰지 않는다(공개 가격 목록 실제 접속은 ignore 테스트로만 두고 돌리지 않는다). 실제 LLM 호출 금지. API 키 값을 출력·기록하지 않는다. 사용자 npm 전역 폴더, PATH, `%LOCALAPPDATA%\RTT`, 자격 증명 관리자의 `RTT/api-key`에 쓰지 않는다. `crates/rtt-llm/prompts/`를 고치지 않는다. 앱 코드와 주석은 영어(한글 검사 규칙).
