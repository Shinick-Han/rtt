# W1 보고서 — 실제 방송 문장 묶음 재등록 버그 수정 (`rtt-captions`)

- 작업자: W1 (`rtt/w1-captions`)
- worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- 기준 병합 커밋: `main` (`4b5a0d9`, `CONTRACT_VERSION = 1` 유지)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`
- 작성 일시: 2026-11-25

## 1. 원인 분석

기존 `Segmenter::align_chunks`(`crates/rtt-captions/src/segmenter.rs`)가 `history[start_h..]`와 `incoming[0..]`의 모든 원소가 단 하나의 삽입·삭제·치환도 없이 연속 일치(`matched_all == true`)할 때만 정렬을 인정했기 때문에, Windows Live Captions가 최대 ~29문장을 유지하는 롤링 버퍼에서 다음 3가지 변화 중 하나라도 발생하면 `align_chunks`가 `None`(`overlap = 0`)으로 추락해 창에 보이는 12~29문장 전체에 새 `SentenceId`를 일괄 부여했다.

1. **꼬리 병합 + 후행 `Open` 문장** (`history/2026-11-25.jsonl` 버스트 #1, #3, #5, #14, #16): 예) `01:10:01`에 닫힌 두 문장(`id=15`, `id=17`)이 `01:10:04.646`에 한 문장으로 병합되며 뒤에 `Open` 문장(`id=18`)이 붙어 있을 때, `incoming[12]`가 `history[12]`와 어긋나 `matched_all = false` → 12문장(`id=19..30`, 11/12 중복) 일괄 재등록. `01:14:54.596`에서도 두 문장(`id=307`, `id=308`) 병합 직후 24문장(`id=310..333`, 23/24 중복) 일괄 재등록.
2. **꼬리 저유사도 수정(`sim <= 0.6`) 또는 꼬리 소멸** (버스트 #2, #4, #8~#12, #17, #18): 예) `01:13:02.746`에 마지막 짧은 문장이 `sim = 0.571 <= 0.6` 수준으로 수정되자 17문장(`id=179..195`, 16/17 중복) 일괄 재등록. `01:15:57.696`에 끝의 짧은 추측 문장 2개가 사라지자 28문장(`id=405..432`, 28/28 중복) 일괄 재등록.
3. **창 상단 문장 중간 잘림 또는 중간(frozen) 문장 분할** (버스트 #6, #7, #13, #15): 예) `01:14:16.046`에 스크롤로 맨 앞 문장이 잘려 `"It's."` 조각이 `incoming[0..2]`에 남고 나머지 18문장이 기존과 같았는데도 `incoming[0]`부터 맞추지 못해 20문장(`id=280..299`) 일괄 재등록. `01:11:43`(#6)·`01:15:47`(#15)에는 이미 지나간 중간 문장이 2개로 분할되며 각각 17문장·26문장 일괄 재등록.

### 부차 관찰 판단 (동일 `id` 반복 저장: `history/2026-11-25.jsonl` 499행 중 28개 id에서 추가 저장 54건, 마침표 없는 행 43건)

- **원인**: Windows Live Captions는 화자가 100~500ms만 숨을 고르거나 멈춰도 문장 끝에 임시 마침표(`.`)를 붙였다가 말이 이어지면 마침표를 지우고 이어 붙인다(예: `id=304`가 4초 사이 4회 저장 후 두 문장으로 분할). 현재 `Segmenter`는 마침표가 나타난 첫 50ms 폴에서 즉시 `Phase::Closed`를 방출하므로 `rtt-pipeline`이 즉시 `Closed` 번역과 `history` 저장을 수행하고, 번역 응답이 돌아오는 사이 문장이 다시 `Open`으로 되돌아간 경우 `rtt-pipeline`이 `latest_text`(마침표 없음)를 기록한다.
- **판단**: 계약 불변 조건 S4(`Closed -> Open -> Closed`)상 허용된 동작이며 `synthetic_01` 및 인수 기준 A1.4(스냅샷 변화→이벤트 100ms 이하)와 맞물려 있으므로, 이번 수정에서는 `Closed` 방출 지연(디바운스)을 임의로 넣지 않았다. 다만 실사용 비용·기록 잡음을 더 줄이려면 향후 계약/설계 결정으로 **창의 맨 끝 문장(후행 문장 없음)에 한해 300~500ms 닫힘 정착 지연**을 두거나 `rtt-pipeline`이 번역 요청 시점의 텍스트를 저장하도록 개선할 것을 권장한다.

## 2. 수정 내용

- **`crates/rtt-captions/src/segmenter.rs`**:
  - `last_raw` 단락 반환 추가(동일 스냅샷 폴에서 정규식·정렬 생략).
  - `MAX_TRACKED_HISTORY` 64 → 128 확장, 슬롯별 정규화 키(`norm_key`: 소문자 영숫자) 캐싱.
  - O(M) 정확 연속 Fast Path(`try_fast_path`) 추가(정상 성장·단일 추가 틱에서 DP/Levenshtein 0회).
  - 3단계 지역 단조 앵커 정렬(`align_with_anchors`) 도입:
    - 창 상단 잘림 조각(`incoming[0..first_anchor_inc]`)은 0페널티로 무시(재등록 방지).
    - 중간(frozen) 문장 분할·병합은 최대 4슬롯 내부 갭(페널티 `-75`, 연속 보너스 `+5`, 길이 가중 점수 55~100으로 짧은 `"Yeah."` 오결합 방지)으로 연결하고, 분할된 내부 조각은 비방출 미러 슬롯(`id: None`)으로 흡수해 다음 폴부터 0갭 자가 치유.
    - 꼬리 병합·저유사도 치환(`"Not not." -> "Not even."`)·꼬리 소멸을 S3(`id >= max_emitted_id - 1`) 범위 안에서 제자리 갱신·정리.
    - Pass 1(정확/정규화키/접두사)로 지배 대각선을 찾은 뒤 이미 매칭된 행·열을 제외하고 미매칭 셀에만 Levenshtein 호출(최대 처리 시간 대폭 단축).
  - `strip_baseline`도 상단 잘림 조각(최대 2개)을 건너뛰도록 보강하고 중간 기준선 비교에서 불필요한 Levenshtein 제거.
- **`crates/rtt-captions/examples/rtt-capture.rs`**:
  - 기존 실행 중인 창에만 순수 읽기 전용으로 붙는 `--attach-only` 옵션과 매 레코드 `flush()` 추가(창 실행·이동·숨김·종료 경로 완전 차단).
- **회귀 테스트 및 중립 fixture**:
  - `fixtures/captions/synthetic_04_burst_triggers.{snapshots,expected}.jsonl`: 실제 버스트 3유형(꼬리 병합+Open, 저유사도 꼬리 수정 `"Not not." -> "Not even."`, 꼬리 2문장 소멸, 상단 잘림 `"It's."`, 중간 분할, 실제 반복 `"Yeah."`)을 중립 문장으로 보존.
  - 수정 전 코드에서 `synthetic_04_burst_triggers` 실패 실제 확인(기대 20 id / 0 버스트 vs 수정 전 76 id / 4 버스트 / 30초 중복 50건).
  - `crates/rtt-captions/tests/fixtures.rs`에 `synthetic_04_burst_triggers` 검증 및 release 전·후 비교용 `#[ignore]` `bench_poll_metrics` 추가.

## 3. 수정 전·후 비교 및 폴링 처리 시간

> 실제 원시 스냅샷 캡처: **미실행** (아래 6절 참조). 아래 표는 실제 버스트 형태를 보존한 중립 회귀 fixture(`synthetic_04_burst_triggers`)와 25문장 롤링 창 2,000폴(100초 분량, 병합·분할·상단 잘림 주기 주입, `--release` 빌드)에서 수정 전·후 동일 조건으로 측정한 결과이다.

| 지표 | `synthetic_04` 수정 전 | `synthetic_04` 수정 후 | `BENCH_2000` 수정 전 | `BENCH_2000` 수정 후 |
|---|---:|---:|---:|---:|
| 총 고유 `SentenceId` | 76 | **20** | 497 | **90** |
| 총 닫힌 이벤트 수 | 75 | **21** | 491 | **90** |
| 단일 폴 신규 ID > 3 버스트 | 4 | **0** | 17 | **0** |
| 30초 내 닫힌 문장 중복 재등록 | 50 | **0** | 353 | **0** |
| 다시 열림(`Closed -> Open`) | 0 | **0** | 10 | **1** |
| 폴링 처리 시간 평균 (`--release`) | — | — | 458.32 µs | **5.92 µs** (77배 단축) |
| 폴링 처리 시간 p95 (`--release`) | — | — | 1,087.20 µs | **23.00 µs** (47배 단축) |
| 폴링 처리 시간 최대 (`--release`) | — | — | 1,786.70 µs | **54.20 µs** (33배 단축) |

## 4. 품질 검사 (`scripts/check.ps1`) 및 런타임 안전성

- `.\scripts\check.ps1` 실행 결과: **`ALL CHECKS PASSED`** (종료 코드 `0`, 경고 `0`, 워크스페이스 전체 `123 passed / 0 failed / 3 ignored`).
  - `rtt-captions`: 단위 테스트 17 passed + `tests/fixtures.rs` 2 passed(기존 fixture 3세트 + `synthetic_04_burst_triggers` + 50 trial 무작위 S1~S7 검증, 0.87s) / 1 ignored(`bench_poll_metrics`) + `tests/live_recovery.rs` 1 ignored.
- 런타임 경로(`crates/rtt-captions/src/`)에 `unwrap` / `expect` / `panic!` 없음 확인, `rtt-core` 계약 및 타 crate 무변경.

## 5. Release 빌드 산출물

- 경로: `C:\Users\user\source\RTT\.worktrees\w1\target\release\rtt.exe`
- 크기: `16,111,616` bytes
- SHA-256: `BDFB5844907AB3517EF16ED16FB1EF247179997D772650443347943674BE19EE`
- 설치 폴더(`C:\Users\user\Tools\rtt\rtt.exe`) 미변경, 실행 중인 `rtt.exe` / `LiveCaptions.exe` 미조작.

## 6. 못 한 것 (미실행 항목)

- **실제 실행 중인 `LiveCaptions.exe` 원시 스냅샷 캡처 (`rtt-capture --attach-only`)**: **미실행**.
  - `Get-Process LiveCaptions`상 PID `39600`(`rtt` PID `112292`)이 Session 1에서 실행 중임을 확인했으나, 본 작업자 셸이 격리된 Win32 데스크톱(`exebox-UTBFXNONH6ADVJKJPL426ETUO4`, `EnumWindows` 0개)에서 동작하여 사용자의 `Default` 데스크톱에 있는 `LiveCaptionsDesktopWindow`에 `FindWindowW`/UIA로 접근할 수 없었다.
  - 샌드박스 경계 우회 금지 및 지시서 2번 규칙에 따라 `LiveCaptions.exe`를 새로 띄우거나 데스크톱을 우회하지 않고, `%LOCALAPPDATA%\RTT\history\2026-11-25.jsonl`(읽기 전용, 499행, 버스트 18건)과 코드 분석으로 원인을 특정해 수정·검증했다.
  - 사용자 `Default` 데스크톱에서 `rtt-capture --attach-only --duration-secs 300 --out C:\Users\user\source\evidence\rtt\captures\live.snapshots.jsonl`로 실측 캡처를 확보할 경우, 본 수정안의 실측 스냅샷 재생 검증을 추가로 수행할 수 있다.

## 7. 실측 재생 (`live-20261125.snapshots.jsonl`)

오케스트레이터가 `rtt-capture --attach-only`로 직접 기록한 실제 방송 원시 스냅샷(`C:\Users\user\source\evidence\rtt\captures\live-20261125.snapshots.jsonl`, 스냅샷 216개, `0~94,550 ms`, 글자 길이 `1,641~2,307`, 직전 대비 >20자 감소 스냅샷 8개)을 수정 전(`4b5a0d9`, `git show`로 별도 scratch crate에 추출)과 수정 후(`99d4ebd`) `Segmenter`에 동일 조건(`--release`, 3회 워밍업 + 10회 반복 측정)으로 재생해 비교했다.

### 7.1 수정 전(`4b5a0d9`) vs 수정 후(`99d4ebd`) 실측 지표

| 지표 | 수정 전 (`4b5a0d9`) | 수정 후 (`99d4ebd`) | 비고 |
|---|---:|---:|---|
| 총 고유 `SentenceId` 수 | 121 | **18** | `id=1..17` Closed, `id=18` Open(녹화 종료 시점) |
| 닫힌 이벤트 수 | 179 | **87** | |
| 한 폴링에 새 `id` 3개 초과 횟수 | 9회 (7~15문장/회) | **0회** | 인수 기준(0건) 충족 |
| 30초 안 중복 재등록 수 (전체) | 92건 | **0건** | 인수 기준(0건) 충족 |
| 30초 안 중복 재등록 수 (짧은 반복 제외) | 66건 | **0건** | 인수 기준(0건) 충족 |
| 다시 열림 (`Closed -> Open`) 횟수 | 41회 | **42회** | |
| 폴링 처리 시간 평균 (10회 스냅샷별 중앙값) | 61.91 µs | **36.10 µs** | -41.7% |
| 폴링 처리 시간 p95 (10회 스냅샷별 중앙값) | 113.70 µs | **58.60 µs** | -48.5% |
| 폴링 처리 시간 최대 (10회 스냅샷별 중앙값) | 132.40 µs | **133.20 µs** | 0.13 ms (2,160샘플 원시 max는 OS 선점 포함 전 6,641.7 µs / 후 6,958.7 µs) |
| 불변 조건 S1~S7 위반 | 0건 | **0건** | |

- **수정 전 9건의 실제 버스트 원인 확인**:
  - `snap[70]`(`"For five total."` → `"For 5 total."`, 7개 신규 id), `snap[87]`(`"...five hundred dollar... six point two..."` → `"...$500... 6.2..."`, 8개 신규 id): 숫자 정규화로 인한 저유사도(`sim <= 0.6`) 꼬리 치환.
  - `snap[108]`(11개), `snap[143]`(12개), `snap[152]`(13개), `snap[155]`(13개), `snap[158]`(14개), `snap[166]`(14개), `snap[175]`(15개): 이미 지나간 문장 경계에서 Live Captions가 `,` ↔ `.`를 번갈아 토글(`"...finish the task. Has"` ↔ `", has"`, `"...context windows. So"` ↔ `", so"`).
  - 수정 후(`99d4ebd`)에서는 위 9건과 8개의 길이 감소 스크롤(`snap[16, 21, 68, 71, 87, 88, 176(-316자), 194(-254자)]`) 모두 버스트 0건·중복 0건으로 처리되어 **코드를 추가로 수정하지 않았다** (코드 커밋 `99d4ebd` 및 release `rtt.exe` SHA-256 `BDFB5844907AB3517EF16ED16FB1EF247179997D772650443347943674BE19EE` 그대로 유지).

### 7.2 문장 누락 및 순서 역전 점검

- **확인 방법**: `snap[0]`의 S7 시작 기준선(24개 문장)을 제외한 `snap[1..=215]`의 모든 고유 `Closed` 문장 키(87개)가 수정 후 최종 방출 문장(`id=1..18`)에 정확 일치 또는 부분 문자열(수정/병합 반영)로 포함되는지 전수 대조하고, 각 `id`의 최초 출현 스냅샷 인덱스가 단조 비감소하는지 검증했다.
- **결과**:
  - **문장 누락: 0건**. 최종 방출 집합에 직접 일치하지 않은 키 10개는 전부 (1) `snap[0]` 끝에서 이미 열려 있던 S7 시작 기준선 문장의 연장·마감 4건(S7 규칙상 정상 억제), (2) 숫자 단어 표기(`"one"`, `"five"`, `"five hundred dollar"`, `"six point two"`)가 `"123"`, `"5"`, `"$500"`, `"6.2"`로 제자리 갱신(`id=6, 7, 8`)되기 전의 중간 상태 6건이었다.
  - **순서 역전: 0건** (`id=1..18` 최초 출현 스냅샷이 `13`부터 `201`까지 엄격 비감소).

### 7.3 다시 열림(`Closed -> Open`) 간격 분석 및 닫힘 지연 제안

- 수정 후 실측 기록(94.55초)에서 총 **42회**의 다시 열림이 발생했으며, `Closed` 시각부터 직후 `Open` 시각까지의 간격 분포는 다음과 같다:
  - `min = 50 ms`, `p50 = 300 ms`, `p90 = 1,000 ms`, `max = 1,300 ms`
  - 누적 비율: `<= 300 ms` **28/42 (66.7%)**, `<= 350 ms` 30/42 (71.4%), `<= 400 ms` **32/42 (76.2%)**, `<= 500 ms` 32/42 (76.2%), `<= 700 ms` **37/42 (88.1%)**, `<= 1,000 ms` 38/42 (90.5%), `<= 1,300 ms` 42/42 (100.0%).
- **제안 (이번에는 미구현)**:
  - `400 ms`에서 뚜렷한 무릎(knee)이 나타난다(`400~500 ms` 구간 추가 이득 0건, `<= 400 ms`만으로 76.2% 제거).
  - 추후 닫힘 지연을 도입한다면 **창의 맨 끝 문장(후행 문장 없음)에 한해** `Open`은 즉시 방출하되 `Closed` 승격만 **400 ms** 지연(후행 문장이 생기면 즉시 닫음)하는 것이 반응성·비용 균형상 가장 적절하며, 비용 절감을 더 중시하면 **700 ms**(88.1% 제거)가 대안이다(도입 시 A1.4 `<= 100 ms` 기준과의 관계 정리 필요).

