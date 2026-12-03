# W2-m4p-soniox: 후보 B (Soniox Real-Time `stt-rt-v6`) 프로브 구현

```text
Goal: Implement `probes/stt-bench/probe-soniox` for `wss://stt-rt.soniox.com/transcribe-websocket` (`stt-rt-v6`) using `harness` (sync `tungstenite` + `rustls-platform-verifier`), verify pure protocol unit tests, `--release` (`+crt-static`), and `scripts/check-imports.ps1`.
Size: core about 70 lines; stop and report if production code passes 210 lines
Don't: touch `harness/`, `probe-openai/`, `probes/stt-bench/Cargo.toml`, or `crates/*`; print or store `SONIOX_API_KEY`; add `tokio`, `clap`, `--diarize`, `--target`, `--json`, usage/cost parsers, or a local mock TLS server
Done when: `cargo fmt --check`, `cargo clippy -p probe-soniox --all-targets -- -D warnings`, `cargo test -p probe-soniox`, `cargo build --release -p probe-soniox`, and `scripts/check-imports.ps1 target/release/probe-soniox.exe` exit 0
Objections: one section in `reports/W2-m4p-soniox.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w3`, Branch: `feat/m4p-soniox`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조 문서: `docs/m4-stt-bench-plan.md`, `probes/stt-bench/harness/src/lib.rs`, `docs/tasks/COMMON.md`.
- 커밋 author email은 `61560116+Shinick-Han@users.noreply.github.com`을 사용한다.
- **실제 Soniox API 호출은 하지 않는다** (오케스트레이터가 병합 후 실행). `SONIOX_API_KEY` 값을 절대 출력·기록하지 않는다.

## 1. 소유 경로
- `probes/stt-bench/probe-soniox/**`
- `reports/W2-m4p-soniox.md`

## 2. 구현 사양 (`probes/stt-bench/probe-soniox/src/main.rs`)

### 2.1 CLI 인자 (`std::env::args()` 직접 파싱)
```text
probe-soniox --manifest <path.json> [--model stt-rt-v6] [--no-terms]
```
- 기본값: `model = "stt-rt-v6"`, `use_terms = true`.
- API 키: 환경변수 `SONIOX_API_KEY` 읽기. 비어 있거나 없으면 `Missing SONIOX_API_KEY environment variable` 한 줄 출력 후 종료 코드 1.

### 2.2 Soniox Real-Time WebSocket 프로토콜
- URL: `wss://stt-rt.soniox.com/transcribe-websocket`
- 헤더: `("Authorization", &format!("Bearer {api_key}"))`
- 연결 직후 초기화 JSON 텍스트 프레임 1회 전송:
  ```json
  {
    "model": "<model>",
    "audio_format": "pcm_s16le",
    "sample_rate": 16000,
    "num_channels": 1,
    "language_hints": ["ko", "en"],
    "enable_endpoint_detection": true,
    "enable_language_identification": true,
    "context": { "terms": ["..."] }
  }
  ```
  - `context` 필드는 `use_terms && !stream.terms.is_empty()`일 때만 포함.
- 오디오 송신:
  - `harness::audio::load_stream(&manifest, 16_000)` 로드.
  - 100ms 단위(`1,600` 샘플 = `3,200`바이트 little-endian `i16`)를 raw `Message::Binary` 프레임으로 1.0x 실시간 페이싱 송신.
  - 모든 청크 송신 후 EOF 신호로 빈 바이너리 프레임 `Message::Binary(Vec::new().into())` (또는 문서 표준 빈 프레임) 1회 전송.
- 비블로킹 수신 루프 및 토큰 어셈블러(순수 함수로 분리해 단위 테스트):
  - 매 반복마다 `ws.read()`를 `is_would_block`이 나올 때까지 드레인, 유휴 시 `thread::sleep(Duration::from_millis(5))`.
  - 서버 JSON 응답 구조:
    - `error_code` / `error_message`가 비어있지 않으면 즉시 에러 반환(API 키 노출 금지).
    - `tokens: Vec<{ text: String, is_final: bool, language: Option<String> }>`:
      - `is_final == true`이고 `text == "<end>"` 또는 `"<fin>"`: 현재 누적된 확정 텍스트(`final_buf`)가 비어있지 않으면 `SttEvent::Final { text, at_ms, detected_lang }` 방출 후 버퍼·언어 카운터 초기화. (`detected_lang`은 해당 턴 확정 토큰들의 비공백 문자 수 가중 최빈 `language`.)
      - 그 외 `is_final == true` 토큰: `final_buf`에 이어 붙이고 해당 `language` 문자 수 누적.
      - `is_final == false` 토큰: 이번 응답의 임시 `non_final_buf`에만 이어 붙임.
      - 응답 처리 후 `combined = format!("{final_buf}{non_final_buf}").trim()`이 비어있지 않고 직전 방출한 partial과 다르면 `SttEvent::Partial { text: combined, at_ms }` 방출.
    - `finished: true`이거나 `Close` 프레임 수신 시 남은 `final_buf`가 있으면 마지막 `SttEvent::Final` 방출 후 루프 종료.
  - EOF 전송 후 3초간 추가 수신이 없으면 남은 `final_buf` flush 후 정상 종료하고 `harness::eval::print_report("soniox-rt", &model, &stream, &events)` 호출.

### 2.3 순수 단위 테스트
- `build_init_config`: `terms` 포함 시 `context.terms` 존재, `--no-terms` 시 `context` 미포함, `pcm_s16le`/`16000`/`num_channels: 1` 확인.
- `TokenAssembler`:
  - `is_final: false` 토큰 교체 → `Partial` 갱신 확인
  - `is_final: true` 토큰 누적 + `<end>` 토큰 → `Final` 방출 및 최빈 `detected_lang` 계산 확인 (예: 한국어+영어 혼합 토큰에서 문자 수 우세 언어 선택)
  - `finished: true` 시 잔여 `final_buf` flush 확인
  - `error_message` 응답 시 `Err(...)` 반환 확인.

### 2.4 빌드 & 정적 검증 (`probes/stt-bench`에서 실행)
- `cargo fmt --check`
- `cargo clippy -p probe-soniox --all-targets -- -D warnings`
- `cargo test -p probe-soniox`
- `cargo build --release -p probe-soniox`
- `pwsh -NoProfile -ExecutionPolicy Bypass -File ..\..\scripts\check-imports.ps1 target\release\probe-soniox.exe` (exit 0 확인)
- `target\release\probe-soniox.exe` 정확한 바이트 크기 기록.

## 3. 완료 보고 (`reports/W2-m4p-soniox.md`)
1. 첫 줄 완료 여부 + 커밋 해시
2. `Core: estimated 70, actual M. Added: code X lines, tests Y lines.`
3. Added guards 표, Left out 목록, Objections(있으면)
4. 검증 결과: `fmt`/`clippy`/`test`, `probe-soniox.exe` 크기(bytes / MiB), `check-imports.ps1` exit 0 및 전체 DLL 목록.
5. `stackbite-room report --state completed --message-file <요약파일>` 전송.
