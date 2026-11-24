# W1 단계 2 보고서 — `rtt-captions`

- 작업자: W1 (`rtt/w1-captions`)
- worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- 기준 병합 커밋: `main` (`0fff2a8`, `CONTRACT_VERSION = 1`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target` (WorkBite Task ID 미지정, 계획서 12장 D3 / COMMON.md 규칙에 따라 worktree 기본 `target/` 사용)
- 작성 일시: 2026-11-24

## 1. 완료한 작업 항목 번호와 미완료 항목

- **완료**:
  - `T1.1` `LiveCaptionsController` (`crates/rtt-captions/src/controller.rs`): `LiveCaptionsDesktopWindow` 탐색, 미실행 시 `LiveCaptions.exe` 실행 및 15초 타임아웃(`StopToken` 50ms 폴링), `LiveCaptions.exe` 부재 시 `Unavailable` 구분, 시작 시 HWND 재생성 대응(`refresh_hwnd`). 기존 실행 중인 인스턴스는 절대 종료하지 않고 직접 띄운 인스턴스만 종료 시 `WM_CLOSE`/정리.
  - `T1.2` 창 보정 및 숨김 (`controller.rs`): `hide_live_captions = true`일 때 화면 밖(`x < 0 || y < 0`) 또는 `100px` 미만이면 `(800, 600, 600×200)`으로 이동 후 `SW_MINIMIZE` + `WS_EX_TOOLWINDOW` 적용. 기존 인스턴스를 숨겼던 경우 종료 시 스타일·표시 상태 복원.
  - `T1.3` UIA 리더 (`crates/rtt-captions/src/uia.rs`): COM MTA 가드, `CaptionsTextBlock` 요소 캐시 및 오류 시 재획득, G-UIA 결과 반영(`wait_for_first_read` 150ms 재시도), 진단용 `dump_automation_ids` (계획서 10장 U3, 자막 원문 미포함).
    - 실측 중 추가 발견 반영: Windows 11 라이브 캡션은 무음 대기 상태에서 `CaptionsTextBlock` 대신 `ReadyToCaptionTextBlock`만 UIA 트리에 노출하고 음성이 들어올 때 `CaptionsTextBlock`을 생성함. 이를 반영해 `ReadyToCaptionTextBlock` 출현도 `Ready`로 인정하고 무음 중에는 `Ok("")` 반환(200ms 주기로 `CaptionsTextBlock` 출현 확인) + HWND 소멸 시 즉시 `WindowLost` 반환하도록 구현함.
  - `T1.4` 전처리 (`crates/rtt-captions/src/preprocess.rs`): `SakiRinn/LiveCaptions-Translator`(Apache-2.0, 파일 머리 출처 명시)의 정규식 4개(`Acronym`, `AcronymWithWords`, `PunctuationSpace`, `CJPunctuationSpace`)와 `ReplaceNewlines`(40B 기준), `is_cj_char`, `levenshtein_distance`, `similarity`, `is_same_sentence`(`IsOverwrite` 0.6 기준) 이식 및 `U.S.`, `e.g.`, `i.e.`, 직함 약어(`Dr.` 등), 소수점(`3.14`) 보존 처리.
  - `T1.5` `Segmenter` (`crates/rtt-captions/src/segmenter.rs`): Win32 의존 없는 순수 상태 기계(시계 `Timestamp` 인자 주입). 불변 조건 S1~S7 강제, 400자 초과 시 단어 경계 강제 종결 및 새 `id` 연결, S7 시작 기준선 롤링 제거 및 초기 안내 문자열 필터, 재연결 시 `SentenceId` 단조 증가 보존(`reset_for_reconnect`).
  - `T1.6` `LiveCaptionsSource` (`crates/rtt-captions/src/source.rs`): `rtt_core::CaptionSource` 구현. `Starting` → (`wait_for_first_read` + G-UIA 초기 빈 문자열→안내 문자열 정착 대기 `baseline_settle_timeout` + S7 기준선 시딩) → `Ready` → 50ms 폴링, `Lost` 시 `2s, 5s, 10s, 30s...` 백오프 재연결, `Unavailable` 시 재시도 없이 종료, 모든 대기 구간 `StopToken` 500ms 이내 종료 보장.
  - `T1.7` `rtt-capture` 예제 바이너리 (`crates/rtt-captions/examples/rtt-capture.rs`): `{"t_ms": 0, "text": "..."}` JSONL 녹화 및 `--dump-tree` 진단 옵션.
  - `T1.8` (합성분) 합성 fixture 3세트 및 `rtt-testkit` `ReplayRecord` 형식 기대 출력 (`fixtures/captions/synthetic_01_growth_and_revisions.*`, `synthetic_02_abbreviations_and_rolling.*`, `synthetic_03_long_400chars_and_edge_cases.*`, `fixtures/captions/README.md`).
- **미완료 (사용자 조율 필요)**:
  - `T1.8` (실측분): 실제 공개 영어 영상 소리 재생이 필요한 실측 fixture 3개 이상(각 2분 이상)은 계획서 12장 6번 및 `W1.md` 지시에 따라 임의 녹화하지 않음(5절 열린 질문 기재).

## 2. `check.ps1` 실행 결과

`.\scripts\check.ps1` 실행 최종 출력:

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Checking rtt-captions v0.1.0 (C:\Users\user\source\RTT\.worktrees\w1\crates\rtt-captions)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.32s
==> cargo test --workspace
...
     Running unittests src\lib.rs (target\debug\deps\rtt_captions-b3f7769c3fb4bc32.exe)
test result: ok. 16 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s
     Running tests\fixtures.rs (target\debug\deps\fixtures-f57826695676403a.exe)
test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 3.58s
     Running tests\live_recovery.rs (target\debug\deps\live_recovery-cf555b622f12a0cf.exe)
test result: ok. 0 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out; finished in 0.00s
...
ALL CHECKS PASSED
```

- 종료 코드: `0` (경고 0, 자동 테스트 총 34 passed / 0 failed / 1 ignored: `rtt-captions` 18 + `rtt-core` 6 + `rtt-testkit` 10).
- 모든 자동 테스트는 네트워크·라이브 캡션·UI 없이 통과함(C-QA-2).

## 3. 인수 기준별 통과 여부와 측정값

| # | 기준 | 판정 | 근거 및 측정값 |
|---|---|---|---|
| A1.1 | fixture 전부에서 `Segmenter` 출력이 기대 출력과 일치 | **PASS** (합성 fixture 3세트) | `tests/fixtures.rs::all_synthetic_fixtures_match_expected_and_invariants_a1_1` 통과. 3개 합성 fixture(`synthetic_01~03`) 전부 `rtt_testkit::load_jsonl_file` 기대 출력과 정확 일치 및 `ReplaySource` 재생 왕복 검증 완료. (실측 fixture는 5절 참조) |
| A1.2 | 임의 스냅샷 열에 대해 S1~S7이 깨지지 않음 | **PASS** | `tests/fixtures.rs::verify_invariants`가 S1~S7 전체를 검증. 합성 fixture 3세트 전수 검사 + `randomized_adversarial_snapshots_never_violate_s1_to_s7_a1_2`(50 trial × 40 step 무작위 편집·빈 구간·롤링 탈락·마침표 삭제·>400자 폭주·중간 재연결) 0건 위반 통과. |
| A1.3 | 실제 라이브 캡션으로 10분 실행 (누락·중복 5% 이하) | **미검증: 사용자 조율 필요** | 실제 영어 방송 오디오 재생 및 수동 대조 필요(계획서 12장 6번, `W1.md` 지시에 따라 미실행). |
| A1.4 | 스냅샷 변화에서 이벤트 발생까지 100ms 이하 (poll 50ms) | **PASS** | `source::tests::snapshot_change_to_event_latency_under_100ms_at_50ms_poll` 통과(실제 50ms 폴링 스레드에서 스냅샷 변경 후 `CaptionEvent::Sentence` 수신까지 100ms 이하 검증). |
| A1.5 | 실행 중 `LiveCaptions.exe` 강제 종료 시 30초 안에 다시 `Ready` | **PASS** (직접 실행 인스턴스 실측) | 기존 `LiveCaptions.exe` 미실행 확인 후 `cargo test -p rtt-captions --test live_recovery -- --ignored --nocapture` 실행: `taskkill /F` 후 `Lost` 감지 **`154 ms`**, `Ready` 재복구 **`3,979 ms`** (기준 `<= 30,000 ms`), 종료 정리 `287 ms`, 종료 후 잔여 `LiveCaptions.exe` 프로세스 `0`. |
| A1.6 | captions 스레드 CPU가 코어 하나의 2% 이하 | **미검증: 사용자 조율 필요** | 실음성 재생 환경의 `rtt-captions` 스레드 단독 장기 측정은 M2 통합/사용자 조율 시 확인 필요. (참고: 단계 1 G-UIA 5분 실측에서 동일 UIA 50ms polling 루프 CPU는 코어 1개의 `0.0052%`.) |

## 4. 계약에서 벗어난 점, 임시 우회

- `rtt-core` 계약 변경 없음(`CONTRACT_VERSION = 1` 유지, C-CCR 불필요).
- `crates/rtt-captions/Cargo.toml`은 루트 `[workspace.dependencies]`에 등록된 의존성(`rtt-core`, `windows`, `regex`, `serde`, `serde_json`, `thiserror`, `log`, dev `rtt-testkit`)만 `.workspace = true`로 추가함.
- 루트 `Cargo.lock`은 W0 소유 경로이므로(COMMON.md / 계획서 12장 2번) 본 브랜치 커밋에 포함하지 않고 원본 상태를 유지함(통합 시 W0가 갱신).
- `unsafe`는 계획서 C-RT-6 허용 범위인 `rtt-captions` Win32/UIA 연동부(`controller.rs`, `uia.rs`, ignored 테스트 `live_recovery.rs`)에만 사용했고 모든 블록에 `// SAFETY:` 주석을 기재함. 런타임 경로에 `unwrap`/`expect`/`panic!` 없음.

## 5. 열린 질문

1. **실측 fixture 녹화 및 A1.3 / A1.6 검증 일정 조율 요청**:
   - 계획서 7.1 T1.8 및 12장 6번에 따라, 공개 영어 영상(강연·뉴스 등) 오디오를 재생하며 수집하는 **실측 fixture 최소 3개(각 2분 이상, 총 6분 이상)**와 기대 출력 작성, 그리고 **A1.3(10분 실측 누락·중복 수동 확인)** 및 **A1.6(실음성 captions 스레드 CPU 확인)** 검증이 필요합니다.
   - `cargo run -p rtt-captions --example rtt-capture -- --out fixtures/captions/<name>.snapshots.jsonl --duration-secs 120` 명령이 준비되어 있으므로, 오케스트레이터를 통해 사용자와 오디오 재생 가능 시간을 정해 주시면 수집·검증을 진행할 수 있습니다.
