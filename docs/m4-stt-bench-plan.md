# M4-P: `probes/stt-bench` 설계 및 실측 계획서

- 대상: `probes/stt-bench` (루트 워크스페이스 제외, `crates/*` 수정 0줄)
- 목표: M4 (`v0.15.0`, 다국어 자동 감지 선택형 스트리밍 STT) 본체 설계 전에 **OpenAI Realtime Transcription**과 **Soniox Real-Time (`stt-rt-v6`)**을 Windows 11 x64 `+crt-static` · `no-tokio` 환경에서 실음성으로 실측해 지연·한/영 코드스위칭 품질·동일언어 번역 생략(`A3`) 기준·바이너리 증분을 확정한다.
- 원칙: `search-first` + `anti-defensive-build` 적용. 프로브는 사실 확인 도구이므로 일반화 추상화·임의 컷오프·불필요한 플래그를 넣지 않는다.

---

## 1. 필요와 제약 (Search-First)

### 1.1 재사용 자산
- **`CaptionSource` 계약** ([captions.rs](file:///C:/Users/user/source/RTT/crates/rtt-core/src/captions.rs#L61-L64)): `fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken)` 뒤에 스트리밍 STT를 바로 교체·병렬 배치할 수 있다.
- **WASAPI 캡처** ([meter.rs](file:///C:/Users/user/source/RTT/crates/rtt-audio/src/meter.rs)): M3에서 `SystemOutput` 루프백 + 선택적 `Microphone` 모노 캡처가 이미 검증돼 있다.
- **TLS & 동기 스레드** ([transport.rs](file:///C:/Users/user/source/RTT/crates/rtt-llm/src/transport.rs), [Cargo.toml](file:///C:/Users/user/source/RTT/Cargo.toml)): `tokio` 없이 동기 스레드로 동작하며, 사내 VPN/OS 루트 CA용 `rustls 0.23` + `rustls-platform-verifier 0.7`이 이미 `Cargo.lock`에 들어 있다.
- **기존 키 재사용** ([keystore.rs](file:///C:/Users/user/source/RTT/crates/rtt-llm/src/keystore.rs)): OpenAI Realtime은 기존 `RTT/api-key` / `OPENAI_API_KEY`를 그대로 써 추가 가입·키 설정이 0이다.

### 1.2 후보 비교 (2026년 1차 문서 검증)
- **탐색 채널**: RTT 로컬 코드(`crates/rtt-core`, `crates/rtt-audio`, `crates/rtt-llm`, `Cargo.lock`, `probes/diarize-probe`), 공식 문서·crates.io (`search_web`). `.codegraph/` 미존재로 생략.

| 후보 | 엔드포인트 · 모델 | 한/영 자동 감지 & 코드스위칭 | 오디오 와이어 | 공개 단가 | 키/UX 마찰 | 상태 |
|---|---|---|---|---|---|---|
| **A. OpenAI Realtime** ([docs](https://platform.openai.com)) | `wss://api.openai.com/v1/realtime?intent=transcription` (`gpt-4o-mini-transcribe` / `gpt-4o-transcribe`) | 다국어 자동 감지 + `prompt` 용어 힌트 | JSON base64 PCM16 (`24 kHz`), `server_vad` / `semantic_vad` | `mini` ~$0.18/hr, 표준 ~$0.36/hr | **0 (기존 OpenAI 키 재사용)** | **실측 A** |
| **B. Soniox Real-Time** ([docs](https://soniox.com)) | `wss://stt-rt.soniox.com/transcribe-websocket` (`stt-rt-v6`) | 60+ 언어 문장 내 한/영 코드스위칭 + 토큰별 `language` + 시맨틱 `<end>` + `context.terms` | Raw binary `pcm_s16le` (`16 kHz`) | **~$0.12/hr** | 별도 `SONIOX_API_KEY` | **실측 B** |
| **C. Deepgram Nova-3** ([docs](https://developers.deepgram.com)) | `wss://api.deepgram.com/v1/listen` | **제외**: 공식 문서상 한국어(`ko`)는 단언어 모드만 지원, `language=multi` 미포함 | Raw binary `linear16` (`16 kHz`) | ~$0.29–$0.46/hr | 별도 키 | **제외** |
| **D. ElevenLabs Scribe Realtime** ([docs](https://elevenlabs.io)) | WebSocket Realtime | 90+ 언어 코드스위칭 | Raw PCM | ~$0.22/hr (+ keyterms ~$0.08/hr) | 별도 키 + Soniox 대비 ~2배 비용 | **제외** |

### 1.3 전송 계층 (`no-tokio`)
- `tokio` / `tokio-tungstenite`를 추가하지 않는다.
- 동기 `tungstenite`(`default-features = false, features = ["handshake"]`) + `rustls 0.23` + `rustls-platform-verifier 0.7`을 비블로킹 `TcpStream` 루프로 감싸 양방향 스트리밍한다(~45줄).

---

## 2. `probes/stt-bench` 구조

루트 `Cargo.toml`에서 `probes`는 제외돼 있다. `probes/diarize-probe`와 같은 3-크레이트 미니 워크스페이스로 나누어 후보별 단독 바이너리 크기와 PE import를 깨끗하게 잰다.

```text
probes/stt-bench/
  .gitignore                  # target/, fixtures/, *.wav, *.flac
  Cargo.toml                  # [workspace], members = ["harness", "probe-openai", "probe-soniox"]
  harness/                    # Wave 1 (W1-m4p-harness): 공용 유틸 3개 (trait 추상화 없음)
    Cargo.toml                # hound + claxon + tungstenite + rustls + rustls-platform-verifier + url + serde + serde_json
    src/lib.rs                # 공개 타입(SttEvent, PreparedStream, TurnSpan) 재수출
    src/audio.rs              # WAV/FLAC 로드 → 16k/24k mono i16 리샘플 + 턴 사이 무음/꼬리 2초 스티칭
    src/ws.rs                 # connect_wss(url, headers) — TcpStream + rustls-platform-verifier + tungstenite
    src/eval.rs               # 턴별 원문/전사 대조, TTFP, Final 지연, Partial 재작성 횟수, CER/WER, 용어 매칭, Markdown 출력
  probe-openai/               # Wave 2 병렬 (W2-m4p-openai)
    Cargo.toml                # harness + base64 + serde_json
    src/main.rs               # OpenAI Realtime Transcription 연결·스트리밍·JSON 파싱
  probe-soniox/               # Wave 2 병렬 (W2-m4p-soniox)
    Cargo.toml                # harness + serde_json
    src/main.rs               # Soniox stt-rt-v6 연결·스트리밍·JSON 파싱
```

### 2.1 공용 유틸 인터페이스 (`harness`)
`SttBackend` trait이나 `Box<dyn Iterator>` 없이 단순 데이터·함수 3개로 끝낸다:
```rust
pub struct TurnSpan {
    pub id: String,
    pub lang: String,              // "ko" | "en" | "ko-en"
    pub reference: Option<String>,
    pub start_ms: u64,
    pub end_ms: u64,
}

pub struct PreparedStream {
    pub name: String,
    pub sample_rate_hz: u32,
    pub pcm: Vec<i16>,             // 턴 오디오 + 턴 사이 무음 + 끝 2,000ms 무음 꼬리
    pub terms: Vec<String>,
    pub turns: Vec<TurnSpan>,
}

pub enum SttEvent {
    /// 진행 중 누적 텍스트(화면에 보일 현재 문장 전체).
    Partial { text: String, at_ms: u64 },
    /// 확정 문장(Turn/Endpoint 완료).
    Final { text: String, at_ms: u64, detected_lang: Option<String> },
}
```
- `audio::load_stream(manifest_path, target_hz) -> Result<PreparedStream, String>`
- `ws::connect_wss(url, headers) -> Result<WssSocket, String>` (연결 후 `set_nonblocking(true)`)
- `eval::print_report(stream, events)`
- 각 프로브는 자기 `main.rs`에서 100ms(1.0x 실시간) 간격으로 `stream.pcm`을 보내며 소켓을 논블로킹으로 읽어 `Vec<SttEvent>`를 채우고, EOF 뒤 마지막 수신으로부터 3초간 조용하면 종료해 `print_report`를 호출한다.

### 2.2 CLI 및 매니페스트
```text
probe-openai --manifest <path.json> [--model gpt-4o-mini-transcribe] [--vad server|semantic] [--no-terms]
probe-soniox --manifest <path.json> [--model stt-rt-v6] [--no-terms]
```
매니페스트 형식:
```json
{
  "name": "ko-en-interleaved",
  "terms": ["Stackbite", "BiteFoundry", "WASAPI", "Obsidian", "Live Captions"],
  "turns": [
    {
      "id": "t1",
      "lang": "ko",
      "file": "ko/105_001.flac",
      "reference": "오늘 회의 일정을 확인하겠습니다",
      "pause_after_ms": 1200
    },
    {
      "id": "t2",
      "lang": "en",
      "file": "en/1089_001.flac",
      "reference": "he hoped there would be stew for dinner",
      "pause_after_ms": 1200
    }
  ]
}
```
- `pause_after_ms` 생략 시 기본 `1200` ms. `reference` 생략 시 CER/WER은 `-`로 표시.

### 2.3 출력(실제 UX 판단용)과 `A3` 동일언어 번역 생략 검증
리포트는 요약 수치표 + **턴별 원문/실제 전사 대조표**를 함께 출력한다:
1. **요약표**:
   - **TTFP** (발화 시작 → 첫 partial, p50/p95 ms) — OpenAI가 VAD 커밋 전에도 delta를 실시간으로 주는지 직접 확인.
   - **Final 지연** (발화 종료 → 확정 문장, p50/p95 ms).
   - **Partial 재작성(flicker)**: 직전 partial의 접두사가 바뀐 횟수/비율.
   - **정확도**: `ko`/`ko-en` 턴 평균 CER(%), `en` 턴 평균 WER(%).
   - **용어 재현율**: `reference`에 포함된 `terms` 중 전사에 등장한 비율(`기본` vs `--no-terms`).
   - **동일언어 번역 생략(`A3`, `target=ko`)**: 턴별 `detected_lang`(Soniox 네이티브)과 **한글 음절 포함 기준(`has_hangul`: 한글 2음절 이상이면 한국어/한영혼용으로 간주해 번역 생략)** 두 가지 결과를 함께 찍어, 실제 혼합 문장(예: *"이번 PR에서 WASAPI loopback fix 했어요"*처럼 영어 단어가 더 길어 비율이 20%대인 한국어 문장)에서도 영어 번역 누락 없이 정확히 동작하는 규칙을 데이터로 확정한다.
2. **턴별 대조표**: `id | lang | ref | hyp | detected_lang | skip_ko | ttfp_ms | final_ms` — 10턴 실제 텍스트를 눈으로 바로 검수할 수 있다.

### 2.4 실측 데이터셋 (gitignored, 로컬/스크래치)
1. **`ko-en-interleaved.json` (추가 다운로드 0)**: M3-P 스크래치의 공개 실음성(`Zeroth-Korean` + `LibriSpeech test-clean`, 16 kHz FLAC)에서 한국어 5턴 + 영어 5턴 교차 10턴(~40초, 정답 전사 포함).
2. **`ko-en-codeswitch.json` (선택)**: 실제 한/영 문장 내 코드스위칭 + 고유명사 클립 1개(있으면 동일 명령으로 바로 측정).

---

## 3. 하드 게이트 vs 비교 지표

하드 게이트는 실제로 타협할 수 없는 3가지만 둔다. 나머지(지연·정확도·흔들림·비용·바이너리 증분)는 임의 컷오프로 탈락시키지 않고 리포트에 나란히 기록해 M4 본체 기본값·VAD·번역 생략 규칙 결정에 쓴다.

1. **하드 게이트 (필수)**:
   - Windows 11 `x86_64-pc-windows-msvc` + `-C target-feature=+crt-static` 릴리스 빌드 성공.
   - `scripts/check-imports.ps1` 종료 코드 `0` (동적 VC++ CRT DLL 0개).
   - `rustls-platform-verifier` 경유 실제 `wss://` 연결·스트리밍 성공 (`OPENAI_API_KEY` / `SONIOX_API_KEY` 절대 출력·저장 금지).
2. **비교 지표 (M4 설계 입력)**:
   - TTFP, Final 지연, Partial 재작성 비율
   - `ko` CER / `en` WER + 턴별 실제 전사 텍스트
   - `terms` 바이어싱 전후 고유명사 재현율
   - `A3` 동일언어 생략 정확도 (특히 영어 문장 오탐 0건 여부)
   - `probe-openai.exe` / `probe-soniox.exe` 바이너리 크기 증분

---

## 4. Anti-Defensive-Build 검토

### 4.1 크기 예산
| 크레이트 | Core 추정 | 3x Stop Line | 비고 |
|---|---:|---:|---|
| `harness` | ~140줄 | 420줄 | `audio.rs`(~50) + `ws.rs`(~45) + `eval.rs`(~45) |
| `probe-openai` | ~75줄 | 225줄 | CLI + `session.update` + 24 kHz base64 송신 + `delta`/`completed` 파싱 |
| `probe-soniox` | ~70줄 | 210줄 | CLI + `stt-rt-v6` 설정 + 16 kHz raw PCM 송신 + `tokens`/`<end>` 파싱 |

### 4.2 Added guards (코어 밖 경계 검사)
| Guard | 일반 사용에서 도달하는 경우 | 사용자가 보는 결과 |
|---|---|---|
| 환경변수 키 확인 (`OPENAI_API_KEY` / `SONIOX_API_KEY`) | 키 없이 프로브 실행 | 필요한 환경변수명 1줄 출력 후 종료 코드 1 (키 값 출력 금지) |
| 매니페스트·오디오 파일 오류 | 잘못된 경로 또는 깨진 WAV/FLAC | 원인 1줄 출력 후 종료 코드 1 |
| 서버 에러 프레임 / HTTP 비정상 응답 | 잘못된 모델명·인증 실패(401) | 서버 메시지 또는 상태 코드 1줄 출력 후 종료 코드 1 |

### 4.3 Left out, and the result (의도적으로 뺀 것)
- **메인 `crates/*` 수정 0줄**: 실측 전까지 본체 무영향.
- **`SttBackend` trait / `Box<dyn Iterator>` / `extra_mode` 제거**: 구현체가 2개뿐인 프로브에서 공용 함수 3개(`load_stream`, `connect_wss`, `print_report`)로 대체해 추상화·보일러플레이트 축소.
- **`SttEvent::Usage` 및 비용 계산기 제거**: 프로브에 과금 파서를 만들지 않고 스트림 재생 길이와 공개 단가로 리포트에 기록.
- **`--diarize` / `--target` / `--json` / `--pace` / `--chunk-ms` / `--hints` 제거**: M3 로컬 성문 분리가 이미 있고 실측 조건(100ms, 1.0x, `ko/en`)이 고정이므로 플래그 조합을 최소화.
- **로컬 가짜 TLS/WSS 서버 및 테스트 전용 인증서 우회 제거**: `ws.rs`에 `#[cfg(test)]` TLS 우회 코드를 넣지 않는다. 대신 각 프로브의 JSON 빌드/파싱을 순수 함수 단위 테스트로 검증하고, `ws.rs`는 `rustls-platform-verifier` 구성 확인 단위 테스트(`rtt-llm/src/transport.rs`와 동일 패턴) + Step 3 실제 엔드포인트 연결로 검증한다.
- **`tokio` / 자동 재연결 / 무음 송신 억제 / 실시간 마이크 캡처 제거**: Go 확정 후 M4 본체 스펙에서 실측 결과를 반영해 설계.

---

## 5. 실행 계획 (승인 시 2-Wave 병렬 진행)

1. **Wave 1 — `W1-m4p-harness`** (`claude-opus-5-5`, `xhigh`):
   - `probes/stt-bench/{.gitignore, Cargo.toml, harness/}` 구현 (`core ~140줄`, stop line `420줄`).
   - 완료 조건: `audio` 리샘플·스티칭, `eval` CER/WER·지연·`has_hangul` 판정, `ws` `rustls-platform-verifier` 설정 단위 테스트 통과 + `cargo clippy -- -D warnings` 통과.
2. **Wave 2 (병렬) — `W2-m4p-openai` + `W2-m4p-soniox`** (`claude-opus-5-5`, `xhigh`):
   - `W2-m4p-openai`: `probe-openai/` 구현 (`core ~75줄`, stop line `225줄`), 순수 프로토콜 JSON 빌드/파싱 단위 테스트 + `+crt-static` release 빌드 + `scripts/check-imports.ps1` exit 0.
   - `W2-m4p-soniox`: `probe-soniox/` 구현 (`core ~70줄`, stop line `210줄`), 순수 프로토콜 JSON 빌드/파싱 단위 테스트 + `+crt-static` release 빌드 + `scripts/check-imports.ps1` exit 0.
3. **실측 & 리포트 (`reports/M4-stt-bench-report.md`)**:
   - M3-P 스크래치의 한/영 실음성으로 `ko-en-interleaved.json` 생성 후 보유한 API 키(`OPENAI_API_KEY`, `SONIOX_API_KEY`)로 실측 실행.
   - 실측 결과를 바탕으로 M4 (`v0.15.0`) 본체 스펙(`docs/m4-stt-plan.md`) 작성.
