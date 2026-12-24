# `rtt dictate` 상주형 컨트롤 TUI·동시 입력·온점 개선 구현 계획서 (v4)

## 1. 목표, 규모 및 거버넌스 (`anti-defensive-build`)

- **Goal**:
  1. `rtt dictate`의 Soniox 자동 엔드포인트 감지를 비활성화해 발화 중간 짧은 쉼에서 강제 `<end>` 엔드포인트와 조기 확정이 발생하지 않도록 개선하고,
  2. `rtt dictate` 기본 실행(비-`--edit`)을 상주형 Ratatui 컨트롤 TUI로 업그레이드하여 **로컬 PC 핫키(`rctrl`/`--hold`/`--hotkey`)와 폰 리모컨(`--remote`)이 동시에 대기**하도록 하며,
  3. 실행 중 재시작 없이 `Mode(Live/Batch)`, `Trigger(Hold/Toggle)`, `Remote(On/Off + QR 표시/숨김)`, `Translate(Off/언어)`, `Auto-Enter(Manual/Auto)`를 원키로 전환하고,
  4. TUI에서 변경한 설정을 `<data_dir>/dictate.json`에 영속 저장해 다음 실행 시 기본값으로 복원(CLI 플래그는 일회성 오버라이드)한다.
- **기준 브랜치**: `main` (`eb45c3e`, `v0.17.0`)에서 분기한 작업 브랜치(`rtt/dictate-no-endpoint`에 §2 변경이 이미 반영되어 있음).
- **기존 계약 유지**:
  - 신규 직접 Cargo 의존성 **0개**, 신규 `unsafe` 코드 **0줄**.
  - `rtt-tui` 워크스페이스 의존성 경계(`scripts/check-deps.mjs`) 무변경 (`rtt-core`, `rtt-runtime`, `rtt-session-core`, `rtt-uicommon`).
  - `rtt-uicommon` 무변경 (`HotkeyHandle::start_hold_checked`, `inject_text_guarded_detailed`, `inject_live_revision`, `inject_enter_guarded`, `foreground_top_hwnd` 그대로 재사용).
  - `remote-web/` 및 원격 와이어 프로토콜(`RemoteClientMsg`/`RemoteServerMsg` v1) 무변경.
  - 회의 자막(`rtt`)의 `SonioxProtocolState::init` (`enable_endpoint_detection: true`), `tui.json`, `config.json`, `usage.json` 스키마 무변경.
  - `rtt dictate --edit`는 기존 전용 초안 편집기로 그대로 유지하며 `dictate.json`을 읽거나 쓰지 않는다(CLI 플래그 전용 유지).
  - 사용자 대면 문자열·도움말·`README.md`는 영문 전용(`scripts/check-hangul.mjs`), CLI 도움말(`dictate_help_text()`)의 모든 줄은 80컬럼 이하를 유지한다.
  - 페어링 URL과 QR 코드는 대화형 터미널(`LiveTerminal`)에만 표시하며, 파일·파이프·`dictate.json`·로그에 절대 기록하지 않는다.
- **Core budget**:
  - `Core: Soniox endpoint disable for dictate (~10 lines touched), dictate.json load/save in rtt-store + rtt-runtime re-export (~95 lines), CLI flag relaxation & help update (~45 lines), unified local+remote FIFO delivery & mutual-exclusion control (~180 lines), and resident Ratatui Control TUI + async remote lifecycle + key handling (~230 lines); about 560 lines core.`
  - 3배 중단선: **1,680줄**(`560 × 3`), 자체 목표 상한: 제품 코드 추가분 **1,440줄 이내**(테스트 제외). 삭제량으로 신규 구현 규모가 가려지지 않도록 최종 보고 및 검수에서 제품 코드 **추가 / 삭제 / 순증**을 각각 별도 집계한다.
- **Don't**:
  - `--edit`를 컨트롤 TUI 내부 모드로 병합하거나 `--edit`에서 `dictate.json`을 읽지 않는다.
  - `--no-live`, `--no-hold`, `--no-remote`, `--no-submit`, `--batch` 같은 신규 부정 CLI 플래그를 추가하지 않는다(TUI에서 1키 전환).
  - `hotkey`를 `dictate.json`에 저장하거나 TUI에서 핫키를 재바인딩하는 팝업을 만들지 않는다(`--hotkey`는 CLI 전용 유지).
  - 정규식/휴리스틱 기반 온점 후처리(숫자·파일명·다문장 훼손 위험)를 추가하지 않는다.
  - `tui.json`에 `dictate` 설정을 섞지 않는다(`rtt`와 동시 쓰기 경합 회피).
  - `remote-web/`을 수정하거나 새 원격 프로토콜 필드를 추가하지 않는다.
  - 기존 테스트를 삭제·완화하지 않는다(정책이 바뀐 CLI 조합만 허용 단언으로 갱신).

---

## 2. Soniox 자동 엔드포인트 비활성화 (`rtt-stt` + `rtt-runtime` + `rtt-tui`)

`rtt/dictate-no-endpoint` 작업 트리에 이미 적용·검증된 변경을 정식 반영한다.

- `crates/rtt-stt/src/dictate.rs`:
  - `DictationOptions`에서 `max_endpoint_delay_ms` 필드를 제거한다.
  - `run_utterance_session`에서 `SonioxProtocolState::init(...)` 결과에 `init["enable_endpoint_detection"] = serde_json::json!(false);`를 덮어쓴다(`rtt` 회의 자막용 `SonioxProtocolState::init` 기본값 `true`는 변경하지 않는다).
  - `--to` 번역 시 원문 미주입 및 번역 누락 실패 계약(`saw_original_final && !saw_translation_final`)을 그대로 유지한다.
  - 테스트 `init_payload_disables_endpoint_detection`으로 `enable_endpoint_detection == false`와 `max_endpoint_delay_ms == None`을 검증한다.
- `crates/rtt-runtime/src/dictate.rs`, `crates/rtt-tui/src/dictate.rs`:
  - `max_endpoint_delay_ms` 초기화 및 `--live`/`--live --remote`의 `Some(500)` 설정을 제거한다.
- 동작 범위(실측 기반):
  - 발화 중 `is_final: false` 실시간 타이핑 및 문맥상 자연 `is_final: true` 승격은 유지된다.
  - 자동 `<end>` 강제 분리를 꺼서 짧은 쉼에서 강제 온점이 찍히는 현상을 줄이고(로컬 실사용에서 중간 온점 제거 확인), 핫키/`Hold to Speak` 해제 시 EOF로 잔여 발화를 확정한다.

---

## 3. 영속 설정 `<data_dir>/dictate.json` (`rtt-store` + `rtt-runtime`)

### 3.1 파일 위치 및 동시성 근거
- 경로: `<data_dir>/dictate.json` (`%LOCALAPPDATA%\RTT\dictate.json` 또는 `RTT_DATA_DIR`).
- `tui.json`과 분리하므로 동시 실행 중인 `rtt` 프로세스와 파일 경합이 없다.
- `rtt dictate`는 `DICTATE_MUTEX_NAME` 단일 인스턴스 뮤텍스로 보호되므로 동시 쓰기 프로세스가 존재하지 않는다(별도 `.lock` 파일 불필요).

### 3.2 스키마 및 API (`crates/rtt-store/src/dictate.rs`, `crates/rtt-store/src/lib.rs`)

```rust
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DictatePrefs {
    pub live: bool,
    pub hold: bool,
    pub remote: bool,
    pub to: Option<Lang>,
    pub submit: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DictatePrefsLoadResult {
    pub prefs: DictatePrefs,
    pub notices: Vec<String>,
    pub corrupt: bool,
}
```

- JSON 키: `live` (bool), `hold` (bool), `remote` (bool), `to` (`null` 또는 `Lang::code()` 문자열, `Lang::from_code` 파싱), `submit` (bool).
- 기본값(파일 미존재 시): `live: false`, `hold: false`, `remote: false`, `to: None`, `submit: false`.
- `load_dictate_prefs(data_dir: &Path) -> DictatePrefsLoadResult`:
  - 파일 없음(`NotFound`): 기본값 반환, `corrupt: false`, `notices` 비어 있음. 파일·디렉터리를 생성하지 않는다.
  - 읽기 실패 / 잘못된 JSON / 루트가 JSON 객체 아님: 기본값 반환, `corrupt: true`, 영문 1줄 notice.
  - 유효한 JSON 객체: 필드별 복원력 파싱(알 수 없는 키는 무시, 개별 필드 타입/값 오류는 해당 필드만 기본값 + notice, `corrupt: false`).
- `save_dictate_prefs(data_dir: &Path, prefs: &DictatePrefs) -> Result<(), StoreError>`:
  - 기존 파일이 존재하면 먼저 읽어 JSON 객체인지 확인한다. 깨진 JSON이거나 객체가 아니면 덮어쓰지 않고 `Err(StoreError::Io { path, source: io::Error::new(io::ErrorKind::InvalidData, ...) })`를 반환한다(기존 `rtt-store/src/lib.rs:47-56` 시그니처 준수).
  - 기존 JSON 객체의 알 수 없는 키를 보존한 채 위 5개 키만 갱신하고, `dictate.json.tmp.<pid>.<seq>` → `write_all` + `\n` + `sync_all()` → `rename` 원자적 교체로 저장한다.
- `crates/rtt-runtime/src/dictate.rs`:
  - `pub use rtt_store::{load_dictate_prefs, save_dictate_prefs, DictatePrefs, DictatePrefsLoadResult};`로 재노출한다.

---

## 4. CLI 파싱 및 일회성 오버라이드 (`crates/rtt-tui/src/cli.rs`)

- `DictateCliArgs` 기존 필드 구조(`hotkey`, `hold`, `mode`, `to`, `submit`, `remote`, `help`)는 **변경하지 않는다**.
- `CONTROL_SHORTCUTS: [&str; 7] = ["m", "h", "r", "p", "t", "s", "q"];` (단독 무수식 문자 키만 해당, `ctrl+m` 등 수식키 조합은 허용).
- `validate_dictate_mode_hotkey`:
  - `args.remote && args.mode == DictateMode::Edit` 거부 **유지** (`"--remote cannot be used with --edit"`).
  - `args.remote && (args.hold || hotkey_explicit)` 거부 **제거** — `rtt dictate --remote --hold`, `rtt dictate --live --hold --remote`, `rtt dictate --remote --hotkey pause` 허용.
  - `DictateMode::Live && args.hold && chord.chord_modifiers() != 0` 거부 **유지** (`--remote` 유무와 무관).
  - `DictateMode::Edit`에서 `EDIT_SHORTCUTS` 충돌 거부 **유지**.
  - `DictateMode::Batch | DictateMode::Live`에서 `CONTROL_SHORTCUTS` 단독 문자 키 충돌 거부 (`"Invalid --hotkey: {hotkey} is a dictate control shortcut (reserved: m, h, r, p, t, s, q)"`) — `EDIT_SHORTCUTS`와 대칭.
- 시작 시 병합 규칙 `resolve_startup_prefs(loaded: &DictatePrefs, args: &DictateCliArgs) -> ResolvedStartupPrefs`:
  - `persisted = loaded.clone()` (디스크 반영 기준).
  - `active = loaded.clone()`에 CLI에서 명시된 플래그만 일회성 덮어쓰기:
    - `if args.mode == DictateMode::Live { active.live = true; }`
    - `if args.hold { active.hold = true; }`
    - `if args.remote { active.remote = true; }`
    - `if args.submit { active.submit = true; }`
    - `if let Some(lang) = args.to { active.to = Some(lang); }`
  - `args.hotkey`가 수식키 포함 조합(`chord.chord_modifiers() != 0`)이고 `active.live && active.hold`인 경우:
    - CLI에서 둘 다 명시한 경우는 파싱 단계에서 이미 거부됨.
    - `args.hold`만 CLI 명시(`live`는 `dictate.json` 유래): `active.live = false`로 조정 + notice 1줄.
    - 그 외(`hold`가 `dictate.json` 유래): `active.hold = false`로 조정 + notice 1줄.
    - 이 조정은 `active`에만 적용하고 `persisted`는 변경하지 않는다.
  - 시작 병합 자체는 `dictate.json`을 절대 쓰지 않는다.
- 저장 트랜잭션 계약(런타임 토글 시):
  - 사용자가 TUI에서 필드 `X`를 변경하면 먼저 `active.<X>`를 갱신한다.
  - `!corrupt`일 때 `let mut next = persisted.clone(); next.<X> = new_val;`로 복제본을 만들어 `save_dictate_prefs(data_dir, &next)`를 호출한다.
  - `Ok(())`일 때만 `persisted = next`로 교체하고, `Err(err)`이면 `persisted`를 유지한 채 `[warn] Could not save dictate.json: {err}`를 표시한다(`active.<X>`는 현재 실행에 유지).
  - 수식키 핫키에서 `Batch + Hold` 상태로 `m`을 눌러 `Live`로 전환할 때는 `active.live = true`, `active.hold = false`로 바꾸되 디스크에는 `next.live = true`만 저장한다(`persisted.hold`는 유지해 다음 `rctrl` 실행에서 기존 `Hold` 선호를 보존).
- `dictate_help_text()` 업데이트:
  - 모든 줄 80컬럼 이하, 영문 전용 유지.
  - `--remote`의 로컬 핫키/`--hold` 병용 가능, 컨트롤 TUI 키 안내, `dictate.json` 저장·CLI 일회성 오버라이드 설명 반영.

---

## 5. 동시 입력 제어 및 통합 FIFO 배달 워커 (`crates/rtt-tui/src/dictate.rs`)

### 5.1 로컬 핫키 단일 리스너, 실패 정책 및 발화별 옵션 스냅샷
- 컨트롤 TUI 시작 시 `HotkeyHandle::start_hold_checked(args.hotkey, app_stop, on_hold_event)`를 **1회** 시작한다.
- 실패 정책(단일 결정적 규칙, `DictateCliArgs` 필드 추가 없음):
  - `active.remote && !args.hold && args.hotkey == DEFAULT_DICTATE_HOTKEY`인 경우(원격 실행 중 기본 `rctrl` 훅만 실패): `hotkey_handle = None`으로 두고 `Local: unavailable` 상태와 경고 1줄을 로그에 남긴 채 원격 받아쓰기를 계속 진행한다.
  - 그 외 모든 경우(`!active.remote`, 또는 사용자가 `--hold`나 비기본 `--hotkey`를 명시): 즉시 `Err(err)`로 종료한다.
- `trigger_held: Arc<AtomicBool>`:
  - `hotkey_handle`이 있으면 `hotkey_handle.trigger_held()`, 없으면 `Arc::new(AtomicBool::new(false))`를 생성해 **로컬·원격의 모든 자동/수동 Enter 및 Local Batch 주입**에 공통 전달한다(로컬 `rctrl` 홀드 중 이전 원격 Enter가 끼어드는 회귀 차단).
- **발화별 번역·모드 옵션 스냅샷**:
  - `init_dictate_session(data_dir, None)`은 기본 `base_stt_options`(`model` + `terms`, `translate_to: None`)를 로드한다.
  - **로컬·원격 모두 매 발화 시작 시** `let mut stt_options = base_stt_options.clone(); stt_options.translate_to = active.to.map(Lang::soniox_code);`로 복제·적용해 `cost_recorder.start_*_utterance(...)`에 전달한다.
  - 발화 시작 시점의 `(is_batch, submit, translate_to)`가 고정되므로, 녹음·확정·배달 대기 중에 `m`/`s`/`t`를 바꿔도 이미 시작한 발화에는 영향을 주지 않는다.
- `ActiveLocal` 스냅샷 및 `Hold ↔ Toggle` 이벤트 해석:
  - `struct ActiveLocal { utterance: ActiveUtterance, started_as_hold: bool, is_batch: bool, submit: bool, live_end_tx: Option<mpsc::Sender<LiveUtteranceEnd<DictatePending<PendingUtterance>>>> }`
  - `HoldEvent::Press`:
    - `active_local`이 있고 `!started_as_hold`(Toggle): 녹음 종료 → 배달 완료 처리.
    - `active_local`이 있고 `started_as_hold`: 무시.
    - `remote_control.is_recording()` 또는 `send_state.enter_pending`: `[busy]` 로그 후 무시.
    - 대기 중: 새 로컬 발화 시작(`started_as_hold = active.hold`, `is_batch = !active.live`, `submit = active.submit`).
  - `HoldEvent::Release`: `active_local`이 있고 `started_as_hold`일 때만 녹음 종료 → 배달 완료.
  - `HoldEvent::Cancel`: `active_local`이 있고 `started_as_hold`일 때만 발화 중단(`[cancelled]`).
- 조기 실패 감시(`HEALTH_POLL = 50ms`):
  - `active_local.utterance.has_early_failure()` 감시(Batch는 즉시 `abort()` 후 `[error]` 표시, Live는 `live_end_tx`에 `EarlyFailed` 전달)와 `remote_control.check_early_failure()`를 통합 루프에서 모두 수행한다.

### 5.2 자기 창 주입 차단 (`SelfWindowTracker`)
- 컨트롤 TUI 자체 터미널 창에 전사된 텍스트(`q`, `r`, `s` 등)가 타이핑되어 앱이 종료되거나 설정이 뒤바뀌는 사고를 막되, 시작 중 포커스 전환이나 지연 키 이벤트로 외부 창을 자기 창으로 오인·고정하지 않도록 기존 편집기(`dictate_edit.rs:229-274`)와 동일한 **서로 다른 틱의 2회 일치 관측 후 1회 영구 고정** 방식을 사용한다.
- 상태 및 확정 규칙:
  - `struct SelfWindowTracker { self_top_hwnd: Option<NonZeroIsize>, pending: Option<(NonZeroIsize, u64)> }`
  - `LiveTerminal::enter()` 직후(`tick = 0`): `observe(foreground_top_hwnd(), 0)`으로 첫 후보(`pending`)만 기록한다(아직 확정하지 않음).
  - 이후 컨트롤 TUI가 Crossterm `KeyEventKind::Press`를 수신할 때마다(`tick > 0`): `observe(foreground_top_hwnd(), tick)`을 호출한다:
    - 이미 `self_top_hwnd.is_some()`이면 아무것도 하지 않는다(확정 후 지연 키 이벤트로 외부 창이 덮어쓰이지 않음).
    - `foreground_top_hwnd()`가 `None`이면 `pending = None`.
    - `pending == Some((fg, prev_tick))`이고 `prev_tick != tick`이면 `self_top_hwnd = Some(fg)`로 **영구 고정**한다.
    - 그 외에는 `pending = Some((fg, tick))`으로 갱신한다.
  - **식별 전(`self_top_hwnd.is_none()`) 주입 정책**:
    - `pending == Some((cand, _))`이면 `target.top_hwnd == cand`인 대상의 주입을 차단하고 그 외 외부 창은 허용한다(시작 직후 TUI 키를 누르지 않고 폰이나 글로벌 핫키로 바로 녹음해도 자기 창 주입을 차단). 시작 중 다른 창으로 전환되어 `pending`에 외부 창이 잡혔더라도 TUI 창에서 1회 키 입력 시 `pending`이 TUI 창으로 즉시 교체되어 오차단이 풀리며, 서로 다른 틱의 2회 일치 관측으로 `self_top_hwnd`가 영구 고정된다.
    - `pending.is_none()`(시작 시 OS 전경 창 조회가 `None`이었고 아직 TUI 키 입력도 없는 경우)에는 외부 창 오차단을 막기 위해 주입을 허용하고, 이후 TUI 키 입력이 들어오는 즉시 `pending`에 기록한다.
- 검사 시점(`self_window.is_self_window(target.top_hwnd)`일 때 차단):
  - **Local Live** 및 **Remote (Batch/Live)**: 발화 **시작** 시 `TargetIdentity::capture()` 직후 일치하면 STT를 시작하지 않고 거절한다(로컬은 `[error] Focus another window before speaking (cannot type into the rtt dictate window)`, 원격은 로그 + `conn.notice(uid, "error", "Focus another window on the PC before speaking")`).
  - **Local Batch**: 녹음 **종료** 시 `TargetIdentity::capture()` 직후 일치하면 발화를 중단(`abort()`)하고 같은 오류를 표시한다.
- `README.md`에 동일 터미널 창 내부의 다른 탭·분할 창은 같은 최상위 `HWND`를 공유하므로 별도 창에서 실행해야 함을 명시한다(`--edit`과 동일 한계).

### 5.3 로컬 + 원격 상호 배제 및 `SharedSendState` 정합성
- 원격 녹음 상태는 기존 `RemoteControl`이 단일 소유한다(중복 `ActiveRecording` 열거형 도입 안 함).
- 상호 배제:
  - 로컬 시작 시 `SharedSendState` 잠금 안에서 `state.enter_pending` 또는 `remote_control.is_recording()`이면 거절한다. 수락 시 **같은 잠금 안에서** `state.latest_started = None; state.sendable = None;`을 함께 적용해, 앞서 정지된 폰 발화가 늦게 확정되더라도 `can_send = true`로 `Send` 권한이 부활하지 않도록 막는다.
  - 원격 `Start { uid }` 수신 시 `active_local.is_some()`이면 `conn.notice(uid, "error", "PC microphone is active")`로 거절한다(기존 `state.enter_pending` 및 기존 원격 녹음 중복 거절 유지).
  - 녹음 종료 후 확정 대기(finalizing) 상태에서는 반대편 소스가 즉시 다음 발화를 시작해 FIFO 큐에 넣을 수 있다.
- 웹 무변경(`remote-web/web/app.js`) 조건 인수 기준:
  - 기존 폰 클라이언트는 이미 완료된 `uid`의 `Done`을 재수신해도 무시하므로, 늦은 폰 `SendEnter` 요청은 **PC 측(`latest_started = None`, `sendable = None`)에서 거부하고 Enter를 보내지 않는 것**을 계약으로 검증한다.
  - 참고: `is_batch`는 와이어 필드가 아니며 PC가 발화별로 `Draft` 전송 여부와 `Done { can_send }`를 결정한다.

### 5.4 통합 FIFO 배달 워커 (`run_unified_delivery_loop`)

```rust
type DictatePending<P> = (P, Option<SendStateMark>);

enum UtteranceOrigin {
    Local,
    Remote { conn: RemoteConn, uid: u64 },
}

enum DictateWork<P> {
    Utterance {
        origin: UtteranceOrigin,
        job: LiveDeliveryJob<DictatePending<P>>,
        is_batch: bool,
        submit: bool,
    },
    SendEnter {
        conn: RemoteConn,
        uid: u64,
        target: TargetIdentity,
        mark: SendStateMark,
    },
}

enum WorkerUiEvent {
    Preview(String),
    Sent(String),
    Notice(String),
    UsageWarn(String),
}
```

- **Mark 해제 순서 보존**: `wait_fn`에서 `Option<SendStateMark>`를 받아 `finalizing = mark;`로 보관하고, `drop(job); drop(finalizing);`을 수행한 뒤 `SharedSendState` 잠금을 잡아 `state.is_idle()`과 `can_send`를 계산한다(기존 `dictate.rs:1508-1540` 순서 100% 보존).
- **주입 경로 및 빈 발화 규칙**:
  - **Local Batch** (`Local` + `is_batch == true`): `end_rx`에서 `(pending, None)` 수신 → `wait_fn` 완료 → `res.text.is_empty()`(`chars == 0`)이면 즉시 `Notice("[empty]")`만 보내고 종료(주입·Enter·dirty 등록 없음). `chars > 0`일 때 `inject_text_guarded_detailed(&res.text, target, InjectOptions { submit: false }, &app_stop, &trigger_held)` → 성공 후 `submit && !dirty`이면 `inject_enter_guarded(target, &app_stop, &job.utterance_stop, &trigger_held)`.
  - **Local Live** (`Local` + `is_batch == false`): `type_utterance(..., is_batch: false)`로 `inject_live_revision` 스트리밍 → 정상 완료 후 `chars == 0`이면 `Notice("[empty]")`(Enter 없음), `chars > 0 && submit && !dirty`이면 `inject_enter_guarded(..., &trigger_held)`.
  - **Remote Batch / Remote Live**: `type_utterance(..., is_batch)` 수행 후,
    - 정상 완료(`Ok`)이고 `chars == 0`이면 `Notice("[empty]")` 및 `conn.notice(uid, "info", "[empty]")`를 보내고 자동 Enter는 건너뛰되, 기존과 동일하게 `RemoteServerMsg::Done { uid, chars: 0, secs, can_send: false }`와 `conn.state(uid, "idle")`를 전송한다.
    - 정상 완료(`Ok`)이고 `chars > 0`이면 `submit && !dirty`일 때만 `inject_enter_guarded(..., &trigger_held)`를 실행하고, 수동/자동 여부와 무관하게 `Sent(...)`, `RemoteServerMsg::Done { uid, chars, secs, can_send }`, `conn.state(uid, "idle")`를 전송한다.
  - **`SendEnter`**: `inject_enter_guarded(target, &app_stop, &conn.stop, &trigger_held)` (실제 `trigger_held` 사용).
  - **공통 원칙**: 모든 자동 `Enter`는 반드시 `chars > 0 && submit && !dirty`일 때만 실행하며, 원격의 `Done`·`State` 완료 응답은 자동 Enter 조건에 종속되지 않는다.
- **무조건적 `dirty_submit_targets` 등록 계약**:
  - **정상 완료(`Ok`)된 발화**(빈 발화 `chars == 0` 포함, 미확정 텍스트를 입력했다가 정상적으로 전부 지워 `ever_typed == true`인 경우 포함)는 `dirty_submit_targets`에 새로 등록하지 않는다(해당 대상의 기존 dirty 상태는 유지).
  - `ever_typed`는 **실패·취소(`Err`) 시에만** 판정한다. `submit` 값(`true`/`false`)과 무관하게, **실패·취소 시 `ever_typed == true`**(확정 글자 수 `locked_final_chars == 0`이어도 미확정 텍스트가 타이핑된 경우 포함), **본문 성공 후 `Enter` 실패·취소**, **`SendEnter` 실패**는 모두 `dirty_submit_targets.insert(target)`을 수행한다. 입력 전 실패·취소(`!ever_typed`)만 제외한다.
- **UI 이벤트 전달 & B3 비용 경고**:
  - 워커는 `println!`/`eprintln!` 대신 `mpsc::Sender<WorkerUiEvent>`로 TUI 스레드에 전달한다.
  - 워커의 유휴 `RecvTimeoutError::Timeout`과 `[sent ...]` 직후 `cost_recorder.take_unreported_error()`를 확인해 `WorkerUiEvent::UsageWarn(usage_warning(&err))`로 전송한다(TUI 루프도 매 틱 `take_unreported_error()` 확인).
  - TUI는 수신한 비용 경고를 로그에 추가하는 동시에 `pending_usage_warning: Option<String>`에 보관하고, **활동 로그 화면이 실제로 렌더링된 프레임**(번역 피커·QR 보기가 모두 닫힌 기본 화면 `draw`)에서만 `pending_usage_warning = None`으로 해제한다. QR·번역 피커 표시 중 경고가 소비된 채 종료하거나 종료 직전 `worker_ui_rx`에서 회수된 경우에도 `terminal.restore()` 이후 `stderr`에 1회 출력한다(§6.5).
- **기존 테스트 보존**: 기존 `dictate.rs`의 FIFO·dirty·재연결·비용·지연 실패 테스트는 삭제·완화하지 않고 통합 워커(`run_unified_delivery_loop`) 경로를 통해 통과하도록 연결한다.

---

## 6. 상주형 컨트롤 TUI (`crates/rtt-tui/src/dictate_tui.rs`, `crates/rtt-tui/src/lib.rs`)

- 모듈 등록: `crates/rtt-tui/src/lib.rs`에 `pub(crate) mod dictate_tui;` 추가.

### 6.1 진입 및 비-TTY 처리
- `run_dictate_cli(data_dir, args)`:
  1. `args.mode == DictateMode::Edit` → 기존 `crate::dictate_edit::run_dictate_edit_cli` 그대로 호출.
  2. `!is_stdout_terminal()` → 즉시 오류 반환(`args.remote`면 `"rtt dictate --remote requires an interactive terminal"`, 아니면 `"rtt dictate requires an interactive terminal"`).
  3. `init_dictate_session(data_dir, None)` 실행(단일 인스턴스 락, API 키, 모델+용어집 기본 `base_stt_options`, `DictateCostRecorder`).
  4. `load_dictate_prefs(data_dir)` → `resolve_startup_prefs`.
  5. `LiveTerminal::enter()` 진입 직후 `self_window.observe(foreground_top_hwnd(), 0)` 기록.

### 6.2 비동기 원격 브리지 수명주기 (`RemoteManager`)

```rust
enum StartSlot {
    Pending,
    Cancelled,
    Ready(Result<RemoteBridge, String>),
}

enum RemoteState {
    Off,
    Starting {
        stop: StopToken,
        save_on_ready: bool,
        slot: Arc<Mutex<StartSlot>>,
        thread: JoinHandle<()>,
    },
    Active {
        bridge: RemoteBridge,
        pairing_url: String,
        cached_qr: Option<(u16, u16, Option<String>)>,
        connected: bool,
    },
}
```

- 별도 `gen_id`는 두지 않는다(요청별 독립 `Arc<Mutex<StartSlot>>`로 이전 결과 격리).
- **시작 (`start_remote(save_on_ready)`)**:
  - `let stop = StopToken::new();` / `let stop_for_check = stop.clone();` / `let slot = Arc::new(Mutex::new(StartSlot::Pending));`.
  - 백그라운드 스레드 `rtt-remote-start`가 `RemoteBridge::start(&mode_label, app_stop.clone(), move || stop_for_check.is_stopped())`를 호출한다.
  - 반환 후 `slot`을 잠가 `Pending`일 때만 `Ready(res)`를 넣고, 이미 `Cancelled`이면 잠금을 푼 뒤 **백그라운드 스레드 안에서 `drop(res)`**하여 `accept_thread.join()`과 `tailcat` 회수가 TUI 스레드를 절대 블로킹하지 않게 한다.
  - 메인 루프가 `Ready(Ok(bridge))`를 회수할 때:
    - `Active` 전환, `pairing_url = bridge.pairing_url(REMOTE_WEB_URL)`, `show_qr = true`, `[remote] Ready — scan QR (press p to hide)` 로그.
    - `save_on_ready == true`이면 `persisted.remote = true` 저장 시도(§4 저장 트랜잭션).
  - `Ready(Err(err))`: `Off` 전환, `active.remote = false`, `[error] {err}` 로그(`persisted.remote`는 변경하지 않음).
- **취소·종료 (`stop_remote(persist_off)`)**:
  - `Starting`: `stop.stop()`, `slot`을 잠가 `Pending`이면 `Cancelled`로 교체하고, 이미 `Ready(Ok(bridge))`가 들어 있었으면 꺼내 `thread::spawn(move || drop(bridge))`를 `draining_threads`에 추가해 TUI 스레드 블로킹을 없앤다. 원래 `thread`도 `draining_threads`에 추가(매 틱 `is_finished()` 정리, 앱 종료 시 전부 `join`).
  - `Active`: `remote_control.set_connection(None)`으로 활성 원격 녹음·전송 상태를 정리하고 `bridge.stop_active_connection()` 후 `thread::spawn(move || drop(bridge))`를 `draining_threads`에 넣어 즉시 `Off` 전환 및 `show_qr = false`.
  - `persist_off == true`이면 `active.remote = false` 및 `persisted.remote = false` 저장 시도.
- **연결/해제 이벤트**:
  - `RemoteEvent::Connected { .. }`: `remote_control.handle(event)` 실행 후 `connected = true`, `show_qr = false`, `[remote] Phone connected` 로그.
  - `RemoteEvent::Disconnected { conn_gen }`: **먼저** `let is_current = remote_control.conn_gen() == Some(conn_gen);`을 판정한 뒤 `remote_control.handle(event)`를 호출하고, `is_current`가 `true`일 때만 `connected = false`와 `[remote] Phone disconnected`를 화면에 반영한다.

### 6.3 키 입력, Windows 키 반복 차단 및 한글 IME
- `crossterm 0.29` Windows 구현은 키를 길게 누를 때 반복 KeyDown도 `KeyEventKind::Press`로 전달한다.
- 토글/액션 키(`m`, `h`, `r`, `p`, `t`, `s`, `q`)는 `held_keys: HashSet<ControlKey>`로 래치해 `KeyEventKind::Release`가 올 때까지 재실행을 차단한다(번역 피커의 `↑`/`↓` 이동만 반복 허용).
- **`KeyEventKind::Release`는 피커 열림/닫힘 상태와 무관하게 항상 `held_keys`에서 해당 키를 해제**한다(피커를 연 `t`를 떼거나 피커 도중 키를 떼어도 래치가 잠기지 않음).
- `Ctrl+C`(Left Ctrl with `rctrl`, `CONTROL` 있고 `ALT` 없음, `'c' | 'C' | 'ㅊ'`)는 래치 없이 어떤 상태에서도 즉시 종료한다.
- 일반 단축키는 **`!modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)`** 조건(Ctrl/Alt/AltGr 미조합)에서만 대소문자 무시 ASCII + `korean_jamo_for_ascii_letter` 매칭한다:

| 키 | 한글 자모 | 상태 | 동작 | `dictate.json` 저장 |
|---|---|---|---|---|
| `m` | `ㅡ` | 일반/QR | `Live` ↔ `Batch` (수식키 핫키에서 `Batch+Hold → Live` 시 `active.hold = false`만 조정 + 안내) | `live`만 저장 |
| `h` | `ㅗ` | 일반/QR | `Hold` ↔ `Toggle` (수식키 핫키에서 `Live+Toggle → Hold` 시 거절 + 안내) | `hold` 저장 |
| `r` | `ㄱ` | 일반/QR | `Remote` `Off → Starting` / `Starting|Active → Off` | `Off` 즉시 저장, `On`은 준비 성공 시 저장 |
| `p` | `ㅔ` | 일반/QR | `Remote::Active`일 때 QR 보기 토글 (`Off`/`Starting`이면 안내 1줄) | 저장 안 함 |
| `t` | `ㅅ` | 일반/QR | 번역 언어 피커 열기(`Off (ko+en)` + `Lang::ALL` 14개) | 확정 시 `to` 저장 |
| `s` | `ㄴ` | 일반/QR | `Auto-Enter` `Manual` ↔ `Auto` 전환 | `submit` 저장 |
| `q` | `ㅂ` | 일반/QR | 정상 종료 | — |
| `↑`/`↓`, `Enter`, `Backspace`/`0`, `Esc`/`t` | — | 번역 피커 | 이동 / 선택 확정 / 즉시 `Off` 확정 / 취소 닫기 | 확정 시 `to` 저장 |

### 6.4 화면 레이아웃 (Ratatui)
- **Row 0 — Header (1줄, dim)**:
  - Wide: `rtt dictate | {Live|Batch} | {Hold|Toggle} ({hotkey}) | Remote: {off|starting...|ready|connected} | To: {Off|code} | Enter: {manual|auto} | Today ${usd:.4}` (비용 미확인/실패 시 `Today` 생략)
  - Narrow(80컬럼): `dictate | {Live|Batch} | {Hold|Tgl}({hotkey}) | Rem:{off|...|on} | To:{Off|code} | Ent:{man|auto} | ${usd:.4}`
- **Main Area**:
  - **번역 피커**: Header(1) + 피커 목록(Fill, 현재 선택 하이라이트 + 뷰포트 스크롤) + Footer(1).
  - **QR 보기 (`show_qr && Active`)**: Header(1) + QR 본문(Fill) + Footer(1).
    - `cached_qr`에 `(body.width, qr_rows, Option<String>)`를 캐싱해 URL이나 터미널 크기가 바뀔 때만 `render_qr`를 계산한다(기존 URL fixture의 완전한 QR은 57×29칸).
    - QR이 들어가면 `Color::Rgb(0, 0, 0)` on `Color::Rgb(255, 255, 255)`로 출력하고 여유 행에 `Pairing URL (do not share): ...`를 표시한다.
    - 80×24 등 높이가 부족해 `render_qr`가 `None`이면 `"Enlarge terminal to show QR, or open URL on your phone:"` + 래핑된 URL + `"Do not share or screenshot this QR/URL."`을 표시한다.
  - **기본 화면**: Header(1) + Preview/상태줄(1) + 최근 활동 로그(Fill, 화면에 필요한 최근 내역 유지·자동 하단 추적) + Footer(1).
- **Row H-1 — Footer (1줄, dim)**:
  - Wide: `m:Mode  h:Hold/Toggle  r:Remote  p:QR  t:Translate  s:Auto-Enter  q/^C:Quit`
  - Narrow: `m:Mode h:Hold r:Rem p:QR t:Lang s:Enter q:Quit`

### 6.5 자정 전환 및 종료 시퀀스 (500ms 예산 준수)
- 메인 루프는 매 틱 `cost_recorder.check_day_rollover(&mut last_day)`와 `cost_recorder.today_cost(&last_day)` 갱신, 지연 `take_unreported_error()` 소비(로그 추가 + `pending_usage_warning` 보관 → 활동 로그 기본 화면이 실제 `draw`될 때만 해제)를 수행한다.
- 종료 시퀀스(`q` 또는 `Ctrl+C`):
  1. `let shutdown_deadline = Instant::now() + USAGE_SAVE_BUDGET;` (`USAGE_SAVE_BUDGET = 400ms`, `crates/rtt-tui/src/dictate.rs:47`), `app_stop.stop();`.
  2. 활성 로컬 발화 `cancel()`, 원격 정리 `remote_manager.stop_remote(false)` 호출(`Starting`의 `StartSlot` 회수 + `Active`의 `remote_control.set_connection(None)` 및 `bridge.stop_active_connection()` 일원화).
  3. 배달 큐 `cmd_tx` 드롭 후 배달 워커 스레드 `join()`.
  4. 남은 `worker_ui_rx`를 모두 드레인하면서 `WorkerUiEvent::UsageWarn(msg)`가 있으면 `pending_usage_warning = Some(msg)`에 보관한다.
  5. `HotkeyHandle::stop_and_join()` (있는 경우).
  6. `draining_threads`의 모든 백그라운드 스레드 `join()` (`app_stop`으로 50ms 폴링 즉시 반응).
  7. `let restored = terminal.restore();` 실행 후:
     - `pending_usage_warning.take()`에 남아 있는 미표시 비용 경고(QR·피커 표시 중 소비됐거나 종료 직전 도착한 경고)를 `eprintln!`으로 출력하고,
     - `finish_usage(&cost_recorder, shutdown_deadline);`를 호출한다(`dictate_edit.rs:1012-1015`와 동일하게 `result.and(restored)`로 복원 오류 보존).

---

## 7. Added Guards & Left Out (`anti-defensive-build`)

### Added Guards

| Guard | Ordinary trigger | User sees |
|---|---|---|
| Non-TTY check before mutex/tailcat | Running `rtt dictate` with piped stdout | Clear error (`requires an interactive terminal`); pairing URL never leaks |
| Corrupt `dictate.json` no-overwrite | User hand-edits `dictate.json` with invalid JSON | Defaults used + 1 startup warning; broken file left untouched |
| Chord hotkey + `Live + Hold` guard | Starting with `--hotkey ctrl+shift+f9` + saved `live+hold`, or pressing `m`/`h` with chord hotkey | Auto-adjusts `active` on startup or refuses `h` with exact reason |
| Reserved control-key `--hotkey` check | Running `rtt dictate --hotkey m` | Rejected at CLI parse with reserved shortcut list |
| Default `rctrl` hook failure remote-only fallback | Running `rtt dictate --remote` (without `--hold`/custom `--hotkey`) where `rctrl` hook is restricted | Warning logged (`Local: unavailable`); phone remote continues normally |
| Two-tick locked self-window injection block (plus pre-confirm `pending` match) | Speaking right after launching or interacting with Control TUI without focusing another window | Injection to TUI window refused once matched by startup `pending` or two-tick lock (`pending == None` or startup focus-switch to an external window falls back to allowing until two-tick lock confirms the TUI window); external windows never permanently misidentified |
| Single active recording mutual exclusion + `enter_pending` guard | Pressing PC hotkey while phone speaks/sends Enter (or vice versa) | `[busy]` / `"PC microphone is active"` notice; active utterance finishes cleanly |
| Clear `latest_started` & `sendable` on local start | Speaking on PC after a phone utterance finishes or while it finalizes | Stale phone `Send` rejected on PC; never submits unrelated PC text |
| Unconditional `dirty_submit_targets` on leftover text + `chars > 0` Enter guard | Utterance fails/cancels after typing text (even when `submit=false`), or empty utterance completes | Empty utterances never press Enter; partial/failed targets stay blocked for auto-Enter and phone `Send` |
| Key-repeat latch on TUI toggle keys (released regardless of picker state) | Holding `r`, `m`, `h`, or `s` on Windows | Fires once per physical press; no rapid start/cancel flapping |
| Save `remote: true` only after start succeeds | Pressing `r` when `tailcat` is missing or offline | Error logged, `Remote: off`; `dictate.json` not poisoned with broken `remote: true` (an already-saved `remote: true` stays saved so transient outages retry on next launch) |
| Small-terminal QR URL fallback | Opening QR in an 80×24 terminal where a 57×29 QR does not fit | Clean hint + wrapped pairing URL instead of clipped/broken QR |
| Post-restore warning flush on shutdown | Usage save fails while QR/picker hides the log or during shutdown after last frame | Undisplayed warning printed to restored `stderr` once instead of disappearing with alternate screen |

### Left Out, and the Result

- **`--edit` integration inside Control TUI**: Left out per owner choice; users run `rtt dictate --edit` directly, and `--edit` stays CLI-driven without reading `dictate.json`.
- **Interactive hotkey rebinding in TUI / persisting `hotkey`**: Left out; `--hotkey <key>` remains CLI-only (default `rctrl`).
- **Negative CLI flags (`--no-live`, `--no-remote`, `--no-hold`, `--no-submit`, `--batch`)**: Left out; users toggle any persisted option with one key inside the Control TUI.
- **Regex punctuation stripping**: Left out; disabling Soniox automatic endpointing addresses mid-sentence periods at the source without corrupting numbers, filenames, or multi-sentence speech.
- **File lock on `dictate.json`**: Left out; `DICTATE_MUTEX_NAME` guarantees a single `rtt dictate` writer, and `dictate.json` is separate from `tui.json`.
- **Phone UI / protocol changes (`remote-web/`)**: Left out; PC controls `Draft` emission and `Done { can_send }` per utterance, and refuses stale `SendEnter` on the PC side.

---

## 8. 구현 단계 및 검증 계획

### 병렬 구현 Wave 분할
- **Wave 1A (`rtt-stt` + `rtt-store` + `rtt-runtime`)**:
  - `crates/rtt-stt/src/dictate.rs` (이미 적용된 `enable_endpoint_detection: false` 정식 커밋)
  - `crates/rtt-store/src/{dictate.rs, lib.rs}` + `crates/rtt-store/tests/store_tests.rs` (`DictatePrefs` 로드·저장·손상 보존·미지 키 보존 테스트)
  - `crates/rtt-runtime/src/dictate.rs` (`DictatePrefs` 재노출)
- **Wave 1B (`rtt-tui` CLI + 문서)**:
  - `crates/rtt-tui/src/cli.rs` (`--remote`+`--hold`/`--hotkey` 허용, `CONTROL_SHORTCUTS` 충돌 검사, `dictate_help_text()` 80컬럼 갱신, CLI 파싱 테스트 갱신)
  - `README.md` (`rtt dictate` 컨트롤 TUI, 단축키, 동시 사용, 자기 창 제한, `dictate.json`, 엔드포인트 설명 갱신)
- **Wave 2 (`rtt-tui` 통합 배달 워커 + 컨트롤 TUI)**:
  - `crates/rtt-tui/src/dictate.rs` (통합 FIFO 워커 `run_unified_delivery_loop`, `DictatePending<P>`, 공통 `trigger_held`, 무조건 `dirty_submit_targets`, `chars > 0` Enter 규칙, `RemoteControl` 통합 및 기존 테스트 전수 유지)
  - `crates/rtt-tui/src/{dictate_tui.rs, lib.rs}` (컨트롤 TUI 상태 머신, `SelfWindowTracker`, 발화별 `translate_to` 스냅샷, 키 반복 래치 + 한글 IME, 비동기 `RemoteManager` + `StartSlot`, QR 캐싱, 종료 직전 경고 보존 및 Ratatui 렌더러 + `TestBackend` 테스트)
  - `crates/rtt-tui/tests/integration_tests.rs` (비-TTY 거부 및 `--help` 80컬럼 통합 테스트)

### 필수 테스트 목록
1. **Soniox payload**: `enable_endpoint_detection == false`, `max_endpoint_delay_ms == None`; `rtt` 회의 자막 `SonioxProtocolState::init`은 `true` 유지; `--to` 원문 미주입·번역 누락 실패 계약 유지.
2. **`dictate.json` store**: 미존재 무생성, 정상 왕복, 알 수 없는 키 보존, 개별 필드 오류 복원, 깨진 JSON 덮어쓰기 거부(`StoreError::Io` + `InvalidData`).
3. **CLI & 병합**: `--remote --hold`, `--remote --hotkey pause` 허용; `--remote --edit`, `--live --hold --hotkey ctrl+shift+f9`, `--hotkey m` 거부; CLI 일회성 오버라이드 비저장; 저장 실패 시 `persisted` 미변경 + `active` 유지; 수식키 핫키 + 저장된 `live+hold` 자동 조정(`persisted.hold` 보존).
4. **동시 입력 & 통합 FIFO**:
   - 로컬+원격 교차 발화 FIFO 순서, 녹음/`enter_pending` 상호 배제, **폰 A 정지 → 로컬 B 시작 → A 늦은 확정 후 `SendEnter(A)` PC 거부**, 공통 `trigger_held`로 로컬 홀드 중 원격 Enter 대기, **정상 완료 빈 발화(`chars == 0`, 미확정 텍스트 지움 포함)의 무-Enter/무-dirty 및 원격 `Done`/`State` 유지**, **실패·취소 시 `ever_typed == true`(`locked_final_chars == 0` 미확정 잔여 및 `submit=false` 포함)와 본문+Enter 실패의 무조건 `dirty_submit_targets` 등록**, `live`/`submit`/`to` 런타임 변경 시 이미 시작한 발화 불변(로컬·원격 모두 `translate_to` 적용 검증), `Hold ↔ Toggle` 전환 시 진행 발화 보호 및 조기 실패 감지.
   - `SelfWindowTracker`: **첫 TUI 키 입력 전 `pending` 일치 자기 창 주입 차단 및 다른 외부 창 허용**, `pending == None` 시 허용, 정상 시작 + 1회 키로 자기 창 영구 확정(이후 지연 키 이벤트로 외부 창 덮어쓰기 불가), 시작 시 포커스 전환 후 TUI 키 입력으로 `pending` 교체 및 2틱 확정, 확정 후 Local Live/Remote 시작 및 Local Batch 종료 차단.
5. **컨트롤 TUI (`TestBackend`) & 비동기 원격/종료**:
   - 80×24(URL 대체 화면 + 80컬럼 헤더/푸터) 및 80×34(완전한 QR) 렌더링, 번역 피커, 한글 IME 자모(`ㅡ`/`ㅗ`/`ㄱ`/`ㅔ`/`ㅅ`/`ㄴ`/`ㅂ`) 단축키, `Ctrl`/`Alt` 조합 무시(`Ctrl+C` 제외), Windows 반복 `Press` 무시 및 피커 상태 무관 `Release` 해제, `dictate.json` 손상 시 무덮어쓰기, 자정 전환 및 지연 `usage.json` 경고(**QR·피커 표시 중 경고 소비 후 즉시 종료 시 복원 후 출력, 로그 화면 렌더 후 종료 시 중복 미출력 검증**).
   - 원격 시작 중 취소, 성공 직후 취소(TUI 스레드 비블로킹), 빠른 재시작(`r` ON→OFF→ON), 구 `conn_gen` `Disconnected` 선판정 후 `remote_control.handle()` 호출, 종료 시 `Starting`/`Active` 모두 `stop_remote(false)` 회수 + 종료 직전 `UsageWarn` 복원 후 출력 + 전체 종료 500ms 미만(400ms `USAGE_SAVE_BUDGET` 준수).
6. **최종 게이트**: Windows에서 `pwsh -NoProfile -File scripts/check.ps1` (`ALL CHECKS PASSED`), `node remote-web/test.mjs`, 제품 코드 추가/삭제/순증 별도 집계(3배 중단선 1,680줄 / 목표 추가 상한 1,440줄).
