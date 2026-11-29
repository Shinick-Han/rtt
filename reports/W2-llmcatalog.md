# W2 Report — `rtt-llm` 목록 helper (`llmcatalog`)

- 작업 위치: `C:\Users\user\source\RTT\.worktrees\lk2`
- 브랜치: `rtt/w2-llmcatalog` (기준: `main` `0883480`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\lk2\target`
- 커밋:
  - M1: `e7df4f7` (`w2: pin llm catalog requests with tests`)
  - M2: `9436d70` (`w2: share llm catalog request helpers`)

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료
- **4.3 M1 (고정 테스트)**: `crates/rtt-llm/tests/catalog_pin_tests.rs` 신규 작성 (제품 코드 0줄 변경).
  - `K-P1`~`K-P10` 전체를 `127.0.0.1` 가짜 서버와 가짜 키(`sk-pin-*`)로 고정.
  - 테스트 함수 14개(전부 `pin_catalog_` 접두어), 세부 검증 시나리오 49건:
    - `pin_catalog_k_p1_custom_list_models` (`K-P1`, 1건): `Custom` 200 정상, 빈/공백 id 필터링, 날짜 접미어 숨김, 반환 `ModelCatalog` 전체 및 `GET /v1/models`·헤더.
    - `pin_catalog_k_p2_gemini_list_models` (`K-P2`, 1건): `Gemini` 200 정상, `models/` 접두어 제거, 반환 `ModelCatalog` 전체 및 요청 확인.
    - `pin_catalog_k_p3_anthropic_list_models` (`K-P3`, 1건): `Anthropic` 200 정상, 반환값, `/v1/models?limit=1000`, `x-api-key`, `anthropic-version: 2023-06-01`, `authorization` 부재.
    - `pin_catalog_k_p4_openrouter_list_models` (`K-P4`, 1건): `OpenRouter` 200 정상, 가격 포함 반환값, 2건 순서(`/v1/key` → `/v1/models`) 및 헤더.
    - `pin_catalog_k_p5_http_status_errors_all_four_get_sites` (`K-P5`, 4개 GET 자리 × 6개 상태 = 24건): OpenAI 계열, Anthropic, OpenRouter `/key`, OpenRouter `/models` 각각에 대해 401/403/404/429/500(JSON `error.message` 내 테스트 키 마스킹)/502(빈 본문) 변형·문구·요청 수(`/key` 실패 시 1건) 확인.
    - `pin_catalog_k_p6_malformed_json_all_three_lists` (`K-P6`, 3건): 세 목록 200 깨진 JSON → `CatalogError::Other("Could not read model list response: ...")` 리터럴 일치.
    - `pin_catalog_k_p7_connection_refused_{custom,anthropic,openrouter,public_prices,probe}` (`K-P7`, 5건): 빈 로컬 포트 연결 거부 → `CatalogError::Network("Check your internet connection.")`.
    - `pin_catalog_k_p8_truncated_body_all_three_lists_and_public_prices` (`K-P8`, 4건): 세 목록 및 가격표 200 응답이 `Content-Length`보다 짧게 끊김 → `CatalogError::Network("Check your internet connection.")`.
    - `pin_catalog_k_p9_public_prices_statuses_and_malformed_json` (`K-P9`, 7건): `fetch_public_prices_from` 200 정상(`PriceTable` 전체), 401/403/404/429/500, 200 깨진 JSON 및 모든 요청에서 `authorization` 헤더 부재.
    - `pin_catalog_k_p10_probe_translate_and_reply` (`K-P10`, 2건): `probe_model` Translate 200 정상, Reply 200 SSE 정상(`extra`, 요청 수·헤더·본문 확인, `latency_ms` 제외).
- **4.4 M2 (helper 도입)**: `crates/rtt-llm/src/catalog.rs`에 private helper 4종 도입 (`+60 / -99`줄, 순감 39줄).
  - **K-1** `fn network_error() -> CatalogError`: 기존 12곳의 네트워크 오류 생성을 모두 이 helper로 통합(`fetch_public_prices_from` GET, `probe_model` POST, `read_probe_translate_non_empty`, `read_probe_reply_non_empty`, K-2 `get_checked`, K-3 `read_catalog_text`).
  - **K-2** `fn get_checked(agent: &Agent, url: &str, headers: &[(&str, &str)], key: &ApiKey) -> Result<Response<Body>, CatalogError>`: 1.3 (h)의 4곳(`list_openai_compat`, `list_anthropic`, `list_openrouter` `/key`·`/models`) 적용. 헤더 순서 유지, `/key` 응답 본문 비우기는 `list_openrouter`에 유지.
  - **K-3** `fn read_catalog_text(resp: &mut Response<Body>) -> Result<String, CatalogError>`: 1.3 (i)의 4곳(`fetch_public_prices_from`, `list_openai_compat`, `list_anthropic`, `list_openrouter`) 적용.
  - **K-4** `fn parse_model_list<T: DeserializeOwned>(raw: &str, key: &ApiKey) -> Result<T, CatalogError>`: 1.3 (j)의 3곳(`list_openai_compat`, `list_anthropic`, `list_openrouter`) 적용.
- **4.5 완료 조건 확인**: `scripts\check.ps1`, 테스트 이름 목록 대조, `git diff --stat main`, M1→M2 테스트 무수정 검증 모두 완료.

### 미완료
- 없음.

## 2. `scripts\check.ps1` 실행 결과

- 실행 명령: `pwsh -NoProfile -File scripts\check.ps1`
- 종료 코드: `0`
- 단계별 출력 요약:
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0건)
  - `cargo test --workspace`: 통과 (`907 passed; 0 failed; 17 ignored`, 그중 `rtt-llm` 73 passed / 0 failed / 6 ignored, `catalog_pin_tests` 14 passed / 0 failed)
  - `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.11.0`
  - `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 170 files`
  - `node scripts/check-deps.mjs`: `[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)`
- 마지막 출력: `ALL CHECKS PASSED`

## 3. 인수 기준별 통과 여부와 측정값

| 항목 | 기준 | 측정 방법 및 결과 | 판정 |
|---|---|---|---|
| C-1 결과 동일 | 반환값·오류 변형/문구 불변 | M1 커밋(`e7df4f7`)에서 고정한 14개 `pin_catalog_*` 테스트(49건) 및 기존 테스트 전량 M2(`9436d70`)에서 무수정 통과 | 통과 |
| C-2 요청 동일 | method, path, 순서, 헤더, 본문 불변 | `K-P1`~`K-P5`, `K-P9`, `K-P10`에서 요청 수·순서·경로·헤더(`Authorization`, `x-api-key`, `anthropic-version`, `authorization` 부재) 검증 통과 | 통과 |
| C-5 공개 API 불변 | `pub`·`pub(crate)` 이름/시그니처 유지 | `git diff main -- crates/rtt-llm/src/catalog.rs` 확인: 추가한 K-1~K-4 모두 private `fn`, 기존 `pub`/`pub(crate)` 시그니처 0건 변경 | 통과 |
| C-6 고정 테스트 선행·불변 | M1 제품코드 0줄, M2 테스트 0줄 변경 | `git show --stat e7df4f7`: `catalog_pin_tests.rs`만 추가; `git diff --stat e7df4f7..9436d70`: `crates/rtt-llm/src/catalog.rs` 1개 파일만 변경 (`catalog_pin_tests.rs` 및 기존 테스트 0줄 수정) | 통과 |
| 4.4 단일 출현 조건 | `"Check your internet connection."`은 K-1 1곳, `MAX_CATALOG_BODY_BYTES)` 읽기는 K-3 1곳 | `Select-String`으로 `crates/rtt-llm/src/catalog.rs` 검사: `"Check your internet connection."` 1곳(L365, `network_error`), `MAX_CATALOG_BODY_BYTES)` 1곳(L396, `read_catalog_text`), `"Could not read model list response: {e}"` 1곳(L404, `parse_model_list`) | 통과 |
| 4.5 테스트 이름 목록 | `main` 이름 0건 누락, 증가는 `pin_catalog_*`만 | `cargo test --workspace -q -- --list` 대조 (`main` `0883480` 910개 → 현재 924개): 누락 0건, 증가 14건 모두 `pin_catalog_*` (`NON_PIN_ADDED=0`) | 통과 |
| 4.5 소유 경로 준수 | `git diff --stat main`에 소유 밖 파일 없음 | 변경 파일은 `crates/rtt-llm/src/catalog.rs`, `crates/rtt-llm/tests/catalog_pin_tests.rs`, `reports/W2-llmcatalog.md` 3개뿐 (W1 소유 파일, `Cargo.toml`, `Cargo.lock` 무변경) | 통과 |
| C-7 금지 사항 | 의존성·`#[allow]`·실제 API·키 접근·push/merge 없음 | 신규 의존성 0개, `#[allow]` 추가 0건, 실제 API/가격표 호출 0회(`--ignored` 미실행), 환경변수/레지스트리/`.secrets` 미접근, push/merge 미수행 | 통과 |

## 4. 계약에서 벗어난 점, 임시 우회

- 없음.
- 신규 외부/내부 의존성 추가 없음 (`Cargo.toml`, `Cargo.lock` 무변경).
- `catalog.rs`의 `fetch_public_prices_from` 상태 매핑, `probe_model` POST, `read_probe_*`는 계획서 1.3 지시에 따라 그대로 유지하고 네트워크 오류 매핑만 K-1(`network_error()`)로 통일함.

## 5. 열린 질문 및 미검증 항목

- 열린 질문: 없음.
- **미검증**:
  - `#[ignore]`로 표시된 실제 API 및 공개 가격표 URL 호출 테스트(`c_10_live_catalog_and_probe_smoke`, `pt_live_fetch_public_prices_contains_gpt_4o_mini` 등 워크스페이스 내 17개 ignored 테스트)는 지시서 금지 조건에 따라 실행하지 않음.
  - 계획서 5장 오케스트레이터 검증(V-1~V-5: 뮤테이션 테스트, W1·W2 병합 후 main 릴리스 빌드·`check-imports`·`npm-smoke`)은 오케스트레이터 단계에서 수행 예정.
