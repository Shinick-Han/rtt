# W6 지시서 — 화면 구조와 세션·재생 화면

너는 RTT 저장소의 작업자 W6다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w6`, 브랜치 `rtt/w6-tui`.

읽는 순서:
1. `docs/tasks/COMMON.md` (작업 위치, 이 PC에서 지킬 것, 커밋, 보고). 단 `rtt_helper.py` 언급과 "원격 없음"은 옛 내용이다. push 금지는 그대로다.
2. `docs/session-plan.md` 전체. 이 작업의 구속력 있는 명세다. 3장(계약)과 4장(규칙)이 우선하고, COMMON.md와 다른 점은 8장에 있다.
3. 이 파일.

시작할 때 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인하고(다르면 작업하지 말고 보고), 문서를 읽었다는 것과 이해한 범위 세 줄을 `progress`로 보고한다.
보고 첫 줄 형식: `[W6] <단계> <한 줄 결과> commit=<해시>`. 돌려 보지 않은 것은 "미검증"이라고 쓴다.

이전 지시서 `docs/tasks/W6.md`와 `docs/tui-plan.md`는 끝난 작업이다. 그 결과(실시간 화면의 문구·동작·테마)는 바꾸지 않는다. 먼저 `git merge main`으로 새 문서를 받는다.

## 소유
`crates/rtt-tui`, `reports/W6-*.md`

## S3a — 화면 구조 (계약 crate 없이 바로 시작)
- 4.5의 U-1~U-5: 틀, 틀 윗선의 탭, 틀 아랫선의 키 안내, 틀 밖 상태 줄, 좁은 창 대응, 테마 역할 추가. 지금 실시간 화면을 틀 안으로 옮긴다.
- U-6의 전체 키 중 Tab/Shift+Tab만 먼저 연결한다(세션·재생 화면은 빈 자리).
- 테스트: 크기 5종(120x40, 80x24, 60x16, 40x10, 39x9)에서 폭 초과 0건·패닉 0건, 39x9는 틀 없는 배치, 탭·상태 줄 내용, 세 테마.
- `reports/W6-s3a-frame.md` 커밋 후 `progress` 보고하고 계속 간다.

## S3b — 세션·재생 화면 (오케스트레이터가 "S0가 main에 들어갔다"고 알린 뒤 `git merge main`)
- U-6~U-9: `rtt_session_core::SessionBackend`만 보고 만든다. 화면 상태는 `SessionUpdate`를 적용해서만 바뀐다.
- demo(`cargo run -p rtt-tui --example tui-demo`)에 가짜 SessionBackend를 붙여 세션 목록·재생·녹음 표시가 실제 소리·파일 없이 돌아가게 한다.
- 탐색기(U-9)는 search-first로 확인한 뒤 붙인다. 지원 확장자는 일단 상수로 받고 S4에서 `rtt_audio::SUPPORTED_EXTENSIONS`로 바꾼다.
- 다시 그리기 규칙(계획서 2.2): 대기 상태에서 주기적 다시 그리기 0회. `wants_tick()`이 true일 때만 tick(최대 4Hz).
- `reports/W6-s3b-screens.md` 커밋 후 `completed` 보고.

## S4 — 조립 (W7·W8·W9가 main에 병합됐다고 알린 뒤)
- `start_gated` + `SessionController` + `rtt-audio`로 실제 조립. U-10(`--mode`, `play <파일>`). 종료 때 `shutdown` 순서: 세션(녹음 마무리) → 엔진.
- `cargo tree -p rtt-tui`에 slint/winit 없음. 대기 CPU ≤ 1%, 녹음 중 CPU·메모리를 측정해 보고.
- `reports/W6-s4-assembly.md` 커밋 후 `completed` 보고.

## 공통
- 계약(3장)의 이름·시그니처를 바꾸지 않는다. 바꿔야 하면 `question`.
- 자기 소유 경로 밖은 고치지 않는다(루트 `Cargo.toml`의 members/dependencies 한 줄 추가와 `Cargo.lock`은 허용).
- 사용자가 실행 중인 `rtt.exe`, `rtt-tui.exe`, `LiveCaptions.exe`를 건드리지 않는다. 실제 OpenAI 호출 0회.
- 단계가 끝나면 `scripts\check.ps1` 통과 후 보고서를 커밋하고 보고한다.
