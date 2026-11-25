# W7 Report — M0 (`rtt-core` 3.1, `rtt-session-core` 3.2, 워크스페이스 기계적 보충 3.5)

## 1. 변경 요약

`docs/mic-plan.md` 3.1, 3.2, 3.5를 계약 이름·시그니처 변경 없이 구현하고, 기존 동작 변경 없이 워크스페이스 전체가 `scripts/check.ps1`을 통과하도록 기계적으로 보충함.

- **`crates/rtt-core` (3.1)**:
  - `CONTRACT_VERSION = 2`
  - `Speaker { Them, Me, Unknown }` (`#[serde(rename_all = "kebab-case")]`, 루트 재수출)
  - `LogEntry.speaker: Option<Speaker>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`, `None`이면 직렬화 바이트 동일)
- **`crates/rtt-session-core` (3.2)**:
  - `SESSION_CONTRACT_VERSION = 2`, `pub use rtt_core::Speaker;`
  - 신규 타입·trait: `MicMode` (`Default = Off`, `records`, `captions`, `next`, `as_str`, `parse`), `SpeakerParams` (`#[serde(default)]`, 3.2 기본값), `Activity`, `ActivityMeter: Send + Sync`, `TrackSpec`, `MicCaptionsState` (`Default = Off`), `MicCaptionsSwitch` (잠금 오염에도 패닉 금지, `AtomicBool` + `Mutex<MicCaptionsState>`).
  - 기존 trait·타입 확장: `Player::load_tracks`, `EngineGate::{set_mic_captions, mic_captions, mic_captions_state}`, `TranscriptLine.speaker` (`skip_serializing_if = "Option::is_none"`), `RecordingStatus::Active.mic_level`, `SessionCommand::{SetMic, CycleMic}`, `SessionUpdate::Mic { mode, captions }`.
- **워크스페이스 기계적 보충 (3.5)**:
  - 새 필드(`speaker: None`, `mic_level: None`) 보충: `rtt-store`, `rtt-testkit`, `rtt-uicommon`, `rtt-pipeline`, `rtt-runtime`, `rtt-session`, `rtt-tui`, `rtt-ui`.
  - 임시 구현: `RodioPlayer::load_tracks` / `FakePlayer::load_tracks` (1트랙이면 `load`, 2개 이상이면 `Unsupported`), `SharedEngineGate` / `FakeEngineGate`의 `mic_captions` 요청 저장 및 `Pending`/`Off` 반환.
  - `match` 보충: `SessionController::handle` / `FakeSessionBackend::handle`의 `SetMic`/`CycleMic` 빈 Vec, `TuiState::apply_session_update`의 `SessionUpdate::Mic` 무시.

## 2. 규칙 / 계약 항목 ↔ 테스트 표

| 항목 | 테스트 이름 | 결과 |
|---|---|---|
| 3.1 `CONTRACT_VERSION == 2`, `Speaker` kebab-case, `LogEntry.speaker` None 생략·Some 왕복 | `rtt_core::tests::contract_version_is_two_and_speaker_roundtrips` | 통과 |
| 3.2 `MicMode` 순환·`parse`/`as_str`·`records`/`captions` 표 및 kebab-case 왕복 | `rtt_session_core::tests::mic_mode_cycle_parse_as_str_and_capability_table` | 통과 |
| 3.2 `Speaker`·`TranscriptLine.speaker` None 생략·Some 왕복 | `rtt_session_core::tests::speaker_and_transcript_line_serialization` | 통과 |
| 3.2 `SpeakerParams` 기본값 및 빠진 키 JSON 역직렬화 | `rtt_session_core::tests::speaker_params_defaults_and_partial_deserialization` | 통과 |
| 3.2 `MicCaptionsSwitch` 왕복 및 다중 스레드 동시 읽기/쓰기 | `rtt_session_core::tests::mic_captions_switch_roundtrip_and_multithreaded_access` | 통과 |
| 3.2 `SESSION_CONTRACT_VERSION == 2` 및 기본값 | `rtt_session_core::tests::defaults_match_contract` | 통과 |
| 3.2 `Arc<dyn ActivityMeter>` 등 trait object-safety | `rtt_session_core::tests::traits_are_object_safe` | 통과 |

## 3. `scripts/check.ps1` 실행 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w7\target`
- 명령: `.\scripts\check.ps1` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`)
- 결과: **ALL CHECKS PASSED** (종료 코드 0, 경고 0, 창 버전 `rtt-ui`/`rtt-app` 포함 전 crate 통과).
  - `rtt-core`: 7/7 통과, `rtt-session-core`: 11/11 통과, `rtt-session`: 46/46 통과.
  - 비-테스트 코드 `unwrap`/`expect`/`panic!`/`unsafe`: **0건**.
- 실제 OpenAI 호출·마이크·스피커·LiveCaptions 접촉: 0회.

## 4. 추가한 의존성과 근거

- 신규 외부 의존성: **없음**.

## 5. 미검증 항목 / 다음 단계

- 미검증 항목: 없음 (M0 계약 범위 전체 검증 완료).
- 다음 단계: 지시서대로 대기하지 않고 바로 M2(`crates/rtt-session`, 4.3 MS-1~MS-14 및 3.3 파일 형식) 구현으로 진행함.
