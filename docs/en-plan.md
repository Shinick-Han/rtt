# RTT 영어 UI 전환 계획서 (en-plan)

대상: 터미널 앱 `rtt` 전체. 릴리스 `v0.4.0`.
작업자: W1(화면), W2(엔진), W3(LLM·라이브 캡션·명령줄·한글 검사·README). 오케스트레이터는 검증, 병합, 화면 확인, 설치, npm 공개, 릴리스를 맡는다.
문서끼리 다르면 이 문서의 2장(소유)·3장(문구 규칙)·4장(용어와 고정 문장)이 우선한다. 커밋·보고 형식은 `docs/tasks/COMMON.md`를 따르고, COMMON.md의 소유표는 이 문서 2장이 대신한다.

## 1. 목표와 범위

배경(2026-11-26 사용자 결정): rtt를 다른 사람도 쓰도록 공개 npm으로 배포하므로, 앱의 안내를 영어로 **바꾼다**. 영어·한국어를 고르는 기능은 만들지 않는다.

### 1.1 바꾸는 것
1. 화면에 보이는 모든 문구: 탭 이름, 키 안내 줄, 상태 줄, 설정 탭, 언어 패널(F10), 첫 실행 안내, 세션·재생·파일 열기 화면, 빈 화면 안내.
2. 알림과 오류 문장: 엔진·세션·저장소·자격 증명·모델 목록·라이브 캡션에서 화면으로 올라오는 모든 문장.
3. 명령줄: 사용법, 인자 오류, 시작 실패 문장(stderr).
4. 로그 문장(`rtt.log`).
5. 언어 이름(`Lang::label`, `CaptionLocale::label`)과 공급자 이름(`Provider::label`의 "직접 입력").
6. 소스 코드의 한글 주석과 문서 주석.
7. `README.md`, `crates/rtt-tui/README.md`, `crates/rtt-testkit/README.md`.
8. 전사 내보내기 파일의 화자 머리말(`상대: `/`나: `/`미확인: ` → `Them: `/`Me: `/`Unknown: `). 다시 읽는 코드가 없음을 확인했다.

### 1.2 바꾸지 않는 것
- **B-1 번역 기능**: 번역 대상 언어와 기본값(한국어), LLM 지시문 `crates/rtt-llm/prompts/*.txt`, `Lang::style_hint`("Use casual 반말 consistently."). 한 글자도 바꾸지 않는다.
- **B-2 저장 형식**: `config.json`, `tui.json`, `usage.json`, `history\*.jsonl`, 세션 manifest·전사 jsonl의 키 이름과 값 형식. 예전 파일을 그대로 읽어야 한다.
- **B-3 키 조작**: 한글 입력 상태 대체 키 `'ㅂ'`(q), `'ㅣ'`(Ctrl+L), `'ㄱ'`(r)를 포함해 모든 키 배정.
- **B-4 Windows 화면 맞추기 문자열**: `rtt-captions/src/preprocess.rs`의 라이브 캡션 안내문 거르기(한국어 Windows 문구), `rtt-captions/src/mic_menu.rs`의 UI Automation 이름("설정", "기본 설정", "마이크 오디오 포함"). 한국어 Windows에서 동작하려면 필요하다.
- **B-5 식별자**: 함수·필드·타입·파일 이름(예: 필드 `korean`). 이번에는 이름을 바꾸지 않는다.
- **B-6 테스트의 번역 데이터**: 한국어 번역 결과 예시, 가짜 LLM 출력, CJK 폭 처리 테스트, 한국어 자막 입력 예시. 번역 결과는 여전히 한국어이기 때문이다.
- **B-7 내부 문서**: `docs/`, `reports/`, `probes/`.

### 1.3 현황 (2026-11-26, `probes/`·`docs/`·`reports/` 제외)
- 코드 영역(테스트 모듈 밖)의 한글 문자열 약 490줄: `rtt-tui` 284, `rtt-session` 67, `rtt-core` 37, `rtt-llm` 28, `rtt-store` 22, `rtt-captions` 18(이 중 10줄은 B-4), `rtt-runtime` 14, `rtt-uicommon` 9, `rtt-pipeline` 8, `rtt-testkit` 6(B-6).
- 한글 주석 약 75줄, 테스트의 한글 약 620줄(그중 상당수는 B-6).
- 크레이트를 넘는 문구: `rtt-uicommon`·`rtt-core`의 문구를 `rtt-tui` 테스트가 직접 비교한다. 그래서 이 셋은 한 작업자(W1)가 맡는다. 나머지 크레이트 사이의 중복 문장은 4.2의 고정 문장으로 맞춘다.

## 2. 작업자와 소유

| 작업자 | 소유 경로 |
|---|---|
| W1 화면 | `crates/rtt-tui/src/**`(아래 W3 몫 제외), `crates/rtt-tui/tests/**`, `crates/rtt-uicommon/**`, `crates/rtt-core/**` |
| W2 엔진 | `crates/rtt-session/**`, `crates/rtt-session-core/**`, `crates/rtt-pipeline/**`, `crates/rtt-store/**`, `crates/rtt-runtime/**` |
| W3 LLM·캡션·명령줄·검사·문서 | `crates/rtt-llm/**`(단 `prompts/` 수정 금지), `crates/rtt-captions/**`, `crates/rtt-testkit/**`, `crates/rtt-tui/src/cli.rs`, `crates/rtt-tui/src/main.rs`, `crates/rtt-tui/src/theme.rs`, `crates/rtt-tui/examples/**`, `scripts/check-hangul.mjs`, `tests/check-hangul.test.mjs`. 3단계에서 `README.md`, `crates/rtt-tui/README.md`, `scripts/check.ps1`, 루트 `Cargo.toml`·`Cargo.lock`(버전만), `package.json`(버전만) |

- **O-1** 자기 소유 경로만 고친다. 다른 경로를 바꿔야 하면 질문 보고(C-CCR)를 보내고, 답이 필요 없는 부분부터 계속한다. 모두 `reports/WN-en*.md`를 만들 수 있다.
- **O-2** 테스트는 자기 소유 코드가 만드는 문구만 문자열로 적는다. 다른 작업자 소유 문구를 확인해야 하면 그 상수나 함수를 불러서 기대값을 만든다(예: `CaptionLocale::JaJp.label()`, `rtt_uicommon::format::UNKNOWN_PRICE_TEXT`). 이렇게 하면 어느 순서로 병합해도 `main`의 테스트가 깨지지 않는다.
- **O-3** 테스트가 스스로 넣은 문구(가짜 공급자 오류, 가짜 알림)는 자기 테스트 안에서만 맞으면 된다. 이런 문구도 화면 문구 성격이면 영어로 바꾼다.
- **O-4** 공개 API(타입·함수 이름과 시그니처, 상수 이름)는 바꾸지 않는다. 문자열 값만 바꾼다. W1의 `korean_ro`처럼 한국어 조사 처리용 비공개 함수는 지워도 된다.

## 3. 문구 규칙

- **T-1** 미국 영어 철자. 짧고 평이하게. 느낌표, 이모지, "please", "Oops" 같은 말투를 쓰지 않는다(사용자는 꾸민 듯한 UI를 싫어한다).
- **T-2** 문장형 알림·오류는 문장 첫 글자만 대문자, 끝에 마침표. 상태 줄 조각과 키 안내 단어는 마침표 없이 첫 글자만 대문자(예: `Mic transcribe`, `Today $0.05`).
- **T-3** 실패 문장은 `Could not <동사> <대상>: {err}` 한 가지 꼴로 쓴다(예: "세션 저장 실패: {err}" → `Could not save session: {err}`). "~ 오류: {err}"는 `<대상> error: {err}`(예: `Recording error: {err}`).
- **T-4** 자리표시자(`{err}`, `{}`, `{reason}` 등)의 이름·개수·순서를 유지한다. 서식 지정자(`{:.2}`)도 그대로.
- **T-5** 구분자 ` · `, 말줄임 `…`, 화살표 `→`는 그대로 쓴다.
- **T-6** Windows 기능 이름은 고유명사로 쓴다: `Live Captions`, `Credential Manager`, `Windows Settings`.
- **T-7** 명령줄 값(`translate`, `transcribe`, `record-only`, `off`, `record`)과 화면 이름을 맞춘다: 모드 `Translate` / `Transcribe` / `Record only`, 마이크 `Mic off` / `Mic record` / `Mic transcribe`.
- **T-8** 키 이름은 지금처럼 `F2`, `Tab`, `Ctrl+L`, `Esc`, `Enter`, `Del`, `↑↓`.
- **T-9** 화면 폭: 키 안내 줄과 상태 줄은 지금의 단계별 줄이기(긴 것부터 맞는 것을 고르는 방식, 상태 줄의 항목 빼기 순서)를 그대로 쓴다. 영어로 바뀐 뒤 각 단계가 고르는 폭에서 단어 중간이 잘리지 않아야 한다. 폭 숫자를 박아 둔 테스트는 새 문구 기준으로 다시 계산한다.
- **T-10** 한글을 남겨야 하는 줄(B-1, B-3, B-4, B-6이 코드 영역에 있는 경우)에는 줄 끝에 `// hangul-ok: <이유>`를 붙인다. 여러 줄이면 `// hangul-ok-begin: <이유>` … `// hangul-ok-end`로 감싼다.

## 4. 용어와 고정 문장

### 4.1 용어표 (모든 작업자 공통)

| 한국어 | 영어 | 비고 |
|---|---|---|
| 실시간 / 세션 / 재생 / 설정 (탭) | Live / Sessions / Playback / Settings | 문장 안에서는 "the Settings tab" |
| 번역 / 전사 / 녹음만 (모드) | Translate / Transcribe / Record only | T-7 |
| 받아 적기 | transcription | "받아 적기만" → "transcription only" |
| 답변 추천 / 답변 | reply suggestions / replies | 키 안내는 `Reply` |
| 추천 중 | Suggesting… | |
| 중간 번역 | partial translation | |
| 녹음 / 재생 | recording, record / playback, play | |
| 마이크 | mic | 상태 줄 `Mic record`, `Mic transcribe` |
| 상대 / 나 / 미확인 | Them / Me / Unknown | 화자 표시와 미터 |
| 화자 구분 | speaker detection | |
| 라이브 캡션 | Live Captions | T-6 |
| 듣는 언어 / 번역 언어 | Caption language / Translate to | 문장 안에서는 "target language" |
| 음성 언어팩 | speech language pack | |
| 공급자 / 직접 입력 | provider / Custom | |
| API 키 / 키 없음 | API key / No key | |
| 자격 증명 관리자 / 환경 변수 | Credential Manager / environment variable | |
| 번역 모델 / 답변 모델 | Translation model / Reply model | |
| 모델 시험 / 시험 중 / 시험 0.8초 | model test / Testing… / Test 0.8s | |
| 대화 모델 / 음성 인식 모델 | chat models / speech-to-text models | |
| 요금 미상 / 오늘 $0.05 | Cost unknown / Today $0.05 | |
| 세션 / 파트 / 전사(명사) | session / part / transcript | |
| 휴지통 | trash | 앱의 `.trash` 폴더. Windows 휴지통이 아니다 |
| 등록부 | registry | |
| 단축키 | hotkey | |
| 외부 파일 세션 | external file session | |
| 오류: | Error: | |

키 안내 단어: 녹음 `Record` · 마이크 `Mic` · 화면 `Next tab` · 언어 `Language` · 비우기 `Clear` · 답변 `Reply` · 복사 `Copy` · 다시 `Retry` · 닫기 `Close` · 종료 `Quit`(앱 종료) / `Stop`(생성 중지) · 확정·확인 `Confirm`·`OK` · 취소 `Cancel` · 열기 `Open` · 상위 `Up` · 드라이브 `Drives` · 이어서 `Resume` · 이름 `Rename` · 삭제 `Delete` · 파일 `File` · 재생 `Play` · 이동 `Seek` · 점프 `Jump` · 줄·항목 `Move` · 바꾸기 `Change` · 키 지우기 `Delete key` · 적용 `Apply` · 고르기 `Select` · 시험 후 고르기 `Test and select` · 계속 `Continue` · 다시 열기 `Reopen` · 건너뛰기 `Skip`. 폭이 모자라 다른 말을 써야 하면 보고서에 적는다.

### 4.2 고정 문장 (두 곳 이상에 있는 문장, 바이트 단위로 같아야 한다)

| 위치 | 영어 |
|---|---|
| `rtt-pipeline` engine.rs `NO_CAPTIONS_MESSAGE` | `No recent captions.` |
| `rtt-pipeline` engine.rs 키 없음 알림, `rtt-runtime` startup.rs | `No API key. Add one in the Settings tab to turn on translation and reply suggestions. Transcription only for now.` |
| `rtt-pipeline` `MISSING_KEY_REPLY_MESSAGE` | `No API key.` |
| `rtt-captions` first_run.rs, `rtt-tui` onboarding.rs(한 줄짜리) | `Live Captions is not available on this version of Windows (requires Windows 11 22H2 or later). Only recording and playback work.` (11장 F-1로 바뀜) |
| `rtt-tui` onboarding.rs(두 줄 표시) | `Live Captions is not available on this version of Windows (requires Windows 11 22H2 or later).` / `Only recording and playback work.` (11장 F-1로 바뀜) |
| `rtt-session` controller.rs, `rtt-tui` fake_backend.rs | `{} speech language pack is not installed on this PC` |
| 〃 | `Mic settings changed; recording continues in a new part` |
| 〃 | `Cannot record during playback` |
| 〃 | `Cannot play while recording` |
| 〃 | `Cannot continue recording in an external file session.` |
| 〃 | `Session not found: {err}` / fake는 `Session not found` |
| 〃 | `Original audio file not found.` (fake도 마침표까지 같게) |
| `rtt-captions` source.rs, `rtt-runtime` gate.rs | `Could not write to the registry: {err}` |
| `rtt-llm` keystore.rs | `The saved key belongs to a different provider than the settings, so it is not used. Choose it again in the Settings tab.` |
| `rtt-uicommon` format.rs | `Translation failed`, `Hotkey registration failed`, `Partial translation off`, `Cost unknown`, `Today ${:.2}`, `Connecting to Live Captions…`, `Live Captions disconnected. Reconnecting…`, `Live Captions unavailable: {reason}`, `Error: {message}` |
| `rtt-session` storage.rs 화자 머리말 | `Them: `, `Me: `, `Unknown: ` |

### 4.3 언어 이름 (W1, `rtt-core/src/lang.rs`)
- `Lang::label`: English, Korean, Japanese, Chinese (Simplified), Chinese (Traditional), French, German, Spanish, Portuguese, Italian, Danish, Vietnamese, Indonesian, Russian.
- `CaptionLocale::label`: English (US), English (UK), English (Australia), English (Canada), English (India), English (Ireland), English (New Zealand), Chinese (Simplified), Chinese (Hong Kong), Chinese (Taiwan), French (France), French (Canada), Portuguese (Brazil), Portuguese (Portugal), Spanish (Spain), Spanish (Mexico), Korean, Japanese, German, Italian, Danish.
- `Provider::Custom.label`: `Custom`.
- `label()`은 화면 표시에만 쓰인다(저장되지 않음을 확인했다). 저장에 쓰는 곳을 찾으면 바꾸지 말고 보고한다.

## 5. 작업자별 규칙

### 5.1 W1 화면
- **U-1** `render.rs`, `state.rs`, `settings_ui.rs`, `onboarding.rs`, `explorer.rs`, `fake_backend.rs`, `current_renderer.rs`, `wrap.rs`의 화면 문구, `rtt-uicommon`의 문구, `rtt-core`의 이름을 4장대로 바꾼다.
- **U-2** 한국어 조사 처리(`korean_ro`)를 지우고 언어 바꾸기 알림을 영어 문장으로: `Restart Live Captions to switch to {name}`, `Could not switch to {name}: {reason}`, `Caption language and target language are the same, so nothing is translated`.
- **U-3** 설정 탭의 이름 칸은 가장 긴 영어 이름에 맞춰 다시 정렬한다. 언어 패널 안내: `Other languages appear after you install their speech language pack in Windows Settings`.
- **U-4** 붙여 넣은 키에 한글이 섞였을 때(한글 입력 상태) 안내: `Switch the keyboard to English input and paste again.` 감지 논리는 그대로.
- **U-5** `fake_backend.rs`의 알림은 4.2와 같게, 번역 예시 문장은 한국어 그대로(T-10 표시). 시연 세션 이름도 영어로(`Weekly product meeting`, `Interactive demo session`, `Recording-{seq:02}`).
- **U-6** 화면 캡처 보고서 `reports/W1-en-captures.md`: 가짜 백엔드로 그린 화면 글자를 80×24와 52×16 두 크기로 담는다. 대상은 실시간(번역·전사·녹음만, 답변 열림, 추천 중), 세션, 재생, 파일 열기, 설정 탭(키 있음·없음, 모델 목록, 키 바꾸기), 언어 패널, 첫 실행 3단계(라이브 캡션 없음, 동의 대기, 키 입력, 모델 고르기). 창을 띄우지 않는 테스트로 만든다(기존 `onboard_captures_all_report_renders_without_panicking`처럼 환경 변수로 출력).

### 5.2 W2 엔진
- **E-1** 소유 크레이트의 알림·오류·로그 문장을 3장 규칙과 4장 용어로 바꾼다. 4.2의 고정 문장은 그대로 쓴다.
- **E-2** `rtt-runtime/src/startup.rs`의 키 없음 문장은 가능하면 `rtt-pipeline`의 상수를 쓰게 한다(의존 방향이 허락할 때만, 아니면 같은 문자열).
- **E-3** `rtt-store/src/config.rs`의 값 종류 설명("문자열", "0 이상의 정수" 등)은 `a string`, `a non-empty string`, `a boolean`, `an integer ≥ 0`, `a 32-bit integer ≥ 0`, `a number ≥ 0 or null`, `a JSON object`, `an object of per-model prices`, `a supported provider code`.
- **E-4** 저장 형식(B-2)을 바꾸지 않는다. 예전 데이터 읽기 테스트를 그대로 통과해야 한다.

### 5.3 W3 LLM·캡션·명령줄·검사·문서
- **L-1** `rtt-llm`의 모델 목록·시험·키 저장소 오류 문장, `rtt-captions`의 라이브 캡션 실행·첫 설정·등록부 문장을 바꾼다. `prompts/`는 열어 보기만 한다(B-1).
- **L-2** B-4 문자열은 남기고 T-10 표시를 붙인다. 같은 자리에 영어 Windows용 문자열이 이미 있는지 확인해 보고서에 적는다(없으면 추가하지 말고 보고만).
- **L-3** 명령줄: 사용법 `Usage: rtt [--version] [--theme auto|dark|light|plain] [--mode record-only|transcribe|translate] [--mic off|record|transcribe] [--from <tag>] [--to <code>] [play <file>]`. 인자 오류는 `Missing value for --mode (allowed: record-only, transcribe, translate)`, `Unknown --mode value: {raw} (allowed: …)`, `Unknown argument: {s} ({USAGE})` 꼴. 시작 실패: `RTT is already running.`, `Standard output is not a terminal. Run rtt in a terminal.`
- **L-4 한글 검사 스크립트** `scripts/check-hangul.mjs [경로...]`(Node 18+, 의존성 없음):
  - 경로가 없으면 기본 대상: `crates/*/src/**/*.rs`, `crates/*/examples/**/*.rs`, `README.md`, `crates/*/README.md`, `scripts/**/*.{mjs,js,ps1}`, `package.json`. 경로를 주면 그 아래의 같은 종류 파일만 본다.
  - 한글 범위: U+AC00–D7A3, U+1100–11FF, U+3130–318F.
  - `.rs` 파일은 줄 머리의 `#[cfg(test)]`가 처음 나온 줄부터 파일 끝까지 건너뛴다(테스트 모듈은 파일 끝에 둔다는 이 저장소의 관례). `crates/*/tests/`는 보지 않는다.
  - T-10 표시가 있는 줄과 begin/end 사이는 통과. 이유가 빈 표시, 짝이 없는 begin/end는 실패.
  - 결과: 위반마다 `<경로>:<줄>: <줄 내용>`, 끝에 개수. 위반이 있으면 종료 코드 1, 없으면 0과 `[check-hangul] no Hangul in N files`.
  - `tests/check-hangul.test.mjs`: 임시 폴더 예제로 위 규칙을 시험한다.
- **L-5** 검사 스크립트는 **첫 커밋**으로 먼저 내고 `[W3] EN-GUARD ready commit=<해시>` 보고를 보낸다. 오케스트레이터가 `main`에 먼저 병합해 W1·W2가 쓸 수 있게 한다.
- **L-6 (3단계)** W1·W2·W3 병합 뒤: `README.md`(npm 페이지가 된다)와 `crates/rtt-tui/README.md`, `crates/rtt-testkit/README.md`를 실제 화면 문구 기준으로 영어로 쓴다. `scripts/check.ps1`에 `node scripts/check-hangul.mjs`를 넣는다. workspace 버전을 0.4.0으로 올리고 `node scripts/sync-version.mjs`. 전체 검사에 남은 한글이 다른 작업자 파일에 있으면 고치지 말고 목록으로 보고한다.

## 6. 테스트

- **EN-T1** 각 작업자 브랜치에서 `scripts/check.ps1` 통과(fmt, clippy `-D warnings`, 전체 `cargo test`, sync-version).
- **EN-T2** 각 작업자가 자기 소유 경로에 `node scripts/check-hangul.mjs <경로...>` 통과(W3 검사 스크립트가 main에 들어온 뒤 `git merge main`).
- **EN-T3** 한글 문구를 비교하던 테스트는 영어 문구로 바꾼다. 테스트를 지우거나 `#[ignore]`로 돌리지 않는다. 지운 테스트(예: `korean_ro` 전용)는 보고서에 이름과 이유를 적는다.
- **EN-T4 (W1)** 키 안내 줄의 각 단계가 그 단계가 골라지는 가장 좁은 폭에서 통째로 보이는지, 상태 줄 항목 빼기 순서가 영어에서도 지켜지는지 시험한다(T-9).
- **EN-T5 (W1)** 새 테스트: 실시간·설정·언어 패널·첫 실행 화면 글자에 한글이 없다(번역 결과 줄 제외).
- **EN-T6 (W2)** 예전 형식의 `config.json`·`tui.json`·history·세션 파일 읽기 테스트 통과. 전사 내보내기의 화자 머리말 테스트를 영어로.
- **EN-T7 (W3)** `git diff main -- crates/rtt-llm/prompts`가 비어 있다. 명령줄 인자 오류 테스트를 영어로. `node --test "tests/*.test.mjs"` 통과.

## 7. 단계

1. **E0 (오케스트레이터)**: 이 계획과 지시서를 `main`에 커밋하고 worktree 셋(`.worktrees/w1`, `w2`, `w3`, 브랜치 `rtt/w1-en`, `rtt/w2-en`, `rtt/w3-en`)과 Seat 셋을 만든다.
2. **E1 (W1·W2·W3 동시)**: W3는 검사 스크립트부터(L-5). 오케스트레이터는 그것을 먼저 병합하고 W1·W2에 알린다. 각자 범위를 바꾼다. 병합 순서는 끝나는 대로(O-2 덕분에 순서가 상관없다). 병합마다 오케스트레이터가 `main`에서 `check.ps1`을 돌린다.
3. **E2 (W3)**: L-6. 남은 한글 목록이 있으면 오케스트레이터가 소유자에게 보낸다.
4. **E3 (오케스트레이터)**: 전체 검증(8장), 화면 캡처 확인, 사용자에게 캡처를 보여 주고 확인, release 빌드·`check-imports`·`npm-smoke`, 사용자 파일 목록 확인 뒤 `npm publish` 0.4.0, 이 PC 업데이트, push, GitHub 릴리스 `v0.4.0`(설명은 영어), 부산물 정리.

## 8. 수용 기준

- **A-1** `main`에서 `node scripts/check-hangul.mjs`(기본 대상 전체)가 통과하고, `check.ps1`이 그것을 포함해 통과한다.
- **A-2** 테스트 수가 0.3.1의 447에서 지운 테스트 수(보고된 것)만큼만 줄거나 늘어난다. 실패 0.
- **A-3** 캡처 보고서의 모든 화면에 한글이 없다(번역 결과 줄과 B-3 키 별칭을 말하는 README 줄 제외). 80×24와 52×16에서 단어가 잘린 안내 줄이 없다.
- **A-4** B-1·B-2·B-3이 그대로다: `prompts/` 차이 없음, 예전 데이터 읽기 테스트 통과, 한글 입력 대체 키 테스트 통과.
- **A-5** 실제 `rtt.exe`로(창 없이) `rtt --version`, 잘못된 인자 오류, 두 번째 실행 거부 문장이 영어다.
- **A-6** npm 0.4.0과 GitHub 릴리스 `v0.4.0`, 이 PC 설치가 0.4.0.

## 9. 결정

- **D-1** 영어만(2026-11-26 사용자 결정). 언어 고르기·문자열 표는 만들지 않는다.
- **D-2** 내부 문서(`docs/`, `reports/`)와 `probes/`는 한국어로 둔다. 계획서·지시서도 한국어.
- **D-3** 버전 0.4.0(화면 문구가 모두 바뀌므로 0.3.x가 아닌 새 부 버전).
- **D-4** 기본 번역 언어는 한국어 그대로. Windows 표시 언어를 따라 기본값을 고르는 것은 다음 후보로 남긴다.
- **D-5** 식별자 이름(`korean` 필드 등)은 이번에 바꾸지 않는다.

## 10. 사용자 확인
- E3에서 캡처(80×24)를 보여 주고 문구를 확인받는다.
- npm 공개 전에 파일 목록을 확인받는다.

## 11. EN-FIX1 (0.4.0 공개 전, 2026-11-26 사용자 승인)

E3에서 캡처를 확인한 뒤 공개 전에 고치기로 한 두 가지. 작업자는 W3 혼자다.

### 11.1 소유 (이번 단계만)

W3 기존 소유에 더해 아래를 이번 단계에서만 고친다. W1은 이 단계에서 일하지 않으므로 겹치지 않는다.
- `crates/rtt-tui/src/onboarding.rs`: F-1 문장 두 곳만.
- `crates/rtt-tui/tests/**`: F-1 문장을 확인하는 곳(있으면)과 H-6의 새 통합 테스트.
- `reports/W1-en-captures.md`: 기존 U-6 캡처 생성 테스트로 다시 만든 결과로만 바꾼다(손으로 고치지 않는다).
- `README.md`: H-7 한 줄.

### 11.2 F-1 문장

4.2 표의 라이브 캡션 없음 문장을 `on this Windows` → `on this version of Windows`로 바꾼다. 나머지 글자는 그대로이고, `first_run.rs`의 상수와 `onboarding.rs`의 두 곳(한 줄짜리 상수, 두 줄 표시의 첫 줄)이 바이트 단위로 4.2 표와 같아야 한다.

### 11.3 `--help` (H 규칙)

- **H-1** `-h` 또는 `--help`가 인자 어디에든 있으면 다른 인자는 보지 않고(잘못된 값이 있어도) 도움말로 처리한다. `CliArgs`에 `help: bool`을 더한다. `--help`와 `--version`이 같이 오면 도움말이 이긴다.
- **H-2** `main.rs`는 `--version`과 같은 자리에서 도움말을 stdout에 쓰고 종료 코드 0으로 끝낸다. 화면 모드·콘솔 모드 변경, 파일 쓰기, 라이브 캡션 실행, 중복 실행 잠금, 네트워크가 없다. stderr는 비어 있다.
- **H-3** 도움말 글은 `cli.rs`의 `pub fn help_text() -> String` 하나에서 만든다(테스트가 같은 함수를 부른다). 내용은 아래와 바이트 단위로 같고, `{version}`은 `--version`과 같은 값(`APP_VERSION`), 두 목록은 코드에서 만든다.

```text
rtt {version}
Real-time captions, translation and reply suggestions for Windows Live Captions.

Usage:
  rtt [options]              Start live captions
  rtt [options] play <file>  Open an audio file

Options:
  --mode <mode>    Start mode: translate, transcribe, record-only
  --mic <mode>     Microphone: off, record, transcribe
  --from <tag>     Caption language (see below)
  --to <code>      Translate to, this run only (see below)
  --theme <name>   Colors: auto, dark, light, plain
  --version        Print the version
  -h, --help       Print this help

Caption languages (--from):
  {CaptionLocale::ALL의 tag를 ", "로 이은 것}

Translate to (--to):
  {Lang::ALL의 code를 ", "로 이은 것}

In the app: Tab switches tabs, F10 changes languages, q quits.
```

- **H-4** 두 목록은 줄마다 공백 두 칸으로 시작하고, 어떤 줄도 80칸을 넘지 않게 `", "` 뒤에서만 줄을 바꾼다. 마지막 항목 뒤에는 쉼표가 없다. 글 끝에는 줄바꿈 하나.
- **H-5** 오류에 붙는 `USAGE` 문자열 맨 앞에 `[--help]`를 더한다: `Usage: rtt [--help] [--version] [--theme ...] ...`. 나머지 오류 문장은 그대로.
- **H-6** 테스트:
  - `cli.rs` 단위: `--help`, `-h`, `["--bogus", "--help"]`, `["--mode", "nope", "-h"]`, `["--help", "--version"]`가 모두 `help: true`. `help_text()`의 모든 줄이 80칸 이하, 한글 없음, `Lang::ALL`의 모든 code와 `CaptionLocale::ALL`의 모든 tag를 포함, 첫 줄이 `rtt {APP_VERSION}`.
  - 통합(`crates/rtt-tui/tests/integration_tests.rs`, 기존 `b2_version_flag_prints_version_and_exits_zero_without_tty` 옆): 실제 바이너리로 `--help`와 `-h`를 실행해 종료 코드 0, stdout이 `help_text()`와 같음(줄 끝 `\r\n`/`\n` 차이는 무시), stderr 비어 있음.
- **H-7** `README.md` Getting started의 `rtt --version` 예시 옆에 `rtt --help`(옵션 목록 보기)를 한 줄 더한다.

### 11.4 수용

- `check.ps1` 통과(한글 검사 포함), 테스트 수는 451 + 새 테스트 수, 실패 0.
- `git diff main -- crates/rtt-llm/prompts` 비어 있음.
- 보고서 `reports/W3-en.md`에 FIX1 절: 바꾼 파일, 실제 `rtt.exe --help` 출력 전문, 다시 만든 캡처에서 F-1 문장이 보이는 두 화면(80×24, 52×16).
- 보고 첫 줄: `[W3] EN-FIX1 <한 줄 결과> commit=<해시>`.

### 11.5 다음 후보로 미룬 것

- 52칸 정도 좁은 폭에서 세션 목록 줄 끝이 잘리는 문제(`5 li`, `Missi`). 안내 줄이 아니라 A-3은 통과. 0.4.0 뒤에 다룬다.
