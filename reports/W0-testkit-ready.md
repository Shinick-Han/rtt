# W0 Report — Phase 1b (`testkit-ready`)

## 1. 완료한 작업 항목 번호와 미완료 항목

- **완료**:
  - `T0.3` (`crates/rtt-testkit`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`):
    - `ReplaySource`, `ReplayRecord`, `ReplayMode` (`Immediate` / `Realtime`), `ReplayLoadError`, `parse_jsonl`, `load_jsonl_file`, `format_jsonl`: `{"t_ms": <상대 ms>, "event": <CaptionEvent>}` JSONL 재생 및 `StopToken` 즉시 중단 지원, 선택적 `ManualClock` 동기화(`with_manual_clock`).
    - `FakeTranslator`, `FakeTranslateAction`: 지연 주입, `LlmError` 전 7종 오류 주입, `CancelToken` 취소 반응(5ms 폴링), FIFO 스크립트 액션 및 폴백 동작, 수신 요청 기록(`requests`, `call_count`, `clear_requests`).
    - `FakeReplySuggester`, `FakeReplyAction`: 청크 누적 스트리밍(`on_delta`에 전체 누적 텍스트 전달), 청크별 지연·오류·취소 주입, 수신 요청 기록.
    - `RecordingUiSink`: 스레드 안전한 `UiSink` 구현, 수신 순서대로 `UiUpdate` 기록(`updates`, `entries`, `notices`, `len`, `is_empty`, `clear`).
    - `ManualClock`: `rtt_core::Clock` 구현, clone 간 상태 공유(`set`, `advance`, `advance_ms`, `current`).
    - `crates/rtt-testkit/README.md`: JSONL 형식 명세(W1 기대 출력 공용) 및 각 가짜 구현 사용 예 문서화.
  - `T0.6` (`scripts/`):
    - `scripts/check.ps1`: C-QA 3개 명령(`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`) 순차 실행, 하나라도 실패 시 0이 아닌 종료 코드 반환.
    - `scripts/measure.ps1`: `-TargetPid`(별칭 `-ProcessId`) 또는 `-ProcessName`, `-DurationSeconds`, `-IntervalSeconds`, `-OutCsv`를 받아 `working_set_mb`, `private_bytes_mb`, `cpu_total_s`, `cpu_core_pct`를 CSV로 기록하고 min/avg/max/final 요약을 출력.
- **미완료 (지시 대기)**:
  - M2 통합 (`T0.7`~`T0.10`), M3 전환: 오케스트레이터의 별도 지시 전까지 착수하지 않음.
  - `T0.4`(G-UI, W3), `T0.5`(G-UIA, W1): 계획서 12장에 따라 재배정됨.

## 2. `check.ps1` 실행 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w0\target` (WorkBite Task ID 없음, 계획서 12장 D3 적용).
- `.\scripts\check.ps1` 최종 출력:
  - `cargo fmt --check` 통과
  - `cargo clippy --workspace --all-targets -- -D warnings` 통과 (경고 0)
  - `cargo test --workspace` 통과 (총 16개 테스트: `rtt-core` 6개, `rtt-testkit` 10개, 0 failed)
  - `ALL CHECKS PASSED` (종료 코드 0)

## 3. 인수 기준별 통과 여부와 측정값

| 기준 | 상태 | 근거 / 측정값 |
|---|---|---|
| 빈 저장소에서 `cargo build --workspace`, `cargo test --workspace`, `clippy -D warnings` 통과 | 통과 | `.\scripts\check.ps1` + `cargo build --workspace` 종료 코드 0 |
| 6장의 모든 타입·trait이 `rtt-core`에서 공개되고 문서 주석이 있음 | 통과 | `#![warn(missing_docs)]` + `-D warnings` 통과 |
| 6.4 비용 벡터 4개 통과 | 통과 | `rtt-core::cost::tests::cost_vectors_from_section_6_4` 통과 |
| testkit의 각 가짜 구현에 단위 테스트가 있음 | 통과 | `rtt-testkit` 단위 테스트 10개 통과 (`ManualClock` 1, `ReplaySource`/JSONL 4, `FakeTranslator` 2, `FakeReplySuggester` 1, `RecordingUiSink` 2) |
| `scripts/check.ps1`, `scripts/measure.ps1` 실행 확인 (T0.6) | 통과 | `check.ps1` 통과; `measure.ps1`을 현재 `pwsh` 프로세스에 대해 `-TargetPid` 및 `-ProcessName`으로 1.5초/0.5초 간격 실행하여 CSV 생성 및 요약 출력 확인(임시 CSV는 확인 후 삭제) |

## 4. 계약에서 벗어난 점, 임시 우회

- 단계 1a(`core-ready`)에서 보고한 내용 외 `rtt-core` 계약 변경 없음(`CONTRACT_VERSION = 1` 유지).
- `rtt-testkit`의 `Cargo.toml`에 `serde`, `serde_json`, `thiserror`(모두 루트 `[workspace.dependencies]` 등록 항목) 추가.
- `ReplaySource`는 W0.md 명시 2모드(`Immediate`, `Realtime`) 외에 테스트 편의를 위한 선택적 `with_manual_clock(clock, base_time)` 메서드를 제공함.

## 5. 열린 질문

- 없음. 단계 1a 및 단계 1b 완료 후 다음 지시를 대기함.
