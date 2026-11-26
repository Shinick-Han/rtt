# W6 Report — ONBOARD-M1 (첫 실행 단계, 키 입력, 모델 목록, 설정 탭, 상태 줄·비용)

## 1. 구현 요약

- **소유 경로 내 변경만 수행**: `crates/rtt-tui`, `crates/rtt-uicommon`, `reports/W6-onboard-M1.md`. 계획서 3장 계약 및 M0 배선 시그니처(`run_tui_app`, `run_tui_loop_with_backends`, `SettingsBackend` 등)는 변경하지 않았다.
- **첫 실행 단계 (`crates/rtt-tui/src/onboarding.rs`, `runner.rs`)**:
  - `FirstRunCaptions` / `ConsentSession` 주입 지점을 추가해 `rtt-captions::first_run`의 세 상태(`Ready`, `NeedsConsent`, `Missing`)와 `ConsentProgress`(`WaitingForUser`, `Preparing`, `Ready`, `Closed`)를 테스트에서 모두 흉내 낼 수 있게 했다.
  - `run_tui_app`에서 런타임(`AssembledRuntime::start_gated`)을 시작하기 전에 필요한 첫 실행 단계만 2.2 순서대로 표시한다(`LiveCaptionsAvailability::Ready` + 키 있음이면 첫 실행 화면 없이 바로 진입).
  - `Missing` 또는 동의 `Esc` 건너뛰기 시 이번 실행만 `WorkMode::RecordOnly`로 시작하며 `tui.json`은 건드리지 않는다(L-5). `Missing`은 L-5 notice를 런타임에 전달한다.
- **키 입력 · 모델 목록 · 설정 탭 (`crates/rtt-tui/src/settings_ui.rs`, `state.rs`, `render.rs`, `terminal.rs`)**:
  - `CrosstermOps`에 `EnableBracketedPaste` / `DisableBracketedPaste`를 추가하고 이벤트 루프에서 `Event::Paste`를 처리한다.
  - `KeyInputState`: bracketed paste와 키 입력 모두 지원, `●` + 마지막 4글자 가림(8자 미만은 `●`만), `Debug` 마스킹(`[REDACTED]`), 비ASCII 차단 및 `"영문 입력 상태에서 붙여 넣어 주세요."` 흐림 안내, `Backspace` / `Ctrl+U`, `Provider::detect` `None`일 때 `Enter`에서 서버 호출 없이 공급자 선택 줄 표시(`←→` 6개 프리셋 + `직접 입력`), `직접 입력` 시 주소 입력 줄 추가.
  - `ModelPickerState`: 대소문자 무시 부분 일치 거르기, 스크롤 + 스크롤바, `기본`·단가(`$0.75 / $4.50`)·음성 인식 모델 수 줄, 시험 중 스피너 + `"시험 중"`, 성공 `"시험 0.8초"`, 실패 빨간 한 줄 이유. 첫 실행과 새 키 변경 시에는 `Translate` → `Reply` 두 시험을 이어서 한 뒤 `Apply`, 설정 탭 모델 줄에서는 해당 목적만 시험 후 `Apply`한다.
  - `ActiveTab::Settings` (`설정`): 탭 순서 `실시간 → 세션 → (재생) → 설정`, API/언어 6개 줄, `rtt 0.3.0 · <실행 파일 경로>`, `Delete` 두 번(3초 창)으로 키 삭제, 언어 줄에서 F10과 동일한 `SetCaptionLocale`/`SetTarget` 발행.
- **상태 줄·비용 (`crates/rtt-uicommon/src/format.rs`, `crates/rtt-tui/src/state.rs`, `render.rs`)**:
  - `format_cost_line`이 `stats.unpriced_model_seen`일 때 `"요금 미상"`을 반환한다.
  - 키가 없는 상태(`SettingsStatus.key == None`)일 때 상태 줄에 `"키 없음"`을 흐리게(`muted`) 표시하며, 좁은 폭 축소 우선순위는 기존 규칙(언어 → 세션 이름 → 마이크 레벨 → 시스템 레벨 → 비용/키 없음 → 마이크 라벨)을 그대로 따른다.
- **테스트용 가짜 (`crates/rtt-tui/src/fake_backend.rs`)**:
  - `FakeSettingsBackend`, `FakeFirstRunCaptions`, `FakeConsentSession`을 추가했다.
- **문구 참고**:
  - 계획서 4.8의 문구를 그대로 사용했다.
  - 설정 탭 하단 키 안내는 기존 프레임 탭(`실시간`, `세션`, `재생`)과 일관되게 하단 테두리에 `·` 구분자(`↑↓ 줄 · Enter 바꾸기 · Del 키 지우기 · Tab 화면`)로 배치했다.
  - `LiveCaptionsAvailability::Missing` 안내 화면은 U-1 규칙("제목 한 줄, 설명 두세 줄, 맨 아래 키 안내 한 줄")에 맞춰 제목 `"라이브 캡션 없음"`, L-5 본문 두 줄, 하단 `"Enter 계속"`으로 구성했다.

---

## 2. 규칙 ↔ 테스트 표

| 규칙 | 테스트 | 파일 | 결과 |
|---|---|---|---|
| U-1 / T-1 | `t1_first_run_skips_unneeded_steps_and_handles_missing_consent_and_key_order` | `crates/rtt-tui/tests/onboard_ui_tests.rs` | 통과 |
| U-2 / T-2 | `t2_key_input_paste_typing_masking_non_ascii_provider_picker_and_custom_url` | `crates/rtt-tui/tests/onboard_ui_tests.rs` | 통과 |
| U-3 / T-3 | `t3_model_picker_filter_scroll_price_suggested_speech_count_and_probe_states` | `crates/rtt-tui/tests/onboard_ui_tests.rs` | 통과 |
| U-4 / T-4 | `t4_settings_tab_navigation_enter_delete_twice_envvar_and_language_commands` | `crates/rtt-tui/tests/onboard_ui_tests.rs` | 통과 |
| U-5 / T-5 | `t5_unknown_price_and_no_key_status_bar_preserve_narrow_shrink_priority`, `format::tests::formats_cost_and_fallback_status_for_r4_b` | `crates/rtt-tui/tests/onboard_ui_tests.rs`, `crates/rtt-uicommon/src/format.rs` | 통과 |
| U-6 / T-6 | `cli::tests::onboard_t6_parses_version_flag_and_rejects_unknown_options_with_usage`, `b2_version_flag_prints_version_and_exits_zero_without_tty` | `crates/rtt-tui/src/cli.rs`, `crates/rtt-tui/tests/integration_tests.rs` | 통과 |
| U-7 / T-7 | `t7_ctrl_c_quits_and_other_shortcuts_are_ignored_in_onboarding_and_settings` | `crates/rtt-tui/tests/onboard_ui_tests.rs` | 통과 |
| 렌더 캡처 | `onboard_captures_all_report_renders_without_panicking` | `crates/rtt-tui/tests/onboard_ui_tests.rs` | 통과 |

### 문자열·계약 변화로 수정한 기존 테스트 (2건)
1. `crates/rtt-uicommon/src/format.rs` — `formats_cost_and_fallback_status_for_r4_b`: `unpriced_model_seen = true`일 때 기대값을 `"오늘 $0.05"` → `"요금 미상"` (`UNKNOWN_PRICE_TEXT`)으로 갱신(U-5).
2. `crates/rtt-tui/src/state.rs` — `tab_and_shift_tab_cycle_visible_tabs_and_hide_player_when_closed`: `visible_tabs()` 및 `Tab`/`Shift+Tab` 순환 기대값에 네 번째 탭 `ActiveTab::Settings` 반영(U-4).

---

## 3. TestBackend 렌더 결과 (텍스트)

`RTT_PRINT_RENDERS=1 cargo test -p rtt-tui --test onboard_ui_tests onboard_captures_all_report_renders_without_panicking -- --nocapture` 실행 결과 원문이다.

### 3.1 첫 실행 화면 1 — 라이브 캡션 없음 (`80x12`)
```text

 라이브 캡션 없음

 이 Windows에는 라이브 캡션이 없습니다(Windows 11 22H2 이상 필요).
 녹음과 재생만 쓸 수 있습니다.






 Enter 계속
```

### 3.2 첫 실행 화면 2 — 라이브 캡션 첫 설정 (`80x12`, `WaitingForUser · 0:42`)
```text

 라이브 캡션 첫 설정

 화면에 뜬 라이브 캡션 창에서 동의하면 음성 인식 파일을 받습니다(인터넷 필요).
 준비되면 자동으로 이어집니다.

 ⠷ 동의를 기다리는 중 · 0:42




 Esc 건너뛰기(이번에는 녹음만)
```

### 3.3 첫 실행 화면 3 — API 키 (`80x12`, OpenAI 키 판별)
```text

 API 키

 번역과 답변 추천에 쓸 API 키를 붙여 넣으세요. 키는 이 PC의 자격 증명
 관리자에만 저장됩니다.
 OpenAI · Google Gemini · Anthropic · OpenRouter · Groq · NVIDIA

 키  ●●●●●●●●●●●●…f2a9   OpenAI 키로 보입니다



 Enter 확인   Esc 키 없이 시작(받아 적기만)
```

### 3.4 모델 목록 (`80x14`, U-3, `"mini"` 거르기 + 42개 대화·9개 음성 모델)
```text

 모델 고르기

 번역 모델  mini_                                               입력해서 거르기
   gpt-5.4-mini        기본      $0.75 / $4.50
   gpt-5-mini
   gpt-4.1-mini
 대화 모델 42개 · 음성 인식 모델 9개는 다국어 2단계에서 씁니다





 ↑↓ 고르기   Enter 시험 후 고르기   Esc 닫기
```

### 3.5 설정 탭 (`80x16`, U-4, `시험 0.8초` + 버전·경로)
```text
╭ 실시간 · 세션 · 설정 ────────────────────────────────────────────────────────╮
│ API                                                                          │
│   공급자      OpenAI                                                         │
│   키          …f2a9   자격 증명 관리자                                       │
│   번역 모델   gpt-5.4-mini   시험 0.8초                                      │
│   답변 모델   gpt-5.4-mini                                                   │
│                                                                              │
│ 언어                                                                         │
│   듣는 언어   영어(미국)                                                     │
│   번역 언어   한국어                                                         │
│                                                                              │
│ rtt 0.3.0 · C:\Users\user\Tools\rtt\rtt.exe                                  │
│                                                                              │
│                                                                              │
╰──────────────────────────── ↑↓ 줄 · Enter 바꾸기 · Del 키 지우기 · Tab 화면 ─╯
                                                  번역 영어→한국어 · 오늘 $0.00
```

---

## 4. 실행한 명령과 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w6\target`
- `cargo fmt --check` → 통과 (exit 0)
- `cargo clippy --workspace --all-targets -- -D warnings` → 통과 (경고 0)
- `cargo test --workspace` → **426 passed, 0 failed, 10 ignored** (M0 418 passed 대비 +8, 삭제 0)
  - `rtt-uicommon`: 12 passed
  - `rtt-tui` unit (`lib`): 83 passed
  - `rtt-tui` `integration_tests`: 13 passed, 1 ignored
  - `rtt-tui` `onboard_ui_tests`: 7 passed
- 참고 (`scripts/check.ps1` 마지막 단계 `node scripts/sync-version.mjs --check`):
  - W6이 수정하지 않은 W7 소유 파일(`package.json`, `npm/rtt-win32-x64/package.json`)이 Windows worktree 체크아웃 시 CRLF로 체크아웃되어, LF만 비교하는 `scripts/sync-version.mjs --check`에서 `out of date`가 보고되었다. W6 소유 경로 외 파일이므로 건드리지 않았다.
- 실제 장치 실행, 창 띄우기, 소리 재생, 실제 API 호출, 사용자 전역 PATH/npm/`%LOCALAPPDATA%\RTT` 쓰기, push: **0회**.

---

## 5. 미검증 항목

- **미검증**: 실제 TTY 터미널(Windows Terminal / PowerShell)에서의 bracketed paste(`Event::Paste`) 동작 및 라이브 렌더링.
- **미검증**: W7의 실제 `SettingsController`(실제 HTTP 모델 목록·시험 호출·`config.json` 쓰기·`LlmSwitch` 교체) 및 W9의 실제 `CredentialKeyStore`·`live_captions_availability`·`ConsentHelper`와의 결합 실행(M2 병합 후 검증).
- **미검증**: `scripts/sync-version.mjs --check` 통과(위 CRLF 체크아웃 이슈 — W7 소유 경로).
