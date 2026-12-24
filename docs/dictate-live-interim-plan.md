# `rtt dictate --live` 실시간 미확정 타이핑 + Backspace 교정 구현 계획서 (v3)

## 1. 목표 및 규모 (`anti-defensive-build`)

- **Goal**: `rtt dictate --live` (`--hold` 포함)에서 말하는 도중 Soniox **미확정(`is_final: false`) 토큰까지 현재 포커스된 대상 입력창에 바로 타이핑**하고, Soniox가 문장을 보정·확정할 때 공통 접두어(common prefix) 이후 바뀐 꼬리만 최소한의 `VK_BACK`으로 지우고 덮어쓰도록 개선한다. 사용자는 기존과 동일하게 **`rctrl` 하나만 눌렀다 떼는 방식**으로 입력창에서 실시간 입력을 보면서 받아쓸 수 있다.
- **기존 모드 유지**:
  - 기본 일괄 모드(`rtt dictate` / `rtt dictate --hold`): 무변경(`VK_BACK` 미사용, 해제 후 확정본 일괄 입력).
  - 편집 버퍼 모드(`rtt dictate --edit`): 사용자 동작·endpoint 지연 무변경(내부 `DictationUpdate` 구조체 매핑만 맞춤).
  - 회의 자막(`rtt`, `SonioxProtocolState::init`): 무변경.
- **Core budget**:
  - `Core: emit atomic DictationUpdate { final_delta, interim, interim_is_source_fallback, is_final_packet } and opt-in max_endpoint_delay_ms in rtt-stt (~35 lines), add VK_BACK + unicode inject_live_revision reusing deliver_batch_with in rtt-uicommon (~45 lines), and add LiveDraftTracker common-prefix diff + queue coalescing + post-wait reconciliation in rtt-tui --live (~95 lines); about 175 lines total.`
  - 목표 순 제품 코드(테스트 제외): **175–265줄** (3배 중단선: **525줄**).
  - 신규 외부 크레이트: **0건**.
  - 신규 `Cargo.toml` Windows feature: **0건** (`VK_BACK`은 기존 `Win32_UI_Input_KeyboardAndMouse`에 이미 포함).
- **Don't**: 새 CLI 플래그 추가 금지(`--live` 자체를 업그레이드); 오류/취소/포커스 변경 후 자동 `VK_BACK` 정리 금지; 확정 텍스트 전체 문자열 중복 보관(`locked_final: String`) 금지; `--edit`/일괄/회의 자막에 `max_endpoint_delay_ms` 공통 적용 금지; `wait()` 검증 전 종료 백스페이스 실행 금지; 조합·복합 문자에 대한 추측성 `VK_BACK` 금지.

## 2. 원자적 스트리밍 업데이트 및 `--live` 전용 Soniox 지연 설정 (`crates/rtt-stt`)

### 2.1 원자적 `DictationUpdate` 구조체 (`crates/rtt-stt/src/dictate.rs`)

기존 `enum DictationUpdate { FinalDelta(String), Interim(String) }`는 한 Soniox JSON 응답에서 `FinalDelta`와 `Interim`을 두 번 나누어 발행해 워커 스케줄링에 따라 중복 타이핑이나 깜빡임을 유발할 수 있다. 한 Soniox 메시지의 변화는 단일 원자적 구조체로 발행한다:

```rust
/// Atomic transcript state delta emitted per Soniox message during streaming dictation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DictationUpdate {
    /// Newly finalized text since the previous update (verbatim Soniox spacing).
    pub final_delta: String,
    /// Full current non-final tail after `final_delta` (empty when cleared).
    pub interim: String,
    /// `true` when `interim` is source-language fallback before translation arrives (`--to`).
    pub interim_is_source_fallback: bool,
    /// `true` on the terminal `"finished": true` server packet; `--live` defers applying it
    /// until `PendingUtterance::wait()` confirms clean capture and translation verification.
    pub is_final_packet: bool,
}
```

- `DictationAccumulator::emit_updates`:
  - `final_delta`가 비어 있지 않으면 trim 전에 `\r`/`\n`을 검사해 포함 시 즉시 `Err(WsConnectError::Transient("Transcribed text contains line breaks; skipped injection"))`를 반환한다(기존 계약 유지).
  - `msg["finished"] == true`이면 `is_final_packet = true`, `interim = String::new()`, `interim_is_source_fallback = false`로 설정한다.
  - `final_delta`가 비어 있지 않거나 `(interim, interim_is_source_fallback)`이 직전 전송값과 달라졌거나 `is_final_packet == true`일 때 `DictationUpdate` 1건을 발행한다.
  - `final_delta`를 발행하면 `self.final_emitted_len = self.final_out.len()`을 갱신한다.
- **`--to <code>` 번역 모드 분리**:
  - `msg_interim`이 비어 있고 `original_interim`만 있으면 `interim = original_interim`, `interim_is_source_fallback = true`로 발행한다.
  - `--edit`는 `interim_is_source_fallback` 여부와 무관하게 흐린 미리보기로 표시한다(기존 UX 유지).
  - `--live`는 `interim_is_source_fallback == true`인 원문 미확정 텍스트를 대상 창에 타이핑하지 않고(`stderr` 미리보기만 표시) 목표 언어 `translation`/`none` 미확정·확정 토큰만 대상 창에 입력한다. (`none` 토큰이 먼저 입력된 뒤 번역 누락 `original+none`으로 실패하면 §4.2 B2 규칙에 따라 자동 백스페이스 없이 해당 대상을 `dirty_submit_targets`에 등록한다.)

### 2.2 `--live` 전용 `max_endpoint_delay_ms: Some(500)` (`crates/rtt-stt/src/dictate.rs`)

- `DictationOptions`에 `pub max_endpoint_delay_ms: Option<u32>` 추가(`Default`는 `None`, `load_dictate_options`도 `None`).
- `run_utterance_session`에서 `if let Some(ms) = options.max_endpoint_delay_ms { init["max_endpoint_delay_ms"] = json!(ms); }`로 설정한다(Soniox `stt-rt-v6` 공식 허용 범위 500–3000ms, 발화 종료 후 endpoint 지연 상한).
- **`--live` 모드(`crates/rtt-tui/src/dictate.rs`)에서만 `stt_options.max_endpoint_delay_ms = Some(500)`을 지정**한다. 회의 자막(`SonioxProtocolState::init`), 기본 일괄 모드(`Batch`), 편집 모드(`--edit`)는 모두 `None`으로 기존 동작을 그대로 유지한다.

## 3. Win32 `VK_BACK` + Unicode 수정 주입 (`crates/rtt-uicommon/src/inject.rs`)

기존 `inject_text`, `inject_text_guarded`, `inject_text_guarded_detailed`, `inject_enter_guarded` 시그니처와 동작은 유지하고, `inject_text_stream_chunk`는 아래 함수에 위임한다.

- `pub fn build_backspace_batches(count: usize, chunk_chars: usize) -> Vec<Vec<INPUT>>`:
  - `vk_input(VK_BACK, KEYBD_EVENT_FLAGS(0))` + `vk_input(VK_BACK, KEYEVENTF_KEYUP)` 쌍을 배치당 최대 `chunk_chars` (`DEFAULT_UNICODE_CHUNK_CHARS = 32`)개로 분할한다.
- `pub fn inject_live_revision(backspaces: usize, text: &str, target: TargetIdentity, app_stop: &StopToken, utterance_stop: &StopToken) -> Result<(), InjectDeliveryError>` (테스트용 내부 `inject_live_revision_with` 포함):
  1. **CR/LF 선행 거부**: `text.contains('\r') || text.contains('\n')`이면 `VK_BACK`을 단 1개도 보내기 전에 즉시 `Err(InjectDeliveryError::Failed { reason: ..., partial: false })`를 반환한다.
  2. `backspaces == 0 && text.is_empty()`이면 즉시 `Ok(())`.
  3. `batches = build_backspace_batches(backspaces, DEFAULT_UNICODE_CHUNK_CHARS)` 뒤에 `build_unicode_batches(text, DEFAULT_UNICODE_CHUNK_CHARS)`를 이어 붙인다.
  4. **기존 `deliver_batch_with` (`inject.rs:298–320`)를 그대로 재사용**한다:
     - 매 배치 전 `app_stop`·`utterance_stop`·`any_modifier_held()`(`trigger_held = None`)·`TargetIdentity::capture() == Ok(target)` 재검증.
     - 배치 간 `CHUNK_PACING_DELAY` (10ms) 페이싱.
     - `any_sent`를 백스페이스 배치와 유니코드 배치 전체에 걸쳐 공유 추적하므로, 백스페이스 일부만 전송된 뒤 포커스 변경·취소·부분 `SendInput` 실패가 나도 `partial: true`를 보고하고 재시도하지 않는다.
- `inject_text_stream_chunk(text, target, app_stop, utterance_stop)`는 `inject_live_revision(0, text, target, app_stop, utterance_stop)`로 위임한다.

## 4. `--live` 실시간 차분 엔진 및 안전 계약 (`crates/rtt-tui/src/dictate.rs`)

### 4.1 순수 상태 머신 `LiveDraftTracker`

발화 1건의 대상 창 타이핑 상태를 순수 Rust 구조체로 관리한다(확정 전체 문자열을 중복 보관하지 않고 확정 문자 수만 유지):

- 필드:
  - `locked_final_chars: usize` — 이 발화에서 이미 확정·잠금된 문자 수(절대 `VK_BACK` 대상에 포함되지 않음).
  - `typed_tail: String` — 대상 창에서 확정 구간 바로 뒤에 현재 써져 있는 미확정 꼬리(항상 `is_safe_interim_char`만 포함).
  - `final_ends_with_combinable_jamo: bool` — 확정 구간이 한글 초성 조합 자모(`U+1100..=U+115F`, `U+A960..=U+A97C`)로 끝난 직후라면 다음 확정 델타가 올 때까지 미확정 선행 타이핑을 보류해 UAX #29 GB6(`ᄀ`+`가` 단일 grapheme 결합) 경계 오삭제를 차단한다.
- **검증된 독립 삭제 허용 목록 `is_safe_interim_char(ch: char) -> bool` / `safe_interim_prefix(s: &str) -> &str`**:
  - `unicode-width` 기반 판별은 `ｶﾞ`(`U+FF76 U+FF9E`)처럼 폭이 1이면서 1개의 grapheme으로 합쳐지는 문자를 거르지 못한다.
  - 따라서 미확정 선행 타이핑은 **UAX #29 기준 서로 결합해 다중 코드포인트 grapheme을 만들지 않고 `len_utf16() == 1`인 명시적 허용 범위**로만 제한한다:
    - 인쇄 가능 ASCII: `' '..='~'` (`U+0020..=U+007E`)
    - 완성형 한글 음절: `'\u{AC00}'..='\u{D7A3}'` (`가`..`힣`)
    - 전각 히라가나·가타카나·한자: `'\u{3041}'..='\u{3096}' | '\u{30A1}'..='\u{30FA}' | '\u{4E00}'..='\u{9FFF}'`
  - 위 범위 밖 문자(반각 가타카나·탁점 `ｶﾞ`, 한글 조합 자모 `U+1100..=U+11FF`, 결합 악센트, 이모지·서로게이트, ZWJ, 탭, NBSP, 제어 문자·`\r`/`\n`)가 나타나면 그 지점부터 미확정 선행 타이핑을 멈추고 `is_final: true` 확정 시점에 한 번만 주입한다(CR/LF는 확정 시 거부).
- **차분 계획 및 상태 커밋 (`plan_revision` / `commit_revision`)**:
  1. `new_final`: `self.locked_final_chars == 0`이면 `final_delta.trim_start()`, 아니면 `final_delta` 원문 유지.
  2. `raw_interim`: `is_source_fallback`이거나 (현재 `new_final` 반영 후 확정 구간 끝이 한글 초성 조합 자모인 경우) `""`, 아니면 `safe_interim_prefix(interim)`.
  3. `new_interim`: `self.locked_final_chars == 0 && new_final.is_empty()`이면 `raw_interim.trim_start()`, 아니면 `raw_interim` 원문 유지.
  4. `desired = format!("{new_final}{new_interim}")`.
  5. `self.typed_tail`과 `desired`의 최장 공통 `char` 접두어 바이트 길이 `common_bytes` 계산:
     - `backspaces = self.typed_tail[common_bytes..].chars().count()` (불변량: `<= self.typed_tail.chars().count()`).
     - `append = desired[common_bytes..].to_string()`.
  6. **0-이벤트 승격 커밋 규칙**: `backspaces == 0 && append.is_empty()`인 경우(예: 미확정 `"안녕"`이 그대로 확정 `"안녕"`으로 승격)에는 `SendInput`을 호출하지 않더라도 **반드시 `commit_revision`으로 `locked_final_chars += new_final.chars().count()`와 `typed_tail = new_interim`을 갱신**해 확정 어절을 즉시 잠근다.
  7. `backspaces > 0 || !append.is_empty()`일 때는 `inject_live_revision`이 `Ok(())`를 반환한 뒤에만 `commit_revision`을 수행한다.
- **실제 동작 전제와 한계(과장 금지)**:
  - Phase 0 실기 검증 대상은 Windows Terminal/PowerShell 및 Codex·Claude Code 입력창의 영문·한글 IME다.
  - `SendInput`은 대상 앱의 실제 커서 이동, 길이 제한(`maxlength`)으로 인한 입력 무시, 자동완성·괄호 자동닫기, 동일 HWND 내부 탭·분할 팬 전환을 감지할 수 없다. 따라서 `--live` 녹음 중에는 커서를 옮기거나 같은 터미널 창 안에서 탭·팬을 전환하지 않아야 하며, 길이 제한·자동완성이 강한 입력창에서는 기본 일괄 모드(`rtt dictate --hold`)나 `--edit`을 사용한다.

### 4.2 큐 병합, `wait()` 이후 종료 정산, 누적 입력 이력 (`ever_typed`)

- **발화 단위 누적 플래그 `ever_typed: bool`**:
  - 초기값 `false`. 발화 도중 `inject_live_revision`이 1회라도 `Ok(())`(실제 `backspaces > 0 || !append.is_empty()` 전송)하거나 `Err(Failed { partial: true } | Cancelled { partial: true })`를 반환하면 **`ever_typed = true`로 고정하며 발화가 끝날 때까지 절대 `false`로 되돌리지 않는다.**
- **실시간 드레인 & 큐 병합 (`updates_rx`)**:
  - `recv_timeout(EVENT_POLL)`로 1건을 받은 뒤 `try_recv()`로 대기 중인 후속 업데이트를 모두 비차단 병합한다:
    - `batch_final_delta`에 모든 `final_delta`를 순서대로 이어 붙이고, 가장 최신 `(interim, interim_is_source_fallback)`만 유지한다.
    - 병합 도중 `u.is_final_packet == true`를 만나거나 `TryRecvError::Disconnected`가 발생하면, **이 묶음을 즉시 주입·삭제하지 않고 `deferred_final_delta = batch_final_delta`로 보류한 채 델타 루프를 빠져나와 `end_rx` → `pending.wait()` 검증으로 넘어간다.** (마지막 `Disconnected` 직전 수집한 묶음도 유실하지 않으면서, `wait()` 실패 전에 자동 `VK_BACK`이나 지연 확정 텍스트가 실행되는 것을 원천 차단!)
    - 아직 스트림이 진행 중(`!saw_final_packet && !disconnected`)이면 병합된 `(batch_final_delta, latest_interim, latest_fallback)`으로 `plan_revision` → 필요 시 `inject_live_revision` → `commit_revision`을 1회 수행하고, `stderr` TTY 미리보기를 갱신한다.
- **종료 검증(`end_rx` / `pending.wait()`) 및 `wait()` 이후 단일 정산**:
  - `Cancelled`, `EarlyFailed`, 또는 `Finished(pending)`에서 `pending.wait()`가 `Err(...)`(마이크 손실, `original+none` 번역 누락, WS 조기 종료, CR/LF)를 반환하면:
    - `deferred_final_delta`를 폐기하고 **추가 `VK_BACK`을 0회** 수행한다.
    - `ever_typed`가 `true`이면 부분 입력 안내를 출력하고 `opts.submit`일 때 `dirty_submit_targets.insert(job.target)`를 등록한다.
  - `Finished(pending)`에서 `pending.wait()`가 `Ok(res)`를 반환하면:
    - `deferred_final_delta`가 비어 있지 않거나 `!tracker.typed_tail.is_empty()`이면 이때 비로소 **단 1회의 종료 정산** `plan_revision(&deferred_final_delta, "", false)`을 실행한다(`res.text.trim()`과 비교해 확정본의 후행 공백·NBSP·탭을 역삭제하지 않는다).
    - 정산 `inject_live_revision`이 실패/취소되면 `ever_typed |= partial;` → 추가 정리 0회, 오류/취소 출력, **`opts.submit && ever_typed`일 때만** `dirty_submit_targets.insert(job.target)` 등록 후 다음 FIFO로 진행(최초 보류 확정 델타가 주입 직전 포커스 변경으로 `partial: false` 실패한 경우에는 불필요하게 dirty 등록하지 않으며, 이미 미확정 글자가 입력됐던 경우 `ever_typed == true`로 정상 보호).
    - 정산이 성공(또는 불필요)한 뒤:
      - `tracker.locked_final_chars == 0` (소음 후 빈 확정으로 미확정 꼬리가 깔끔히 지워진 경우 포함): `[empty]` 출력, Enter 0회, **신규 dirty 등록 없음(단, 기존에 이미 dirty였던 대상은 해제하지 않음)**.
      - `tracker.locked_final_chars > 0`:
        - `!opts.submit` → `println!("[sent {chars} chars | {secs:.1}s]")` (Enter 0회).
        - `opts.submit && dirty_submit_targets.contains(&job.target)` → Enter 생략, 기존 일시 중지 안내 출력.
        - `opts.submit && !dirty_submit_targets.contains(&job.target)` → 기존 `inject_enter_guarded` 호출(OS 수정키 + `trigger_held` 해제 대기, 실패/취소 시 `dirty_submit_targets.insert(job.target)`).

## 5. `dictate_edit.rs`, `cli.rs`, `dictate.rs` 배너, `README.md` 정합성

- `crates/rtt-tui/src/dictate_edit.rs`: `Transcript::drain_into`와 테스트 생성자(`dictate_edit.rs:1002, 1076, 1791`)를 새 원자적 `DictationUpdate` 구조체에 맞춰 갱신(사용자 동작 무변경).
- `crates/rtt-tui/src/dictate.rs`: 시작 배너(`dictate.rs:324`)를 실시간 미확정 타이핑 + 녹음 중 커서/탭 유지 안내로 갱신.
- `crates/rtt-tui/src/cli.rs`: `dictate_help_text()`의 `--live` 설명을 `"Type live speech at the cursor while you speak"`로, 탭 전환 경고를 `"Do not switch tabs in the same terminal window while using --live or --submit."`(80컬럼 이하, 영문 전용)로 갱신.
- `README.md`: `--live` 섹션에 미확정 실시간 타이핑 + 최소 `VK_BACK` 교정, 커서·동일 창 탭/팬 유지 조건, 길이 제한·자동완성 입력창에서의 한계(대안: 기본 일괄 모드 또는 `--edit`)를 간결하게 문서화.

## 6. Phase 0 실기 검증 항목 (구현 전/직후 격리 검증)

사용자 실행 중인 터미널·`rtt.exe`를 건드리지 않는 격리 창으로 아래 6가지를 실측 확인한다:
1. **영문 IME (`imeMode=0`)**: `KEYEVENTF_UNICODE("안녕하세요 코드")` → `VK_BACK × 2` → `KEYEVENTF_UNICODE("코드를 수정")` 결과가 정확히 `"안녕하세요 코드를 수정"`인지 검증.
2. **한글 IME (`imeMode=1`)**: 동일 시퀀스로 `VK_BACK` 1회가 완성형 한글 1음절을 통째로 삭제하는지(자모 분해 오작동 없음) 검증.
3. **배치 경계 백스페이스**: 40자(한글+영문 혼합, 32자 배치 경계 초과) `VK_BACK` 후 재입력이 Win32 큐 드롭 없이 일치하는지 검증.
4. **실제 `rctrl` 홀드 중 교정**: 영문·한글 IME에서 `rctrl`을 누르고 있는 동안 해제 전 첫 입력과 `VK_BACK` 교정이 즉시 반영되며 `Ctrl+Backspace`로 오인되지 않는지 확인.
5. **기존 입력 보존**: 앞뒤에 식별 문구를 둔 상태에서 Windows Terminal/PowerShell과 실제 Codex·Claude Code 입력창의 반복 교정, 빈 확정 정산, 동일 창 탭·팬 전환 동작을 확인.
6. **Soniox 종단 지연 실측 (`max_endpoint_delay_ms: 500`)**: 연속 발화에서 첫 interim 도착, 대상 입력창 첫 입력 시점, 후속 갱신 간격, `rctrl` 해제 후 정산 완료까지 실제 지연을 측정(비밀키 미출력).

## 7. 수정 파일 목록

1. `crates/rtt-stt/src/dictate.rs` — `DictationUpdate` 원자적 구조체(`is_final_packet`, `interim_is_source_fallback`), `DictationOptions::max_endpoint_delay_ms`, 단위 테스트 갱신·추가.
2. `crates/rtt-runtime/src/dictate.rs` — `load_dictate_options`의 `DictationOptions` 리터럴에 `max_endpoint_delay_ms: None` 추가.
3. `crates/rtt-uicommon/src/inject.rs` — `build_backspace_batches`, `inject_live_revision` / `inject_live_revision_with`(`deliver_batch_with` 재사용), `inject_text_stream_chunk` 위임, 단위 테스트 추가.
4. `crates/rtt-tui/src/dictate.rs` — `LiveDraftTracker`(`locked_final_chars: usize` + `typed_tail: String` + `final_ends_with_combinable_jamo: bool`), `is_safe_interim_char`, 큐 병합, `wait()` 이후 종료 정산, 누적 `ever_typed`, 배너 갱신, 기존(`888–1032`) 단계별 송신 테스트 보강 및 신규 단위 테스트 추가.
5. `crates/rtt-tui/src/dictate_edit.rs` — `Transcript::drain_into` 및 테스트 생성자(`1002, 1076, 1791`) 갱신.
6. `crates/rtt-tui/src/cli.rs`, `README.md` — `--live` 도움말·탭 전환 경고 확대 및 문서 갱신.

## 8. Added Guards & Left Out (`anti-defensive-build` §5)

### Added Guards

| Guard | 일반 사용 중 발동 조건 | 사용자 결과 |
|---|---|---|
| `is_safe_interim_char` 명시적 허용 범위 (ASCII·완성형 한글·전각 가나/한자) + 확정 말미 초성 자모 경계 보류 | 미확정 텍스트에 `ｶﾞ`·결합 문자·이모지·탭·제어 문자 포함 시, 또는 확정 말미 초성 `ᄀ` 직후 미확정 `가` 도달 시 | 앱별 다중 단위 삭제로 앞 글자가 지워지는 사고 방지(확정 시 안전 입력) |
| `typed_tail` 상한 + `locked_final_chars` 잠금(0-이벤트 승격 커밋 포함) | Soniox가 앞 어절을 크게 수정하거나 확정 승격할 때 | 확정 어절과 발화 이전 사용자 텍스트를 계산상 침범하지 않음 |
| `inject_live_revision` CR/LF 선행 거부 + 32단위·10ms 배치 + 공유 `any_sent` | 교체 텍스트에 `\r`/`\n` 포함, 장문 교정, 배치 중 포커스 변경/실패 시 | 기존 텍스트 삭제 전 개행 차단, 부분 삭제·입력 정확 보고 및 무재시도 |
| `interim_is_source_fallback` 대상 입력 스킵 (`--to`) | `--live --to en` 중 번역 도착 전 원문 미확정 수신 시 | 한글이 찍혔다 영어로 통째로 지워지는 깜빡임 방지 |
| 원자적 `DictationUpdate` + `try_recv` 병합 | 어절 확정과 미확정 갱신이 동시에 오거나 연속 도착 시 | 중복 타이핑·불필요한 Backspace 깜빡임 제거 |
| `is_final_packet` / `Disconnected` 보류 → `wait()` 이후 단일 정산 | 소음 빈 확정, 마이크 손실, `original+none` 번역 실패 시 | 실패 발화의 조기 Backspace 차단, 정상 빈 발화만 깔끔히 정산 후 `[empty]` |
| 발화 단위 누적 `ever_typed` + 오류 시 무정리 + `opts.submit && ever_typed` 조건부 dirty 등록 | 미확정/부분 입력 이후 실패/취소/정산 실패 시(실제 입력 이력 없는 최초 주입 실패는 제외) | 다른 창 삭제 방지, 깨진 잔여 문장 자동 Enter 차단, 정상 다음 발화 자동 제출 유지 |
| `--live` 전용 `max_endpoint_delay_ms: Some(500)` | `--live` 사용 중 짧은 휴지 발생 시 | `--edit`·일괄·회의 자막을 건드리지 않고 `--live` endpoint 지연 상한 단축 |
| Enter의 `trigger_held` 대기 (기존 B1 유지) | `--live --hold --submit` 연속 발화 시 | 2차 홀드 중 1차 Enter 조기 제출 차단 |

### Left Out (의도적 제외)

- **별도 `--interim` / `--final-only` CLI 플래그**: `--live` 자체가 실시간 입력 모드이며 일괄 안전 전달은 기본 모드(`rtt dictate --hold`), 사전 편집은 `--edit`이 담당한다.
- **`locked_final: String` 전체 문자열 보관**: 확정 여부와 최종 문자 수만 필요하므로 `locked_final_chars: usize`로 대체한다.
- **`max_endpoint_delay_ms` 공통 적용**: `--edit`·일괄·회의 자막의 기존 확정 타이밍을 바꾸지 않도록 `--live` 전용으로만 적용한다.
- **Win32 플로팅 HUD 오버레이 창**: 사용자가 별도 창 없는 커서 직접 타이핑을 선택했으므로 제외한다.
- **오류·포커스 변경 후 자동 복구 백스페이스**: 다른 창이나 사용자의 수동 편집을 훼손할 수 있어 제외한다.

## 9. 테스트 및 검증 계획

1. **`rtt-stt/src/dictate.rs`**:
   - 확정+미확정 동시 도착 시 단일 원자적 `DictationUpdate` 1건 발행, `finished: true` 패킷의 `is_final_packet: true` 표기 검증.
   - 번역 모드 원문 폴백(`interim_is_source_fallback: true`) vs 번역 미확정(`false`) 구분 및 플래그 변화 시 중복 제거 해제 검증.
   - `DictationOptions::max_endpoint_delay_ms == Some(500)`일 때만 init JSON에 포함되고 `None`(`--edit`/Batch)일 때는 미포함 검증.
2. **`rtt-uicommon/src/inject.rs`**:
   - `build_backspace_batches` 32자 경계 분할 검증.
   - `inject_live_revision_with`: CR/LF 포함 시 백스페이스 0회 거부, 백스페이스 배치 중 취소/부분 실패 `partial: true`, 백스페이스 성공 후 유니코드 실패 `partial: true`, 대상 변경·발화 취소 즉시 중단 검증.
3. **`rtt-tui/src/dictate.rs`**:
   - `LiveDraftTracker`: 한글/영문 누적(0 백스페이스), 어절 교정(최소 백스페이스), 0-이벤트 미확정→확정 승격 시 `locked_final_chars` 잠금, 선행 공백 제거 후 후속 공백 보존, `is_safe_interim_char`가 `ｶﾞ`·결합 문자·이모지·탭·NBSP·CR/LF를 보류하고 확정 시 안전 전달하는지 및 확정 말미 초성 `ᄀ` 직후 미확정 `가`(UAX #29 GB6) 보류 검증.
   - `--live` 전달 루프: 큐 병합(3건 연속 도착 시 1회 차분), `Disconnected` 직전 묶음 보류 후 `wait()` 성공 시 반영, `finished: true` 수신 후 `wait()` 실패(마이크 손실·`original+none`) 시 백스페이스 0회 + 누적 `ever_typed` 기반 `dirty_submit_targets` 등록, 정상 빈 확정 정산 성공 시 `[empty]`·Enter 0회·신규 dirty 미등록·기존 dirty 유지, 최초 보류 델타 정산이 `partial: false` 실패 시 dirty 미등록 vs 미확정 입력 후 정산 실패 시 dirty 등록, `--to` 원문 폴백 스킵, 기존 `888–1032` 실패 시점 테스트를 단계별 송신으로 유지, 기존 B1/B2 회귀 통과.
4. **`rtt-tui/src/cli.rs` & `dictate_edit.rs`**:
   - `dictate_help_text()` 80컬럼·영문 전용 및 `--live` 탭 전환 경고 검증, `dictate_edit` 기존 26개 테스트 전원 통과.
5. **전체 게이트**: Phase 0 실기 6개 항목 → `scripts/check.ps1` (`ALL CHECKS PASSED`) → Codex 독립 코드 검수 통과.
