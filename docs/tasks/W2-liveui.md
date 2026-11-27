# W2 지시서 — LIVEUI: Sessions·Playback·파일 탐색기 마우스

너는 RTT 저장소의 작업자 W2이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\u2`, 브랜치 `rtt/w2-liveui`. 이 worktree는 M0(마우스 기반)이 `main`에 병합된 뒤 만들어졌다.

1. 시작할 때 `git rev-parse --show-toplevel`, `git branch --show-current`로 위치를 확인한다. 구속력 있는 명세는 `docs/liveui-plan.md` 전체(특히 4장, 5장, 6장). M0 결과는 `reports/W1-liveui.md`의 M0 절.
2. **M1** 범위: 4.1 표의 Sessions·파일 탐색기·Playback 대본·진행 막대 줄, M-3(목록 휠), M-8(이름 바꾸기·탐색기 모달), `mouse_browse.rs`, 해당 render 함수의 대상 등록, UT-5. 진행 막대 `SeekTo`는 클릭한 칸 비율로 계산하고 길이를 넘지 않게 한다.
3. 기존 화면의 배치·문구는 바꾸지 않는다.
4. 커밋 메시지는 `w2: <무엇을> (LIVEUI)`. 돌려 보지 않은 것은 보고서에 "미검증".
5. 보고서: `reports/W2-liveui.md`. 바꾼 파일, 대상 표(화면·클릭·더블클릭·휠), 테스트 결과(숫자), 계획과 다르게 한 것.
6. 보고 첫 줄: `[W2] LIVEUI-M1 <한 줄 결과> commit=<해시>`. 시작할 때 한 번(이해한 범위 세 줄), 끝날 때 한 번.

지킬 것: 자기 소유 경로·함수만 고친다(계획서 6장). push, `npm publish`/`npm login`/`npm access` 금지. 창·소리 없이(rtt를 실제 창으로 띄우지 않는다; 화면 확인은 `TestBackend` 글자 캡처로만). 테스트에서 네트워크를 쓰지 않는다. 실제 LLM 호출 금지. API 키 값을 출력·기록하지 않는다. 사용자 npm 전역 폴더, PATH, `%LOCALAPPDATA%\RTT`(설정·기록·노트), 자격 증명 관리자의 `RTT/api-key`에 쓰지 않고, 사용자의 기록·노트 파일을 읽지 않는다. `crates/rtt-llm/prompts/*`를 고치지 않는다. 새 외부 의존성을 추가하지 않는다. 앱 코드와 주석은 영어(남겨야 하는 한글은 `// hangul-ok: <이유>`). 테스트·캡처에는 지어낸 글만 쓴다. `render.rs`·`state.rs`에서 남의 함수를 고치거나 파일 전체를 재정렬하지 않는다.
