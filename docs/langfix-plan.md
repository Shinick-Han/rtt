# RTT 언어 전환·화자 번역·창 숨김 개선 계획서 (langfix-plan)

대상: 터미널 앱 `rtt` (`crates/rtt-session-core`, `crates/rtt-captions`, `crates/rtt-pipeline`, `crates/rtt-runtime`, `crates/rtt-session`, `crates/rtt-tui`).
작업자: W1(계약·자막·창 숨김·세션·런타임·엔진), W2(TUI 화면). 오케스트레이터는 검증, 병합, 실기기 확인(사용자 허락 후 1회), 릴리스를 맡는다.
충돌 우선순위: 이 문서(3~4장) > `docs/lang-plan.md` > `docs/mic-plan.md` > `docs/setpop-plan.md` > `docs/tasks/COMMON.md`.

---

## 1. 배경과 목표

### 1.1 RCA에서 확인된 원인
다른 PC에서 `Caption language = Korean`, `Translate to = Korean`으로 보이는데도 마이크로 말한 한국어가 영어로만 출력된 현상(`id: 237` JSONL: 영어 `source`, `translation=""`, `model=""`, `speaker="me"`, `"lang"` 누락)과 창·설정 팝업 깜빡임의 원인은 다섯 가지다.

1. **Copilot+ `.Translation.1_` 음성팩 미인식**: Windows 11 25H2 `LiveCaptionsBackendDll.dll`의 번역 모델 패키지는 `MicrosoftWindows.Speech.<tag>.Translation.1_...` 형식이며, `locale_reg.rs`는 `.1_` 앞 문자열만 파싱해 이를 누락한다(`zh-Hans-CN`/`zh-Hant-HK`/`zh-Hant-TW`도 미인식).
2. **`LocaleSwitchSync` 고착·재시도 불가·외부 실행 인스턴스 미재시작**:
   - `source.rs:486-488`이 타임아웃(10초) 뒤 늦은 재연결에서 레지스트리가 `ko-KR`이어도 `Failed`(`heard = None`)를 그대로 둔다.
   - `source.rs:514`의 `handled_desired == Some(to)` 때문에 `Failed`/`NeedsRestart` 뒤 같은 언어를 다시 골라도 무시된다.
   - 이미 떠 있던 `LiveCaptions.exe`(`launched_by_us == false`)는 언어 변경 시 재시작하지 않아, 레지스트리만 `ko-KR`이고 실행 중인 프로세스는 `en-US`(Copilot+ 영어 번역)로 남는다.
3. **`F10`·`F1 Settings`·상태 줄의 오표시와 무응답 `Enter`**: `Unknown`·`NeedsRestart`·`Failed` 상태에서도 `F10`과 `F1 Settings`가 그냥 `Korean`을 보이고 `original_caption = Some(KoKr)`로 잡아 `Enter`가 아무 명령도 보내지 않는다.
4. **`speaker.translate_me` 비노출**: `heard == None`일 때 상대 말(`them`)은 LLM이 한국어로 번역하지만 내 말(`me`)은 기본값 `translate_me = false`로 생략되며, UI에서 켤 수 없다.
5. **창 노출·최소화 애니메이션 및 설정 팝업 깜빡임**:
   - `source.rs:177-189`가 `wait_for_first_read`(2.6~5.5초) 뒤에야 `fix_and_hide()`를 호출하고, `controller.rs:171-172`가 `WS_EX_TOOLWINDOW` 전에 `SW_MINIMIZE`를 호출해 창이 떴다가 내려가는 모습이 보인다.
   - 언어 전환마다 마이크 옵션 재적용을 위해 `mic_menu.rs`가 메뉴를 여는데, 시작 시 3회·전환 시 2회 중복 열고 WinUI 팝업(`Xaml_WindowedPopupClass`)이 모니터 안쪽으로 끌려와 보인다.

### 1.2 넣는 것
1. **Copilot+ 패키지·로케일 태그 파싱** (`LF-C1`): `.Translation.1_` 패키지 및 `zh-Hans-CN`·`zh-Hant-HK`·`zh-Hant-TW` 인식.
2. **언어 전환 재시작·복구·재시도** (`LF-C2`, `LF-C3`):
   - 사용자가 RTT 안에서 명시적으로 Caption language를 바꿀 때는 `launched_by_us == false`인 `LiveCaptions.exe`도 `WM_CLOSE`로 닫고 재시작한다(닫히지 않을 때만 `NeedsRestart`). 평상시 시작·종료 때는 기존 인스턴스를 닫지 않는다.
   - `CaptionLocaleSwitch::take_desired()`로 요청을 소비해 `handled_desired` 상태 없이 같은 언어 재시도를 바로 처리한다.
   - `Failed` 뒤 늦은 재연결에서 레지스트리가 `failed_to`와 일치하면 `Set`으로 복구한다.
   - `LOCALE_SWITCH_TIMEOUT`을 `10s → 20s`로 늘린다.
3. **창·마이크 설정 팝업 숨김** (`LF-H1`, `LF-H2`):
   - `LiveCaptionsDesktopWindow`를 `10ms` 폴링으로 잡는 즉시(`wait_for_first_read` 이전) 투명·비활성 숨김(`DWMWA_TRANSITIONS_FORCEDISABLED` + `WS_EX_TOOLWINDOW | WS_EX_LAYERED(alpha=0)`), 준비 후 `(800, 600)` 이동 없이 `(-32000, -32000)` 제자리 최소화(`SW_SHOWMINNOACTIVE`).
   - `mic_menu.rs`의 읽기+토글을 1회 패스로 합치고, `Toggle()` 뒤 플라이아웃 자동 닫힘 시 재열기 검증을 없앤다(3회/2회 → 1회). `POLL_SLICE`를 `10ms`로 줄이고 `find_same_pid_popups()`가 찾은 팝업 창에 즉시 투명화를 건다.
4. **`speaker.translate_me` 실시간 토글과 `F1 Settings` 노출** (`LF-M1`, `LF-U3`):
   - `SessionCommand::SetTranslateMe(bool)`, `SessionUpdate::TranslateMe(bool)`, `EngineGate` 실시간 `AtomicBool`, `tui.json` `speaker.translate_me` 저장(기본 `Off`).
   - `F1 Settings` → `Language` 아래 `Translate my speech   Off / On` 행 추가.
5. **정직한 언어 상태 표시와 `Enter` 재적용 수정** (`LF-U1`, `LF-U2`):
   - `F10`·`F1 Settings`·상태 줄에서 `NeedsRestart`·`Failed`·`Unknown`·`Applying`을 `Set`과 구분 표시.
   - `Unknown`·`NeedsRestart`·`Failed`에서 `Enter`/확인 시 `SetCaptionLocale`이 전송되도록 수정.

### 1.3 Left out, and the result
| 넣지 않은 것 | 이유 (`anti-defensive-build`) | 사용자가 겪는 결과 |
|---|---|---|
| `CaptionLocaleSwitch` `u64` 요청 순번 프로토콜 | 로컬 재실행 가능한 요청에 순번·영수증 불필요(`take_desired()` 4줄로 같은 언어 재시도 해결) | 없음(같은 언어 재시도 동일 동작) |
| `SetWinEventHook` + Win32 메시지 펌프 팝업 훅 | 실기기 관측 전 `extern "system"` 전역 콜백·메시지 펌프를 미리 만드는 것은 과잉; `POLL_SLICE = 10ms` + `find_same_pid_popups()` 투명화로 먼저 줄임 | 1회 실기기 확인에서 1프레임 팝업 깜빡임이 남으면 그때 별도 보강 |
| 출력 문자(한글/라틴) 휴리스틱 감지기 | `ko-KR`이 실제 `Set`일 때 영어 번역된다는 근거 없음(`LiveCaptionsBackendDll.dll` 확인, `id: 237`의 `"lang"` 누락) | 정상 `ko-KR` 사용 중 영단어 오탐 경고 없음 |
| Copilot+ 전용 Live Translation UIA 메뉴 클릭 | 이 PC(NPU 없음)에서 실행·검증 불가, 번역은 `en-US`/`zh-CN` 모델에 묶여 있음 | 미검증 UIA 오작동 없음 |
| 시작 시 `LiveCaptions.exe` 강제 종료 | 일반 시작·종료 때는 사용자가 켠 Live Captions를 유지하는 규칙 존중 | 언어를 바꾸지 않는 일반 실행에서는 기존 Live Captions가 꺼지지 않음 |
| `LiveCaptions.exe` 프로세스 주입/DLL 후킹 | 과잉 설계·보안 위험 | Windows에 창 없는 실행 옵션이 없어, 생성 직후 ~10ms 투명화 전 0~1프레임 깜빡임 가능성은 남음 |

---

## 2. 구조와 소유

### 2.1 작업자별 소유 경로와 순서
W1이 계약과 백엔드·자막을 완료해 `main`에 병합한 뒤, W2가 최신 `main` 위에서 TUI를 구현한다.

| 작업자 | 브랜치 / worktree | 소유 경로 | 비고 |
|---|---|---|---|
| **W1** | `rtt/w1-langfix` / `.worktrees\w1` | `crates/rtt-session-core`, `crates/rtt-captions`, `crates/rtt-pipeline`, `crates/rtt-runtime`, `crates/rtt-session`, `reports/W1-langfix.md` | 워크스페이스 컴파일용 2줄만 `crates/rtt-tui/src/state/mod.rs`·`crates/rtt-tui/src/fake_backend.rs`에 임시 추가 |
| **W2** | `rtt/w2-langfix` / `.worktrees\w2` | `crates/rtt-tui`, `reports/W2-langfix.md` | W1이 `main`에 병합된 뒤 시작; 임시 2줄을 정식 구현으로 교체 |

### 2.2 의존성 변화
- 새 외부 crate: **0개** (`Cargo.lock` 무변경).
- `crates/rtt-captions/Cargo.toml`: 기존 `windows` 의존성 `features`에 `"Win32_Graphics_Dwm"` 1개만 추가.

---

## 3. 계약

### 3.1 `rtt-session-core` (`SESSION_CONTRACT_VERSION` 6 → 7)
1. `CaptionLocaleSwitch`:
   - `pub fn take_desired(&self) -> Option<CaptionLocale>` 추가(`desired`를 꺼내고 `None`으로 비운다). 기존 `new`, `request`, `desired`, `set_state`, `state`는 그대로 둔다.
2. `SessionCommand::SetTranslateMe(bool)` 추가.
3. `SessionUpdate::TranslateMe(bool)` 추가(`SessionBackend::snapshot()`에 포함). `LanguageStatus` 필드는 바꾸지 않는다.
4. `EngineGate`에 기본 구현 포함 메서드 2개 추가(기존 테스트 mock 구현 수정 불필요):
   ```rust
   fn set_translate_me(&self, _on: bool) {}
   fn translate_me(&self) -> bool { false }
   ```

### 3.2 `rtt-pipeline` · `rtt-runtime` · `rtt-session`
1. `rtt-pipeline`:
   - `SpeakerAttribution` 필드는 바꾸지 않는다.
   - `PipelineDeps`에 `pub translate_me: Option<Arc<AtomicBool>>`와 `pub fn with_translate_me(mut self, flag: Arc<AtomicBool>) -> Self` 추가(기본 `None`).
   - `PipelineEngine::should_skip_translation_for_speaker()`: `self.translate_me`가 `Some(flag)`이면 `flag.load(Ordering::Acquire)`를 쓰고, `None`이면 `attr.params.translate_me`를 쓴다.
2. `rtt-runtime`:
   - `SharedEngineGate`에 `translate_me_flag: Arc<AtomicBool>` 추가(`new()` 기본 `false`, `with_speaker(_, params)` 시 `params.translate_me`로 초기화).
   - `EngineGate::{set_translate_me, translate_me}` 구현 + `pub(crate) fn translate_me_flag(&self) -> Arc<AtomicBool>`.
   - `AssembledRuntime::start_gated_inner()`에서 `deps.with_translate_me(gate.translate_me_flag())` 연결.
   - `prepare_session_with_overrides()`에서 `ctrl_cfg.translate_me = speaker_params.translate_me`.
3. `rtt-session`:
   - `SessionControllerConfig`에 `pub translate_me: bool` 추가(`new()` 기본 `false`, `from_tui_config()`는 `tui.speaker.translate_me`).
   - `config.rs`: `pub fn update_tui_speaker_translate_me(data_dir: &Path, enabled: bool) -> Result<bool, SessionError>` 추가(`tui.json` 기존 최상위 키와 `speaker` 형제 키 유지; `update_tui_config_key`/`update_tui_layout_config`와 JSON 객체 읽기·쓰기 헬퍼 공유 가능).
   - `SessionController`: `new()`에서 `gate.set_translate_me(cfg.translate_me)`, `snapshot()`에 `SessionUpdate::TranslateMe`, `handle(SessionCommand::SetTranslateMe(on))`에서 게이트 갱신·`tui.json` 저장·`vec![SessionUpdate::TranslateMe(on)]` 반환.

### 3.3 `rtt-captions`
- 호환 유지 대상은 두 곳뿐: `probes/lc-lang`과 `examples/rtt-capture.rs`가 부르는 `wait_for_first_read`, `include_microphone`, `set_include_microphone` 시그니처. 그 밖의 내부 trait/함수는 호환 래퍼를 두지 않는다.
- `LOCALE_SWITCH_TIMEOUT`: `Duration::from_secs(20)`.
- `LiveCaptionsController`:
  - `pub fn close_for_restart(&mut self) -> bool`: `launched_by_us == true`면 `shutdown()` 후 `!self.is_alive()`; `false`면 `WM_CLOSE` 후 최대 3초 대기해 창이 닫히면 `true`, 살아 있으면 `false`.
  - `pub fn set_include_microphone_returning_prev(&mut self, on: bool) -> Result<bool, ControllerError>`: 1회 메뉴 열기로 기존 값을 읽고 다를 때만 토글해 기존 값을 반환.

### 3.4 `rtt-tui`
- `SettingsRow::TranslateMe`를 `TargetLang` 바로 뒤에 추가(`ALL` 10 → 11개).
  - 행 라벨 `"  Translate my speech "`(22칸 폭), 값 `On` / `Off`.
  - `←`/`→` 즉시 토글, `Enter` 시 `On`/`Off` 드롭다운(`SettingsDropdownKind::TranslateMe`, `SettingsDropdownAction::SelectTranslateMe(bool)`).
- `TuiState`에 `translate_me: bool`(기본 `false`, `pub fn translate_me(&self) -> bool`) 추가 및 `SessionUpdate::TranslateMe` 반영.
- `FakeSessionBackend`·`NoopSessionBackend`도 `TranslateMe` / `SetTranslateMe` 처리.

---

## 4. 상세 규칙

### 4.1 언어 인식·전환 (W1)
- **LF-C1 Copilot+ 패키지·태그 파싱 (`locale_reg.rs`)**:
  - `parse_speech_package_locale()`: `MicrosoftWindows.Speech.<tag>.1_...`와 `MicrosoftWindows.Speech.<tag>.Translation.1_...`(대소문자 무시) 지원. `.2_` 등 다른 버전은 계속 `None`.
  - `current_caption_locale_with()`: 트림 후 끝의 `.Translation`(대소문자 무시) 제거, `zh-Hans-CN` → `ZhCn`, `zh-Hant-HK` → `ZhHk`, `zh-Hant-TW` → `ZhTw` 매핑 후 `CaptionLocale::from_tag()`.
- **LF-C2 명시적 언어 전환 시 기존 인스턴스도 재시작 (`source.rs`, `controller.rs`)**:
  - `LocaleSwitchSync::on_poll()`이 `take_desired()`로 `to`를 꺼내면, `active_locale == Some(to)`이고 `Failed`/`NeedsRestart`가 아닐 때만 `Set(to)`로 끝낸다.
  - 그 외에는 `launched_by_us`와 관계없이 `Applying { to }` → `mic_sync.on_disconnected()` → `backend.close_for_locale_switch()`:
    - `true`: 레지스트리 쓰기 → `pending` 설정 → `LocalePollAction::RestartForSwitch`.
    - `false`: 레지스트리 쓰기 → 성공 시 `NeedsRestart { to }`, 실패 시 `Failed { to, reason }` (기존 자막 읽기 유지).
  - 일반 종료(`Drop`/`shutdown`)에서는 `launched_by_us == false` 창을 닫지 않고 `restore_if_hidden()`만 수행한다(사용자가 켜 둔 Live Captions를 종료 시 끄면 안 되기 때문).
- **LF-C3 `Failed` 복구·재시도·타임아웃 (`source.rs`)**:
  - `on_connected()`: `self.failed_to`가 있더라도 `current == self.failed_to`이면 `failed_to = None`으로 지우고 `Set(loc)`로 전환한다. `current != self.failed_to`일 때만 `Failed`를 유지한다(`c_t5` Subcase A).
  - 새 요청이 `take_desired()`로 들어오면 `failed_to = None`으로 지우고 전환을 재시도한다.
  - `LOCALE_SWITCH_TIMEOUT = Duration::from_secs(20)`.

### 4.2 창·설정 팝업 숨김 (W1)
- **LF-H1 Live Captions 시작 창 숨김 (`controller.rs`, `source.rs`, `uia.rs`)**:
  - `attach_or_launch()` 스폰 후 HWND 대기 폴링 간격을 `10ms`로 줄인다.
  - `Win32Backend::connect()`에서 `hide == true`이면 `wait_for_first_read` **이전**에 `controller.stealth_hide()`를 호출한다:
    - `DwmSetWindowAttribute(hwnd, DWMWA_TRANSITIONS_FORCEDISABLED, 1)`(실패 무시).
    - `original_ex_style` 1회 기록 후 `WS_EX_TOOLWINDOW | WS_EX_LAYERED` + `SetLayeredWindowAttributes(hwnd, 0, 0, LWA_ALPHA)`.
    - `wait_for_first_read` 내부에서 시작 중 새 HWND를 찾으면 동일 stealth 숨김을 적용한다(공개 `wait_for_first_read` 시그니처는 유지).
  - `fix_and_hide()`는 화면 밖 좌표를 `(800, 600)`으로 옮기지 않는다(크기 `< 100`일 때만 최소 크기 보정). `ShowWindow(SW_MINIMIZE)` 대신 `SetWindowPlacement(WPF_SETMINPOSITION, ptMinPosition=(-32000, -32000), SW_SHOWMINNOACTIVE)`로 제자리 최소화한다.
  - `restore_if_hidden()`은 `SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA)` → `original_ex_style` 복원 → `DWMWA_TRANSITIONS_FORCEDISABLED = 0` → 원래 최소화 아니었으면 `SW_RESTORE`.
- **LF-H2 마이크 설정 팝업 1회 패스화 및 투명화 (`mic_menu.rs`, `source.rs`, `controller.rs`)**:
  - `MicOptionSync::apply_enable()`은 `set_include_microphone_returning_prev(true)` 1회만 호출해 원래 값을 기록하고 필요 시 토글한다(`include_microphone()` 별도 선행 호출 제거).
  - `set_include_microphone_with_backend()`에서 `Toggle()` 뒤 플라이아웃이 자동 닫힘해 `find_target(&post_snap, &MICROPHONE_SPEC)`가 `None`이면, 메뉴를 다시 열지 않고 토글 완료로 반환한다(플라이아웃이 열려 있으면 기존처럼 토글 값 일치 검증).
  - `mic_menu.rs`의 `POLL_SLICE`를 `10ms`로 줄이고, `find_same_pid_popups()`가 찾은 팝업 HWND(`phwnd != self.hwnd`)에 즉시 `DWMWA_TRANSITIONS_FORCEDISABLED` + `WS_EX_TOOLWINDOW | WS_EX_LAYERED` + `SetLayeredWindowAttributes(phwnd, 0, 0, LWA_ALPHA)`를 적용한다.

### 4.3 `translate_me` 및 TUI 표시·조작 (W1 + W2)
- **LF-M1 `translate_me` 실시간 반영·저장 (W1)**: `SetTranslateMe(on)`이 게이트 `AtomicBool` 갱신 + `tui.json` `speaker.translate_me` 저장 + `SessionUpdate::TranslateMe(on)` 반환. 이미 완료된 문장은 재번역하지 않는다.
- **LF-U1 `F10`·`F1 Settings` 재적용 수정 (W2)**:
  - `resolve_lang_panel_caption()`(`screens/live/keys.rs`): `original_caption`은 `Set`/`Applying`일 때만 `Some(loc)`, `Unknown`·`NeedsRestart`·`Failed`에서는 `None` → 비활성 상태에서 `Enter` 시 `SetCaptionLocale(selected)` 전송.
  - `SettingsDropdownState::caption_locale()`(`screens/settings/dropdown.rs`, `state/mod.rs`, `screens/settings/keys.rs`): 초기 커서(`selected`)와 확정 원본(`original`: `Set`/`Applying`만 `Some`)을 분리 → 비활성 상태에서 확인 시 `SelectCaptionLocale(loc)` 반환.
- **LF-U2 정직한 언어 상태 표시 (W2, 영어 UI, 장식 없음)**:
  - `F10` (`screens/live/lang_panel.rs`, `render.rs`): 선택값이 현재 비-`Set` 상태의 대상과 같을 때(또는 `Unknown`에서 선택값이 있을 때) 값 뒤에 상태 문구 표시(`←`/`→`로 다른 언어로 옮기면 접미사 없음):
    - `Set(_)` → `Korean`
    - `Applying { to }` → `Korean…`
    - `NeedsRestart { to }` → `Korean` + muted ` (restart Live Captions)`
    - `Failed { to, .. }` → `Korean` + danger ` (failed)`
    - `Unknown` → `Korean` + muted ` (not set)` (`selected_caption`이 `None`이면 `-`)
  - `F1 Settings` Overview (`screens/settings/render.rs`):
    - `Set(loc)` → `loc.label()`, `Applying { to }` → `{}…`, `NeedsRestart { to }` → `to.label()` + muted ` (restart Live Captions)`, `Failed { to, .. }` → `to.label()` + danger ` (failed)`, `Unknown` → `-`.
  - 하단 상태 줄 (`chrome/status_bar.rs`):
    - `NeedsRestart { to }` → `{} (restart)` (muted)
    - `Failed { to, .. }` → `{} (failed)` (danger)
    - `Applying { to }` → `{}…` (muted, 기존 유지)
- **LF-U3 `Translate my speech` 행 (W2)**: `F1 Settings` → `Language` 아래 `  Translate my speech ` (`On` / `Off`, 기본 `Off`), `←`/`→` 즉시 토글 + `Enter` 드롭다운.

---

## 5. Added guards (`anti-defensive-build`)

| Guard | 일상 사용에서 도달하는 조건 | 사용자에게 보이는 결과 |
|---|---|---|
| `close_for_restart()` 실패 시 `NeedsRestart` 폴백 (`LF-C2`) | 외부 `LiveCaptions.exe`가 `WM_CLOSE`에 3초 내 닫히지 않을 때(권한 차이 등) | `Restart Live Captions to switch to <lang>` 알림 + `F10`/Settings/상태 줄 `(restart)` 표시, 기존 자막 유지 |
| `restore_if_hidden()`의 `alpha = 255` 선복원 (`LF-H1`) | 미리 켜져 있던 `LiveCaptions.exe`를 숨겼다가 RTT 종료 시 복원할 때 | 투명한 유령 창으로 남지 않고 정상 복원 |
| `update_tui_speaker_translate_me()`의 손상 JSON 미덮어쓰기 (`LF-M1`) | 기존 `tui.json`에 문법 오류가 있을 때(기존 `update_tui_config_key` 경로 재사용) | 사용자의 깨진 설정 파일을 덮어쓰지 않음 |

---

## 6. 필수 테스트

### W1
- **LF-T1** (`rtt-captions::locale_reg`): `.Translation.1_` 패키지 파싱, 중복 제거, `.2_` 무시 유지; `current_caption_locale_with()`의 `en-US.Translation`·`zh-Hans-CN`·`zh-Hant-HK`·`zh-Hant-TW` 파싱.
- **LF-T2** (`rtt-captions::source`): `launched_by_us == false`일 때 `close_for_locale_switch()` 성공 → `Applying` → 닫기 → 쓰기 → 재연결 → `Set`; 닫기 실패 → 쓰기 후 `NeedsRestart` 및 자막 유지.
- **LF-T3** (`rtt-captions::source`): 타임아웃 뒤 `Failed` 상태에서 뒤늦게 연결되고 레지스트리가 `ko-KR`이면 `Set(KoKr)` 복구; 쓰기 실패로 레지스트리가 `en-US` 그대로면 `Failed` 유지(`c_t5`).
- **LF-T4** (`rtt-captions::source`, `rtt-session-core`): `Failed` 또는 `NeedsRestart` 뒤 같은 언어로 다시 `request(KoKr)` 시 재시도 수행.
- **LF-T5** (`rtt-captions::source`, `mic_menu`): `MicOptionSync::apply_enable()` 첫 실행이 메뉴 조작 1회로 끝나고 원래 값을 기록; `Toggle()` 뒤 플라이아웃 자동 닫힘 시 재열기 없이 성공 반환.
- **LF-T6** (`rtt-session`, `rtt-runtime`, `rtt-pipeline`): `SetTranslateMe(true/false)` → 게이트 `AtomicBool` 갱신 → `tui.json`의 `speaker` 형제 키 유지하며 `speaker.translate_me` 저장 → `SessionUpdate::TranslateMe`·`snapshot()` 포함 → `PipelineEngine`이 `Speaker::Me` 번역 생략/실행을 즉시 전환.

### W2
- **LF-T7** (`rtt-tui`): `F10` 패널의 `Unknown`·`NeedsRestart`·`Failed`·`Applying` 표시, 비-`Set`에서 `Enter` 시 `SetCaptionLocale` 전송, 다른 언어로 이동 시 접미사 제거.
- **LF-T8** (`rtt-tui`): `F1 Settings` Overview의 `NeedsRestart`·`Failed` 표시, 드롭다운에서 비-`Set` 언어 확인 시 `SelectCaptionLocale` 전송.
- **LF-T9** (`rtt-tui`): 상태 줄 `NeedsRestart` → `Korean (restart)`, `Failed` → `Korean (failed)`(danger) (`lang_t4` 갱신 포함).
- **LF-T10** (`rtt-tui`): `F1 Settings` `Translate my speech` 행 표시(`Off`/`On`), `←`/`→`·드롭다운으로 `SetTranslateMe` 전송, `SessionUpdate::TranslateMe` 반영, `FakeSessionBackend` 왕복.

---

## 7. 단계와 검증

1. **W1 구현·검증·병합**: `.worktrees\w1`에서 구현 후 `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1` 통과·보고서 커밋 → 오케스트레이터가 diff 검토 후 `main` 병합.
2. **W2 구현·검증·병합**: 최신 `main` 기준 `.worktrees\w2`에서 구현 후 `scripts\check.ps1` 통과·보고서 커밋 → 오케스트레이터가 diff 검토 후 `main` 병합.
3. **실기기 확인 1회 (오케스트레이터, 사용자 허락 후)**: `cargo build --release -p rtt-tui` 후 이 PC에서 실제 `LiveCaptions.exe`로 시작 창 투명화·UIA 인식 및 `en-US ↔ ko-KR` 전환 시 마이크 설정 팝업 숨김을 1회 확인.
4. **정리**: worktree `target/` 및 임시 빌드 정리.
