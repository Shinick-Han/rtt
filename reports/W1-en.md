# W1 Report — EN (TUI · uicommon · core 영어 UI 전환)

## 1. 구현 요약

- **기준 커밋**: `7271801` (`main`) → W2·W3 병합본 `409cdb7` (`main`) 병합 후 최종 검증 완료
- **작업 브랜치**: `rtt/w1-en`
- **범위**: 계획서(`docs/en-plan.md`) 5.1장 U-1~U-6, 6장 EN-T1~T5 (소유 경로: 계획서 2장 W1 행)
- **바꾼 파일 목록** (총 16개, 모두 계획서 2장 W1 소유 경로 내):
  - `crates/rtt-core/src/lang.rs`: `Lang::label` 14종 및 `CaptionLocale::label` 21종을 계획서 4.3 표대로 영문 전환; `Lang::style_hint`의 한국어 반말 힌트(`"Use casual 반말 consistently."`)는 B-1 규정에 따라 유지하고 T-10 표시 추가. (`.label()` 호출부 전수 조사 결과 저장·직렬화·설정 키 사용 없음, 화면·오류 표시 전용 확인.)
  - `crates/rtt-core/src/provider.rs`: `Provider::Custom.label()`을 `"Custom"`으로 전환.
  - `crates/rtt-uicommon/src/format.rs`: 계획서 4.2 고정 문장(`Translation failed`, `Hotkey registration failed`, `Partial translation off`, `Cost unknown`, `Today ${:.2}`, `Connecting to Live Captions…`, `Live Captions disconnected. Reconnecting…`, `Live Captions unavailable: {reason}`, `Error: {message}`) 및 주석·단위 테스트 영문 전환.
  - `crates/rtt-tui/src/current_renderer.rs`: 주석 및 테스트 기대 문구(`"Translation failed"`) 영문 전환.
  - `crates/rtt-tui/src/runner.rs`: 주석 내 한글 키 예시 표현 영문 전환.
  - `crates/rtt-tui/src/explorer.rs`: 탐색기 오류·빈 상태·드라이브 선택 문구(`Could not open folder: {err}`, `No drives available.`, `Select drive`, `No audio files to show`, `Could not display folder`) 및 단위 테스트 영문 전환(한국어 파일명 경로 보존 테스트는 B-6 유지).
  - `crates/rtt-tui/src/fake_backend.rs`: 데모 세션 이름(`Weekly product meeting`, `Interactive demo session`, `Recording-{seq:02}`), 계획서 4.2 고정 알림·오류(`Original audio file not found.`, `Cannot continue recording in an external file session.` 등) 영문 전환; 시연용 한국어 번역 문장은 B-6/U-5에 따라 유지하고 T-10 블록 표시 추가.
  - `crates/rtt-tui/src/onboarding.rs`: 계획서 4.2 `MISSING_LIVE_CAPTIONS_NOTICE` 및 동의·API 키 입력·모델 선택 화면 문구 전면 영문 전환; 52×16 좁은 폭에서 키 입력 하단 안내가 잘리지 않도록 반응형 축약 적용.
  - `crates/rtt-tui/src/settings_ui.rs`: 계획서 U-4 `NON_ASCII_KEY_HINT`·`KEY_REMOVE_CONFIRM_TEXT`, U-3 Windows 설정 안내 문구, 설정 탭 항목(`API`, `Provider`, `Key`, `Translation model`, `Reply model`, `Language`, `Caption language`, `Translate to`, `Test {:.1}s` 등) 영문 전환 및 열 정렬(22칸); 52×16에서 공급자 목록 자동 줄바꿈 및 모델 개수 요약 줄 축약 적용.
  - `crates/rtt-tui/src/state.rs`: `korean_ro` 함수 삭제(U-2/O-4); 탭·모드·복사 표시(`Copied`)·키 없음 상태(`No key`)·U-2 언어 변경 알림 문구 영문 전환; 한글 입력기 키 별칭(`'ㅂ'`, `'ㅣ'`, `'ㄱ'`)은 B-3에 따라 유지하고 T-10 블록 표시 추가.
  - `crates/rtt-tui/src/render.rs`: 하단 테두리 키 안내 단계별 문구, 프레임 없는 푸터, 상태 줄(`Mic record`, `Mic transcribe`, `Mic transcribe…`, `Mic transcribe failed`, `Them`/`Me` 이중 미터), Sessions·Playback·F10 Language 패널 문구 전면 영문 전환 및 영문 폭 기준 임계값·단위 테스트 갱신.
  - `crates/rtt-tui/tests/integration_tests.rs`: TUI 통합 테스트 UI 기대 문구 영문 전환(W2·W3 문자열 비하드코딩, O-2 준수).
  - `crates/rtt-tui/tests/onboard_ui_tests.rs`: 온보딩·설정 통합 테스트 기대 문구 영문 전환.
  - `crates/rtt-tui/tests/en_ui_tests.rs` (신규): EN-T4(모든 키 안내 단계 최소 폭 무잘림 및 영문 상태 줄 우선순위 탈락 순서), EN-T5(Live·Sessions·Settings·F10·Onboarding 화면에서 번역 문장 제외 한글 0자 검증), U-6(`80×24` 및 `52×16` 전체 화면 캡처 생성기) 테스트 4건 추가.
  - `reports/W1-en-captures.md` (신규): `TestBackend`로 캡처한 모든 주요 화면(`80×24`, `52×16`) 수록(U-6).
  - `reports/W1-en.md` (신규): 본 완료 보고서.
- **`crates/rtt-llm/prompts/` 무변경(B-1)**: `git diff main -- crates/rtt-llm/prompts` 비어 있음.

---

## 2. 남긴 한글과 이유 (T-10 표시 목록)

| 파일 | 위치 | 분류 | 남긴 내용 및 이유 |
|---|---|---|---|
| `crates/rtt-core/src/lang.rs` | L147 | B-1 | `Lang::Ko => Some("Use casual 반말 consistently.")` — 한국어 반말 레지스터 지시용 프롬프트 힌트 (`// hangul-ok: Korean register prompt hint (B-1)`) |
| `crates/rtt-tui/src/fake_backend.rs` | L102–L184 | B-6 / U-5 | 데모 세션 한국어 번역 출력 샘플 — `// hangul-ok-begin: demo Korean translation samples (B-6, U-5)` … `// hangul-ok-end` |
| `crates/rtt-tui/src/fake_backend.rs` | L276–L345 | B-6 / U-5 | 데모 세션 한국어 번역 출력 샘플 — `// hangul-ok-begin: demo Korean translation samples (B-6, U-5)` … `// hangul-ok-end` |
| `crates/rtt-tui/src/state.rs` | L1793–L1795 | B-3 | 한글 입력기 `q` 별칭(`'ㅂ'`) — `// hangul-ok-begin: Korean IME key alias for q (B-3)` … `// hangul-ok-end` |
| `crates/rtt-tui/src/state.rs` | L2311–L2323 | B-3 | 한글 입력기 `Ctrl+L`·`r` 별칭(`'ㅣ'`, `'ㄱ'`) — `// hangul-ok-begin: Korean IME key aliases for Ctrl+L and r (B-3)` … `// hangul-ok-end` |

- 위 5개소 외 `#[cfg(test)]` 내부 및 `crates/rtt-tui/tests/`의 한국어 번역 출력·한글 IME 키 입력·한글 파일명 경로 테스트 데이터(B-6)는 `scripts/check-hangul.mjs` 규칙상 테스트 영역으로 자동 제외된다.

---

## 3. 지운 테스트와 이유

- **지운 테스트**: **없음 (0건)** (`#[ignore]` 전환 없음).
  - 삭제된 `korean_ro` 함수에는 전용 단위 테스트가 없었다.
  - 신규 테스트 4건을 `crates/rtt-tui/tests/en_ui_tests.rs`에 추가했다(총 통과 테스트 447 → 451).

---

## 4. 용어표(4.1)와 다르게 쓴 말

- **Live 하단 테두리 키 안내 `F10 Lang`** (`crates/rtt-tui/src/render.rs`):
  - 용어표 4.1의 `F10 Language`를 그대로 쓰면 Live 1단계 힌트(`Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Language · Ctrl+L Clear`)가 **77칸**이 되어 80칸 화면의 테두리 가용 폭(`max_hint_w = 80 - 5 = 75`)을 초과하고 `Ctrl+L Clear`가 탈락한다.
  - `Tab Next tab`을 모든 탭에서 원문 그대로 유지하면서 `80×24`에서 전체 1단계 힌트가 살아남도록 Live 하단 테두리에서만 `F10 Lang`(73칸)을 사용했다(Translate/Transcribe 및 Record only 모두). F10 패널 제목(`Language`)과 Settings 탭 섹션 제목(`Language`)은 용어표 그대로 유지했다.
- **52×16 좁은 폭 반응형 축약 2곳**:
  - `crates/rtt-tui/src/onboarding.rs`: API 키 입력 단계 하단 안내를 64칸 이상(`80×24` 포함)에서는 `Start without key (transcription only)`로, 64칸 미만(`52×16`)에서는 잘림 방지를 위해 `Skip (transcription only)`로 표시했다.
  - `crates/rtt-tui/src/settings_ui.rs`: 모델 선택기 요약 줄을 60칸 이상(`80×24` 포함)에서는 `{chat} chat models · {stt} speech-to-text model (for future use)`로, 60칸 미만(`52×16`)에서는 ` (for future use)`를 생략한 `{chat} chat models · {stt} speech-to-text model`로 표시했다.
- 그 외 계획서 4.1 용어, 4.2 고정 문장, 4.3 언어/로캘 이름(`Lang::label` 14종, `CaptionLocale::label` 21종), U-2 언어 전환 알림, U-4 키 입력/삭제 문구는 명세와 일치한다.

---

## 5. 새로 추가한 `unsafe` 블록

- 없음 (0건).

---

## 6. 실제로 돌린 검증과 결과 (EN-T1~T5, U-6)

- **빌드 출력 경로**: `C:\Users\user\source\RTT\.worktrees\w1\target`
- **EN-T1** (`.\scripts\check.ps1`, `main` `409cdb7` 병합 후): **통과** (`ALL CHECKS PASSED`, exit 0)
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
  - `cargo test --workspace`: 통과 (**451 passed, 0 failed, 12 ignored**, 총 463; 삭제 0, 신규 4)
  - `node scripts/sync-version.mjs --check`: 통과 (`0.3.1`)
- **EN-T2** (`node scripts/check-hangul.mjs crates/rtt-tui/src crates/rtt-uicommon crates/rtt-core`): **통과** (`[check-hangul] no Hangul in 28 files`, exit 0)
  - `main` `409cdb7` 병합 완료로 W3 소유 `cli.rs`, `main.rs`, `theme.rs` 포함 28개 파일 전부 위반 0건.
  - 참고: `node scripts/check-hangul.mjs crates/rtt-tui crates/rtt-uicommon crates/rtt-core` 실행 시 남는 33건은 모두 `crates/rtt-tui/README.md`(W3 3단계 L-6 범위)에 있다.
- **EN-T3**: `rtt-uicommon`, `rtt-tui` 단위 테스트(83 passed) 및 통합 테스트(`integration_tests` 13 passed / 1 ignored, `onboard_ui_tests` 7 passed) 영문 기대값 갱신 후 전부 통과.
- **EN-T4** (`crates/rtt-tui/tests/en_ui_tests.rs`): **통과**
  - `en_t4_every_key_hint_tier_renders_intact_at_its_narrowest_width`: Live(Translate/Transcribe/Record only/Reply open/Suggesting)·Sessions·Playback·Explorer·Settings의 모든 하단 힌트 단계가 각 최소 폭에서 잘리지 않음을 검증.
  - `en_t4_status_bar_drops_items_in_strict_english_priority_order`: 영문 상태 줄이 폭 축소 시 `Today $…` → `English→Korean` → `Mic …` → 모드 순으로 탈락함을 검증.
- **EN-T5** (`crates/rtt-tui/tests/en_ui_tests.rs`): **통과**
  - `en_t5_no_hangul_on_live_settings_lang_panel_and_onboarding_screens`: Live(영문 샘플)·Sessions·Settings(키 있음/없음/모델 목록/키 변경)·F10 Language 패널·Onboarding(Missing/Consent/ApiKey/ModelSelect)의 `80×24` 및 `52×16` 렌더 버퍼에 한글 음절(`U+AC00..=U+D7A3`, `U+1100..=U+11FF`, `U+3130..=U+318F`)이 0자임을 검증.
- **U-6** (`en_u6_captures_all_screens_at_80x24_and_52x16`): **통과**
  - `reports/W1-en-captures.md` 생성 및 육안 검토 완료(80×24 및 52×16 모든 필수 화면에서 한글 UI 잔존 0, 52×16 Settings 모델 목록·키 변경 잘림 해소 확인).
- **금지 사항 준수**: push 없음, `npm publish` 없음, 창·소리 실행 없음, 실제 LLM 호출 없음, API 키 출력·저장 없음, `crates/rtt-llm/prompts/` 무변경, 사용자 전역 npm/PATH/`%LOCALAPPDATA%\RTT`/`RTT/api-key` 미접촉.

---

## 7. 미검증 항목

- **미검증**: 실제 Windows Terminal에서 `rtt.exe`를 띄워 라이브 캡션·마이크·전역 단축키·실제 공급자 API와 함께 화면을 육안 확인하는 종단 검증(창·소리·실제 LLM 호출 금지 규칙에 따라 `TestBackend` 버퍼 캡처 및 자동화 테스트로만 검증; 종단 확인은 오케스트레이터 E3 단계 범위).
