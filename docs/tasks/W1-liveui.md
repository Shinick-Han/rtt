# W1 지시서 — LIVEUI: 마우스 기반·Notes 탭 합치기(M0)와 Live 노트 영역·Live 마우스(M1)

너는 RTT 저장소의 작업자 W1이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\u1`, 브랜치 `rtt/w1-liveui`.

1. 시작할 때 `git rev-parse --show-toplevel`, `git branch --show-current`로 위치를 확인한다. 구속력 있는 명세는 `docs/liveui-plan.md` 전체. 커밋·보고 형식은 `docs/tasks/COMMON.md`(소유표는 계획서 6장).
2. **M0** 범위: 계획서 5장 전부(5.1~5.6), M-2·M-4·M-5·M-6·M-8·M-9·M-10·M-12, UT-1~UT-3. 화면 변화는 계획서 7장 1번에 적힌 것뿐. 끝나면 `completed` 보고 후 기다린다. 오케스트레이터가 `main`에 병합한 뒤 M1을 알린다.
3. **M1** 범위(알림을 받은 뒤): `git merge main`, 3장 L-2~L-11, M-3·M-7, 4.1 표의 Live·답변 후보·언어 패널·상태 줄 줄, `mouse_live.rs`, UT-4, 캡처 `reports/W1-liveui-captures.md`.
4. 커밋 메시지는 `w1: <무엇을> (LIVEUI)`. 돌려 보지 않은 것은 보고서에 "미검증".
5. 보고서: `reports/W1-liveui.md`(M0·M1 절). M0 절 맨 위에 W2·W3가 쓸 것: 대상 등록 방법(예시 한 줄), `test_support` 함수 목록, `KeyWith`를 더했는지, 모달 거르기 표. 바꾼 파일, 새 `pub` 항목, 테스트 결과(숫자), 계획과 다르게 한 것.
6. 보고 첫 줄: `[W1] LIVEUI-M0 <한 줄 결과> commit=<해시>` / `[W1] LIVEUI-M1 …`. 시작할 때 한 번(이해한 범위 세 줄), 단계가 끝날 때 한 번.

지킬 것: 자기 소유 경로·함수만 고친다(계획서 6장). push, `npm publish`/`npm login`/`npm access` 금지. 창·소리 없이(rtt를 실제 창으로 띄우지 않는다; 화면 확인은 `TestBackend` 글자 캡처로만). 테스트에서 네트워크를 쓰지 않는다. 실제 LLM 호출 금지. API 키 값을 출력·기록하지 않는다. 사용자 npm 전역 폴더, PATH, `%LOCALAPPDATA%\RTT`(설정·기록·노트), 자격 증명 관리자의 `RTT/api-key`에 쓰지 않고, 사용자의 기록·노트 파일을 읽지 않는다. `crates/rtt-llm/prompts/*`를 고치지 않는다. 새 외부 의존성을 추가하지 않는다. 앱 코드와 주석은 영어(남겨야 하는 한글은 `// hangul-ok: <이유>`). 테스트·캡처에는 지어낸 글만 쓴다. `render.rs`·`state.rs`에서 남의 함수를 고치거나 파일 전체를 재정렬하지 않는다.
