# W2-m4-stt: `crates/rtt-stt` 스트리밍 STT 어댑터 (OpenAI Realtime + Soniox)

```text
Goal: Implement `crates/rtt-stt` with shared sync WSS transport (`tungstenite` + `rustls` `ring` + `rustls-platform-verifier`), 3s silence gating + 300ms pre-roll + 16k->24k upsampler, `OpenAiSttSource` (`server_vad`, `speech_started`/`speech_stopped` window, no manual commit), `SonioxSttSource` (`stt-rt-v6`), and `UnavailableCaptionSource`.
Size: core about 280 lines; stop and report if production code passes 840 lines
Don't: touch root `Cargo.toml`, `Cargo.lock`, or any crate outside `crates/rtt-stt/**`; add `tokio` or `aws-lc-rs`; ever print, log, or include API keys in error strings; make live network calls in tests; add `semantic_vad` or manual OpenAI `input_audio_buffer.commit`
Done when: `cargo fmt --check`, `cargo clippy -p rtt-stt --all-targets -- -D warnings`, `cargo test -p rtt-stt`, and `node scripts/check-hangul.mjs` all pass
Objections: one section in `reports/W2-m4-stt.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w2`, Branch: `feat/m4-stt`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조 문서: `docs/m4-stt-plan.md`, `reports/M4-stt-bench-report.md`, `probes/stt-bench/harness/src/ws.rs`, `probes/stt-bench/probe-openai/src/main.rs`, `probes/stt-bench/probe-soniox/src/main.rs`, `docs/tasks/COMMON.md`.
- 커밋 author email은 `61560116+Shinick-Han@users.noreply.github.com`을 사용한다.
- `scripts/check-hangul.mjs`: `crates/rtt-stt` 소스·테스트에 한글을 넣지 않는다(테스트 한글 문자열이 필요하면 해당 줄에 `// hangul-ok: <이유>`).

## 1. 소유 경로
- `crates/rtt-stt/**`
- `reports/W2-m4-stt.md`

## 2. 구현 사양 (`#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`)

### 2.1 공개 API (`crates/rtt-stt/src/lib.rs`)
```rust
/// Configuration shared by streaming STT [`rtt_core::CaptionSource`] backends.
#[derive(Clone)]
pub struct SttConfig {
    /// Model name (empty string uses provider default: `gpt-4o-mini-transcribe` or `stt-rt-v6`).
    pub model: String,
    /// Domain/glossary terms passed as prompt/context biasing (capped at 50 terms).
    pub terms: Vec<String>,
}
// Debug impl MUST be clean; keys are passed via SecretText (never printed/logged).

pub struct OpenAiSttSource { ... }
impl OpenAiSttSource {
    pub fn new(
        api_key: SecretText,
        config: SttConfig,
        audio_rx: std::sync::mpsc::Receiver<SttAudioFrame>,
        clock: Arc<dyn Clock>,
    ) -> Self;
}
impl CaptionSource for OpenAiSttSource { ... }

pub struct SonioxSttSource { ... }
impl SonioxSttSource {
    pub fn new(
        api_key: SecretText,
        config: SttConfig,
        audio_rx: std::sync::mpsc::Receiver<SttAudioFrame>,
        clock: Arc<dyn Clock>,
    ) -> Self;
}
impl CaptionSource for SonioxSttSource { ... }

/// Caption source that reports one [`SourceStatus::Unavailable`] and waits for `stop`.
pub struct UnavailableCaptionSource { ... }
impl UnavailableCaptionSource {
    pub fn new(reason: impl Into<String>) -> Self;
}
impl CaptionSource for UnavailableCaptionSource { ... }
```
- 기본 모델 상수 공개:
  - `pub const DEFAULT_OPENAI_STT_MODEL: &str = "gpt-4o-mini-transcribe";`
  - `pub const DEFAULT_SONIOX_STT_MODEL: &str = "stt-rt-v6";`
  - `pub const MAX_STT_TERMS: usize = 50;`

### 2.2 동기 TLS WebSocket (`crates/rtt-stt/src/ws.rs`)
- `probes/stt-bench/harness/src/ws.rs` 패턴을 그대로 사용:
  - `rustls::crypto::ring::default_provider().install_default()` 1회 보장(`Once`).
  - `rustls::ClientConfig::with_platform_verifier()`.
  - `TcpStream::connect` + `nodelay(true)` + 핸드셰이크 동안 읽기 타임아웃 15초 → `tungstenite::client` → 성공 후 `set_read_timeout(None)` + `set_nonblocking(true)`.
  - `WsConnectError`: `AuthRejected(u16)` (HTTP 401/403 — 재시도 중단 `Unavailable`용) vs `Transient(String)` (네트워크/5xx — 재연결 대상). **헤더 값과 HTTP 본문은 절대 에러 문자열에 포함하지 않는다.**
  - `is_would_block(&tungstenite::Error) -> bool`.

### 2.3 오디오 게이팅 · 청킹 · 업샘플 (`crates/rtt-stt/src/audio.rs`)
- `pub struct AudioGate` (순수 상태 머신 — 단위 테스트 쉬움):
  - 입력: 20ms `SttAudioFrame` (`[f32; 320]` @ 16 kHz, `voiced: bool`).
  - 프리롤 링: 최근 15프레임(300ms) 보관.
  - **3초 무음 게이팅 (`SILENCE_GATE_FRAMES = 150`)**:
    - 초기 상태는 `Idle` (아직 음성 없음) — 첫 `voiced == true` 도착 시 프리롤(최대 15프레임)을 먼저 내보내고 `Active` 진입.
    - `Active` 상태에서 `!voiced` 프레임이 연속 150개(3,000ms) 쌓이면(서버 VAD 커밋 여유 확보 완료) `Idle`로 전환하고 송신 중단.
    - `Idle`로 전환된 뒤에는 연결이 끊어져도 재연결하지 않고, 다음 `voiced == true`가 오면 `Active`로 돌아와 프리롤부터 전송(재연결 트리거).
  - 5프레임(100ms = 1,600샘플 @ 16 kHz)씩 `Vec<i16>` 청크로 묶어 방출.
- `pub fn upsample_16k_to_24k(samples_16k: &[f32]) -> Vec<i16>`:
  - 16 kHz → 24 kHz (2:3 선형 보간, 1,600샘플 → 2,400샘플) + `[-1.0, 1.0]` → `i16` 변환.
- `pub fn f32_to_i16(samples: &[f32]) -> Vec<i16>` (Soniox 16 kHz용).
- 비용 단가 헬퍼 `pub fn usd_micros_for_audio(backend_model: &str, audio_ms: u64) -> u64`:
  - `"gpt-4o-mini-transcribe"` (또는 `"mini"` 포함): `$0.003/min` (`50` micros/sec)
  - `"gpt-4o-transcribe"`: `$0.006/min` (`100` micros/sec)
  - `"stt-rt-"` (Soniox): `$0.002/min` (`33.333...` micros/sec, 반올림)
  - 그 외 미지 모델: `0`.

### 2.4 `OpenAiSttSource` (`crates/rtt-stt/src/openai.rs`)
- 엔드포인트: `wss://api.openai.com/v1/realtime?intent=transcription`, 헤더 `Authorization: Bearer <key>`.
- 연결 직후 `session.update` 전송:
  - `type: "transcription"`, `format: { type: "audio/pcm", rate: 24000 }`, `transcription: { model, prompt? }` (`terms` 있으면 최대 50개 `"Domain terms: ..."`), `turn_detection: { type: "server_vad" }`.
  - **수동 `input_audio_buffer.commit`은 절대 보내지 않는다** (M4-P 실증).
- 서버 이벤트 처리 (`OpenAiProtocolState` 순수 상태 머신으로 분리해 단위 테스트):
  - `input_audio_buffer.speech_started`: 현재 활성 발화 시작 시각 `speech_start = Some(now - 300ms)` 기록 (VAD 프리롤 보정).
  - `input_audio_buffer.speech_stopped`: `speech_stop = Some(now)` 기록.
  - `input_audio_buffer.committed`: `item_id`에 현재 `(speech_start, speech_stop)`(없으면 `(now - 1000ms, now)`) 매핑 저장 후 다음 턴용으로 `speech_start`/`speech_stop` 초기화.
  - `conversation.item.input_audio_transcription.delta`: `item_id`에 세션 단조 `SentenceId` 할당, `delta` 누적, 400자 정규화 후 `CaptionEvent::Sentence(SentenceUpdate { id, text, phase: Phase::Open, at: now, speech_window, detected_lang: None })` 방출.
  - `conversation.item.input_audio_transcription.completed`: 최종 `transcript`(trim, 비어있지 않을 때)를 같은 `SentenceId`로 `Phase::Closed` + `speech_window: Some((start, stop))` + `detected_lang: None` 방출 후 `item_id` 맵 정리.
  - `error` / `conversation.item.input_audio_transcription.failed`: 에러 분류(인증 관련이면 `Unavailable`, 일시 오류면 재연결 또는 로그).
- 오디오 송신: `AudioGate`가 내놓는 100ms 청크를 `upsample_16k_to_24k` → little-endian bytes → `base64` → `input_audio_buffer.append` 전송. 30초(`30_000 ms`) 누적 송신마다 `CaptionEvent::AudioBilled { audio_ms, usd_micros }` 방출(종료·연결 끊김 시 잔여분 flush).
- 생명주기:
  - 시작 시 `SourceStatus::Starting` → 연결 성공 시 `SourceStatus::Ready`.
  - `401`/`403` → `SourceStatus::Unavailable { reason }` 방출 후 `stop` 대기(재시도 중단).
  - `Idle`(무음 게이팅 중) 상태에서 서버가 연결을 닫으면 `SourceStatus::Ready` 유지한 채 `IdleDisconnected` 대기 → 다음 `voiced` 프레임 도착 시 즉시 재연결.
  - 활성 중 끊김/I/O 오류 → `SourceStatus::Lost { reason }` 후 지수 백오프(1s → 2s → 4s → 8s → 15s, `stop` 체크하며 50ms 슬라이스 대기)로 자동 재연결.
  - `stop` 또는 `audio_rx` 채널 닫힘 시 깔끔하게 `ws.close(None)` 후 반환.

### 2.5 `SonioxSttSource` (`crates/rtt-stt/src/soniox.rs`)
- 엔드포인트: `wss://stt-rt.soniox.com/transcribe-websocket`, 헤더 `Authorization: Bearer <key>`.
- 초기화 JSON: `model` (기본 `"stt-rt-v6"`), `audio_format: "pcm_s16le"`, `sample_rate: 16000`, `num_channels: 1`, `language_hints: ["ko", "en"]`, `enable_endpoint_detection: true`, `enable_language_identification: true`, `context: { terms }` (있을 때, 최대 50개).
- `SonioxProtocolState` 순수 상태 머신 (`probes/stt-bench/probe-soniox`의 `TokenAssembler` 로직 기반):
  - `is_final: false` 토큰은 임시 꼬리, `is_final: true` 토큰은 `final_buf` 누적 + 비공백 문자 수 가중 최빈 `detected_lang` 집계.
  - 문장 첫 비어있지 않은 토큰 시 `turn_start = Some(now)` + 새 `SentenceId` 할당 → `Phase::Open` 방출.
  - `<end>` / `<fin>` 토큰(또는 `finished: true`) 도착 시 `Phase::Closed` + `speech_window: Some((turn_start, now))` + `detected_lang` 방출 후 버퍼 초기화.
  - `error_code`가 401/403이면 `Unavailable`, 그 외 오류는 재연결.
- 오디오 송신: `AudioGate` 100ms 16 kHz 청크 → `f32_to_i16` → little-endian raw `Message::Binary` 전송. 30초마다 `CaptionEvent::AudioBilled` 방출.
- 재연결·유휴 대기·`stop` 처리는 `OpenAiSttSource`와 동일 정책.

### 2.6 단위 테스트
- `ws`: `build_tls_config()` 성공, `ws://` 거부, 헤더 값 오류 문자열 비노출.
- `audio`: `AudioGate` 유휴→프리롤(300ms)→활성→3초 무음 후 다시 유휴 전환, `upsample_16k_to_24k` 길이(1600→2400) 및 파형 검증, `usd_micros_for_audio` 단가 검증.
- `openai`: `build_session_update` (`server_vad`, 50개 용어 상한), `speech_started`→`speech_stopped`→`committed`→`delta`→`completed` 전이 시 동일 `SentenceId` + `speech_window: Some((start, stop))` 확인.
- `soniox`: `build_init_config`, `SonioxProtocolState` (`is_final` 누적, `<end>` 확정, `detected_lang` 가중치, `speech_window`, 에러 코드 401 분류).
- `UnavailableCaptionSource`: `SourceStatus::Unavailable` 1회 방출 후 `stop` 시 즉시 종료 확인.

## 3. 완료 보고 (`reports/W2-m4-stt.md`)
1. 첫 줄 완료 여부 + 커밋 해시
2. `Core: estimated 280, actual M. Added: code X lines, tests Y lines.`
3. Added guards 표, Left out 목록, Objections(있으면)
4. 검증 결과: `cargo fmt --check`, `cargo clippy -p rtt-stt --all-targets -- -D warnings`, `cargo test -p rtt-stt`, `node scripts/check-hangul.mjs`.
5. `stackbite-room report --state completed --message-file <요약파일>` 전송.
