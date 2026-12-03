# W1-m4-base: M4 공용 계약 · 설정 파싱 · 20ms 오디오 탭 · `rtt-stt` 스텁 · 로거 보안 필터

```text
Goal: Add M4 contracts (`SttBackend`, `Config.{stt_backend, stt_model}`, `SentenceUpdate.{speech_window, detected_lang}`, `CaptionEvent::AudioBilled`), `ActivityMeter::subscribe_stt_audio` in `rtt-session-core`/`rtt-audio`, config parsing in `rtt-store`, `tungstenite` trace log cap in `rtt-runtime/src/logging.rs`, workspace deps + minimal `crates/rtt-stt` stub, and mechanical compile updates across crates.
Size: core about 135 lines (excluding mechanical struct-literal/match updates across existing tests and `Cargo.lock`); stop and report if non-mechanical production code passes 405 lines
Don't: add `tokio` or `aws-lc-rs`; modify `docs/HANDOVER.md`; change existing Live Captions behavior; break `scripts/check-deps.mjs` or `scripts/check-hangul.mjs`; add extra Settings UI or STT implementation logic
Done when: `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1` prints `ALL CHECKS PASSED` on `feat/m4-base`
Objections: one section in `reports/W1-m4-base.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`, Branch: `feat/m4-base`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조 문서: `docs/m4-stt-plan.md`, `docs/tasks/COMMON.md`.
- 커밋 author email은 `61560116+Shinick-Han@users.noreply.github.com`을 사용한다.

## 1. 소유 경로
- 루트 `Cargo.toml`, `Cargo.lock`
- `crates/rtt-core/**`
- `crates/rtt-session-core/**`
- `crates/rtt-store/**`
- `crates/rtt-audio/**`
- `crates/rtt-stt/{Cargo.toml,src/lib.rs}` (Wave 2가 교체할 최소 컴파일 스텁)
- `crates/rtt-runtime/src/logging.rs`
- 기타 크레이트(`rtt-captions`, `rtt-pipeline`, `rtt-runtime`, `rtt-testkit`, `rtt-tui`)의 `SentenceUpdate` / `CaptionEvent::AudioBilled` **기계적 컴파일 맞춤 1줄 수정만** 허용
- `reports/W1-m4-base.md`

## 2. 구현 사양

### 2.1 루트 `Cargo.toml` 및 `crates/rtt-stt` 스텁
- `[workspace.dependencies]`에 추가 (`tokio`·`aws-lc-rs` 금지):
  ```toml
  # Streaming STT (M4, docs/m4-stt-plan.md)
  tungstenite = { version = "0.26", default-features = false, features = ["handshake"] }
  rustls = { version = "0.23", default-features = false, features = ["ring", "std", "tls12"] }
  rustls-platform-verifier = "0.7"
  base64 = "0.22"
  url = "2"
  rtt-stt = { path = "crates/rtt-stt" }
  ```
- `crates/rtt-stt/Cargo.toml`: `version.workspace = true`, `edition.workspace = true`, `license.workspace = true`, `publish.workspace = true`, `[dependencies]`에 `rtt-core`, `rtt-session-core`, `tungstenite`, `rustls`, `rustls-platform-verifier`, `base64`, `url`, `serde`, `serde_json`, `log` (모두 `workspace = true`) 등록해 `Cargo.lock`을 Wave 1에서 한 번에 확정.
- `crates/rtt-stt/src/lib.rs`: `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]` + 모듈 문서 주석만 있는 최소 컴파일 스텁.

### 2.2 `crates/rtt-core` (`CONTRACT_VERSION`: `10` → `11`)
- `crates/rtt-core/src/lib.rs`: `CONTRACT_VERSION = 11` (관련 assertion 업데이트) + `SttBackend` 루트 재수출.
- `crates/rtt-core/src/config.rs`:
  - `pub enum SttBackend { #[default] LiveCaptions, OpenAi, Soniox }` (`#[serde(rename_all = "kebab-case")]`)
  - 메서드: `as_str(self) -> &'static str` (`"live-captions"`, `"openai"`, `"soniox"`), `parse(raw: &str) -> Option<Self>` (trim + ascii lowercase), `label(self) -> &'static str` (`"Live Captions"`, `"OpenAI Realtime"`, `"Soniox"`), `next(self) -> Self` (`LiveCaptions -> OpenAi -> Soniox -> LiveCaptions`), `is_streaming(self) -> bool`.
  - `Config`에 `#[serde(default)]` 필드 2개 추가:
    - `pub stt_backend: SttBackend` (기본 `LiveCaptions`)
    - `pub stt_model: String` (기본 `String::new()`)
- `crates/rtt-core/src/captions.rs`:
  - `SentenceUpdate`에 선택 필드 2개 추가 (`#[serde(default, skip_serializing_if = "Option::is_none")]`):
    - `pub speech_window: Option<(Timestamp, Timestamp)>`
    - `pub detected_lang: Option<String>`
  - `CaptionEvent`에 변형 1개 추가 (기존 `PartialEq, Eq` 파생 유지!):
    - `AudioBilled { audio_ms: u64, usd_micros: u64 }` (`1 USD = 1_000_000 micros`).

### 2.3 `crates/rtt-store` (`config.rs`)
- `parse_config_str`에서 `"stt_backend"` (문자열 `SttBackend::parse`, 잘못된 값·타입이면 시작 notice + 기본값 `LiveCaptions`) 및 `"stt_model"` (`parse_trimmed_string_allow_empty`) 파싱.
- 기존 `config.json`에 두 키가 없어도 조용히 기본값으로 로드, 라운드트립 및 잘못된 값 notice 단위 테스트 추가.

### 2.4 `crates/rtt-session-core` (`SESSION_CONTRACT_VERSION`: `8` → `9`) & `crates/rtt-audio`
- `crates/rtt-session-core/src/lib.rs`:
  - `SESSION_CONTRACT_VERSION = 9` (관련 assertion 업데이트).
  - `pub struct SttAudioFrame { pub at: Timestamp, pub samples_16k: [f32; 320], pub voiced: bool }` (`Debug, Clone, PartialEq`).
  - `ActivityMeter` trait에 기본 메서드 추가:
    ```rust
    /// Subscribes to live 20 ms 16 kHz mono audio frames mixed from active sources (`SystemOutput`,
    /// plus `Microphone` while full mode is running) for streaming STT (M4).
    fn subscribe_stt_audio(&self) -> Option<std::sync::mpsc::Receiver<SttAudioFrame>> {
        None
    }
    ```
- `crates/rtt-audio/src/meter.rs`:
  - `SharedMeter`에 `stt_tx: Mutex<Option<std::sync::mpsc::SyncSender<SttAudioFrame>>>` 추가.
  - `WasapiActivityMeter::subscribe_stt_audio`는 `mpsc::sync_channel(100)` 생성 후 `stt_tx`에 저장하고 `Some(rx)` 반환 (`start()` ↔ `start_system_only()` 전환 시에도 `stt_tx`를 유지해 스트리밍이 끊기지 않게 함!).
  - `run_meter_loop`에서:
    - `SystemOutput`은 기존처럼 `sys_pcm`(`SystemPcmRing`)에 순수 시스템 오디오만 적재(M3 화자 성문 오염 방지).
    - `stt_tx` 구독자가 있을 때:
      - `SystemOnly`: `SystemOutput` 20ms 16 kHz 청크를 `SttAudioFrame`으로 `try_send`.
      - `Full`(SystemOutput + Microphone): 양쪽 20ms 16 kHz 청크를 작은 큐(`VecDeque`)로 짝지어 `(s + m).clamp(-1.0, 1.0)` 및 `voiced = sys.voiced || mic.voiced`로 믹싱해 `try_send` (한쪽이 5프레임 이상 앞서면 앞선 쪽 단독 방출해 지연 누적 방지).
      - `try_send`가 `Full`이면 드롭(오디오 스레드 블록 금지), `Disconnected`면 `stt_tx` 비우기.
  - 단위 테스트(`meter.rs`): `run_meter_loop` 테스트(실제 하드웨어 미개방)로 (1) system-only 16 kHz 프레임 수신, (2) full 모드 `SystemOutput + Microphone` 합산 믹싱 + `SystemPcmRing`에는 `SystemOutput`만 남음, (3) `start_system_only` ↔ `start` 전환 시 `stt_tx`가 유지됨을 검증.

### 2.5 `crates/rtt-runtime/src/logging.rs` (보안 기준선)
- `enabled(&self, metadata)` 및 `log(&self, record)`에서 `target.starts_with("tungstenite") && level > log::Level::Info`이면 무시하도록 차단 (`Authorization` 헤더 `trace` 유출 원천 차단). 단위 테스트 1개 추가.

### 2.6 기계적 컴파일 맞춤 & 전체 검사
- `SentenceUpdate { ... }` 리터럴에 `speech_window: None, detected_lang: None` 추가, `CaptionEvent` 매치에 `CaptionEvent::AudioBilled { .. } => {}` 추가.
- `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1` 실행 → `ALL CHECKS PASSED`.

## 3. 완료 보고 (`reports/W1-m4-base.md`)
1. 첫 줄 완료 여부 + 커밋 해시
2. `Core: estimated 135, actual M. Added: code X lines, tests Y lines.` (기계적 컴파일 맞춤 줄 수 분리 표기)
3. Added guards 표, Left out 목록, Objections(있으면)
4. 검증 결과: `scripts/check.ps1` 결과(`check-hangul`, `check-deps`, 테스트 수 포함).
5. `stackbite-room report --state completed --message-file <요약파일>` 전송.
