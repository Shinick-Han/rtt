# W0 Report — M2 Merge W4 & W3 + Real Assembly (`m2-merged-w3-w4`)

## 1. 완료한 작업 항목 번호와 미완료 항목

- **완료**:
  - `rtt/w4-pipeline` (`547238c`, `rtt-store` + `rtt-pipeline`) 무충돌 병합 (코드 무수정).
  - `rtt/w3-ui` (`08c8e3c`, `rtt-ui` + `probes/g-ui`) 무충돌 병합 (`probes/g-ui` 무수정).
  - 허가된 `rtt-ui` 정리 2건:
    - `crates/rtt-ui/Cargo.toml`: `slint-build` 직접 선언을 `slint-build = { workspace = true, features = ["compat-1-18"] }`로 전환.
    - `crates/rtt-ui/src/window_state.rs`: `unsafe extern "system" fn enum_monitor_proc` 위의 누락된 `// SAFETY:` 주석 보강 (총 3개 `unsafe` 모두 `// SAFETY:` 구비, C-RT-6 충족).
  - `Cargo.lock` 재생성·정리 완료.
  - `crates/rtt-app` 실구현 조립 (`rtt-store` + `rtt-llm` + `rtt-pipeline` + `rtt-ui` + `Box<dyn CaptionSource>` 슬롯):
    - `crates/rtt-app/src/assembly.rs`: `AssembledRuntime`, `AssemblyConfig`, `run_desktop_app`, `PendingCaptionSource` (W1 병합 전 임시 플레이스홀더; release `rtt.exe`에 `rtt-testkit` 미포함).
    - `crates/rtt-app/src/lib.rs`: `RTT_DATA_DIR` 환경변수 오버라이드(`DATA_DIR_ENV`, `resolve_data_dir`, `resolve_data_dir_from`) 추가 — 기본 `%LOCALAPPDATA%\RTT`, 테스트/수동 확인 시 실제 폴더 미접촉.
    - `crates/rtt-app/src/main.rs`: 단일 실행 mutex → `RTT_DATA_DIR`/기본 경로 로거 → `run_desktop_app` 연결.
    - `crates/rtt-app/README.md`: `RTT_DATA_DIR` 사용법 및 모듈 구조 문서화.
    - `crates/rtt-app/tests/assembly_tests.rs`: dev-dependency `rtt-testkit` (`ReplaySource`, `FakeTranslator`, `FakeReplySuggester`, `RecordingUiSink`, `ManualClock`) + 실제 `rtt-store` + 실제 `rtt-pipeline` + 실제 `OpenAiClient(KeySource::Missing)` 기반 종단 조립 통합 테스트 3개 추가 (기록·비용 저장, 재시작 시 `HISTORY_ID_BASE` 합성 ID 복원, 무키 모드 자막 기록 유지, 자막 스레드 패닉 포착→`Notice`).
- **미완료 (대기 중)**:
  - W1(`rtt-captions`) 병합 및 `PendingCaptionSource` → 실제 `LiveCaptionsSource` 교체.
  - 8장 I1~I11 실측 (실제 `rtt.exe` / Live Captions / OpenAI 실행은 사용자 일정 확정 후 진행).

## 2. `check.ps1` 실행 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w0\target` (WorkBite Task ID 없음, 계획서 12장 D3 적용).
- `.\scripts\check.ps1` 결과:
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
  - `cargo test --workspace`: **103 passed, 0 failed, 1 ignored** (`a2_5_live_openai_smoke_test`)
    - `rtt-app`: 13 unit + 3 integration (`assembly_tests`) = 16 passed
    - `rtt-core`: 6 passed
    - `rtt-llm`: 11 unit + 10 integration (1 ignored) = 21 passed
    - `rtt-pipeline`: 24 passed
    - `rtt-store`: 9 passed
    - `rtt-testkit`: 10 passed
    - `rtt-ui`: 17 passed
  - `ALL CHECKS PASSED` (종료 코드 0)

## 3. 인수 기준별 통과 여부와 측정값

| 기준 | 상태 | 근거 / 측정값 |
|---|---|---|
| W4(`547238c`)·W3(`08c8e3c`) 병합 + `Cargo.lock` 정리 | 통과 | 무충돌 병합 완료, 타 작업자 crate는 허가된 2건만 수정 |
| `rtt-ui/Cargo.toml` `slint-build` workspace 전환 + `window_state.rs` `SAFETY` 보강 | 통과 | 3/3 `unsafe`에 `// SAFETY:` 확인, clippy/test 통과 |
| `rtt-app` 실구현 조립 (`rtt-store` + `rtt-llm` + `rtt-pipeline` + `rtt-ui`, `CaptionSource` 슬롯) | 통과 | `assembly_tests` 3개 통과 (재시작 시 `HISTORY_ID_BASE` 복원, 무키 모드, 패닉 포착, 500ms 이내 종료), release 의존성에 `rtt-testkit` 없음 |
| `RTT_DATA_DIR` 격리 환경변수 및 문서화 | 통과 | `resolve_data_dir_prefers_non_empty_override_then_store_default` 통과, `crates/rtt-app/README.md` 및 이 보고서에 명시 |
| `scripts/check.ps1` 통과 | 통과 | 종료 코드 0, 103 passed / 0 failed / 1 ignored |
| 8장 I1~I11 실측 | 미검증 (지시에 따라 보류) | W1 통합 및 사용자 일정 확정 후 수행 |

## 4. 계약에서 벗어난 점, 임시 우회

- `rtt-core` 계약 변경 없음 (`CONTRACT_VERSION = 1` 유지).
- **추가된 환경변수**: `RTT_DATA_DIR` — 설정 시 `%LOCALAPPDATA%\RTT` 대신 해당 경로를 데이터 폴더(`config.json`, `usage.json`, `window.json`, `history/`, `rtt.log`)로 사용 (`crates/rtt-app/README.md` 문서화).
- **임시 우회**: W1(`rtt-captions`) 병합 전까지 `main.rs`는 `PendingCaptionSource`를 `Box<dyn CaptionSource>` 슬롯에 주입함 (W1 병합 시 `LiveCaptionsSource`로 교체 예정).

## 5. 열린 질문

- 없음. W1(`rtt-captions`) 완료 및 병합 지시를 대기함.
