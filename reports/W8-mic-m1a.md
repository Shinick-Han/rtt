# W8 M1a 중간 보고서 — AU-1 동시 녹음 확인 및 AU-2 계측 내부 구현

작성일: 2026-11-26
대상 브랜치: `rtt/w8-audio` (`C:\Users\user\source\RTT\.worktrees\w8`)
병합 기준: `main` (`80abcb7 docs: add mic recording and speaker attribution plan`)
빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w8\target\`
기준 명세: `docs/mic-plan.md` 4.2절 (AU-1, AU-2), `docs/tasks/W8-mic.md` (M1a)

## 1. 변경 요약

M0 계약 병합을 기다리는 동안 M1a 범위인 AU-1 동시 녹음 검증과 AU-2 음량 계측 내부 모듈을 구현·검증했다.

- **의존성 추가 (`crates/rtt-audio/Cargo.toml`)**:
  - `rtt-core.workspace = true` (`mic-plan.md` 2.1 허용 목록 `rtt-audio -> rtt-core`). 신규 외부 의존성 **0건**.
- **AU-1 동시 녹음 확인 및 링버퍼 지연 보정**:
  - 가짜 시계 동시 녹음 테스트(`writer::tests::au1_dual_writers_match_wall_clock_with_fake_clock`) 작성 중, 쓰기 스레드가 링버퍼에서 `4096`프레임 청크만 꺼낼 때 뒤에 남은 대기 프레임 수를 반영하지 않아 일시 지연 시 과잉 무음을 넣을 수 있는 경계 결함을 발견해 수정(`ring::AudioRingConsumer::available_frames()` + `writer.rs`의 `total_queued_frames` 반영).
  - 실기기 동시 녹음 테스트(`tests/device_verify.rs::au1_dual_system_and_mic_recording_under_10s`, `#[ignore]`) 작성 및 1회(5초) 실행 후 파일 즉시 삭제.
- **AU-2 계측 내부 모듈 (`crates/rtt-audio/src/activity.rs`)**:
  - `mono_rms_dbfs`: 20ms 모노 프레임 RMS(dBFS) 계산, 디지털 무음 `-90.0 dBFS` 클램프.
  - `NoiseFloorTracker`: 10초(500프레임) 고정 링버퍼 + `select_nth_unstable_by` 기반 10번째 백분위수 추정(생성 후 추가 힙 할당 0).
  - `is_voiced`: `rms_db >= max(floor_db + floor_margin_db, abs_floor_db)`.
  - `ActivityTimeline`: 120초(6,000프레임) 고정 용량 `VecDeque` + `partition_point` 이진 탐색 반개구간 `[from, to)` 정확 겹침 집계(`voiced_ms`, `covered_ms`).
  - `SourceMeterCore`: 20ms 프레임 분할(비-50배수 샘플레이트도 잔여 누산으로 무드리프트), 벽시계 기준 무음 채움(`|타임라인 - 벽시계| <= 100ms`), 정지 구간 `covered_ms` 제외.

## 2. AU-1 실기기 동시 녹음 측정 결과 (이 PC, `--release`, 1회, 5초)

실행: `cargo test --release -p rtt-audio --test device_verify` → `au1_dual_system_and_mic_recording_under_10s --ignored --exact`
(파일 내용은 재생·디코드·분석하지 않았으며 종료 직후 Drop 가드로 삭제, 잔존 파일 **0건** 확인.)

- **장치 기본 형식** (장치 이름 미기록):
  - 시스템 출력(`SystemOutput` WASAPI 루프백): **`48000 Hz`, `2ch`, `F32`**
  - 마이크(`Microphone` 기본 입력): **`48000 Hz`, `2ch`, `F32`**
- **동시 녹음 시간 정합**:
  - 시작 간격(`mic_start - sys_start`): `13 ms`
  - 벽시계: `5,074 ms`
  - 시스템 트랙: `5,044 ms` (**오차 `30 ms <= 200 ms`**)
  - 마이크 트랙: `5,025 ms` (**오차 `49 ms <= 200 ms`**)
- **두 녹음기 합계 자원 사용 (release, 32 논리 코어 PC, 200ms 샘플링)**:
  - CPU: `cpu_time = 0.062s / 5.19s` → **단일 코어 기준 `1.21%`** (전체 32코어 기준 `0.04%`)
  - 메모리: Private `2.64 -> 4.18 MiB` (`+1.54 MiB`), Working Set `12.23 -> 16.27 MiB` (`+4.04 MiB`)

## 3. 규칙 ↔ 테스트 대응표 (M1a)

| 규칙 | 내용 | 테스트 이름 | 결과 |
|---|---|---|---|
| AU-1 | 시스템·마이크 동시 녹음 벽시계 정합 (가짜 시계) | `writer::tests::au1_dual_writers_match_wall_clock_with_fake_clock` | 통과 |
| AU-1 | 시스템·마이크 실기기 동시 녹음 (1회, 5초 `<= 10s`, 형식·CPU·메모리 측정, 즉시 삭제) | `device_verify::au1_dual_system_and_mic_recording_under_10s` (`#[ignore]`, release 실행) | 통과 |
| AU-2 | 20ms RMS dBFS, 무음 `-90 dB` 클램프, 10초 10th 백분위 잡음 바닥 | `activity::tests::au2_noise_floor_10th_percentile_and_silence_clamp` | 통과 |
| AU-2 | voiced 경계 (`max(floor + margin, abs_floor)`) | `activity::tests::au2_voiced_threshold_boundary_margin_and_abs_floor` | 통과 |
| AU-2 | 벽시계 무음 채움 (`\|타임라인 - 벽시계\| <= 100ms`) | `activity::tests::au2_silence_padding_tracks_wall_clock_within_100ms` | 통과 |
| AU-2 | 반개구간 `[from, to)` 경계 및 이진 탐색 집계 | `activity::tests::au2_timeline_half_open_window_boundaries_and_binary_search` | 통과 |
| AU-2 | 120초(6,000프레임) 고정 링 초과 시 오래된 프레임 축출 | `activity::tests::au2_timeline_evicts_beyond_120s_capacity_fixed_size` | 통과 |
| AU-2 | `covered_ms`는 스트림이 돌던 구간만 집계(정지 구간 제외) | `activity::tests::au2_timeline_covered_ms_excludes_stopped_gaps` | 통과 |

## 4. `scripts\check.ps1` 및 정적 점검 결과

- `.\scripts\check.ps1`: **통과 (종료 코드 0, `ALL CHECKS PASSED`)**
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0건)
  - `cargo test --workspace`: 전체 통과 (`rtt-audio` 단위 테스트 **32/32 통과**, `device_verify` 3건 `#[ignore]`)
- 비-테스트 코드(`crates/rtt-audio/src/*.rs`) `unwrap`/`expect`/`panic!`/`unsafe`: **0건**.
- 실제 OpenAI 호출: **0회**. 실행 중인 `rtt.exe`/`rtt-tui.exe`/`LiveCaptions.exe` 미접촉.

## 5. 미검증 항목 (M0 병합 후 M1에서 진행)

- `WasapiActivityMeter` (`rtt_session_core::ActivityMeter` trait 구현) 및 실기기 10초 이하 계측 CPU/메모리 실측(AU-2).
- `RodioPlayer::load_tracks` 다중 트랙 동시 재생 및 두 트랙 위치 차 `<= 30ms` 실측(AU-3).
- `probes/mic-drill` 독립 크레이트 구현 및 `--fake` 모드 3.4 기록 형식 검증(AU-4).
