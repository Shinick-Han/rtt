Goal: Implement Copilot+ locale parsing, reliable locale switching (restarting existing LiveCaptions on explicit switch), window/popup flash suppression, and live `speaker.translate_me` backend across `rtt-session-core`, `rtt-captions`, `rtt-pipeline`, `rtt-runtime`, and `rtt-session`.
Size: core about 135 lines; stop and report if non-test code passes 405 lines.
Don't: states, sequence counters, receipts or flags for re-runnable actions; `SetWinEventHook` or a Win32 message pump; heuristic script detection; Copilot+ UIA translation menu clicking; checks the acceptance criteria did not ask for.
Done when: LF-C1..LF-C3, LF-H1..LF-H2, LF-M1 and tests LF-T1..LF-T6 pass, `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1` is green, and `reports/W1-langfix.md` is committed.
Objections: one section in the report, with file:line evidence.

---

# W1 작업 지시서 — langfix 백엔드·자막·창 숨김

## 0. 먼저 읽을 문서와 충돌 규칙
1. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md` — 구현과 보고서 작성에 그대로 적용한다.
2. `docs/langfix-plan.md` — 3장(계약), 4장(규칙), 5장(Added guards), 6장(테스트).
3. `docs/tasks/COMMON.md` — 오래된 항목("원격 없음", `rtt_helper.py`, `LiveCaptionsTranslator.exe`, W0~W4 소유표)은 무시한다.

규칙 충돌 시 우선순위:
- **`COMMON.md` vs `LF-C2`**: 사용자가 RTT 안에서 `SetCaptionLocale`을 요청한 경우에 한해 `LF-C2`(기존 `LiveCaptions.exe`도 `WM_CLOSE` 후 재시작)가 이긴다. 평상시 RTT 시작·종료(`Drop`/`shutdown`)와 모든 테스트 실행에서는 `COMMON.md`(외부 `LiveCaptions.exe` 미종료)가 이긴다.
- **기존 테스트 vs 바뀐 동작**: 이 계획이 동작을 바꾼 기존 테스트(`SESSION_CONTRACT_VERSION == 7`, `c_t4`, `mic_menu` 자동 닫힘 재열기)만 새 동작에 맞게 갱신하고 보고서에 이름을 적는다. 그 밖의 기존 테스트는 고치지 않는다.

## 1. 작업 위치와 소유
- Worktree: `C:\Users\user\source\RTT\.worktrees\w1` / Branch: `rtt/w1-langfix`
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`가 위와 다르면 작업하지 않고 보고한다.
- 소유: `crates/rtt-session-core`, `crates/rtt-captions`, `crates/rtt-pipeline`, `crates/rtt-runtime`, `crates/rtt-session`, `reports/W1-langfix.md`.
- 컴파일용 예외 2줄만 허용: `crates/rtt-tui/src/state/mod.rs`(`SessionUpdate::TranslateMe(_) => false`), `crates/rtt-tui/src/fake_backend.rs`(`SessionCommand::SetTranslateMe(_) => Vec::new()`). 이 외 `crates/rtt-tui` 수정 금지.
- 의존성: 새 외부 crate 추가 금지(`Cargo.lock` 무변경). `crates/rtt-captions/Cargo.toml`의 기존 `windows` features에 `"Win32_Graphics_Dwm"`만 추가한다.

## 2. 구현할 것 (완료 기준 포함)

### 2.1 계약 (`crates/rtt-session-core`)
- `SESSION_CONTRACT_VERSION`을 `6` → `7`로 올리고 버전 테스트 2곳 갱신.
- `CaptionLocaleSwitch::take_desired(&self) -> Option<CaptionLocale>` 추가(`desired`를 꺼내고 `None`으로 비움; 기존 메서드 유지).
- `SessionCommand::SetTranslateMe(bool)`, `SessionUpdate::TranslateMe(bool)` 추가.
- `EngineGate`에 기본 구현 포함 `set_translate_me(&self, _on: bool) {}` / `translate_me(&self) -> bool { false }` 추가.
- 완료 기준: `LanguageStatus` 필드 무변경, 기존 테스트 mock `EngineGate` 수정 0건.

### 2.2 로케일 파싱과 전환 (`crates/rtt-captions`)
- **LF-C1** (`locale_reg.rs`):
  - `parse_speech_package_locale()`: `MicrosoftWindows.Speech.<tag>.1_...`와 `.Translation.1_...`(대소문자 무시) 파싱. `.2_`는 계속 `None`.
  - `current_caption_locale_with()`: 트림 후 끝의 `.Translation`(대소문자 무시) 제거, `zh-Hans-CN`/`zh-Hant-HK`/`zh-Hant-TW` 별칭 처리 후 `CaptionLocale::from_tag()`.
- **LF-C2** (`controller.rs`, `source.rs`):
  - `LiveCaptionsController::close_for_restart(&mut self) -> bool`: `launched_by_us == true`면 `shutdown()` 후 `!self.is_alive()`; `false`면 `WM_CLOSE` 전송 후 최대 3초(`50ms` 간격) 대기해 닫히면 `true`, 살아 있으면 `false`.
  - `CaptionBackend::close_for_locale_switch(&mut self) -> bool` 추가(`Win32Backend`는 `close_for_restart()` 호출 후 닫히면 `controller = None`, `reader.invalidate_cache()`).
  - `LocaleSwitchSync::on_poll()`이 `take_desired()`로 `to`를 꺼내 `Applying { to }` → `mic_sync.on_disconnected()` → `close_for_locale_switch()` 실행: 닫히면 레지스트리 쓰기 후 `RestartForSwitch`, 못 닫으면 레지스트리 쓰기 후 `NeedsRestart { to }` (쓰기 실패 시 `Failed { to, reason }`).
  - 일반 종료(`Drop`/`shutdown`)에서 `launched_by_us == false` 창을 닫으면 사용자가 별도로 켜 둔 Live Captions가 꺼지므로 기존 `restore_if_hidden()`만 유지한다.
- **LF-C3** (`source.rs`):
  - `LOCALE_SWITCH_TIMEOUT = Duration::from_secs(20)`.
  - `on_connected()`: `failed_to`가 있어도 `current == failed_to`이면 `failed_to = None`으로 지우고 `Set(loc)`로 복구한다(`current != failed_to`일 때만 `Failed` 유지).
  - 새 요청이 `take_desired()`로 오면 `failed_to = None`으로 지우고 바로 재시도한다(`handled_desired` 제거).

### 2.3 창·마이크 설정 팝업 숨김 (`crates/rtt-captions`)
- 호환 유지 대상은 두 곳뿐: `probes/lc-lang`과 `examples/rtt-capture.rs`가 호출하는 `wait_for_first_read`, `include_microphone`, `set_include_microphone` 시그니처. 그 밖에는 호환 래퍼를 두지 않는다.
- **LF-H1** (`controller.rs`, `source.rs`, `uia.rs`):
  - `attach_or_launch()` 스폰 뒤 창 대기 폴링 `10ms`.
  - `Win32Backend::connect()`에서 `hide == true`이면 `wait_for_first_read` **이전**에 `controller.stealth_hide()` 호출: `DwmSetWindowAttribute(DWMWA_TRANSITIONS_FORCEDISABLED, 1)` + `WS_EX_TOOLWINDOW | WS_EX_LAYERED` + `SetLayeredWindowAttributes(alpha = 0)`. 시작 중 HWND가 재생성되면 내부 헬퍼로 새 HWND에도 동일 적용.
  - `fix_and_hide()`는 화면 밖 좌표를 `(800, 600)`으로 옮기지 않는다(크기 `< 100`일 때만 보정). `SW_MINIMIZE` 대신 `SetWindowPlacement(WPF_SETMINPOSITION, ptMinPosition=(-32000, -32000), SW_SHOWMINNOACTIVE)`로 제자리 최소화.
  - `restore_if_hidden()`에서 `alpha = 255`를 복원하지 않으면 외부 Live Captions가 투명 유령 창으로 남으므로, `alpha = 255` → `original_ex_style` → `DWMWA_TRANSITIONS_FORCEDISABLED = 0` → 필요 시 `SW_RESTORE` 순서로 복원.
- **LF-H2** (`mic_menu.rs`, `source.rs`, `controller.rs`):
  - `set_include_microphone_returning_prev(&mut self, on: bool) -> Result<bool, ControllerError>`로 읽기+토글을 1회 패스로 합치고, `MicOptionSync::apply_enable()`이 이 1회 호출만 쓰게 한다.
  - `Toggle()` 뒤 플라이아웃이 자동 닫힘해 `MICROPHONE_SPEC`이 사라지면 메뉴를 다시 열지 않고 토글 완료로 반환한다(열려 있으면 기존 토글 값 확인 유지).
  - `POLL_SLICE`를 `10ms`로 줄이고 `find_same_pid_popups()`가 찾은 팝업 HWND(`phwnd != self.hwnd`)에 즉시 `DWMWA_TRANSITIONS_FORCEDISABLED` + `WS_EX_TOOLWINDOW | WS_EX_LAYERED` + `SetLayeredWindowAttributes(alpha = 0)`를 건다.

### 2.4 `speaker.translate_me` 실시간 토글 (`rtt-pipeline`, `rtt-runtime`, `rtt-session`)
- **LF-M1**:
  - `rtt-pipeline` (`runtime.rs`, `engine.rs`): `PipelineDeps.translate_me: Option<Arc<AtomicBool>>` + `with_translate_me()`. `should_skip_translation_for_speaker()`가 `Some(flag)` 우선 참조, `None`이면 `attr.params.translate_me`. `SpeakerAttribution` 필드 무변경.
  - `rtt-runtime` (`gate.rs`, `assembly.rs`, `app.rs`): `SharedEngineGate.translate_me_flag: Arc<AtomicBool>`(`with_speaker` 시 `params.translate_me`로 초기화), `EngineGate` 두 메서드 구현, `start_gated_inner()`와 `prepare_session_with_overrides()` 배선.
  - `rtt-session` (`config.rs`, `controller.rs`): `update_tui_speaker_translate_me(data_dir, enabled)` 추가(기존 최상위 키와 `speaker` 형제 키 유지; `update_tui_config_key`/`update_tui_layout_config`와 JSON 객체 읽기 헬퍼 공유 권장). `SessionControllerConfig.translate_me`, `new()` 게이트 초기화, `snapshot()`의 `TranslateMe`, `handle(SetTranslateMe)` 구현.

## 3. 하지 않아도 되는 것 (May skip)
- `SetWinEventHook` / Win32 메시지 펌프 구현(10ms 폴링 투명화로 먼저 끝낸다).
- `CaptionLocaleSwitch` 순번 카운터(`u64`) 추가(`take_desired()`로 충분).
- 이미 완료된 과거 문장 재번역.
- `tui.json`용 새 파일 락·백업·마이그레이션 추가(기존 `write_tui_json_value` 경로 그대로 사용).
- 추가 fuzz/벤치/실기기 실행(`LF-T1..LF-T6`와 `scripts\check.ps1`로 검증을 마친다).

## 4. 엄격히 지킬 4가지
1. Worktree(`.worktrees\w1`)와 소유 경로 밖은 건드리지 않는다(`main` 커밋·`push` 금지).
2. 실제 `LiveCaptions.exe` 실행/조작, 실제 레지스트리 쓰기, 소리 재생, 창 띄우기, 실제 `%LOCALAPPDATA%\RTT` 쓰기, `OPENAI_API_KEY` 조회·호출을 하지 않는다.
3. 사용자가 실제로 만나는 오류에는 할 일을 알려 주는 영어 메시지를 내고(`check-hangul` 통과), 내부 오류는 감싸지 않고 올려 보낸다. `unsafe` 블록마다 짧은 `// SAFETY:` 주석을 단다.
4. 마무리 검증은 아래 두 명령으로 끝낸다:
   ```powershell
   cargo fmt
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1
   ```

## 5. 커밋과 보고
- 커밋: `w1: <english summary>`
- 보고서 `reports/W1-langfix.md`에 `anti-defensive-build` 5장 형식(완료 여부, `Core: estimated 135, actual M. Added: code X lines, tests Y lines.`, Added guards 표, Left out, Objections, 갱신한 기존 테스트 목록, `check.ps1` 출력 요약, 미검증 항목, 빌드 출력 경로)을 작성해 커밋하고 `stackbite-room report`로 알린다.
