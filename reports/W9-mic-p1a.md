# W9 Report — P1a (`probes/lc-mic dump` + search-first)

## 1. search-first 조사 결과 (LiveCaptions 설정 메뉴 UIA 제어)

### 조사한 채널 및 1차 출처
1. **`SakiRinn/LiveCaptions-Translator`** (`https://github.com/SakiRinn/LiveCaptions-Translator`, 브랜치 `master`, 라이선스 **Apache-2.0**):
   - 1차 소스 `src/utils/LiveCaptionsHandler.cs` (173줄) 직접 확인.
   - **쓸 수 있는 부분**: `ClickSettingsButton(AutomationElement window)` 메서드가 `LiveCaptionsDesktopWindow` 하위에서 `AutomationId == "SettingsButton"`을 `TreeScope.Descendants`로 찾아 `InvokePattern.Invoke()`로 설정 메뉴를 여는 패턴.
   - **한계**: `Preferences` 하위 메뉴 진입이나 `"Include microphone audio"` 토글 자동화 코드는 없음(사용자가 직접 클릭하도록 설정 버튼만 열어 줌).
2. **기존 저장소 코드 (`crates/rtt-captions/src/uia.rs`, `probes/g-uia/src/uia.rs`)**:
   - 이미 `windows = "0.62.2"`의 `CUIAutomation`, `ElementFromHandle`, `RawViewWalker`, `ComGuard`, `FindWindowW("LiveCaptionsDesktopWindow")` 패턴을 보유함.
3. **레지스트리 (`HKCU\Software\Microsoft\LiveCaptions\UI\AudioCaptureMode`)**:
   - Windows 11 Insider/공개 문서상 DWORD 값(`0`=없음, `1`=시스템, `2`=마이크, `3`=둘 다)으로 설명되나, 이 PC(Windows 11 25H2, LiveCaptions 10.0.26100.9818)에는 현재 값이 없어 P1b에서 `reg get/set/restore`로 별도 확인 예정.
4. **결론 (Reuse + Build)**:
   - 새 외부 의존성 없이 기존 `windows = "0.62.2"` COM/UIA 기반과 `LiveCaptionsHandler.cs`(Apache-2.0)의 `SettingsButton` + `InvokePattern` 패턴을 재사용하고, WinUI/XAML 팝업(`PopupRoot` 내부 서브트리 및 동일 PID의 별도 최상위 팝업 창 `Xaml_WindowedPopupClass`)을 모두 포착하는 `probes/lc-mic`을 독립 프로젝트로 구현.

## 2. 변경 요약

- `probes/lc-mic` 독립 cargo 프로젝트 생성 (`[workspace]` 선언, 루트 워크스페이스 제외; `probes/g-uia`와 동일 구조).
  - `src/cli.rs`: `lc-mic dump [--invoke <AutomationId|Name>]... [--hide] [--wait-ms <ms>]` 인자 파싱(연쇄 `--invoke` 지원).
  - `src/tree.rs`: 순수 Rust UIA 트리 모델(`UiNode`, `WindowTreeSnapshot`), 자막 텍스트 마스킹(`CaptionsTextBlock`, `ReadyToCaptionTextBlock` → `[REDACTED len=N]`), 타깃 매칭 우선순위(정확한 `AutomationId` → 대소문자 무시 `Name` 일치 → 부분 일치), `Invoke`/`ExpandCollapse` 패턴 선택, 내부 신규 서브트리 diff, 가짜 백엔드(`ProbeBackend`) 기반 단위 테스트.
  - `src/uia.rs`: `Win32ProbeBackend` — 이미 실행 중인 `LiveCaptionsDesktopWindow`에 붙어(새로 띄우거나 닫지 않음) 메인 창 + 동일 PID의 모든 visible 팝업 창을 `RawViewWalker`로 덤프. 지원 패턴(`Invoke`, `Toggle`, `ExpandCollapse`, `SelectionItem`, `Value`)과 상태 출력. `--invoke` 실행 후 열려 있던 메뉴는 오류 시에도 반드시 `Collapse` + `Esc`로 닫고, `--hide` 사용 시 `WindowStateGuard::drop`에서 원래 `GWL_EXSTYLE`/최소화/위치로 복원.
  - `src/main.rs`: CLI 진입점.

## 3. 오케스트레이터 실행 방법 (P-1 1단계)

바이너리 경로: `C:\Users\user\source\RTT\.worktrees\w9\probes\lc-mic\target\release\lc-mic.exe`
(또는 `probes\lc-mic` 폴더에서 `cargo run --release -- ...`)

1. **기본 트리 덤프** (이미 실행 중인 `LiveCaptions.exe` 대상, 자막 글은 `[REDACTED len=N]`으로 출력):
   ```powershell
   C:\Users\user\source\RTT\.worktrees\w9\probes\lc-mic\target\release\lc-mic.exe dump
   ```
2. **설정 버튼 열기 덤프** (예상 `AutomationId`: `SettingsButton`, 위 1번 출력에서 확인된 값 사용):
   ```powershell
   C:\Users\user\source\RTT\.worktrees\w9\probes\lc-mic\target\release\lc-mic.exe dump --invoke SettingsButton
   ```
3. **하위 메뉴(Preferences / 기본 설정 등)까지 연쇄 열기 덤프** (2번 출력에서 확인된 AutomationId 또는 Name 사용):
   ```powershell
   C:\Users\user\source\RTT\.worktrees\w9\probes\lc-mic\target\release\lc-mic.exe dump --invoke SettingsButton --invoke Preferences
   ```
4. **RTT 숨김 상태(`--hide`)에서도 동일한지 확인**:
   ```powershell
   C:\Users\user\source\RTT\.worktrees\w9\probes\lc-mic\target\release\lc-mic.exe dump --hide --invoke SettingsButton
   ```

- 모든 `--invoke` 실행은 끝날 때(오류 포함) 열린 메뉴를 `Collapse` + `Esc`로 닫고 창 상태를 원래대로 복원합니다.
- 위 1~4 출력 결과를 W9에 보내 주시면 P1b(`get`/`set`/`reg`/`--hide` + `CAP-1`)로 진행합니다.

## 4. 규칙 ↔ 테스트 표

| 규칙 / 요구사항 | 테스트 이름 (`probes/lc-mic`) | 결과 |
|---|---|---|
| P-1 `dump`: 자막 텍스트 미출력(마스킹) 및 지원 패턴 출력 | `tree::tests::dump_redacts_caption_text_and_lists_patterns` | 통과 |
| P-1 `dump --invoke`: 연쇄 Invoke/Expand, 팝업 출력, 종료 시 메뉴 닫기 | `tree::tests::dump_chained_invoke_opens_popups_and_always_closes_menus` | 통과 |
| P-1 실행 규칙: 중간 실패 시에도 이미 연 메뉴 닫기 보장 | `tree::tests::dump_invoke_still_closes_opened_menu_when_second_target_missing` | 통과 |
| P-1 타깃 매칭: AutomationId 우선, 마스킹된 자막 노드 제외 | `tree::tests::match_priority_prefers_exact_automation_id_over_name_and_skips_caption_nodes` | 통과 |
| P-1 내부 팝업 감지: 메인 창 내부 XAML flyout diff | `tree::tests::find_new_subtrees_detects_in_window_flyout_additions` | 통과 |
| CLI 파싱: `dump`, 연쇄 `--invoke`, `--hide`, `--wait-ms`, 오류 거부 | `cli::tests::parse_dump_defaults_and_chained_invokes`, `cli::tests::parse_rejects_missing_or_invalid_arguments` | 통과 |

## 5. 빌드·검증 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w9\probes\lc-mic\target`
- `probes/lc-mic` 검증:
  - `cargo fmt --check`: 통과
  - `cargo clippy --all-targets -- -D warnings`: 통과 (경고 0건)
  - `cargo test`: **7 passed / 0 failed** (가짜 트리 단위 테스트만 수행)
  - `cargo build --release`: 통과
- 비-테스트 코드 감사: `probes/lc-mic/src/*.rs` 비-테스트 코드에 `unwrap`/`expect`/`panic!` **0건** (`unsafe`는 `src/uia.rs` Win32/UIA COM 호출에 한해 모두 `SAFETY` 주석과 함께 사용).
- 루트 워크스페이스 파일 변경 없음. 실제 `LiveCaptions.exe`·마이크·스피커 미접촉, OpenAI 호출 0회.

## 6. 추가한 의존성과 근거

- 루트 워크스페이스 신규 의존성: **없음**.
- 독립 probe `probes/lc-mic/Cargo.toml`:
  - `windows = "0.62.2"` (MIT OR Apache-2.0, 기존 `Cargo.toml` 및 `probes/g-uia`와 동일 버전; UIA·Win32 창/키보드 feature만 활성화, 딸려 오는 crate 14개 모두 `windows-*` 및 proc-macro 표준 셋).

## 7. 미검증 항목

- **미검증**: 실제 `LiveCaptions.exe` 프로세스를 대상으로 한 `lc-mic dump` 및 `lc-mic dump --invoke` 실행 (지시서 규칙에 따라 W9는 실행 금지, 오케스트레이터가 실행하여 결과 전달 예정).
