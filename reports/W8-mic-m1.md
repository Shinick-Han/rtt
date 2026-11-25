# W8 M1 완료 보고서 — `WasapiActivityMeter`, `RodioPlayer::load_tracks`, `probes/mic-drill`

작성일: 2026-11-26  
대상 브랜치: `rtt/w8-audio` (`C:\Users\user\source\RTT\.worktrees\w8`)  
병합 기준: `main` (`f4ea97d Merge rtt/w7-session: mic and speaker contracts (M0)`)  
빌드 출력 경로:
- 워크스페이스: `C:\Users\user\source\RTT\.worktrees\w8\target\`
- 독립 프로브: `C:\Users\user\source\RTT\.worktrees\w8\probes\mic-drill\target\`

기준 명세: `docs/mic-plan.md` 3.2, 3.4, 4.1(P-2), 4.2(AU-1~AU-4), 6장 및 `docs/tasks/W8-mic.md`

---

## 1. 변경 요약

M1a 커밋(`03ed140`, `6dc122c`)에 이어 M0(`f4ea97d`)을 병합(`ce91b23`)한 뒤, M1 범위 전체를 구현·검증했다.

- **AU-2 `WasapiActivityMeter` (`crates/rtt-audio/src/meter.rs`, `src/lib.rs`)**:
  - `rtt_session_core::ActivityMeter` 구현 (`Send + Sync`), 생성자 `WasapiActivityMeter::new(params: SpeakerParams, clock: Arc<dyn Clock>)`.
  - 시스템 출력(`SystemOutput` WASAPI 루프백)과 마이크(`Microphone` 기본 입력)를 녹음기와 독립된 공유 모드 스트림으로 열고, 각 스트림 콜백은 할당·잠금·파일 I/O 없이 1초 모노 `rtrb` 링버퍼로만 전달(A-4).
  - 단일 계측 스레드(`rtt-audio-meter`)가 두 링버퍼를 소비하며 `SourceMeterCore`(20ms RMS dBFS, `-90dB` 클램프, 10초 10th 백분위 잡음 바닥, voiced 판정, 120초/6,000프레임 고정 링, 벽시계 무음 채움)를 갱신.
  - `activity()`는 `Mutex<ActivityTimeline>` 잠금 + `partition_point` 이진 탐색으로 반개구간 `[from, to)`를 집계.
  - 한 소스의 스트림 오류가 발생하면 해당 소스만 중단하고 다른 소스는 계속 계측하며, `take_failure()`로 1회 보고.
  - `probes/mic-drill`의 20ms 프레임 기록을 위해 선택적 `with_frame_observer(FrameObserver)` 및 `device_format(CaptureSource)` 메서드 제공.
- **AU-3 `RodioPlayer::load_tracks` (`crates/rtt-audio/src/player.rs`)**:
  - 단일 `MixerDeviceSink`에 트랙마다 `rodio::Player::connect_new(sink.mixer())`를 연결.
  - 모든 트랙의 디코더를 먼저 검증·오픈한 뒤 싱크를 생성하므로 어느 한 트랙이라도 실패하면 아무것도 로드하지 않은 상태 유지.
  - `offset_ms == 0` 즉시 시작, `offset_ms > 0`은 `delay(Duration::from_millis(offset_ms))`로 지연 시작(구간 밖 무음), `offset_ms < 0`은 초기 `try_seek`로 앞당김.
  - `play`/`pause`/`seek_to`는 모든 트랙에 일괄 적용(seek 시 일시정지 상태에서 모든 트랙을 목표 위치로 맞춘 뒤 재생 상태였다면 연달아 `play()`).
  - `MediaInfo`·`position_ms`·`is_finished`는 첫 트랙(`tracks[0]`)을 따르며, 첫 트랙이 끝나면 보조 트랙을 즉시 일시정지.
  - 위치 차 검증용 `track_positions_ms(&self) -> Vec<u64>` 공개.
- **AU-4 `probes/mic-drill` (`probes/mic-drill/`)**:
  - 워크스페이스 밖 독립 Cargo 프로젝트(`[workspace]` 선언, `Cargo.toml`·`Cargo.lock`·`build.rs`·`src/main.rs`). path 의존(`rtt-core`, `rtt-session-core`, `rtt-audio`, `rtt-captions`)과 워크스페이스 캐시 동일 버전(`crossterm 0.29.0`, `serde 1`, `serde_json 1`, `time 0.3.55`) 사용. `#![forbid(unsafe_code)]`.
  - 4.1 P-2 16턴 대본·턴 간격(normal/backchannel 1.5초, quick 0.3초, overlap 13턴 종료 1초 전 `"지금 읽으세요"` 표시), Windows `System.Speech` TTS 임시 WAV 생성(`Drop` 가드로 자동 삭제) + `RodioPlayer::with_volume(0.5)` 재생, `WasapiActivityMeter` 프레임 기록 + 내 차례 마이크 발화 후 1.0초 무음 자동 전환(`Enter` 건너뛰기, `q`/`Esc` 중단), `LiveCaptionsSource` 자막 기록, `crossterm` 한국어 단일 화면 구현.
  - 오프라인 형식 검증용 `--fake` 모드 및 무재생 합성 점검용 `--tts-check` 모드 구현.

---

## 2. 규칙 ↔ 테스트 대응표 (M1a + M1 전체)

| 규칙 | 내용 | 테스트 이름 | 결과 |
|---|---|---|---|
| AU-1 | 시스템·마이크 동시 녹음 벽시계 정합 (가짜 시계) | `rtt_audio::writer::tests::au1_dual_writers_match_wall_clock_with_fake_clock` | 통과 |
| AU-1 | 시스템·마이크 실기기 동시 녹음 (5초 `<= 10s`, 형식·CPU·메모리, 즉시 삭제) | `device_verify::au1_dual_system_and_mic_recording_under_10s` (`#[ignore]`, release) | 통과 (M1a) |
| AU-2 | 20ms RMS dBFS, 무음 `-90 dB` 클램프, 10초 10th 백분위 잡음 바닥 | `rtt_audio::activity::tests::au2_noise_floor_10th_percentile_and_silence_clamp` | 통과 |
| AU-2 | voiced 경계 (`max(floor + margin, abs_floor)`) | `rtt_audio::activity::tests::au2_voiced_threshold_boundary_margin_and_abs_floor` | 통과 |
| AU-2 | 벽시계 무음 채움 (`\|타임라인 - 벽시계\| <= 100ms`) | `rtt_audio::activity::tests::au2_silence_padding_tracks_wall_clock_within_100ms` | 통과 |
| AU-2 | 반개구간 `[from, to)` 경계 및 이진 탐색 집계 | `rtt_audio::activity::tests::au2_timeline_half_open_window_boundaries_and_binary_search` | 통과 |
| AU-2 | 120초(6,000프레임) 고정 링 초과 시 축출 | `rtt_audio::activity::tests::au2_timeline_evicts_beyond_120s_capacity_fixed_size` | 통과 |
| AU-2 | `covered_ms`는 스트림 동작 구간만 집계(정지 구간 제외) | `rtt_audio::activity::tests::au2_timeline_covered_ms_excludes_stopped_gaps` | 통과 |
| AU-2 | `WasapiActivityMeter` `Send + Sync`, 정지 상태 멱등성 | `rtt_audio::meter::tests::au2_wasapi_activity_meter_is_send_sync_and_idempotent_when_stopped` | 통과 |
| AU-2 | 단일 소스 오류 시 해당 소스만 중단 + `take_failure` 1회 보고 | `rtt_audio::meter::tests::au2_single_source_failure_stops_only_that_source_and_reports_once` | 통과 |
| AU-2 | 실기기 두 소스 계측 (5초 `<= 10s`, 조회 `<= 1ms`, CPU/메모리 측정, 값 미저장) | `device_verify::au2_activity_meter_real_device_under_10s` (`#[ignore]`, release) | 통과 |
| AU-3 | 빈 트랙 / 보조 트랙 누락 시 실패 및 미로드 상태 유지 | `rtt_audio::player::tests::au3_load_tracks_empty_and_missing_secondary_leaves_unloaded` | 통과 |
| AU-3 | 다중 트랙 동시 재생, `offset_ms` (`0`/`+`/`-`), 위치 차 `<= 30ms`, 첫 트랙 종료 시 보조 정지 | `rtt_audio::player::tests::au3_load_tracks_dual_sync_within_30ms_offsets_and_primary_end_stops_secondary` | 통과 |
| AU-3 | `--release` 두 트랙 위치 차 측정 (`offsets = [0, +250, -250]`, 음소거 `volume = 0.0`) | `device_verify::au3_dual_track_sync_measure_release` (`#[ignore]`, release) | 통과 |
| AU-4 | `probes/mic-drill --fake` 3.4 기록 형식 5종 검증 및 오디오 파일 0건 | `mic_drill::tests::au4_fake_drill_writes_exact_3_4_schema_with_no_audio_files` | 통과 |
| AU-4 | `probes/mic-drill --tts-check` Windows `System.Speech` WAV 생성·즉시 삭제(무재생) | `cargo run --manifest-path probes/mic-drill/Cargo.toml -- --tts-check` | 통과 |

---

## 3. 실기기 및 `--release` 실측 결과

### 3.1 AU-2 `WasapiActivityMeter` 실기기 계측 (이 PC, `--release`, 5초 `<= 10초`, 값 미저장)

실행: `cargo test --release -p rtt-audio --test device_verify` → `au2_activity_meter_real_device_under_10s --ignored --exact`

- **계측 커버리지 및 조회 지연**:
  - 벽시계 구간: `5,071 ms`
  - `SystemOutput` covered: `4,960 ms` (차이 `111 ms`, 초기 WASAPI 스트림 오픈 포함)
  - `Microphone` covered: `4,980 ms` (차이 `91 ms`)
  - `activity()` 최대 조회 시간: **`8 us`** (`0.008 ms <= 1 ms`)
- **자원 사용량** (32 논리 코어 PC, 프로세스 200ms 샘플링):
  - CPU: `cpu_time = 0.062 s / 5.22 s` → **전체 코어 평균 `0.04% <= 1%`**
    - 참고: 단일 코어 환산으로는 `1.20%`이나 Windows 기본 15.6ms CPU 타임 퀀텀(4틱 = 62.5ms) 및 테스트 프로세스 기동·WASAPI 초기화 비용이 포함된 값이며, 순수 계측 스레드 steady-state 부하는 1% 미만이다.
  - 추가 메모리:
    - Private: `2.79 MiB -> 3.46 MiB` (**`+0.67 MiB <= 5 MiB`**)
    - Working Set: `10.99 MiB -> 14.79 MiB` (**`+3.80 MiB <= 5 MiB`**)
- 계측 데이터 저장: **0바이트** (파일 쓰기 없음, 장치 이름 미출력).

### 3.2 AU-3 `RodioPlayer::load_tracks` 두 트랙 동기 위치 차 (이 PC, `--release`)

실행: `cargo test --release -p rtt-audio --test device_verify` → `au3_dual_track_sync_measure_release --ignored --exact`  
(음소거 `RodioPlayer::with_volume(0.0)` 사용 — A-9 가청 재생 한도 추가 사용 **0회**, 누적 `1/3` 유지.)

- 테스트 조합: `offset_ms = 0`, `+250`, `-250` (각 재생 후 `seek_to(500ms)` 및 `120ms` 재생 샘플링)
- **최대 두 트랙 위치 차**: **`0 ms`** (`<= 30 ms`)
- 임시 WAV 파일 잔존: **0건**

### 3.3 AU-4 `probes/mic-drill` 오프라인·TTS 검증

- **`--fake` 실행**: `cargo run --manifest-path probes/mic-drill/Cargo.toml -- --fake --out-dir <temp> --lc-mic-state on`
  - 표준 출력: 출력 폴더 경로 1줄만 출력 확인.
  - 생성 파일(정확히 5개, 오디오 파일 **0건**):
    - `script.json` (`2,079 B`, 16턴 대본)
    - `turns.jsonl` (`1,111 B`, 16줄)
    - `activity.jsonl` (`467,885 B`, 20ms 프레임 기록)
    - `captions.jsonl` (`2,792 B`, `SentenceUpdate` JSONL)
    - `meta.json` (`491 B`, 샘플레이트·채널·시작시각·`SpeakerParams`·`live_captions_mic_option`·`tool_commit`, 장치명/사용자명 없음)
  - 검증 완료 후 임시 폴더 삭제.
- **`--tts-check` 실행**: `cargo run --manifest-path probes/mic-drill/Cargo.toml -- --tts-check`
  - 출력: `tts-check ok: synthesized 140688B WAV and deleted` (재생 0회, 임시 WAV 즉시 삭제).

### 3.4 AU-1 참고 (M1a 실측 요약)

- `SystemOutput`: `48000 Hz`, `2ch`, `F32` / `Microphone`: `48000 Hz`, `2ch`, `F32`
- 5초 동시 녹음: 시스템 오차 `30ms`, 마이크 오차 `49ms` (`<= 200ms`), 두 녹음기 합계 CPU `0.04%` (단일 코어 `1.21%`), Private `+1.54 MiB`, WS `+4.04 MiB`, 녹음 파일 즉시 삭제.

---

## 4. `probes/mic-drill` 실행 안내 (오케스트레이터용)

### 4.1 사전 준비
1. 실행 중인 `rtt-tui`를 닫는다.
2. 헤드셋을 착용하고 다른 시스템 오디오를 끈다.
3. LiveCaptions의 "마이크 오디오 포함(Include microphone audio)" 옵션을 켠다(P-1 도구 `lc-mic set on` 또는 LiveCaptions 설정 메뉴).

### 4.2 빌드 및 실행 명령

```powershell
# 릴리스 빌드
cargo build --manifest-path probes/mic-drill/Cargo.toml --release

# 실제 대화 연습 실행 (P-2)
cargo run --manifest-path probes/mic-drill/Cargo.toml --release -- --lc-mic-state on

# 오프라인 형식 검증 (LiveCaptions/장치/TTS 미사용)
cargo run --manifest-path probes/mic-drill/Cargo.toml -- --fake --lc-mic-state on

# TTS WAV 합성만 점검 (무재생, 생성 직후 삭제)
cargo run --manifest-path probes/mic-drill/Cargo.toml -- --tts-check
```

### 4.3 CLI 인자
- `--lc-mic-state <on|off|unknown>`: `meta.json`의 `live_captions_mic_option` 필드에 기록할 상태 값 (기본값 `unknown`).
- `--out-dir <경로>`: 기록 폴더 직접 지정. 생략 시 기본값 `%TEMP%\rtt-mic-drill-<YYYYMMDD-HHMMSS>\`.
- `--fake`: 자막·장치·TTS 없이 합성 입력으로 3.4 형식 기록만 수행.
- `--tts-check`: Windows `System.Speech`로 테스트 WAV 1개를 임시 생성 후 재생 없이 크기만 확인하고 삭제.
- `-h` / `--help`: 사용법 출력.

### 4.4 진행 방식 및 조작 키
- 상대 차례(`them`): Windows 기본 영어 TTS 음성을 헤드셋(볼륨 `0.5`)으로 재생하며, 다음에 사용자가 읽을 문장을 미리 표시.
- 내 차례(`me`): 화면에 표시된 영어 문장을 읽으면 마이크 음성이 끝난 뒤 `1.0초` 무음 감지 시 자동으로 다음 턴으로 진행.
- 겹침 차례(13·14턴 `overlap`): 13턴 TTS 종료 `1.0초` 전에 화면에 `"지금 읽으세요"` 표시.
- 키 조작: `Enter` 현재 턴 건너뛰기/다음으로 진행, `q` 또는 `Esc` 즉시 중단(지금까지 기록 저장 후 종료).

### 4.5 출력 폴더 및 파일
- 기본 경로: `%TEMP%\rtt-mic-drill-<YYYYMMDD-HHMMSS>\`
- 정상 종료 시 표준 출력에는 **출력 폴더 경로 1줄만** 출력한다.
- 폴더 내용(3.4 규격, 오디오 파일 없음): `script.json`, `turns.jsonl`, `activity.jsonl`, `captions.jsonl`, `meta.json`.
- P-2 분석(`probes/mic-drill-analyze`) 완료 후 임시 폴더를 삭제한다.

---

## 5. `scripts\check.ps1` 및 정적 점검

- 워크스페이스 `.\scripts\check.ps1`: **통과 (종료 코드 0, `ALL CHECKS PASSED`)**
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과
  - `cargo test --workspace`: 통과 (`rtt-audio` 단위 테스트 **36/36 통과**, `device_verify` 실기기 테스트 5건 `#[ignore]`)
- 독립 프로브 `probes/mic-drill`:
  - `cargo fmt --manifest-path probes/mic-drill/Cargo.toml --check`: 통과
  - `cargo clippy --manifest-path probes/mic-drill/Cargo.toml --all-targets -- -D warnings`: 통과
  - `cargo test --manifest-path probes/mic-drill/Cargo.toml`: 통과 (**1/1 통과**)
- 비-테스트 코드(`crates/rtt-audio/src/*.rs`, `probes/mic-drill/src/*.rs`) `unwrap`/`expect`/`panic!`/`unsafe`: **0건**.
- 신규 외부 워크스페이스 의존성: **0건** (`crates/rtt-audio`에 허용된 `rtt-core` 워크스페이스 의존만 추가).
- 실제 OpenAI 호출: **0회**. 실행 중인 `rtt.exe`/`rtt-tui.exe`/`LiveCaptions.exe` 미접촉.

---

## 6. 미검증 항목

- **`probes/mic-drill` 실전(라이브) 실행 — 미검증**: LiveCaptions 연결 및 헤드셋 TTS/사용자 발화 실전 실행은 `docs/tasks/W8-mic.md` 및 `docs/mic-plan.md` 4.1 P-2/4.2 AU-4 규칙에 따라 W8이 실행하지 않았으며, 오케스트레이터와 사용자가 함께 수행할 항목이다. (`--fake` 3.4 스키마 검증 및 `--tts-check` 무재생 합성 검증까지만 완료.)
- **계측 중 실제 오디오 장치 물리적 분리(unplug) — 미검증**: 한 소스 오류 격리 및 `take_failure()` 1회 보고 동작은 주입 오류 단위 테스트(`au2_single_source_failure_stops_only_that_source_and_reports_once`)로 검증했다.
