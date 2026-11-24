# W2 Report — LLM (`llm-done`)

## 1. 완료한 작업 항목 번호와 미완료 항목

- **완료 (`T2.1`~`T2.6` 전체)**:
  - `T2.1`: `OpenAiClient` (`crates/rtt-llm/src/client.rs`, `src/transport.rs`, `src/key.rs`)
    - `POST {api_base}/chat/completions`, `ureq` 3.5.2 기반 blocking HTTP + keep-alive 연결 풀 재사용 + 끊긴 keep-alive 연결 1회 자동 재연결(신규 연결 실패 시 재시도 없음).
    - 키 관리 격리(`src/key.rs`): `KeySource::System`(프로세스 `OPENAI_API_KEY` → Windows `HKCU\Environment` 폴백, `#![forbid(unsafe_code)]`), `KeySource::Static`, `KeySource::Missing`. `ApiKey`·`KeySource`·`OpenAiClient`의 `Debug` 출력에서 키 마스킹, 모든 오류·로그 경로에서 키 및 `Bearer ...` 토큰 제거.
    - 시간 제한: 연결 5초, 번역 전체 10초, 답변 전체 30초(`ClientTimeouts`로 테스트 시 조정 가능).
    - `HTTP 429` → `LlmError::RateLimited { retry_after_ms }` (`Retry-After` 정수·소수 초 반영), 기타 비-2xx → `LlmError::Api { status, message }` (300자 절단 및 키 제거).
  - `T2.2`: `Translator` 구현 — `model` + `messages`(system → context user/assistant 쌍 → 대상 user `🔤 ... 🔤`) + `translate_extra`만 전송(`temperature` 등 불필요 필드 미포함). 응답에서 `🔤` 및 앞뒤 공백 제거. `usage.prompt_tokens`, `prompt_tokens_details.cached_tokens`, `completion_tokens`를 `Usage`로 변환.
  - `T2.3`: `ReplySuggester` 구현 — `stream: true`, `stream_options: {"include_usage": true}`, user 메시지 `Transcript (oldest first):\n- ...`. `BufReader::read_until(b'\n')`로 SSE를 바이트 단위로 읽어 줄·UTF-8 경계 분할 안전 처리, `on_delta`에 누적 전체 텍스트 전달, 마지막 `usage` 청크 반영, `[DONE]` 종료 처리.
  - `T2.4`: `parse_reply(raw) -> Option<ReplySet>` (`crates/rtt-llm/src/parse.rs`) — 빈 줄 제거, `^(?:line|reply|option)\s*\d+\s*[:.)-]\s*` 대소문자 무시 라벨 제거, 첫 줄 `▶` 제거(`target_en`), 둘째 줄(`target_ko`), 이후 2줄씩 `ReplyPair` 구성(1쌍 미만이면 `None`).
  - `T2.5`: 프롬프트 2종 원문 그대로 `crates/rtt-llm/prompts/`에 배치 후 `include_str!` 임베드(`translate_system.txt` 512B = `docs/reference/translate-prompt.txt` 바이트 일치, `reply_system.txt` 1,257B = `rtt_helper.py` `REPLY_SYSTEM` 바이트 일치).
  - `T2.6`: 표준 라이브러리 `std::net::TcpListener` 기반 `127.0.0.1:0` 가짜 HTTP 서버 및 자동 테스트(`crates/rtt-llm/tests/llm_tests.rs`), `crates/rtt-llm/README.md` 작성.
- **미완료**: 없음.

## 2. 품질 검사 실행 결과

`scripts/check.ps1`이 아직 브랜치에 없으므로 C-QA 3개 명령을 직접 실행함.
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w2\target` (WorkBite Task ID 없음, 계획서 12장 D3 적용).
- 실행 명령: `cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
- 결과: 종료 코드 0 (경고 0, 런타임 경로 `unwrap`/`expect`/`panic!` 0건, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]` 통과).
  - `rtt-core` unit: 6 passed
  - `rtt-llm` unit: 11 passed
  - `rtt-llm` integration (`tests/llm_tests.rs`): 10 passed, 1 ignored (`a2_5_live_openai_smoke_test`)
  - 전체 자동 테스트: 27 passed, 0 failed, 1 ignored (`tests/llm_tests.rs` 실행 시간 0.60s).

## 3. 인수 기준별 통과 여부와 측정값

| 기준 | 상태 | 근거 / 측정값 |
|---|---|---|
| U5 (`ureq` 3.5.2 SSE + 2초 내 취소) | 통과 | `CancellableConnector`/`CancellableTransport`(소켓 읽기 200ms 슬라이스)로 `ureq` 3.5.2 keep-alive 풀과 2초 내 취소 모두 검증(`a2_1_and_u5_cancel_in_flight_translate_within_2s`, `u5_sse_mid_stream_cancellation_completes_within_2s`, 취소 후 반환 < 0.6s) |
| A2.1 (가짜 서버 번역·context·429·500·Timeout·취소·깨진 JSON) | 통과 | `a2_1_translate_success_and_context_body_shape`, `a2_1_rate_limited_429_and_server_error_500`, `a2_1_timeout_and_broken_json_and_missing_key`, `a2_1_and_u5_cancel_in_flight_translate_within_2s`, `t2_1_keep_alive_reuses_connection_and_reconnects_once_on_stale_close` 전부 통과 |
| A2.2 (SSE 다중 청크·줄/UTF-8 경계 분할·usage·`[DONE]`) | 통과 | `a2_2_sse_streaming_mid_line_mid_utf8_usage_and_done`(17바이트 청크 분할로 줄 및 UTF-8 경계 절단 검증), `a2_2_sse_broken_json_returns_bad_response` 통과 |
| A2.3 (`parse_reply` 8줄·라벨·빈 줄·줄 부족·한 줄 안내문) | 통과 | `parse::tests::*` 4개 + `t2_5_prompts_are_non_empty_and_well_formed` 통과 |
| A2.4 (모든 오류 경로·Debug·로그에서 키 미노출) | 통과 | `a2_4_key_never_leaks_in_any_error_debug_or_log` (401/500/429/깨진 JSON/SSE 깨진 JSON/네트워크 오류/취소/Debug/전수 캡처 로그에서 가짜 키 및 자막 텍스트 0건) + `key::tests::*` 통과 |
| A2.5 (실호출 스모크 `RTT_LIVE_TEST=1`, 1회 실행) | 통과 | `a2_5_live_openai_smoke_test` 1회 실행 통과 (총 3.49s): 번역 1회(`tokens=122/12`, `cached=0`, `latency=1995ms`, `$0.000146`), 답변 1회(`deltas=80`, `parsed=true`, `tokens=312/84`, `cached=0`, `$0.000612`), 합계 `$0.000758` (`< $0.01`) |

## 4. 계약에서 벗어난 점, 임시 우회

계약(`rtt-core`, 계획서 5~7장)에서 벗어난 점 없음. 구현 판단 및 `rtt_helper.py`와의 차이점:

1. **U5 취소 구현 방식**: `ureq` 3.5.2의 `Agent::shutdown()`은 공유 풀 전체를 영구 종료하므로, `RustlsConnector` 앞에 인스턴스 단위(전역 가변 상태 없음) `CancellableConnector`/`CancellableTransport`를 삽입해 소켓 읽기를 200ms 단위로 분할하며 `CancelToken`을 확인함(계획서 U5 대안과 동일 원리를 `ureq` 3.5.2 커넥터 체인 안에 통합). keep-alive 연결 재사용과 TLS를 모두 유지함.
2. **`HKCU\Environment` 조회 (`unsafe` 금지 준수)**: C-RT-6(`rtt-llm`에서 `unsafe` 불허)을 지키기 위해 `reg.exe query HKCU\Environment /v OPENAI_API_KEY`를 `CREATE_NO_WINDOW(0x08000000)`로 호출하고 출력을 파싱함(`#![forbid(unsafe_code)]`).
3. **`rtt_helper.py`와 계획서 7.2 차이 (계획서 우선 적용)**:
   - 번역 타임아웃: `rtt_helper.py`는 20초, 계획서 7.2는 연결 5초 / 번역 10초 / 답변 30초 → 계획서 값 적용.
   - 답변 파싱: `rtt_helper.py`는 `has_hangul` 기반 줄 단위 렌더링(`▶` 유지), 계획서 7.2는 `parse_reply`로 `▶` 제거 후 `ReplySet` 구조화 → 계획서 규칙 적용.
   - 엔드포인트: `rtt_helper.py`는 `api.openai.com` 고정, 계획서 7.2는 설정 `api_base` 사용 → 계획서 규칙 적용.
   - 깨진 SSE JSON 청크: `rtt_helper.py`는 무시(`continue`), `rtt-llm`은 `LlmError::BadResponse` 반환.
   - `Usage.model`: OpenAI 응답의 날짜 접미사 스냅샷 모델명이 아니라 설정된 모델명(`translate_model`/`reply_model`)을 기록해 `rtt_core::PriceTable::cost_usd` 조회가 일치하도록 유지(`rtt_helper.py`와 동일).
4. **`Cargo.lock`**: 계획서 12장 2항에 따라 `crates/rtt-llm/Cargo.toml`에 루트 `[workspace.dependencies]`의 허용 crate(`ureq`, `serde`, `serde_json`, `regex`, `log`)를 추가하면서 자동 갱신됨(통합 시 W0 정리 대상).

## 5. 열린 질문

- 없음. 다음 지시를 대기함.
