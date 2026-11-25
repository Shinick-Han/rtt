# W9 P1b 완료 보고서 — `lc-mic get/set`, 숨긴 창 복원 전략, CAP-1 UIA 구현

- **작업자**: W9 (`rtt/w9-gate`, worktree `C:\Users\user\source\RTT\.worktrees\w9`)
- **기반 병합**: `main` = `3214eb3` (M3 `7dbbbba` + M4 포함)
- **커밋**:
  - `6eaa772` — `w9: redact CaptionsScrollViewer subtree and add reg get/set/restore (P1b)` (P1b 선행분: 자막 가리기 + `reg` 유지)
  - `b365758` — `w9: implement lc-mic get/set hide strategies and CAP-1 UIA control (P1b)`

---

## 1. 구현 요약

### 1.1 확인된 UIA 경로 및 탐색 규칙
오케스트레이터의 P-1 메뉴 덤프 결과에 따라 아래 3단계 UIA 경로를 사용한다(레지스트리 경로는 이 빌드에서 미동작 확인되어 CAP-1에서는 사용하지 않고 `lc-mic reg`만 그대로 유지).

1. **설정 버튼**: `AutomationId = "SettingsButton"` 우선, 이름 대체 `"설정"` / `"Settings"` → `InvokePattern::Invoke()`
2. **기본 설정 하위 메뉴**: `AutomationId = "PreferencesButton"` 우선, 이름 대체 `"기본 설정"` / `"Preferences"` → `ExpandCollapsePattern::Expand()`
3. **마이크 오디오 포함 토글**: `AutomationId = "MicrophoneMenuFlyoutItem"` 우선, 이름 대체 `"마이크 오디오 포함"` / `"Include microphone audio"` → `TogglePattern` (`CurrentToggleState` 읽기 / 다를 때만 `Toggle()`)

- **다를 때만 토글 + 재확인**: `set`은 먼저 현재 상태를 읽고 원하는 값과 같으면 `Toggle()`을 호출하지 않는다. 다를 때만 `Toggle()` 후 반영을 확인하며, WinUI `ToggleMenuFlyoutItem` 특성상 토글 직후 플라이아웃이 자동으로 닫히는 경우 한 번 다시 열어 실제 토글 상태를 재확인한다.
- **자막 프라이버시 보호**: `CaptionsScrollViewer` 하위 전체 및 `CaptionsTextBlock`/`ReadyToCaptionTextBlock`은 탐색 대상에서 제외하며, `rtt-captions` CAP-1 구현에서는 해당 노드의 `Name`을 아예 읽지 않는다.
- **`MicrophoneErrorTip` 처리**: `IsOffscreen == false` 여부를 보조 진단 신호로만 출력/디버그 로그(`lc-mic`: `mic_error_tip=visible|hidden`, `rtt-captions`: `log::debug!`)하고, 성공/실패 판정의 필수 조건으로는 사용하지 않는다(미검증).

### 1.2 숨긴 창(`--hide` / `hid_window`) 비활성 복원 및 원복
최소화된(`SW_MINIMIZE` + `WS_EX_TOOLWINDOW`) LiveCaptions 창에서는 XAML 플라이아웃이 열리지 않는 현상에 대응해, 숨긴 상태일 때 포커스를 빼앗지 않고(`SetForegroundWindow`, `SW_RESTORE` 금지) 잠시 복원 → 메뉴 조작 → 메뉴 닫기(`Collapse` + `VK_ESCAPE`) → 숨김 원복 순서로 동작한다. 오류가 발생해도 메뉴 닫기와 창 상태 복원이 항상 실행된다.

- `probes/lc-mic` 플래그: `--hide-strategy restore|offscreen` (기본값 `restore`)
  - **`restore`**: `SW_SHOWNOACTIVATE`로 포커스 이동 없이 제자리 복원(`WS_EX_TOOLWINDOW` 유지) → 메뉴 조작 → 메뉴 닫기 → `SW_SHOWMINNOACTIVE` + 원래 `GWL_EXSTYLE` 복원.
  - **`offscreen`**: `GetWindowPlacement`로 원래 normal rect를 저장한 뒤 가상 화면 바깥(`SM_XVIRTUALSCREEN - w - 500`, `SM_YVIRTUALSCREEN - h - 500`, Win32 `-32000` 센티널 회피)으로 `SetWindowPlacement(SW_SHOWNOACTIVATE)` 1회 원자적 배치 → 메뉴 조작 → 메뉴 닫기 → `SetWindowPlacement(SW_SHOWMINNOACTIVE)`로 원래 normal rect와 최소화 상태 및 `GWL_EXSTYLE` 복원.
- `crates/rtt-captions` CAP-1 (`src/mic_menu.rs`, `src/controller.rs`):
  - `LiveCaptionsController::include_microphone(&self) -> Result<bool, ControllerError>`
  - `LiveCaptionsController::set_include_microphone(&mut self, on: bool) -> Result<(), ControllerError>`
  - `self.hid_window || IsIconic(self.hwnd)`이면 비활성 복원 후 `SW_SHOWMINNOACTIVE` + `WS_EX_TOOLWINDOW`(`fix_and_hide` 상태)로 원복.
  - 오케스트레이터의 P-1 실측 결과(아래 4절)에 따라 CAP-1 기본 전략을 `RevealStrategy::Offscreen`으로 전환했다(`RevealStrategy::Restore` 경로는 삭제하지 않고 유지).
  - COM 초기화는 `S_OK`/`S_FALSE`뿐 아니라 `RPC_E_CHANGED_MODE`도 안전 처리하여 STA/MTA 어느 스레드에서도 동작한다.

### 1.3 `probes/lc-mic` 새 명령
- `lc-mic get [--hide] [--hide-strategy restore|offscreen] [--wait-ms <ms>]`
  - 출력: `mic=<on|off> elapsed_ms=<N> hide=<true|false> strategy=<restore|offscreen> mic_error_tip=<visible|hidden>`
- `lc-mic set on|off [--hide] [--hide-strategy restore|offscreen] [--wait-ms <ms>]`
  - 출력: `before=<on|off> after=<on|off> toggled=<true|false> elapsed_ms=<N> hide=<true|false> strategy=<restore|offscreen> mic_error_tip=<visible|hidden>`
- 빌드된 바이너리: `probes\lc-mic\target\release\lc-mic.exe`

---

## 2. 규칙 ↔ 테스트 표 (가짜 트리 단위 시험)

| 항목 | 내용 | 파일 | 테스트 이름 | 결과 |
|---|---|---|---|---|
| CLI 파싱 | `get`, `set on\|off`, `--hide`, `--hide-strategy restore\|offscreen`, `--wait-ms` | `probes/lc-mic/src/cli.rs` | `parse_get_and_set_with_hide_strategies` | 통과 |
| 경로·로케일·토글 | AutomationId 우선, 한국어/영어 이름 대체, 다를 때만 Toggle, 자동 닫힘 후 재확인, 자막 하위 무시 | `probes/lc-mic/src/mic.rs` | `get_and_set_work_via_automation_id_korean_and_english_fallbacks` | 통과 |
| 숨김 전략·오류 복구 | `restore`·`offscreen` 두 전략 모두 정상/오류(`PreferencesButton` 누락, `Toggle` 실패) 시 메뉴 닫기 → 재숨김 순서 검증 | `probes/lc-mic/src/mic.rs` | `set_closes_menus_and_rehides_for_both_hide_strategies_even_on_error` | 통과 |
| CAP-1 경로·로케일·토글 | `rtt-captions` 내부 드라이버: AutomationId, 한국어/영어 대체, 다를 때만 Toggle | `crates/rtt-captions/src/mic_menu.rs` | `cap1_reads_and_toggles_via_automation_id_korean_and_english_fallbacks` | 통과 |
| CAP-1 숨김·오류 복구 | `rtt-captions` 내부 드라이버: `Restore`·`Offscreen` 정상/오류 시 메뉴 닫기 → 재숨김 순서 검증 | `crates/rtt-captions/src/mic_menu.rs` | `cap1_hidden_window_reveals_closes_menus_and_rehides_even_on_error` | 통과 |
| CAP-1 기본 전략 | CAP-1 기본 `RevealStrategy`가 `Offscreen`임을 검증(`Restore` 경로 유지) | `crates/rtt-captions/src/mic_menu.rs` | `cap1_default_reveal_strategy_is_offscreen` | 통과 |
| 재숨김 최소화 위치 고정 | 두 전략(`Restore`/`Offscreen`) 모두 `WPF_SETMINPOSITION` + `ptMinPosition=(-32000,-32000)` + `SW_SHOWMINNOACTIVE` + `rcNormalPosition` 보존 | `crates/rtt-captions/src/mic_menu.rs`, `probes/lc-mic/src/uia.rs` | `cap1_rehide_pins_minimized_position_offscreen`, `rehide_pins_minimized_position_offscreen` | 통과 |
| 재숨김 2단계 순서 | `current` 있으면 1단계(현재 위치 제자리 최소화) → 2단계(`saved` normal rect 복원), 없으면 1단계(`saved`) | `crates/rtt-captions/src/mic_menu.rs`, `probes/lc-mic/src/uia.rs` | `cap1_rehide_minimizes_in_place_before_restoring_normal_rect`, `rehide_minimizes_in_place_before_restoring_normal_rect` | 통과 |
| 기존 자막/레지스트리 | `CaptionsScrollViewer` 가리기, `dump --invoke`, `reg get/set/restore` | `probes/lc-mic/src/{tree,reg}.rs` | 기존 12개 테스트 | 통과 |

---

## 3. 오케스트레이터 P-1 통과 시험 명령

사전 조건: LiveCaptions가 떠 있고 사용자가 `rtt-tui`를 쓰지 않는 상태에서 실행합니다.
모든 명령은 `elapsed_ms`가 3000ms 이내인지, 종료 후 LiveCaptions 창 위치·exstyle·최소화 상태가 원래대로인지, 터미널 포커스를 빼앗지 않는지 확인합니다.

```powershell
$exe = "C:\Users\user\source\RTT\.worktrees\w9\probes\lc-mic\target\release\lc-mic.exe"

# 0. 처음 상태 기록 (테스트 종료 후 이 값으로 되돌림)
& $exe get

# 1. 보이는 상태: set -> get 5회 연속 일치 (on/off 교대)
foreach ($target in @("on", "off", "on", "off", "on")) {
    Write-Host "--- visible target=$target ---"
    & $exe set $target
    & $exe get
}

# 2. 숨긴 상태 (전략 A: restore): set -> get 5회 연속 일치
foreach ($target in @("off", "on", "off", "on", "off")) {
    Write-Host "--- hide restore target=$target ---"
    & $exe set $target --hide --hide-strategy restore
    & $exe get --hide --hide-strategy restore
}

# 3. 숨긴 상태 (전략 B: offscreen): set -> get 5회 연속 일치
foreach ($target in @("on", "off", "on", "off", "on")) {
    Write-Host "--- hide offscreen target=$target ---"
    & $exe set $target --hide --hide-strategy offscreen
    & $exe get --hide --hide-strategy offscreen
}

# 4. 원상 복구 (0번에서 확인한 원래 값이 off였다면 off로 복구)
& $exe set off
& $exe get
```

---

## 4. P-1 실측 (오케스트레이터 실행, `lc-mic.exe` `556ae8e` 빌드)

- **종료 코드 및 일치율**: 33회 전부 종료 코드 0. `set` → `get` 일치: 보이는 상태 5/5, `--hide --hide-strategy restore` 5/5, `--hide --hide-strategy offscreen` 5/5.
- **최대 소요 시간 (벽시계, 기준 ≤ 3000ms)**:
  - 보이는 상태 `set`: 822ms
  - `--hide restore` `set`: 975ms
  - `--hide offscreen` `set`: 1450ms (`elapsed_ms=1055`)
- **창 상태 복원**: 모든 명령 전후 LiveCaptions 창 rect·exstyle·최소화 상태 동일 (`96,18,3744,138`, `ex=0x80108`).
- **포커스**: LiveCaptions 실행 직후 첫 `get` 1회를 제외하면 명령 전후 전경 창 변경 없음.
- **`mic_error_tip`**: 전 회차 `hidden`.
- **창 상태 추적 (15ms 간격, `set --hide`)**:
  - `restore`: 메뉴 조작 구간(약 190~900ms) 동안 원래 화면 위치(`96,18,3744,138`)에 최소화 해제 상태로 약 0.7초 노출.
  - `offscreen`: 같은 구간 동안 화면 밖 좌표(`-4398,-990`)에 위치하여 화면 안 위치에 나타나지 않음 → CAP-1 기본 전략으로 `Offscreen` 채택.

### 4.1 CAP-1 실기기 확인 및 재숨김 최소화 위치 수정 (`1f7fafc` 이후)

- **오케스트레이터 실측 (`rtt-tui --mode transcribe --mic transcribe`, `lc-mic get` 검증)**:
  - 시작 시 `on`, F9 순환(끔/녹음/전사) 시 `off`/`off`/`on`, 종료 시 `off` 정상.
  - CAP-1 조작 5회 모두 창은 화면 밖(`-1650,-1050`)에서만 최소화가 풀렸고 화면 안에는 나타나지 않음.
  - **발견된 문제**: `rehide`가 `WS_EX_TOOLWINDOW` 유지 상태에서 `flags=0`으로 `SW_SHOWMINNOACTIVE`를 호출하자 Windows가 최소화 제목 막대를 `(-32000,-32000)` 대신 화면 왼쪽 아래 `(0,2049)-(237,2088)`(`WS_EX_TOPMOST`)에 남김.
  - **PowerShell P/Invoke 실측 (각 1회)**:
    - RTT 숨김 직후 `GetWindowPlacement`: `flags=0`, `showCmd=2`, `ptMinPosition=(-32000,-32000)`
    - `flags=0` 그대로 `SW_SHOWMINNOACTIVE` → `(0,2049)-(237,2088)`, 최소화
    - `flags |= WPF_SETMINPOSITION`, `ptMinPosition=(-32000,-32000)`, `SW_SHOWMINNOACTIVE` → `(-32000,-32000)`, `ex=0x80188`, 최소화
- **수정 내용 (1차)**:
  - `crates/rtt-captions/src/mic_menu.rs` (`build_rehide_placement`, `Win32MenuBackend::rehide`)와 `probes/lc-mic/src/uia.rs` (`build_rehide_placement`, `Win32ProbeBackend::rehide_after_menu`)에서 두 전략(`Restore`/`Offscreen`) 모두 `WS_EX_TOOLWINDOW`를 떼지 않은 채 `SetWindowPlacement`로 `flags |= WPF_SETMINPOSITION`, `ptMinPosition=(-32000,-32000)`, `showCmd=SW_SHOWMINNOACTIVE`, 원래 `rcNormalPosition`을 적용하도록 수정(placement 조회 실패 시 기존 `ShowWindow(SW_SHOWMINNOACTIVE)` 대체 유지).
- **2차 오케스트레이터 실측 (`c7b2991` 병합본)**:
  - 재숨김 최종 위치는 `(-32000,-32000)`으로 정상화되어 왼쪽 아래 제목 표시줄 조각은 해소되었고, CAP-1 상태(시작 on, F9 끔 off, 녹음 off, 전사 on, 종료 후 LiveCaptions 종료)도 정상.
  - **남은 문제**: `rehide` 4회 중 3회(시작 시 켜기, F9 전사로 켜기, 종료 시 끄기)에서 창 상태 추적기(15ms 간격)가 재숨김 직전 `1200,900,2100,1200 icon=False vis=True`를 `16~31ms` 동안 기록.
  - **원인 (`WM_WINDOWPOSCHANGED` 시험 창 재현)**:
    - 기존 1회 호출(`SetWindowPlacement(saved)`): `1200,900 900x300 iconic=False | -32000,-32000 237x39 iconic=True` (복원 상태인 창을 `rcNormalPosition`으로 먼저 옮긴 뒤 최소화).
    - 2단계 분할 호출: `-32000,-32000 237x39 iconic=True` (최종 `normal=1200,900,2100,1200`, `min=-32000,-32000`).
- **수정 내용 (2차)**:
  - `crates/rtt-captions/src/mic_menu.rs`와 `probes/lc-mic/src/uia.rs`에 순수 함수 `rehide_steps(current, saved, strategy)`를 도입: 현재 드러낸 상태의 `current = get_window_placement(hwnd)`가 있으면 1단계로 `build_rehide_placement(current, strategy)`를 적용해 화면 밖 제자리에서 먼저 최소화한 뒤, 2단계로 `build_rehide_placement(saved, strategy)`를 적용해 최소화된 상태에서 원래 `rcNormalPosition`만 복원(`current`를 못 읽으면 2단계만 수행, `saved.placement`가 `None`이면 기존 `ShowWindow(SW_SHOWMINNOACTIVE)` 유지).

---

## 5. 품질 게이트 및 안전 확인

- **`probes/lc-mic`**: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` (17/17), `cargo build --release` 모두 통과.
- **워크스페이스 `pwsh -NoProfile -File scripts\check.ps1`**: `ALL CHECKS PASSED`.
- **정적 감사**:
  - 비-테스트 코드 `unwrap`/`expect`/`panic!`/`todo!`/`unimplemented!`: **0건**.
  - `SetForegroundWindow` / `SW_RESTORE` 호출(`probes/lc-mic`, `crates/rtt-captions/src/mic_menu.rs`): **0건**.
  - 외부 crate 추가: **0건** (`Cargo.toml`·`Cargo.lock` 변경 없음).
- **실행 제한 준수**: W9 측 실제 `LiveCaptions.exe` 연결/조작 0회, 마이크/스피커 사용 0회, OpenAI API 호출 0회.

---

## 6. 미검증 항목

1. **2단계 `rehide` 수정 후 `rtt-tui` 실기기 확인**: **미검증** (main 병합 후 오케스트레이터 실기기 확인 예정).
2. **`MicrophoneErrorTip` 실기기 오류 표시 시 동작**: **미검증**.
