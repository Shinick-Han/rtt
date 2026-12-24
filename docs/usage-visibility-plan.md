# RTT 예산·사용량 가시성 구현 계획서 (v8)

## 1. 목표, 규모 및 거버넌스 (`anti-defensive-build`)

- **Goal**: (1) `rtt dictate`(Batch / `--live` / `--edit` / `--remote`)의 완료된 발화 예상 비용을 `<data_dir>/usage.json`에 자동 누적하고 터미널에 오늘 누적 비용을 함께 표시하며, (2) `rtt usage` CLI 서브커맨드로 오늘·최근 7일·이번 달·전체 누적 예상 사용량과 최근 일별 내역을 터미널에서 한눈에 확인하도록 한다.
- **기준 브랜치**: `rtt/dictate-remote` (`142e0cd`)에서 분기한 `rtt/usage-visibility` 브랜치에서 작업한다.
- **기존 계약 유지**:
  - 신규 직접 Cargo 의존성 **0개**, 신규 `unsafe` 코드 **0줄** (설치된 Rust `1.99.1`의 표준 `std::fs::File::try_lock()` / `try_lock_shared()` 사용).
  - `rtt-tui` 워크스페이스 의존성 경계(`scripts/check-deps.mjs`) 무변경 (`rtt-core`, `rtt-runtime`, `rtt-session-core`, `rtt-uicommon`).
  - `usage.json` 스키마(`{"YYYY-MM-DD": <f64>}`, 소수점 6자리 반올림) 및 `config.json` 스키마 무변경.
  - `rtt` 메인 TUI와 `rtt dictate`는 별도 single-instance 뮤텍스로 동시 실행을 지원하므로(`crates/rtt-runtime/src/dictate.rs:17`), 두 프로세스가 같은 날 또는 다른 날을 동시에 기록해도 손실이 없도록 고정 잠금 파일(`<data_dir>/usage.json.lock`)과 증분(delta) 저장 + 재시도 원장을 사용한다.
  - 기존 공개 진입점(`rtt-store::load_usage`/`save_day_cost`, `CostMeter` 기존 메서드, `ActiveUtterance::start`/`start_streaming`/`start_external`/`start_external_streaming`, `PendingUtterance::wait`) 시그니처와 동작을 깨뜨리지 않는다.
  - 사용자 대면 문자열·도움말·`README.md`는 영문 전용(`scripts/check-hangul.mjs`), CLI 도움말(`help_text()`, `usage_help_text()`)과 `rtt usage` 출력의 모든 줄은 80컬럼 이하를 유지한다.
- **Core budget**:
  - `Core: locked additive usage persistence in rtt-store (~90 lines), per-day delta CostMeter ledger and single stop-aware shutdown flush in rtt-pipeline (~70 lines), STT-worker async retry DictateCostRecorder and usage report formatting in rtt-runtime (~165 lines), rtt usage CLI dispatch (~35 lines), and dictate inline/edit cost display (~80 lines); about 440 lines total.`
  - 목표 순 제품 코드(테스트 제외): **395–550줄** (3배 중단선: **1,320줄**; 제품 코드와 테스트 코드는 별도 집계).
- **Don't**:
  - 신규 Cargo 크레이트나 `unsafe` Win32 FFI를 추가하지 않는다.
  - `config.json`을 읽거나(`max_hourly_usd` 출력 포함) 새 예산 필드·차단 게이트를 추가하지 않는다.
  - `rtt usage`에 요청되지 않은 플래그(`--days`, `--all`, `--json`, `--month`, `--reset`)를 추가하지 않는다(`-h`/`--help`만 지원).
  - `DictationError` 시그니처를 바꿔 취소/중단 발화 비용까지 추정하지 않는다.
  - `remote-web/` UI나 원격 와이어 프로토콜(`RemoteServerMsg::Done`)을 변경하지 않는다.
  - `ActiveUtterance::start*`·`PendingUtterance::wait`·`EditHost.wait`의 기존 시그니처를 깨뜨리지 않는다.

---

## 2. `usage.json` 원자적 누적 저장 및 동시 실행 보호 (`rtt-store` + `rtt-pipeline`)

### 2.1 `crates/rtt-store/src/usage.rs`, `crates/rtt-store/src/lib.rs`

기존 `load_usage`, `save_day_cost`, `save_usage_map`은 하위 호환성과 기존 테스트(`crates/rtt-store/tests/store_tests.rs:355`의 단일 파일 단언 포함)를 위해 무변경 유지한다. 모든 프로덕션 쓰기(`PipelineEngine`, `rtt dictate`)는 아래 신규 API를 사용한다.

- **유한 시간·중단 인지 잠금 헬퍼 (`acquire_lock_with_timeout`)**:
  - 기본 타임아웃 상수: `DEFAULT_USAGE_LOCK_TIMEOUT = Duration::from_millis(200)`, `USAGE_LOCK_POLL = Duration::from_millis(5)`.
  - 호출자가 `timeout: Duration`과 `stop: Option<&StopToken>`을 지정할 수 있게 한다(`rtt-store`는 이미 `rtt-core`에 의존).
  - `file.try_lock()`(쓰기) 또는 `file.try_lock_shared()`(읽기)를 5ms 간격으로 재시도하며:
    - `stop.is_some_and(StopToken::is_stopped)`이면 즉시 `StoreError::Io { path, source: io::Error::new(ErrorKind::Interrupted, "usage.json.lock wait cancelled") }`를 반환한다.
    - `timeout` 초과 시 `StoreError::Io { path, source: io::Error::new(ErrorKind::TimedOut, "timed out waiting for usage.json.lock") }`를 반환한다.
  - 참고: `timeout`은 **잠금 획득 대기 시간**을 제한한다. 잠금을 획득한 뒤의 동기 OS 파일 I/O(`sync_all()`, `rename()`) 자체는 강제 중단하지 않는다.
  - 잠금 파일 열기 시 `OpenOptions::new().create(true).write(true).truncate(false).open(&lock_path)`를 사용한다(`clippy::suspicious_open_options` 준수). 잠금 파일은 해제 시 unlink하지 않는다.
- **공개 함수 5개(내부 원문 맵 읽기 헬퍼 공유)**:
  1. `pub fn load_usage_strict(data_dir: &Path) -> Result<UsageLoadResult, StoreError>`
     - `usage.json.lock`이 이미 존재해 `File::open`이 가능하면 `acquire_lock_with_timeout(..., false, DEFAULT_USAGE_LOCK_TIMEOUT, None)`로 공유 잠금을 잡은 상태에서 읽는다(미존재·읽기 전용 디렉터리에서 새 파일·디렉터리 미생성).
     - `usage.json` 미존재(`ErrorKind::NotFound`) → `Ok(UsageLoadResult::default())`.
     - 그 외 읽기 I/O 오류 / 잠금 타임아웃 → `Err(StoreError::Io { .. })`.
     - **0바이트 파일** 포함 JSON 파싱 실패 → `Err(StoreError::Serialize(..))`.
     - 루트가 JSON 객체가 아님 → `Err(StoreError::Io { .. InvalidData .. })`.
     - 유효한 JSON 객체 내 비정상 값(문자열·음수·비유한)은 건너뛰고 유효 항목 + `notices` 반환(디스크 무수정).
  2. `pub fn load_day_cost_strict_within(data_dir: &Path, day: &str, lock_timeout: Duration, stop: Option<&StopToken>) -> Result<f64, StoreError>`
     - 공유 잠금(파일 존재 시, 잠금 대기에 `lock_timeout`과 `stop` 적용) 하에 원문 `serde_json::Map<String, Value>`를 동기 읽어 `day` 항목만 엄격 검사한다:
       - `usage.json` 미존재 또는 `day` 키 부재 → `Ok(0.0)`.
       - `map[day]`가 유한 `>= 0.0` 숫자 → `Ok(round_usd_6(n))`.
       - `map[day]`가 비정상 값(문자열·음수·비유한)이거나 파일 읽기/파싱/루트 오류 → `Err(StoreError)`.
  3. `pub fn load_day_cost_strict(data_dir: &Path, day: &str) -> Result<f64, StoreError>`
     - `load_day_cost_strict_within(data_dir, day, DEFAULT_USAGE_LOCK_TIMEOUT, None)` thin 래퍼.
  4. `pub fn add_day_cost_within(data_dir: &Path, day: &str, delta_usd: f64, lock_timeout: Duration, stop: Option<&StopToken>) -> Result<f64, StoreError>`
     - 무쓰기 경계는 이 함수 한 곳에서만 처리한다: `!delta_usd.is_finite() || delta_usd <= 0.0`이면 잠금 파일·디렉터리를 만들지 않고 `load_day_cost_strict_within(data_dir, day, lock_timeout, stop)`을 반환한다.
     - 양수 유한 `delta_usd`이면:
       1. `fs::create_dir_all(data_dir)` 후 `OpenOptions::new().create(true).write(true).truncate(false).open(&lock_path)`로 열고 `acquire_lock_with_timeout(..., true, lock_timeout, stop)` 획득.
       2. 잠금 보유 상태에서 `usage.json`을 원문 `serde_json::Map<String, Value>`로 읽고(미존재 → 빈 `Map`, 읽기 오류·0바이트·JSON 파싱 오류·비객체 루트 → `Err`), `map.get(day)`를 검사한다(`Some(_invalid)`면 덮어쓰지 않고 `Err(InvalidData)` 반환).
       3. `updated = round_usd_6(current + delta_usd)`로 **대상 `day` 키만** 갱신한다(`map`의 다른 모든 키·값은 비정상 항목을 포함해 원형 그대로 보존).
       4. `serde_json::to_string_pretty(&map)`을 기존 임시 파일 + `sync_all()` + `fs::rename`으로 원자적 교체한 뒤 잠금을 해제하고 `Ok(updated)`를 반환한다.
  5. `pub fn add_day_cost(data_dir: &Path, day: &str, delta_usd: f64) -> Result<f64, StoreError>`
     - `add_day_cost_within(data_dir, day, delta_usd, DEFAULT_USAGE_LOCK_TIMEOUT, None)` thin 래퍼.
- `DataStore` (`crates/rtt-store/src/lib.rs`)에 `add_day_cost` 및 `add_day_cost_within`을 추가하고 크레이트 루트에서 위 5개 함수를 re-export한다.

### 2.2 `crates/rtt-pipeline/src/cost.rs`, `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-pipeline/src/runtime.rs`

- **`CostMeter` 내부 일별 원장 (`pub(crate)` 메서드만 추가, 기존 공개 API 무변경)**:
  - `pending_days: BTreeMap<String, DayLedger>` (`DayLedger { own_usd: f64, persisted_micros: u64 }`)로 외부 지출 동기화와 자체 반올림 잔여분을 완전 분리한다.
  - `usd_to_micros(usd: f64) -> u64 { (usd * 1_000_000.0).round() as u64 }`.
  - `add_cost(usd, now)`: `self.session_usd += usd; self.today_usd += usd; self.pending_days.entry(self.current_day.clone()).or_default().own_usd += usd; self.dirty = true;`.
  - `check_rollover(now)`: 기존 반환값 `Option<(previous_day, previous_today_usd)>`과 `today_usd = 0.0`, `dirty = false`는 100% 유지하면서, `pending_days`에서 **이미 전액 저장 완료된(`usd_to_micros(l.own_usd) <= l.persisted_micros`) 과거 날짜만 정리**하고 미저장분이 남은 날짜는 유지한다.
  - `pub(crate)` 메서드 3개:
    - `pub(crate) fn pending_flushes(&self, past_only: bool) -> Vec<(String, u64)>`: 오래된 날짜 순으로 `delta_micros = usd_to_micros(l.own_usd).saturating_sub(l.persisted_micros) > 0`인 `(day, delta_micros)` 반환(`past_only == true`면 `day != self.current_day`만).
    - `pub(crate) fn mark_day_saved(&mut self, day: &str, flushed_micros: u64)`: `persisted_micros += flushed_micros`; 과거 날짜이고 잔여분이 0이면 `pending_days.remove(day)`; 당일이고 잔여분이 0이면 `self.dirty = false`.
    - `pub(crate) fn sync_today_usd(&mut self, disk_today_usd: f64)`: `disk_today_usd.is_finite() && disk_today_usd > self.today_usd`일 때만 `self.today_usd = disk_today_usd` 상향 동기화(`own_usd`·`persisted_micros` 무변경).
      - 메인 앱 상태바의 외부 지출 반영은 `PipelineEngine`이 자체 미저장분을 플러시할 때 일어난다(메인 앱이 지출 0인 유휴 상태에서는 디스크를 폴링하지 않는다).
- **`PipelineEngine` 및 `spawn_pipeline_with_prices` 실제 종료 경로 예산 준수 (B5-b, B15 해결)**:
  - `PipelineEngine`에 `stop: Option<StopToken>`과 `shutdown_flushed: bool`을 둔다(`build_engine`에서 `engine.with_stop_token(deps.stop.clone())`로 주입, 기존 `PipelineEngine::new` 시그니처 무변경).
  - **`runtime.rs:770–777` 깨우기용 `Tick`만 생략 (B15 해결)**:
    - `rx.recv_timeout(LOOP_TICK_SLICE)` 결과에서 `Ok(PipelineInput::Tick)`과 `Err(RecvTimeoutError::Timeout)`에 한해 `loop_stop.is_stopped()`면 즉시 `break`한다. 이미 수신된 `AudioBilled`·`UiCommand` 등 실제 이벤트는 버리지 않고 처리한다.
  - 단일 메서드 `flush_usage_days(&mut self, past_only: bool, shutdown_deadline: Option<Instant>) -> bool`:
    - `let pending = self.cost_meter.pending_flushes(past_only);`가 비어 있으면 `false` 반환.
    - **일반 플러시(`shutdown_deadline: None`)**: 날짜 루프 시작 전·매 날짜마다 `self.stop.as_ref().is_some_and(StopToken::is_stopped)`면 즉시 중단하고, `store.add_day_cost_within(&day, delta, DEFAULT_USAGE_LOCK_TIMEOUT, self.stop.as_ref())`를 호출해 잠금 대기 중 종료 신호가 오면 5ms 폴링 주기로 빠져나온다(`ErrorKind::Interrupted`는 오류 알림 없이 미저장분만 보존해 직후 `shutdown()`에 넘긴다).
    - **종료 플러시(`shutdown_deadline: Some(deadline)`)**: 매 날짜마다 남은 잠금 대기 예산 `rem = deadline.saturating_duration_since(Instant::now())`을 계산해 `rem.is_zero()`면 즉시 종료하고 1회 경고, 아니면 `store.add_day_cost_within(&day, delta, rem, None)`을 호출한다.
    - `Ok(updated)`: `mark_day_saved(&day, delta_micros)`; `day == self.cost_meter.current_day()`일 때만 `sync_today_usd(updated)`.
    - 비취소 `Err(err)`: `mark_day_saved` 미호출(미저장분 보존) + `usage_write_error_notified`로 1회 `UiUpdate::Notice`.
  - 8개 자정 롤오버 지점 중 비종료 7곳(`engine.rs:1346, 2472, 2737, 2919, 2999, 3019, 3207`): `self.flush_usage_days(true, None);`.
  - 15초 주기 틱(`engine.rs:3270`): `if now.saturating_elapsed_ms(self.last_usage_save_at) >= USAGE_SAVE_INTERVAL_MS && self.flush_usage_days(false, None) { self.last_usage_save_at = now; }`.
  - **`shutdown()` 1회 실행 보장 (`engine.rs:1255–1266, 1805–1807`, `runtime.rs:793–798`)**:
    - `shutdown()`의 사용량 플러시는 `if !self.shutdown_flushed`로 **정확히 1회만** 실행한다(`self.shutdown_flushed = true; let deadline = Instant::now() + Duration::from_millis(250); ... self.flush_usage_days(false, Some(deadline));`).

---

## 3. `rtt dictate` 비동기 재시도 비용 기록 및 `rtt usage` 요약 (`rtt-runtime`)

### 3.1 `crates/rtt-runtime/src/dictate.rs`

- **핵심 설계**:
  - **`ActiveUtterance` / `PendingUtterance` 구조체 필드·`worker` 반환 타입(`Result<DictationResult, DictationError>`)·`abort()`·`PendingUtterance::wait()`·기존 공개 진입점 4개(`start`, `start_streaming`, `start_external`, `start_external_streaming`)를 모두 무변경 유지한다**(기존 `rtt-runtime/src/dictate.rs:343–438` 테스트 무수정).
  - **기준 잔액 시드 경로 통일 (B6-a-2 해결)**:
    - `DictateCostRecorder::new(data_dir: PathBuf) -> Arc<Self>` 생성 시 오늘 날짜(`current_local_date()`)에 대해 `load_day_cost_strict(&data_dir, &today)`로 초기 기준 잔액을 1회 시드한다(`Ok(usd)` → `saved_by_day.insert(today, usd)`, `Err(_)` → 미시드).
    - **자정 직후(발화 진행 중 포함) Batch / Live / Remote 공통 선제 시드**:
      - `start_*utterance(...)` 호출 시 현재 날짜 `request_seed_day(current_local_date())`를 요청한다.
      - 또한 Batch(`dictate.rs:168–193`), Live(`dictate.rs:393–401`), Remote(`dictate.rs:1263–1268`)의 기존 20ms 제어 루프 매 반복에서도 `cost_recorder.check_day_rollover(&mut last_day)`를 호출해 날짜가 바뀌면 즉시 `request_seed_day(new_day)`를 호출한다(`23:59:58`에 시작해 `00:00:03`에 끝나는 발화도 자정 직후 20ms 안에 백그라운드 기록 스레드가 새 날짜 기준 잔액을 미리 시드).
      - `--edit` 자정 전환 시에는 `sync_cost_display()`에서 `seed_day_if_missing(day)`로 즉시 동기 시드한다.
  - **STT 워커는 디스크 I/O 없이 정수 micro-USD만 즉시 적재한다**:
    - `thread::spawn` 직전 `WorkerGuard`를 생성해 STT 스레드로 이동(`workers_alive += 1`).
    - STT 워커가 `transcribe_soniox_utterance_with_updates(..., &options, ...)`에서 `Ok(res)`를 반환한 직후 `let day = current_local_date(); let micros = estimate_dictation_micros(&options, res.audio_ms); recorder.enqueue(day, micros);`를 호출한다(순수 메모리 `Mutex` 연산).
    - 그 직후 `WorkerGuard`가 drop(`workers_alive -= 1` + `cvar.notify_all()`)되며 STT 스레드가 반환하므로 선행 `PendingUtterance::wait()`, `delivery_worker.join()`, `Editor::shutdown()`이 디스크 I/O에 블로킹되지 않는다.
  - **단일 백그라운드 기록 스레드 (`rtt-dictate-usage`) + 날짜별 `u64` 원장 + 실패 우회 및 종료 1회 재시도 (`B5-c`, `B14`, `B14-a`, `C7–C12`)**:
    - `RecorderInner`는 아래 상태를 `Mutex<RecorderState>` + `Condvar`로 관리한다:
      - `workers_alive: usize`
      - `seed_day: Option<String>` (자정 전환/새 날짜 발화 시작 시 백그라운드 시드 요청 날짜)
      - `pending_micros_by_day: BTreeMap<String, u64>` (날짜별 미저장 정수 micro-USD; 저장 중에도 키를 유지하고 성공 시에만 차감)
      - `deferred_days: HashSet<String>` (이번 회차에서 비타임아웃 오류로 실패해 잠시 건너뛸 날짜; 해당 `day`의 새 `enqueue` 또는 `finish_by` 시작 시 1회 초기화)
      - `saved_by_day: BTreeMap<String, f64>` (날짜별 기준 잔액 또는 최신 저장 성공 반환값)
      - `failed_days: HashSet<String>` (날짜별 비타임아웃 저장 실패 집합)
      - `shutdown_deadline: Option<Instant>`
      - `closed: bool`
      - `warned: bool`, `unreported_error: Option<String>`
    - 기록 스레드 루프:
      - 먼저 `pending_micros_by_day`에서 `!deferred_days.contains(day)`인 가장 오래된 `(day, snapshot_micros)`와 **시작 시점의 종료 모드 `let started_in_shutdown = state.shutdown_deadline.is_some();`**를 함께 스냅샷한 뒤, `Mutex`를 해제하고 `add_day_cost_within(&data_dir, &day, snapshot_micros as f64 / 1_000_000.0, lock_timeout, None)`를 실행한다:
        - 일반 실행 중(`!started_in_shutdown`): `lock_timeout = 200ms`. `ErrorKind::TimedOut`(단순 잠금 경합)이면 `pending_micros_by_day`를 그대로 둔 채 50ms 대기(종료 신호 시 즉시 깨어남) 후 자동 재시도한다.
        - **비타임아웃 오류 처리(B14-a 해결)**:
          - `failed_days.insert(day.clone())`, `saved_by_day.remove(&day)`, `!warned && unreported_error.is_none()`이면 `unreported_error = Some(err)` 저장.
          - 만약 **`!started_in_shutdown && state.shutdown_deadline.is_some()`**(일반 저장 도중 종료 요청이 들어와 `finish_by()`의 `deferred_days.clear()`와 겹친 경우)이면 `deferred_days`에 **넣지 않고** 즉시 루프 다음 반복에서 종료 모드(`started_in_shutdown = true`)로 정확히 1회 최종 재시도한다.
          - 그 외(여전히 일반 실행 중이거나 `started_in_shutdown == true`인 최종 종료 재시도 자체가 실패한 경우)에는 `deferred_days.insert(day)` + `cvar.notify_all()` 후 루프 다음 반복으로 넘어가 다른 정상 날짜를 계속 저장한다.
        - 성공 `Ok(updated)`: `pending_micros_by_day`의 해당 날짜에서 최초 스냅샷 `snapshot_micros`만 차감(0이 되면 키 제거), `failed_days.remove(&day)`, `deferred_days.remove(&day)`, `saved_by_day.insert(day, updated)`, `cvar.notify_all()`.
        - 종료 모드(`started_in_shutdown`): `lock_timeout = deadline.saturating_duration_since(Instant::now())`. 남은 시간이 0이면 루프를 멈추고 `!deferred_days` 미저장 항목이 남아 있으면 `unreported_error`에 타임아웃 오류를 기록한 뒤 `cvar.notify_all()`.
      - 처리할 `!deferred_days` 저장 항목이 없고 `state.seed_day.take()`가 `Some(day)`이면(종료 중이 아니고 해당 `day`가 여전히 `!saved_by_day && !failed_days && pending == 0`일 때) `Mutex`를 해제하고 `load_day_cost_strict(&data_dir, &day)`를 실행한다. 다시 락을 잡아 **`!state.saved_by_day.contains_key(&day) && !state.failed_days.contains(&day)`만 확인**하고 `Ok(usd)` → `saved_by_day.insert(day, usd)`로 시드한다(**C12 반영**: 단일 기록 스레드 자신이 조회하는 동안 새로 `enqueue`된 `pending`은 디스크에 쓰일 수 없으므로 `pending == 0` 재검사를 생략해 정상 조회한 기준 잔액을 보존).
    - `Drop for DictateCostRecorder`가 `closed = true; cvar.notify_all();`를 호출해 테스트에서도 스레드 누수 없음.
- **공개 함수 및 타입**:
  1. `pub fn estimate_dictation_micros(options: &DictationOptions, audio_ms: u64) -> u64`
     - `options.model`이 비어 있으면 `rtt_stt::DEFAULT_SONIOX_STT_MODEL` (`"stt-rt-v6"`), 아니면 `options.model.as_str()`; `native_translation = options.translate_to.is_some()`.
  2. `pub fn current_local_date() -> String`
  3. `#[derive(Debug, Clone, Copy, PartialEq)] pub enum TodayCost { Amount(f64), Failed, Unchanged }`
  4. `DictateCostRecorder` 공개 메서드:
     - `pub fn new(data_dir: PathBuf) -> Arc<Self>` (생성 시 오늘 날짜 기준 잔액 1회 시드)
     - 기존 4개 진입점에 대응하는 기록기 연결 메서드 4개(프로덕션 호출부 5곳: `dictate.rs:217, 417, 1248, 1251`, `dictate_edit.rs:362`; 각 메서드 호출 시 `request_seed_day(current_local_date())` 수행):
       - `pub fn start_utterance(self: &Arc<Self>, api_key: SecretText, options: DictationOptions, app_stop: StopToken) -> Result<ActiveUtterance, String>`
       - `pub fn start_streaming_utterance(self: &Arc<Self>, api_key: SecretText, options: DictationOptions, app_stop: StopToken) -> Result<(ActiveUtterance, mpsc::Receiver<DictationUpdate>), String>`
       - `pub fn start_external_utterance(self: &Arc<Self>, api_key: SecretText, options: DictationOptions, audio_rx: mpsc::Receiver<SttAudioFrame>, conn_stop: StopToken) -> Result<ActiveUtterance, String>`
       - `pub fn start_external_streaming_utterance(self: &Arc<Self>, api_key: SecretText, options: DictationOptions, audio_rx: mpsc::Receiver<SttAudioFrame>, conn_stop: StopToken) -> Result<(ActiveUtterance, mpsc::Receiver<DictationUpdate>), String>`
     - `pub fn request_seed_day(&self, day: String)` 및 `pub fn check_day_rollover(&self, last_day: &mut String)`:
       - `request_seed_day`: `day`가 `saved_by_day`, `failed_days`, `pending_micros_by_day`(> 0)에 모두 없으면 `state.seed_day = Some(day); self.inner.cvar.notify_all();`로 대기 중인 기록 스레드를 즉시 깨운다.
       - `check_day_rollover`: `let today = current_local_date(); if today != *last_day { *last_day = today.clone(); self.request_seed_day(today); }`.
     - `pub fn seed_day_if_missing(&self, day: &str)` (`--edit` 자정 전환 시 동기 호출, 공유 잠금 대기 최대 200ms):
       - 다른 스레드에서 실행되므로 조회 전·후 모두 `saved_by_day`, `failed_days`, `pending_micros_by_day`(> 0) 세 상태가 비어 있을 때만 `Ok(usd)` → `saved_by_day.insert(day, usd)`로 시드한다.
     - `pub fn today_cost(&self, day: &str) -> TodayCost` (순수 메모리 비블로킹 조회):
       - 단일 `Mutex` 스냅샷에서 `failed_days.contains(day)` → `TodayCost::Failed`; `saved_by_day.get(day)` → `Some(&saved)` → `TodayCost::Amount(saved + state.pending_micros_by_day.get(day).copied().unwrap_or(0) as f64 / 1_000_000.0)`; 그 외 → `TodayCost::Unchanged`.
     - `pub fn resolve_today_cost(&self, day: &str, stop: &StopToken, wait_limit: Duration) -> TodayCost` (Batch / Live / Remote 완료 줄 표시용):
       - 단일 `deadline = Instant::now() + wait_limit`(100ms, 잠금 대기 및 `Condvar` 대기 예산; OS 파일 읽기 완료 자체는 강제 중단하지 않음) 안에서:
         1. `day`에 `!deferred_days.contains(day)`인 미저장 `u64`가 있으면 `cvar`에서 최대 `deadline`까지(`stop.is_stopped()` 또는 저장 완료 시 즉시 복귀) 대기한다.
         2. 단일 스냅샷에서 `failed_days.contains(day)` → `TodayCost::Failed`; `saved_by_day.get(day)` → `Some(&saved)` → `TodayCost::Amount(saved + state.pending_micros_by_day.get(day).copied().unwrap_or(0) as f64 / 1_000_000.0)`.
         3. `saved_by_day`에 `day` 캐시가 없는 경우(다른 스레드 동기 조회이므로 `pending == 0` 재검사 유지):
            - `state.pending_micros_by_day.get(day).copied().unwrap_or(0) > 0`이면 `TodayCost::Unchanged` 반환.
            - `pending == 0`일 때만 락을 풀고 남은 잠금 대기 예산 `rem = deadline.saturating_duration_since(Instant::now())`으로 `load_day_cost_strict_within(&data_dir, day, rem, Some(stop))`를 동기 조회한다. 다시 락을 잡아 해당 `day`의 세 상태만 재확인한다:
              - `failed_days.contains(day)` → `TodayCost::Failed`.
              - `saved_by_day.get(day)` → `Some(&saved)` → `TodayCost::Amount(saved + current_pending_usd)`.
              - `pending_micros_by_day.get(day).copied().unwrap_or(0) > 0` → `TodayCost::Unchanged`.
              - `Ok(disk_base)`(세 상태 모두 비어 있음) → `saved_by_day.insert(day.to_string(), disk_base)` 후 `TodayCost::Amount(disk_base)` 반환.
              - `Err(TimedOut | Interrupted)` → `TodayCost::Unchanged`; 그 외 오류 → `TodayCost::Failed`.
     - `pub fn take_unreported_error(&self) -> Option<String>` (실제 화면/콘솔에 출력하기로 결정된 순간에만 소비).
     - `pub fn finish_by(&self, deadline: Instant) -> Option<String>`:
       - 종료 요청 시점에 생성된 단일 `deadline`을 받아 `shutdown_deadline = Some(deadline)` 설정, `deferred_days.clear()` 후 `cvar.notify_all()` 호출(종료 중 시작된 시도에서 실패하거나 일반 시도 중 종료가 겹쳐 1회 최종 재시도 후 실패한 날짜만 `deferred_days`에 재등록 + `cvar.notify_all()`).
       - `workers_alive == 0 && !has_eligible_pending(state)`가 될 때까지 `deadline`까지만 `cvar.wait_timeout_while` 대기한다(`deadline` 만료 시 스레드를 추가 `join`하지 않고 즉시 복귀).
       - `!warned` 상태에서 `unreported_error.take()`가 있으면 반환하고, 없고 아직 `has_eligible_pending`이 남아 있으면 `Some("timed out waiting for usage.json save".to_string())` 반환.

### 3.2 `crates/rtt-runtime/src/usage.rs` (신규 모듈, `rtt-runtime/src/lib.rs`에서 공개)

- `pub struct UsageReport { pub text: String, pub notices: Vec<String> }`
- `pub fn format_usage_report_for_data_dir(data_dir: &Path) -> Result<UsageReport, String>`
  - `rtt_store::load_usage_strict(data_dir)` 호출(읽기 오류·잠금 타임아웃·0바이트 포함 손상 JSON·비객체 루트 시 `usage.json` 경로를 포함한 실행 가능한 `Err` 반환; 파일 미존재는 빈 맵). `config.json`은 읽지 않는다.
  - 현재 로컬 날짜 `today = timestamp_to_offset_datetime(SystemClock.now(), local_utc_offset()).date()`.
  - 순수 함수 `format_usage_report(&loaded.days, today, loaded.notices)` 호출.
- **날짜 필터링 및 출력 계약 (`format_usage_report`)**:
  - 키는 엄격한 ASCII `YYYY-MM-DD`를 `time::Date`로 파싱한다.
    - 파싱 실패 키 → 집계 제외 + `notices`에 `Skipped N invalid date entries in usage.json.` 추가.
    - **미래 날짜(`date > today`)** → `Today` / `Last 7 days` / `This month` / `All time` / `Recent days` 전체에서 제외 + `notices`에 `Skipped N future date entries in usage.json.` 추가(원본 `usage.json` 키는 보존).
  - 집계 버킷(모든 금액 `$X.XXXX` 소수점 4자리 고정):
    - `Today (YYYY-MM-DD)`: `date == today`
    - `Last 7 days`: `today - 6 days <= date <= today` (`today.checked_sub(time::Duration::days(6))`)
    - `This month (YYYY-MM)`: `date.year() == today.year() && date.month() == today.month() && date <= today`
    - `All time (N days)`: `date <= today`인 유효 날짜 전체 합계, `N`은 그중 `usd > 0.0`인 날 수
  - `Recent days (last 7 with usage)`: `date <= today && usd > 0.0`인 유효 날짜 중 최신 최대 7일을 **오래된 날짜 → 최신 날짜(오늘이 맨 아래)** 순으로 출력하고, 표시된 날 중 최댓값 대비 비례 ASCII 막대(최대 16칸 `#`, 양수면 최소 1칸)를 붙인다. 오늘 날짜 행에는 `(today)` 표기.
  - 유효 사용량이 0건이면 요약 블록 아래에 `No usage recorded yet.` 출력.
  - `Source:` 긴 경로 줄은 생략해 **모든 출력 줄이 항상 80컬럼 이하**임을 보장한다.
  - 예시 출력:
    ```text
    RTT Usage (local estimate)

      Today (2026-12-24)      $0.0142
      Last 7 days             $0.0890
      This month (2026-12)    $0.4125
      All time (14 days)      $1.2340

    Recent days (last 7 with usage):
      2026-12-18              $0.0120  #########
      2026-12-19              $0.0045  ###
      2026-12-20              $0.0210  ################
      2026-12-24  (today)     $0.0142  ###########
    ```

---

## 4. `rtt usage` CLI 서브커맨드 (`rtt-tui`)

### 4.1 `crates/rtt-tui/src/cli.rs`, `crates/rtt-tui/src/lib.rs`

- `#[derive(Debug, Clone, Default, PartialEq, Eq)] pub struct UsageCliArgs { pub help: bool }` 추가, `CliArgs`에 `pub usage: Option<UsageCliArgs>` 추가.
  - **공개 구조체 영향(B8)**: `CliArgs`는 공개 구조체이므로 외부 호출자가 전체 구조체 리터럴을 생성하는 경우 `usage: None` 추가가 필요하다. 저장소 내 기존 전체 리터럴 테스트 두 곳(`crates/rtt-tui/src/cli.rs:550–566`, `572–588`)에 `usage: None`을 추가하고 기존 단언은 그대로 유지한다.
- `parse_cli_args`에서 첫 인자가 `"usage"`이면 `parse_usage_args(&args[1..])`로 분기:
  - 기존 `cli.rs:235, 345`의 도움말 우선 규칙과 동일하게, 인자 중 어디든 `-h` 또는 `--help`가 있으면 먼저 `Ok(UsageCliArgs { help: true })` 반환.
  - 인자 없음 → `Ok(UsageCliArgs { help: false })`.
  - 그 외 인자 → `Err("Unknown argument for rtt usage: <arg> (Usage: rtt usage [--help])")`.
- `pub fn usage_help_text() -> String` 추가(80컬럼 이하, 영문 전용, 단일 `\n` 종료):
  ```text
  rtt usage <APP_VERSION>
  Show estimated local API usage from usage.json.

  Usage:
    rtt usage [--help]

  Displays today, last 7 days, this month, all-time totals, and recent daily
  usage from %LOCALAPPDATA%\RTT\usage.json (or RTT_DATA_DIR).
  ```
- `USAGE` 상수에 `| rtt usage` 추가, `help_text()`의 `Usage:` 섹션에 `  rtt usage                  Show estimated API usage summary` 1줄 추가.
- `crates/rtt-tui/src/lib.rs`에서 `UsageCliArgs`, `usage_help_text` re-export.

### 4.2 `crates/rtt-tui/src/main.rs`

- `cli.help`·`cli.dictate` 직후, `is_stdout_terminal()` 및 `SingleInstanceGuard::acquire_default()` **앞에서** `if let Some(usage) = cli.usage`를 처리한다.
  - `usage.help` → `print!("{}", usage_help_text())`, `ExitCode::SUCCESS`.
  - 아니면 `format_usage_report_for_data_dir(&resolve_data_dir())`:
    - `Ok(report)` → 각 notice는 `eprintln!("Warning: {notice}")`, `print!("{}", report.text)`, `ExitCode::SUCCESS`.
    - `Err(err)` → `eprintln!("{err}")`, `ExitCode::FAILURE`.

---

## 5. `rtt dictate` 인라인 및 `--edit` 비용 표시 (`rtt-tui`)

### 5.1 `crates/rtt-tui/src/dictate.rs` (Batch / `--live` / `--remote`)

- `DictateSessionInit`에서 `cost_recorder: Arc<DictateCostRecorder>`를 `DictateCostRecorder::new(data_dir.to_path_buf())`로 한 번 생성해 모든 모드(`Batch`, `--live`, `--remote`, `--edit`)에 전달한다(생성 시 오늘 날짜 기준 잔액 자동 시드).
- 5개 프로덕션 발화 시작 지점 중 이 파일의 4곳(`dictate.rs:217, 417, 1248, 1251`)을 `cost_recorder.start_*utterance(...)`로 연결한다.
- Batch(`dictate.rs:168–193`), Live(`dictate.rs:393–401`), Remote(`dictate.rs:1263–1268`)의 기존 20ms 제어 루프에 `let mut last_day = current_local_date();`를 두고 매 반복마다 `cost_recorder.check_day_rollover(&mut last_day)`를 호출해 발화 진행 중 자정이 지나도 새 날짜 기준 잔액을 미리 시드한다(B6-a-2).
- 공유 포맷 및 전달 설정 헬퍼:
  - `struct DeliveryConfig { inject: InjectOptions, cost: Option<Arc<DictateCostRecorder>> }` (`run_remote_delivery_loop`의 7개 인자 개수를 유지하여 `clippy::too_many_arguments` 방지).
  - `format_sent_line(chars: usize, secs: f64, cost: Option<&DictateCostRecorder>, stop: &StopToken) -> String`:
    - `cost.and_then(|r| match r.resolve_today_cost(&current_local_date(), stop, Duration::from_millis(100)) { TodayCost::Amount(usd) => Some(usd), _ => None })`가 `Some(today)`이면 `format!("[sent {chars} chars | {secs:.1}s | today ${today:.4}]")`, 아니면 `format!("[sent {chars} chars | {secs:.1}s]")`.
- **전달 루프 연동**:
  - `run_delivery_loop_with`(Batch)의 `wait_fn` 반환 타입 `(TargetIdentity, Result<DictationResult, DictationError>)`와 `run_live_delivery_loop_with`/`run_remote_delivery_loop`의 `wait_fn` 반환 타입 `Result<DictationResult, DictationError>`를 모두 그대로 유지한다(기존 테스트 11건의 `wait_fn` 무변경).
  - 경고 조회는 반드시 `cost.as_deref().and_then(DictateCostRecorder::take_unreported_error)`로 호출한다:
    - Batch: `wait_fn(job)` 반환 직후 `if let Some(err) = ... { eprintln!("[warn] Could not save usage.json: {err}"); }`.
    - Live / Remote: **`type_utterance(...)` 반환 직후, 결과 분기(`match typed` / `finalized`) 전**에 `if let Some(err) = ... { show(LiveLine::Notice(format!("[warn] Could not save usage.json: {err}"))); }`를 실행한다.
  - **단일 종료 예산**:
    - Batch / Live (`run_dictate_cli`) 및 Remote (`run_remote_dictation`) 모두 종료가 시작되는 순간 `let shutdown_deadline = Instant::now() + Duration::from_millis(400);`를 잡는다(`app_stop.stop()` 직전/직후).
    - `active.cancel()`, `delivery_worker.join()`, `hotkey_handle.stop_and_join()` / `bridge.shutdown()` 완료 후 `if let Some(err) = cost_recorder.finish_by(shutdown_deadline)`가 `Some(err)`면 `eprintln!("[warn] Could not save usage.json: {err}")`를 출력한다.

### 5.2 `crates/rtt-tui/src/dictate_edit.rs` (`--edit`)

- `EditHost`:
  - `wait: fn(P) -> Result<DictationResult, DictationError>`는 무변경 유지(`clippy::type_complexity` 0건, 기존 fake host 테스트 무변경).
  - 프로덕션 `live_host`(`dictate_edit.rs:362`)는 `cost_recorder.start_streaming_utterance(...)`를 사용하고 `cost: Option<EditCostHooks>` 필드 1개를 추가한다(기존 테스트 fake host는 `cost: None`):
    ```rust
    struct EditCostHooks {
        current_day: Box<dyn Fn() -> String>,
        seed_day_if_missing: Box<dyn Fn(&str)>,
        today_cost: Box<dyn Fn(&str) -> TodayCost>,
        take_unreported_error: Box<dyn Fn() -> Option<String>>,
    }
    ```
- **단일 동기화 지점 `Editor::sync_cost_display(&mut self)`**:
  - `Editor::new`에서 `cost`가 `Some(hooks)`면 `today_day = (hooks.current_day)()`, `today_usd = match (hooks.today_cost)(&today_day) { TodayCost::Amount(usd) => Some(usd), _ => None }`로 초기화한다.
  - `run_loop` 순서를 `editor.check_health(); editor.drain_utterances(); editor.poll_send(); editor.sync_cost_display(); terminal.terminal_mut().draw(|frame| editor.render(frame))?;`로 고정한다.
  - `check_health()`와 `drain_utterances()`는 `take_unreported_error()`를 전혀 호출하지 않는다. **`draw()` 직전의 `sync_cost_display()` 단 한 곳에서만**:
    1. `(hooks.current_day)()`가 `self.today_day`와 달라지면(자정 시 하루 1회) `self.today_day`를 갱신하고 `self.today_usd = None`으로 초기화한 뒤 `(hooks.seed_day_if_missing)(&self.today_day)`를 호출한다(동기 파일 읽기 + 공유 잠금 대기 최대 200ms).
    2. `(hooks.today_cost)(&self.today_day)`(순수 메모리 조회)를 반영한다:
       - `TodayCost::Amount(usd)` → `self.today_usd = Some(usd)`
       - `TodayCost::Failed` → `self.today_usd = None` (오래된 금액 숨김)
       - `TodayCost::Unchanged` → 유지
    3. `!self.status.starts_with("[error]")`일 때만 `(hooks.take_unreported_error)()`를 소비해 `Some(err)`면 `self.status.push_str(&format!(" (usage save failed: {err})"))`를 붙인다.
  - **단일 종료 예산 및 복원 후 경고 전달**:
    - `run_dictate_edit_cli`에서 `run_loop` 종료 직후 `let shutdown_deadline = Instant::now() + Duration::from_millis(400);`를 잡고 `editor.shutdown()`, `hotkey_handle.stop_and_join()`, `let restore = terminal.restore();` 순서로 정리한 뒤 `if let Some(err) = cost_recorder.finish_by(shutdown_deadline) { eprintln!("[warn] Could not save usage.json: {err}"); }`를 호출한다.
- **반응형 헤더 폭**:
  - `self.today_usd`가 `None`이면 기존 문자열 그대로: `"rtt dictate --edit | {state} | Hotkey: {hotkey} | Target: {target}"` (`dictate_edit.rs:1814` 기존 테스트 무변경).
  - `self.today_usd`가 `Some(usd)`이면 `header.width`에 따라 두 형식을 선택한다(`HELP` / `HELP_NARROW`와 동일 패턴):
    - 전체 prefix `format!("rtt dictate --edit | {} | Hotkey: {} | Today ${usd:.4} | Target: ", self.state_label(), self.hotkey)`에 대해 `full_prefix.len() + 16 <= usize::from(header.width)`이면 전체 형식 사용.
    - 그보다 좁으면(80컬럼 포함) 축약 형식 `format!("dictate --edit | {} | {} | ${usd:.4} | {target}", self.state_label(), self.hotkey)` 사용(`rctrl` 기준 47칸, `ctrl+shift+f9` 기준 56칸으로 80컬럼에서도 대상 창 이름이 24–33칸 보임).

---

## 6. 문서 (`README.md`)

- `README.md`의 `Getting started` 명령 목록에 `rtt usage` 1줄 추가.
- `Dictate` 섹션에 완료된 발화 예상 비용이 `usage.json`에 누적되고 완료 줄/`--edit` 헤더에 표시된다는 1문장 추가.
- 짧은 `## Usage` 섹션(약 12줄) 추가: `rtt usage` 실행 예시와 저장 파일 경로(`%LOCALAPPDATA%\RTT\usage.json` / `RTT_DATA_DIR`) 안내(영문 전용, `check-hangul.mjs` 준수).

---

## 7. Added guards (`anti-defensive-build` §5 / §6)

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Bounded & stop-aware `try_lock()` / `try_lock_shared()` on `<data_dir>/usage.json.lock` (`add_day_cost_within`, `load_day_cost_strict_within`) | User runs `rtt` and `rtt dictate` side by side (`§3` user-data protection) or exits during lock contention | Combined daily spend across both processes without lost updates or infinite lock waits on shutdown |
| `add_day_cost_within` / `load_day_cost_strict_within` refuse unreadable, 0-byte, unparseable `usage.json` or invalid target-day values, preserving all other JSON object keys verbatim | User manually edits `usage.json` with a typo, or a transient read error occurs (`§3` user-data protection) | Existing history and other keys stay intact; `rtt dictate` warns once and keeps delivering text; `--edit` hides corrupted today amount |
| `CostMeter` per-day `DayLedger` + `PipelineEngine` stop-aware normal flush + single-shot 250ms `shutdown()` flush (`shutdown_flushed`) | Midnight rollover hits a write failure, multiple small flushes accumulate remainders, or user quits (`UiCommand::Quit` / `PipelineHandle::stop`) during lock contention (`§3`) | Failed previous-day spend retries automatically; totals match whole-day rounding; shutdown flushes once within a single lock-wait budget without dropping received `AudioBilled` events |
| `DictateCostRecorder` startup/rollover baseline seed + `u64` micro-USD `enqueue` + single retry writer thread + per-day `deferred_days` (with 1 final retry on `finish_by`, even if shutdown arrives mid-save) / `saved_by_day` / `failed_days` + single 400ms `finish_by` | User runs under lock contention >200ms, recovers from a transient file error before exit, has a corrupted yesterday key alongside a valid today key, presses `Ctrl+C` with finalized utterances, or speaks across midnight | Normal lock contention retries and still shows accurate `saved + pending` immediately (including cross-midnight utterances); transient errors recover on exit; corrupted yesterday never blocks today; `finish_by` returns at deadline |
| `--edit` single `sync_cost_display()` right before `draw()` + midnight `seed_day_if_missing` + hide `today_usd` on failure + narrow-width compact header | User leaves `--edit` open past midnight, encounters a save error, or runs in an 80-column terminal | Stale yesterday/error amount is never shown; consumed warnings always render; target window title remains visible at 80 columns |
| `rtt usage` exits non-zero on unreadable/0-byte/corrupted `usage.json`, and skips invalid or future (`date > today`) keys with warnings | User runs `rtt usage` after manual edits, clock/timezone shifts, or permission failures | Clear error with path (exit 1) on broken file, or accurate `<= today` totals plus `stderr` notice on skipped keys |

---

## 8. Left out, and the result

- **Billing cancelled or mid-stream failed dictation utterances (`DictationError`)**: Left out because `DictationError` does not carry `audio_ms`. Result: only finalized Soniox utterances (`Ok(DictationResult)`) are added to `usage.json`.
- **Live billing API sync with Soniox / OpenAI / OpenRouter**: Left out; RTT tracks local estimated USD only. Result: totals reflect RTT's local rate table (`audio_ms` and token counts) and may differ slightly from provider invoices.
- **Displaying `max_hourly_usd` or adding daily/monthly budget config fields**: Left out because only usage visibility was requested and `max_hourly_usd` controls main-TUI partial translation pausing. Result: `rtt usage` shows period totals and recent days from `usage.json` only.
- **Polling `usage.json` from idle main `rtt` TUI**: Left out to avoid periodic disk reads while idle. Result: the main `rtt` status bar picks up external `rtt dictate` spend when `rtt` flushes its own dirty spend (or on restart); `rtt usage` always reads the latest disk total immediately.
- **Extra `rtt usage` flags (`--days`, `--all`, `--json`, `--reset`)**: Left out to keep the CLI minimal. Result: `rtt usage` always prints the summary plus up to 7 most recent active days; older days can be read directly in `<data_dir>\usage.json`.
- **Phone browser cost display in `remote-web/`**: Left out to avoid WASM and wire-protocol churn. Result: in `rtt dictate --remote`, today's cost appears in the PC terminal and `rtt usage`, not on the phone page.

---

## 9. 작업 분할 및 병렬화 전략

- **Wave 1A (`rtt/w1-usage-store-pipeline`)**:
  - 소유 파일: `crates/rtt-store/src/usage.rs`, `crates/rtt-store/src/lib.rs`, `crates/rtt-store/tests/store_tests.rs`, `crates/rtt-pipeline/src/cost.rs`, `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-pipeline/src/runtime.rs`, `crates/rtt-pipeline/tests/pipeline_tests.rs`.
  - 구현: 타임아웃·`StopToken` 인지 잠금 기반 `load_usage_strict` / `load_day_cost_strict_within` / `load_day_cost_strict` / `add_day_cost_within` / `add_day_cost`, `DataStore` 래퍼, `CostMeter` `DayLedger` + 롤오버 정리 + 실패 재시도, `PipelineEngine`(`shutdown_flushed` 1회 250ms 예산) + `runtime.rs` 깨우기 `Tick` 전용 종료 분기.
- **Wave 1B (`rtt/w1-usage-cli-docs`)** (Wave 1A와 병렬):
  - 소유 파일: `crates/rtt-tui/src/cli.rs`, `crates/rtt-tui/src/lib.rs`, `README.md`.
  - 구현: `UsageCliArgs`, `CliArgs.usage`(기존 `cli.rs:550, 572` 리터럴 갱신 포함), `parse_usage_args`(도움말 우선), `usage_help_text`, `help_text`, `README.md`.
- **Wave 2 (`rtt/w2-usage-runtime-tui`)** (Wave 1A+1B 통합 후):
  - 소유 파일: `crates/rtt-runtime/src/{dictate.rs, usage.rs, lib.rs}`, `crates/rtt-tui/src/{main.rs, dictate.rs, dictate_edit.rs}`, `crates/rtt-tui/tests/integration_tests.rs`.
  - 구현: `DictateCostRecorder`(초기·발화 시작·제어 루프 자정 전환 시드 + `u64` micro-USD `enqueue` + 단일 재시도 기록 스레드 + `started_in_shutdown` 기반 종료 1회 재시도 + 날짜별 `saved_by_day`/`failed_days` + `seed_day_if_missing` + `resolve_today_cost` + `finish_by`) + `TodayCost`, `format_usage_report_for_data_dir`, `main.rs` `rtt usage` 분기, `dictate.rs`·`dictate_edit.rs` 연동 및 통합 테스트.

---

## 10. 검증 및 수용 기준 (Done when)

1. **Store & Pipeline 단위·동시성·종료 예산 테스트**:
   - `add_day_cost_within` / `load_day_cost_strict_within`: 미존재 파일, 동일 날짜 누적, 다른 날짜 보존, `delta <= 0.0` 무쓰기(잠금 파일 미생성), 0바이트·손상 JSON·비객체 루트·대상 날짜 비정상 값에서 `Err` + 원본 미훼손, 다른 키의 비정상 값 보존, `StopToken` 중단 시 `ErrorKind::Interrupted` 반환.
   - **병렬 경합 및 잠금 타임아웃 테스트**: 다중 스레드가 별도 핸들로 같은 날과 다른 날을 동시에 `add_day_cost`로 반복 기록해도 오류 0건·정확한 합계·다른 날짜 손실 0건; 외부 핸들이 `usage.json.lock`을 배타 보유한 상태에서 `add_day_cost_within(..., 200ms, None)`가 `ErrorKind::TimedOut` 반환.
   - **반올림 회귀 테스트**: 기본 단가 51 입력 + 20 출력 토큰(`$0.00012825`) 2회를 각각 플러시했을 때 최종 `usage.json`이 `$0.000257`로 일합계 반올림과 일치하며, 중간에 외부 지출이 추가돼도 반올림 잔여분이 오염되지 않음.
   - **롤오버 정리·실패 재시도 및 `PipelineHandle::join()` / `UiCommand::Quit` 종료 테스트**:
     - 정상 완료 날짜는 자정 롤오버 시 원장에서 정리되고, 롤오버 쓰기 실패 날짜는 복구 후 새 날 지출이 0이어도 다음 15초 틱/`shutdown()`에서 저장됨.
     - 2개 이상 미저장 날짜가 있고 `usage.json.lock`이 점유된 상태에서 (a) 일반 플러시 진행 중 `PipelineHandle::join()` 호출과 (b) `UiCommand::Quit` 전송 후 `PipelineHandle::join()` 모두 종료 플러시가 1회(250ms 잠금 대기 예산)만 실행되어 `< 500ms` 안에 종료됨.
     - `AudioBilled` 수신 직후 `stop()`이 들어와도 해당 과금 이벤트가 버려지지 않고 반영됨.
   - **동시 실행 테스트**: `PipelineEngine` 실행 중 외부 `add_day_cost` 지출이 추가된 뒤 15초 플러시·자정 롤오버·종료가 두 지출을 합산 보존하고 `today_usd`를 상향 동기화함.
2. **Runtime 단위 테스트**:
   - `estimate_dictation_micros`: 기본 모델(`stt-rt-v6`) 전사(`$0.12/hr`) vs `--to` 번역(`$0.18/hr`) vs 커스텀 `stt-rt-*` 모델.
   - `DictateCostRecorder`:
     - 오프라인 워커가 `Ok(DictationResult)` 반환 시 `PendingUtterance`를 `wait`하지 않고 드롭해도 `finish_by` 이후 `usage.json`에 1회 기록됨; `capture_error` 동반 `Ok`도 기록됨; `Err(Cancelled)`/`Err(Failed)`는 무기록.
     - **디스크 기존 잔액만 있는 첫 발화의 250ms 잠금 경합**: 디스크에 `$0.0100`이 있는 상태에서 `DictateCostRecorder::new` 후 외부 핸들이 `usage.json.lock`을 250ms 보유한 동안 첫 `$0.0001` 발화가 완료되면, 100ms 시점의 `resolve_today_cost()`와 `today_cost()` 모두 즉시 `$0.0101`을 반환하고 250ms 이후 잠금 해제 시 디스크에도 `$0.0101`을 저장함(초기 기준 잔액을 읽지 못한 손상 파일 상태에서는 거짓 금액 없이 `Unchanged`/`Failed` 구분).
     - **자정을 걸친 발화 진행 중 시드 및 잠금 경합(B6-a-2, C12)**: 23:59:58에 시작된 발화가 진행 중일 때 제어 루프가 날짜 변경(`check_day_rollover` → `request_seed_day`)으로 새 날짜 기준 잔액을 백그라운드 시드하고(기록 스레드 자체 시드 도중 `enqueue`가 발생해도 정상 조회한 기준 잔액을 유지), 00:00:03 완료 시점에 잠금 경합이 발생해도 `resolve_today_cost()`가 새 날짜 누적 금액을 즉시 반환함.
     - **저장 직후 메모리 갱신 전 캐시 미스 조회**: 다른 스레드 동기 조회(`resolve_today_cost`, `seed_day_if_missing`)에서 해당 날짜 미저장 항목이 남아 있거나 조회 중 같은 날짜 발화가 적재된 경우 `disk_base + pending` 이중 합산 없이 안전하게 반환(다른 날짜 발화는 오늘 조회를 방해하지 않음).
     - **저장 도중 동일 날짜 추가 적재 테스트**: 기록 스레드가 첫 발화 스냅샷을 저장하는 동안 같은 날짜에 두 번째 발화가 적재돼도 성공 시 최초 스냅샷만 차감되고 두 번째 발화가 중복·누락 없이 저장됨.
     - **전날 손상 키 + 오늘 정상 키 동시 처리 및 종료 재시도 경합(B14, B14-a)**:
       - 전날 키가 비정상 값인 상태에서 전날·오늘 발화가 모두 적재돼도 전날은 우회(`deferred_days`)되고 오늘 발화는 정상 저장됨.
       - 마지막 발화가 일시적 파일 접근 오류로 `deferred_days`에 들어간 뒤 파일이 복구되면 추가 발화 없이 `finish_by()` 호출만으로 1회 재시도해 정상 저장됨.
       - **일반 저장 진행 중 종료 요청과 실패가 겹치는 순서 제어 테스트(B14-a)**: 일반 저장 시도(`started_in_shutdown == false`) 도중 `finish_by()`가 호출된 직후 해당 시도가 일시 오류로 실패하고 경로가 복구되면, 보류하지 않고 즉시 1회 최종 종료 재시도로 정상 저장됨(재실패 시에는 다시 `deferred_days` 등록 + `cvar.notify_all()`로 즉시 종료).
     - **자정 전후 역순 완료·날짜 격리**: 전날 워커 완료가 새 날짜 워커 완료보다 늦게 도착해도 새 날짜의 `saved_by_day`가 보존되고, 전날 실패가 새 날짜 금액을 숨기지 않으며, 자정 직후 새 날짜 캐시 미스 시 `resolve_today_cost`가 `load_day_cost_strict_within`으로 새 날짜 금액을 반환함.
     - **전체 종료 경로 잠금 경합**: `usage.json.lock`이 계속 점유된 상태에서 `PendingUtterance::wait()` + `finish_by(now + 400ms)` 전체 경로가 500ms 이내에 완료되고 미저장 경고를 반환함.
   - `format_usage_report`: 빈 맵(`No usage recorded yet.`), 오늘/최근 7일(월말·연말·윤년)/이번 달/전체 누적, 최신 7일 오름차순 막대 정렬, 모든 출력 줄 `<= 80`컬럼, 잘못된 날짜 키 및 미래 날짜(`date > today`) 제외 + `notices` 경고, 0바이트·손상 JSON 시 `Err` 반환.
3. **TUI / CLI 단위 및 통합 테스트**:
   - `parse_cli_args`: `rtt usage`, `rtt usage --help`, `rtt usage --bad --help`(도움말 우선), `rtt usage --bad` 거부, `help_text()`·`usage_help_text()` 80컬럼·무한글·단일 개행, 기존 `cli.rs:550, 572` 리터럴 테스트 통과.
   - `rtt dictate` (Batch / `--live` / `--remote`): `TodayCost::Amount` 시 `[sent ... | today $X.XXXX]` 출력, 첫 발화·자정을 걸친 발화 잠금 경합·역순 완료·자정 전환에서도 금액 역행/누락 없음, 저장 실패 시 `type_utterance()` 반환 직후 `cost.as_deref().and_then(...)`으로 1회 경고 후 `[sent ...]` 전달 유지.
   - `rtt dictate --edit`: 초기 `Today $X.XXXX` 표시(오늘 키 손상 시 숨김), 최초 저장 성공 직후 키가 제거된 상태에서의 헤더 조회 패닉 없음, 디스크 기존 잔액만 있는 첫 발화 경합 중 헤더 즉시 갱신, `draw()` 직전 단일 `sync_cost_display()`로 발화 완료·자정 `seed_day_if_missing`·저장 실패 반영 및 경고 미소실, 80컬럼(`rctrl` 및 `ctrl+shift+f9`)에서 축약 헤더로 `Target` 유지, 종료 중 저장 실패는 `terminal.restore()` 이후 `stderr`로 전달.
   - `rtt usage` CLI 통합 테스트: 비-TTY·격리 `RTT_DATA_DIR`에서 요약 출력(종료 0), 0바이트·손상 `usage.json`에서 `stderr` 오류(종료 1).
4. **리포 전체 게이트**:
   - `pwsh -NoProfile -File scripts/check.ps1` → `ALL CHECKS PASSED`.
5. **독립 검수**:
   - 계획서 v8 및 최종 구현 모두 Codex(`gpt-6.3-astra` `xhigh` + `anti-defensive-build`) 독립 검수 `APPROVED` 획득.
