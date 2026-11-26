# W7 Report — ONBOARD-M1 (LLM 카탈로그·시험 호출, 설정 파일 병합, SettingsController)

## 1. 변경 요약

소유 경로(`crates/rtt-llm`, `crates/rtt-store`, `crates/rtt-session`, `reports/W7-onboard-M1.md`) 안에서만 구현했다. `main`의 `7494049`(`ApiKey::expose`)를 병합해 그대로 유지했다.

- **`crates/rtt-llm/src/catalog.rs` (4.2 C-1~C-7)**:
  - **URL 검증 (`validate_base_url`, C-7)**: `https://`만 허용하고 예외로 `http://localhost`와 `http://127.0.0.1`만 허용(`http://localhost.evil.com` 등 위장 호스트 거부). 판별 실패·비정상 URL이면 네트워크 요청을 보내지 않는다.
  - **목록 조회 (`list_models`, C-1~C-3)**:
    - OpenAI·Gemini·Groq·NVIDIA·Custom: `GET {base}/models` + `Authorization: Bearer`. Gemini는 `models/` 접두사 제거.
    - Anthropic: `GET {base}/models?limit=1000` + `x-api-key` + `anthropic-version: 2023-06-01`, 모델 전부 `Chat`.
    - OpenRouter: 먼저 `GET {base}/key`(Bearer)로 키 확인 후 `GET {base}/models` 조회. `architecture.output_modalities`에 `"text"` 포함 시 `Chat`, `pricing.prompt`/`completion`(및 선택적 `input_cache_read`) × `1,000,000`으로 `Price` 계산.
    - C-2 용도 분류(`Speech` → `Other` + OpenAI `-pro` 접미사 → `Chat`) 및 날짜 꼬리(`-YYYY-MM-DD`, `-YYYYMMDD`) 숨기기(같은 목록에 기본 이름이 있을 때). 기본 단가표(`PriceTable::with_defaults()`) 폴백 적용. 대화 모델이 없으면 `Other("이 키로 쓸 수 있는 대화 모델이 없습니다.")`.
    - C-3 기본 모델 선택(`gpt-5.4-mini` / `openai/gpt-5.4-mini` → `flash-lite`, `flash`, `haiku`, `mini`, `nano`, `instant`, `8b`, `20b` 우선순위, 같은 단어 내 `id` 오름차순) 및 정렬(`suggested` 맨 위, 나머지 `id` 오름차순).
  - **시험 호출 (`probe_model`, C-4~C-6)**:
    - 고정 문장 `Hello, can you hear me?`만 사용. Translate는 비스트리밍 번역 프롬프트(`target`), Reply는 스트리밍 답변 프롬프트(`stream: true`, `stream_options.include_usage: true`).
    - 추가 필드 사다리 `{"reasoning_effort":"none"}` → `{"reasoning_effort":"minimal"}` → `{"reasoning_effort":"low"}` → `{}` 최대 4회 시도. HTTP 400이면서 본문에 `reasoning` 또는 `effort`가 있을 때만 다음 칸 시도; 401/403/404/429/기타 오류 및 빈 200 응답은 즉시 실패.
    - C-6 한국어 오류 문구 매핑 및 `sanitize_message`로 키/Bearer 완전 마스킹·300자 제한.
- **`crates/rtt-store/src/config.rs`, `src/lib.rs` (4.3 F-1~F-3)**:
  - `update_config_keys(data_dir, &[(&str, serde_json::Value)]) -> Result<(), StoreError>` 구현 및 루트 재수출.
  - 모르는 키 보존, `prices.<model>` 점 표기 키는 `prices` 객체 안에 병합(기존 타 모델 단가 보존), 임시 파일 + `sync_all` + `rename` 원자적 쓰기, 없는 파일 생성, 손상 JSON 또는 비객체 루트 거부(덮어쓰지 않음).
- **`crates/rtt-session/src/settings.rs` (4.4 SC-1~SC-5)**:
  - `SettingsController`에 전용 작업 스레드 1개와 `CatalogOps` trait(`RealCatalogOps` 기본 구현) 연결. 기존 `SettingsController::new` 시그니처 불변.
  - `send` 비차단, 세대(`AtomicU64`) 기반으로 진행 중 새 `SubmitKey`·`Cancel`·`RemoveKey` 시 이전 결과 폐기(SC-1).
  - 보류 키는 `Apply`/`Cancel` 전까지 메모리에만 유지(SC-2).
  - `Apply` 원자 순서(SC-3): `config.json` 원본 바이트 스냅샷 → F-2 키(`provider`, `translate_model`, `translate_extra`, `reply_model`, `reply_extra`, Custom 시 `api_base`, OpenRouter 시 `prices.<model>`) 쓰기 → `KeyStore::save` → `LlmSwitch::replace` → `Applied`. `KeyStore::save` 실패 시 원본 바이트로 `config.json` 원자 복원 후 `Failed`. 시험 미통과 모델로 `Apply` 시 `Failed { reason: "먼저 모델 시험을 통과해야 합니다." }`.
  - `RemoveKey`(SC-4): `KeyStore::delete` → `resolve_key`(C-9, `OPENAI_API_KEY` 폴백) → `LlmSwitch::replace` → `Status`.
  - 같은 공급자에서 키만 교체 시 기존 `translate_model`이 새 목록에 있으면 그 모델을 `suggested`로 유지, 없으면 C-3 제안 유지(SC-5).

---

## 2. Anthropic 공식 문서 확인 출처 (W7 지시서)

- **모델 목록 API 문서**: `https://platform.claude.com/docs/en/api/models/list`
  - 확인한 요청 형식: `GET https://api.anthropic.com/v1/models?limit=1000`
  - 확인한 헤더: `x-api-key: <API_KEY>`, `anthropic-version: 2023-06-01`
- **API 키 발급 페이지 (`Provider::Anthropic.key_page()`)**: `https://platform.claude.com/settings/keys` (Anthropic Console 공식 API Keys 설정 경로, M0에서 반영 완료).

---

## 3. 규칙 ↔ 테스트 표

| 규칙 | 테스트 이름 | 결과 |
|---|---|---|
| C-1, C-2 (목록·분류·날짜 숨기기) | `rtt_llm::catalog_tests::c_t1_catalog_parsing_classification_and_date_hiding_across_providers` (C-T1) | 통과 |
| C-3 (기본 모델·정렬) | `rtt_llm::catalog::tests::c_t2_suggested_model_selection_and_sorting` (C-T2) | 통과 |
| C-4, C-5 (시험 사다리·상한 4회·401·빈 응답) | `rtt_llm::catalog_tests::c_t3_probe_ladder_handles_400_fallback_cap_401_and_empty_responses` (C-T3) | 통과 |
| C-6 (오류 문구·키 미노출) | `rtt_llm::catalog::tests::c_t4_error_messages_and_key_redaction`, `rtt_llm::catalog_tests::c_t4_and_c_t5_custom_url_rejection_and_key_redaction_over_http` (C-T4) | 통과 |
| C-7 (URL 제한·판별 실패 시 무요청) | `rtt_llm::catalog::tests::c_t5_validate_base_url_enforces_https_and_loopback_exception`, `rtt_session::settings_tests::c_t5_and_sc5_undetectable_key_sends_no_requests_and_same_provider_preserves_model` (C-T5) | 통과 |
| C-8 (`LlmSwitch` 원자 교체·진행 중 호출 유지) | `rtt_llm::catalog_tests::c_t6_llm_switch_hot_swaps_clients_and_preserves_in_flight_calls` (C-T6) | 통과 |
| C-9 (`resolve_key` 3경우·불일치 notice) | `rtt_llm::catalog_tests::c_t7_resolve_key_priority_and_provider_mismatch_notice` (C-T7) | 통과 |
| C-10 (실제 공급자 목록·시험 호출) | `rtt_llm::catalog_tests::c_10_live_catalog_and_probe_smoke` (`#[ignore]`, opt-in 1회 실행) | 통과 |
| F-1, F-2, F-3 (`update_config_keys`·로더) | `rtt_store::store_tests::f_t1_update_config_keys_preserves_unknown_rejects_corrupt_creates_missing_and_merges_prices` (F-T1) | 통과 |
| SC-1, SC-2, SC-3 (정상 흐름·저장·교체) | `rtt_session::settings_tests::sc_t1_submit_choose_x2_apply_updates_keystore_config_and_llm_switch` (SC-T1) | 통과 |
| SC-3 (저장 실패 롤백·미시험 Apply 거부) | `rtt_session::settings_tests::sc_t2_apply_rollback_on_keystore_failure_and_reject_unprobed_apply` (SC-T2) | 통과 |
| SC-4 (`RemoveKey` 환경 변수 유/무) | `rtt_session::settings_tests::sc_t3_remove_key_falls_back_to_env_when_present_or_clears_when_absent` (SC-T3) | 통과 |
| SC-1 (비차단 `send`·진행 중 새 `SubmitKey` 폐기) | `rtt_session::settings_tests::sc_t4_non_blocking_send_and_superseding_submit_key_discards_stale_result` (SC-T4) | 통과 |
| SC-5 (같은 공급자 키 교체 시 모델 유지) | `rtt_session::settings_tests::c_t5_and_sc5_undetectable_key_sends_no_requests_and_same_provider_preserves_model` | 통과 |

---

## 4. 실제 공급자 검증 결과 (4.2 C-10, `#[ignore]` 1회 실행)

이 PC 사용자 환경 변수(`OPENAI_API_KEY`, `OPENROUTER_API_KEY`, `GROQ_API_KEY`, `NVIDIA_API_KEY`)에서 읽어 실행했으며 키 값은 출력·기록하지 않았다. 입력 문장은 C-4 고정 문장(`Hello, can you hear me?`)만 사용했고, 호출 수는 각 공급자당 목록 1회 + 번역 시험 1회(OpenRouter는 `:free` 무료 모델)로 C-10 한도 이내다.

### 4.1 공급자별 목록 결과
| 공급자 | 대화(Chat) | 음성(Speech) | 기타(Other) | 기본 모델(`suggested`) |
|---|---:|---:|---:|---|
| OpenAI | 29 | 24 | 19 | `gpt-5.4-mini` |
| OpenRouter | 434 | 0 | 0 | `openai/gpt-5.4-mini` |
| Groq | 4 | 4 | 3 | `openai/gpt-oss-120b` |
| NVIDIA | 15 | 0 | 15 | `minimaxai/minimax-m3.1-flash` |

### 4.2 시험 호출 결과 (Translate, `target = Ko`)
| 공급자 | 시험 모델 | 결과 | 채택 추가 필드 (`Probe.extra`) | 소요 시간 (`latency_ms`) |
|---|---|---|---|---:|
| OpenAI | `gpt-5.4-mini` | 성공 | `{"reasoning_effort": "none"}` | 1,731 ms |
| OpenRouter | `baidu/ernie-5.5-flash-preview:free` | 성공 | `{"reasoning_effort": "minimal"}` | 819 ms |
| Groq | `openai/gpt-oss-120b` | 성공 | `{"reasoning_effort": "low"}` | 723 ms |
| NVIDIA | `minimaxai/minimax-m3.1-flash` | 성공 | `{"reasoning_effort": "none"}` | 7,392 ms |

사다리 검증 확인: OpenAI·NVIDIA는 1칸(`none`), OpenRouter 무료 모델은 2칸(`minimal`), Groq `gpt-oss-120b`는 3칸(`low`)으로 자동 폴백 후 성공했다.

---

## 5. 실행한 명령과 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w7\target`
- `git merge main` → `7494049` fast-forward 병합 완료 (`ApiKey::expose` 유지)
- `cargo fmt` → exit 0
- `cargo test -p rtt-llm --test catalog_tests c_10_live_catalog_and_probe_smoke -- --ignored --nocapture` → `1 passed; 0 failed` (13.19s, 4개 공급자 목록·시험 모두 통과)
- `.\scripts\check.ps1`:
  - `cargo fmt --check` → 통과
  - `cargo clippy --workspace --all-targets -- -D warnings` → 통과 (경고 0)
  - `cargo test --workspace` → **433 passed, 0 failed, 11 ignored** (총 444개; M0 대비 +15 실행 테스트, +1 `#[ignore]` 실호출 테스트)
  - `node scripts/sync-version.mjs --check` → 통과 (`0.3.0`)
- `npm publish`/`npm login`/`npm access`, 창/소리 실행, 사용자 전역 PATH/npm/`%LOCALAPPDATA%\RTT` 쓰기, API 키 값 출력: **0회**.

---

## 6. 미검증 항목

- **미검증**: Google Gemini 및 Anthropic 실제 API 호출 (이 PC에 키 없음; 가짜 서버 테스트 C-T1·C-T3·C-T4로만 검증).
- **미검증**: 실제 공급자에 대한 `ModelPurpose::Reply` 스트리밍 시험 호출 (가짜 SSE 서버 테스트 C-T3로 검증).
- **미검증**: W9(`CredentialKeyStore`, `ConsentHelper`, 엔진 동적 `llm_available`) 및 W6(첫 실행 단계·설정 탭 UI)와의 통합 동작 (M2 병합 후 검증 범위).
