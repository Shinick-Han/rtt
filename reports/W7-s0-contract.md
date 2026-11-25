# W7 Report — S0 (`rtt-session-core`)

## 1. 변경 요약

- `crates/rtt-session-core` 신규 계약 crate 생성 (`#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`, 비-테스트 코드 `unwrap`/`expect`/`panic!`/`unsafe` 0건).
- `docs/session-plan.md` 3장의 계약 타입·상수·trait을 시그니처·이름·변형 변경 없이 그대로 구현:
  - 상수: `SESSION_CONTRACT_VERSION = 1`
  - 모드: `WorkMode` (`Default = Translate`, `captions`, `translation`, `next`, `as_str`, `parse`, `#[serde(rename_all = "kebab-case")]`)
  - 오디오 공통: `AudioPos`, `CaptureSource` (`Default = SystemOutput`, `kebab-case`), `AudioCodec` (`Default = Flac`, `lowercase`), `RecorderConfig`, `PartInfo`, `MediaInfo`, `Level` (`Default = 0.0`), `AudioErrorKind`, `AudioError` (`Display + std::error::Error`)
  - trait: `Recorder: Send`, `Player: Send`, `EngineGate: Send + Sync`, `SessionBackend`
  - 세션: `SessionId` (`#[serde(transparent)]`), `PartOrigin` (`#[serde(tag = "kind", rename_all = "kebab-case")]`), `SessionSummary`, `TranscriptLine`, `SessionCommand`, `RecordingStatus`, `PlayerStatus`, `SessionUpdate`
- 루트 `Cargo.toml`의 `[workspace.dependencies]`에 `rtt-session-core = { path = "crates/rtt-session-core" }` 추가 및 `Cargo.lock` 갱신.

## 2. 규칙 ↔ 테스트 표

| 규칙 / 계약 항목 | 테스트 이름 (`crates/rtt-session-core/src/lib.rs`) | 결과 |
|---|---|---|
| 3장 `WorkMode::next` 순환 및 `Default` | `tests::work_mode_next_cycle` | 통과 |
| 3장 `WorkMode::parse` / `as_str` 왕복 | `tests::work_mode_parse_and_as_str_roundtrip` | 통과 |
| 3장 `WorkMode::captions` / `translation` 표 | `tests::work_mode_captions_and_translation_table` | 통과 |
| 3장 `serde` kebab-case, `AudioCodec` lowercase, `PartOrigin` tag 왕복 | `tests::serde_kebab_case_and_part_origin_tag_roundtrip` | 통과 |
| 3장 `AudioError` `Display` + `std::error::Error` | `tests::audio_error_display_and_error_trait` | 통과 |
| 3장 상수 및 `Default` 값 (`SESSION_CONTRACT_VERSION`, `Level` 등) | `tests::defaults_match_contract` | 통과 |
| 3장 trait object-safety (`Box<dyn Recorder>`, `Box<dyn Player>`, `Arc<dyn EngineGate>`, `&mut dyn SessionBackend`) | `tests::traits_are_object_safe` | 통과 |

## 3. `scripts/check.ps1` 실행 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w7\target`
- 명령: `.\scripts\check.ps1` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`)
- 결과: **ALL CHECKS PASSED** (종료 코드 0, 경고 0, `rtt-session-core` 단위 테스트 7/7 통과 및 워크스페이스 전체 테스트 통과).
- 실제 OpenAI 호출: 0회. 실행 중인 `rtt.exe`, `rtt-tui.exe`, `LiveCaptions.exe` 미접촉.

## 4. 추가한 의존성과 근거

- 신규 외부 의존성: **없음**.
- 기존 워크스페이스 의존성만 재사용:
  - `rtt-core` (workspace path)
  - `serde` (workspace, `1`, `derive`, MIT OR Apache-2.0)
  - `serde_json` (`dev-dependencies`, workspace, `1`, MIT OR Apache-2.0)

## 5. 미검증 항목 / 열린 질문

- 미검증 항목: 없음 (S0 계약 범위 전체 검증 완료).
- 열린 질문: 없음. 지시서에 따라 대기하지 않고 바로 S1(`crates/rtt-session`) 구현으로 진행함.
