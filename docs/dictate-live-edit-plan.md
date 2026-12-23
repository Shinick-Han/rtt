# `rtt dictate` 실시간 타이핑(`--live`) 및 편집 버퍼(`--edit`) 구현 계획서 (v4)

## 1. 목표 및 규모 (`anti-defensive-build`)

- **Goal**: `rtt dictate`에 두 가지 실시간 전사·수정 모드를 옵션으로 추가한다. 기존 기본(일괄 전달) 모드(`rtt dictate` / `rtt dictate --hold`)는 동작을 변경하지 않는다.
  1. **`--live`**: 말하는 동안 Soniox 확정(`is_final: true`) 어절을 시작 시 잠근 대상 창에 실시간으로 타이핑하고, `rtt dictate` 콘솔(TTY `stderr`)에는 미확정 미리보기까지 한 줄로 갱신한다.
  2. **`--edit`**: `rtt dictate` 터미널 안에 경량 `ratatui` 편집 버퍼를 열어 확정/미확정 전사를 실시간으로 보면서 키보드로 직접 수정한 뒤, `F2` 또는 `Ctrl+S`로 직전에 포커스했던 외부 대상 창에 포커스를 복구해 한 번에 주입하거나 `Ctrl+Y`로 클립보드에 복사한다.
- **Core budget**:
  - `Core: stream Soniox FinalDelta/Interim updates from rtt-stt through rtt-runtime (~80 lines), add --live incremental FIFO injection + TTY preview (~110 lines), and add --edit ratatui DraftBuffer + focus-and-inject (~260 lines); about 450 lines total.`
  - 목표 순 제품 코드(테스트 제외): **450–675줄** (3배 중단선: **1,350줄**).
  - 신규 외부 크레이트: **0건**.
  - 신규 `Cargo.toml` Windows feature: **0건** (`SetForegroundWindow`, `IsWindow`, `IsIconic`, `ShowWindowAsync`, `SW_RESTORE`, `GetWindowTextW`, `GetWindowThreadProcessId`, `CreateWindowExW`, `DestroyWindow`, `HWND_MESSAGE` 모두 기존 `Win32_UI_WindowsAndMessaging`에 포함됨을 `windows 0.62.2` 바인딩에서 확인 완료).
- **Don't**: 자동 재주입·자동 백스페이스 복구·Win32 플로팅 오버레이 창·별도 개행 정책 플래그(`allow_newlines_as_space`)·0ms 버스트 휴리스틱·1회성 자동 제출 해제·기존 공개 함수 시그니처 변경·요청 없는 제한값 추가 금지.

## 2. CLI 계약 (`crates/rtt-tui/src/cli.rs`)

- `DictateMode` enum 추가: `Batch` (기본) | `Live` (`--live`) | `Edit` (`--edit`).
- `DictateCliArgs`에 `pub mode: DictateMode` 추가 (`Default`는 `DictateMode::Batch`).
- **CLI 검증 규칙**:
  1. `--live`와 `--edit` 동시 지정 거부: `"--live and --edit cannot be used together"`.
  2. `--live --hold` + 수정키 포함 조합키 거부: 물리 수정키(`Ctrl`/`Alt`/`Shift`/`Win`)를 누른 상태에서는 `SendInput(KEYEVENTF_UNICODE)`가 파괴적 단축키를 유발하거나 해제 대기로 라이브 입력이 막힌다.
     - `--live --hold`는 **`rctrl`(삼킴으로 OS 수정키 상태 `False`) 또는 수정키 없는 단독 키(`chord.chord_modifiers() == 0`, 예: `pause`, `insert`, `f13`)만 허용**하고, 수정키 조합키(`ctrl+shift+f9` 등)는 시작 전에 거부한다.
  3. `--edit` 편집 단축키 충돌 거부: 전역 핫키가 `--edit` 단축키를 선점하지 않도록 `DictateMode::Edit`에서는 기존 `Enter`, `Ctrl+C` 외에 **`F2`, `Ctrl+S`, `Ctrl+Y`, `Ctrl+V`, `Ctrl+W`, `Ctrl+U`**도 `--hotkey`로 거부한다.
  4. `dictate_help_text()` 갱신(전 줄 `<= 80`컬럼, 영문 전용): `--live`, `--edit` 설명과 `rctrl` 사용 시 **왼쪽 Ctrl**로 편집/종료 단축키(`Ctrl+C/S/Y/V/W/U`)를 입력하라는 안내를 포함한다.

## 3. 공유 스트리밍 계층 (`rtt-stt`, `rtt-runtime`)

### 3.1 `crates/rtt-stt/src/dictate.rs` 및 `crates/rtt-stt/src/lib.rs`

- 신규 공개 타입 및 함수(`crates/rtt-stt/src/lib.rs`에서 `pub use` 재수출):
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum DictationUpdate {
      /// Newly finalized Soniox text delta (verbatim spacing from Soniox).
      FinalDelta(String),
      /// Current non-final interim preview text (empty when cleared).
      Interim(String),
  }
  ```
  - `pub fn transcribe_soniox_utterance_with_updates(..., updates: Option<mpsc::Sender<DictationUpdate>>) -> Result<DictationResult, DictationError>` 추가.
  - 기존 `pub fn transcribe_soniox_utterance(...)` 시그니처와 동작은 `updates: None` 위임으로 그대로 유지한다.
- `DictationAccumulator`:
  - `final_emitted_len: usize`, `last_interim: String` 필드 추가.
  - `push_message(&mut self, msg: &Value, updates: Option<&mpsc::Sender<DictationUpdate>>) -> Result<bool, WsConnectError>` 반환형(`WsConnectError`)과 기존 `format_ws_error` 변환 경로를 유지한다.
  - `updates`가 `Some(tx)`일 때:
    - 비확정 토큰(`is_final == false`)을 `msg_interim`에 수집한다(번역 모드에서는 `translation`/`none` 우선, 비어 있으면 `original` 미리보기 표시; `final_out`에는 넣지 않음).
    - `self.final_out.len() > self.final_emitted_len`이면 슬라이스 `delta = &self.final_out[self.final_emitted_len..]`를 추출한다.
    - **단일 STT 경계 개행 규칙**: trim 전에 `delta.contains('\r') || delta.contains('\n')`를 검사하고, 포함 시 `updates`로 내보내지 않고 즉시 `Err(WsConnectError::Transient("Transcribed text contains line breaks; skipped injection".to_owned()))`를 반환해 `format_ws_error`를 통해 `DictationError::Failed`로 종료한다(`Batch`/`Live`/`Edit` 모두 동일한 STT 경계 규칙).
    - `let _ = tx.send(DictationUpdate::FinalDelta(delta.to_owned()))` 후 `self.final_emitted_len = self.final_out.len()`.
    - `msg_interim != self.last_interim`이면 `self.last_interim = msg_interim` 갱신 후 `Interim` 전송.
  - 최종 검증 `into_verified_text()`(`finished == true`, 번역 모드 `saw_original_final && !saw_translation_final`, raw CR/LF 검사)는 기존과 동일하게 유지한다.

### 3.2 `crates/rtt-runtime/src/dictate.rs`

- `pub use rtt_stt::{DictationError, DictationOptions, DictationResult, DictationUpdate};` 재수출.
- `ActiveUtterance::start_streaming(api_key, options, app_stop) -> Result<(Self, mpsc::Receiver<DictationUpdate>), String>` 추가(기존 `start()`는 내부 공유 헬퍼에 `updates: None`으로 위임).
- `ActiveUtterance`:
  - `pub fn cancel_token(&self) -> StopToken` 추가.
  - `has_early_failure(&self) -> bool`이 `self.utterance_stop.is_stopped() || self.meter.has_mic_capture_loss() || self.worker.is_finished()`를 검사하도록 보강해, `--live` 전달 워커가 포커스 변경 등으로 `utterance_stop`을 신호했을 때 메인 루프가 50ms 이내에 마이크를 즉시 닫도록 한다.
- `PendingUtterance::is_finished(&self) -> bool` 추가(`self.worker.is_finished()`).

## 4. 공통 Win32 주입·포커스·클립보드 계층 (`crates/rtt-uicommon`)

### 4.1 `crates/rtt-uicommon/src/inject.rs`

기존 `inject_text`, `inject_text_guarded` 시그니처와 동작은 변경하지 않고, 내부 `inject_text_with`와 `wait_for_modifiers_released_with`를 공유하는 상세 결과 헬퍼를 추가한다. `TargetIdentity`에 `Hash` derive를 추가한다.

- 신규 상세 오류 타입:
  ```rust
  #[derive(Debug, Clone, PartialEq, Eq)]
  pub enum InjectDeliveryError {
      /// Cancelled by app stop, per-utterance stop, or console Ctrl+C.
      /// `partial` is `true` if one or more SendInput events were already queued before cancel.
      Cancelled { partial: bool },
      /// Delivery failed. `partial` is `true` if one or more SendInput events were already
      /// queued to the target before failure (including batch > 0 or partial SendInput 1..n-1).
      Failed { reason: String, partial: bool },
  }
  ```
- 취소 검사 및 부분 전달 추적 통합:
  - `ensure_ready_with` / `wait_for_modifiers_released_with`가 `app_stop`과 선택적 `utterance_stop: Option<&StopToken>`을 함께 검사해 델타 수신·수정키 대기·각 `SendInput` 배치 직전에 발화별 취소를 즉시 반영한다.
  - 내부 루프가 `any_sent: bool`을 추적해 1개 이상 배치가 성공했거나 `SendInput`이 `0 < sent < expected`를 반환한 뒤 발생하는 **모든 `Cancelled`와 `Failed`**에 `partial: any_sent`를 정확히 전달한다.
- 추가 공개 함수:
  1. `pub fn inject_text_stream_chunk(text: &str, target: TargetIdentity, app_stop: &StopToken, utterance_stop: &StopToken) -> Result<(), InjectDeliveryError>`:
     - `--live` 실시간 `FinalDelta` 주입용(`submit = false`, `trigger_held = None`).
     - OS 수정키(`any_modifier_held()`)만 대기하며, 매 배치 전 `app_stop`·`utterance_stop`·`TargetIdentity::capture() == Ok(target)`를 재검증한다.
  2. `pub fn inject_enter_guarded(target: TargetIdentity, app_stop: &StopToken, utterance_stop: &StopToken, trigger_held: &AtomicBool) -> Result<(), InjectDeliveryError>`:
     - `--live --submit` 발화 종료 Enter 전용.
     - `CHUNK_PACING_DELAY` 후 **`any_modifier_held()`와 `trigger_held`가 모두 해제될 때까지 대기**하며(연속 발화로 2차 `rctrl`을 누른 동안 1차 Enter가 조기 전송되지 않도록 차단), 해제 직후 원래 `target`과 취소 상태를 재검증한 뒤 기존 `build_enter_inputs()`를 전송한다.
     - `SendInput`이 `1/2`을 반환하면 `Failed { reason, partial: true }`(Enter keydown이 이미 전달돼 제출되었을 수 있음)를 반환하며 재시도하지 않는다.
  3. `pub fn inject_text_guarded_detailed(text: &str, target: TargetIdentity, opts: InjectOptions, stop: &StopToken, trigger_held: &AtomicBool) -> Result<(), InjectDeliveryError>`:
     - `--edit` 비동기 전송 워커용(기존 `inject_text_with` 공유, `partial` 여부 포함 반환).
  4. `pub fn foreground_top_hwnd() -> Option<NonZeroIsize>`:
     - `GetForegroundWindow()` 얇은 래퍼(`--edit` 자기 창 식별용).
  5. `pub fn target_window_title(top_hwnd: NonZeroIsize) -> String`:
     - `GetWindowTextW`로 최대 128 UTF-16 단위 창 제목 조회(빈 문자열이면 `"(untitled)"`). 헤더 표시용으로만 사용한다.
  6. `pub fn focus_target_window(target: TargetIdentity, stop: &StopToken, timeout: Duration) -> Result<(), InjectError>`:
     - **복원 전 HWND·PID 검증**: `IsWindow(Some(hwnd))`와 `GetWindowThreadProcessId(hwnd, Some(&mut pid))`로 `tid != 0 && NonZeroU32::new(pid) == Some(target.pid)`를 확인해 닫히거나 재사용된 HWND 조작을 차단한다.
     - 이미 `TargetIdentity::capture() == Ok(target)`이면 즉시 `Ok(())`.
     - 최소화(`IsIconic`) 상태이면 응답 없는 대상 차단을 피하기 위해 `ShowWindowAsync(hwnd, SW_RESTORE)`를 호출한다.
     - `SetForegroundWindow(hwnd)`를 호출한다(Windows 포그라운드 잠금 상태에 따라 거부될 수 있음). `false`가 반환되고 즉시 `TargetIdentity::capture() == Ok(target)`도 아니면 지체 없이 `Err(InjectError::Failed("Windows denied focus switch to target window"))`를 반환한다.
     - `true`이면 `timeout`(500ms) 동안 20ms 간격으로 폴링(`stop` 취소 및 `IsWindow`+PID 유지 확인)해 **`TargetIdentity::capture() == Ok(target)`(`top_hwnd`, `pid`, `focus_hwnd` 세 필드 모두 일치)**가 될 때만 `Ok(())`를 반환한다. 다른 입력 필드에 포커스가 있으면 실패 반환한다.

### 4.2 `crates/rtt-uicommon/src/clipboard.rs`

- `copy_text_to_clipboard(&str) -> bool` 시그니처는 유지하되, Microsoft `OpenClipboard`/`EmptyClipboard` 규격에 맞게 `OpenClipboard(None)` 대신 호출 동안 `CreateWindowExW(..., HWND_MESSAGE, ...)`로 임시 스레드 소유 메시지 창을 만들어 `OpenClipboard(Some(owner))` → `EmptyClipboard()` 결과 확인 → `SetClipboardData` → `CloseClipboard()` → `DestroyWindow(owner)` 순으로 수행한다(즉시 렌더링 `HGLOBAL`이므로 `DestroyWindow` 후에도 클립보드 데이터가 유지된다).

## 5. `--live` 모드 설계 (`crates/rtt-tui/src/dictate.rs`)

### 5.1 시작 대상 잠금 및 단일 오류 출력 주체

- 녹음 시작(`Start`/`Toggle`-on) 시 `TargetIdentity::capture()`로 발화 대상 `target`을 잠그고 `ActiveUtterance::start_streaming()`을 시작한다(둘 중 하나라도 실패하면 메인 루프가 `[error]` 출력 후 녹음을 시작하지 않음).
- 일단 `LiveDeliveryJob`이 단일 FIFO 전달 워커에 등록되면, **해당 발화의 결과/오류/취소 출력 주체는 전달 워커 단 한 곳**으로 통일한다.
  ```rust
  enum LiveUtteranceEnd {
      /// Normal stop: worker calls `pending.wait()` for final EOF/translation/capture verification.
      Finished(PendingUtterance),
      /// Main loop aborted due to early mic/STT failure (`has_early_failure()`).
      EarlyFailed(Option<String>),
      /// Main loop cancelled the utterance (e.g. `HoldEvent::Cancel` on UAC/lock desktop).
      Cancelled,
  }
  ```
  - `LiveDeliveryJob { target, updates_rx, utterance_stop, end_rx }`.
  - 메인 루프는 발화 종료 시 `Finished(pending)`, `HoldEvent::Cancel` 시 `utterance.abort()` 후 `Cancelled`, `has_early_failure()` 시 `let err = utterance.abort();` 후 `EarlyFailed(err)`를 `end_tx`로 전달하고 직접 `[error]`/`[cancelled]`를 출력하지 않는다.

### 5.2 FIFO 전달 워커 처리 및 부분 입력 보호 정책

전달 워커는 `dirty_submit_targets: HashSet<TargetIdentity>`(부분 입력이 남아 자동 Enter가 중지된 대상 집합)와 함께 발화를 1건씩 FIFO로 처리한다:

1. **실시간 델타 루프** (`updates_rx.recv_timeout(EVENT_POLL)`):
   - 매 반복과 각 배치 직전에 `is_shutdown_requested(&app_stop)`(즉시 워커 `break`)와 `job.utterance_stop.is_stopped()`(현재 발화 델타 루프 탈출, 2단계로 이동)를 검사한다.
   - `FinalDelta(delta)`:
     - 발화의 첫 비공백 전까지 `delta.trim_start()`를 적용하고(빈 문자열 스킵), 이후에는 Soniox 원문 공백을 보존한다.
     - `inject_text_stream_chunk(chunk, job.target, &app_stop, &job.utterance_stop)` 호출:
       - `Ok(())`: `typed_chars += chunk.chars().count()`, `any_typed = true`.
       - `Err(InjectDeliveryError::Cancelled { partial })`: `any_typed |= partial`; `app_stop`이면 워커 `break`, `utterance_stop`이면 델타 루프 탈출.
       - `Err(InjectDeliveryError::Failed { reason, partial })`:
         - `any_typed |= partial`.
         - `job.utterance_stop.stop()` 호출(메인 루프 `has_early_failure()`가 50ms 이내 마이크 종료).
         - 미리보기 줄 정리 후 `[error] {reason}`를 1회 출력(`any_typed`이면 부분 입력 사실 명시; `opts.submit && any_typed`이면 `dirty_submit_targets.insert(job.target)` 등록 및 자동 Enter 중지 안내).
         - `job`을 드롭하고 **다음 FIFO 발화로 `continue`**한다(워커 종료 안 함, 중복 오류 없음).
   - `Interim(preview)`: TTY `stderr`인 경우에만 인플레이스 미리보기(`\r\x1b[2K> ...`, 터미널 폭 기준 말미 절단)를 갱신한다.
2. **발화 종료 검증 (`end_rx` 수신)**:
   - 미리보기 줄 정리(`\r\x1b[2K`).
   - `app_stop` 검사하며 `end_rx.recv_timeout(EVENT_POLL)`로 `LiveUtteranceEnd`를 수신:
     - `Cancelled` → `any_typed`이면 부분 입력 안내 + `opts.submit` 시 `dirty_submit_targets.insert(job.target)` 등록, `[cancelled]` 출력 후 다음 FIFO 발화로 `continue`.
     - `EarlyFailed(err)` → `reason = err.unwrap_or("Dictation stream ended unexpectedly")`. `any_typed`이면 부분 입력 안내 + `opts.submit` 시 `dirty_submit_targets.insert(job.target)` 등록, `[error] {reason}` 출력 후 `continue`.
     - `Finished(pending)` → `pending.wait()` 호출:
       - `Err(DictationError::Cancelled)` → `app_stop`이면 `break`, 아니면 `[cancelled]`(+ `any_typed` 시 부분 입력 안내 및 `opts.submit` 시 `dirty_submit_targets.insert(job.target)`) 후 `continue`.
       - `Err(DictationError::Failed(err))` (번역 누락 `original+none`, 마이크 손실, 비정상 WS 종료, CR/LF 포함) → `--submit` Enter 미전송, `any_typed`이면 부분 입력 안내 + `opts.submit` 시 `dirty_submit_targets.insert(job.target)` 등록, `[error] {err}` 출력 후 `continue`.
       - `Ok(_)` 이고 `!any_typed` → `[empty]` 출력 후 `continue`.
       - `Ok(res)` 이고 `any_typed`:
         - **`--submit` 부분 입력 보호 정책**:
           - `opts.submit == false`이면 Enter를 호출하지 않고 곧바로 `println!("[sent {typed_chars} chars | {secs:.1}s]")`를 출력한다.
           - `opts.submit && dirty_submit_targets.contains(&job.target)`이면 자동 Enter를 보내지 않는다(`"[sent {typed_chars} chars | {secs:.1}s] (auto-Enter paused for this target after prior partial failure; press Enter manually or restart rtt dictate)"`). 1회 경과나 다른 창을 거쳐 돌아오는 것만으로 보호를 해제하지 않으며, 사용자가 남은 입력을 정리한 뒤 `rtt dictate`를 재시작하는 명시적 복구로만 해당 대상의 자동 제출을 재개한다(다른 정상 대상 `T2`의 자동 제출에는 영향을 주지 않음).
           - `opts.submit && !dirty_submit_targets.contains(&job.target)`일 때만 `inject_enter_guarded(job.target, &app_stop, &job.utterance_stop, &trigger_held)`를 호출한다:
           - `Ok(())` → `println!("[sent {typed_chars} chars | {secs:.1}s]")`.
           - `Err(Cancelled { .. })` → 본문은 이미 대상에 입력된 상태이므로 `dirty_submit_targets.insert(job.target)` 등록; `app_stop`이면 `break`, 아니면 `[cancelled] (text remains in target; auto-Enter paused for this target)` 출력 후 `continue`.
           - `Err(Failed { reason, partial })` → 본문이 이미 대상에 입력된 상태이므로 **Enter `0/2`·포커스 변경·Enter `1/2` 등 모든 Enter 실패**에서 `dirty_submit_targets.insert(job.target)` 등록(`partial == true`이면 `"(Enter may already have been sent)"` 추가 명시), `[error] {reason}` 출력 후 `continue`.
- **연속 발화 동작 명시**: `--live --hold --submit`에서 1차 발화 최종화 도중 2차 `rctrl`을 누르면, 1차 Enter는 `rctrl`이 해제될 때까지 대기하고 2차 본문은 FIFO 큐에 보관된다. 따라서 1차 Enter가 완료(또는 취소)되기 전까지 2차 발화의 실시간 타이핑이 일시 지연된다.

## 6. `--edit` 모드 설계 (`crates/rtt-tui/src/dictate_edit.rs`)

### 6.1 편집 버퍼 `DraftBuffer`

순수 Rust 구조체(`text: String`, `cursor: usize` — 항상 유효한 UTF-8 char 경계):
- **키보드 편집**: `insert_char(ch)`(CR/LF는 `' '` 치환), `insert_pasted(&str)`(`\r\n`·`\n`·`\r`를 단일 `' '`로 치환해 커서 위치에 삽입), `backspace()`, `delete()`, `delete_prev_word()`(`Ctrl+W`), `clear()`(`Ctrl+U`), `move_left()`, `move_right()`, `move_home()`, `move_end()`, `move_up(width)`, `move_down(width)`(`unicode-width` 기준).
- **음성 삽입 위치와 편집 커서 관계**:
  - `append_dictated(&mut self, delta: &str, utterance_started: &mut bool)`는 **항상 초안 끝(`self.text.len()`)에 확정 어절을 추가**한다.
  - 삽입 전 `self.cursor == self.text.len()`(커서가 끝에 있음)이면 커서도 새 끝으로 함께 이동하고, 사용자가 앞쪽 단어를 고치려고 커서를 뒤로 옮긴 상태(`self.cursor < self.text.len()`)이면 커서를 그대로 유지해 수정 중인 단어가 음성 어절로 쪼개지지 않도록 한다.
  - 각 발화의 첫 비공백 델타는 `trim_start()` 후 기존 초안 끝이 비어 있지 않고 공백으로 끝나지 않으면 `' '` 1칸을 자동 삽입한다. 후속 델타는 Soniox 원문 공백을 보존한다.
  - 흐린 색(DarkGray) `interim` 미리보기도 초안 끝에 표시한다.

### 6.2 자기 창 식별, 외부 대상 잠금, FIFO 발화 큐

- **터미널 수명주기**:
  - `crate::terminal::is_stdout_terminal()` 검사(비-TTY 즉시 거부), `SingleInstanceGuard::acquire(DICTATE_MUTEX_NAME)` 획득.
  - `ConsoleCtrlGuard`는 설치하지 않고 기존 `crate::terminal::LiveTerminal::enter()`를 그대로 재사용한다(raw mode + alternate screen + TUI 스레드 패닉 복구 훅 일괄 적용).
- **자기 창(`self_top_hwnd`) 2회 확인·1회 확정 및 외부 대상 보존**:
  - 시작 시 `GetForegroundWindow()`를 사용하지 않는다(`self_top_hwnd = None`, `pending_self_hwnd = None`으로 시작).
  - **2회 관측 1회 확정 정책(동일 관측값으로 확정·전송 동시 결정 금지)**:
    - `self_top_hwnd`가 `None`인 동안 서로 다른 이벤트 루프 틱에 도착한 `Event::Key`(`Press`)에서 `foreground_top_hwnd()`가 동일한 `Some(fg)`를 2회 연속 반환할 때만 `self_top_hwnd = Some(fg)`로 **1회 확정**하고, 그 시점에 `target_candidates`에서 `top_hwnd == fg`를 제거한다(1회 관측 시에는 `pending_self_hwnd = Some(fg)`만 기록하며 후보를 삭제하지 않고, 확정 이후에는 `self_top_hwnd`를 덮어쓰지 않음).
    - **전송 키(`F2`/`Ctrl+S`)에서의 안전 분리**: `self_top_hwnd`가 아직 `None`인 상태에서 `F2`/`Ctrl+S`가 도착하면 **그 키 이벤트에서는 절대 전송하지 않는다**(같은 포그라운드 관측값으로 자기 창 확정과 전송 허용을 동시에 결정하지 않음). `pending_self_hwnd` 갱신 또는 2회 일치에 의한 `self_top_hwnd` 확정만 수행하고, 후보·초안을 보존한 채 다시 전송 키를 누르도록 안내한다.
  - **식별 전 외부 대상 보존(최대 2개 distinct `top_hwnd` 후보 유지)**:
    - `self_top_hwnd`가 아직 `None`인 상태에서 전역 핫키 녹음이 시작되면, `TargetIdentity::capture()` 결과를 최근 2개의 서로 다른 `top_hwnd` 후보 목록(`target_candidates: Vec<(TargetIdentity, String)>`, `top_hwnd` 기준 중복 시 최신으로 갱신)에 저장한다.
    - 따라서 `외부 창 A에서 rctrl → 마우스로 편집기 전환 후 편집 없이 rctrl` 순서에서도 편집기 자신이 후보 A를 덮어쓰지 않고 `[E, A]`로 보존하며, 지연된 최초 `F2` 시점에 창이 A로 전환되더라도 A를 자기 창으로 확정해 E로 전송하지 않는다.
    - `self_top_hwnd`가 확정된 이후에는 `t.top_hwnd == self_hwnd`인 캡처는 무시하고 외부 창 캡처만 활성 대상 `[t]`로 갱신한다.
  - **전송 직전 재확인**: `self_top_hwnd == Some(self_hwnd)`가 이미 확정된 상태에서 `F2`/`Ctrl+S` 시 `cur_fg = foreground_top_hwnd()`를 확인한다. `cur_fg != Some(self_hwnd)`이거나 남은 외부 대상이 없거나 `target.top_hwnd == self_hwnd`이면 전송하지 않고 초안을 보존하며 안내 메시지를 표시한다.
  - 실제 한계 1줄: `--edit`는 같은 터미널 창의 다른 탭·분할 팬을 외부 대상으로 구분할 수 없으므로, 다른 창에 전송하려면 별도 터미널 창에서 실행하거나 `Ctrl+Y`로 복사한다.
- **엄격한 FIFO 발화 큐 및 무유실 드레인**:
  - 각 발화는 독립된 `(updates_rx, utterance_started: bool, interim: String)`을 소유한다.
  - 녹음 중 발화는 `active: Option<EditActiveUtterance>`, 정지/조기 실패 발화는 `finalizing: VecDeque<EditFinalizingUtterance>`(`Pending(PendingUtterance)` 또는 `Aborted(Option<String>)`)에 순서대로 적재한다.
  - **확정 델타 반영 순서**: `finalizing`이 비어 있지 않으면 맨 앞 `finalizing[0]`만 `DraftBuffer`에 드레인하고, 후속 발화(`finalizing[1..]` 및 `active`)의 `updates_rx`는 채널에 보관해 `A1 → B1 → A2` 역전을 원천 차단한다.
  - **마지막 델타 무유실 드레인**:
    - `Pending(pending)`: `pending.is_finished() == true`가 되면 먼저 `pending.wait()`로 워커 스레드 종료(`updates_tx` 드롭 완료 보장)를 확인한 **뒤**, `updates_rx.try_recv()`를 끝까지(`Empty`/`Disconnected`) 모두 드레인하고 팝한다.
    - `Aborted(err)`: `ActiveUtterance::abort()`는 실행 중인 워커를 join하지 않으므로, 매 틱 `updates_rx.try_recv()`로 비차단 드레인하되 **`TryRecvError::Empty`에서는 큐를 유지하고 다음 틱에 재확인**하며, 발행자 종료를 뜻하는 **`TryRecvError::Disconnected`를 수신한 뒤** 오류/취소 상태를 표시하고 팝한다.
    - 오류/취소 발생 시에도 `DraftBuffer`는 절대 비우지 않는다.

### 6.3 키 입력, 안전한 전송 키(`F2` / `Ctrl+S`), 붙여넣기 안전성, 비동기 전송

- **키 이벤트 필터링 및 전송 키 자동 반복 차단 (`Release` 예외 명시)**:
  - 기존 `rtt-tui`와 동일하게 `KeyEventKind::Release`는 기본적으로 무시하고(`Press | Repeat`는 편집/이동 키만, `Press` 단독은 `F2`/`Enter`/`Ctrl+C/S/Y/V/W/U`), `Ctrl+C/S/Y/V/W/U`는 기존 `is_ascii_or_jamo_key` 방식으로 한글 IME 상태에서도 인식한다.
  - **단, `Release` 일괄 무시 규칙의 유일한 예외**: Crossterm 0.29 Windows 백엔드는 Windows 키 자동 반복(`key_down`)을 모두 `KeyEventKind::Press`로 전달한다. 따라서 녹음 중(`active.is_some()`) 또는 최종화 대기 중(`!finalizing.is_empty()`)에 눌린 전송 키(`F2` 또는 `Ctrl+S`)는 `send_key_latch: Option<SendKeyKind>`에 래치하고, **해당 키의 `KeyEventKind::Release`(`F2` 또는 `Ctrl` 여부 무관 `s`/`S`/`ㄴ` 키 해제)를 관측해 래치가 풀린 뒤 다시 눌러야만 전송**할 수 있다(한 번 길게 누른 키의 자동 반복으로 녹음 정지 직후 검토 없이 전송되는 경합 차단).
- **안전한 전송 키 및 붙여넣기 개행 분리 (0ms 버스트 제거)**:
  - Crossterm 0.29 Windows 백엔드는 `ReadConsoleInputW`만 사용해 `Event::Paste`를 생성하지 않으며, 비브래킷 붙여넣기의 개행과 실제 `Enter` 키를 `KeyCode::Enter`로 동일하게 전달한다.
  - 따라서 **전송 단축키는 붙여넣기 평문으로 절대 발생할 수 없는 `F2` 또는 `Ctrl+S`**로 확정한다(`F2`는 `rctrl` 모드에서도 수정키 없이 단일 키로 동작, `Ctrl+S`는 왼쪽 Ctrl로 동작).
  - **단독 `Enter` 동작**:
    - 녹음 중(`active.is_some()`): 녹음만 정지하고(`finalizing`으로 이동) `"Finalizing speech — review draft, then press F2 or Ctrl+S to send"`를 안내한다(`F2`/`Ctrl+S`도 녹음 중에는 동일하게 녹음만 정지해 미검토 발화 오전송 방지).
    - 유휴 상태: **절대 전송하지 않는다.** 초안이 비어 있으면 무시하고 안내하며, 비어 있지 않고 직전 문자가 공백이 아니면 `' '` 1칸을 넣고 `"Press F2 or Ctrl+S to send to target"`을 표시한다(비브래킷 다중 행 붙여넣기 `"line1\nline2"`나 단독 `"\n"` 붙여넣기가 의도치 않은 전송을 유발하지 않고 공백으로 안전하게 합쳐짐).
  - **명시적 붙여넣기 및 브래킷 필터**:
    - `Ctrl+V`는 `read_text_from_clipboard()`를 읽어 `draft.insert_pasted(&text)`로 개행을 공백 치환한다(`Event::Paste(text)`도 동일 경로).
    - `LiveTerminal::enter()`의 `EnableBracketedPaste`로 Windows Terminal이 `ESC [ 2 0 0 ~` … `ESC [ 2 0 1 ~` 시퀀스를 보내는 경우, 제어 마커를 버리고 내부 `KeyCode::Enter`를 `' '`로 치환한다(실제 Windows Terminal 입력 시퀀스는 Phase 0에서 실측 검증).
- **비동기 전송 워커 (`Sending` 상태) 및 `<500ms` 종료 범위**:
  - `F2`/`Ctrl+S` 조건 검증(`active.is_none()`, `finalizing.is_empty()`, `sending.is_none()`, 초안 비어 있지 않음, 외부 대상 존재 및 자기 창 아님) 통과 시, TUI 스레드를 블로킹하지 않고 전용 스레드에서 `focus_target_window(target, &app_stop, Duration::from_millis(500))` → `inject_text_guarded_detailed(text, target, inject_opts, &app_stop, &trigger_held)`를 실행한다.
  - `sending.is_some()`인 동안 TUI 이벤트 루프는 20ms 간격으로 계속 돌며 중복 전송·편집·새 녹음 시작을 막는다.
  - `Ctrl+C` 종료: `rtt dictate --edit`가 `Ctrl+C` 이벤트를 수신한 시점부터(편집기가 포커스를 가진 상태, 포커스 전환 대기·수정키 해제 대기 포함) `app_stop.stop()`으로 전송 워커·활성 발화·핫키 스레드를 정리해 `<500ms` 내 종료한다(단, `focus_target_window`가 성공해 포커스가 대상 앱으로 넘어간 뒤에는 Windows 포커스 규칙상 키 입력이 대상 앱으로 전달된다).
  - 전송 성공 시 `draft.clear()` + `"Sent {chars} chars to {title}"`. 실패 시 **초안 보존**, `partial`이면 `"(partial text may have been typed; draft kept, Ctrl+Y to copy)"`, 아니면 `"(draft kept; Ctrl+Y to copy)"`를 표시한다.
- **클립보드 복사 (`Ctrl+Y`)**:
  - 초안이 비어 있으면 `"Draft is empty"`.
  - `copy_text_to_clipboard(trimmed)` 반환값 `bool`을 반드시 확인해 `true`면 `"Copied {chars} chars to clipboard"`, `false`면 `"[error] Could not copy to clipboard (draft kept; retry Ctrl+Y)"`를 표시하고 초안을 유지한다.
- **화면 구성 (3영역, 소형 창 대응)**:
  1. 헤더(1줄): `rtt dictate --edit | [listening / idle / finalizing / sending] | Hotkey: <key> | Target: <title 또는 clipboard (Ctrl+Y)>`
  2. 편집 본문: `DraftBuffer` + 커서 + 끝부분 흐린 색(DarkGray) `interim` 미리보기.
  3. 하단 상태/도움말(2줄): 마지막 상태 메시지 + `F2/Ctrl+S: Send  Ctrl+Y: Copy  Ctrl+V: Paste  Ctrl+W: Del word  Ctrl+U: Clear  Ctrl+C: Quit (Left Ctrl with rctrl)`.

## 7. Phase 0 실기 검증 항목 (구현 중 확인)

1. Windows Terminal에서 `rctrl`을 물리적으로 누른 상태에서 `SendInput(KEYEVENTF_UNICODE)` 영문(`A`)/한글(`한`) 입력 및 연속 발화 시 1차 Enter 대기가 정상 동작하는지 확인.
2. Windows Terminal(ConPTY) 및 `conhost`에서 `LiveTerminal::enter()` 활성화 상태로 다중 행 텍스트(`"line1\nline2\n"`)를 `Ctrl+V` / `Ctrl+Shift+V` / 우클릭 붙여넣기할 때 Crossterm이 수신하는 실제 이벤트 시퀀스 확인(브래킷 시퀀스 유무 및 `F2`/`Ctrl+S` 전송 키 분리 안전성 확인).
3. Windows Terminal에서 `foreground_top_hwnd()` 자기 창 제외 및 별도 대상 창으로의 `SetForegroundWindow` + `focus_hwnd` 복원 동작 확인.

## 8. 수정 파일 목록

1. `crates/rtt-stt/src/dictate.rs`, `crates/rtt-stt/src/lib.rs` — `DictationUpdate`, `transcribe_soniox_utterance_with_updates`, 증분 발행·CR/LF 조기 차단·공개 재수출.
2. `crates/rtt-runtime/src/dictate.rs` — `DictationUpdate` 재수출, `ActiveUtterance::start_streaming`, `cancel_token`, `has_early_failure` 보강, `PendingUtterance::is_finished`.
3. `crates/rtt-uicommon/src/inject.rs` — `TargetIdentity` `Hash`, `InjectDeliveryError { Cancelled { partial }, Failed { reason, partial } }`, `inject_text_stream_chunk`, `inject_enter_guarded`, `inject_text_guarded_detailed`, `foreground_top_hwnd`, `target_window_title`, `focus_target_window`.
4. `crates/rtt-uicommon/src/clipboard.rs` — `HWND_MESSAGE` 임시 소유 창을 사용한 `OpenClipboard`/`EmptyClipboard` 규격 보강.
5. `crates/rtt-tui/src/cli.rs` — `DictateMode`, `--live`/`--edit` 파싱·충돌 검증(`--live --hold` 수정키 조합, `--edit` `F2`/`Ctrl+S/Y/V/W/U`), `dictate_help_text()` 갱신.
6. `crates/rtt-tui/src/dictate.rs` — `DictateMode::Live` 스트리밍 FIFO 전달 워커, 단일 오류 출력, 대상별 `dirty_submit_targets` 부분 입력 보호, 인플레이스 TTY 미리보기, `DictateMode::Edit` 진입 분기.
7. `crates/rtt-tui/src/dictate_edit.rs` (신규) — `DraftBuffer`, 브래킷·`Ctrl+V` 붙여넣기 처리, 1회 확정 `self_top_hwnd` + 2슬롯 후보 보존, FIFO 발화 큐(`Pending` wait 후 드레인 / `Aborted` `Disconnected`까지 드레인), 비동기 전송 워커, `LiveTerminal` 기반 `--edit` 루프.
8. `crates/rtt-tui/src/lib.rs`, `README.md` — 모듈 선언 및 `--live`/`--edit` 동작·제약 문서화.

## 9. Added Guards & Left Out (`anti-defensive-build` §5)

### Added Guards

| Guard | 일반 사용 중 발동 조건 | 사용자 결과 |
|---|---|---|
| `DictateMode` enum, `--live`+`--edit` 동시 거부 | 두 옵션을 함께 지정할 때 | 시작 전 명확한 CLI 오류 |
| `--live --hold` 수정키 조합키 거부 | `--live --hold --hotkey ctrl+shift+f9` 실행 시 | 수정키 오동작·교착 대신 `rctrl`/단독 키 안내 |
| `--edit` 단축키(`F2`/`Ctrl+S/Y/V/W/U`) 핫키 충돌 거부 | `--edit --hotkey ctrl+y` 등 실행 시 | 편집/전송 단축키 선점 방지 및 대체 핫키 안내 |
| 시작 대상 잠금·배치별 대상/취소 재검증 | `--live` 중 창이나 입력 필드 변경·취소 시 | 오입력 즉시 중단, 마이크 종료, 다음 FIFO 계속 |
| 첫 공백 제거·CR/LF 조기 차단 | Soniox 확정 토큰에 선행 공백·개행 포함 시 | 어절 간격 유지, 의도치 않은 줄별 실행 방지 |
| `last_interim` 중복 제거·TTY 전용 표시 | `--live` 중 미확정 토큰 반복 수신 또는 리다이렉션 시 | 깜빡임 및 로그 오염 감소 |
| Enter의 `trigger_held`+수정키 해제 대기 | `--live --hold --submit` 1차 최종화 중 2차 `rctrl` 누를 때 | 2차 녹음 중 1차 Enter 조기 제출 차단(2차 입력은 FIFO 대기) |
| 부분 입력/취소·Enter 실패 추적 및 대상별 자동 Enter 중지 | 실패/취소/Enter 실패로 대상에 글자가 남았을 때 `--submit` 사용 시 | 깨진 이전 문장이 후속 발화와 함께 자동 제출되는 사고 방지(다른 정상 대상 유지, 재시작으로 복구) |
| 2회 관측 1회 확정 자기 창 제외·식별 전 2슬롯 후보·PID+`focus_hwnd` 검증 | `--edit`에서 마우스 전환 후 녹음, 지연된 최초 전송 키, 자기 창·닫힌 창·다른 필드 전송 시 | 기존 외부 대상 보존, 동일 관측값 확정+전송 금지, 오입력 차단 및 초안 보존 |
| `ShowWindowAsync` 최소화 복원·제한 폴링·비동기 전송 | 최소화 창 복원 또는 긴 본문 전송 중 `Ctrl+C`/중복 전송 시 | UI 멈춤 없이 수신 시점 기준 `<500ms` 종료 및 중복 전송 방지 |
| 비-TTY 거부·기존 뮤텍스·`LiveTerminal` 재사용 | 파이프 실행, 중복 실행, 패닉 시 | 터미널 손상·중복 인스턴스 방지 |
| `finalizing` FIFO·`wait()`/`Disconnected` 무유실 드레인·끝 추가 음성 삽입 | 연속 발화, 조기 실패, 앞 단어 수정 중 늦은 어절 도착 시 | 발화 순서 유지, 마지막 어절 무유실, 수정 중인 단어 보호 |
| 전송 키 `F2`/`Ctrl+S` 분리·녹음/최종화 중 전송 키 `Release` 래치·브래킷/`Ctrl+V` 정규화 | 말 끝나기 전 전송 키 길게 누름 또는 다중 행 붙여넣기(브래킷/비브래킷) 시 | 키 자동 반복에 의한 검토 생략 및 붙여넣기 오전송 원천 차단 |
| 빈 초안·대상 부재·`copy_text_to_clipboard` 실패 검사 | 빈 초안 전송, 외부 대상 없음, 클립보드 잠금 실패 시 | 거짓 `Copied` 표시 방지, 초안 보존 및 복구 안내 |
| 창 제목 128 UTF-16 단위 제한 | 긴 제목의 외부 창에서 녹음 시작 시 | 헤더 표시용으로만 잘라서 표시 |

### Left Out (의도적 제외)

- **미확정 텍스트의 대상 창 백스페이스 재작성**: 터미널/IME별 한글 자모 조합 깨짐을 피하기 위해 `--live`는 확정 어절만 추가하고, 수정이 필요하면 `--edit`을 사용한다.
- **실패 발화의 자동 재주입·자동 백스페이스 복구·1회성 자동 제출 재개**: 사용자가 대상 입력을 직접 확인하기 전에 깨진 문장이 합동 제출되지 않도록 자동 삭제/재시도/자동 해제를 하지 않는다.
- **0ms 버스트 휴리스틱 기반 단독 `Enter` 전송**: 비브래킷 붙여넣기와 정상 빠른 `Enter`를 구분할 수 없으므로 전송 키를 `F2`/`Ctrl+S`로 분리한다.
- **Win32 플로팅 오버레이 GUI 창**: 별도 GUI 의존성을 늘리지 않고 기존 `LiveTerminal`(`ratatui`)을 재사용한다.
- **`--edit` 내 멀티라인(개행 포함) 전송**: 기존 `KEYEVENTF_UNICODE` CR/LF 차단 정책을 유지하기 위해 붙여넣기 개행은 공백으로 정규화한다.
- **별도 `allow_newlines_as_space` 정책 플래그 / 중복 `live_failed` 상태**: 입력 경계 단일 규칙과 단일 오류 출력 주체로 단순화한다.

## 10. 테스트 및 검증 계획

1. **`rtt-stt/src/dictate.rs`**: `FinalDelta` 순서·공백 보존, `Interim` 갱신·중복 제거, trim 전 CR/LF 조기 차단(`WsConnectError::Transient` → `DictationError::Failed`), 번역 모드 `Interim`/`FinalDelta` 분리 및 `original+none` 최종 실패 유지.
2. **`rtt-uicommon/src/inject.rs`**: `inject_text_stream_chunk` 발화별 취소·배치 1 이후 취소 시 `Cancelled { partial: true }`·부분 `SendInput` `Failed { partial: true }`, `inject_enter_guarded`의 `trigger_held` 대기·대상 변경 중단·`0/2` 및 `1/2` 실패 구분, `focus_target_window`의 닫힌/PID 불일치 HWND 거부·`focus_hwnd` 불일치 거부·취소 즉시 반환.
3. **`rtt-tui/src/cli.rs`**: `--live`, `--edit`, `--live --hold`(`rctrl`/`pause` 허용), `--live --edit` 거부, `--live --hold --hotkey ctrl+shift+f9` 거부, `--edit --hotkey f2/ctrl+s/y/v/w/u` 거부, `dictate_help_text()` 80컬럼 및 영문 전용 검증.
4. **`rtt-tui/src/dictate.rs`**: 가짜 채널·주입기로 `--live` 단독 실행(Enter 0회), B1(1차 Enter `trigger_held` 대기 중 2차 FIFO 대기), B2(배치 1 후 취소 `Cancelled { partial: true }`·본문 후 Enter `0/2` 실패·`original+none` 실패 모두 대상별 `dirty_submit_targets` 등록, `A 실패→B 스킵→C 스킵` 및 `T1 실패→T2 정상→T1 스킵` 유지, 단일 오류 출력, `app_stop` `<500ms` 종료) 검증.
5. **`rtt-tui/src/dictate_edit.rs`**: `DraftBuffer` 한글/이모지/커서/편집/붙여넣기 개행 치환 및 끝 추가 음성 삽입(앞 단어 커서 보존), 가짜 채널로 B3(외부 A 녹음→마우스 전환 편집기 녹음→지연된 최초 `F2`에서 A 오인·E 오주입 차단·2회 관측 확정 후 A 보존·확정 후 `self_top_hwnd` 불변·자기 창/미식별 거부·초안 보존), B4(`A1→A2→B1→B2` 순서, `Pending` `wait()` 후 드레인 및 `Aborted` `Empty` 유지 후 `Disconnected`까지 무유실 드레인), B5(녹음/최종화 중 `F2`/`Ctrl+S` 길게 누름 반복 `Press` 차단 및 `Release` 후 재입력 전송 허용·비동기 전송 중 중복 전송 차단·수신 시점 기준 `Ctrl+C` `<500ms` 종료·유휴 단독 `Enter` 및 브래킷/`Ctrl+V` 붙여넣기 미전송), B6(`copy_text_to_clipboard == false` 시 오류 표시 및 초안 유지) 검증.
6. **전체 게이트**: `scripts/check.ps1` (`ALL CHECKS PASSED`), Phase 0 실기 확인, Codex 독립 코드 검수 통과.
