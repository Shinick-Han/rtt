# W1-m4p-harness: `probes/stt-bench` 공용 유틸리티 하네스

```text
Goal: Build the standalone `probes/stt-bench` mini-workspace and `harness` crate (`audio::load_stream`, `ws::connect_wss` via sync `tungstenite` + `rustls` `ring` + `rustls-platform-verifier`, `eval::print_report`) with tiny compiling stubs for `probe-openai` and `probe-soniox`.
Size: core about 140 lines; stop and report if production code passes 420 lines
Don't: touch `crates/*` or root `Cargo.toml`; add `tokio`, `aws-lc-rs`, `rodio`, `symphonia`, or `clap`; add a `SttBackend` trait, `SttEvent::Usage`, `--target`, `--diarize`, `--json`, or any test-only TLS bypass (`DangerCertVerifier`, `ws://` fallback)
Done when: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` pass inside `probes/stt-bench` AND `cargo build --release -p probe-openai` passes `scripts/check-imports.ps1` (baseline size recorded)
Objections: one section in `reports/W1-m4p-harness.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`, Branch: `feat/m4p-harness`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조 문서: `docs/m4-stt-bench-plan.md`, `docs/tasks/COMMON.md`, `crates/rtt-llm/src/transport.rs` (platform-verifier 테스트 패턴 참고).
- `crates/*`, 루트 `Cargo.toml`, `Cargo.lock`, `docs/HANDOVER.md`는 절대 수정하지 않는다.
- 커밋 author email은 `61560116+Shinick-Han@users.noreply.github.com`을 사용한다.

## 1. 소유 경로
- `probes/stt-bench/.gitignore`
- `probes/stt-bench/Cargo.toml`
- `probes/stt-bench/harness/**`
- `probes/stt-bench/probe-openai/{Cargo.toml,src/main.rs}` (Wave 2가 교체할 최소 컴파일 스텁)
- `probes/stt-bench/probe-soniox/{Cargo.toml,src/main.rs}` (Wave 2가 교체할 최소 컴파일 스텁)
- `reports/W1-m4p-harness.md`

## 2. 구현 사양

### 2.1 미니 워크스페이스 및 `.gitignore`
- `probes/stt-bench/.gitignore`: `target/`, `fixtures/`, `*.wav`, `*.flac`.
- `probes/stt-bench/Cargo.toml`:
  - `[workspace]`, `resolver = "2"`, `members = ["harness", "probe-openai", "probe-soniox"]`
  - `[profile.release]`: `lto = true`, `strip = true`
- 두 스텁 바이너리(`probe-openai`, `probe-soniox`)는 `harness`에 의존하고 `eprintln!("stub")` 후 종료 코드 2를 반환한다(Wave 2 충돌 방지 + 베이스라인 `.exe` 크기 실측용).
- **의존성 주의**:
  - `rustls = { version = "0.23", default-features = false, features = ["ring", "std", "tls12"] }` (`aws-lc-rs` 금지 — Windows `+crt-static` 호환과 루트 `Cargo.lock` 일치)
  - `rustls-platform-verifier = "0.7"`
  - `tungstenite = { version = "0.26", default-features = false, features = ["handshake"] }` (최신 호환 버전 사용 가능, `tokio`·`native-tls` 금지)
  - `hound = "3.5"`, `claxon = "0.4"`, `serde = { version = "1", features = ["derive"] }`, `serde_json = "1"`, `url = "2"`

### 2.2 공개 타입 및 모듈 (`harness/src/lib.rs`)
```rust
pub mod audio;
pub mod eval;
pub mod ws;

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
    Partial { text: String, at_ms: u64 },
    Final { text: String, at_ms: u64, detected_lang: Option<String> },
}
```
- `SttBackend` trait이나 `Box<dyn Iterator>`는 만들지 않는다.

### 2.3 오디오 로드 및 스티칭 (`harness/src/audio.rs`)
- `pub fn load_stream(manifest_path: &Path, target_hz: u32) -> Result<PreparedStream, String>`:
  - 매니페스트 JSON 파싱:
    ```json
    {
      "name": "ko-en-interleaved",
      "terms": ["Stackbite"],
      "turns": [
        { "id": "t1", "lang": "ko", "file": "ko/105_001.flac", "reference": "...", "pause_after_ms": 1200 }
      ]
    }
    ```
    (`terms`, `reference`, `pause_after_ms`는 optional; `pause_after_ms` 기본값 `1200`).
  - `file`은 매니페스트 디렉터리 기준 상대 경로 허용.
  - WAV(`hound`, i16/i24/i32/f32) 및 FLAC(`claxon`, 16/24-bit)을 채널 평균 모노 `f32`로 읽고 `target_hz`로 선형 보간 리샘플 후 `i16`으로 변환.
  - 각 턴의 `start_ms` / `end_ms`를 누적 기록하면서 `pcm`에 이어 붙이고, 각 턴 뒤에 `pause_after_ms` 무음(0), 맨 마지막에 추가 `2,000 ms` 무음 꼬리를 붙인다(마지막 턴 뒤 총 무음이 `max(pause_after_ms, 2000)`ms 이상이면 됨).
  - 빈 `turns` 또는 파일 오류 시 원인 1줄 에러 반환.

### 2.4 동기 `wss://` 연결 (`harness/src/ws.rs`)
- `pub type WssSocket = tungstenite::WebSocket<rustls::StreamOwned<rustls::ClientConnection, std::net::TcpStream>>;`
- `pub fn connect_wss(url: &str, headers: &[(&str, &str)]) -> Result<WssSocket, String>`:
  1. `rustls::crypto::ring::default_provider().install_default()` 1회 보장(`Once`).
  2. `rustls::ClientConfig::builder().with_platform_verifier()`(또는 `rustls_platform_verifier::ConfigVerifierExt`의 실제 0.7 API — Cargo 캐시 소스 확인)로 TLS 설정 구성 (`build_tls_config()` 헬퍼 분리).
  3. `url::Url::parse(url)`로 `wss://` 스킴·호스트·포트 파싱 → `TcpStream::connect_timeout` 또는 `TcpStream::connect` (`nodelay(true)`, 핸드셰이크 동안 읽기 타임아웃 15초).
  4. `rustls::ClientConnection::new` + `StreamOwned::new`, `tungstenite::handshake::client::generate_key()`와 `headers`를 담은 `tungstenite::http::Request`로 `tungstenite::client(request, tls_stream)` 핸드셰이크 수행.
  5. 핸드셰이크 성공 후 `socket.get_ref().get_ref().set_nonblocking(true)` 설정해 반환.
- 에러 메시지에 `headers` 값(특히 `Authorization` 토큰)을 절대 포함하지 않는다.
- `pub fn is_would_block(err: &tungstenite::Error) -> bool` 작은 헬퍼 제공(Wave 2의 non-blocking 읽기/쓰기 루프 공용).

### 2.5 평가 및 리포트 출력 (`harness/src/eval.rs`)
- `pub fn has_hangul_ko(text: &str) -> bool`: 한글 음절(`'가'..='힣'`)이 2개 이상이면 `true`.
- `pub fn cer(reference: &str, hypothesis: &str) -> f64`: 공백·구두점 제거 및 소문자 정규화 후 문자 레벤슈타인 거리 / 기준 문자 수.
- `pub fn wer(reference: &str, hypothesis: &str) -> f64`: 구두점 제거·소문자 공백 분리 후 단어 레벤슈타인 거리 / 기준 단어 수.
- `pub fn print_report(backend: &str, model: &str, stream: &PreparedStream, events: &[SttEvent])`:
  - `Final` 이벤트를 시간순으로 `stream.turns`에 매칭(각 `Final.at_ms`가 속하거나 가장 직전에 끝난 턴 구간 `[turn.start_ms, next_turn.start_ms)`에 묶고, 같은 턴 내 여러 Final이 오면 공백으로 결합).
  - 각 턴의 `ttfp_ms` = 해당 턴 구간 첫 비어있지 않은 `Partial` (또는 `Final`) 시각 - `turn.start_ms`.
  - 각 턴의 `final_ms` = 해당 턴 마지막 `Final.at_ms` - `turn.end_ms` (음수 가능: 조기 확정).
  - **Partial 재작성(flicker)**: 같은 턴 내 연속된 두 `Partial`에서 새 텍스트가 이전 텍스트로 시작(`starts_with`)하지 않으면 rewrite +1; 전체 partial 중 rewrite 횟수·비율(%) 집계.
  - **용어 재현율**: `stream.terms` 중 `reference`에 등장(대소문자 무시)한 항목 대비 `hypothesis`에 등장한 비율.
  - **동일언어 번역 생략(`A3`, `target=ko`)**: 정답 `expected_skip = (turn.lang == "ko" || turn.lang == "ko-en")`. 각 턴에 대해 `detected_lang` 기반(`Some("ko")`)과 `has_hangul_ko(&hyp)` 두 결과를 출력하고, 영어(`en`) 턴 오탐(false skip) 건수를 별도 표기.
  - stdout에 깔끔한 Markdown **Summary 표** + **Per-Turn 표(`id | lang | ref | hyp | det_lang | skip_ko | ttfp_ms | final_ms`)** 출력.

### 2.6 단위 테스트
- `audio`: 임시 WAV(`hound`) 48 kHz 스테레오 → 16 kHz / 24 kHz 모노 리샘플, 2턴 스티칭 + `start_ms`/`end_ms` + 2초 꼬리 길이 검증.
- `ws`: `build_tls_config()`가 `rustls-platform-verifier`로 정상 생성됨 검증 + `ws://`(비보안 스킴) 거부 검증. (테스트용 인증서 우회 코드 금지.)
- `eval`: `cer`/`wer` 정확도, `has_hangul_ko` (`"이번 PR에서 WASAPI loopback fix 했어요"` → `true`, `"We need to deploy the fix"` → `false`), partial rewrite 카운트, 턴 매칭·용어 재현율 검증.

## 3. 완료 보고 (`reports/W1-m4p-harness.md`)
`anti-defensive-build` §5 형식 포함:
1. 첫 줄 완료 여부 + 커밋 해시
2. `Core: estimated 140, actual M. Added: code X lines, tests Y lines.`
3. Added guards 표, Left out 목록, Objections(있으면)
4. 검증 결과 (`probes/stt-bench`에서 실행):
   - `cargo fmt --check`
   - `cargo clippy --workspace --all-targets -- -D warnings`
   - `cargo test --workspace`
   - `cargo build --release -p probe-openai` → 스텁 `target/release/probe-openai.exe` 크기(bytes) 및 `pwsh -NoProfile -ExecutionPolicy Bypass -File ..\..\scripts\check-imports.ps1 target\release\probe-openai.exe` exit 0 + 전체 DLL 목록.
5. `stackbite-room report --state completed --message-file <요약파일>` 전송.
