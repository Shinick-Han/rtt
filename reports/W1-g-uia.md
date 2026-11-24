# W1 단계 1 보고서 — 게이트 G-UIA

- 작업자: W1 (`rtt/w1-captions`)
- worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\probes\g-uia\target` (WorkBite Task ID 미지정, 계획서 12장 D3 / COMMON.md 규칙에 따라 worktree 기본 `target/` 사용)
- 측정 일시: 2026-11-24

## 1. 완료한 작업 항목 번호와 미완료 항목

- **완료**: T0.5 (게이트 G-UIA, 계획서 12장에 따라 W1 재배정)
  - `probes/g-uia/` 독립 crate 작성(자체 빈 `[workspace]`, 의존성 `windows = 0.62.2` + 표준 라이브러리)
  - `LiveCaptionsDesktopWindow` 탐색 및 미실행 시 `LiveCaptions.exe` 실행·최대 15초 대기·종료 시 직접 띄운 인스턴스만 정리
  - UI Automation `CaptionsTextBlock` 요소 캐시 및 오류 시 재획득, 50ms 주기 5분(300초) 측정
  - 자막 텍스트 원문 미출력·미저장(길이 및 분류 종류만 기록)
  - 2단계 설계 근거 4개 항목 확인 및 조사 완료
- **미완료**: 없음 (단계 2 `rtt-captions` T1.1~T1.8은 오케스트레이터의 `core-ready` 지시 대기)

## 2. `check.ps1` 실행 결과

`scripts\check.ps1`이 아직 `main`에 없으므로 `probes/g-uia`에서 C-QA 세 명령을 직접 실행함:

```text
cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.07s
    Finished `test` profile [unoptimized + debuginfo] target(s) in 0.07s
     Running unittests src\main.rs (target\debug\deps\g_uia-ea332300b8d7dbda.exe)

running 7 tests
test metrics::tests::cpu_times_delta_and_ms_conversion ... ok
test metrics::tests::current_process_metrics_are_readable ... ok
test stats::tests::cpu_percent_and_gate_evaluation ... ok
test tests::parse_args_defaults_and_overrides ... ok
test stats::tests::read_stats_tracks_counts_changes_and_percentiles ... ok
test stats::tests::classify_name_distinguishes_empty_guidance_and_text ... ok
test tests::parse_args_rejects_zero_interval_and_unknown_flag ... ok

test result: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```

종료 코드: `0` (경고 없음, 단위 테스트 7/7 통과, 네트워크·라이브 캡션·UI 없이 실행됨).

## 3. 인수 기준별 통과 여부와 측정값

### 3.1 게이트 G-UIA 판정: **PASS**

- **측정 방법**: release 빌드(`probes\g-uia\target\release\g-uia.exe --duration-secs 300 --interval-ms 50`). 실행 전후 `Get-Process -Name LiveCaptions`로 기존 프로세스 없음 및 종료 후 잔여 프로세스 없음을 확인. CPU 시간은 `GetProcessTimes`(kernel + user, 100ns 단위)로 5분 polling 구간 전후 차이와 프로세스 전체 누적치를 각각 계산(`CPU 시간 ÷ 경과 시간 × 100`, 코어 1개 기준). Working set은 `GetProcessMemoryInfo`로 측정.

| 항목 | 기준 | 측정값 | 판정 |
|---|---|---|---|
| 읽기 성공 | 읽기 성공 | 시도 6,000 / 성공 6,000 (100%) / 실패 0 / 재획득 0 | **PASS** |
| CPU 점유율 (polling 5분 구간) | 코어 1개의 2.0% 이하 | **0.0052%** (`15.625 ms` / `300,000.12 ms`; kernel `0.000 ms`, user `15.625 ms`) | **PASS** |
| CPU 점유율 (초기화 포함 전체 프로세스) | 참고치 | **0.0410%** (`125.000 ms` / `304,796.29 ms`) | **PASS** |
| 읽기 1회 소요 시간 | 참고치 | 평균 **0.328 ms**, p50 0.304 ms, **p95 0.447 ms**, p99 0.615 ms, **최대 3.936 ms** | 양호 |
| 텍스트 변화 감지 | 참고치 | 459회 변화 (길이 최소 33B ~ 최대 1,131B, 종료 시 485B) | 정상 갱신 확인 |
| 메모리 (probe 프로세스) | 참고치 | Working Set 시작 14.66 MB → 종료 14.84 MB (최대 14.84 MB, +0.18 MB), Private Bytes 2.52 MB | 누수 없음 |

### 3.2 2단계 설계 근거 4개 항목

1. **최소화 상태 vs 일반 상태 읽기 가능 여부**
   - 일반 창: `10/10` 성공, 평균 `0.287 ms`.
   - 최소화 상태(`ShowWindow(SW_MINIMIZE)`, `IsIconic == true`, UIA `IsOffscreen == true`): 직후 점검 `10/10` 성공(평균 `0.310 ms`), 이어진 5분 본 측정(`poll_window_kept_minimized = true`)에서도 `6,000/6,000` 성공, 실패 0, 재획득 0, 실시간 텍스트 변화 459회 정상 수신.
   - 복원 상태(`ShowWindow(SW_RESTORE)`): `5/5` 성공.
   - **결론**: `hide_live_captions = true`로 최소화한 상태에서도 UIA `CurrentName()` 읽기와 실시간 갱신이 정상 동작하며 캐시된 `IUIAutomationElement`가 유지됨.

2. **창 찾기부터 첫 읽기까지 걸린 시간**
   - 1회차(콜드 실행, 3초 스모크): `LiveCaptionsDesktopWindow` 탐색 `115.02 ms` → `CaptionsTextBlock` 탐색 `5,609.69 ms` → 첫 `CurrentName()` 읽기 `5,610.09 ms` (창 발견 후 첫 읽기까지 약 `5,495 ms`).
   - 2회차(웜 실행, 5분 본 측정): 창 탐색 `109.56 ms` → 요소 탐색 `2,716.39 ms` → 첫 읽기 `2,716.71 ms` (창 발견 후 첫 읽기까지 약 `2,607 ms`).
   - **결론**: HWND는 ~110 ms 만에 생성되지만 XAML 트리(`CaptionsTextBlock`) 준비에 약 2.7~5.6초가 소요됨. 2단계 `LiveCaptionsController`는 HWND 이후에도 `CaptionsTextBlock` 출현까지 15초 타임아웃 내에서 재시도해야 하며, 대기 중 `FindFirst` 간격을 150~200 ms로 두면 시작 시 CPU 사용량(`~109~297 ms`)도 줄일 수 있음.

3. **자막이 없을 때 `Name`의 종류 (내용 미인용)**
   - `CaptionsTextBlock` 요소 생성 직후(`first_read_ms`): 두 차례 실행 모두 **빈 문자열(0 bytes, `empty`)**.
   - 초기화 직후 약 1초 경과 시점: **비어 있지 않은 문자열(안내/상태 문구 또는 수신 시작 텍스트, 18~35 bytes 관측)**. 본 5분 측정에서는 시작 직후부터 실시간 텍스트 변화(459회, 최대 1,131 bytes)가 이어짐.
   - **결론**: 시작 직후 빈 문자열 → 초기 상태 문자열 전환이 발생하므로, 2단계 `Segmenter`는 특정 로케일의 안내 문구 문자열에 과의존하기보다 S7 불변 조건(연결 완료 시점 기존 텍스트 무시)과 빈 문자열 구간 처리를 기본으로 설계하는 편이 안전함.

4. **50ms polling 대신 UIA 이벤트 구독 가능성 (조사 및 메타데이터 확인)**
   - 이 PC의 `CaptionsTextBlock` UIA 메타데이터 실측:
     - `ControlType = 50020` (`UIA_TextControlTypeId`)
     - `IsTextPatternAvailable = true`, `IsTextPattern2Available = false`, `IsValuePatternAvailable = false`
     - `LiveSetting = 0` (`Off` — `UIA_LiveRegionChangedEventId` 미사용)
     - `IsOffscreen = true`
   - 참조 구현 및 WinUI/UIA 특성 조사: `SakiRinn/LiveCaptions-Translator`와 `corbamico/get-livecaptions-cpp` 모두 polling 방식을 채택함. WinUI 기반 `CaptionsTextBlock`은 `ValuePattern`과 `LiveSetting`을 노출하지 않으며, 고속 토큰 스트리밍 중 `AddPropertyChangedEventHandler`(`UIA_NamePropertyId`) / `UIA_Text_TextChangedEventId`는 이벤트 누락·COM 스레드 콜백 관리·창 재시작 시 재구독 복잡도가 큼.
   - 실측 결과 50ms 캐시 polling의 CPU 비용이 코어 1개의 **0.0052%**에 불과하므로, 2단계에서도 계획서대로 **50ms polling 유지**가 합리적임.

## 4. 계약에서 벗어난 점, 임시 우회

- 없음. 계획서 12장 및 `W1.md` 단계 1 범위(`probes/g-uia/` 독립 crate, `windows` 0.62 + std, polling 구현)를 그대로 준수함.
- 사용자가 실행 중인 `LiveCaptions.exe`가 없는 상태에서 probe가 직접 실행·최소화 검증·종료 정리까지 완료함.

## 5. 열린 질문

- 없음. G-UIA 게이트 통과 근거를 제출했으며, 오케스트레이터의 `core-ready` 지시 전까지 단계 2를 시작하지 않고 대기함.
