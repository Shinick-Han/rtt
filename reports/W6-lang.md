# W6 작업 보고서 — 언어 선택 (LANG) M1: 화면

- 작업자: W6 (`rtt/w6-lang`)
- 작업 폴더: `C:\Users\user\source\RTT\.worktrees\w6`
- 기준 커밋: `fc55a24` (이전 W6 WIP 이어받기) + `main` 병합 (`b1b4bc1`, W7 LANG M1 반영) → 코드 마무리 커밋 `5910409`
- 계약 확인: `CONTRACT_VERSION = 4` (`crates/rtt-core/src/lib.rs`), `SESSION_CONTRACT_VERSION = 3` (`crates/rtt-session-core/src/lib.rs`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w6\target`

## 1. 변경 요약

M1 소유 범위(`crates/rtt-tui`, `crates/rtt-uicommon`, `reports/W6-lang.md`) 안에서 `docs/lang-plan.md` 4.7(U-L1~U-L7)과 5장 필수 테스트(T-1~T-8)를 완성했습니다. M0이 만든 계약(3장)과 배선(3.4)은 변경하지 않았으며, 실제 OpenAI 호출은 0회입니다.

### 바꾼 파일
- `crates/rtt-uicommon/src/format.rs`: `FormattedReply::Structured`의 쌍 타입을 `(String, String)`에서 `(String, Option<String>)`으로 변경해 해설이 없는 답변(`gloss: None`, U-L4)을 보존. 공백만 있는 해설은 `None`으로 정규화.
- `crates/rtt-tui/src/state.rs`:
  - `LangPanelRow`, `LangPanelState`, `TuiAction::Sessions(Vec<SessionCommand>)` 추가.
  - 실시간 탭 F10으로 언어 패널 열기(답변 칸이 열려 있으면 닫고, 녹음만 모드에서도 열림), 패널 열린 동안 `↑↓←→`/`Enter`/`Esc`/`Ctrl+C`만 처리, `Enter` 시 바뀐 항목만 `SetCaptionLocale`/`SetTarget` 송신(U-L1).
  - `SessionUpdate::Languages` 및 `SessionUpdate::Mode` 처리: 같은 언어(번역 모드) 1회 알림(`듣는 언어와 번역 언어가 같아 번역하지 않습니다`), `NeedsRestart` 1회 알림(`라이브 캡션을 껐다 켜면 <이름>(으)로 바뀝니다`), `Failed` 빨간 1회 알림(`<이름>(으)로 바꾸지 못했습니다: <reason>`)(U-L2).
  - `reply_options`를 `Vec<(String, Option<String>)>`으로 갱신하고 1~3 복사는 `text` 유지(U-L4).
  - 단위 테스트 T-1~T-3 및 T-4 알림 상태 전이 테스트 추가.
- `crates/rtt-tui/src/render.rs`:
  - `build_lang_panel_lines`: 테두리·배경·화살표 장식 없이 선택 줄 값만 흰색 굵게(`primary_bold`), 다른 줄 값 `body`, 이름표·안내 `muted`, 키 이름 `body` > 설명 `muted`, 설치 언어팩 1개 이하일 때 Windows 음성 언어팩 안내 한 줄 표시(U-L1). 패널이 열린 동안 하단 프레임 테두리에 안내 문구가 중복되지 않도록 처리.
  - `build_mode_with_lang_spans` / `render_status_bar`: 번역(`번역 영어→한국어`), 전사(`전사 영어`), 녹음만(`녹음만`), 같은 언어 흐린 색, `Applying`(`<to>…` 흐린 색), `NeedsRestart`/`Failed`(`<to>` 흐린 색), `Unknown`(언어 생략), 좁은 폭에서 언어 부분 최우선 축약(U-L2).
  - `render_bottom_border_hints`: 실시간 탭 하단 안내 `Tab 화면 · F10 언어 · Ctrl+L 비우기` 및 축약 순서(`Ctrl+L 비우기` → `F10 언어`)(U-L3).
  - `build_reply_lines`: `gloss`가 `None`이면 답변 문장만 표시(U-L4).
  - 단위 테스트 T-4, T-5, T-6, T-8 추가.
- `crates/rtt-tui/src/cli.rs`: `--to <code>` 및 `--from <tag>` 옵션 파싱과 허용 값 목록 오류 메시지 추가(U-L5), 단위 테스트 T-7 추가.
- `crates/rtt-tui/src/main.rs`: `CliArgs::to`, `CliArgs::from`을 `TuiLaunchConfig`로 전달(U-L5). M0 배선(3.4) 유지(U-L6).
- `crates/rtt-tui/src/runner.rs`: `TuiLaunchConfig`, `TuiSessionOverrides`, `prepare_tui_session_with_overrides` 추가. `--to`는 이번 실행의 `ctrl_cfg.target_language`와 `gate.set_target_language`에만 적용해 `tui.json`에 저장하지 않고, `--from`은 시작 시 `SessionCommand::SetCaptionLocale` 전송. `TuiAction::Sessions` 처리 및 `NoopSessionBackend::snapshot()`에 `Languages` 포함(U-L5, U-L6).
- `crates/rtt-tui/src/lib.rs`: `LangPanelRow`, `LangPanelState`, `TuiSessionOverrides`, `prepare_tui_session_with_overrides` 공개 re-export.
- `crates/rtt-tui/src/fake_backend.rs`: `FakeSessionBackend`에 `SetCaptionLocale`(설치 목록 확인·미설치 시 `Error`), `SetTarget`, `snapshot()`의 `Languages`, `with_languages` 빌더 및 테스트 추가(U-L7).
- `crates/rtt-tui/examples/tui-demo.rs`: `--from <tag>`, `--to <code>` CLI 지원 및 `FakeSessionBackend` 초기 언어 명령 반영(U-L7).
- `crates/rtt-tui/tests/integration_tests.rs`: 통합 테스트 `lang_t7_cli_to_and_from_exit_codes_and_to_does_not_write_tui_json` 추가(T-7).

### 문자열·구조가 바뀐 기존 테스트 수정 내역
- `crates/rtt-tui/src/render.rs`:
  - `t7_live_hints_include_ctrl_l_clear_in_all_modes_and_drop_it_first_when_narrow`: 실시간 탭 기본 안내 기대 문자열에 `· F10 언어` 반영(80열 `... · F10 언어 · Ctrl+L 비우기`, 좁은 폭에서 `Ctrl+L 비우기`가 먼저 빠지고 `F10 언어` 유지).
- `crates/rtt-tui/src/cli.rs`:
  - `u10_parses_defaults_mode_theme_and_play_subcommand`: `CliArgs` 리터럴에 `to: None`, `from: None` 필드 추가.
- `crates/rtt-uicommon/src/format.rs`:
  - `formats_all_reply_states_for_r4_b`: `FormattedReply::Structured` 기대값을 `(String, Option<String>)` 형식으로 갱신하고 `gloss: None` / 공백 `gloss` 케이스 추가.

## 2. 규칙 ↔ 테스트 표

| 규칙 | 구현 위치 | 테스트 ID | 테스트 함수 | 결과 |
| --- | --- | --- | --- | --- |
| U-L1 F10 패널 열기·답변 닫기·Esc 취소·녹음만 모드 지원 | `crates/rtt-tui/src/state.rs`, `render.rs` | T-1 | `state::tests::lang_t1_f10_opens_panel_closes_reply_and_esc_closes_without_command` | 통과 |
| U-L1 ←→ 순환(설치 목록 / 14개)·Enter 변경분만 전송 | `crates/rtt-tui/src/state.rs` | T-2 | `state::tests::lang_t2_arrows_cycle_installed_and_all_targets_enter_emits_only_changed` | 통과 |
| U-L1 패널 열린 동안 다른 키 무시·Ctrl+C 종료 | `crates/rtt-tui/src/state.rs` | T-3 | `state::tests::lang_t3_panel_ignores_other_keys_and_allows_ctrl_c_quit` | 통과 |
| U-L2 상태 줄 모든 상태·색상·1회 알림·좁은 폭 언어 최우선 축약 | `crates/rtt-tui/src/render.rs`, `state.rs` | T-4 | `render::tests::lang_t4_status_bar_renders_all_language_states_and_drops_lang_first_when_narrow`, `state::tests::lang_t4_one_shot_alerts_for_same_language_needs_restart_and_failed` | 통과 |
| U-L3 하단 안내 `F10 언어` 및 축약 순서(`Ctrl+L` → `F10`) | `crates/rtt-tui/src/render.rs` | T-5 | `render::tests::lang_t5_live_hints_include_f10_lang_and_drop_ctrl_l_then_f10_when_narrow` | 통과 |
| U-L4 답변 해설 유무 표시·1~3 `text` 복사 | `crates/rtt-uicommon/src/format.rs`, `crates/rtt-tui/src/render.rs`, `state.rs` | T-6 | `render::tests::lang_t6_reply_renders_with_and_without_gloss_and_copies_text`, `rtt_uicommon::format::tests::formats_all_reply_states_for_r4_b` | 통과 |
| U-L5 CLI `--to`/`--from` 파싱·오류·`--to` 미저장·`--from` 시작 전송 | `crates/rtt-tui/src/cli.rs`, `runner.rs`, `main.rs` | T-7 | `cli::tests::t7_parses_to_and_from_flags_and_reports_allowed_values_on_error`, `integration_tests::lang_t7_cli_to_and_from_exit_codes_and_to_does_not_write_tui_json` | 통과 |
| U-L1 단일 언어팩 안내 줄 및 패널 스타일(색·굵기·키 밝기) | `crates/rtt-tui/src/render.rs` | T-8 | `render::tests::lang_t8_f10_panel_styling_and_single_installed_pack_hint` | 통과 |
| U-L6 M0 배선(3.4) 유지 | `crates/rtt-tui/src/runner.rs`, `main.rs` | 기존+T-7 | `integration_tests::*` (12개) | 통과 |
| U-L7 가짜 백엔드 및 `tui-demo` 지원 | `crates/rtt-tui/src/fake_backend.rs`, `examples/tui-demo.rs` | 단위+빌드 | `fake_backend::tests::fake_backend_handles_set_caption_locale_set_target_and_languages_snapshot`, `clippy --all-targets` | 통과 |

## 3. TestBackend 출력 예 (80열, 40열)

실제 `ratatui::backend::TestBackend` + `render_tui` 출력(`lang_t8_f10_panel_styling_and_single_installed_pack_hint` 기준):

### 3.1 80열 × 16행 — F10 언어 패널(설치 언어팩 2개) 및 상태 줄
```text
╭ 실시간 · 세션 ───────────────────────────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ ──────────────────────────────────────────────────────────────────────────── │
│ 듣는 언어   영어(미국)                                                       │
│ 번역 언어   한국어                                                           │
│                                                                              │
│ ↑↓ 항목 · ←→ 바꾸기 · Enter 적용 · Esc 닫기                                  │
╰──────────────────────────────────────────────────────────────────────────────╯
                                                  번역 영어→한국어 · 오늘 $0.00
```

### 3.2 80열 × 16행 — F10 언어 패널(설치 언어팩 1개, T-8 안내 줄 포함)
```text
╭ 실시간 · 세션 ───────────────────────────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ ──────────────────────────────────────────────────────────────────────────── │
│ 듣는 언어   영어(미국)                                                       │
│ 번역 언어   한국어                                                           │
│ 다른 언어는 Windows에서 그 언어의 음성 언어팩을 받으면 나옵니다              │
│                                                                              │
│ ↑↓ 항목 · ←→ 바꾸기 · Enter 적용 · Esc 닫기                                  │
╰──────────────────────────────────────────────────────────────────────────────╯
                                                  번역 영어→한국어 · 오늘 $0.00
```

### 3.3 40열 × 14행 — 좁은 폭 F10 언어 패널(단일 언어팩 줄바꿈 + 단축 안내) 및 상태 줄
```text
╭ 실시간 · 세션 ───────────────────────╮
│                                      │
│                                      │
│                                      │
│                                      │
│ ──────────────────────────────────── │
│ 듣는 언어   영어(미국)               │
│ 번역 언어   한국어                   │
│ 다른 언어는 Windows에서 그 언어의    │
│ 음성 언어팩을 받으면 나옵니다        │
│                                      │
│ ↑↓←→ · Enter 적용 · Esc 닫기         │
╰──────────────────────────────────────╯
          번역 영어→한국어 · 오늘 $0.00
```

*(40열에서 마이크 전사 표시까지 겹치는 경우(`lang_t4` 검증): `번역 영어→한국어 · 마이크 전사 · 오늘 $0.03`(42셀 > 38셀)에서 언어 부분이 최우선으로 빠져 `번역 · 마이크 전사 · 오늘 $0.03`으로 표시됨.)*

## 4. 실행한 명령과 결과

1. `cargo fmt; .\scripts\check.ps1` (커밋 `5910409` 기준):
   - `cargo fmt --check`: 통과
   - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0, `examples/tui-demo.rs` 포함)
   - `cargo test --workspace`: **393 passed, 0 failed, 10 ignored** (`ALL CHECKS PASSED`)
     - `rtt-tui` unit: 82 passed, 0 failed
     - `rtt-tui` integration: 12 passed, 0 failed, 1 ignored (`s4_measure_real_recording_session_25s`)
     - `rtt-uicommon` unit: 12 passed, 0 failed
2. `cargo test -p rtt-tui --lib lang_t8_f10_panel_styling_and_single_installed_pack_hint -- --nocapture` (80열·40열 TestBackend 출력 캡처 후 소스 원복): 1 passed, 0 failed.

## 5. 의존성 변화

- 없음 (`Cargo.toml`, `Cargo.lock` 변경 없음).

## 6. 미검증 항목

- **실제 Live Captions 등록부 전환·재시작 및 파이프라인 언어 분기**: W9 소유 범위(`rtt-captions`, `rtt-runtime`, `rtt-pipeline`)로 본 작업에서는 가짜 백엔드(`FakeSessionBackend`, `TestBackend`, `SharedEngineGate` M0 스텁)로만 검증함. M2 병합 후 실기 통합 검증 필요.
- **실제 터미널(TTY) 인터랙티브 화면 및 `tui-demo` 시각 확인**: 지시서 제약에 따라 창을 띄우거나 장치를 쓰는 실행을 하지 않고 `TestBackend` 테스트로만 확인함.
- **실제 OpenAI API 호출 및 오디오 장치 녹음/재생**: 0회 실행(미검증).
