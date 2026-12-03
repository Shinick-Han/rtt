# W2-m4p-openai: 후보 A (OpenAI Realtime Transcription) 프로브 구현

```text
Goal: Implement `probes/stt-bench/probe-openai` for `wss://api.openai.com/v1/realtime?intent=transcription` using `harness` (sync `tungstenite` + `rustls-platform-verifier`), verify pure protocol unit tests, `--release` (`+crt-static`), and `scripts/check-imports.ps1`.
Size: core about 75 lines; stop and report if production code passes 225 lines
Don't: touch `harness/`, `probe-soniox/`, `probes/stt-bench/Cargo.toml`, or `crates/*`; print or store `OPENAI_API_KEY`; add `tokio`, `clap`, `--target`, `--json`, usage/cost parsers, or a local mock TLS server
Done when: `cargo fmt --check`, `cargo clippy -p probe-openai --all-targets -- -D warnings`, `cargo test -p probe-openai`, `cargo build --release -p probe-openai`, and `scripts/check-imports.ps1 target/release/probe-openai.exe` exit 0
Objections: one section in `reports/W2-m4p-openai.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w2`, Branch: `feat/m4p-openai`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조 문서: `docs/m4-stt-bench-plan.md`, `probes/stt-bench/harness/src/lib.rs`, `docs/tasks/COMMON.md`.
- 커밋 author email은 `61560116+Shinick-Han@users.noreply.github.com`을 사용한다.
- **실제 OpenAI API 호출은 하지 않는다** (오케스트레이터가 병합 후 실행). `OPENAI_API_KEY` 값을 절대 출력·기록하지 않는다.

## 1. 소유 경로
- `probes/stt-bench/probe-openai/**`
- `reports/W2-m4p-openai.md`

## 2. 구현 사양 (`probes/stt-bench/probe-openai/src/main.rs`)

### 2.1 CLI 인자 (`std::env::args()` 직접 파싱)
```text
probe-openai --manifest <path.json> [--model gpt-4o-mini-transcribe] [--vad server|semantic] [--no-terms]
```
- 기본값: `model = "gpt-4o-mini-transcribe"`, `vad = "server"`, `use_terms = true`.
- API 키: 환경변수 `OPENAI_API_KEY` 읽기. 비어 있거나 없으면 `Missing OPENAI_API_KEY environment variable` 한 줄 출력 후 종료 코드 1.

### 2.2 OpenAI Realtime Transcription 프로토콜
- URL: `wss://api.openai.com/v1/realtime?intent=transcription`
- 헤더: `("Authorization", &format!("Bearer {api_key}"))`
- 연결 직후 `session.update` JSON 전송 (GA transcription 세션 스키마):
  ```json
  {
    "type": "session.update",
    "session": {
      "type": "transcription",
      "audio": {
        "input": {
          "format": { "type": "audio/pcm", "rate": 24000 },
          "transcription": { "model": "<model>", "prompt": "<terms joined by ', ' when use_terms && !terms.is_empty()>" },
          "turn_detection": { "type": "server_vad" }
        }
      }
    }
  }
  ```
  - `--vad semantic`이면 `"turn_detection": { "type": "semantic_vad" }`.
  - `prompt`는 `use_terms && !stream.terms.is_empty()`일 때만 포함 (예: `format!("Domain terms: {}", stream.terms.join(", "))`).
- 오디오 송신:
  - `harness::audio::load_stream(&manifest, 24_000)` 로드.
  - 100ms 단위(`2,400` 샘플 = `4,800`바이트 little-endian `i16`)로 `base64` 인코딩해 `{"type":"input_audio_buffer.append","audio":"<b64>"}` 텍스트 프레임 전송.
  - 시작 시각(`Instant::now()`) 기준 1.0x 실시간 페이싱(청크 `i`는 `i * 100ms` 도달 시 송신).
  - 마지막 청크 송신 후 `{"type":"input_audio_buffer.commit"}` 1회 전송.
- 비블로킹 수신 루프:
  - 매 반복마다 `ws.read()`를 `is_would_block`이 나올 때까지 드레인하고, 할 일이 없으면 `thread::sleep(Duration::from_millis(5))`.
  - 서버 이벤트 파싱(순수 함수로 분리해 단위 테스트):
    - `conversation.item.input_audio_transcription.delta`: `item_id`별 누적 버퍼에 `delta`를 이어 붙여 `SttEvent::Partial { text, at_ms }` 기록.
    - `conversation.item.input_audio_transcription.completed`: 최종 `transcript`(trim, 비어있지 않을 때)를 `SttEvent::Final { text, at_ms, detected_lang: None }`로 기록하고 해당 `item_id` 버퍼 정리. (혹시 응답 JSON에 `language` 문자열 필드가 존재하면 `detected_lang`에 그대로 담아 둔다.)
    - `error`: 에러 메시지 출력 후 실패 종료 (API 키 노출 금지).
    - `Close` 프레임 수신 시 루프 종료.
  - EOF(`input_audio_buffer.commit`) 이후 마지막 이벤트 수신으로부터 3초간 추가 수신이 없으면 정상 종료(`ws.close(None)` 시도 후)하고 `harness::eval::print_report("openai-realtime", &model, &stream, &events)` 호출.

### 2.3 순수 단위 테스트
- `build_session_update`: `server_vad` / `semantic_vad`, `terms` 포함(`prompt` 존재) / `--no-terms`(`prompt` 미포함) JSON 구조 확인.
- `encode_audio_append`: `i16` 리틀엔디안 → base64 라운드트립 확인.
- `handle_server_message`: `delta` 2회 누적 → `Partial` 2개, `completed` → `Final` 1개 + 버퍼 정리, `error` → `Err(...)` 확인.

### 2.4 빌드 & 정적 검증 (`probes/stt-bench`에서 실행)
- `cargo fmt --check`
- `cargo clippy -p probe-openai --all-targets -- -D warnings`
- `cargo test -p probe-openai`
- `cargo build --release -p probe-openai`
- `pwsh -NoProfile -ExecutionPolicy Bypass -File ..\..\scripts\check-imports.ps1 target\release\probe-openai.exe` (exit 0 확인)
- `target\release\probe-openai.exe` 정확한 바이트 크기 기록.

## 3. 완료 보고 (`reports/W2-m4p-openai.md`)
1. 첫 줄 완료 여부 + 커밋 해시
2. `Core: estimated 75, actual M. Added: code X lines, tests Y lines.`
3. Added guards 표, Left out 목록, Objections(있으면)
4. 검증 결과: `fmt`/`clippy`/`test`, `probe-openai.exe` 크기(bytes / MiB), `check-imports.ps1` exit 0 및 전체 DLL 목록.
5. `stackbite-room report --state completed --message-file <요약파일>` 전송.
