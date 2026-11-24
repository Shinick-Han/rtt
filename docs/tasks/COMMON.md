# 작업자 공통 지시 (W0~W4)

너는 RTT Rust 앱을 만드는 작업자 중 한 명이다. 아래를 순서대로 읽고 시작한다.

1. `docs/implementation-plan.md` 전체. 특히 5장(공통 계약), 6장(인터페이스 계약), 7장의 네 절, 12장(실행 결정).
2. 이 파일.
3. `docs/tasks/<네 번호>.md`.

문서끼리 다르면 계획서 5~7장과 12장이 우선한다. 애매하면 추측하지 말고 질문 보고를 보낸 뒤, 그 답이 필요 없는 부분부터 계속한다.

## 작업 위치

- 저장소: `C:\Users\user\source\RTT` (git, 원격 없음. push하지 않는다)
- 네 worktree: `C:\Users\user\source\RTT\.worktrees\wN`, 네 브랜치: 지시서에 적힌 이름
- 시작할 때 `git rev-parse --show-toplevel`과 `git branch --show-current`로 확인한다. 다르면 작업하지 말고 보고한다.
- 네 worktree 안에서만 파일을 만들고 고친다. 저장소 루트 체크아웃(`C:\Users\user\source\RTT` 바로 아래), 다른 작업자의 worktree, `main` 브랜치는 건드리지 않는다.
- 예외로 만들어도 되는 곳: 스크린샷 등 증거는 `C:\Users\user\source\evidence\rtt\`, 임시 파일은 OS 임시 폴더.
- 빌드 출력은 worktree의 기본 `target/`를 쓴다(WorkBite Task ID가 없어 StorageGuardian 관리 출력은 쓰지 않는다). 보고서에 이 경로를 적는다.

## 소유 경로

| 작업자 | 소유 |
|---|---|
| W0 | 루트 `Cargo.toml`, `Cargo.lock`, `crates/rtt-core`, `crates/rtt-testkit`, `crates/rtt-app`, `scripts/` |
| W1 | `crates/rtt-captions`, `fixtures/captions/`, `probes/g-uia/` |
| W2 | `crates/rtt-llm` |
| W3 | `crates/rtt-ui`, `probes/g-ui/` |
| W4 | `crates/rtt-pipeline`, `crates/rtt-store` |

모든 작업자는 `reports/`에 자기 보고서 파일(`reports/WN-*.md`)을 만들 수 있다. 그 외 경로는 소유자만 고친다. 남의 경로를 바꿔야 하면 계약 변경 요청(C-CCR)을 질문 보고로 보낸다.

## 이 PC에서 지킬 것

이 PC는 사용자가 지금 쓰고 있는 PC다.

- 사용자가 실행 중인 프로그램을 종료하거나 설정을 바꾸지 않는다. 특히 `python`으로 도는 `rtt_helper.py`, `LiveCaptionsTranslator.exe`, 그리고 네가 띄우지 않은 `LiveCaptions.exe`.
- `LiveCaptions.exe`가 이미 떠 있으면 읽기만 한다(숨김·이동·종료 금지). 떠 있지 않아서 네가 띄웠다면 끝날 때 네가 띄운 것만 닫는다.
- 소리를 재생하지 않는다. 창을 띄우는 테스트는 짧게 하고 끝나면 닫는다.
- 시스템 전역 설치(`cargo install`, rustup 변경, winget 등)와 관리자 권한 작업을 하지 않는다. crates.io에서 의존성을 받는 것은 된다.
- `OPENAI_API_KEY` 값을 출력·기록하지 않는다. `C:\Users\user\.secrets`를 열지 않는다.
- 실제 OpenAI 호출은 지시서가 허용한 경우에만, 허용한 횟수만큼 한다.
- 라이브 캡션에서 읽은 자막 텍스트는 사용자의 사적인 대화일 수 있다. 저장소에 커밋하지 않고, 보고서에 인용하지 않는다. 동작을 분석하려고 임시 파일에 썼다면 끝날 때 지운다.
- 기존 파일 `rtt_helper.py`는 참조용이다. 고치지 않는다.

## 커밋

- 자기 브랜치에만, 의미 단위로 자주 커밋한다. 메시지는 영어로 `wN: <무엇을>` 형식.
- 커밋 전에 `cargo fmt`를 돌린다. 단계가 끝날 때는 C-QA의 세 명령(fmt check, clippy `-D warnings`, test)이 통과해야 한다. `scripts\check.ps1`이 아직 없으면 세 명령을 직접 돌린다.
- force push, rebase로 이미 보고한 커밋을 바꾸는 일, 다른 브랜치 수정을 하지 않는다.
- `main`의 새 내용을 받을 때는 `git merge main`을 쓴다.

## 보고

단계가 끝나거나 막히면 보고한다. 순서는 다음과 같다.

1. 보고서를 `reports/WN-<단계>.md`로 쓰고 커밋한다. 형식은 계획서 C-REP의 다섯 항목이다. 돌려 보지 않은 것은 "미검증"이라고 쓴다. 측정값은 숫자와 측정 방법을 같이 적는다.
2. 같은 내용을 3,000자 이내로 줄여 보낸다: `stackbite-room report --state <progress|question|completed|error> --message-file <파일>`
   - 첫 줄은 `[WN] <단계> <한 줄 결과> commit=<해시>` 형식으로 쓴다.
   - `stackbite-room`이 동작하지 않으면 보고서 커밋만 하고 화면에 그 사실을 출력한다.
3. 시작할 때도 한 번 보낸다: 문서를 다 읽었다는 것과, 이해한 범위 세 줄.

`completed` 보고는 지시서의 해당 단계가 전부 끝났을 때만 쓴다. 단계가 끝나면 다음 지시를 기다린다. 지시서에 없는 일을 스스로 시작하지 않는다.

## 참조 자료

- `rtt_helper.py` (저장소 루트): 현재 Python 구현. 답변 프롬프트(`REPLY_SYSTEM`), 응답 정리 규칙, 비용 계산, 화면 문구의 원본.
- `docs/reference/translate-prompt.txt`: 현재 번역 프롬프트 원문.
- https://github.com/SakiRinn/LiveCaptions-Translator (Apache-2.0): `LiveCaptionsHandler.cs`, `Translator.cs`, `TextUtil.cs`, `RegexPatterns.cs`.
- https://github.com/corbamico/get-livecaptions-rs (MIT OR Apache-2.0): `src/main.rs`.

다른 저장소의 코드를 옮겼으면 그 파일 머리에 출처와 라이선스를 적는다.
