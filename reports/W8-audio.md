# W8 완료 보고서 — `rtt-audio` 녹음기·재생기 구현 및 검증

작성일: 2026-11-25
대상 브랜치: `rtt/w8-audio` (`C:\Users\user\source\RTT\.worktrees\w8`)
병합 기준: `main` (`1f9a0e7 w7: add rtt-session-core contract crate (S0)`)
빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w8\target\`
기준 명세: `docs/session-plan.md` 3장, 4.3절(A-1~A-9), 6장, 8장

## 1. 변경 요약

신규 크레이트 `crates/rtt-audio`(`#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`)를 구현하여 `rtt-session-core`의 `Recorder`/`Player` 계약을 충족했다.

- **공개 API (`crates/rtt-audio/src/lib.rs`)**:
  - `WasapiRecorder`: `rtt_session_core::Recorder` 구현 (`Send`).
    - `CaptureSource::SystemOutput`은 `cpal::default_host().default_output_device()` + `default_output_config()` + `build_input_stream()`으로 WASAPI 루프백 캡처를 연다.
    - `CaptureSource::Microphone`은 `default_input_device()` + `default_input_config()` + `build_input_stream()`으로 마이크를 캡처한다.
    - 장치 부재 시 `AudioErrorKind::NoDevice`, 실행 중 치명적 스트림 오류(`DeviceNotAvailable`/`StreamInvalidated` 등; 일시 `Xrun` 제외) 발생 시 파일을 즉시 마무리한 뒤 `take_failure()`로 1회만 반환한다.
  - `RodioPlayer`: `rtt_session_core::Player` 구현 (`Send`).
    - `rodio 0.23.0`(`DeviceSinkBuilder` + `MixerDeviceSink` + `rodio::Player`) + `symphonia 0.5.5` 디코더 기반. `sink.log_on_drop(false)`로 TUI stderr 오염을 방지한다.
    - `load()`는 일시정지 상태로 열고, `seek_to(ms)`는 일시정지 중·재생 중·재생 완료(`finished`) 후 모두 동작하며 길이를 넘으면 끝으로 맞춘다.
  - `SUPPORTED_EXTENSIONS: &[&str] = &["wav", "flac", "mp3", "m4a", "ogg"]` 및 `is_supported_extension(&Path) -> bool`: 5개 확장자 모두 디코드·길이 조회·전후방 seek를 테스트로 실증했다.
- **내부 모듈**:
  - `convert.rs`: 16비트 PCM 변환 및 모노 평균 다운믹스(A-2), 실시간 안전 스택 버퍼 기반.
  - `ring.rs`: `rtrb 0.3.6` 고정 크기 wait-free SPSC 링버퍼(2초 분량) + 프레임 단위 오버플로 카운팅 및 1회 경고 로그(A-4).
  - `timing.rs`: `MonoClock` 추상화 및 `SilencePadder` — WASAPI 무음 구간 0 샘플 패딩(유휴 100ms 임계·40ms 헤드룸, 패킷 전 60ms 갭 임계, 종료 시 잔여 패딩)(A-3).
  - `level.rs`: 약 50ms 창 peak/rms 계산 + `AtomicU64` 단일 원자값(`AtomicLevel`) 무잠금 공개(A-5).
  - `encoder.rs`: `flacenc 0.5.1` 저수준 프레임 API 기반 O(1) 상수 메모리 스트리밍 FLAC 라이터(`StreamingFlacWriter`, 블록 크기 4096, `finalize` 시 오프셋 8의 34B `STREAMINFO` 갱신) 및 `hound 3.5.1` 스트리밍 WAV 라이터(A-2).
  - `writer.rs`: 백그라운드 쓰기 스레드(`WriterHandle`) — 링버퍼 드레인·오버플로 0 패딩·무음 패딩·레벨 갱신·파일 마무리.
- **소유 경로 외 변경**: 루트 `Cargo.toml`(외부/내부 워크스페이스 의존성 추가)과 `Cargo.lock`만 갱신. `rtt-core`, `rtt-session-core`, `rtt-ui`, `rtt-app`, `rtt-tui` 등 타 크레이트는 수정하지 않음.

## 2. 규칙 ↔ 테스트 대응표 (4.3절 A-1~A-9)

| 규칙 | 내용 | 검증 테스트 (이름) | 비고 |
|---|---|---|---|
| A-1 | WASAPI 루프백/마이크 캡처, 장치 부재·실행 중 이탈 시 파일 마무리 후 `take_failure()` 1회 | `recorder::tests::a1_wasapi_recorder_is_send_and_rejects_stop_when_idle`, `writer::tests::a1_writer_fatal_error_finalizes_file_and_reports_once`, `device_verify::device_a1_a3_a6_a9_real_hardware_verification` (`#[ignore]`) | 실기기 10초 루프백·3초 마이크 통과 |
| A-2 | 16비트 정수, 모노 평균 다운믹스, 리샘플링 없음, O(1) 스트리밍 FLAC(`flacenc`) 및 WAV(`hound`), `symphonia` 왕복 디코드·seek | `convert::tests::a2_downmix_stereo_to_mono_averages_channels`, `convert::tests::a2_stereo_and_mono_upmix_preserve_channels`, `convert::tests::a2_f32_clamps_extremes_and_non_finite`, `recorder::tests::a2_wasapi_recorder_rejects_invalid_channel_count`, `encoder::tests::a2_streaming_flac_roundtrip_and_symphonia_seek_mono_and_stereo`, `encoder::tests::a2_streaming_wav_roundtrip_and_symphonia_seek`, `encoder::tests::a2_streaming_flac_handles_empty_zero_samples` | 모노/스테레오 및 13샘플 잔여 프레임 포함 왕복 검증 |
| A-3 | 무음 구간 0 샘플 패딩, 10분 녹음 `\|파일 길이 - 벽시계\| <= 200ms` | `timing::tests::a3_ten_minute_silence_matches_wall_clock_within_200ms`, `timing::tests::a3_ten_minute_mixed_bursts_and_silence_stays_within_200ms`, `timing::tests::a3_continuous_audio_inserts_zero_spurious_silence`, `writer::tests::a3_a4_a5_writer_pipeline_pads_silence_and_overflow_with_fake_clock`, `device_verify::device_a1_a3_a6_a9_real_hardware_verification` (`#[ignore]`) | 실기기 10초 루프백 오차 `21ms`, 3초 마이크 오차 `0ms` |
| A-4 | 콜백 무할당·무잠금, 고정 링버퍼, 오버플로 카운팅·0 패딩·경고 1회 | `ring::tests::a4_ring_overflow_preserves_frame_alignment_and_counts_dropped`, `writer::tests::a3_a4_a5_writer_pipeline_pads_silence_and_overflow_with_fake_clock` | `rtrb` wait-free SPSC + 스택 `[i16; 2]` |
| A-5 | ~50ms 창 peak/rms, 무잠금 원자값 공개 | `level::tests::a5_level_meter_50ms_window_dc_and_silence`, `level::tests::a5_level_meter_sine_wave_rms_matches_peak_over_sqrt2`, `writer::tests::a3_a4_a5_writer_pipeline_pads_silence_and_overflow_with_fake_clock` | `AtomicU64` 패킹으로 lock-free 스냅샷 |
| A-6 | `rodio`+`symphonia` 재생, `SUPPORTED_EXTENSIONS` 디코드·seek 확인, 일시정지 로드·seek·끝 감지 | `player::tests::a6_rodio_player_is_send_and_idle_errors_correctly`, `player::tests::a6_supported_extensions_decode_and_seek_verified`, `player::tests::a6_rodio_player_load_seek_clamp_and_unload_silent`, `device_verify::device_a1_a3_a6_a9_real_hardware_verification` (`#[ignore]`) | `wav`, `flac`, `mp3`, `m4a`, `ogg` 5종 모두 검증 |
| A-7 | `cpal` 단일 버전 통일, 무거운 의존성(`tokio` 등) 금지 | `cargo tree -p rtt-audio -d` 실측 (`cpal 0.18.2` 1개, `windows 0.62.2` 1개, `tokio` 없음) | 아래 5장 참조 |
| A-8 | release 메모리 `<= 20MB`, 평균 CPU `<= 2%`, 1시간 파일 크기 추정 | `device_verify::bench_a8_release_encoder_cpu_and_1h_size` (`#[ignore]`), 실기기 프로세스 샘플링 | 아래 4장 실측치 참조 |
| A-9 | 소리 재생 시험 `<= 3회`, 회당 `<= 2초`, 진폭 `<= 0.02`, 임시 녹음 파일 삭제 | `device_verify::device_a1_a3_a6_a9_real_hardware_verification` (`#[ignore]`) | 실측: 1회, 486ms, 진폭 0.015, 임시 파일 잔존 0건 |

## 3. `scripts\check.ps1` 및 정적 점검 결과

- `.\scripts\check.ps1` 종료 코드: **0 (`ALL CHECKS PASSED`)**
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 경고 0건 통과
  - `cargo test --workspace`: 전체 워크스페이스 통과 (`rtt-audio` 단위 테스트 **19/19 통과**, `device_verify` 2건은 `#[ignore]`로 별도 release 실행 통과)
- 비-테스트 코드(`crates/rtt-audio/src/*.rs`의 `#[cfg(test)]` 이전) 금지 패턴 점검:
  - `.unwrap(` / `.expect(` / `panic!(` / `unsafe`: **0건** (`#![forbid(unsafe_code)]` 적용)
- 실제 OpenAI 호출: **0회**. 실행 중인 `rtt.exe`/`rtt-tui.exe`/`LiveCaptions.exe` 미접촉.

## 4. 실기기 시험 및 A-8 자원 측정 (이 PC, `--release`)

실행 바이너리: `cargo test --release -p rtt-audio --test device_verify -- --ignored --nocapture`

### 4.1 실기기 녹음·재생 검증 (Step 4)

- **시스템 소리(WASAPI 루프백) 10초 녹음 (FLAC, 1ch)**:
  - 장치 포맷: `44100 Hz`, 벽시계 `10,038 ms`, 기록 길이 `10,017 ms`, **오차 `21 ms`** (기준 `<= 200 ms`), 파일 크기 `1,232 B`, 녹음 중 `elapsed_ms()` 최대 관측치 `9,916 ms`.
  - 생성 파일을 `RodioPlayer::with_volume(0.0)`(무음)으로 로드 → 디코드 길이 일치(`<= 10 ms`), 중간 지점 `seek_to`, 끝 150ms 전 `seek_to` 후 재생 → `is_finished() == true` 확인 후 즉시 삭제.
- **마이크 3초 녹음 (FLAC, 1ch)**:
  - 장치 포맷: `48000 Hz`, 벽시계 `3,012 ms`, 기록 길이 `3,012 ms`, **오차 `0 ms`** (기준 `<= 200 ms`), 파일 크기 `440 B`.
  - 생성 파일을 무음 `RodioPlayer`로 로드·길이·seek 확인 후 즉시 삭제.
- **가청 재생 시험 (A-9 준수)**:
  - 440Hz 합성 FLAC(1.5초, **진폭 `0.015 <= 0.02`**)을 `RodioPlayer::new()`로 로드(일시정지 확인) → `seek_to(1000)` → `play()`로 마지막 **`486 ms <= 2000 ms`**만 재생(**총 1회 `<= 3회`**) → `is_finished() == true`, `position_ms() == 1500`, `unload()` 확인.
- 시험 종료 후 `$env:TEMP\rtt-w8-verify-*` 잔존 파일: **0건**.

### 4.2 A-8 메모리·CPU·1시간 파일 크기 측정 (`--release`, 32 논리 코어 PC)

- **측정 방법**:
  1. 실기기 10초 루프백 + 3초 마이크 + 재생 프로세스를 실행하며 PowerShell에서 250ms 간격으로 `WorkingSet64`, `PrivateMemorySize64`, `TotalProcessorTime`을 샘플링.
  2. 48kHz 모노 16비트 60초 합성 음성형 신호(다중 고조파+저수준 잡음 70% + 묵음 30%)와 60초 완전 무음을 `AudioFileWriter(Flac)`로 인코딩해 소요 벽시계 시간과 파일 크기를 측정 후 ×60으로 1시간 외삽.
- **측정 결과**:

| 항목 | 목표 (A-8) | 실측치 (release) | 판정 |
|---|---|---|---|
| 녹음 중 추가 메모리 (Private Bytes) | `<= 20 MiB` | `2.87 -> 3.36 MiB` (증가 `+0.49 MiB`, 전체 `3.36 MiB`) | 통과 |
| 녹음 중 추가 메모리 (Working Set) | `<= 20 MiB` | `11.78 -> 13.04 MiB` (증가 `+1.26 MiB`, 전체 `13.04 MiB`) | 통과 |
| 평균 CPU (실기기 13.81초 녹음+재생) | `<= 2%` | `cpu_time = 0.016s` → **단일 코어 기준 `0.11%`** (전체 32코어 기준 `0.00%`) | 통과 |
| 평균 CPU (60초 음성형 FLAC 인코딩) | `<= 2%` | 60초분 `70.4 ms` → **단일 코어 기준 `0.12%`** (전체 32코어 기준 `0.004%`) | 통과 |
| 1시간 파일 크기 추정 (48kHz 모노 16-bit) | 실측 보고 | 음성형(70% 발화/30% 무음) **`154.50 MiB/h`** (`2,700,140 B/60s`), 완전 무음 **`0.48 MiB/h`** (`8,362 B/60s`), WAV 기준 `329.59 MiB/h` | 보고 완료 |

## 5. 추가한 의존성 및 근거

상세 후보 비교는 [`reports/W8-research.md`](W8-research.md)에 기록했다.

| 크레이트 | 버전 | 라이선스 | 피처 설정 | 주요 전이 의존성 | 채택 근거 |
|---|---|---|---|---|---|
| `cpal` | `0.18.2` | `Apache-2.0` | 기본 | `dasp_sample 0.11.0`, `windows 0.62.2`, `windows-core 0.62.2` | `rodio 0.23.0`의 `cpal ^0.18.2` 및 워크스페이스 `windows 0.62.2`와 단일 버전 정합. WASAPI 루프백 기본 지원. |
| `rodio` | `0.23.0` | `MIT OR Apache-2.0` | `default-features = false`, `features = ["playback", "wav", "flac", "mp3", "mp4", "vorbis"]` | `cpal 0.18.2`(중복 없음), `symphonia 0.5.5`(`MPL-2.0`, 5종 디먹서/코덱), `num-rational 0.4.2`, `thiserror 2.0.21` | `recording`/`dither`(`rand`)/`crossbeam-channel`을 제외해 경량화. 5종 확장자 디코드·정밀 seek 실측 확인. |
| `flacenc` | `0.5.1` | `Apache-2.0` | `default-features = false` | `crc 3.4.0`, `heapless 0.8.0`, `md-5 0.10.6`, `num-traits 0.2.19`, `rustversion 1.0.23`, `seq-macro 0.3.6` | 순수 Rust(C 없음). 저수준 `encode_fixed_size_frame` 래핑으로 시간당 메모리 증가 0B의 O(1) 스트리밍 달성. |
| `hound` | `3.5.1` | `Apache-2.0` | 기본 | 없음 (0개) | 순수 Rust 스트리밍 16-bit WAV 인코더. |
| `rtrb` | `0.3.6` | `MIT OR Apache-2.0` | 기본 | 없음 (0개) | wait-free/lock-free SPSC 링버퍼. `rtt-audio` 내 `unsafe` 0건 유지. |

- `cargo tree -p rtt-audio -d`: 중복은 proc-macro 빌드 의존성 `syn`(`2.0.119` / `3.0.10`, 기존 `windows-core`/`serde`/`thiserror` 조합에서 이미 존재)뿐이며, `cpal`/`windows`/`rodio` 중복은 **0건**, `tokio` 등 비동기 런타임 **0건**.
- `rtt-audio` 정규 의존성 트리 고유 크레이트 수: 90개(`windows-*`, `symphonia-*`, `rtt-core`/`serde` 포함; `Cargo.lock` 기준 신규 추가 41개).

## 6. 미검증 항목

- **실기기 10분 연속 녹음**: 10분 벽시계 정합(`<= 200ms`)은 가짜 시계 단위 테스트(`a3_ten_minute_silence_matches_wall_clock_within_200ms`, `a3_ten_minute_mixed_bursts_and_silence_stays_within_200ms`)로 검증했고, 실기기에서는 지시서 기준인 10초 루프백(`diff=21ms`)·3초 마이크(`diff=0ms`)까지만 실측했다.
- **실기기 물리적 오디오 장치 제거(핫 언플러그)**: 실행 중 장치 이탈 시 파일 마무리 + `take_failure()` 1회 반환은 오류 주입 단위 테스트(`a1_writer_fatal_error_finalizes_file_and_reports_once`)와 `cpal` WASAPI `DefaultDeviceMonitor` 소스 대조로 확인했으며, 실제 헤드셋/마이크 물리 분리 시험은 사용자 PC 환경을 건드리지 않기 위해 수행하지 않았다(미검증).
- **W6(`rtt-tui`)·W7(`rtt-session`)과의 종단 간 통합**: S4 단계(W6 조립) 및 오케스트레이터 실기기 통합 검증 대상(미검증).
