# W1 보고서 — 창 맨 끝 문장의 닫힘 정착 지연 (`rtt-captions`)

- 작업자: W1 (`rtt/w1-captions`)
- worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- 기준 커밋: `ce36f7a` (`CONTRACT_VERSION = 1` 유지, `rtt-core` 무변경)
- 작성 일시: 2026-11-25

## 1. 구현 요약

### 1.1 핵심 동작 (`crates/rtt-captions/src/segmenter.rs`, `lib.rs`, `source.rs`)

- **정착 지연 상수 및 테스트 설정**:
  - `pub const CLOSE_SETTLE_MS: u64 = 400;`을 `crates/rtt-captions/src/segmenter.rs`에 정의하고 `lib.rs`에서 재노출했다.
  - `Segmenter::with_close_settle_ms(u64)` / `close_settle_ms()` 및 `LiveCaptionsConfig.close_settle_ms`(기본값 `CLOSE_SETTLE_MS = 400`)를 추가해 테스트에서 지연을 바꿀 수 있게 했다. `rtt_core::Config`에는 항목을 추가하지 않았다.
- **창 맨 끝 문장 정착 규칙 (`PendingClose`, `resolve_trailing_phase`)**:
  - 창 맨 끝 문장(`idx + 1 == incoming.len()`)에 한해 문장 끝 구두점(`. ? !`)이 나타나도 즉시 `Closed`를 내지 않고 `Open` 이벤트(구두점 포함 텍스트)를 100ms 안에 방출하며 `pending_close` 타이머를 시작한다.
  - 글자가 바뀔 때마다 타이머 기준 시각을 갱신하며, 구두점이 지워지고 말이 이어지면 `pending_close`를 해제하고 `Closed` 없이 `Open`을 이어 간다(다시 열림 미발생).
  - 뒤 문장이 시작되면(`try_fast_path` Candidate 1/2 및 `align_with_anchors`의 `idx + 1 < m` 경로) 직전 대기 중이던 문장을 새 `SentenceId` 할당 전에 즉시 `Closed`로 승격한다(S3 유지). 뒤에 문장이 있는 문장은 처음부터 지연 없이 즉시 `Closed`를 낸다.
  - 이미 `Closed`로 승격된 창 맨 끝 문장이 구두점을 유지한 채 수정되는 경우(예: 숫자 표기 치환)는 `Closed` 상태를 유지해 인위적인 `Closed -> Open -> Closed`를 만들지 않는다.
  - `last_raw` 단락 반환 경로(`self.last_raw.as_deref() == Some(raw)`)에서도 `check_pending_close_on_unchanged(at)`을 호출해, 스냅샷이 전혀 변하지 않아도 `400ms` 경과 시 즉시 `Closed`가 방출되도록 보장했다.
- **연결 끊김(`Lost`) 및 정지(`StopToken`) 시 처리**:
  - 닫힘 정착 대기 중인 문장은 아직 `Phase::Open` 상태이므로, 기존 `Open` 문장과 **동일하게** 처리한다.
  - `SourceStatus::Lost` 발생 후 재연결(`reset_for_reconnect` / `seed_baseline`) 또는 `StopToken::stop()` 종료 시 대기 중이던 문장을 강제로 `Closed` 방출하지 않고 `pending_close`를 비워 `Open` 상태로 남긴다. (끊긴 시점의 미확정 발화를 억지로 닫지 않고 S1~S7 불변 조건을 유지.)
- **명세 문서 반영 (`docs/implementation-plan.md`)**:
  - 440행(W1 마침표·재열림 규칙)과 453행(`A1.4` 수용 기준 행) **두 곳만** 수정했다(`git diff --stat docs/implementation-plan.md`: 1 file changed, 2 insertions(+), 2 deletions(-)).

## 2. 실측 스냅샷 재생 검증 (`live-20261125.snapshots.jsonl`)

- 대상: `C:\Users\user\source\evidence\rtt\captures\live-20261125.snapshots.jsonl` (읽기 전용, 저장소 미커밋, 원시 스냅샷 216개, `0~94,550 ms`).
- 방법: 저장소 외부 scratch 바이너리(`--release`, 3회 워밍업 + 10회 반복 폴별 중앙값)로 실제 폴링 주기(50ms 격자 `0..=95,050 ms`, 총 **1,902폴** — 무변화 1,686폴 포함)를 재현해 수정 전(`ce36f7a`, 지연 0ms)과 수정 후(`CLOSE_SETTLE_MS = 400`)를 동일 조건으로 비교했다.

### 2.1 수정 전(`ce36f7a`) vs 수정 후 비교

| 지표 | 수정 전 (`ce36f7a`, 0ms) | 수정 후 (`400ms`) | 판정 / 비고 |
|---|---:|---:|---|
| 총 고유 `SentenceId` 수 | 18 | **18** | 동일 (`id=1..17` Closed, `id=18` 녹화 종료 시점 Open) |
| 닫힌(`Closed`) 이벤트 수 | 87 | **33** | **-62.1%** (불필요한 중간 번역 호출 대폭 절감) |
| 다시 열림(`Closed -> Open`) 횟수 | 41 (원시 42) | **10** | **-75.6%**, 목표(`<= 12`) 충족 |
| 단일 폴 신규 `id` > 3 버스트 | 0 | **0** | PASS |
| 30초 내 중복 재등록 | 0 | **0** | PASS |
| 문장 누락 (실제 발화 기준) | 0 | **0** | PASS (`snap[1..=215]` 전수 대조, S7 기준선 꼬리 제외) |
| 문장 순서 역전 | 0 | **0** | PASS (`id=1..18` 최초 출현 시각 엄격 비감소) |
| 불변 조건 S1~S7 위반 | 0 | **0** | PASS |
| 폴링 처리 시간 — 전체 1,902폴 평균 (`--release`) | 2.54 µs | **2.52 µs** | 퇴보 없음 |
| 폴링 처리 시간 — 전체 1,902폴 p95 (`--release`) | 23.20 µs | **22.80 µs** | 퇴보 없음 |
| 폴링 처리 시간 — 전체 1,902폴 최대 (`--release`) | 71.80 µs | **71.20 µs** | 퇴보 없음 |
| 폴링 처리 시간 — 변화 216폴 평균 / p95 (`--release`) | 22.59 / 34.50 µs | **22.39 / 35.00 µs** | 퇴보 없음 |

> 참고: 수정 전 50ms 격자 재생의 다시 열림이 41회(원시 스냅샷 재생 42회 대비 -1)인 것은 원시 파일에 동일 타임스탬프 구간이 50ms 격자에서 합쳐진 1건 때문이며, 수정 후 남은 다시 열림 **10건**의 정착 닫힘 이후 재열림 간격은 `[150, 150, 250, 250, 300, 600, 650, 850, 850, 900] ms`(`min=150, p50=600, p90=900, max=900`, 원래 550~1,300ms 침묵 후 이어 말한 경우)이다.

### 2.2 닫힘 지연 분포 (끝 구두점 최초 출현 → `Closed` 방출)

| 구분 | 수정 전 (`ce36f7a`) | 수정 후 (`400ms`) | 목표 | 판정 |
|---|---|---|---|---|
| 창 맨 끝 문장 (뒤 문장 없음) | `n=49`, `p50=0ms`, `p95=0ms`, `max=0ms` | **`n=18`, `p50=400ms`, `p95=400ms`, `max=400ms`** | `<= 500ms` | **PASS** (실제 비정렬 50ms 폴링에서도 `400~450ms <= 500ms`) |
| 뒤 문장이 있는 문장 | `n=9`, `p50=0ms`, `p95=0ms`, `max=0ms` | **`n=9`, `p50=0ms`, `p95=0ms`, `max=0ms`** | `<= 100ms` | **PASS** |

## 3. 회귀 테스트 및 fixture 변경 내역

### 3.1 신규 회귀 테스트

- **신규 중립 fixture**: `fixtures/captions/synthetic_05_close_settle.{snapshots,expected}.jsonl` (`crates/rtt-captions/tests/fixtures.rs` 및 `fixtures/captions/README.md` 등록)
  1. 닫힘 지연 중 다시 이어짐 (`t=150` `"First pause."` → 250ms 뒤 `t=400` `"First pause continues smoothly"`, `Closed` 없이 `Open` 유지)
  2. 지연 중 뒤 문장 시작 (`t=500` `"First pause continues smoothly."` → 50ms 뒤 `t=550` 2번 문장 시작 시 `id=1` 즉시 `Closed`)
  3. 스냅샷 변화 없이 400ms 경과 (`t=650` → `t=850` 무변화 → `t=1050` 정확히 400ms 경과 시 `id=2` `Closed`; `t=1200` → `t=1400` → `t=1600` 동일 검증)
  4. 뒤에 문장이 있는 문장은 지연 없음 (`t=1200`에 `"Third immediate. Fourth trailing."` 동시 도착 시 `id=3`은 즉시 `Closed`, 창 맨 끝 `id=4`만 `Open` 대기 후 `t=1600`에 `Closed`)
- **단위·소스 테스트 추가**:
  - `segmenter.rs`: 정착 지연, 무변화 폴 `Closed` 방출, 뒤 문장 시작 시 즉시 닫힘, 400ms 정착 완료 후 S4 재열림(`closed_sentence_reopens_on_continuation_s4`) 검증.
  - `source.rs`: `trailing_sentence_closes_after_settle_on_unchanged_polls` — 실제 `LiveCaptionsSource`의 50ms 폴 루프에서 원시 스냅샷이 전혀 변하지 않아도 ~400~500ms 뒤 `Closed` 이벤트가 방출됨을 검증.

### 3.2 기존 fixture 기대값 변경 줄별 사유

기존 4개 fixture(`synthetic_01`~`04`)는 스냅샷 간격이 50~100ms(`400ms` 미만)이므로 **창 맨 끝 문장의 `Open`/`Closed` 시점만** 새 규칙에 맞게 갱신했다. **모든 문장의 내용(`text`), 순서, `id`는 단 하나도 바뀌지 않았다.**

- **`fixtures/captions/synthetic_01_growth_and_revisions.expected.jsonl`**
  - 7행(`t=250`, `id=1` `"Hello."`): `Closed -> Open` (창 맨 끝 50ms 임시 마침표 대기 → `t=300`에 `"Hello everyone"`으로 이어지며 재열림 억제).
  - 9행(`t=350`, `id=1` `"Hello everyone."`): `Closed -> Open` (창 맨 끝 대기; `t=400`까지 50ms만 경과 후 `t=450~500` 빈 갭).
  - 10행 신규(`t=550`, `id=1` `"Hello everyone."` `Closed`): `t=550`에 뒤 문장 `id=2`가 시작되어 즉시 `Closed` 승격.
  - 11행(`t=550`, `id=2` `"See the cat."`): `Closed -> Open` (창 맨 끝 대기).
  - 12행(`t=600`, `id=2` `"See the hat."`): `Closed -> Open` (50ms 후 창 맨 끝 텍스트 수정, 계속 대기).
  - 13행 신규(`t=650`, `id=2` `"See the hat."` `Closed`): `t=650`에 뒤 문장 `id=3`이 시작되어 즉시 `Closed` 승격.
  - 16행(`t=700`, `id=3` `"Now let us begin."`): `Closed -> Open` (창 맨 끝 대기; 50ms 뒤 `t=750`에 창 전체 교체로 사라짐).
  - 17행(`t=750`, `id=4` `"Short line—Next part."`): `Closed -> Open` (마지막 스냅샷의 창 맨 끝 문장).
- **`fixtures/captions/synthetic_02_abbreviations_and_rolling.expected.jsonl`**
  - 3행(`t=100`, `id=1`): `Closed -> Open` → 4행 신규(`t=150`, `id=1` `Closed`, 50ms 뒤 `id=2` 시작으로 즉시 닫힘).
  - 5행(`t=150`, `id=2`): `Closed -> Open` → 6행 신규(`t=200`, `id=2` `Closed`, 50ms 뒤 `id=3` 시작으로 즉시 닫힘).
  - 7행(`t=200`, `id=3`): `Closed -> Open` → 8행 신규(`t=250`, `id=3` `Closed`, 50ms 뒤 `id=4` 시작으로 즉시 닫힘).
  - 10행(`t=300`, `id=4`): `Closed -> Open` → 11행 신규(`t=350`, `id=4` `Closed`, 50ms 뒤 `id=5` 시작으로 즉시 닫힘).
  - 12행(`t=350`, `id=5` `"Fifth line ends here!"`): `Closed -> Open` (마지막 스냅샷의 창 맨 끝 문장).
- **`fixtures/captions/synthetic_03_long_400chars_and_edge_cases.expected.jsonl`**
  - 4행(`t=100`, `id=2` `"How are you?"`): `Closed -> Open` (`id=1`은 뒤 문장이 있어 즉시 `Closed` 유지) → 5행 신규(`t=200`, `id=2` `Closed`, `id=3` 시작으로 즉시 닫힘).
  - 9행(`t=300`, `id=4` `"...done."`): `Closed -> Open` (창 맨 끝 대기; 100ms 뒤 `t=400`에 창 전체 교체).
  - 11행(`t=400`, `id=6` `"And a second line follows."`): `Closed -> Open` (`id=5`는 즉시 `Closed` 유지, 마지막 스냅샷의 창 맨 끝 문장).
- **`fixtures/captions/synthetic_04_burst_triggers.expected.jsonl`**
  - 19행(`t=300`, `id=15` `"Not not."`): `Closed -> Open` (창 맨 끝 대기; `id=1..14`는 무변경).
  - 20행(`t=400`, `id=15` `"Not even."`): `Closed -> Open` (100ms 뒤 저유사도 꼬리 수정, 계속 대기).
  - 21행 신규(`t=500`, `id=15` `"Not even."` `Closed`): `t=500`에 뒤 문장 `id=16, 17` 도착으로 즉시 `Closed` 승격.
  - 23행(`t=500`, `id=17` `"Those are the."`): `Closed -> Open` (`id=16`은 즉시 `Closed` 유지, `t=600`에 소멸).
  - 24행(`t=700`, `id=18` `"Yeah."`): `Closed -> Open` → 25행 신규(`t=800`, `id=18` `Closed`, `id=19` 시작으로 즉시 닫힘).
  - 26행(`t=800`, `id=19` `"Final note arrived."`): `Closed -> Open` → 27행 신규(`t=900`, `id=19` `Closed`, `id=20` 시작으로 즉시 닫힘).
  - 28행(`t=900`, `id=20` `"Yeah."`): `Closed -> Open` (마지막 스냅샷의 창 맨 끝 문장).

## 4. 품질 검사 (`scripts/check.ps1`) 및 제약 준수

- `.\scripts\check.ps1`: **`ALL CHECKS PASSED`** (종료 코드 `0`, 경고 `0`, 워크스페이스 전체 `126 passed / 0 failed / 3 ignored`).
  - `rtt-captions`: 단위 테스트 `20 passed` + `tests/fixtures.rs` `2 passed` (5개 fixture + 50 trial 무작위 S1~S7 검증) / `1 ignored` + `tests/live_recovery.rs` `1 ignored`.
- 런타임 경로(`crates/rtt-captions/src/*.rs`, `#[cfg(test)]` 제외)에서 `unwrap` / `expect` / `panic!` **0건** 확인.
- 지시에 따라 release `rtt.exe` 빌드는 생략했고(오케스트레이터가 통합 후 빌드), `rtt.exe` / `LiveCaptions.exe` / `%LOCALAPPDATA%\RTT` / `main` / 타 crate / `Cargo.lock`을 건드리지 않았다.

## 5. 못 한 것

- 없음 (지시된 구현, 명세 2곳 갱신, 회귀 fixture 추가·갱신, 실측 스냅샷 전·후 검증, `check.ps1` 통과까지 모두 완료).
