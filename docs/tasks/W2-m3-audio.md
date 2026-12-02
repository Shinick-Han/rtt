# W2-m3-audio: `rtt-audio` 시스템 전용 루프백 & 30초 16 kHz PCM 링 버퍼

```text
Goal: Extend `WasapiActivityMeter` in `crates/rtt-audio` with `start_system_only()` (never opening the Microphone WASAPI device when Mic is Off) and a 30-second 16 kHz mono loopback PCM ring buffer implementing `ActivityMeter::system_pcm_16k(from, to, max_ms)` with voiced-frame trimming and centered max_ms capping.
Size: core about 140 lines; stop and report if production code passes 420 lines
Don't: touch any crate outside `crates/rtt-audio`; add extra OS threads or a second WASAPI loopback stream; open Microphone in `start_system_only()`; run hardware audio tests that play sound or touch user's live devices
Done when: `cargo fmt --check`, `cargo clippy -p rtt-audio --all-targets -- -D warnings`, `cargo test -p rtt-audio` pass cleanly on `feat/m3-audio`
Objections: one section in `reports/W2-m3-audio.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w2`, Branch: `feat/m3-audio`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조: `docs/m3-diarization-plan.md`, `crates/rtt-audio/src/meter.rs`, `crates/rtt-audio/src/activity.rs`, `crates/rtt-session-core/src/lib.rs`, `docs/tasks/COMMON.md`.
- 커밋 author email: `61560116+Shinick-Han@users.noreply.github.com`. `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`, 한글 금지(`scripts/check-hangul.mjs`).

## 1. 소유 경로
- `crates/rtt-audio/**`
- `reports/W2-m3-audio.md`

## 2. 구현 사양

### 2.1 `SystemPcmRing` (`crates/rtt-audio/src/pcm_ring.rs` 또는 `activity.rs` 확장)
- 고정 용량 **30초** (`PCM_RING_CAPACITY_CHUNKS = 1_500`, 각 청크 = 20ms = `320` 샘플 @ 16 kHz mono `f32` in `[-1.0, 1.0]`, 약 1.9 MB 고정 메모리).
- 각 청크는 `PcmChunk { start: Timestamp, samples: [f32; 320], voiced: bool }`.
- `SystemPcmResampler` (선형 보간 다운샘플러): `WasapiActivityMeter`의 `SystemOutput` 모노 `i16` 스트림(장치 `sample_rate`, 보통 48 kHz 또는 44.1 kHz)을 16 kHz `f32` (`sample as f32 / 32768.0`)로 변환해 20ms(320샘플)마다 `SystemPcmRing`에 push한다.
  - 각 청크의 `start` 타임스탬프와 `voiced` 플래그는 `SourceMeterCore`가 같은 20ms 프레임에 산출한 `ActivityFrame`의 시각·`voiced`와 정렬한다(유휴 구간에서 새 프레임이 없으면 링도 건너뛰거나 무음 청크는 `voiced = false`).
- `extract_voiced(&self, from: Timestamp, to: Timestamp, max_ms: u64) -> Vec<f32>`:
  1. `start >= from && start < to`인 청크를 시간순으로 모은다.
  2. 앞뒤 `voiced == false` 청크를 잘라내되(M3-P 실측: Live Captions 지연 패딩 무음 제거), 첫/마지막 유성 청크 양옆으로 **2청크(40 ms)** 여유를 남긴다(클램프).
  3. 남은 구간 내 유성 청크 총 길이가 **`MIN_VOICED_MS = 800`** ms (40청크) 미만이면 빈 `Vec::new()` 반환.
  4. 남은 전체 길이가 `max_ms` (단, `max_ms > 0`, 예: `8_000 ms`)를 초과하면 중앙 기준으로 `max_ms`에 해당하는 청크만 슬라이스한다.
  5. 선택된 청크의 `[f32; 320]`을 이어 붙여 `Vec<f32>` 반환.

### 2.2 `WasapiActivityMeter` (`crates/rtt-audio/src/meter.rs`)
- `start_system_only(&self) -> Result<(), AudioError>` 구현:
  - `SystemOutput` 루프백 스트림만 열고 **`Microphone` 장치는 절대 열지 않는다** (Windows 마이크 사용 트레이 아이콘 점등 방지).
  - 이미 시스템 전용으로 돌고 있으면 idempotent `Ok(())`.
  - 이미 전체(`start()`)로 돌고 있으면 `stop()` 후 시스템 전용으로 전환(마이크 스트림 즉시 해제)하거나 깔끔하게 마이크 스트림만 내려 `is_running(Microphone) == false`가 되게 한다.
- `start(&self) -> Result<(), AudioError>`:
  - 현재 시스템 전용으로 돌고 있는 상태에서 `start()`가 호출되면(사용자가 `F9`로 Mic Transcribe를 켠 경우) 마이크 스트림도 함께 열리도록 상태 전이를 안전하게 처리한다(예: `stop()` 후 양쪽 오픈, 또는 동적 전환 — 가장 단순하고 검증하기 쉬운 방식 채택).
- `system_pcm_16k(&self, from: Timestamp, to: Timestamp, max_ms: u64) -> Vec<f32>` 구현:
  - `shared.sys`의 `Mutex<SystemPcmRing>`에서 `extract_voiced(from, to, max_ms)` 호출(마이크로초 잠금만 유지).
- 기존 `rtt-audio-meter` 스레드 안에서 처리해 추가 OS 스레드를 만들지 않는다.

### 2.3 단위 테스트 (하드웨어 불필요, 결정론적)
- 48 kHz → 16 kHz 및 44.1 kHz → 16 kHz 다운샘플 + 링 30초 순환 덮어쓰기(1,600청크 push 시 최신 1,500청크만 유지).
- `extract_voiced`:
  - 앞뒤 500ms 무음 + 2초 유성 톤 → 앞뒤 무음이 40ms 여유만 남기고 잘림 확인.
  - 유성음 `< 800 ms` (예: 600ms) → 빈 Vec 반환.
  - 15초 연속 유성음 + `max_ms = 8_000` → 중앙 8초(`128_000` 샘플)만 반환.
- `WasapiActivityMeter` 워커 루프 테스트(`run_meter_loop`에 `sys_src = Some(...)`, `mic_src = None`): `system_pcm_16k`가 정상 16 kHz 사인파를 반환하고 `mic.running == false` 유지.

## 3. 완료 보고 (`reports/W2-m3-audio.md`)
`anti-defensive-build` §5 형식 + `cargo fmt --check`, `cargo clippy -p rtt-audio --all-targets -- -D warnings`, `cargo test -p rtt-audio` 결과 커밋 후 `stackbite-room report --state completed --message-file <요약파일>` 전송.
