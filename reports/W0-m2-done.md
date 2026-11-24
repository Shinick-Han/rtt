# W0 Report — M2 Integration Complete (`m2-done`)

## 1. 완료한 작업 항목 번호와 미완료 항목

- **완료**:
  - `rtt/w1-captions` (`499b740`, `rtt-captions` + `fixtures/captions/` + `probes/g-uia/`) 무충돌 병합 (`probes/g-uia` 무수정).
  - 허가된 `rtt-captions` 주석 보강: `crates/rtt-captions/src/uia.rs` 272행(`walker.GetNextSiblingElement(&c)`)에 누락된 `// SAFETY:` 주석 1건 추가 (16/16 `unsafe` 모두 `// SAFETY:` 구비, C-RT-6 충족).
  - `T0.7`~`T0.10` 최종 조립 완료:
    - `crates/rtt-app/Cargo.toml`: `rtt-captions.workspace = true` 추가 (`rtt-testkit`은 `[dev-dependencies]` 전용).
    - `crates/rtt-app/src/main.rs`: `PendingCaptionSource` 제거, `LiveCaptionsSource::from_config(config)` 연결 (`poll_interval_ms`, `hide_live_captions` 전달).
    - `crates/rtt-app/src/assembly.rs`: `CaptionEvent::Status` 전이를 info 레벨로 `rtt.log`에 기록(자막 텍스트는 절대 기록하지 않음, C-SEC-4).
  - `Cargo.lock` 정리, `scripts/check.ps1` 통과, `cargo build --release -p rtt-app` 완료, `cargo tree -p rtt-app -e normal`로 release 의존성에 `rtt-testkit` 미포함 확인.
  - 오프라인(무음·비OpenAI) 실행 확인 3단계 (a)~(e) 및 60초 `scripts/measure.ps1` 측정 완료.
- **미완료 (사용자 일정 조율 필요)**:
  - 8장 실시간 방송 + 실제 OpenAI 기반 인수 항목(`I1`~`I2` 10분 실측, `I3`~`I7`, `I9`~`I11` 실운영 확인) 및 `A1.3` (10분 실제 라이브 캡션 수동 비교).
  - M3 전환(9장): 사용자 승인 후 진행.

## 2. `check.ps1` 실행 결과 및 Release 바이너리 정보

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w0\target` (WorkBite Task ID 없음, 계획서 12장 D3 적용).
- `.\scripts\check.ps1` 결과:
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
  - `cargo test --workspace`: **121 passed, 0 failed, 2 ignored**
    - `rtt-app`: 13 unit + 3 integration = 16 passed
    - `rtt-captions`: 16 unit + 2 fixtures = 18 passed (1 ignored: `live_recovery`)
    - `rtt-core`: 6 passed
    - `rtt-llm`: 11 unit + 10 integration = 21 passed (1 ignored: `a2_5_live_openai_smoke_test`)
    - `rtt-pipeline`: 24 passed
    - `rtt-store`: 9 passed
    - `rtt-testkit`: 10 passed
    - `rtt-ui`: 17 passed
  - `ALL CHECKS PASSED` (종료 코드 0)
- `cargo tree -p rtt-app -e normal`: `rtt-testkit` 미포함 (`HAS_TESTKIT_IN_NORMAL=False`).
- **Release 바이너리 (`cargo build --release -p rtt-app`, `lto = true`, `strip = true`, `panic = "unwind"`)**:
  - 절대 경로: `C:\Users\user\source\RTT\.worktrees\w0\target\release\rtt.exe`
  - 크기: `15,979,520` bytes (`15.24 MiB`)
  - SHA-256: `58C1955D59A75B711B0AB3B688C6481C22BD916AD8F7585D2024455E747CA534`

## 3. 인수 기준별 통과 여부와 측정값

### 3.1 오프라인(무음·비OpenAI) 실행 확인 결과 (지시 3번)

- 사전 확인: `LiveCaptionsDesktopWindow` HWND=0, `LiveCaptions.exe`=0, `LiveCaptionsTranslator.exe`=0, `rtt_helper.py`=0 확인 후 격리 임시 폴더(`RTT_DATA_DIR`, `config.json`: `{"api_base": "http://127.0.0.1:9/v1", "history_enabled": false, "partial_translation": false}`)에서 수행. `OPENAI_API_KEY` 미조회·미출력, 소리 미재생, 답변 버튼 미클릭.
- **(a) 창 기동 및 `SourceStatus::Ready`**: 통과 — `"RTT"` 창 표시 `185 ms`, `rtt.log` `SourceStatus::Ready` (`launched_by_us=true, baseline_len=0`) `1,950 ms`.
- **(b) 60초 리소스 측정** (`scripts/measure.ps1 -TargetPid <pid> -DurationSeconds 60 -IntervalSeconds 1`, 증거 CSV: `C:\Users\user\source\evidence\rtt\m2-offline-60s.csv`, 60 samples):
  - Working Set (MB): `min=39.238`, `avg=39.362`, `max=39.402`, `final=39.332` (목표 40 MB·기준 60 MB 이하, 증가 추세 없음)
  - Private Bytes (MB): `min=9.949`, `avg=10.116`, `max=10.160`, `final=10.059`
  - CPU (1-core %): `avg=0.31%`, `max_interval=3.09%`, `delta_cpu=0.1875s` (기준 3% 이하)
- **(c) 단일 실행 (`T0.8`)**: 통과 — 두 번째 `rtt.exe` 실행 시 `17 ms` 만에 종료 코드 `0`으로 종료, 첫 번째 `rtt.exe` 정상 유지.
- **(d) `WM_CLOSE` 종료 및 라이브 캡션 종료 (`I8`)**: 통과 — `WM_CLOSE` 전송 후 `rtt.exe` 종료 `229 ms` (종료 코드 `0`, 기준 3,000 ms 이하), 우리가 띄운 `LiveCaptions.exe` 종료 `236 ms` (`LC_REMAINING=0`).
- **(e) 재실행 확인**: 통과 — 2차 기동 시 창 표시 `216 ms`, `SourceStatus::Ready` `2,096 ms`, `window.json` 생성 확인(기록 폴더 미생성), `WM_CLOSE` 종료 `215 ms`, `LiveCaptions.exe` 잔존 0.
- 종료 후 정리: 임시 `RTT_DATA_DIR` 삭제 확인(`CLEANUP_TEMP_EXISTS=False`), 잔존 프로세스 `rtt.exe=0`, `LiveCaptions.exe=0`.

### 3.2 계획서 8장 통합 인수 기준 (`I1`~`I11`) 및 `A1.3` 상태

| # | 항목 | 상태 | 근거 / 측정값 |
|---|---|---|---|
| I1 | 메모리 (≤60MB, 목표 40MB, 10분 무증가) | 부분 통과 (오프라인 60초) / 10분 실측 미검증 | 오프라인 60초 `avg=39.362 MB`, `max=39.402 MB`, `final=39.332 MB` (`m2-offline-60s.csv`). 10분 실방송 측정은 사용자 조율 필요 |
| I2 | CPU (평균 ≤코어 1개의 3%) | 부분 통과 (오프라인 60초) / 10분 실측 미검증 | 오프라인 60초 `avg=0.31%` (`delta_cpu=0.1875s`). 10분 실방송 측정은 사용자 조율 필요 |
| I3 | 자막 지연 (≤200ms) | 미검증: 사용자 조율 필요 | 실제 방송 소리 필요 (단위 테스트 `rtt-captions` 50ms 폴링 <100ms는 통과) |
| I4 | 번역 지연 (중앙값 보고, 목표 ≤2초) | 미검증: 사용자 조율 필요 | 실제 방송 소리 + OpenAI 호출 필요 |
| I5 | 비용 (10분 시간당 환산, 목표 ≤$0.8/hr) | 미검증: 사용자 조율 필요 | 실제 방송 소리 + OpenAI 호출 필요 |
| I6 | 답변 (버튼·단축키 3쌍, 첫 글자 ≤3초) | 미검증: 사용자 조율 필요 | 실제 방송 소리 + OpenAI 호출 필요 |
| I7 | 복구 (`LiveCaptions.exe` 강제 종료 후 ≤30초) | 미검증: 사용자 조율 필요 | 실제 라이브 환경 수동 확인 필요 (`rtt-captions` `live_recovery` ignored 테스트 별도 존재) |
| I8 | 종료 (창 닫기 ≤3초 + 띄운 라이브 캡션 종료) | 통과 | `WM_CLOSE` 후 `rtt.exe` `229 ms`, `LiveCaptions.exe` `236 ms` 종료 (2차 `215 ms`) |
| I9 | 재시작 (직전 기록·오늘 비용 이어짐) | 자동 테스트 통과 / 실운영 미검증 | `assembly_tests::full_assembly_persists_history_and_usage_and_reloads_with_synthetic_ids` 통과 + 오프라인 재기동(3e) 통과. 실방송 후 재시작 확인은 사용자 조율 필요 |
| I10 | 비밀 (데이터 폴더·로그에 key 앞 8자 없음) | 자동 테스트 통과 / 실운영 미검증 | `rtt-llm` `a2_4_key_never_leaks_in_any_error_debug_or_log` 통과. 실호출 후 데이터 폴더 검색은 사용자 조율 필요 |
| I11 | 네트워크 (연결 대상 `api.openai.com`뿐) | 미검증: 사용자 조율 필요 | 실제 OpenAI 연결 상태에서 리소스 모니터 확인 필요 |
| A1.3 | 실제 라이브 캡션 10분 누락·중복 ≤5% | 미검증: 사용자 조율 필요 | 실제 방송 소리 수동 비교 필요 |

## 4. 계약에서 벗어난 점, 임시 우회

- `rtt-core` 계약 변경 없음 (`CONTRACT_VERSION = 1` 유지).
- 타 작업자 crate 수정은 오케스트레이터가 허가한 3건뿐: `rtt-ui/Cargo.toml` (`slint-build` workspace 전환), `rtt-ui/src/window_state.rs` `SAFETY` 주석 1건, `rtt-captions/src/uia.rs` `SAFETY` 주석 1건.
- 추가 환경변수 `RTT_DATA_DIR` (`crates/rtt-app/README.md` 문서화): 미설정 시 기본 `%LOCALAPPDATA%\RTT` 사용.

## 5. 열린 질문 및 사용자 수동 확인 절차 초안 (8장 I1~I11, A1.3)

열린 질문 없음. 아래 절차로 사용자와 시간을 맞추어 8장 실측을 진행할 수 있다.

### 사용자 수동 확인 절차 초안 (실방송 + OpenAI, 10분)

1. **사전 준비**: 기존 `rtt_helper.py`, `LiveCaptionsTranslator.exe`, `LiveCaptions.exe`를 잠시 종료한다. 실데이터 폴더를 건드리지 않으려면 임시 `RTT_DATA_DIR`를 지정한다.
   ```powershell
   $TestDir = Join-Path $env:TEMP "rtt-live-acceptance"
   New-Item -ItemType Directory -Path $TestDir -Force | Out-Null
   $env:RTT_DATA_DIR = $TestDir
   ```
2. **실행 및 10분 리소스 측정 (I1, I2)**: 영어 방송(유튜브 강연 등)을 재생한 뒤 `rtt.exe`를 실행하고 별도 터미널에서 10분 측정한다.
   ```powershell
   Start-Process -FilePath "C:\Users\user\source\RTT\.worktrees\w0\target\release\rtt.exe"
   # 별도 PowerShell 창에서:
   C:\Users\user\source\RTT\.worktrees\w0\scripts\measure.ps1 -ProcessName rtt -DurationSeconds 600 -IntervalSeconds 2 -OutCsv "C:\Users\user\source\evidence\rtt\m2-live-10m.csv"
   ```
3. **실시간 동작 확인 (I3~I6, A1.3, I11)**:
   - 자막 반영 지연(≤200ms), 번역 지연 중앙값, 10분 후 하단 비용 줄의 `시간당 ~$X.XX` 기록.
   - `답변 추천` 버튼 클릭 및 다른 창에 포커스를 둔 상태에서 `Ctrl+Alt+R` 단축키로 3쌍 답변 생성·첫 글자 지연(≤3초) 확인.
   - Windows 리소스 모니터(`resmon.exe` → 네트워크 탭 → `rtt.exe`)에서 원격 주소가 `api.openai.com`뿐인지 확인(I11).
4. **복구 확인 (I7)**: 실행 중 `Stop-Process -Name LiveCaptions -Force` 실행 후 30초 안에 자막이 자동 재개되는지 확인.
5. **종료·재시작 확인 (I8, I9)**:
   - 창 닫기(X) 후 3초 내 `rtt.exe`와 `LiveCaptions.exe`가 모두 종료되는지 확인.
   - 같은 `$env:RTT_DATA_DIR`로 `rtt.exe`를 다시 열어 직전 기록과 `오늘` 비용이 복원되는지 확인.
6. **비밀 미노출 확인 (I10)**: key 앞 8자를 출력하지 않고 매치 개수만 검사.
   ```powershell
   $prefix = $env:OPENAI_API_KEY.Substring(0, 8)
   $hits = @(Get-ChildItem -LiteralPath $TestDir -Recurse -File | Select-String -SimpleMatch -Pattern $prefix)
   Write-Output "SECRET_MATCH_COUNT=$($hits.Count)"  # 0이어야 통과
   ```
7. **정리**: 확인 완료 후 `Remove-Item Env:RTT_DATA_DIR` 및 `Remove-Item -LiteralPath $TestDir -Recurse -Force`.
