# W8 사전 조사 보고서 — `rtt-audio` 의존성 및 API 검증

작성일: 2026-11-25
대상 브랜치: `rtt/w8-audio` (`C:\Users\user\source\RTT\.worktrees\w8`)
기준 명세: `docs/session-plan.md` 4.3절 (A-1~A-9), 6장, 8장

## 1. 조사 개요 및 제약

- **목표**: `crates/rtt-audio`에 WASAPI 루프백/마이크 녹음기(`Recorder`)와 파일 재생기(`Player`)를 구현하기 위한 크레이트 조합을 `search-first` 절차로 검증.
- **필수 게이트(Hard Gates)**:
  - Windows 10/11 WASAPI 지원, 순수 Rust(C 라이브러리/FFI 없음), MIT 워크스페이스와 호환되는 라이선스.
  - 긴 녹음에서 메모리가 증가하지 않는 스트리밍 FLAC 인코딩(A-2).
  - 무거운 비동기 런타임(`tokio` 등) 금지, `cpal` 버전 중복 제거(A-7).
  - `crates/rtt-audio` 비-테스트 코드 내 `unwrap`/`expect`/`panic!`/`unsafe` 0건(6장).
- **조사 채널**:
  - 프로젝트 내 `Cargo.toml` / `crates/*` 확인(`.codegraph/` 없음 → 건너뜀).
  - crates.io REST API 메타데이터 조회 및 발행된 `.crate` 소스 tarball 직접 열람(`cpal 0.18.2`, `rodio 0.23.0`, `flacenc 0.5.1`, `flac-codec 1.3.3`, `rusty_flac 0.5.2`, `rtrb 0.3.6`).

## 2. A-2: 순수 Rust 스트리밍 FLAC 인코더 + WAV

### 후보 비교

| 후보 | 버전 / 라이선스 | 다운로드 | 순수 Rust / C 없음 | 스트리밍 메모리 특성 (소스 확인) | 직접 의존성 | 판정 |
|---|---|---|---|---|---|---|
| **`flacenc`** (`default-features = false`) | `0.5.1` / `Apache-2.0` | 989,658 | 통과 (순수 Rust) | 고수준 `encode_with_fixed_block_size`는 `Stream.frames: Vec<Frame>`에 전 프레임을 누적(**부적합**). 그러나 공개 저수준 API(`encode_fixed_size_frame`, `FrameBuf`, `Context`, `StreamInfo`, `ByteSink`, `BitRepr`)로 프레임마다 즉시 파일 기록 후 `finalize` 시 오프셋 8의 34바이트 `STREAMINFO`만 덮어쓰면 **완전 O(1) 상수 메모리(시간당 증가 0B)**. | 6 (`crc`, `heapless`, `md-5`, `num-traits`, `rustversion`, `seq-macro`) | **채택 (Wrap)** |
| `flac-codec` | `1.3.3` / `MIT/Apache-2.0` | 31,454 | 통과 (`#![forbid(unsafe_code)]`) | `FlacSampleWriter`로 스트리밍 기록 가능하고 `PADDING` 내 `SEEKTABLE` 자동 갱신. 단, `src/encode.rs:1999`에서 `no_seektable()` 설정 여부와 무관하게 매 프레임 `self.seekpoints.push(...)`를 호출해 시간당 약 1.3MB 선형 증가(48kHz/4096 기준), 0샘플 finalize 시 `Error::NoSamples`. | 3 (`arrayvec`, `bitstream-io`, `md5`) | 차선 (탈락: 선형 메모리 증가) |
| `rusty_flac` | `0.5.2` / `Apache-2.0` | 5,929 | 통과 | `Encoder::take_frames`로 프레임 단위 스트리밍 가능하나 컨테이너/헤더 조립이 필요하고 생태계 채택도가 낮음. | 0 (`std`) | 탈락 (성숙도) |
| `flac-bound` | `0.5.0` / `MIT` | 73,177 | **탈락** (`libflac-sys` C FFI) | C libFLAC 콜백 기반. | `libflac-sys` | **게이트 탈락** |

### 결정 및 구현 세부 확인 (`flacenc 0.5.1`)

- **FLAC**: `flacenc = { version = "0.5.1", default-features = false }`를 채택하고 얇은 `StreamingFlacWriter<W: Write + Seek>` 래퍼를 둔다.
  - `default-features = false`로 `crossbeam-channel`, `serde`, `log` 등 불필요한 기본 피처를 끈다.
  - 공개 API 확인: `StreamInfo::new`, `StreamInfo::set_block_sizes`, `StreamInfo::update_frame_info`, `StreamInfo::set_md5_digest`, `StreamInfo::set_total_samples`, `FrameBuf::with_size`, `Context::new`, `Fill::fill_interleaved`, `encode_fixed_size_frame`, `ByteSink`, `BitRepr::write` 모두 `pub`.
  - 주의점 확인(`src/component/datatype.rs:518`): `StreamInfo::update_frame_info`가 마지막 짧은 프레임에 대해 `min_block_size`를 줄이므로, 고정 블록 크기 스트림(RFC 9639) 정합성 유지를 위해 `finalize()` 시 `set_block_sizes(block_size, block_size)`를 복원한 뒤 오프셋 8에 34바이트 `STREAMINFO`를 기록한다.
- **WAV**: `hound = "3.5.1"` (`Apache-2.0`, 다운로드 24,034,475, 의존성 0개) `WavWriter`로 스트리밍 16비트 PCM WAV 기록 및 `finalize()` 헤더 갱신.

## 3. A-4: 실시간 안전 링버퍼

- **`rtrb 0.3.6`** (`MIT OR Apache-2.0`, 다운로드 16,344,750, 의존성 0개) 채택.
  - 고정 크기 wait-free/lock-free SPSC 링버퍼(`RingBuffer::new(cap)` → `Producer`/`Consumer`).
  - `Producer::push_partial_slice` / `write_chunk_uninit`로 오디오 콜백 내 할당·잠금 없이 기록 가능하며, `crates/rtt-audio` 자체는 `#![forbid(unsafe_code)]` 유지.
  - `ringbuf 0.6.0` 대비 의존성 0개(`ringbuf`는 `crossbeam-utils` 의존)이고 `rodio` 생태계와도 일치.

## 4. A-6: `rodio` + `symphonia` 재생기

- **`rodio 0.23.0`** (`MIT OR Apache-2.0`, 다운로드 14,746,564, MSRV 1.87; 현재 `rustc 1.99.1`):
  - 피처: `default-features = false, features = ["playback", "wav", "flac", "mp3", "mp4", "vorbis"]`.
    - 기본 피처 중 `recording`, `dither`(`rand`, `rand_distr`), `crossbeam-channel`을 제외해 의존성 최소화.
  - 내부 디코더: `symphonia ^0.5.5` (`MPL-2.0`) — `symphonia-wav`, `symphonia-pcm`, `symphonia-flac`, `symphonia-mp3`, `symphonia-isomp4`, `symphonia-aac`, `symphonia-ogg`, `symphonia-vorbis`.
- **소스 검증 결과 (`rodio-0.23.0/src/`)**:
  - **장치 열기 (`src/stream.rs`)**: `DeviceSinkBuilder::from_default_device()?.with_error_callback(...)?.open_stream()` → `MixerDeviceSink`. TUI 화면 오염 방지를 위해 `sink.log_on_drop(false)` 호출 필수.
  - **`Send` 보장**: `MixerDeviceSink` 내부의 `cpal::Stream`은 `cpal 0.18.2` WASAPI에서 `Send + Sync`가 컴파일 타임 단언(`assert_stream_send!`)되어 있어 `RodioPlayer: Send`를 별도 워커 스레드 없이도 만족.
  - **트랙 제어 (`src/player.rs`)**: `rodio 0.23.0`에서 기존 `Sink`가 `rodio::Player`로 개명됨. `Player::connect_new(sink.mixer())`.
  - **로드·길이·시크 (`src/decoder/builder.rs`, `src/decoder/symphonia.rs`)**:
    - `Decoder::builder().with_data(BufReader::new(file)).with_byte_len(len).with_hint(ext).with_seekable(true).build()`로 열어야 `total_duration()`과 임의 위치 역방향 `try_seek()`가 보장됨.
    - `player.pause()` 후 `player.append(decoder)`하면 일시정지 상태로 로드됨.
    - `Pausable`(`src/source/pausable.rs`)은 일시정지 중에도 `0.0` 샘플을 방출하므로 `periodic_access(5ms)`가 계속 실행되어 **일시정지 상태에서도 `try_seek()`가 동작**함.
    - `SymphoniaDecoder::try_seek`는 `pos > total_duration`을 `total_duration`으로 포화(saturate)함.
    - **주의점**: 트랙이 끝까지 재생되어 `player.empty() == true`가 된 뒤에는 `player.try_seek()`가 `sound_count == 0`으로 인해 no-op 반환(`src/player.rs:242`). 따라서 완료 상태에서 `seek_to(ms)`가 호출되면 로드된 경로를 다시 디코드·append 후 `try_seek`하도록 처리한다.
  - **`SUPPORTED_EXTENSIONS`**: `wav`, `flac`, `mp3`, `m4a`, `ogg` 후보 중 실제 디코드·길이·seek 테스트를 통과한 확장자만 최종 포함(현 단계 미검증 → 구현 단계에서 실측 검증).

## 5. A-7 & A-1/A-3: `cpal` 버전 정합 및 WASAPI 루프백 API

- **버전 정합**:
  - `rodio 0.23.0`은 `cpal = "^0.18.2"`를 사용하며, crates.io 최신 `cpal`도 `0.18.2`(`Apache-2.0`)이다.
  - 따라서 `cpal = "0.18.2"`를 직접 지정하면 워크스페이스 `Cargo.lock`에 **`cpal` 단일 버전(0.18.2)**만 존재(중복 0건).
  - 또한 `cpal 0.18.2`는 `windows = "^0.62"`에 의존해 루트 워크스페이스의 `windows = "0.62.2"`와도 단일 버전으로 통일된다.
- **WASAPI 루프백 정확한 API (`cpal-0.18.2/src/host/wasapi/device.rs`)**:
  - 기본 출력 장치 획득: `let device = cpal::default_host().default_output_device();` (`DeviceHandle::DefaultOutput`, `data_flow() == Audio::eRender`, `device.rs:1310`).
  - 포맷 조회: 출력 장치에서는 `device.default_input_config()`가 `UnsupportedOperation`을 반환하므로(`device.rs:808`), 반드시 **`device.default_output_config()`**로 믹스 포맷(`SupportedStreamConfig`)을 조회한다(`device.rs:818`).
  - 루프백 입력 스트림 생성: 해당 출력 `Device`에 대해 `device.build_input_stream::<T, _, _>(&config, data_cb, err_cb, None)`을 호출한다. `cpal` 내부 `build_input_stream_raw_inner`(`device.rs:854-856`)가 `self.data_flow() == Audio::eRender`를 감지해 자동으로 `AUDCLNT_STREAMFLAGS_LOOPBACK`을 설정하고 `IAudioCaptureClient`를 연다.
  - 마이크 캡처: `host.default_input_device()` + `device.default_input_config()` + `device.build_input_stream(...)`.
- **무음 구간 및 장치 이탈 동작 (`cpal-0.18.2/src/host/wasapi/stream.rs`)**:
  - `cpal`은 `AUDCLNT_STREAMFLAGS_EVENTCALLBACK` + `WaitForMultipleObjectsEx(..., INFINITE, ...)`를 사용하므로, 루프백 대상 출력이 무음일 때 Windows가 이벤트를 깨우지 않아 콜백이 전혀 호출되지 않을 수 있다(A-3 벽시계 기준 0 샘플 패딩 필수 확인).
  - 실행 중 기본 장치 제거·변경 시 `DefaultDeviceMonitor`(`stream.rs:731-780`)가 `error_callback`에 `ErrorKind::DeviceNotAvailable` 또는 `ErrorKind::StreamInvalidated`를 전달한다. 반면 `ErrorKind::Xrun`(`stream.rs:825`)은 일시적 불연속 경고이므로 녹음을 중단하지 않고, 치명 오류 시에만 스트림을 종료·파일 마무리 후 `take_failure()`로 1회 반환한다.

## 6. 미검증 항목 (다음 단계에서 검증 예정)

- `flacenc 0.5.1` 스트리밍 출력 파일의 `rodio`/`symphonia` 디코드·seek 왕복 검증 및 release CPU/메모리/파일 크기 실측(A-8).
- `SUPPORTED_EXTENSIONS` 후보(`wav`, `flac`, `mp3`, `m4a`, `ogg`)별 디코드·seek 실측 검증(A-6).
- 이 PC 실기기 WASAPI 루프백 10초(무음 포함) / 마이크 3초 녹음 및 재생 검증(A-1, A-3, A-9).
