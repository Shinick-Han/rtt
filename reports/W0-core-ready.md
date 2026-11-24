# W0 Report — Phase 1a (`core-ready`)

## 1. 완료한 작업 항목 번호와 미완료 항목

- **완료**:
  - `T0.1`: 루트 `Cargo.toml` workspace(`members = ["crates/*"]`, `exclude = ["probes", ".worktrees"]`), `[workspace.package]`(`edition = "2021"`), `[workspace.dependencies]`(계획서 11장 외부 crate 9개 + 내부 crate 8개 path 의존성), `[profile.release]`(`lto = true`, `strip = true`, `panic = "abort"` 미설정), `Cargo.lock` 생성.
  - `T0.2`: `crates/rtt-core` 계약 구현 (`#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`):
    - 6.1 공용 기본 타입: `CONTRACT_VERSION = 1`, `SentenceId`, `Timestamp`, `StopToken`, `CancelToken`.
    - 6.2 자막 계약: `Phase`, `SentenceUpdate`, `SourceStatus`, `CaptionEvent`, `CaptionSink`, `CaptionSource`.
    - 6.3 LLM 계약: `Usage`, `ContextPair`, `TranslateRequest`, `TranslateOutput`, `ReplyRequest`, `ReplyPair`, `ReplySet`, `ReplyOutput`, `LlmError` (`thiserror::Error`), `Translator`, `ReplySuggester`.
    - 6.4 비용 계산: `Price`, `PriceTable` (`cost_usd` 및 필수 테스트 벡터 4개 통과).
    - 6.5 UI 계약: `EntryState`, `LogEntry`, `ReplyState`, `StatsSnapshot`, `UiUpdate`, `UiCommand`, `UiSink`, `UiCommandSink`.
    - 6.7 설정 기본값: `Config` (19개 키 전체 기본값 + 단위 테스트).
    - 시계 계약 추가: `Clock` trait, `SystemClock` (W1 T1.5, W4 A4.5, testkit 수동 시계용).
  - 나머지 7개 crate stub (`rtt-testkit`, `rtt-captions`, `rtt-llm`, `rtt-ui`, `rtt-store`, `rtt-pipeline`, `rtt-app`): `rtt-core` 의존성, (`rtt-testkit` 제외) `rtt-testkit` dev 의존성, 외부 의존성 없음.
- **미완료 (다음 단계)**:
  - 단계 1b: `T0.3` (`crates/rtt-testkit` 구현 + README + 단위 테스트), `T0.6` (`scripts/check.ps1`, `scripts/measure.ps1`).
  - M2 통합 (`T0.7`~`T0.10`): 오케스트레이터 별도 지시 대기.
  - `T0.4`(G-UI, W3), `T0.5`(G-UIA, W1): 계획서 12장에 따라 재배정됨.

## 2. 품질 검사 실행 결과

`scripts/check.ps1`은 단계 1b에서 작성 예정이므로 C-QA 3개 명령 및 `cargo build --workspace`를 직접 실행함.
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w0\target` (WorkBite Task ID 없음, 계획서 12장 D3 적용).
- 명령: `cargo fmt --check && cargo build --workspace && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace`
- 결과: 종료 코드 0 (경고 0, 테스트 6/6 통과).
  - `rtt-core` 단위 테스트 6개 통과 (`cost_vectors_from_section_6_4`, `config_defaults_match_section_6_7`, `config_deserializes_empty_and_unknown_keys`, `stop_token_propagates_across_clones`, `cancel_token_propagates_across_clones`, `sentence_id_and_timestamp_helpers`).

## 3. 인수 기준별 통과 여부와 측정값

| 기준 | 상태 | 근거 / 측정값 |
|---|---|---|
| 빈 저장소에서 `cargo build --workspace`, `cargo test --workspace`, `clippy -D warnings` 통과 | 통과 | 8개 crate 전체 빌드(4.38s), clippy(1.91s), test(0.89s) 종료 코드 0 |
| 6장의 모든 타입·trait이 `rtt-core`에서 공개되고 문서 주석이 있음 | 통과 | `#![warn(missing_docs)]` + `-D warnings` 통과, 루트 재수출 완료 |
| 6.4 비용 벡터 4개 통과 | 통과 | `cost_vectors_from_section_6_4` (`0.0000735`, `0.0007935`, `0.075`, `None`, 오차 `< 1e-12`) |
| testkit 각 가짜 구현 단위 테스트 | 미검증 (단계 1b 예정) | 단계 1b에서 구현 및 검증 |

## 4. 계약에서 벗어난 점, 임시 우회

계획서 6.1~6.5의 기존 이름과 의미는 변경하지 않음. 추가·구체화한 항목:
1. **`Clock` trait 및 `SystemClock` 추가** (`rtt_core::clock`, 루트 재수출): `fn now(&self) -> Timestamp`. W0.md 단계 1b, W1 T1.5, W4 A4.5의 시계 주입을 지원하기 위해 `rtt-core`에 추가.
2. **`Config` 타입 구체화** (`rtt_core::config`, 루트 재수출): 6.7의 19개 키를 Rust 필드로 정의(`translate_extra`/`reply_extra`는 `BTreeMap<String, serde_json::Value>`, `prices`는 `PriceTable`). 파일 I/O 및 타입 오류 필드별 복구/`Notice` 발행은 W4(`rtt-store`)가 담당.
3. **`PriceTable::cost_usd` 방어 처리**: `cached_input_tokens > input_tokens`인 비정상 입력에서도 C-RT-3에 따라 패닉하지 않도록 `min` 및 `saturating_sub` 적용.
4. **`[workspace.dependencies]`의 `slint` 설정**: `slint = { version = "1.19.1", default-features = false }`로 지정하여 W3가 GPU 렌더러 없이 software renderer feature를 명시적으로 선택할 수 있게 함.
5. **보조 메서드**: `SentenceId::next`, `Timestamp::{now_utc, from_millis, as_millis, add_ms, saturating_elapsed_ms}`, `PriceTable::{new, with_defaults, from_map, insert, get, prices}`, `StopToken::new`, `CancelToken::new` 추가.

## 5. 열린 질문

- 없음. 지시서에 따라 답을 기다리지 않고 바로 단계 1b(`rtt-testkit` 및 `scripts/`)로 진행함.
