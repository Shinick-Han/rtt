# W3 지시서 — LIVEUI: Settings·고르기 목록·첫 실행 마우스, README·0.6.0

너는 RTT 저장소의 작업자 W3이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\u3`, 브랜치 `rtt/w3-liveui`. 이 worktree는 M0(마우스 기반)이 `main`에 병합된 뒤 만들어졌다.

1. 시작할 때 `git rev-parse --show-toplevel`, `git branch --show-current`로 위치를 확인한다. 구속력 있는 명세는 `docs/liveui-plan.md` 전체(특히 4장, 5장, 6장). M0 결과는 `reports/W1-liveui.md`의 M0 절.
2. **M1** 범위: 4.1 표의 Settings 목록·언어 편집·모델/내보내기 대상 고르기·첫 실행 줄, M-3(목록 휠), M-8(설정 하위 화면 모달), M-9(키 입력 화면), `mouse_settings.rs`, `OnboardingState::handle_mouse`의 나머지, 해당 render 함수의 대상 등록, UT-6.
3. **M2** 범위(알림을 받은 뒤): `git merge main`, README에 짧은 단락 두 개(Live 탭 노트 영역: `n`, `←`/`→`, F8 / 마우스: 무엇을 클릭할 수 있는지, 글자 선택은 Shift+드래그, `tui.json` `"mouse": false`), 버전 0.6.0(`Cargo.toml`, `package.json`, `node scripts/sync-version.mjs`). README의 Notes 탭 언급을 Live 노트 영역으로 고친다.
4. 기존 화면의 배치·문구는 바꾸지 않는다.
5. 커밋 메시지는 `w3: <무엇을> (LIVEUI)`. 돌려 보지 않은 것은 보고서에 "미검증".
6. 보고서: `reports/W3-liveui.md`. 바꾼 파일, 대상 표, M-9를 확인한 방법, 테스트 결과(숫자), 계획과 다르게 한 것.
7. 보고 첫 줄: `[W3] LIVEUI-M1 <한 줄 결과> commit=<해시>` / `[W3] LIVEUI-M2 …`. 시작할 때 한 번(이해한 범위 세 줄), 단계가 끝날 때 한 번.

지킬 것: 자기 소유 경로·함수만 고친다(계획서 6장). push, `npm publish`/`npm login`/`npm access` 금지. 창·소리 없이(rtt를 실제 창으로 띄우지 않는다; 화면 확인은 `TestBackend` 글자 캡처로만). 테스트에서 네트워크를 쓰지 않는다. 실제 LLM 호출 금지. API 키 값을 출력·기록하지 않는다. 사용자 npm 전역 폴더, PATH, `%LOCALAPPDATA%\RTT`(설정·기록·노트), 자격 증명 관리자의 `RTT/api-key`에 쓰지 않고, 사용자의 기록·노트 파일을 읽지 않는다. `crates/rtt-llm/prompts/*`를 고치지 않는다. 새 외부 의존성을 추가하지 않는다. 앱 코드와 주석은 영어(남겨야 하는 한글은 `// hangul-ok: <이유>`). 테스트·캡처에는 지어낸 글만 쓴다. `render.rs`·`state.rs`에서 남의 함수를 고치거나 파일 전체를 재정렬하지 않는다.
