# W3 Report — EN (LLM·라이브 캡션·명령줄·한글 검사 스크립트)

## 1. 구현 요약

- **기준 커밋**: `7271801` (`main`)
- **커밋 목록** (브랜치 `rtt/w3-en`):
  - `1b73171` — `w3: add Hangul guard script and tests (EN)` (L-4, L-5 선행 커밋 및 `[W3] EN-GUARD ready` 보고 완료)
  - `3c7bf4a` — `w3: convert rtt-llm, rtt-captions, rtt-testkit, and CLI messages to English (EN)` (L-1~L-3)
- **바꾼 파일 목록** (총 15개, 모두 계획서 2장 W3 소유 경로 내; L-6은 3단계 E2 대기):
  - `scripts/check-hangul.mjs` (신규): Node 18+ 무의존성 한글 검사 스크립트(L-4). 기본 대상(`crates/*/src/**/*.rs`, `crates/*/examples/**/*.rs`, `README.md`, `crates/*/README.md`, `scripts/**/*.{mjs,js,ps1}`, `package.json`) 및 전달 경로 하위 동종 파일 검사, `.rs` 줄 머리 `#[cfg(test)]` 이후 건너뛰기, `crates/*/tests/` 제외, T-10 인라인/블록 표시 및 빈 이유·짝 불일치 검증.
  - `tests/check-hangul.test.mjs` (신규): 임시 디렉터리 기반 `check-hangul.mjs` 규칙 단위·CLI 테스트 7건.
  - `crates/rtt-llm/src/catalog.rs`: 모델 목록·시험·HTTP 오류(`CatalogError`, `validate_base_url`, 네트워크/파싱/직렬화 오류) 영문화 및 단위 테스트 갱신.
  - `crates/rtt-llm/src/keystore.rs`: `PROVIDER_MISMATCH_NOTICE`(4.2 고정 문장), 자격 증명 저장소 읽기 실패 문구 영문화.
  - `crates/rtt-llm/tests/catalog_tests.rs`: 빈 대화 모델 목록 오류 기대 문자열 영문 갱신.
  - `crates/rtt-captions/src/first_run.rs`: `LIVE_CAPTIONS_MISSING_NOTICE`(4.2 고정 문장), `LiveCaptions.exe` 실행 실패 문구 영문화.
  - `crates/rtt-captions/src/mic_menu.rs`: B-4 한국어 UIA 이름 유지 및 T-10 표시 추가(L-2).
  - `crates/rtt-captions/src/preprocess.rs`: B-4 한국어 Windows 라이브 캡션 준비 문구 유지 및 T-10 블록 표시 추가(L-2).
  - `crates/rtt-captions/src/source.rs`: 언어 전환 재시작 타임아웃·등록부 미유지·등록부 쓰기 실패(4.2 고정 문장) 영문화.
  - `crates/rtt-testkit/src/llm.rs`: `FakeReplySuggester` 기본 한국어 gloss 예시(B-6)에 T-10 블록 표시 추가.
  - `crates/rtt-testkit/README.md`: UI 알림 예시(`Hotkey registration failed`, 4.2) 영문화 및 번역 예시(B-6) T-10 표시 추가.
  - `crates/rtt-tui/src/cli.rs`: `USAGE`, 인자 누락·잘못된 값·`play`·알 수 없는 인자 오류 영문화(L-3) 및 단위 테스트 기대 문구 보강(EN-T7).
  - `crates/rtt-tui/src/main.rs`: `ALREADY_RUNNING_MESSAGE`, `NOT_A_TERMINAL_MESSAGE`(L-3), 단일 실행 잠금·로그 초기화·종료 오류 영문화.
  - `crates/rtt-tui/src/theme.rs`: `--theme` 파싱 오류 영문화(L-3), 문서 주석 영문화, 단위 테스트 기대 문구 보강.
  - `crates/rtt-tui/examples/tui-demo.rs`: 시연용 한국어 번역/gloss 데이터(B-6) T-10 블록 표시, CLI 인자 오류·비터미널 안내·시연 폴더 표시명 영문화.
- **`crates/rtt-llm/prompts/` 무변경(B-1)**: `git diff main -- crates/rtt-llm/prompts` 비어 있음.

---

## 2. 남긴 한글과 이유 (T-10 표시 목록) 및 L-2 확인 결과

| 파일 | 위치 | 분류 | 남긴 내용 및 이유 |
|---|---|---|---|
| `crates/rtt-captions/src/mic_menu.rs` | L51, L54, L57 | B-4 | `SETTINGS_NAMES` (`"설정"`), `PREFERENCES_NAMES` (`"기본 설정"`), `MICROPHONE_NAMES` (`"마이크 오디오 포함"`) — 각 줄 끝 `// hangul-ok: B-4 Windows Live Captions UIA label` |
| `crates/rtt-captions/src/preprocess.rs` | L188–L196 | B-4 | `is_idle_guidance_text`의 한국어 Windows 라이브 캡션 대기/설정 안내문 7개 — `// hangul-ok-begin: B-4 Korean Windows Live Captions idle/setup placeholder strings` … `// hangul-ok-end` |
| `crates/rtt-testkit/src/llm.rs` | L339–L360 | B-6 | `FakeReplySuggester` 기본 한국어 gloss 가짜 응답 예시 — `// hangul-ok-begin: B-6 synthetic Korean reply gloss fixtures for fake LLM output` … `// hangul-ok-end` |
| `crates/rtt-testkit/README.md` | L77, L88 | B-6 | 코드 예제의 한국어 번역 샘플 `"와, 빠르네."` — `// hangul-ok: B-6 Korean translation sample` |
| `crates/rtt-tui/examples/tui-demo.rs` | L35–L212 | B-6 | 오프라인 시연용 합성 한국어 번역·답변 gloss 스크립트 및 초기 항목 — `// hangul-ok-begin: B-6 synthetic Korean translation and reply gloss demo data` … `// hangul-ok-end` |

- **L-2 확인 (영어 Windows용 문자열 존재 여부)**:
  - `crates/rtt-captions/src/mic_menu.rs`: 영어 Windows UIA 이름이 **이미 모두 들어 있음** (`"Settings"`, `"Preferences"`, `"Include microphone audio"`). 또한 `AutomationId`(`SettingsButton`, `PreferencesButton`, `MicrophoneMenuFlyoutItem`)를 우선 매칭한다.
  - `crates/rtt-captions/src/preprocess.rs`: 영어 Windows 라이브 캡션 대기/설정 문구가 **이미 모두 들어 있음** (`"ready to caption"`, `"captions will appear"`, `"downloading speech"`, `"downloading language"`, `"setting up live captions"`, `"getting ready to caption"`, `"live captions is ready"`).
- **지운 테스트**: 0건 (삭제 또는 `#[ignore]` 전환 없음).
- **용어표(4.1)와 다르게 쓴 말**:
  - `crates/rtt-llm/src/keystore.rs` L124: `"Could not read credential store: {err}"` — 원문이 `자격 증명 저장소 읽기 실패`이며 `KeyStore` 트레이트(`CredentialKeyStore` 및 `MemoryKeyStore` 공통) 계층이므로 `Credential Manager` 대신 `credential store`를 사용했다.
  - 그 외 4.1 용어(`Live Captions`, `the Settings tab`, `chat models`, `model test`, `registry`) 및 4.2 고정 문장, L-3 명령줄 문구는 명세와 바이트 단위로 일치한다.

---

## 3. 새로 추가한 `unsafe` 블록

- 없음 (0건).

---

## 4. 실제로 돌린 검증과 결과

- **빌드 출력 경로**: `C:\Users\user\source\RTT\.worktrees\w3\target`
- **테스트 규칙 결과**:
  - **EN-T1** (`pwsh -NoProfile -File scripts/check.ps1`): **통과**
    - `cargo fmt --check`: 통과
    - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
    - `cargo test --workspace`: 통과 (**447 passed, 0 failed, 12 ignored**, 총 459; 0.3.1 기준 447 passed 유지, 삭제 0)
    - `node scripts/sync-version.mjs --check`: 통과 (`0.3.1`)
  - **EN-T2** (`node scripts/check-hangul.mjs crates/rtt-llm crates/rtt-captions crates/rtt-testkit crates/rtt-tui/src/cli.rs crates/rtt-tui/src/main.rs crates/rtt-tui/src/theme.rs crates/rtt-tui/examples`): **통과** (`[check-hangul] no Hangul in 31 files`, `scripts/check-hangul.mjs` 포함 시 32 files 통과)
  - **EN-T3**: `crates/rtt-llm/src/catalog.rs`, `crates/rtt-llm/tests/catalog_tests.rs`, `crates/rtt-tui/src/cli.rs`, `crates/rtt-tui/src/theme.rs` 테스트를 영문 문구 기대값으로 갱신·보강하여 전부 통과.
  - **EN-T7**:
    - `git diff main -- crates/rtt-llm/prompts`: 비어 있음 (통과)
    - `node --test "tests/*.test.mjs"`: **통과** (11 passed, 0 failed — `check-hangul.test.mjs` 7건 + `npm-launcher.test.mjs` 4건)
- **금지 사항 준수**: push 없음, `npm publish` 없음, 창·소리 실행 없음, 실제 LLM 호출 없음, API 키 출력·저장 없음, `prompts/` 무변경, 사용자 전역 npm/PATH/`%LOCALAPPDATA%\RTT`/`RTT/api-key` 미접촉.

---

## 5. 미검증 항목

- **미검증**: 실제 `rtt.exe` 바이너리로 비터미널 실행·중복 실행·잘못된 인자 실행을 직접 띄우는 종단 검증(A-5, E3 오케스트레이터 단계 범위; 단 `rtt-tui` 통합 테스트 `non_tty_stdout_exits_with_code_one_without_entering_tui`, `invalid_theme_flag_exits_with_code_one_and_error_line`, `u10_invalid_mode_and_missing_play_file_exit_with_code_one`는 `cargo test --workspace`에서 통과함).
- **미검증**: 실제 `LiveCaptions.exe` 실행 실패/재시작 타임아웃/등록부 쓰기 실패 경로 및 실제 공급자 HTTP 오류 응답(창·실제 LLM 호출 금지 규칙에 따라 오프라인 mock 서버 및 단위 테스트로만 검증).
- **미검증**: W1·W2 변경 병합 후 전체 기본 대상에 대한 `node scripts/check-hangul.mjs` 통과 및 3단계(L-6: `README.md`, `crates/rtt-tui/README.md`, `scripts/check.ps1`, 0.4.0 버전 올림)는 E2 지시 대기.

---

## E2 (3단계: L-6 — README 영문화·`check.ps1` 한글 검사 편입·0.4.0 버전 올림)

### E2-1. 구현 요약
- **기준 커밋**: `252f37c` (`git merge main` fast-forward, 충돌 없음)
- **커밋**: `7d7c144` — `w3: rewrite READMEs in English, add Hangul guard to check.ps1, and bump to 0.4.0 (EN)`
- **바꾼 파일 목록** (6개, 모두 계획서 2장 L-6 W3 소유 경로 내):
  - `README.md`: 실제 화면 캡처(`reports/W1-en-captures.md`) 및 4.1 용어표(`Live` / `Sessions` / `Playback` / `Settings`, `Translate` / `Transcribe` / `Record only`, `Mic off` / `Mic record` / `Mic transcribe`, `Caption language` / `Translate to`, `Custom`) 기준으로 npm 패키지용 영문 README 작성. 한 줄 소개, 요구 사항(Windows 11 22H2 이상, Live Captions), `npm i -g @bitefoundry/rtt` 설치, 업데이트(실행 중인 `rtt` 먼저 종료), 첫 실행 흐름(Live Captions setup → API key → Select model), 지원 공급자 표, 언어(`F10` 변경 및 기본 대상 언어 `Korean`), 주요 키 표, 데이터 저장 위치(`%LOCALAPPDATA%\RTT`, `Documents\RTT`, Windows Credential Manager `RTT/api-key`), 삭제 방법, License `MIT` 포함. 개인 정보 및 한글 미포함.
  - `crates/rtt-tui/README.md`: 실제 영문 CLI 사용법·단일 실행/비터미널 오류 문구·키 조작·화면 구성을 기준으로 영문화(한글 0건).
  - `crates/rtt-testkit/README.md`: E1(`3c7bf4a`)에서 이미 영문화 및 B-6 T-10 표시 완료, 추가 변경 불필요 확인.
  - `scripts/check.ps1`: `node scripts/check-hangul.mjs`(인자 없이 전체 기본 대상) 단계 추가.
  - `Cargo.toml`: `[workspace.package] version`을 `0.3.1` → `0.4.0`으로 변경.
  - `Cargo.lock`: 워크스페이스 12개 크레이트의 `version = "0.3.1"` → `"0.4.0"` 줄만 변경(외부 의존성 변경 0건).
  - `package.json`: `node scripts/sync-version.mjs`로 `"0.3.1"` → `"0.4.0"` 동기화.

### E2-2. 전체 한글 검사에서 다른 작업자 파일 잔여 한글 여부
- `main`(`252f37c`) 병합 직후 전체 검사(`node scripts/check-hangul.mjs`) 결과: 72건 모두 `README.md` 및 `crates/rtt-tui/README.md`에서만 발생했고, **다른 작업자(W1·W2) 파일의 잔여 한글은 0건**이었다.
- README 영문화 후 전체 검사 결과: `[check-hangul] no Hangul in 106 files` (위반 0건).

### E2-3. 실제로 돌린 검증과 결과
- **빌드 출력 경로**: `C:\Users\user\source\RTT\.worktrees\w3\target`
- `pwsh -NoProfile -File scripts/check.ps1`: **통과**
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
  - `cargo test --workspace`: 통과 (**451 passed, 0 failed, 12 ignored**, 총 463; W1 `en_ui_tests` 포함)
  - `node scripts/sync-version.mjs --check`: 통과 (`package.json version is 0.4.0`)
  - `node scripts/check-hangul.mjs`: 통과 (`[check-hangul] no Hangul in 106 files`)
- `node --test "tests/*.test.mjs"`: **통과** (11 passed, 0 failed)
- `git diff main -- crates/rtt-llm/prompts`: 비어 있음 (통과)
- `npm pack --dry-run` 파일 목록 (`@bitefoundry/rtt@0.4.0`, release 빌드 전이므로 `bin/rtt.exe`는 E3 `build-npm.mjs` 단계에서 배치됨):

```text
npm notice package: @bitefoundry/rtt@0.4.0
npm notice Tarball Contents
npm notice 1.1kB LICENSE
npm notice 3.8kB README.md
npm notice 510B package.json
npm notice Tarball Details
npm notice name: @bitefoundry/rtt
npm notice version: 0.4.0
npm notice filename: bitefoundry-rtt-0.4.0.tgz
npm notice package size: 2.7 kB
npm notice unpacked size: 5.4 kB
npm notice shasum: 6ab49c83cf9bc7dd85ca4d208235a8d16f0c3d77
npm notice total files: 3
```

### E2-4. 미검증 항목
- **미검증**: release `bin/rtt.exe`를 포함한 최종 `npm pack` / `npm-smoke.ps1` / `check-imports.ps1` 및 `rtt.exe --version` (`rtt 0.4.0`) 실실행 검증(E3 오케스트레이터 단계 범위).

---

## EN-FIX1 (11장: F-1 문장 수정 및 `--help`/`-h`)

### FIX1-1. 구현 요약
- **기준 커밋**: `9406094` (`git merge main` fast-forward, 충돌 없음)
- **커밋**: `6ec72e7` — `w3: update Live Captions unavailable copy and add --help/-h (EN)`
- **바꾼 파일 목록** (9개, 모두 계획서 11.1 소유 경로 내):
  - `crates/rtt-captions/src/first_run.rs`: `LIVE_CAPTIONS_MISSING_NOTICE`를 `on this version of Windows`로 수정(F-1).
  - `crates/rtt-tui/src/onboarding.rs`: `MISSING_LIVE_CAPTIONS_NOTICE` 및 `OnboardingStep::LiveCaptionsMissing` 두 줄 표시 첫 줄을 `on this version of Windows`로 수정(F-1).
  - `crates/rtt-tui/src/cli.rs`: `CliArgs.help: bool` 추가 및 어디에든 `-h`/`--help`가 있으면 다른 인자와 무관하게 도움말 우선(H-1), `pub fn help_text() -> String` 구현 및 80칸 이하 `", "` 줄바꿈(H-3, H-4), `USAGE`에 `[--help]` 추가(H-5), 단위 테스트 `h6_parses_help_flag_anywhere_and_help_text_matches_contract` 추가(H-6).
  - `crates/rtt-tui/src/main.rs`: `--version` 앞에서 `cli.help` 시 stdout 출력 후 종료 코드 0 즉시 반환(H-2).
  - `crates/rtt-tui/tests/integration_tests.rs`: 실제 바이너리로 `--help`/`-h`를 검증하는 `h6_help_flags_print_help_text_and_exit_zero_without_tty` 추가(H-6).
  - `crates/rtt-tui/tests/onboard_ui_tests.rs`: F-1 문장 길이 증가에 따른 80칸 줄바꿈에 맞춰 `t1_first_run_skips_unneeded_steps_and_handles_missing_consent_and_key_order`가 F-1 전체 문장을 검증하도록 갱신.
  - `reports/W1-en-captures.md`: 기존 U-6 캡처 생성 테스트(`RTT_WRITE_EN_CAPTURES=... cargo test -p rtt-tui --test en_ui_tests en_u6_captures_all_screens_at_80x24_and_52x16 -- --exact`)로 재생성(수동 편집 없음).
  - `README.md`: Getting started의 `rtt --version` 옆에 `rtt --help` 한 줄 추가(H-7).
  - `crates/rtt-tui/README.md`: Usage 줄에 `[--help]` 반영(H-5 일치).

### FIX1-2. 실제 `rtt.exe --help` 출력 전문

```text
rtt 0.4.0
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
  en-US, en-GB, en-AU, en-CA, en-IN, en-IE, en-NZ, zh-CN, zh-HK, zh-TW, fr-FR,
  fr-CA, pt-BR, pt-PT, es-ES, es-MX, ko-KR, ja-JP, de-DE, it-IT, da-DK

Translate to (--to):
  en, ko, ja, zh-Hans, zh-Hant, fr, de, es, pt, it, da, vi, id, ru

In the app: Tab switches tabs, F10 changes languages, q quits.
```

### FIX1-3. 다시 만든 캡처에서 F-1 문장이 보이는 두 화면

#### Onboarding — Live Captions unavailable (80x24)

```text

 Live Captions unavailable

 Live Captions is not available on this version of Windows (requires Windows 11
 22H2 or later).
 Only recording and playback work.

















 Enter Continue
```

#### Onboarding — Live Captions unavailable (52x16)

```text

 Live Captions unavailable

 Live Captions is not available on this version of
 Windows (requires Windows 11 22H2 or later).
 Only recording and playback work.









 Enter Continue
```

### FIX1-4. 실제로 돌린 검증과 결과
- **빌드 출력 경로**: `C:\Users\user\source\RTT\.worktrees\w3\target`
- `pwsh -NoProfile -File scripts/check.ps1`: **통과**
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
  - `cargo test --workspace`: 통과 (**453 passed, 0 failed, 12 ignored**, 총 465; 기존 451 + 새 테스트 2건)
  - `node scripts/sync-version.mjs --check`: 통과 (`0.4.0`)
  - `node scripts/check-hangul.mjs`: 통과 (`[check-hangul] no Hangul in 106 files`)
- `git diff main -- crates/rtt-llm/prompts`: 비어 있음 (통과)
- `.\target\debug\rtt.exe --help`: 종료 코드 0, stderr 비어 있음, 위 전문 출력 확인.
- **미검증**: release 빌드 바이너리(`target/release/rtt.exe`) 및 npm 패키징(E3 오케스트레이터 단계 범위).
