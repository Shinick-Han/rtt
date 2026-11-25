# W6 S1 보고서 — 공용 코드 분리 (`rtt-uicommon`, `rtt-runtime`)

- 작성일: 2026-11-25
- 브랜치: `rtt/w6-tui`
- worktree: `C:\Users\user\source\RTT\.worktrees\w6`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w6\target` (WorkBite Task ID 없음)

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (S1)
- `crates/rtt-uicommon` 신설: `format`, `history`, `hotkey`, `clipboard` 모듈 분리 및 `rtt-ui`가 `rtt-uicommon`을 사용하도록 연결.
- `crates/rtt-runtime` 신설: `logging`, `panic_guard`, `runtime`, `single_instance`, `startup`, `resolve_data_dir*`, `assembly`(`AssemblyConfig`, `AssembledShutdownReport`, `AssembledRuntime`) 분리 및 `rtt-app`에서 동일 경로 재수출(`rtt_app::logging`, `rtt_app::single_instance`, `rtt_app::resolve_data_dir`, `rtt_app::assembly::*` 등).
- 공통 조립 앞부분 함수 추출(2.2.5):
  ```rust
  pub fn prepare_assembly(data_dir: &Path, key_source: KeySource) -> AssemblyConfig
  ```
  - 위치: `crates/rtt-runtime/src/assembly.rs`
  - 동작: `load_config(data_dir)` → `OpenAiClient::new(&loaded.config, key_source)` → `has_api_key` 판정 및 미설정 경고 로그 → `AssemblyConfig` 반환.
  - `rtt-app::assembly::run_desktop_app`이 이 함수를 직접 호출하며, S2의 `rtt-tui`도 같은 함수를 호출한다.
- 루트 `Cargo.toml` `[workspace.dependencies]`에 `rtt-uicommon`, `rtt-runtime` 추가 및 `Cargo.lock` 갱신.

### 미완료
- 없음 (S1 기준 S1-1~S1-5 전체 통과. 곧바로 S2 진행).

## 2. `scripts\check.ps1` 실행 결과

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 7.69s
==> cargo test --workspace
...
ALL CHECKS PASSED
```

## 3. 인수 기준별 통과 여부와 측정값

| # | 기준 | 결과 | 근거 / 측정값 |
|---|---|---|---|
| S1-1 | `scripts\check.ps1` 통과 | 통과 | `fmt --check`, `clippy --workspace --all-targets -- -D warnings`, `test --workspace` 모두 종료 코드 0 (`ALL CHECKS PASSED`) |
| S1-2 | 테스트 수가 줄지 않음 (기준 138 passed, 3 ignored) | 통과 | **139 passed, 3 ignored** (+1 신규 단위 테스트 `prepare_assembly_loads_config_and_reports_key_presence`) |
| S1-3 | `rtt-uicommon`, `rtt-runtime`에 Slint 없음 | 통과 | `cargo tree -p rtt-runtime -e normal` → `slint\|winit` 일치 0건; `cargo tree -p rtt-uicommon -e normal` → `slint\|winit` 일치 0건 |
| S1-4 | 창 버전 유지 | 통과 | `git diff main -- crates/rtt-ui/ui` 0바이트(비어 있음), `git diff main -- crates/rtt-app/src/main.rs` 0바이트(변경 없음), `cargo build -p rtt-app --release` 성공 (`Finished release profile [optimized] target(s) in 2m 01s`) |
| S1-5 | 옮긴 코드의 로직·문구 유지 | 통과 | 아래 파일별 이동 외 변경 표 참조 |

### S1-2 crate별 테스트 통과 수

| crate | passed | ignored | 비고 |
|---|---:|---:|---|
| `rtt-app` | 0 | 0 | 단위·통합 테스트가 `rtt-runtime`으로 이동 |
| `rtt-captions` | 22 | 2 | unit 20, `fixtures` 2 (1 ignored), `live_recovery` 0 (1 ignored) |
| `rtt-core` | 6 | 0 | |
| `rtt-llm` | 21 | 1 | unit 11, `llm_tests` 10 (1 ignored) |
| `rtt-pipeline` | 36 | 0 | `memory_and_late_partial` 7, `pipeline_tests` 24, `reopen_tests` 5 |
| `rtt-runtime` | 17 | 0 | unit 14 (기존 13 + 신규 `prepare_assembly` 1), `assembly_tests` 3 |
| `rtt-store` | 9 | 0 | |
| `rtt-testkit` | 10 | 0 | |
| `rtt-ui` | 6 | 0 | `chrome` 1, `bridge` 2, `window_state` 3 |
| `rtt-uicommon` | 12 | 0 | `format` 6, `history` 3, `hotkey` 3 |
| **합계** | **139** | **3** | 기준(138 passed, 3 ignored) 대비 +1 passed, 0 감소 |

### S1-5 옮긴 파일별 이동 외 변경 줄

| 원본 → 대상 | 이동 외 변경 |
|---|---|
| `crates/rtt-ui/src/format.rs` → `crates/rtt-uicommon/src/format.rs` | 없음 (byte-for-byte 동일) |
| `crates/rtt-ui/src/hotkey.rs` → `crates/rtt-uicommon/src/hotkey.rs` | 없음 (byte-for-byte 동일) |
| `crates/rtt-ui/src/history.rs` → `crates/rtt-uicommon/src/history.rs` | `#[cfg(test)] pub fn is_empty(&self) -> bool` 7줄 추가(`pub mod history` 공개 후 `clippy::len_without_is_empty` 해소용, 로직 변경 없음) |
| `crates/rtt-ui/src/chrome.rs` 일부 → `crates/rtt-uicommon/src/clipboard.rs` | `CF_UNICODETEXT`, `to_wide_null`, `copy_text_to_clipboard` 그대로 추출, 모듈 독 주석 및 클립보드 전용 `use` 문만 정리 |
| `crates/rtt-app/src/logging.rs` → `crates/rtt-runtime/src/logging.rs` | 없음 (byte-for-byte 동일) |
| `crates/rtt-app/src/panic_guard.rs` → `crates/rtt-runtime/src/panic_guard.rs` | 없음 (byte-for-byte 동일) |
| `crates/rtt-app/src/runtime.rs` → `crates/rtt-runtime/src/runtime.rs` | 없음 (byte-for-byte 동일) |
| `crates/rtt-app/src/single_instance.rs` → `crates/rtt-runtime/src/single_instance.rs` | 없음 (byte-for-byte 동일) |
| `crates/rtt-app/src/startup.rs` → `crates/rtt-runtime/src/startup.rs` | 없음 (byte-for-byte 동일) |
| `crates/rtt-app/src/lib.rs` 일부 → `crates/rtt-runtime/src/lib.rs` | `DATA_DIR_ENV`, `resolve_data_dir`, `resolve_data_dir_from`, `default_data_dir` 및 단위 테스트 그대로 이동, 크레이트 독 주석만 `rtt-runtime`에 맞게 조정 |
| `crates/rtt-app/src/assembly.rs` 일부 → `crates/rtt-runtime/src/assembly.rs` | `AssemblyConfig`, `AssembledShutdownReport`, `AssembledRuntime`, `generate_session_id` 이동(`run_desktop_app`·`AppError` 제외); 공용 `prepare_assembly` 함수 및 단위 테스트 추가 |
| `crates/rtt-app/tests/assembly_tests.rs` → `crates/rtt-runtime/tests/assembly_tests.rs` | import 2줄만 변경 (`use rtt_app::` → `use rtt_runtime::`) |

## 4. 계약에서 벗어난 점, 임시 우회

- 없음. `unsafe`는 이동된 `rtt-uicommon/src/hotkey.rs`, `rtt-uicommon/src/clipboard.rs`, `rtt-runtime/src/single_instance.rs`에만 존재하며 원문 그대로 유지했다(2.2.7 준수).

## 5. 열린 질문

- 없음. S1 기준을 모두 통과했으므로 지시서대로 바로 S2(`rtt-tui`)로 진행한다.
