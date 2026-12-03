# M4 (`v0.15.0`): 다국어 자동 감지 선택형 스트리밍 STT 설계 계획서

- 작성일: 2026-12-03
- 목표 릴리스: `v0.15.0`
- 선행 실측 근거: [M4-stt-bench-report.md](file:///C:/Users/user/source/RTT/reports/M4-stt-bench-report.md) (`b21a3b8`)
- 핵심 목표: **Windows Live Captions를 무료·로컬 기본값으로 유지**하면서, 한/영 혼합 회의에서 수동 언어 전환 없이 동작하는 **선택형 클라우드 스트리밍 STT (`OpenAI Realtime` / `Soniox stt-rt-v6`)**를 기존 `CaptionSource` 계약 뒤에 연결하고, **목표 언어 일치 문장의 번역 생략(`A3`) · M3 화자 분리 타임스탬프 연동 · STT 비용 합산**까지 하나의 일관된 UX로 완성한다.

---

## 1. M4-P 실측에서 확정된 설계 전제

1. **전송 계층 (`no-tokio`, `+crt-static`)**: 동기 `tungstenite 0.26` + `rustls 0.23` (`ring`) + `rustls-platform-verifier 0.7` 조합이 동적 VC++ CRT DLL 0개(`check-imports.ps1` exit 0)와 실제 `wss://` OS 루트 CA 검증을 통과했다. `tokio` · `aws-lc-rs`는 도입하지 않는다.
2. **OpenAI Realtime (`gpt-4o-mini-transcribe`)**:
   - 한/영 10턴 교차 실음성에서 `server_vad`가 **10/10 턴 완벽 분리, 영어 WER 1.2%, 한국어 CER 5.0%, Final p50 -230ms / p95 839ms, 10/10 `A3` 번역 생략(오탐 0건)**을 달성했다.
   - `semantic_vad`는 1.2초 침묵 너머의 인접 턴을 병합하고 턴을 누락시켰으므로 **반드시 `server_vad`**를 사용한다.
   - VAD 활성 상태에서 수동 `input_audio_buffer.commit`을 보내면 빈 버퍼 400 오류가 나므로 **수동 `commit`을 보내지 않는다**.
   - OpenAI는 발화 종료 후 VAD 커밋 시점에 `delta` → `completed`를 방출하므로, **`input_audio_buffer.speech_started` / `speech_stopped` 시각을 문장의 `speech_window`로 전달**해야 M3 화자 분리(`SystemPcmRing`)와 `Me/Them` 판정이 정확한 발화 구간을 잡는다.
   - 기존 RTT의 OpenAI 키(`RTT/api-key` 또는 `OPENAI_API_KEY`)를 그대로 재사용하므로 추가 가입·키 설정 마찰이 0이다.
3. **Soniox Real-Time (`stt-rt-v6`)**:
   - 오프라인 정적 링크·프로토콜 검증 완료(`probe-soniox.exe`, `check-imports.ps1` exit 0). 16 kHz raw binary PCM, `language_hints: ["ko", "en"]`, `enable_endpoint_detection`, `enable_language_identification`, `context.terms`를 지원하며 ~$0.12/hr. 키는 `SONIOX_API_KEY` 환경변수로 받는다.
4. **보안 (`tungstenite` 헤더 trace 차단)**:
   - `tungstenite 0.26.2`는 `trace` 로그에 `Authorization` 포함 업그레이드 요청 헤더를 남길 수 있으므로 `rtt-runtime/src/logging.rs`에서 `tungstenite` 타깃 로그를 `Level::Info` 이하로 하드 제한한다.

---

## 2. 사용자 경험(UX) 설계

### 2.1 기본값과 전환 경로
- **기본값**: `stt_backend = "live-captions"` (기존 Windows Live Captions 무료·로컬 동작 100% 유지).
- **1회성 전환 (CLI, 저장 안 함)**:
  - `rtt --stt openai` — 기존 OpenAI 키로 즉시 한/영 다국어 스트리밍 STT 시작 (`LiveCaptions.exe` 미실행).
  - `rtt --stt soniox` — `SONIOX_API_KEY` 환경변수로 Soniox `stt-rt-v6` 시작.
  - `rtt --stt live-captions` — 설정과 무관하게 이번 실행만 Windows Live Captions 사용.
- **영구 전환 (`F1` Settings)**:
  - `Language` 섹션(`Speaker voices` 바로 위 또는 아래)에 `Caption engine` 1행 추가: `Live Captions` ↔ `OpenAI Realtime` ↔ `Soniox` 순환, `config.json`의 `stt_backend`에 저장.
  - 현재 실행 중인 엔진과 다르면 ` (next launch)` 표시 (`Speaker voices`와 동일 패턴).
- **스트리밍 STT 실행 중 언어 표시 (`F10` / 상태바)**:
  - `Caption language`는 **`Auto`**로 표시하고 Live Captions 레지스트리/재시작을 건드리지 않는다.
  - `F10`은 `Translate to` 목표 언어(`ko`, `en`, `ja` 등) 전환에 그대로 사용한다.

### 2.2 마이크(`F9`) · M3 화자 분리 · 무음 과금 방지
- **마이크 프라이버시 유지**:
  - `Mic: Off`일 때 `WasapiActivityMeter`는 `MeterMode::SystemOnly`(`SystemOutput` 루프백 단독)로만 동작한다 — Windows 마이크 사용 아이콘이 켜지지 않는다.
  - `Mic: Transcribe`(`F9`)로 켜면 `MeterMode::Full`로 전환되어 `SystemOutput + Microphone`을 1개의 STT 스트림으로 믹싱(비용 1배 유지)하고, 기존 `ActivityMeter`가 `speech_window` 기준으로 `Me` vs `Them`을 판정하며, M3 `SystemPcmRing`은 순수 `SystemOutput`에서 상대 화자 성문을 추출한다.
- **3초 무음 게이팅 + 300ms 프리롤 (유휴 과금 방지)**:
  - `WasapiActivityMeter`의 20ms `voiced` 플래그를 그대로 활용한다.
  - 마지막 `voiced == true` 이후 **3초**가 지나면(서버 VAD가 마지막 턴을 충분히 커밋한 뒤) 오디오 송신을 일시 정지해 회의 종료 후 RTT를 켜둔 채 자리를 비워도 유휴 과금이 쌓이지 않게 한다.
  - 다시 `voiced == true`가 들어오면 최근 **300ms 프리롤** 버퍼와 함께 즉시 송신을 재개한다(유휴로 서버가 연결을 닫았다면 자동으로 재연결 후 프리롤부터 전송).

### 2.3 동일언어 번역 생략 (`A3`)
- 스트리밍 STT 실행 중(`stt_backend != LiveCaptions`), 발화 언어가 이미 `Translate to`(예: `ko`)와 같으면 **번역 LLM 호출을 생략**하고 원문만 깔끔하게 1줄 표시한다(`EntryState::Done`, `translation: None`).
- 번역만 생략하고 **히스토리 저장 · 실시간 키노트/Brief · M3 화자 분리 · `Reply` 문맥**에는 정상 반영한다.
- 판정 규칙 (`crates/rtt-pipeline/src/lang_skip.rs`):
  - **목표 `Lang::Ko`**: `(detected_lang == Some("ko") || has_hangul_ko(text)) && !has_long_latin_run(text)`
    - `has_hangul_ko`: 한글 음절(`'가'..='힣'`) `>= 2`개. (*"이번 PR에서 WASAPI loopback fix 했어요"*처럼 영어 용어가 길어도 한국어로 정확히 판정.)
    - `has_long_latin_run`: 연속 ASCII 영단어 `>= 8`개(구두점·숫자 허용) 포함 시 `true` → 한 턴에 긴 영어 문장과 한국어가 같이 들어온 경우 번역 생략을 해제해 영어 누락을 방지.
  - **목표 `Lang::Ja`**: `(detected_lang == Some("ja") || has_kana(text)) && !has_long_latin_run(text)` (히라가나/가타카나 `>= 2`개).
  - **목표 `Lang::ZhHans` / `Lang::ZhHant`**: `detected_lang == Some("zh") || (has_han(text) && !has_hangul_ko(text) && !has_kana(text)) && !has_long_latin_run(text)`.
  - **목표 `Lang::Ru`**: `(detected_lang == Some("ru") || has_cyrillic(text)) && !has_long_latin_run(text)`.
  - **라틴 문자권 목표 (`Lang::En`, `Fr`, `De`, `Es`, `Pt`, `It`, `Da`, `Vi`, `Id`)**: 스크립트만으로 언어 구분이 불가능하므로 서버가 명시적으로 `detected_lang`을 준 경우(Soniox)에 한해 ISO 코드 일치 시 생략한다.
  - **Windows Live Captions 모드**: 기존 동작 100% 유지를 위해 `A3` 자동 생략을 적용하지 않는다.

### 2.4 비용 투명성 & 용어집 시너지
- **STT 비용 합산 (`Today $...`)**: 스트리밍 STT가 실제 송신한 오디오 초(무음 게이팅 구간 제외)를 30초마다(및 종료 시) `CaptionEvent::AudioBilled { seconds, usd }`로 보고 → `CostMeter::record_direct_usd`가 `Today $...`와 시간당 지출 한도(`max_hourly_usd`)에 합산한다.
  - 공개 단가: `gpt-4o-mini-transcribe` `$0.003/min`, `gpt-4o-transcribe` `$0.006/min`, Soniox `stt-rt-v6` `$0.002/min` (알 수 없는 커스텀 모델명은 `0.0` 대신 `unpriced_model_seen` 처리하지 않고 OpenAI 기본 `mini` 단가 또는 `0.0`? → 기본 모델별 매핑, 미지 모델은 `0.0` + 로그 1줄).
- **M1 용어집 자동 주입**: 시작/재연결 시 로드된 `glossary.json` 용어(최대 50개)를 OpenAI `audio.input.transcription.prompt` / Soniox `context.terms`로 자동 전달한다.

---

## 3. 계약 (`M4-C1` ~ `M4-C5`)

### `M4-C1`: `rtt-core` (`CONTRACT_VERSION` `10` → `11`)
1. `crates/rtt-core/src/config.rs`:
   ```rust
   /// Speech-to-text caption engine (`m4-stt-plan`).
   #[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
   #[serde(rename_all = "kebab-case")]
   pub enum SttBackend {
       /// Free local Windows Live Captions (default).
       #[default]
       LiveCaptions,
       /// OpenAI Realtime Transcription (`gpt-4o-mini-transcribe` / `gpt-4o-transcribe`).
       OpenAi,
       /// Soniox Real-Time (`stt-rt-v6`).
       Soniox,
   }
   ```
   - 메서드: `as_str()`, `parse(&str) -> Option<Self>`, `label(&self) -> &'static str` (`"Live Captions"`, `"OpenAI Realtime"`, `"Soniox"`), `next(self) -> Self`, `is_streaming(self) -> bool`.
   - `Config`에 2개 필드 추가 (`#[serde(default)]`):
     - `pub stt_backend: SttBackend` (기본 `SttBackend::LiveCaptions`)
     - `pub stt_model: String` (기본 `""` → OpenAI `"gpt-4o-mini-transcribe"`, Soniox `"stt-rt-v6"`).
2. `crates/rtt-core/src/captions.rs`:
   - `SentenceUpdate`에 2개 선택 필드 추가 (`#[serde(default, skip_serializing_if = "Option::is_none")]`):
     - `pub speech_window: Option<(Timestamp, Timestamp)>`
     - `pub detected_lang: Option<String>`
   - `CaptionEvent`에 변형 1개 추가:
     - `AudioBilled { seconds: f64, usd: f64 }` (기존 `PartialEq, Eq` 파생 유지 여부 확인: `f64`는 `Eq` 미구현이므로 **`usd_micros: u64` + `audio_ms: u64`** 정수로 두면 `CaptionEvent`의 `Eq` 파생이 전혀 깨지지 않는다! 1 USD = `1_000_000` micros).

### `M4-C2`: `rtt-session-core` (`SESSION_CONTRACT_VERSION` `8` → `9`) & `rtt-audio`
1. `crates/rtt-session-core/src/lib.rs`:
   ```rust
   /// One 20 ms 16 kHz mono audio frame for live streaming STT (M4).
   #[derive(Debug, Clone)]
   pub struct SttAudioFrame {
       pub at: Timestamp,
       pub samples_16k: [f32; 320],
       pub voiced: bool,
   }
   ```
   - `ActivityMeter` trait에 기본 메서드 1개 추가:
     - `fn subscribe_stt_audio(&self) -> Option<std::sync::mpsc::Receiver<SttAudioFrame>> { None }`
2. `crates/rtt-audio/src/meter.rs` & `activity.rs`:
   - `SharedMeter`에 `stt_tx: Mutex<Option<SyncSender<SttAudioFrame>>>` 추가 (`sync_channel(100)`, 약 2초 버퍼, 새 구독 시 이전 구독 교체).
   - `run_meter_loop`에서 20ms 프레임 처리 시:
     - `SystemOutput` 320샘플(이미 `pcm_ring`용으로 계산됨)과 `with_mic`일 때 `Microphone` 320샘플을 합산해 `(sys + mic).clamp(-1.0, 1.0)`로 믹싱하고 `voiced = sys_voiced || mic_voiced`와 함께 `try_send` (채널이 가득 차면 드롭해 오디오 스레드 무블로킹 유지).
     - `SystemPcmRing`은 기존대로 순수 `SystemOutput`만 기록하므로 M3 화자 성문이 내 목소리에 오염되지 않는다.

### `M4-C3`: 신규 크레이트 `crates/rtt-stt`
- 루트 `Cargo.toml` `[workspace.dependencies]`에 추가:
  - `tungstenite = { version = "0.26", default-features = false, features = ["handshake"] }`
  - `rustls = { version = "0.23", default-features = false, features = ["ring", "std", "tls12"] }`
  - `rustls-platform-verifier = "0.7"`
  - `base64 = "0.22"`
  - `url = "2"`
  - `rtt-stt = { path = "crates/rtt-stt" }`
- `crates/rtt-stt` (`#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`):
  - `ws.rs`: `probes/stt-bench/harness/src/ws.rs`의 검증된 동기 `connect_wss` + `is_would_block` 재사용 (`ring` + `rustls-platform-verifier`, 헤더 값 오류 노출 금지).
  - `audio.rs`: `SttAudioFrame` 스트림을 100ms(5프레임) `i16` 청크로 묶고, 3초 무음 게이팅 + 300ms(15프레임) 프리롤 링 + 16k→24k 선형 업샘플(OpenAI용)을 제공.
  - `openai.rs` (`OpenAiSttSource: CaptionSource`):
    - URL: `wss://api.openai.com/v1/realtime?intent=transcription`, `server_vad`, 수동 `commit` 금지.
    - `input_audio_buffer.speech_started` → 시작 시각(`now - 300ms` 클램프) 기록, `speech_stopped` → 종료 시각 기록.
    - `conversation.item.input_audio_transcription.delta` → `Phase::Open`, `.completed` → `Phase::Closed` + `speech_window: Some((start, stop))`.
    - 끊김/세션 만료 시 지수 백오프(1s → 2s → 4s → max 15s) 자동 재연결, 유휴 무음 중 끊김은 다음 `voiced` 프레임에 즉시 재연결.
    - 401/403 인증 실패 시 `SourceStatus::Unavailable` 후 재시도 중단.
    - 송신 오디오 누적 30초마다 `CaptionEvent::AudioBilled` 방출.
  - `soniox.rs` (`SonioxSttSource: CaptionSource`):
    - URL: `wss://stt-rt.soniox.com/transcribe-websocket`, `stt-rt-v6`, `pcm_s16le` 16 kHz, `language_hints: ["ko", "en"]`, `enable_endpoint_detection: true`, `enable_language_identification: true`, `context.terms`.
    - `probes/stt-bench/probe-soniox`의 `TokenAssembler` 로직 재사용 → `Phase::Open` / `Phase::Closed` + `detected_lang` + `speech_window` (첫 발화 시각 ~ `<end>` 시각).
    - 동일 재연결·유휴 대기·401/403 `Unavailable`·`AudioBilled` 정책.
  - `pub struct UnavailableCaptionSource { reason: String }` (10줄): 키 누락 시 `SourceStatus::Unavailable` 1회 방출 후 `stop` 대기.

### `M4-C4`: `rtt-pipeline` (타임스탬프 · `A3` 동일언어 생략 · STT 비용)
1. `SentenceState`에 `speech_window: Option<(Timestamp, Timestamp)>` 및 `detected_lang: Option<String>` 저장.
2. `evaluate_speaker_for_sentence` 및 `maybe_dispatch_embedding`:
   - `state.speech_window`가 `Some((from, to))`이면 `attribution_window(...)` 대신 `(from, to)`를 그대로 사용! (`None`이면 기존 Live Captions 지연 보정 유지.)
3. `crates/rtt-pipeline/src/lang_skip.rs`:
   - `pub fn should_skip_same_language(text: &str, detected_lang: Option<&str>, target: Lang) -> bool`
   - `engine.rs`에서 `self.config.stt_backend.is_streaming()`이 `true`이고 `should_skip_same_language(...)`가 `true`이면 기존 `handle_skipped_me_sentence`와 동일한 생략 경로로 처리(번역 호출 안 함, `EntryState::Done`, `translation: None`, 히스토리·노트·M3 화자 분리 유지).
   - `Phase::Open` 동안에도 동일언어면 partial 번역 큐에 넣지 않는다.
4. `CostMeter::record_direct_usd(&mut self, usd: f64, now: Timestamp)` + `CaptionEvent::AudioBilled { audio_ms, usd_micros }` 처리 → `Today $...` 및 시간당 지출률 갱신.

### `M4-C5`: `rtt-runtime` · `rtt-tui` · `README.md`
- **의존 경계 준수**: `rtt-stt`는 `rtt-runtime`만 의존한다(`rtt-tui`에 추가 금지, `scripts/check-deps.mjs` 통과).
- `rtt-runtime/src/logging.rs`: `record.target().starts_with("tungstenite") && record.level() > log::Level::Info` 하드 차단.
- `rtt-runtime/src/gate.rs`:
  - `stt_needs_audio: AtomicBool` + `set_stt_needs_audio(bool)` 추가. `reconcile_mic_effect`에서 `captions && !mic && (diarization_enabled || stt_needs_audio)` → `MeterMode::SystemOnly`.
  - `stt_needs_audio`일 때 `apply_pending_locale_if_offline` / Live Captions 레지스트리 쓰기를 건너뜀.
- `rtt-runtime/src/assembly.rs`:
  - `build_streaming_caption_source(...)` (OpenAI: `resolved_key`가 OpenAI이면 재사용, 아니면 `OPENAI_API_KEY` env 폴백; Soniox: `SONIOX_API_KEY` env; 키 없으면 `UnavailableCaptionSource`).
  - `save_stt_backend(data_dir, backend)` (`update_config_keys`로 `stt_backend` 저장).
- `rtt-tui`:
  - `cli.rs`: `--stt <live-captions|openai|soniox>` (1회성, 저장 안 함).
  - `runner.rs`: `launch.stt_override` 적용 → `stt_backend.is_streaming()`이면 `gate.set_stt_needs_audio(true)` + `build_streaming_caption_source` 사용(`LiveCaptionsSource` 미생성, `LiveCaptions.exe` 미실행).
  - `screens/settings`: `Language` 섹션에 `Caption engine` 행 추가(`Live Captions` / `OpenAI Realtime` / `Soniox`, 변경 시 ` (next launch)` 표시, `save_stt_backend` 호출).
  - 스트리밍 STT 활성 시 `Caption language` 표시를 `Auto`로 렌더링.
  - `README.md`: `### Streaming STT (multilingual auto-detect)` 섹션, `--stt` 옵션, `SONIOX_API_KEY` 안내 추가 (ASCII-only, `scripts/check-hangul.mjs` 준수).

---

## 4. Anti-Defensive-Build 검토

### 4.1 크기 예산 (3-Wave, Wave 2 병렬)
| Wave / 워커 | 소유 경로 | Core 추정 | 3x Stop Line |
|---|---|---:|---:|
| **Wave 1: `W1-m4-base`** | `Cargo.toml`, `rtt-core`, `rtt-session-core`, `rtt-store`, `rtt-audio`, `rtt-runtime/src/logging.rs` | ~135줄 | 405줄 |
| **Wave 2: `W2-m4-stt`** (병렬) | `crates/rtt-stt/**` | ~280줄 | 840줄 |
| **Wave 2: `W2-m4-pipe`** (병렬) | `crates/rtt-pipeline/**` | ~110줄 | 330줄 |
| **Wave 3: `W3-m4-wire-ui`** | `crates/rtt-runtime/**`, `crates/rtt-tui/**`, `README.md` | ~190줄 | 570줄 |

### 4.2 Added guards (코어 밖 경계 검사)
| Guard | 일반 사용에서 도달하는 경우 | 사용자가 보는 결과 |
|---|---|---|
| 3초 무음 게이팅 + 300ms 프리롤 (`rtt-stt/src/audio.rs`) | 회의 종료 후 RTT를 켜둔 채 자리를 비움 | 3초 무음 후 송신 중단(유휴 과금 $0), 다시 말하면 프리롤부터 즉시 재개 |
| `has_long_latin_run` 8단어 예외 (`rtt-pipeline/src/lang_skip.rs`) | 한 턴에 긴 영어 문장과 한국어가 함께 묶여 들어옴 | 번역 생략을 해제해 영어 반쪽이 번역 누락되지 않게 보호 |
| 401/403 인증 실패 시 재시도 중단 → `Unavailable` (`rtt-stt`) | 잘못된/만료된 API 키로 스트리밍 STT 실행 | 무한 재연결 루프 없이 배너에 1줄 원인 표시 |
| `tungstenite` `Info` 초과 로그 차단 (`rtt-runtime/src/logging.rs`) | 보안 경계 (§3 필수) | `rtt.log`에 `Authorization` 헤더가 절대 남지 않음 |
| `config.json` 잘못된 `stt_backend` 값 (`rtt-store`) | 사용자가 JSON 오타 입력 | 시작 notice 1줄 + `live-captions` 기본값으로 정상 기동 |

### 4.3 Left out, and the result (의도적으로 뺀 것)
- **Settings에 Soniox 전용 API 키 입력 팝업 미추가**: OpenAI는 기존 `RTT/api-key`를 그대로 쓰고, Soniox는 `SONIOX_API_KEY` 환경변수로 받는다. Settings UI 비대화를 막고 나중에 Soniox 사용이 늘면 쉽게 추가할 수 있다.
- **Settings에 `stt_model` 입력 행 미추가**: 기본 모델(`gpt-4o-mini-transcribe` / `stt-rt-v6`)이 실측으로 검증됐고, `gpt-4o-transcribe` 등이 필요한 파워유저는 `config.json`의 `stt_model`로 바로 바꿀 수 있다.
- **실행 중 실시간 STT 엔진 핫스왑 미구현**: `Speaker voices`와 동일하게 ` (next launch)`로 단순화(또는 `--stt` CLI로 즉시 실행).
- **양방향 자동 번역(`en↔ko`) 미포함**: 합의된 `A3`(목표 언어 일치 시 번역 생략, 그 외는 `Translate to`로 번역)에 집중.
- **런타임 중 M2 Vault 용어 동적 재전송 미구현**: 시작/재연결 시점의 M1 `glossary.json` 용어만 세션 설정에 주입(연결 중 세션 리셋/끊김 위험 방지).

---

## 5. 검증 기준 (완료 조건)

1. `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1` → `ALL CHECKS PASSED` (fmt, clippy, 전체 테스트, `sync-version`, `check-hangul`, `check-deps` — `rtt-tui`가 `rtt-stt`를 의존하지 않음 확인).
2. `cargo build --release -p rtt-tui` (루트에서 `+crt-static`) + `scripts/check-imports.ps1 target/release/rtt.exe` **exit 0** (동적 VC++ CRT DLL 0개, 바이너리 증분 실측 기록).
3. `target/release/rtt.exe --help`에 `--stt <backend>` 옵션 표시 확인.
4. `rtt --stt openai` 실사용 1회 확인(기존 OpenAI 키로 `LiveCaptions.exe` 미실행 상태에서 한/영 혼합 음성 자동 전사 + 한국어 번역 생략 + 영어→한국어 번역 + M3 화자 헤더 동작).
