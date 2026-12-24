# `rtt dictate --remote` (Tailcat 모바일 웹 리모컨) 구현 계획서 (v4)

## 1. 목표, 규모 및 거버넌스 (`anti-defensive-build`)

- **Goal**: `rtt dictate --remote` (기본 일괄 및 `--live` 지원)를 추가해, 사용자가 **Android·iPhone·iPad 브라우저에서 QR 스캔 한 번으로** 앱 설치·Tailscale 계정·포트포워딩 없이 폰/태블릿의 마이크와 **`Hold to Speak` + `Send ↵` + `Cancel`** 버튼으로 Windows PC의 현재 포커스 창에 실시간 음성 입력을 수행하도록 한다.
- **기존 모드 및 패키징 계약 유지**:
  - 로컬 `rtt dictate`, `--hold`, `--live`, `--edit`, 회의 자막(`rtt`)의 동작과 정책은 무변경.
  - `@bitefoundry/rtt` npm 포함 파일 목록 4개(`LICENSE`, `README.md`, `bin/rtt.exe`, `package.json`)와 `scripts/check-imports.ps1` 계약 유지(`remote-web/` 및 `tailcat.exe` 미포함).
  - `SONIOX_API_KEY`는 PC의 기존 자격 증명 저장소/환경변수만 사용하며 모바일 기기나 자식 프로세스에 전달하지 않는다.
- **Core budget**:
  - `Core: external PCM ActiveUtterance + loopback TCP framed server & tailcat v0.8.0 sidecar in rtt-runtime (~260 lines), --remote CLI + QR display + FIFO remote live/batch/send_enter integration in rtt-tui (~190 lines), Tailcat v0.8.0 Go WASM bridge (~110 lines), and static HTTPS mobile web UI + phase-continuous 16kHz AudioWorklet (~220 lines); about 780 lines total.`
  - 목표 순 제품 코드(테스트 제외): **780–1,140줄** (3배 중단선: **2,340줄**; 제품 코드와 테스트 코드는 별도 집계).
  - 신규 직접 Cargo 의존성 (C-CCR, `docs/implementation-plan.md` §11):
    1. `qrcode = { version = "0.14", default-features = false }` (`rtt-tui`, 전이 의존성 0, 터미널 QR 렌더링 전용)
    2. `getrandom = "0.4"` (`rtt-runtime`, 이미 `Cargo.lock`에 `0.4.3` 존재, 새 Win32 `unsafe` 없이 CSPRNG `getrandom::fill`로 16바이트 세션 토큰 생성 — `C-RT 6` 준수)
  - `rtt-tui` 워크스페이스 의존성 경계(`scripts/check-deps.mjs`): 무변경 (`rtt-core`, `rtt-runtime`, `rtt-session-core`, `rtt-uicommon`).
  - **C-SEC 계약 갱신 (`docs/implementation-plan.md` §7/§11)**: `--remote`는 사용자가 명시적으로 실행한 세션에 한해 Tailcat WireGuard E2EE(공용 DERP 릴레이 경유)로 모바일 브라우저의 PCM 오디오·제어 프레임을 수신하고, PC가 커밋한 실시간 전사 미리보기와 상태 알림을 해당 인증 클라이언트로 전송한다.
- **Don't**: `tailcat.exe`를 npm 패키지에 번들링하지 않는다; `--remote-url`·`--tailcat`·`Hold/Toggle` 전환·`ping/pong`·`vibrate` 등 v1 불필요 옵션을 추가하지 않는다; PSK를 끄는 구버전 호환 경로를 추가하지 않는다; `MediaRecorder` 컨테이너 코덱을 쓰지 않는다; URL query string(`?c=...`)에 주소·토큰을 넣지 않는다; `Send ↵`를 녹음 중·정산 중·미완료 발화·변경된 창·dirty 대상에 전송하거나 부분 실패를 재시도하지 않는다; `remote-web/`에 Node/Vite/React 번들러를 도입하지 않는다.

---

## 2. 전체 아키텍처 및 Tailcat v0.8.0 버전 정렬

```text
[Android Chrome / iOS·iPadOS Safari]
  1. QR 스캔 → https://shinick-han.github.io/rtt/#c=<tc_addr>&t=<token>
  2. 정적 HTTPS 페이지 로드 → #fragment 파싱 직후 history.replaceState로 현재 URL에서 제거
  3. main.wasm.gz (Tailcat v0.8.0 Go WASM + 동일 버전 wasm_exec.js) 로드
  4. tailcatDial({ addr, port: 1, derpMapURL: "https://tailcat.dev/derpmap.json" })
     → WireGuard E2EE (DERP wss:// 경유)로 PC 루프백 TCP 연결
  5. 첫 프레임 hello{v:1, token} 인증 → 사용자 첫 탭으로 마이크 권한 승인·AudioContext 준비
        │
        ▼  [5바이트 프레이밍: 0x01 JSON 제어 / 0x02 16kHz mono i16 LE PCM]
[Windows PC: rtt dictate --live --remote]
  1. 127.0.0.1:0 임시 루프백 TCP 바인딩 (외부 NIC 미노출)
  2. tailcat --key=new --json serve 1:127.0.0.1:<local_port> 실행 (Tailcat v0.8.0)
     → stdout JSON {"listenAddr":"tc..."} 파싱 → 실제 터미널일 때만 배너 마지막에 QR 출력
  3. 0x02 PCM → 320샘플(20ms) SttAudioFrame → 기존 ActiveUtterance / Soniox STT
  4. 단일 FIFO 전달 워커에서 LiveDraftTracker + inject_live_revision + 수동 send_enter 직렬 실행
  5. 커밋된 revision만 모바일에 draft 회신 → 완료 후 [Send ↵]로 잠긴 대상에 Enter 1회
```

- **Tailcat 기준 버전 통일 (B1 해결)**:
  - PC CLI와 브라우저 WASM 모두 **Tailcat `v0.8.0`** (Go `1.27.4`, `tailcat.Addr` + 기본 PSK + `1:127.0.0.1:<port>` 포트 매핑)으로 통일한다.
  - `remote-web/main_js.go`는 구버전 `tailscale/tailcatchat`(`ConnBlob`, PSK 미지원) 대신 **`tailscale/tailcat` `v0.8.0`의 `web/main_js.go`** (`tailcatDial({ addr, port, derpMapURL })` 및 `defer handler.Release()` 포함)를 기준으로 `tailcatDial` + `makeJSConn`만 최소 추출하고 Tailscale BSD 3-Clause 저작권 및 배포 고지(`LICENSE-TAILCAT`)를 유지한다.
- **`tailcat` CLI 사전 조건**: PC는 `PATH`에서 `tailcat`을 실행한다. 미설치 시 `Install tailcat (>= 0.8.0) first: scoop install tailcat (or https://github.com/tailscale/tailcat/releases)` 1줄을 출력하고 종료한다.

---

## 3. CLI 계약 (`crates/rtt-tui/src/cli.rs`)

- 추가 플래그: `--remote` 1개만 추가 (`DictateCliArgs::remote: bool`, 기본 `false`).
- 모바일 웹 베이스 URL은 상수 `REMOTE_WEB_URL = "https://shinick-han.github.io/rtt/"`로 고정한다.
- **조합 검증 (`validate_dictate_mode_hotkey`)**:
  - `cli.rs:391-394`의 기본 `rctrl` 조기 반환보다 **앞에서** `--remote` 충돌을 먼저 검사한다.
  - `parse_dictate_args`의 지역 변수 `hotkey_explicit: bool`로 명시적 `--hotkey` 여부를 추적한다(`DictateCliArgs`에 별도 필드를 두지 않는다).
  - `--remote` + `--edit` → 거부 (`--remote cannot be used with --edit`).
  - `--remote` + (`--hold` 또는 명시적 `--hotkey`) → 거부 (`--remote does not use a local hotkey or --hold`).
  - `--remote` + `--live`, `--remote` + `--to <code>`, `--remote` + `--submit` → 허용.
  - `cli.rs:885-892` 등의 구조체 전체 리터럴 테스트에 `remote: false`를 반영하고, `dictate_help_text()`는 80컬럼 이하·영문 전용을 유지한다.

---

## 4. PC 런타임 브리지, 외부 PCM 수명, 보안 경계 (`crates/rtt-runtime`)

### 4.1 외부 PCM `ActiveUtterance` 수명 계약 (`crates/rtt-runtime/src/dictate.rs`, B4 해결)

`ActiveUtterance`의 `meter`를 `Option<WasapiActivityMeter>`로 바꾸고(기존 runtime 테스트 3곳 `dictate.rs:295-326`을 `Some(...)`으로 갱신), 외부 오디오 채널용 생성자를 추가한다:

- `pub fn start_external_streaming(api_key: SecretText, options: DictationOptions, audio_rx: mpsc::Receiver<SttAudioFrame>, app_stop: StopToken) -> Result<(Self, mpsc::Receiver<DictationUpdate>), String>`
- `pub fn start_external(api_key: SecretText, options: DictationOptions, audio_rx: mpsc::Receiver<SttAudioFrame>, app_stop: StopToken) -> Result<Self, String>`
- 오프라인 단위 테스트용 내부 생성자 `start_external_with`를 두어 네트워크 호출 없이 가짜 worker로 EOF·취소·`capture_error` 우선순위를 검증한다(B10 해결).
- **외부 오디오 종료·오류·취소 규칙**:
  1. **단일 소유 송신자**: 발화당 `mpsc::sync_channel::<SttAudioFrame>(250)`의 `SyncSender`를 제어 루프가 **복제 없이 단 1개만** 소유한다.
  2. **정상 `stop`**: 남는 `<320` 샘플 꼬리를 0-패딩 1프레임으로 flush한 뒤, **먼저 `active`에서 발화를 꺼내고** `SyncSender`를 드롭(EOF 전달) → `stop_capture_with_error(None)`로 `PendingUtterance`를 만든다(`active`에서 먼저 제거하므로 정상 EOF 직후 `worker.is_finished()`가 조기 실패로 오인되지 않는다).
  3. **백프레셔(`Full`) / 수신 종료(`Disconnected`) / 비정상 TCP EOF**: 즉시 해당 발화의 `utterance_stop.stop()`, `SyncSender` 드롭, 명시적 오류 문구(`"Remote audio backlog exceeded"` 등)와 함께 실패 처리해 불완전한 오디오가 정상 발화로 제출되는 것을 차단한다.
  4. **연결별 `conn_stop` 수명 전파 (B4 해결)**: 인증 연결 세대(`conn_gen`)마다 `conn_stop = StopToken::new()`을 만들고, `start_external` / `start_external_streaming`의 `app_stop` 인자에 `conn_stop.clone()`을 전달한다(실제 STT 워커와 `PendingUtterance::wait()`가 `conn_stop`을 직접 감시한다). 앱 종료(`app_stop` / `ctrl_c_requested()`) 시에도 현재 연결의 `conn_stop.stop()`을 함께 호출하고, 연결 끊김·인증 교체 시 구 연결의 `conn_stop.stop()`을 호출해 녹음 중 발화·정산 대기 중인 `wait()`·진행 중 입력 및 수동/자동 Enter를 모두 즉시 중단한다. `wait()`가 `Ok(res)`를 반환한 직후에도 `is_shutdown_requested(&app_stop) || conn_stop.is_stopped()`이면 종료 정산 입력과 Enter를 생략한다.
  5. `rtt-stt` 코드는 수정하지 않는다.

### 4.2 루프백 프레이밍 서버 & `tailcat` 사이드카 (`crates/rtt-runtime/src/remote.rs`, B5·B7 해결)

- **프레이밍 규격**: `[kind: u8][len: u32 big-endian][payload: len bytes]`
  - `0x01`: UTF-8 JSON 제어 프레임 (`len <= 4096`)
  - `0x02`: 16 kHz mono `i16` LE 원시 PCM (Client → PC 전용, `len > 0 && len <= 6400 && len % 2 == 0`)
  - 크기 위반·홀수 PCM·헤더/본문 불완전 EOF는 정상 `stop`이 아닌 연결 끊김/오류로 즉시 종료한다.
- **메시지 계약 (v1)**:
  - **Client → PC**: `hello { v: 1, token }`, `start { uid }`, `[0x02 PCM]`, `stop { uid }`, `cancel { uid }`, `send_enter { uid }`.
  - **PC → Client**: `ready { mode }`, `state { state: "idle"|"listening"|"finalizing", uid }`, `draft { uid, final_text, interim }`, `done { uid, chars, secs, can_send }`, `sent_enter { uid }`, `notice { uid, level: "info"|"error", msg }`.
- **보안·인증·자식 프로세스 경계 (B7 해결)**:
  - `127.0.0.1:0` 루프백 전용 바인딩 + `getrandom::fill`로 16바이트 CSPRNG 토큰 생성 → `base64::engine::general_purpose::URL_SAFE_NO_PAD` 인코딩(`SecretText`).
  - `tailcat --key=new --json serve 1:127.0.0.1:<local_port>` 실행 시 `Command::env_remove`로 `SONIOX_API_KEY`, `OPENAI_API_KEY`, `TAILCAT_ADDR_FILE`, `TAILCAT_DERPMAP_URL`을 제거해 비밀키 상속과 PC·모바일 간 DERP 맵 불일치를 차단한다.
  - `spawn()` 직후 RAII 가드(`ChildGuard`)가 자식 소유권을 확보해 stdout JSON 파싱 실패·시간 초과·Ctrl+C 어느 경로에서도 `kill()` + `wait()`를 보장한다. 시작 대기 중에도 `ctrl_c_requested()`를 폴링해 `app_stop`으로 즉시 탈출한다.
  - `tailcat` stderr는 별도 스레드가 끝까지 드레인하되(파이프 교착 방지), `tc` 주소가 포함된 줄은 필터링해 오류·로그에 재출력하지 않는다.
  - **비차단 인증 & 연결 교체**: 새 TCP 연결은 짧은 전용 인증 스레드에서 **전체 5초 데드라인** 안에 첫 프레임 `hello { v: 1, token }`을 상수-시간 바이트 비교로 검증한다. 미인증 연결은 기존 세션이나 새 정상 접속을 막지 않고 즉시 종료한다. 인증에 성공하면 새 연결 세대 `conn_gen += 1`을 발급하고 구 연결의 `conn_stop`을 stop·소켓 종료·송신 큐 폐기 후 교체한다.
  - **비차단 PC → 모바일 송신 (B5 해결)**: 연결당 유계 송신 큐 + 전용 writer 스레드를 두어 느린 모바일 수신이 PC 전달 워커나 재접속을 막지 않게 한다. `draft` 프레임은 최신 1건으로 병합(coalesce)하고, 직렬화 결과 전체가 4 KiB를 넘으면 표시용 `final_text`/`interim`/`notice.msg`만 UTF-8 경계로 줄여 전송한다(PC 실제 입력 텍스트는 절대 자르지 않는다).

---

## 5. `rtt-tui` FIFO 통합, `send_enter`, QR 출력 (`crates/rtt-tui/src/dictate.rs`, B2·B3·B6·B9 해결)

- **단일 FIFO 전달 워커 직렬화 + 공유 `RemoteSendState` (B2·B3·B4 해결)**:
  - 원격 모드에서도 **모든 텍스트 입력과 수동/자동 `Enter`는 동일한 단일 FIFO 전달 워커**에서만 실행한다(제어 스레드가 OS 입력을 직접 호출하지 않는다).
  - 워커가 수신하는 작업 열거형: `RemoteDeliveryCmd::LiveJob(...)` / `RemoteDeliveryCmd::BatchJob(...)` / `RemoteDeliveryCmd::SendEnter { target, conn_gen, uid, conn_stop }`.
  - **공유 상태 `Arc<Mutex<RemoteSendState>>`**: `{ latest_started: Option<(u64, u64)>, recording: bool, finalizing_count: usize, enter_pending: bool, sendable: Option<(u64, u64, TargetIdentity)> }`.
  - **상태 불변량**:
    - 제어 루프가 새 `start(conn_gen, uid)`를 수신할 때 **`enter_pending == true`이면 새 녹음을 수락하지 않고 거절(`notice(error, "Sending Enter; wait a moment")`)**한다. 수락 시 즉시 `RemoteSendState`를 잠가 `latest_started = Some((conn_gen, uid))`, `recording = true`, `sendable = None`으로 갱신한다(워커가 `wait(1)` 중이어도 즉시 반영됨).
    - 제어 루프가 `stop(conn_gen, uid)`를 수락하면 `recording = false`, `finalizing_count += 1`로 전환한 뒤 워커에 종료를 넘긴다(조기 취소/오류 시에는 `recording = false`만 반영).
    - 워커가 발화 `(conn_gen, uid)`의 `wait()` + 종료 정산을 마치면 `finalizing_count -= 1`을 반영하고, **`!recording && finalizing_count == 0 && !enter_pending && latest_started == Some((conn_gen, uid)) && !opts.submit && chars > 0 && !dirty && !conn_stop.is_stopped()`일 때만** `sendable = Some((conn_gen, uid, target))` 및 `done { can_send: true }`를 생성한다. (`start(2)`가 이미 수락된 상태에서 뒤늦게 도착한 `done(1)`은 `can_send: false`이며 자격을 만들지 않는다.)
    - 제어 루프가 `send_enter(conn_gen, uid)`를 수신한 **즉시** `RemoteSendState`를 잠가 `!recording && finalizing_count == 0 && !enter_pending && sendable == Some((conn_gen, uid, target))`을 검증하고 **그 자리에서 `sendable.take()`로 자격을 선소비 + `enter_pending = true` 설정**한다. 조건 불충족 시 FIFO에 넣지 않고 즉시 `notice(error, ...)`를 회신한다. 통과 시에만 `RemoteDeliveryCmd::SendEnter { target, conn_gen, uid, conn_stop }`을 FIFO에 넣고, 워커가 `!dirty_submit_targets.contains(&target)` 확인 후 `inject_enter_guarded(target, &app_stop, &conn_stop, &AtomicBool::new(false))`를 실행하며 **성공·실패·취소 모든 종료 경로에서 `enter_pending = false`로 해제**한다(부분 전송 후 재시도 불가).
    - **원격 dirty 판정 통일 (B2 해결)**: 원격 모드에서는 `opts.submit` 여부와 무관하게 부분 입력(`ever_typed` / `partial: true`) 후 실패·취소·연결 끊김이 발생하면 해당 대상을 `dirty_submit_targets`에 등록한다. 원격 일괄 모드는 `inject_text` 대신 `inject_live_revision(0, ...)`(또는 `inject_text_guarded_detailed`)을 사용해 `partial` 정보를 보존한다. `--submit` 활성 시 자동 제출 실패에서도 수동 버튼을 활성화하지 않는다.
    - **토큰 전파 (B4 해결)**: 원격 live·일괄 본문 주입(`inject_live_revision`)에는 `&conn_stop`(앱 종료 시에도 함께 stop됨)과 `&utterance_stop`을 전달하고, 자동/수동 `inject_enter_guarded`에는 `&app_stop`과 `&conn_stop`을 전달해 앱 종료·연결 교체·단일 발화 취소 어느 경로에서도 즉시 중단되게 한다.
    - 원격 일괄 전달 루프에서 `DictationError::Cancelled`는 `is_shutdown_requested(&app_stop)`일 때만 워커를 종료하고, 단일 발화·연결 취소는 알림 후 다음 작업으로 계속 진행한다.
- **커밋 기준 `draft` 회신 (B6 해결)**:
  - `--live --remote`에서 모바일 `draft`는 `LiveDraftTracker::apply`가 **`Ok(())`로 커밋된 직후에만** 갱신한다.
  - 확정 미리보기 꼬리는 `plan_revision`이 정규화한 `new_final`을 누적한 최근 구간으로 유지하고, 미확정 미리보기는 실제 타이핑된 `tracker.typed_tail`과 일치시킨다(번역 `--to` 원문 fallback은 미확정 입력이 아니므로 PC 입력으로 오인되지 않도록 생략).
  - 마지막 `deferred_final_delta`는 `wait()` 성공 및 종료 정산 `apply` 성공 후에만 `draft`와 `done`에 반영한다.
- **QR 및 배너 출력 (B9·B7 해결)**:
  - `io::stdout().is_terminal()`이 `false`(리디렉션/파이프)이면 QR과 페어링 URL(토큰 포함)을 출력하지 않고 터미널 실행 필요 오류로 종료한다.
  - `QrCode::new(url)` 생성 후 `width = qr.width()`로 실제 필요 콘솔 크기 `(width + 8) cols × ceil((width + 8) / 2) rows` (4모듈 quiet zone 유지, 반블록 렌더링)를 `ratatui::crossterm::terminal::size()`와 비교한다.
  - 일반 배너를 먼저 출력하고 **QR은 맨 마지막에 출력**한다. 콘솔이 작으면 `"Widen/enlarge terminal to display QR, or open URL manually:"` 안내와 URL을 출력한다(80×24 스캔 보장 문구 삭제, PSK·여백 축소 금지).

---

## 6. 모바일 정적 HTTPS 웹 리모컨 (`remote-web/`, B1·B5·B8·B10 해결)

- **구성 파일**:
  1. `remote-web/go.mod`, `remote-web/go.sum`, `remote-web/main_js.go`, `remote-web/LICENSE-TAILCAT`:
     - Go **1.27.4** + `github.com/tailscale/tailcat v0.8.0`.
     - `tailcat/web/main_js.go` (`v0.8.0`)의 `tailcatDial({ addr, port: 1, derpMapURL })` + `makeJSConn` + `defer handler.Release()` (Promise 메모리 누수 수정본) 적용.
  2. `remote-web/web/pcm-worklet.js`:
     - `AudioWorkletProcessor`에서 입력 블록 길이(`inputs[0][0].length`)를 동적으로 읽고, **블록 간 분수 위상 누산기(`phase`)와 직전 샘플(`prevSample`)을 보존**해 하드웨어 `sampleRate`(44.1kHz / 48kHz 등) → 16,000 Hz 선형 리샘플링 오차 누적을 방지한다(B8 해결).
     - 320샘플(20 ms) `Int16LE` 청크를 출력하며, `flush` 제어 메시지 수신 시 잔여 샘플을 즉시 내보낸 뒤 완료를 알린다.
  3. `remote-web/web/index.html`, `remote-web/web/style.css`, `remote-web/web/app.js`:
     - 무빌드 순수 HTML/CSS/ES Module, top-level `await` 미사용(`async function init()` 내부 초기화로 Chrome 80+ / Safari 16.4+ 호환).
     - 진입 시 `#c=<tc>&t=<token>` 파싱 직후 `history.replaceState(null, "", location.pathname)` 호출(초기 파싱 후 현재 URL에서 제거).
     - **송수신 직렬화 및 발화 경계 순서 보장 (B5 해결)**: 모든 브라우저 쓰기(`hello`, `start`, PCM, `stop`, `cancel`, `send_enter`)는 단일 유계 FIFO 큐(상한 예: 250 PCM 청크)로 직렬화한다. Worklet 캡처는 발화별 `captureGen` 번호로 태깅하며, `pointerup(1)` 즉시 해당 발화의 PCM 생산을 닫고 잔여 PCM과 `stop(1)`이 순서대로 송신 FIFO에 들어갈 때까지 다음 Hold `pointerdown(2)` 시작을 보류한다(Soniox 정산 완료까지는 기다리지 않는다). 취소 시에는 `captureGen`을 즉시 증가시켜 이전 Worklet의 잔여 콜백을 폐기하고 `cancel`을 전송한다. 수신은 단일 `read()` 루프가 TCP 분할/병합 버퍼를 조립해 5바이트 프레임을 디코딩한다.
     - **2단계 마이크 준비 + Pointer Capture Hold (B8 해결)**:
       - 첫 화면에 **`Tap to Enable Microphone`** 버튼을 두고, 사용자의 탭(`click`/`pointerup` 활성화)으로 `AudioContext` 생성/`resume()` + `getUserMedia({ audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true } })` 권한 승인을 먼저 완료한다(첫 Hold 도중 권한 팝업이 떠서 손가락 해제 이벤트가 역전되는 버그 원천 차단).
       - 마이크가 준비된 뒤 하단 **`Hold to Speak`** + **`Send ↵`** + **`Cancel`** 버튼 활성화(`Send ↵` 클릭 직후부터 `sent_enter` 또는 `notice(error)` 수신까지 `Hold to Speak`과 `Send ↵`를 모두 비활성화해 Enter 대기 중 새 녹음 진입을 UI에서도 차단).
       - Hold는 `activePointerId` + `setPointerCapture(e.pointerId)`로 추적: `pointerup` → 정상 `stop`, `pointercancel` / `visibilitychange(hidden)` / 오디오 트랙 `ended` → `cancel` 전송 및 로컬 캡처 정리.
       - 연결 중 `navigator.wakeLock?.request('screen')` 요청(거절 시 무시하고 정상 동작, `visibilitychange(visible)` 시 재요청).
  4. `remote-web/build.sh` & `.github/workflows/remote-pages.yml` (B10 해결):
     - `build.sh`: `GOOS=js GOARCH=wasm go build -trimpath -ldflags="-s -w" -o dist/main.wasm .`, `gzip -9`, **`cp "$(go env GOROOT)/lib/wasm/wasm_exec.js" dist/wasm_exec.js`**, `web/*`·`LICENSE-TAILCAT`·`.nojekyll` 복사(`PAGES_BUILD=1`이면 비압축 `main.wasm` 제거).
     - `.github/workflows/remote-pages.yml`: `actions/setup-go`에 `go-version-file: remote-web/go.mod`, `working-directory: remote-web`, Pages 배포 잡에 `permissions: { contents: read, pages: write, id-token: write }` 및 `environment: name: github-pages` 설정.
     - **출시 전제 조건**: 공개 저장소 `Shinick-Han/rtt`에서 GitHub Settings → Pages 소스를 GitHub Actions로 활성화하고 `https://shinick-han.github.io/rtt/` HTTP 200 배포를 확인한다.

---

## 7. Phase 0 실기 검증 항목

1. **PC `tailcat v0.8.0` 사이드카 검증**: Windows에서 `tailcat --key=new --json serve 1:127.0.0.1:<port>` stdout JSON 파싱, 루프백 포워딩, stderr 주소 비노출, Ctrl+C/오류 시 자식 프로세스 정리 확인.
2. **Android Chrome·iPhone Safari·iPad Safari WASM + DERP 연결**: 실제 배포된 GitHub Pages에서 `main.wasm.gz` + `wasm_exec.js` 로드, `tailcat.dev/derpmap.json` CORS, `tailcatDial` 연결 시간 및 PCM(32 KB/s) 왕복 지연·정체 실측.
3. **모바일 16kHz 위상 연속 리샘플링 실측**: 44.1kHz/48kHz 하드웨어 기기에서 1초 입력당 16,000샘플 비율 확인 및 한영 혼용 Soniox 실시간 전사 품질 확인.
4. **터치 Hold·권한·`Send ↵` 실기 검증**: 첫 탭 마이크 승인 후 `Hold to Speak` → `pointerup` / `pointercancel` → PC 커서 실시간 입력 → `Send ↵` 1회 제출 → 중복 탭 차단 확인.

---

## 8. 수정·추가 파일 목록

1. `Cargo.toml`, `Cargo.lock` — `[workspace.dependencies]`에 `qrcode = { version = "0.14", default-features = false }`, `getrandom = "0.4"` 추가.
2. `crates/rtt-runtime/Cargo.toml` — `base64.workspace = true`, `getrandom.workspace = true` 추가.
3. `crates/rtt-runtime/src/dictate.rs` — `meter: Option<WasapiActivityMeter>`, `start_external` / `start_external_streaming` / 테스트용 `start_external_with` 추가, 기존 테스트 `295–326` 갱신.
4. `crates/rtt-runtime/src/remote.rs` *(신규)* — 루프백 TCP 프레이밍 서버, `getrandom::fill` 토큰, `tailcat v0.8.0` 사이드카(`ChildGuard`, `env_remove`, stderr 드레인·필터), 비차단 인증·연결 교체·송신 큐, PCM 패커, 단위 테스트.
5. `crates/rtt-runtime/src/lib.rs` — 문서 주석 포함 `pub mod remote;` 노출.
6. `crates/rtt-tui/Cargo.toml` — `qrcode.workspace = true` 추가.
7. `crates/rtt-tui/src/cli.rs` — `--remote` 파싱, `rctrl` 조기 반환 앞 충돌 검사, 지역 변수 `hotkey_explicit`, 리터럴 테스트(`885–892`)·도움말 갱신.
8. `crates/rtt-tui/src/dictate.rs` — 콘솔 크기 검사 QR 출력, 단일 FIFO 원격 전달 워커(`(conn_gen, uid)` + `latest_started` + `last_sendable` 선소비 + 원격 dirty 통일 + 커밋 기준 `draft`), 단위 테스트.
9. `README.md` — `rtt dictate --remote` 사용법, `tailcat >= 0.8.0` 설치(`scoop install tailcat`), 공용 DERP 릴레이/보안 안내 추가.
10. `remote-web/` (`go.mod`, `go.sum`, `main_js.go`, `LICENSE-TAILCAT`, `build.sh`, `web/index.html`, `web/style.css`, `web/app.js`, `web/pcm-worklet.js`) & `.github/workflows/remote-pages.yml` *(신규)*.

---

## 9. Added Guards & Left Out (`anti-defensive-build` §5)

### Added Guards

| Guard | 일반 사용 중 발동 조건 | 사용자 결과 |
|---|---|---|
| `127.0.0.1:0` 루프백 전용 바인딩 + `tailcat --key=new` (PSK) + 16바이트 `getrandom::fill` 토큰 첫 프레임 상수-시간 검증 (5초 전체 데드라인, 비차단 인증 스레드) | 원격 접속 또는 PC 내 타 로컬 프로세스의 포트 접속 | 미인증 접속이 기존 세션·정상 재접속을 막지 않고 즉시 차단 |
| `env_remove(SONIOX_API_KEY, OPENAI_API_KEY, TAILCAT_ADDR_FILE, TAILCAT_DERPMAP_URL)` + stderr 주소 필터링 + TTY 전용 QR 출력 | `rtt dictate --remote` 실행 및 오류·파이프 리디렉션·커스텀 DERP 환경변수 존재 시 | 자식 프로세스·로그·리디렉션 출력에 비밀키·세션 주소 미노출, PC·모바일 DERP 맵 일치 |
| URL `#fragment` 전달 + 초기 파싱 후 `history.replaceState` 제거 | QR 스캔으로 모바일 웹 열기 | 정적 호스팅 HTTP 요청과 현재 주소창에서 `tc...`·토큰 제거 |
| 인증 성공한 새 연결의 기존 세션 교체 + 연결별 `conn_stop` 전파 + 끊김 시 0-Backspace 취소 | 폰 화면 꺼짐·Wi-Fi↔5G 전환·재접속 | half-open 연결에 막히지 않고 구 연결의 녹음·정산·Enter까지 즉시 취소 |
| 프레임 상한(JSON 4 KiB, PCM 6400B·짝수, 불완전 EOF 거부) + `sync_channel(250)` + 브라우저 FIFO 송신 큐 상한 + 최신 `draft` 병합 | 비정상 프레임, 네트워크 정체, 느린 모바일 수신 | 메모리 폭주·PCM 순서 역전·PC 전달 워커 블로킹 차단 |
| 공유 `RemoteSendState` 즉시 검증·선소비 + 단일 FIFO 워커 + 원격 `dirty_submit_targets` 상시 기록 + `conn_stop` 전파 | 연속 발화 중 `done` 지연, 정산 중 `Send ↵`, 연타, 부분 입력 후 재시도, 연결 교체, 포커스 변경 | 이전 발화 부활·정산 중 조기 통과·중복 Enter·부분 잔여 문장 제출·구 연결 지연 입력 차단 |
| 커밋된 revision 기준 `draft` 갱신 + 직렬화 4 KiB 맞춤 표시 축약 | `--live --to` 원문 fallback, `wait()` 실패, 장문 발화 | 모바일 미리보기와 PC 실제 입력 일치, 장문 시에도 PC 입력 무손실 |
| `ChildGuard` 즉시 소유(`kill`/`wait`) + 시작 대기 중 `ctrl_c_requested()` 폴링 + stderr 드레인 | 시작 실패, Ctrl+C, 장시간 사용 | 고아 `tailcat` 프로세스 및 Windows 파이프 교착 방지 |
| 첫 탭 마이크 준비 분리 + `pointerId` capture(`pointerup` 종료 / `pointercancel`·이탈 취소) + 위상 연속 Worklet 리샘플링 | iOS/Android 최초 권한 팝업, 앱 전환, 44.1/48kHz 기기 | 권한 팝업 뒤 유령 녹음 및 시간 오차 누적 방지 |
| `qr.width()` 기반 콘솔 크기 검사 + 마지막 줄 출력 | 작은 터미널 창에서 실행 | 깨진 QR 대신 창 확대 안내와 URL 제공 |

### Left Out, and the Result (의도적 제외)

- **`--remote-url`·`--tailcat` CLI 플래그**: 제외 → v1은 공식 GitHub Pages URL과 `PATH`의 `tailcat`으로 단순화.
- **모바일 `Hold/Toggle` 전환 스위치·`navigator.vibrate`·`ping`/`pong` 하트비트**: 제외 → 요청된 **Hold PTT + Send + Cancel** 핵심 동선에 집중(연결 손실은 TCP/DERP EOF 및 인증 재접속 교체로 처리).
- **`tailcat.exe` npm 번들링**: 제외 → `@bitefoundry/rtt` 4개 파일 계약 유지, 사용자는 `scoop install tailcat` 1회 설치.
- **자체 DERP 릴레이 서버 운영**: 제외 → Tailscale 공용 DERP 사용(가용성·속도 한계 존재, Phase 0 실측 후 필요 시 별도 검토).
- **네이티브 앱(Flutter/Expo)·물리 볼륨키 PTT**: 제외 → 앱 설치·심사 없이 브라우저로 Android·iPad 즉시 검증.
- **모바일 초안 편집·`Backspace` 버튼·다중 동시 기기·WebRTC 미디어**: 제외 → 엄지 3버튼과 단일 encrypted PCM 스트림으로 단순화.

---

## 10. 테스트 및 검증 계획

1. **`crates/rtt-runtime/src/remote.rs`**:
   - 프레이밍(JSON 4 KiB 초과, 홀수/6400B 초과 PCM, 불완전 헤더/본문 EOF 거부), `hello` 토큰 상수-시간 검증·5초 전체 데드라인·비차단 미인증 거부·인증 재접속 교체(`conn_stop` 전파).
   - `i16` LE → 320샘플 패킹·꼬리 0-패딩 flush·`Full`/`Disconnected` 실패 전파, `tailcat --json` 파싱·stderr 주소 비노출·`ChildGuard` 정리, PC→모바일 4 KiB 직렬화 축약 및 `draft` 병합.
2. **`crates/rtt-runtime/src/dictate.rs`**:
   - 오프라인 `start_external_with` 테스트로 정상 EOF, `capture_error` 우선, `abort()`/`cancel()` 검증.
3. **`crates/rtt-tui/src/cli.rs`**:
   - `--remote` 파싱, `--remote` + `--edit`/`--hold`/명시적 `--hotkey` 충돌 거부(`rctrl` 조기 반환 앞 검사), 기본 `rctrl` 허용, 80컬럼·영문 도움말 검증.
4. **`crates/rtt-tui/src/dictate.rs` (Codex 권장 핵심 회귀 포함)**:
   - `stop(1) → start(2) → done(1) → cancel(2) → send_enter(1)`에서 `done(1).can_send == false` 및 Enter 0회, 정산 중 도착한 `send_enter(1)` 즉시 거절.
   - 수동 `--live --remote` 부분 입력 취소 후 같은 창 정상 발화 시 `can_send: false` 및 `send_enter` 거부.
   - 원격 일괄 입력 2번째 청크 실패(`partial: true`) 후 같은 창의 자동·수동 Enter 차단.
   - 수정키 대기 중 `send_enter(1)` 동안 도착한 `start(2)` 거절(`enter_pending`) 및 인증 연결 교체(`conn_stop`)·Enter 부분 전송 후 2연타 차단.
   - 정산 중 연결 교체 후 구 연결의 `done`·`draft`·`stop`·`send_enter` 무효화.
   - `--live --to` 원문 fallback, 마지막 확정 패킷, `wait()` 실패 시 모바일 `draft` 일치.
5. **전체 게이트**: `pwsh -NoProfile -File scripts/check.ps1` (`ALL CHECKS PASSED`) + `remote-web/build.sh` (Go 1.27.4 WASM + `wasm_exec.js`) + GitHub Pages 배포(HTTP 200) + Phase 0 실기 4개 항목(Android Chrome·iPhone/iPad Safari) + Codex 독립 코드 검수.
