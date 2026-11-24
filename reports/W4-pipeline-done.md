# W4 Report — `pipeline-done` (`rtt-store` + `rtt-pipeline`)

## 1. 완료한 작업 항목 번호와 미완료 항목

- **완료**:
  - `T4.1` (`crates/rtt-store`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`):
    - 설정 로드 (`config.rs`): `config.json` 19개 키(6.7) 필드별 검증·복구, 미존재 시 파일 미생성 및 기본값 반환, 알 수 없는 키 무시, 타입 오류/JSON 손상 시 기본값 폴백 + `Notice` 반환.
    - 기록 저장 (`history.rs`): `history/YYYY-MM-DD.jsonl`(6.6, 로컬 시간 RFC 3339 밀리초 + `"session"` 필드), 추가(`append_history`), 최근 N개 로드(`load_recent_history`, 동일 날짜·세션·id 수정본 제자리 교체, 손상 줄 건너뛰기), 보관 기간 정리(`prune_history`).
    - 비용 저장 (`usage.json`, `usage.rs`): `YYYY-MM-DD -> USD` 소수 6자리 반올림, 임시 파일 작성 후 `rename` 원자적 저장, 기존 날짜 보존, 손상 시 빈 맵 + `Notice`.
    - `crates/rtt-store/README.md`, 임시 폴더 전용 통합 테스트 9건 (`crates/rtt-store/tests/store_tests.rs`).
  - `T4.2` (`crates/rtt-pipeline`, `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`):
    - 단일 통합 입력 enum `PipelineInput`(`Caption`, `Ui`, `TranslateResult`, `ReplyDelta`, `ReplyResult`, `Tick`, `Notice`)을 처리하는 단일 스레드 상태 기계 `PipelineEngine`.
    - 주입 가능한 `Clock` 및 `WorkerSpawner`(`ThreadSpawner`, `InlineSpawner`, `ManualSpawner`), 동기 테스트 드라이버 `PipelineDriver<S>`, `rtt-app` 조립용 공개 API `PipelineDeps` / `spawn_pipeline` / `PipelineHandle` 및 `crates/rtt-pipeline/README.md`.
  - `T4.3` (번역 스케줄러 `P1`~`P11`):
    - `Closed` 직렬 FIFO 큐(`P1`), 최근 완료 닫힌 문장 `context_pairs`개 문맥(`P2`), `Open` 중간 번역 조건·무문맥(`P3`), 동시 1건 제한(`P4`), 지연 도착 구버전 폐기(`P5`), 문장 닫힘 시 중간 번역 취소(`P6`), 닫힌 문장 수정 시 재번역·UI·기록 갱신(`P7`), 실패 500ms 1회 재시도 및 `RateLimited` 최대 10초 백오프(`P8`), 대기 닫힌 문장 >5 중지 / <=3 재개 히스테리시스(`P9`), `max_hourly_usd` 초과 시 중지·`Notice`·5분 후 재판단(`P10`), `MissingKey` 시 LLM 호출 중단 및 자막 기록 유지(`P11`).
  - `T4.4` (답변 흐름 `R1`~`R5`):
    - 생성 중 중복 무시(`R1`), `reply_context_seconds`/`reply_context_lines`(열린 문장 포함) 및 최근 6개 폴백(`R2`), 자막 없을 시 미호출 + `"최근 자막이 없습니다."`(`R3`), `on_delta` 100ms 1회 이하 쓰로틀(`R4`), 전용 답변 스레드(`rtt-reply`) 분리 실행(`R5`).
  - `T4.5` (`CostMeter`): 세션·오늘·최근 5분(30s~300s 클램프) 시간당 환산, 1초마다 `Stats` 전송, 15초마다 `usage.json` 저장, 로컬 자정 롤오버 시 전날 비용 플러시 후 오늘 비용 0 초기화.
  - `T4.6`: 시작 시 보관 기간 정리 후 최근 300개 기록을 `UiUpdate::HistoryLoaded`로 1회 전송.
  - `main`의 `rtt-testkit` 및 `scripts/check.ps1`(`0fff2a8`) 병합 완료(`bc1451e`).
- **미완료**: 없음 (`T4.1`~`T4.6` 및 `A4.1`~`A4.6` 전체 완료). 단, W1의 실제 녹음 기반 `fixtures/captions/`는 아직 `main`에 없으므로 `A4.6`은 `ReplaySource`용 10분 합성 fixture로 측정함(아래 3절 참조).

## 2. `check.ps1` 실행 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w4\target` (WorkBite Task ID 없음, 계획서 12장 D3 적용)
- 실행 명령: `.\scripts\check.ps1` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`)
- 결과: 종료 코드 `0`, 마지막 출력:
  ```text
  test result: ok. 6 passed; 0 failed  (rtt-core)
  test result: ok. 24 passed; 0 failed (rtt-pipeline)
  test result: ok. 9 passed; 0 failed  (rtt-store)
  test result: ok. 10 passed; 0 failed (rtt-testkit)
  ALL CHECKS PASSED
  ```
- C-RT-3 점검: `crates/rtt-store/src/*.rs` 및 `crates/rtt-pipeline/src/*.rs`에서 `.unwrap(`, `.expect(`, `panic!(` 검색 결과 0건.
- 실제 OpenAI API 호출: 0회. `%LOCALAPPDATA%\RTT` 접근: 0회.

## 3. 인수 기준별 통과 여부와 측정값

| 기준 | 상태 | 근거 / 측정값 및 측정 방법 |
|---|---|---|
| `A4.1` | 통과 | `crates/rtt-pipeline/tests/pipeline_tests.rs`에서 `ReplaySource` + `FakeTranslator`로 `p1_`~`p11_` 규칙별 11개 테스트 전부 통과 |
| `A4.2` | 통과 | `a4_2_delayed_and_failing_fake_llm_preserves_sentence_order_in_ui`: `spawn_pipeline` + 지연(30ms/10ms)·일시 오류 재시도·영구 실패 주입 시 최종 UI 항목 순서 `[1, 2, 3, 4]` 및 상태(`Done, Done, Failed, Done`) 일치 |
| `A4.3` | 통과 | `r1_`~`r5_` 6개 테스트 통과 (`r5`는 `Barrier`로 답변 스레드를 블록한 상태에서 별도 스레드 번역 완료 검증) |
| `A4.4` | 통과 | `rtt-store` 3개 + `rtt-pipeline` 1개(`a4_4_*`): 깨진 `config.json`, 깨진 `usage.json`, 쓰기 불가 경로에서도 패닉 없이 `Notice` 발행 후 자막·번역 계속 동작 |
| `A4.5` | 통과 | `a4_5_midnight_rollover_resets_today_cost_and_preserves_previous_day_in_usage_file`: `ManualClock`으로 `2026-11-24T23:59:50+09:00` → `2026-11-25T00:00:05+09:00` 전환 시 오늘 비용 `$0.075 → $0.000 → $0.075`, 세션 비용 `$0.150`, `usage.json`에 `"2026-11-24": 0.075`와 `"2026-11-25": 0.075` 동시 보존 확인 |
| `A4.6` | 통과 (합성 10분 fixture) | `a4_6_ten_minute_fixture_replay_translation_counts` (`ManualClock` + `ReplaySource`, 600,000ms 동안 120문장·총 720 캡션 이벤트, 문장당 5회 open 성장 후 4.8초에 closed): **중간 번역 켬 = 360회**, **중간 번역 끔 = 120회** (단순 이벤트당 호출 720회 대비 50% 감소). W1 실제 `fixtures/captions/` 병합 전이라 합성 10분 스트림으로 측정함 |
| `T4.5`/`T4.6`/`C-RT-2` | 통과 | `t4_5_stats_emitted_every_1s_and_usage_saved_every_15s`, `t4_6_startup_loads_recent_300_history_entries_once`, `c_rt_2_spawn_pipeline_stops_within_500ms_on_stop_token` 통과 |

## 4. 계약에서 벗어난 점, 임시 우회

- `rtt-core` 계약 변경 없음(C-CCR 불필요).
- **`HistoryLoaded` 합성 `SentenceId` (`HISTORY_ID_BASE = 1 << 63`)**: 디스크 `history/YYYY-MM-DD.jsonl`에는 원래 `id`와 `"session"`을 6.6 형식 그대로 저장하되, UI로 `UiUpdate::HistoryLoaded`를 보낼 때는 과거 세션의 `id=1, 2...`가 현재 세션의 실시간 `UiUpdate::EntryUpsert(SentenceId(1))`와 충돌해 과거 줄을 덮어쓰지 않도록 `HISTORY_ID_BASE + idx`를 부여함.
- **`Cargo.lock` 미커밋**: `crates/rtt-store/Cargo.toml`과 `crates/rtt-pipeline/Cargo.toml`은 루트 `[workspace.dependencies]`의 `log`, `serde`, `serde_json`, `thiserror`, `time`만 사용함. C-OWN-2 및 12장 2항에 따라 `Cargo.lock`은 커밋하지 않고 W0 통합 시점에 정리하도록 남김.
- **`A4.6` fixture**: W1의 `fixtures/captions/`가 아직 `main`에 없어 `ReplaySource`용 10분 합성 스트림으로 측정함.

## 5. 열린 질문

- 없음. 다음 지시를 대기합니다.
