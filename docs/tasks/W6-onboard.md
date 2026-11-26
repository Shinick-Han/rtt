# W6 지시서 — 받아서 바로 쓰기 (ONBOARD) — M1 화면

너는 RTT 저장소의 작업자 W6이다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\w6`, 브랜치 `rtt/w6-onboard`.

읽는 순서:
1. `docs/onboard-plan.md` 전체. 이 작업의 구속력 있는 명세다. 3장(계약)과 4장(규칙)이 우선한다.
2. 여기 없는 규칙은 `docs/tasks/COMMON.md`를 따른다(커밋 형식, 보고 방식, 이 PC에서 지킬 것). 소유표는 계획서 2.1이 대신한다.
3. 이 파일.

시작할 때 `git merge main`으로 계획서를 받고, `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다(다르면 작업하지 말고 보고). 이해한 범위를 세 줄로 `progress` 보고한다.
커밋 메시지 끝에 `(ONBOARD)`를 붙인다. 돌려 보지 않은 것은 보고서에 "미검증"이라고 쓴다.

보고 첫 줄 형식: `[W6] ONBOARD-M1 <한 줄 결과> commit=<해시>`.

## M1 (M0 병합 후, W7·W9와 병렬)
소유: `crates/rtt-tui`, `crates/rtt-uicommon`, `reports/W6-onboard-M1.md`.
- 4.8 U-1~U-7. 테스트 T-1~T-7.
- 디자인 원칙은 지금 화면과 같다(배경·테두리·장식 없음, 고른 줄만 굵게, 보조 정보는 흐리게, 빨강은 오류에만). 계획서의 화면 예시 문구를 그대로 쓰고, 바꿔야 하면 보고서에 이유를 적는다.
- `SettingsBackend`, `ConsentHelper`, `live_captions_availability`는 M0의 자리 구현이나 테스트용 가짜로 쓴다. W7·W9의 실제 구현을 기다리지 않는다. 가짜가 더 필요하면 `crates/rtt-tui` 안(`fake_backend.rs` 등)에 둔다.
- 첫 실행 단계에서 라이브 캡션 첫 설정이 필요한지는 `rtt-captions::first_run`을 부르는 러너 쪽 주입 지점으로 받아, 테스트에서 세 값을 모두 흉내 낼 수 있게 한다.
- 보고서: 규칙 ↔ 테스트 표, 첫 실행 세 화면·모델 목록·설정 탭의 TestBackend 렌더 결과(텍스트), 미검증 항목.

## 공통
- 계약(계획서 3장)의 이름·시그니처를 바꾸지 않는다. 바꿔야 하면 `question`을 보내고, 답이 필요 없는 부분부터 계속한다.
- 실제 장치(라이브 캡션, 마이크, 스피커)를 쓰는 실행과 창을 띄우는 실행을 하지 않는다. 화면 확인은 TestBackend 테스트로 한다.
- 실제 사용자 PATH(`HKCU\Environment`), npm 전역 폴더(`%APPDATA%\npm`), `%LOCALAPPDATA%\RTT`에 쓰지 않는다. 등록부는 읽기만 한다.
- API 키 값을 출력·기록·커밋·보고하지 않는다. 마지막 4글자까지만 써도 된다.
- 사용자가 실행 중인 `rtt.exe`, `LiveCaptions.exe`를 건드리지 않는다.
- push 금지.
