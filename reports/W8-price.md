# W8 보고서 — PRICE: 모델 가격 표시·자동 채우기

- 브랜치: `rtt/w8-price`
- 작업 폴더: `C:\Users\user\source\RTT\.worktrees\w8`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w8\target`
- 버전: `0.4.1` (`Cargo.toml`, `Cargo.lock`, `package.json` 동기화 완료)

## 1. 바꾼 파일

- `crates/rtt-core/src/cost.rs`, `crates/rtt-core/src/lib.rs`, `crates/rtt-core/src/ui.rs`: `SharedPriceTable` 추가 및 `StatsSnapshot::unpriced_model_seen` 문서 주석 갱신.
- `crates/rtt-llm/src/catalog.rs`, `crates/rtt-llm/tests/catalog_tests.rs`: 공개 가격 목록 조회(`GET https://openrouter.ai/api/v1/models`, 무인증)·파싱(`:` 항목 및 음수·문자 가격 제외, `input_cache_read` 누락 시 `cached_input = input`)·키 매핑(`public_price_key`, `lookup_public_price`), PT-1·PT-2 및 `#[ignore]` 실네트워크 테스트 추가.
- `crates/rtt-store/src/config.rs`, `crates/rtt-store/tests/store_tests.rs`: `parse_prices`가 기본 가격표를 덮어쓰지 않고 위에 병합하도록 수정(P-5), PT-3 추가.
- `crates/rtt-pipeline/src/cost.rs`, `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-pipeline/src/runtime.rs`, `crates/rtt-pipeline/src/lib.rs`, `crates/rtt-pipeline/tests/pipeline_tests.rs`: `CostMeter`가 `SharedPriceTable`을 읽도록 변경(P-8), `unpriced_model_seen`을 "가장 최근 기록된 호출의 모델 가격 부재" 의미로 변경(P-9), PT-7 추가.
- `crates/rtt-runtime/src/assembly.rs`: `PreparedAssembly`에 `shared_prices` 추가 및 `AssembledRuntime::start_gated_with_prices` 추가.
- `crates/rtt-session/src/settings.rs`, `crates/rtt-session/tests/settings_tests.rs`: P-1 가격 우선순위, P-4 공개 가격 목록 1회 메모리 캐시(실패 시 다음 목록 열기 재시도·무알림·경고 로그 1줄), P-6 저장 규칙(OpenRouter 덮어쓰기 / 그 외 없는 id만 저장), P-7 시작 시 백그라운드 채우기(`start_price_backfill`), P-8 즉시 반영, PT-4·PT-5·PT-6 추가.
- `crates/rtt-tui/src/runner.rs`, `crates/rtt-tui/tests/onboard_ui_tests.rs`: `run_tui_app`에 `shared_prices`와 `start_price_backfill()` 배선, PT-4/P-10 `TestBackend` 렌더 테스트(`$0.15 / $0.60`) 추가.
- `README.md`: `Supported providers` 아래에 모델 가격 결정 순서·`Cost unknown`·`config.json` `prices` 예시 한 줄 추가(P-11).
- `Cargo.toml`, `Cargo.lock`, `package.json`: 워크스페이스 버전 `0.4.1` 및 `node scripts/sync-version.mjs` 동기화(P-12). 새 의존성 없음.

## 2. P-8 방식 설명 (즉시 비용 반영)

`rtt-core::cost::SharedPriceTable`(`Arc<RwLock<PriceTable>>` 래퍼, lock poison 복구 포함)을 도입해 `LlmSwitch`와 동일한 핫스왑 구조로 연결했습니다.

1. `prepare_assembly`가 `load_config` 결과로 `SharedPriceTable`을 한 번 만들어 `PreparedAssembly::shared_prices`로 반환합니다.
2. `run_tui_app`이 같은 `SharedPriceTable`을 `SettingsController::with_shared_prices`와 `AssembledRuntime::start_gated_with_prices` → `spawn_pipeline_with_prices` → `PipelineEngine::with_shared_prices` → `CostMeter::with_shared_prices`에 공유합니다(`PipelineEngine::start`가 `usage.json` 로드 후 `CostMeter`를 재초기화할 때도 같은 핸들을 유지).
3. `SettingsController`가 설정 적용(P-6) 또는 시작 시 채우기(P-7)로 가격을 저장할 때마다 `shared_prices.replace(self.config.prices.clone())`를 호출하므로, 재시작 없이 바로 다음 호출부터 `CostMeter::record_usage`가 최신 가격을 읽고 `unpriced_model_seen`을 `false`로 되돌립니다(P-9).

기존 `PipelineDeps`, `AssemblyConfig`, `CostMeter::new`, `SettingsController::new` 시그니처와 구조체 리터럴은 깨지지 않도록 유지했습니다.

## 3. 새 `pub` 항목

- `rtt-core`:
  - `pub struct SharedPriceTable` (`new`, `snapshot`, `replace`, `insert`, `get`, `cost_usd`, `rtt_core::SharedPriceTable` 재노출)
- `rtt-llm::catalog`:
  - `pub const PUBLIC_PRICE_CATALOG_URL: &str`
  - `pub const fn supports_public_prices(provider: Provider) -> bool`
  - `pub fn public_price_key(provider: Provider, model_id: &str) -> Option<String>`
  - `pub fn lookup_public_price(public_prices: &PriceTable, provider: Provider, model_id: &str) -> Option<Price>`
  - `pub fn parse_public_prices_json(raw: &str) -> Result<PriceTable, CatalogError>`
  - `pub fn fetch_public_prices() -> Result<PriceTable, CatalogError>`
  - `pub fn fetch_public_prices_from(url: &str) -> Result<PriceTable, CatalogError>`
- `rtt-pipeline`:
  - `CostMeter::with_shared_prices`, `CostMeter::shared_prices`
  - `PipelineEngine::with_shared_prices`
  - `pub fn spawn_pipeline_with_prices` (`rtt_pipeline::spawn_pipeline_with_prices` 재노출)
  - `PipelineDriver::new_with_prices`
- `rtt-runtime`:
  - `PreparedAssembly::shared_prices: SharedPriceTable`
  - `AssembledRuntime::start_gated_with_prices`
- `rtt-session`:
  - `CatalogOps::fetch_public_prices` (기본 구현 제공)
  - `SettingsController::with_shared_prices`, `SettingsController::shared_prices`, `SettingsController::start_price_backfill`

## 4. 테스트 결과 (네트워크 없음)

`pwsh -NoProfile -File scripts/check.ps1` 전체 통과:

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
- `cargo test --workspace`: **461 passed, 0 failed, 13 ignored** (기존 453 + 신규 8, ignore +1)
  - PT-1: `pt1_public_price_key_examples_and_negative_cases` (pass)
  - PT-2: `pt2_public_price_catalog_json_parsing_and_no_auth_header` (pass)
  - PT-3: `pt3_config_prices_merge_over_defaults_and_override_matching_id` (pass)
  - PT-4/P-4: `pt4_price_priority_order_and_public_cache_retry_semantics` (pass)
  - PT-4/P-10: `pt4_and_p10_model_list_attaches_config_price_and_renders_formatted_price` (pass, `TestBackend`에 `$0.15 / $0.60` 확인)
  - PT-5: `pt5_apply_persists_missing_prices_only_preserves_existing_and_openrouter` (pass)
  - PT-6: `pt6_startup_backfill_runs_once_updates_live_prices_and_saves_nothing_on_failure` (pass)
  - PT-7: `pt7_live_price_update_transitions_unpriced_to_priced_without_restart` (pass)
- `node scripts/sync-version.mjs --check`: 통과 (`0.4.1`)
- `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 106 files`)
- `git diff main -- crates/rtt-llm/prompts`: 비어 있음 (PT-8)

### 미검증 항목 (오케스트레이터 확인 대상)

- `pt_live_fetch_public_prices_contains_gpt_4o_mini` (`#[ignore]`): 실제 OpenRouter 공개 가격 목록 네트워크 접속 확인 — 지시서에 따라 미실행(미검증).
- release 빌드, `npm-smoke`, 실제 PC `config.json` 수동 확인 — 오케스트레이터 범위(미검증).

## 5. 계획과 다르게 한 것

- 동작·계약상 차이 없음 (P-1~P-12, PT-1~PT-8 모두 명세대로 구현).
- 보강 사항: `public_price_key`에서도 `:`가 포함된 id(`:batch` 등)에 대해 `None`을 반환해 파싱 단계(`parse_public_prices_json`)와 키 매핑 단계 양쪽에서 변형 id를 차단했습니다. `rtt-core`에는 P-8 공유 가격표용 계약 타입 `SharedPriceTable`만 최소 추가했습니다.
