# W8 지시서 — 마이크 녹음 확인, 음량 계측기, 두 트랙 재생, 대화 연습 도구

너는 RTT 저장소의 작업자 W8다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\${dir}`, 브랜치 `rtt/w8-audio`.

읽는 순서:
1. `docs/mic-plan.md` 전체. 이 작업의 구속력 있는 명세다. 3장(계약)과 4장(규칙)이 우선한다. 특히 3.2, 3.4, 4.1의 P-2, 4.2.
2. 여기 없는 규칙은 `docs/session-plan.md`(A-1~A-9, 9장 R1)와 `docs/tasks/COMMON.md`를 따른다. 달라지는 점은 mic-plan 8장에 있다.
3. 이 파일.

시작할 때 `git merge main`으로 계획서를 받고, `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다(다르면 작업하지 말고 보고). 이해한 범위를 세 줄로 `progress` 보고한다.
보고 첫 줄 형식: `[W8] <단계> <한 줄 결과> commit=<해시>`. 돌려 보지 않은 것은 "미검증"이라고 쓴다. 커밋 메시지 끝에 단계를 붙인다: `(M1a)`, `(M1)`.

## 소유
`crates/rtt-audio`(`Cargo.toml`에 `rtt-core` 의존 추가 허용), `probes/mic-drill`, `reports/W8-mic-*.md`

## M1a — M0을 기다리지 않고 바로
- AU-1: 시스템·마이크 `WasapiRecorder` 동시 동작.
  - 가짜 시계 시험
  - 실기기 1회: 10초 이하, 파일은 바로 삭제, 내용은 듣지도 분석하지도 않는다. 장치 기본 형식(샘플레이트·채널·샘플 형식), 두 녹음기 합계 CPU·메모리를 보고한다.
- 계측 내부(AU-2의 일부): 20ms 프레임 RMS(dBFS), 잡음 바닥, voiced 판정, 120초 고정 링, 무음 채움. 단위 테스트까지 한다. 계약 타입이 필요한 부분은 M0 뒤로 미룬다.
- `reports/W8-mic-m1a.md` 커밋 후 `progress` 보고.

## M1 — M0이 main에 들어간 뒤 (오케스트레이터가 알린다. `git merge main`)
- AU-2: `WasapiActivityMeter`가 `ActivityMeter`를 구현한다. 생성자 `new(params: SpeakerParams, clock: Arc<dyn Clock>)`. 실기기 확인은 10초 이하, 값은 저장하지 않는다. 자원 목표(CPU ≤ 1%, 메모리 ≤ 5MB)를 잰다.
- AU-3: `RodioPlayer::load_tracks`. 두 트랙 위치 차(≤ 30ms)를 잰다. 소리를 내는 시험은 A-9 한도를 지킨다.
- AU-4: `probes/mic-drill`. 3.4 형식으로 기록한다.
  - `probes/`는 워크스페이스 밖이다. `probes/g-uia`처럼 독립 cargo 프로젝트로 만들고 path 의존을 쓴다.
  - 가짜 입력 모드(`--fake`: 자막·TTS·장치 없이 합성 입력)로 기록 형식을 검증한다. TTS로 WAV 파일을 만드는 것은 해도 되지만 재생하지 않는다.
  - **실제 실행은 하지 않는다.** LiveCaptions에 붙고 소리를 내기 때문이다. 오케스트레이터가 사용자와 함께 실행한다.
  - 실행 방법(인자, 준비, 출력 폴더)을 보고서에 적는다.
- `reports/W8-mic-m1.md`(규칙 ↔ 테스트 표 포함) 커밋 후 `completed` 보고.

## 공통
- 계약(3장)의 이름·시그니처를 바꾸지 않는다. 바꿔야 하면 `question`.
- 실기기 시험은 위에 적은 것만 한다(AU-1·AU-2 각 10초 이하, A-9 한도 재생). LiveCaptions에 붙는 실행은 하지 않는다.
- 사용자가 실행 중인 `rtt.exe`, `rtt-tui.exe`, `LiveCaptions.exe`를 건드리지 않는다. 실제 OpenAI 호출 0회.
- push 금지. 단계가 끝나면 `scripts\check.ps1` 통과 후 보고서를 커밋하고 보고한다.
