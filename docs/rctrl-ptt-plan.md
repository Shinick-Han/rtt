# `rtt dictate` 오른쪽 `Ctrl` (`rctrl`) 단독 PTT/토글 지원 계획서 (v3)

## 1. 목표 및 규모 (`anti-defensive-build`)

- **Goal**: `rtt dictate`의 기본 단축키를 `rctrl`(물리적 오른쪽 `Ctrl`)로 전환하고, 외부 매핑 도구 없이 `rtt dictate`(토글) 및 `rtt dictate --hold`(Push-to-Talk)에서 오른쪽 `Ctrl` 단독 트리거를 동작시킨다.
- **Core budget (경로 1 기준)**: `Core: switch default dictate hotkey to standalone "rctrl" and dispatch press/release/cancel (or toggle) via a dedicated-thread WH_KEYBOARD_LL hook that swallows physical Right Ctrl (scanCode 0x1D + LLKHF_EXTENDED), about 95 lines.`
  - 목표 순 제품 코드(경로 1): **130–185줄** (3배 중단선: **285줄**).
  - 신규 외부 크레이트: **0건**.
  - 신규 `Cargo.toml` Windows feature (경로 1 기준): **1건** — `crates/rtt-uicommon/Cargo.toml`에 `Win32_System_StationsAndDesktops` 추가(`OpenInputDesktop`, `CloseDesktop`, `DESKTOP_READOBJECTS`). Phase 0 결과로 경로 2(Raw Input)가 필요해지면 코드 작성 전 별도로 feature(`Win32_Graphics_Gdi` 등)와 규모를 재산정한다.
- **기존 경로 무변경 원칙**: 기존 `parse_hotkey()` 시그니처와 회의 TUI(`runner.rs`)의 `HotkeyHandle::start()` 및 `RegisterHotKey` 조합키 경로는 유지한다.

## 2. 조사 결과 (`search-first`)

1. **현재 PC 키보드 드라이버 확인 (`HKLM:\SYSTEM\CurrentControlSet\Services\i8042prt\Parameters`)**:
   - `LayerDriver KOR = kbd101a.dll`, `OverrideKeyboardType = 8`, `OverrideKeyboardSubtype = 3` (한국어 101키 종류 1).
   - Windows SDK `kbd.h` 및 드라이버 대조 결과:
     - US 104키 / 한국어 103·106키(`kbd103.dll`): 오른쪽 `Ctrl` = `scanCode 0x1D`, `LLKHF_EXTENDED = 1`, `VK_RCONTROL (0xA3)`.
     - 한국어 101키 종류 1(`kbd101a.dll`, **현재 PC**): 오른쪽 `Ctrl` = `scanCode 0x1D`, `LLKHF_EXTENDED = 1`, `VK_HANJA (0x19)`.
     - 한국어 101키 종류 2(`kbd101b.dll`): 오른쪽 `Ctrl` = `scanCode 0x1D`, `LLKHF_EXTENDED = 1`, `VK_HANGUL (0x15)`.
     - 왼쪽 `Ctrl`: 모든 레이아웃에서 `scanCode 0x1D`, `LLKHF_EXTENDED = 0`, `VK_LCONTROL (0xA2)`.
     - 한국어 106키 전용 한자키: `scanCode 0xF1`, `LLKHF_EXTENDED = 0`, `VK_HANJA (0x19)`.
2. **구현 메커니즘**:
   - `RegisterHotKey`: 단독 수정키 등록 불가.
   - **`SetWindowsHookExW(WH_KEYBOARD_LL)` (경로 1 채택)**: 전용 메시지 루프 스레드에서 물리 오른쪽 `Ctrl`의 Down/Up을 전역 감지하고 `LRESULT(1)`로 삼켜 대상 앱의 `Ctrl`/한자 팝업 오동작을 차단한다.

## 3. Phase 0: 1회 실측 프로브 (구현 전 게이트)

구현 시작 전, 읽기 전용 일회성 PowerShell 프로브(`scratch/probe_rctrl_ll.ps1`)를 실행해 **영문(`A`) 및 한글(`한`) 상태**에서 아래 시나리오를 실측한다.

### 실측 시나리오
1. **짧은 탭(~100ms)**, **길게 누르기(~1.5s)**, **연속 2회 누르기** — 각 이벤트의 고정밀 타임스탬프(`Stopwatch` ms)와 실제 누름 지속 시간을 대조해 `WM_KEYUP`이 물리 해제 시점에 도착하는지(조기 합성 Up이 아닌지) 확인한다.
2. **수신 필드 기록**: `msg` (`WM_KEYDOWN`/`WM_KEYUP`/`WM_SYSKEYDOWN`/`WM_SYSKEYUP`), `vkCode`, `scanCode`, `flags` (`LLKHF_EXTENDED`, `LLKHF_UP`, `LLKHF_INJECTED`).
3. **비동기 키 상태 측정 (콜백 외부)**: 훅 콜백 밖의 별도 타이머/스레드에서 누르기 전·유지 중·해제 후 `GetAsyncKeyState(VK_CONTROL / VK_RCONTROL / VK_HANJA)` 값을 기록한다(`LowLevelKeyboardProc` 내부는 비동기 상태 갱신 전이므로 외부 측정 필수).
4. **권한/데스크톱 경계 확인**: 일반 창에서 `rctrl`을 누른 채 (a) 같은 데스크톱의 Elevated 창으로 전환 후 떼기, (b) UAC 보안 데스크톱(또는 잠금 화면) 전환 후 떼기에서 Up 도착 여부와 `OpenInputDesktop(..., DESKTOP_READOBJECTS)` 결과를 확인한다.

### 분기 기준
- **경로 1 (기본)**: `WH_KEYBOARD_LL`에 Down과 물리 해제 시점의 Up이 모두 정상 도달하고, 같은 데스크톱의 Elevated 창에서 Up 유실 + `OpenInputDesktop` 성공 조합이 발생하지 않음 → 순수 `WH_KEYBOARD_LL`로 구현.
- **경로 1 보류 / 경로 2 (조건부)**:
  - `kbd101a`에서 `WM_KEYUP`이 누락되거나 물리 해제 전 조기 합성되거나, 같은 데스크톱의 Elevated 창에서 `WM_KEYUP`이 유실되면서 `OpenInputDesktop`이 성공하는 조합이 실측되면 **경로 1 채택을 보류**한다.
  - 경로 2(Raw Input)는 `WH_KEYBOARD_LL`이 Down을 삼킨 상태에서도 `WM_INPUT`에 `MakeCode = 0x1D`, `Flags = RI_KEY_E0 | RI_KEY_BREAK`가 물리 해제 시점에 도달함을 실측으로 확인한 뒤에만 채택한다.
  - **경로 2의 조기 합성 Up 처리 (R4)**: 조기 합성 LL Up이 확인된 경로 2에서는 **물리 Raw Input `RI_KEY_BREAK`만을 발화 종료(해제) 기준**으로 사용한다. LL Up은 `pressed == true`일 때 삼키기만 하고 발화를 종료하지 않으며, 물리 Raw Break 수신 시에만 `pressed = false` 및 `EVENT_UP`을 발행한다. 경로 2 채택 시 Cargo feature(`Win32_Graphics_Gdi` 등)와 규모를 재산정한 뒤 구현한다.

## 4. 상세 설계 (경로 1 기준)

### 4.1 트리거 파싱 (`crates/rtt-uicommon/src/hotkey.rs`)

- 기존 `parse_hotkey(spec: &str) -> Option<ParsedHotkey>`는 변경하지 않는다.
- 신규 `HotkeyTrigger` 및 `parse_hotkey_trigger`:
  ```rust
  #[derive(Debug, Clone, Copy, PartialEq, Eq)]
  pub enum HotkeyTrigger {
      Chord(ParsedHotkey),
      RightCtrl,
  }

  #[must_use]
  pub fn parse_hotkey_trigger(spec: &str) -> Option<HotkeyTrigger>
  ```
- 단독 토큰 `"rctrl"`(대소문자·앞뒤 공백 무시)만 `HotkeyTrigger::RightCtrl`로 파싱한다(별칭 `rightctrl`, `rcontrol`은 추가하지 않음).
- 그 외 문자열은 기존 `parse_hotkey(spec).map(HotkeyTrigger::Chord)`로 위임하므로 `"alt+rctrl"`, `"ctrl+rctrl"`, `"rctrl+a"` 등 조합 입력은 자동으로 `None` 거부된다.

### 4.2 물리 오른쪽 `Ctrl` 판별식 (`crates/rtt-uicommon/src/hotkey.rs`)

SDK 검증 및 `anti-defensive-build`에 따라 물리 스캔코드 기준으로 엄격히 제한한다:

```rust
fn is_rctrl_hook_event(scan_code: u32, flags: u32) -> bool {
    let injected = (flags & LLKHF_INJECTED.0) != 0;
    let extended = (flags & LLKHF_EXTENDED.0) != 0;
    !injected && scan_code == 0x1D && extended
}
```

- `LLKHF_UP`은 키 식별이 아니라 Down/Up 전이 판정에만 사용한다.
- 무조건적인 `vk_code == VK_RCONTROL` 예외는 넣지 않는다.
- Phase 0 실측에서 `kbd101a`가 `LLKHF_EXTENDED`를 비워 보내는 등 OS 예외가 관찰된 경우에만 해당 실측 조건을 최소 범위로 추가한다.

### 4.3 `HotkeyHandle` checked 진입점 및 오류 전달 계약 (B3)

- `crates/rtt-uicommon/src/hotkey.rs`:
  - 회의 TUI(`runner.rs`)의 `HotkeyHandle::start(...)`는 기존 `parse_hotkey` + `RegisterHotKey` 경로 그대로 유지.
  - `start_checked` / `start_hold_checked`의 공통 진입점 `start_checked_with_action(...)`이 `parse_hotkey_trigger(&hotkey_spec)`으로 직접 분기한다:
    - `None` → `Err(format!("Invalid hotkey specification: {hotkey_spec:?}"))`.
    - `Some(HotkeyTrigger::Chord(parsed))` → 기존 `RegisterHotKey` 스레드 기동 (`ready_tx: SyncSender<Result<u32, String>>`, 실패 시 `"Could not register global hotkey ..."` 반환).
    - `Some(HotkeyTrigger::RightCtrl)` → 신규 `WH_KEYBOARD_LL` 스레드 기동 (`SetWindowsHookExW` 실패 시 실제 Win32 오류를 포함한 `Err("Could not install keyboard hook for \"rctrl\": ...")` 반환).
  - 홀드 모드 콜백은 `pub enum HoldEvent { Press, Release, Cancel }`을 전달(또는 `on_cancel` 추가)해 키 해제 유실 시 전송 없이 현재 발화를 중단할 수 있게 한다.
  - `HotkeyHandle`은 `trigger_held: Arc<AtomicBool>`(`pub fn trigger_held(&self) -> Arc<AtomicBool>`)를 제공해 연속 PTT 전달 대기(§4.5)에 사용한다(`Chord` 경로에서는 항상 `false`이며 기존 `any_modifier_held()`가 담당).

### 4.4 `WH_KEYBOARD_LL` 콜백·스레드 계약 및 키 해제 유실 복구 (B1, B4, R1–R3)

- **메시지 루프와 콜백의 완전 분리 (B4 — `LowLevelHooksTimeout`·FFI 패닉 차단)**:
  - `LowLevelKeyboardProc`은 사용자 클로저(`Box<dyn Fn()>`)를 절대 직접 실행하지 않는다.
  - `thread_local!` (`RefCell<Option<LlHookState>>`)에는 `thread_id: u32`, `pressed: bool`, `trigger_held: Arc<AtomicBool>`만 보관한다.
  - 콜백 실행 순서:
    1. `n_code != HC_ACTION as i32`이면 `l_param`을 역참조하지 않고 즉시 `CallNextHookEx(None, n_code, w_param, l_param)` 결과를 반환한다.
    2. `l_param`에서 `(scan_code, flags)`를 읽고 `is_rctrl_hook_event(scan_code, flags)`가 `false`이면 즉시 `CallNextHookEx(...)` 반환.
    3. `HOOK_STATE.try_with(|cell| cell.try_borrow_mut()...)` 블록 안에서 상태 전이만 계산해 `HookDecision { Pass, Swallow, SwallowAndPost { tid, event } }`를 얻고, **블록 끝에서 가변 빌림을 즉시 해제**한다(TLS 접근 실패 또는 재진입 시 `Pass`).
       - `WM_KEYDOWN | WM_SYSKEYDOWN`: `!pressed`이면 `pressed = true`, `trigger_held.store(true, Release)` 후 `SwallowAndPost(EVENT_DOWN)`; 이미 `pressed == true`(OS 키 반복)이면 `Swallow`.
       - `WM_KEYUP | WM_SYSKEYUP`: `pressed == true`일 때만 `pressed = false`, `trigger_held.store(false, Release)` 후 `SwallowAndPost(EVENT_UP)`. **`pressed == false`인 단독 Up은 `Pass`로 통과**시켜 훅 설치 전/전환 전 눌린 기존 Ctrl 상태를 정상 해제한다(B1).
       - 그 외 메시지: `Pass`.
    4. 빌림 해제 후:
       - `Pass` → `CallNextHookEx(None, n_code, w_param, l_param)` 반환.
       - `Swallow` → `LRESULT(1)` 반환.
       - `SwallowAndPost { tid, event }` → `PostThreadMessageW(tid, WM_APP_HOOK_EVENT, WPARAM(event), LPARAM(0))` 시도:
         - 성공 시 `LRESULT(1)` 반환.
         - **`PostThreadMessageW` 실패 시 복구**:
           - `EVENT_DOWN` 실패: TLS `pressed = false`, `trigger_held.store(false, Release)`로 롤백하고 `CallNextHookEx(...)`로 통과시켜 상태 불일치를 막는다.
           - `EVENT_UP` 실패: TLS `pressed = false`, `trigger_held.store(false, Release)`를 유지한 채 `LRESULT(1)` 반환 — 메시지 루프에서 실행 중인 감시 타이머(`active_timer_id.is_some()`)가 다음 틱에 `!tls_pressed`를 감지해 정상 해제(`on_release`)를 보완한다.
- **메시지 루프 처리 & 양 모드 공통 해제 유실 복구 (R1, R2, R3)**:
  - 기존과 동일한 `PeekMessageW` → `SetWindowsHookExW` → `ready_tx.send(Ok(tid))` → `GetMessageW` → `KillTimer` → `UnhookWindowsHookEx` → `trigger_held.store(false)` & TLS 정리 → `join()` 순서로 `<500ms` 종료를 보장한다(`StopToken`만으로는 `GetMessageW`가 깨지 않으므로 `PostThreadMessageW(tid, WM_QUIT)` 유지).
  - **타이머 관리**:
    - `active_timer_id: Option<usize>`에 `SetTimer(None, 0, 200, None)` 반환 ID를 저장한다(200ms는 저우선순위 `WM_TIMER`의 감시 주기이며 최대 복구 시간 보장이 아님).
    - 해제/복구/종료 시 `if let Some(id) = active_timer_id.take() { KillTimer(None, id); }`로 정확히 정지하고, `WM_TIMER` 수신 시 `active_timer_id == Some(msg.wParam.0)`인 경우만 처리해 큐에 남은 구 타이머 메시지를 무시한다.
  - **토글·홀드 공통 추적 (R2)**:
    - `EVENT_DOWN`: `!thread_stop.is_stopped()`일 때만 처리. 토글·홀드 **모두** `active_timer_id` 감시 타이머를 시작하고, 토글이면 `on_trigger()`, 홀드면 `on_event(HoldEvent::Press)` 호출.
    - `EVENT_UP`: 감시 타이머 정지. `!thread_stop.is_stopped()`일 때만 홀드 모드에서 `on_event(HoldEvent::Release)` 호출.
    - `WM_TIMER` (`active_timer_id == Some(msg.wParam.0)`일 때):
      1. TLS `pressed == false`인 경우(`EVENT_UP` `PostThreadMessageW` 실패 보완): 타이머 정지 후 `!thread_stop.is_stopped()`이면 홀드 모드 `HoldEvent::Release` 호출.
      2. `!is_input_desktop_accessible()`인 경우:
         - **`is_input_desktop_accessible()` (R1, R3)**: `OpenInputDesktop(0, false, DESKTOP_READOBJECTS)`만 검사하며, **`Ok(hdesk)` 시 매번 즉시 `CloseDesktop(hdesk)`로 핸들을 해제**한다(핸들 누수 0). 정상 창 전환에서도 발생할 수 있는 `GetForegroundWindow() == NULL` 단독 조건은 **사용하지 않는다(CUT)**.
         - 데스크톱 접근 불가 감지 시: 타이머 정지 → `down_active = false`, `trigger_held.store(false, Release)` 초기화 → 홀드 모드면 `!thread_stop.is_stopped()`일 때 `HoldEvent::Cancel` 1회 전달. TLS `pressed = true`는 실제 물리 `WM_KEYUP`이 관측될 때까지 유지해 복귀 직후 지연된 OS 반복 Down이 Hold/Toggle을 재발동하지 않도록 차단(보안 데스크톱에서 Up이 유실된 경우 복귀 후 첫 탭으로 상태 복구).
    - `WM_QUIT` 종료 시 `pressed == true`였더라도 `Release`를 호출하지 않고 타이머 정지·훅 해제·`trigger_held = false`·TLS 정리 후 즉시 종료한다.

### 4.5 연속 PTT 계약, `Ctrl+C`, CLI·문서 (`crates/rtt-uicommon/src/inject.rs`, `crates/rtt-tui/src/{cli.rs,dictate.rs}`, `README.md`)

- **연속 PTT 해제 대기 계약 유지 (`docs/dictate-plan.md:90–92`)**:
  - `inject_text_with_trigger_guard` (또는 `InjectOptions` / `&AtomicBool` 전달)에서 `wait_for_modifiers_released` 조건을 `any_modifier_held() || trigger_held.load(Ordering::Acquire)`로 통일한다.
  - 따라서 `rctrl`이 삼켜져 `GetAsyncKeyState(VK_CONTROL)`가 `0`이더라도, 사용자가 두 번째 발화를 위해 `rctrl`을 누르고 있는 동안에는 첫 번째 발화 텍스트와 `--submit` Enter가 끼어들지 않고, 두 번째 `rctrl`을 떼는 순간 기존 FIFO 계약대로 1차 → 2차 순서로 안전하게 전달된다.
- **기본값 전환**: `DEFAULT_DICTATE_HOTKEY`를 `"rctrl"`로 변경. `rtt dictate`(토글)와 `rtt dictate --hold`(PTT) 모두 기본 단축키 `rctrl`을 사용하며 `--hotkey <chord>`로 기존 조합 단축키도 그대로 지정 가능하다.
- **`dictate.rs` `DictateSignal::Cancel` 처리**: 활성 발화가 있을 때 `Cancel` 신호를 받으면 `utterance.abort()`로 즉시 취소하고 `[cancelled]`만 stderr에 알리며 텍스트를 전송·주입하지 않는다.
- **`Ctrl+C` 및 도움말 (`cli.rs`, `README.md`)**:
  - 왼쪽 `Ctrl+C` 종료는 그대로 동작하며, `rctrl` 활성 중 오른쪽 `Ctrl`은 받아쓰기 전용으로 가로채므로 오른쪽 `Ctrl+C` 및 오른쪽 `Ctrl` 기반 단축키는 사용할 수 없음을 `dictate_help_text()`(모든 줄 `<= 80`컬럼)와 `README.md`에 1줄로 명시한다.
  - 데스크톱/UIPI 한계는 Phase 0 실측 결과에 맞춰 `README.md`에 1줄로 정확히 기재한다.

## 5. 수정 파일 목록 (경로 1 기준)

1. `crates/rtt-uicommon/Cargo.toml` — `Win32_System_StationsAndDesktops` feature 1건 추가.
2. `crates/rtt-uicommon/src/hotkey.rs` — `HotkeyTrigger`, `parse_hotkey_trigger`, `is_rctrl_hook_event`, `HoldEvent`, `trigger_held`, `WH_KEYBOARD_LL` 루프·타이머 복구(`OpenInputDesktop`+`CloseDesktop`) 및 단위 테스트.
3. `crates/rtt-uicommon/src/inject.rs` — `trigger_held` 확인 연동(약 10줄) 및 2차 발화 유지 중 1차 결과 대기 회귀 테스트.
4. `crates/rtt-tui/src/cli.rs` — `DEFAULT_DICTATE_HOTKEY = "rctrl"`, `parse_dictate_hotkey` 업데이트, `dictate_help_text()` 갱신(80컬럼 이내) 및 기본값 직접 검증 테스트.
5. `crates/rtt-tui/src/dictate.rs` — `HoldEvent` (`Press`/`Release`/`Cancel`) 및 `trigger_held` 연결, `DictateSignal::Cancel` → `utterance.abort()` 처리.
6. `README.md` — 기본 단축키 `rctrl` 및 제약 1줄 반영.

## 6. Added Guards & Left Out (`anti-defensive-build` §5)

### Added Guards

| Guard | 일반 사용 중 발동 조건 | 사용자 결과 |
|---|---|---|
| `LLKHF_INJECTED` 제외 | `SendInput` 또는 매크로 입력 시 | 자기 출력이 PTT를 오발동시키지 않음 |
| `pressed` 에지 상태 | `rctrl` 길게 누를 때 OS 키 반복 발생 | 발화가 중복 시작되지 않고 1회만 시작/종료 |
| 단독 Up 통과 (`pressed == false`) | 훅 설치 전/전환 전 눌린 Ctrl 해제 시 | 대상 앱에 Ctrl 눌림 상태가 남지 않음 |
| `HC_ACTION`·TLS·재진입 통과 | 비처리 이벤트·재진입 시 | 다른 앱 키 입력 차단 및 FFI 패닉 방지 |
| 입력 데스크톱 단절 복구 (`OpenInputDesktop`+`CloseDesktop`) | `rctrl` 누른 채 UAC/잠금 화면 전환 시 | PTT는 `abort()`로 오입력 차단, 물리 Up 관측 전까지 반복 Down 재발동 차단 |
| `trigger_held` 전달 대기 | 연속 PTT 2차 녹음 중 1차 결과 도착 시 | 2차 녹음 중 1차 텍스트/`--submit` Enter 끼어들기 방지 |
| 종료 후 신호 억제 (`!stop`) | `rctrl` 누른 채 `Ctrl+C` 종료 시 | 종료 중 추가 녹음/전송 방지 |
| 조합 거부 (`alt+rctrl` 등) | 잘못된 `--hotkey` 지정 시 | 시작 전 명확한 CLI 오류 안내 |

### Left Out (의도적 제외)

- **단독 `GetForegroundWindow() == NULL` 취소 (CUT)**: 정상 창 전환 시 발화 오취소 방지.
- **`rightctrl` / `rcontrol` 별칭 (CUT)**: 요청된 `"rctrl"` 단일 철자로 유지.
- **무조건적인 `vk_code == VK_RCONTROL` 예외 (CUT)**: 물리 `scanCode 0x1D + LLKHF_EXTENDED`로 한정.
- **Raw Input 상시 병행 (CUT)**: Phase 0에서 LL 해제 실패/조기 합성이 실측된 경우에만 도입.
- **임의 녹음 시간 제한·주기적 훅 재설치·추가 수정키 일반화·`config.json` 영구 설정**: 요청 범위 밖이므로 제외.

## 7. 테스트 및 검증 계획

1. **Phase 0 실측(사용자 PC)**: 짧은 탭 / 1.5s 홀드 / 연속 2회 / 영·한 IME / 콜백 밖 `GetAsyncKeyState` / 같은 데스크톱 Elevated 창 및 UAC 전환 실측 후 경로 1 확정 또는 보류.
2. **단위 테스트 (`cargo test --workspace`)**:
   - `parse_hotkey_trigger`: `"rctrl"`/`" RCTRL "` → `RightCtrl`; `"rightctrl"`, `"alt+rctrl"`, `"ctrl+rctrl"`, `"rctrl+a"` 거부; 기존 조합키 회귀 없음.
   - `is_rctrl_hook_event`: US/103(`VK_RCONTROL` + `E0 1D`), `kbd101a`(`VK_HANJA` + `E0 1D`), `kbd101b`(`VK_HANGUL` + `E0 1D`) 매칭; 왼쪽 `Ctrl`(`1D` 비확장), 106키 한자(`0xF1` 비확장), `LLKHF_INJECTED`, 비-`1D` 스캔코드의 `VK_RCONTROL` 거부.
   - 훅 상태 머신: 반복 Down 무시, `pressed == false` 단독 Up 통과(`Pass`), `pressed == true` Up 1회 삼킴+전달, `SetTimer` 실패 시 시작 차단·TLS 초기화, `PostThreadMessageW` Down 실패 롤백 및 Up 실패 타이머 보완, 데스크톱 단절 시 홀드 `Cancel`·물리 Up 전 지연 반복 Down 차단(Hold·Toggle 공통, 구 타이머 ID 무시 포함), `stop` 이후 Down/Up 미호출.
   - 연속 PTT: `trigger_held == true` 유지 중 1차 결과(및 `--submit` Enter) 대기 후 `trigger_held` 해제 즉시 전달되는 `inject.rs` 단위 테스트.
   - 실제 `HotkeyHandle::start_hold_checked("rctrl", ...)` `WH_KEYBOARD_LL` 설치 성공 및 `<500ms` 종료 검증.
   - `cli.rs`: 무인자 `parse_cli_args(["dictate"])` 및 `["dictate", "--hold"]`의 `.hotkey == "rctrl"` 직접 단언, `dictate_help_text()` 80컬럼 검증, `alt+rctrl` 거부 검증.
3. **전체 게이트**: `scripts/check.ps1` (`ALL CHECKS PASSED`), 실기기 `rtt dictate --hold` 체감 확인, 구현 완료 후 Codex 독립 코드 검수 통과 → `v0.15.1` 패치 릴리스.

## 8. Phase 0 실측 기록 (Windows 11 26H2 + `kbd101a.dll`)

`scratch/probe_rctrl_ll.ps1` 실측 결과(2026-12-23, `LayerDriver KOR = kbd101a.dll`):

- **수신 이벤트**: 모든 오른쪽 `Ctrl` 입력이 `vk=0x19 (VK_HANJA)`, `scan=0x1D`, `ext=True (LLKHF_EXTENDED)`, `inj=False`로 수신됨 → `!injected && scan_code == 0x1D && extended` 판별식 100% 일치.
- **물리 해제 타이밍**:
  - 짧은 탭: `dur=139ms`, `repeats=0` (`WM_KEYUP` 정상 도달)
  - 연속 2회: `dur=80ms` + `dur=90ms`, `repeats=0` (모두 정상 도달)
  - 한글 IME 홀드: `dur=109ms` 및 `dur=2020ms`, `repeats=46` (키 반복 46회 중복 억제, 물리 해제 시점에 정확히 `WM_KEYUP` 1회 도달 — 조기 합성 Up 없음)
- **외부 `GetAsyncKeyState`**: `LRESULT(1)` 삼킴 중 2,020ms 전체 구간에서 `CTRL=False RCTRL=False HANJA=False` 유지 → `trigger_held: Arc<AtomicBool>` 전달 대기가 연속 PTT에 필수임을 실증.
- **데스크톱 감시 및 UIPI 범위**:
  - `OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS)` + 즉시 `CloseDesktop` 실측 정상(`deskOk=True`). 데스크톱 단절 시 `HoldEvent::Cancel`을 1회 발행하고 감시 타이머 정지 및 `trigger_held` 초기화 후, 실제 물리 `WM_KEYUP`이 수신될 때까지 TLS `pressed = true`를 유지해 느린 반복 Down(200ms 초과 포함)으로 인한 Hold/Toggle 재발동을 원천 차단(물리 Up 유실 복구 시 한 번 탭하면 정상 상태 복귀).
  - 동일 데스크톱의 Elevated 창 전환과 UAC/잠금 화면 수동 클릭은 릴리스 전 수동 실측 잔여 항목으로 구분해 기록하며, `README.md`에서도 확인된 범위를 넘겨 단정하지 않음.
- **경로 결정**: **경로 1 (순수 `WH_KEYBOARD_LL`) 확정**. Raw Input(`WM_INPUT`)은 Down 삼킴 중 발생하지 않았고 LL Up이 정확하므로 도입하지 않음.

