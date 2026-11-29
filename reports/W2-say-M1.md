# W2 Report — SAY-M1 (Say 번역 계약·엔진·지시문·가짜 번역기·조립)

## 1. 구현 요약

- **기준 커밋**: M0 `e4ffdd9` (브랜치 `rtt/w2-say`, worktree `C:\Users\user\source\RTT\.worktrees\w3`)
- **소유 경로 변경**:
  - `crates/rtt-core`:
    - M0(`e4ffdd9`): `ComposeId`, `ComposeState`, `UiCommand::Compose`, `UiUpdate::Compose`, `ComposeRequest`, `Translator::compose` 기본 구현 추가 및 `UiCommand`에서 `Copy` 제거(`lib.rs` 재수출).
    - M1: `src/lib.rs`에 새 계약 타입 serde 왕복 및 `Translator::compose` 기본 위임 단위 테스트 추가.
  - `crates/rtt-llm`:
    - `prompts/compose_system.txt` 신규 추가(기존 `prompts/*.txt` 무변경).
    - `src/prompts.rs`, `src/lib.rs`: `COMPOSE_SYSTEM_TEMPLATE`, `compose_system_prompt(source, target)` 추가 및 재수출. `target.style_hint()` 반영.
    - `src/client.rs`: `OpenAiClient::build_compose_body` 및 `Translator::compose` 구현(`translate_model`/`translate_extra`/translate timeout 사용, `context`가 있을 때 참고용 원문 블록 첨부, 메타데이터만 debug 로그). 기존 `translate`/`suggest`/`keynotes`/`summarize`/`brief` 무변경.
    - `src/switch.rs`: `LlmSwitch`의 `Translator::compose` 위임 구현(키 없으면 `LlmError::MissingKey`, 있으면 활성 `OpenAiClient::compose` 호출).
    - `tests/compose_tests.rs` 신규 추가.
  - `crates/rtt-pipeline`:
    - `src/engine.rs`, `src/lib.rs`:
      - `resolve_compose_languages`, `COMPOSE_SET_LISTENING_LANGUAGE_MESSAGE`, `MAX_IN_FLIGHT_COMPOSE`(=2) 추가.
      - `PipelineInput::ComposeResult`, `PipelineAction::StartCompose` 추가.
      - `on_compose`: 키 확인(`MISSING_KEY_NOTICE` 1회 + `MISSING_KEY_REPLY_MESSAGE` 실패), 예산 제한 확인(번역 예산 가드와 동일 문구 실패), 언어 결정(3.2 C-1), 최근 자막 원문 최대 4줄(`reply_floor` 이후, 오래된 것부터) 컨텍스트 수집, 즉시 `ComposeState::Translating` 송신 후 대기열·디스패치.
      - 동시 최대 2개 실행 + FIFO 대기열, 실패 1회 재시도(일반 500ms, `RateLimited`는 `retry_after_ms` 상한 10s), 자막 번역(`maybe_dispatch_closed`/`maybe_dispatch_partial`)보다 우선 디스패치, 비용·토큰은 `CostMeter`(`StatsSnapshot`, `usage.json`)에만 누적하고 history·노트·세션 파일에는 기록하지 않음. `ClearLive`는 진행 중 Compose를 취소하지 않으며 이후 Compose의 컨텍스트 바닥(`reply_floor`)만 갱신.
    - `src/runtime.rs`: `WorkerSpawner::spawn_compose` 기본 메서드 추가(`WorkerKind` 무변경으로 기존 통합 테스트 파일 무수정), `ThreadSpawner`에 동시 2개 워커 스레드(`rtt-compose-1`, `rtt-compose-2`) 및 `ManualSpawner` compose 헬퍼 추가, `dispatch_action`에 `StartCompose` 처리 및 `dispatch_notes_action` 분리(제품 함수 150줄 이하 유지).
    - `tests/compose_tests.rs` 신규 추가.
  - `crates/rtt-testkit`:
    - `src/llm.rs`: `FakeTranslator::compose` 구현 및 `compose_requests()`, `compose_call_count()`, `clear_compose_requests()`, `push_compose_action()`, `push_compose_ok()`, `push_compose_err()` 추가 + 단위 테스트.
    - `src/ui.rs`: `RecordingUiSink::compose_updates()` 헬퍼 추가.
  - `crates/rtt-runtime`:
    - `tests/compose_assembly_tests.rs` 신규 추가(`AssembledRuntime` + `ThreadSpawner` 동시 2개 실행 배리어 검증, `usage.json` 저장, `history/`·`notes/` 미기록 확인).
  - `crates/rtt-tui`: M0 컴파일 고침 외 M1에서 수정 0건.

---

## 2. 지시문 전문 · 언어 표 · 새 테스트 목록

### 2.1 지시문 전문 (`crates/rtt-llm/prompts/compose_system.txt`)

템플릿 원문:
```text
You translate what a {source} speaker wants to say out loud in a casual voice chat into natural spoken {target} within a single line. Keep it short and easy to say aloud. Keep proper nouns, product names, game titles, and technical terms in their original form.{style_hint} Output only the translation with no explanation, commentary, or surrounding quotes. If recent conversation lines are provided, use them only as reference for tone and terminology — do not translate them.
```

렌더링 예시:
- `compose_system_prompt(Lang::Ko, Lang::En)`:
  ```text
  You translate what a Korean speaker wants to say out loud in a casual voice chat into natural spoken English within a single line. Keep it short and easy to say aloud. Keep proper nouns, product names, game titles, and technical terms in their original form. Output only the translation with no explanation, commentary, or surrounding quotes. If recent conversation lines are provided, use them only as reference for tone and terminology — do not translate them.
  ```
- `compose_system_prompt(Lang::En, Lang::Ko)` (`Lang::Ko.style_hint()` 포함):
  ```text
  You translate what a English speaker wants to say out loud in a casual voice chat into natural spoken Korean within a single line. Keep it short and easy to say aloud. Keep proper nouns, product names, game titles, and technical terms in their original form. Use casual 반말 consistently. Output only the translation with no explanation, commentary, or surrounding quotes. If recent conversation lines are provided, use them only as reference for tone and terminology — do not translate them.
  ```

`context`가 비어 있지 않을 때 `OpenAiClient::compose` user 메시지 형식:
```text
Recent conversation (for reference only, do not translate):
- <line 1 (oldest)>
- <line 2>

Sentence to translate:
<req.text>
```

### 2.2 언어 결정 표 (3.2, C-1 — `resolve_compose_languages`)

| # | `languages.heard` (대화 언어) | `languages.target` (내 언어) | 결과 (`source` → `target` 또는 오류) |
|---|---|---|---|
| 1 | `Some(Lang::En)` | `Lang::Ko` | `Ok((Lang::Ko, Lang::En))` (Korean → English) |
| 2 | `Some(Lang::Ja)` | `Lang::Ko` | `Ok((Lang::Ko, Lang::Ja))` (Korean → Japanese) |
| 3 | `Some(Lang::Ko)` | `Lang::Ko` | `Ok((Lang::Ko, Lang::En))` (동일 언어 → English 기본) |
| 4 | `None` | `Lang::Ko` | `Ok((Lang::Ko, Lang::En))` (대화 언어 없음 → English 기본) |
| 5 | `Some(Lang::Ja)` | `Lang::En` | `Ok((Lang::En, Lang::Ja))` (English → Japanese) |
| 6 | `Some(Lang::En)` | `Lang::En` | `Err("Set the listening language in F10 first.")` |
| 7 | `None` | `Lang::En` | `Err("Set the listening language in F10 first.")` |

### 2.3 규칙 ↔ 새 테스트 목록 (총 15개)

| 크레이트 / 파일 | 테스트 이름 | 검증 항목 | 결과 |
|---|---|---|---|
| `rtt-core` (`src/lib.rs`) | `tests::say_compose_contract_types_roundtrip_and_default_translator_compose_delegates` | 3.1 타입 serde 왕복 + `Translator::compose` 기본 위임 | 통과 |
| `rtt-testkit` (`src/llm.rs`) | `llm::tests::fake_translator_records_compose_requests_and_supports_scripted_compose_actions` | `FakeTranslator`의 `ComposeRequest` 기록·스크립트 응답·기본 응답 | 통과 |
| `rtt-llm` (`tests/compose_tests.rs`) | `compose_system_prompt_snapshot_covers_ko_en_en_ko_and_ko_ja` | 3.3 `compose_system_prompt` 스냅샷(`style_hint` 유무 포함) | 통과 |
| `rtt-llm` (`tests/compose_tests.rs`) | `openai_client_compose_sends_system_prompt_and_optional_context_and_parses_usage` | `OpenAiClient::compose` HTTP 요청/응답·컨텍스트 첨부·토큰 사용량 | 통과 |
| `rtt-llm` (`tests/compose_tests.rs`) | `llm_switch_compose_returns_missing_key_when_empty_and_forwards_to_client_compose` | `LlmSwitch::compose` 키 부재 `MissingKey` 및 활성 클라이언트 위임 | 통과 |
| `rtt-pipeline` (`tests/compose_tests.rs`) | `say_compose_roundtrip_translating_to_done_with_last_4_context_lines` | 가짜 번역기 왕복(`Translating`→`Done`) 및 최근 자막 최대 4줄 컨텍스트 | 통과 |
| `rtt-pipeline` (`tests/compose_tests.rs`) | `say_compose_missing_key_emits_notice_and_failed_without_calling_translator` | 키 없음 알림(`MISSING_KEY_NOTICE` 1회) + `Failed("No API key.")` + 키 복구 후 동작 | 통과 |
| `rtt-pipeline` (`tests/compose_tests.rs`) | `say_compose_budget_limit_fails_with_translation_budget_message_and_resumes_after_5m` | 예산 제한 초과 시 번역과 동일 문구 `Failed`, 5분 뒤 재개 | 통과 |
| `rtt-pipeline` (`tests/compose_tests.rs`) | `say_compose_retries_once_after_failure_and_respects_rate_limit_cap` | 실패 1회 재시도(500ms / 429 `retry_after_ms` 10s 상한) 및 2회차 실패 `Failed` | 통과 |
| `rtt-pipeline` (`tests/compose_tests.rs`) | `say_compose_limits_concurrency_to_two_and_queues_additional_requests_fifo` | 동시 2개 제한 + 나머지 FIFO 대기열 | 통과 |
| `rtt-pipeline` (`tests/compose_tests.rs`) | `say_compose_is_dispatched_ahead_of_caption_translations` | 자막 번역보다 Compose 우선 디스패치(대기열 + 동시 틱 재시도 순서) | 통과 |
| `rtt-pipeline` (`tests/compose_tests.rs`) | `say_compose_increments_cost_stats_and_usage_json_without_writing_history_or_notes` | `StatsSnapshot`·`usage.json` 비용 증가, history·노트·UI 자막 목록 미기록 | 통과 |
| `rtt-pipeline` (`tests/compose_tests.rs`) | `say_compose_language_table_covers_all_cases` | 3.2 언어 표 7가지 조합(순수 함수 + 파이프라인 왕복) | 통과 |
| `rtt-pipeline` (`tests/compose_tests.rs`) | `say_compose_clear_live_preserves_inflight_compose_and_resets_future_context` | `ClearLive`가 진행 중 Compose를 유지하고 이후 컨텍스트만 초기화 | 통과 |
| `rtt-runtime` (`tests/compose_assembly_tests.rs`) | `assembled_runtime_say_compose_runs_two_concurrently_persists_usage_and_excludes_history_and_notes` | `AssembledRuntime` + `ThreadSpawner` 동시 2개 실행(Barrier 검증), `usage.json` 저장, history·notes 미기록 | 통과 |

---

## 3. 새로 추가한 `unsafe` 블록 목록과 SAFETY 근거

0건 (`rtt-core`, `rtt-llm`, `rtt-pipeline`, `rtt-testkit` 모두 `#![forbid(unsafe_code)]` 유지, `rtt-runtime` 신규 `unsafe` 없음).

---

## 4. 실제로 돌린 검증과 결과

- **빌드 출력 경로**: `C:\Users\user\source\RTT\.worktrees\w3\target`
- **테스트 수 변화**:
  - M0(`e4ffdd9`): `623 passed, 0 failed, 17 ignored` (총 640)
  - M1: **`638 passed, 0 failed, 17 ignored`** (총 655, 순증 **+15**)
- **실행한 명령**:
  - `cargo fmt` → exit 0
  - `.\scripts\check.ps1`:
    - `cargo fmt --check` → 통과
    - `cargo clippy --workspace --all-targets -- -D warnings` → 통과 (경고 0)
    - `cargo test --workspace` → 통과 (`638 passed, 0 failed, 17 ignored`)
    - `node scripts/sync-version.mjs --check` → 통과 (`0.8.0`)
    - `node scripts/check-hangul.mjs` → 통과 (`no Hangul in 153 files`)
    - `node scripts/check-deps.mjs` → 통과 (`rtt-tui` 의존성 경계 유지)
- **규칙 준수 확인**:
  - 기존 통합 테스트 파일 및 기존 캡처 파일 무변경(신규 테스트 파일만 추가).
  - 기존 `prompts/` 파일 5종 무변경(`compose_system.txt`만 신규 추가).
  - 제품 함수 150줄 이하 유지, `too_many_arguments` 신규 추가 없음.
  - 창 띄우기, 실제 장치·라이브 캡션·외부 LLM·노트 CLI·`npm publish`/`login`·`git push` 호출 0건.

---

## 5. 미검증 항목

- **미검증**: 실제 외부 OpenAI/호환 LLM 엔드포인트 대상 `compose_system_prompt`의 구어체 번역 품질 및 레이턴시(규칙상 외부 LLM 호출 금지; 로컬 루프백 TCP 목 서버로 요청 페이로드·응답 파싱·사용량 집계를 검증함).
- **미검증**: W3(`rtt-tui` Say 칸 UI)와의 통합 표시·입력·복사 동작 및 W1(`layout.rs`/드래그)과의 병합 후 화면 검증(병합 단계 오케스트레이터 확인 대상).
