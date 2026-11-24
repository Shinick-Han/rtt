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
