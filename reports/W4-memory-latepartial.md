# W4 Report — `memory-latepartial` (문장 상태 상한 + 닫힘 직전 중간 번역 활용)

- 브랜치: `rtt/w4-pipeline` (기준 병합 `main`: `f89339a`)
- 코드 수정 커밋: `5f216ea` (`w4: bound retained sentence state to 256 and display matching pre-close partial`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w4\target`

## 1. `rtt-pipeline` 자료구조 상한 전수 점검 표

`crates/rtt-pipeline/src/{engine.rs, cost.rs, runtime.rs}`의 모든 컬렉션·큐·버퍼를 전수 점검한 결과:

| 자료구조 | 위치 | 수정 전 상한 | 수정 후 상한 | 근거 / 비고 |
|---|---|---|---|---|
| `PipelineEngine.sentences` (`HashMap<SentenceId, SentenceState>`) | `engine.rs` | **없음 (무한 누적)** | `256.max(reply_context_lines)` + 처리 중 문장 수 | 실측 방송 속도(~680문장/시간, 3분 약 34문장) 기준 256개는 약 22분 분량(`reply_context_seconds=180s`의 7.5배, `reply_context_lines=8`의 32배, S3 최신 2개 수정 범위 충분히 포함). 닫혀 완료/실패되고 대기열·재시도·진행 중 작업에 없는 문장만 앞에서 제거. |
| `PipelineEngine.sentence_order` (`VecDeque<SentenceId>`) | `engine.rs` | **없음 (`Vec`, 무한 누적)** | `sentences`와 동일 (`256.max(reply_context_lines)` + 처리 중) | `Vec` → `VecDeque` 전환으로 정상 경로 O(1) `pop_front` 제거(오래된 항목이 열려/진행 중일 때만 뒤쪽 첫 제거 가능 항목 제거). |
| `PipelineEngine.open_sentences` (`VecDeque<SentenceId>`) | `engine.rs` | (신규) | 현재 `Phase::Open` 문장 수 (S3 기준 통상 0~2개) | `maybe_dispatch_partial`가 열린 문장이 없을 때 O(1) 즉시 반환하고, 있을 때도 전체 256개가 아닌 열린 문장만 역방향 탐색. |
| `PipelineEngine.completed_closed_context` (`Vec<(SentenceId, ContextPair)>`) | `engine.rs` | `(context_pairs + 4).max(8)` | 동일 (기본 8) | 기존부터 `upsert_closed_context`에서 초과분 `drain(0..drop_count)`. |
| `PipelineEngine.closed_queue` (`VecDeque<SentenceId>`) | `engine.rs` | P1 FIFO 대기열 (중복 id 방지) | 동일 | P1("모든 Closed 문장은 순서대로 번역") 보장을 위해 임의 폐기하지 않음; 정상 처리 또는 P8 재시도 실패(`Failed`)/`MissingKey` 시 드레인됨. |
| `PipelineEngine.startup_notices` (`Vec<String>`) | `engine.rs` | 시작 시 1회 | 동일 (0) | `start()`에서 `std::mem::take`로 즉시 비워짐. |
| `CostMeter.recent` (`VecDeque<(Timestamp, f64)>`) | `cost.rs` | 최근 5분 (`300,000ms`) | 동일 | `record_usage`·`hourly_usd`·1초 `snapshot`마다 5분 초과 항목 `pop_front`. |
| `ThreadSpawner.handles` (`Vec<JoinHandle<()>>`) | `runtime.rs` | 고정 3 | 동일 (고정 3) | `rtt-translate-closed`, `rtt-translate-partial`, `rtt-reply` 3개 전용 스레드. |
| `ThreadSpawner` 채널 3개 + `spawn_pipeline` 입력 채널 | `runtime.rs` | 인플라이트 각 1건 / 50ms 루프 소비 | 동일 | P1(닫힘 1), P4(중간 1), R1(답변 1)로 워커 채널은 각 1건 이하; 파이프라인 입력 채널은 단일 스레드 비차단 상태 기계가 <=50ms 주기로 즉시 소비. |
| `ManualSpawner.tasks` (`VecDeque<PendingTask>`) | `runtime.rs` | 테스트 전용 | 동일 | 프로덕션 미사용. |

## 2. 재현(수정 전 실패) 및 인수 테스트 결과

`crates/rtt-pipeline/tests/memory_and_late_partial_tests.rs`를 수정 전 로직(`f89339a` + 읽기 전용 getter)과 수정 후(`5f216ea`)에 각각 실행:

| 테스트 | 수정 전 (`f89339a`) | 수정 후 (`5f216ea`) | 검증 내용 |
|---|---|---|---|
| `mem_1_10000_sentences_bounded_by_cap_plus_active` | **실패**: `sentences len 10000 exceeded cap 256` | **통과** | 10,000문장 재생 중/종료 후 `sentences`·`sentence_order` `<= 256 + 1`, 이미 내보낸 id의 늦은 `TranslateResult`·재유입 `CaptionEvent` 패닉 없음 |
| `mem_1b_active_and_queued_sentences_are_not_evicted_until_finished` | **실패**: 드레인 후 `300 != 256` | **통과** | 대기 중 300개는 내보내지 않고 유지, 완료 후 즉시 256으로 수렴 |
| `mem_2_reply_context_identical_after_10000_sentences` | 통과 | **통과** | 500 / 5,000 / 10,000문장, 열린 문장 포함, +600초 경과 후 최근 6줄 폴백까지 무제한 기준 오라클과 입력 줄 100% 일치 |
| `late_partial_1_arriving_before_closed_updates_ui_keeping_translating_state` | **실패**: `left: None, right: Some("중간 번역 먼저 도착")` | **통과** | 닫힘 직전 동일 원문 중간 번역이 취소되지 않고 닫힌 번역 전 도착 시 UI 반영(`EntryState::Translating` 유지, 기록 미저장) |
| `late_partial_2_arriving_after_closed_is_dropped` | 통과 | **통과** | 닫힌 번역 반영 후 도착한 중간 번역은 폐기; 원문이 더 짧은 옛 중간 번역은 닫힐 때 계속 취소(P6) |
| `late_partial_3_closed_replaces_preclose_partial_and_persists_history_and_context` | **실패**: `left: None, right: Some("중간 번역")` | **통과** | 닫힘 직전 중간 번역 표시 후 닫힌 번역 도착 시 교체(`Done`), 기록·다음 문장 context에는 닫힌 번역만 반영 |

## 3. 합성 95초 close-settle 시나리오 수정 전·후 비교

- 측정 방법: `cargo test -p rtt-pipeline --test memory_and_late_partial_tests bench_95s_close_settle_late_partial_and_p4_blocking -- --nocapture`
- 시나리오: 18문장, 42회 재열림(동일 28 + 성장 14), W1 400ms 닫힘 지연("완성 문장으로 `Open` 중간 번역 요청 후 400ms 뒤 `Closed`"), 이산 사건 시뮬레이터(`ManualClock` + `LatencyEventSpawner`: Partial 지연 800ms, Closed 지연 900ms, 문장 간 간격 150ms).

| 항목 | 수정 전 (중간 번역 켬) | 수정 후 (중간 번역 켬) | 수정 전 (중간 번역 끔) | 수정 후 (중간 번역 끔) |
|---|---:|---:|---:|---:|
| Closed 요청 수 | 32 | **32** (변화 0) | 32 | **32** (변화 0) |
| Partial 요청 수 | 32 | **32** (변화 0) | 0 | **0** |
| 버려진 / 취소된 Partial 수 | **32** (취소 32, Ok 폐기 0) | **0** (취소 0, Ok 폐기 0) | 0 | **0** |
| 화면에 반영된 닫힘 직전 Partial 수 | 0 | **32** | 0 | **0** |
| 닫힘→문장 전체 번역 첫 화면 표시 p50 | 900ms | **400ms** (-500ms, -55.6%) | 900ms | 900ms |
| 닫힘→문장 전체 번역 첫 화면 표시 p95 | 1,450ms | **650ms** (-800ms, -55.2%) | 1,450ms | 1,450ms |
| P4 다음 문장 중간 번역 막힘(문장 간 150ms 간격) | (참고: 9/18문장, p50 250ms, max 250ms)* | **9/18문장, p50 250ms, max 250ms** | 해당 없음 | 해당 없음 |

- \* P4 막힘 해석: 직전 문장이 400ms 닫힘 지연 후 닫혔을 때 800ms 지연 중간 번역을 취소하지 않고 완료까지 유지하면 잔여 시간은 최대 `400ms`임. 다음 문장이 `150ms` 뒤에 바로 시작하는 촘촘한 조건에서 18문장 중 9문장(마지막 이벤트가 성장 재열림/신규 중간 번역이었던 문장 직후)이 정확히 `800 - 400 - 150 = 250ms`(p50 250ms, max 250ms) 대기 후 즉시 중간 번역을 시작함. 문장 간 간격이 400ms 이상이면 막힘은 0ms이며, 닫힘→표시 지연 단축(-500~-800ms) 대비 P4 대기 비용은 최대 250~400ms 이하로 제한적임.

## 4. 품질 검사 (`.\scripts\check.ps1`) 결과

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
- `cargo test --workspace`: 통과 — **138 passed, 0 failed, 3 ignored** (`ALL CHECKS PASSED`)
  - `rtt-app`: 16 passed
  - `rtt-captions`: 22 passed, 2 ignored
  - `rtt-core`: 6 passed
  - `rtt-llm`: 21 passed, 1 ignored
  - `rtt-pipeline`: **36 passed** (`pipeline_tests` 24 + `reopen_tests` 5 + `memory_and_late_partial_tests` 7)
  - `rtt-store`: 9 passed
  - `rtt-testkit`: 10 passed
  - `rtt-ui`: 18 passed
- 런타임 코드(`crates/rtt-pipeline/src/*.rs`, `crates/rtt-store/src/*.rs`) `.unwrap(`, `.expect(`, `panic!(` 검색 결과: **0건**.

## 5. 계획서 반영·계약 이탈·못 한 것·열린 질문

- 계획서 반영: `docs/implementation-plan.md` 7.4절 `P5`, `P6` 두 행만 갱신.
- 계약 이탈: 없음 (`rtt-core` 및 다른 crate 무변경).
- 못 한 것: 없음 (실제 방송 / `rtt.exe` / OpenAI 호출은 지시 금지로 미검증).
- 열린 질문: 없음. 다음 지시를 대기합니다.
