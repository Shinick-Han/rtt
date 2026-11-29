# W1 보고서 — rtt-llm 호출 helper (llmclient)

- 작업자: W1 (`rtt/w1-llmclient`, worktree `C:\Users\user\source\RTT\.worktrees\lc1`)
- 기준 커밋: `0883480` (`docs: rtt-llm helper plan and W1/W2 tasks`, `git merge-base main HEAD`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\lc1\target`

## 1. 완료한 작업 항목 번호와 미완료 항목

- **완료**:
  - **M1** (`c2bcbed` / `c2bcbed1d7e232a65762899504b25b6c51248bb5`, `w1: pin llm client calls with tests`):
    - `crates/rtt-llm/tests/client_pin_tests.rs` 추가(2,056줄, 통합 테스트 58개, 모두 `pin_client_` 접두어): 4.1의 P-1~P-14 전 사례를 `127.0.0.1` 가짜 서버·가짜 키(`sk-pin-test-key-0123456789`)·thread별 capture logger로 고정.
    - `crates/rtt-llm/src/client/pin_tests.rs` 추가(382줄, 단위 테스트 7개, 모두 `client::pin_tests::*`): 4.1의 U-1(`build_*_body` 6개 × `Custom`/`OpenAi`) 및 U-2(`build_brief_body` `retry_hint` false/true)를 전체 JSON과 직렬화 바이트(`serde_json::to_vec`)까지 고정.
    - 제품 코드 변경: `crates/rtt-llm/src/client.rs` 끝 `#[cfg(test)] mod pin_tests;` 한 줄(+3/-0줄)만 추가.
  - **M2** (`11af4fb` / `11af4fb11bc5ab48645aa3bae06416f553c4fb52`, `w1: share llm client call helpers`):
    - `crates/rtt-llm/src/client.rs` 안에 private helper 7종(**L-1** `begin_call`, **L-2** `send_checked`, **L-3** `read_body_text`, **L-4** `read_chat_content`, **L-5** `read_sse_text`, **L-6** `elapsed_ms`, **L-7** `chat_root` + `finish_body` 및 `RESERVED_BASIC_KEYS`/`RESERVED_STREAM_KEYS`)을 도입하고 1.1의 중복 자리를 치환(+230/-399줄, 순감 -169줄).
    - `crates/rtt-llm/tests/client_pin_tests.rs`, `crates/rtt-llm/src/client/pin_tests.rs`, 기존 테스트 5개 파일과 `client.rs` 내 `mod tests`는 0줄 변경.
- **미완료 항목**: 없음.
- **고정 못 함 (계획서 4.1 예외)**:
  - `serde_json::to_vec(&Value::Object(root))`의 직렬화 실패 분기(`failed to serialize request: {e}`): `serde_json::Map<String, Value>`는 유효한 JSON 값만 담으므로 정상 입력으로 직렬화 실패를 결정적으로 유발할 수 없어 별도 테스트를 억지로 만들지 않음. M2에서는 기존 6곳의 동일한 `serde_json::to_vec(&Value::Object(root)).map_err(|e| LlmError::BadResponse(format!("failed to serialize request: {e}")))`를 `finish_body` 한 곳으로 동일 이관함.
  - L-1(`begin_call`)의 `cancel.is_cancelled()` 단독 제거 관측: `post_json`(:430)에도 동일한 사전 취소 확인이 기존부터 남아 있어 공개 API만으로는 `begin_call`과 `post_json`의 취소 확인을 분리 관측하기 어렵고, `client/pin_tests.rs`는 M1 시점에 작성되어 M2에서 추가된 private `begin_call`을 직접 호출할 수 없음(M2는 2.1과 C-4 그대로 `begin_call`에 `require_key()?` 직후 `if cancel.is_cancelled()`를 유지함).

## 2. `check.ps1` 실행 결과 (마지막 출력)

`.\scripts\check.ps1` 실행 결과: **ALL CHECKS PASSED** (exit code 0)

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
==> cargo test --workspace
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.11.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 171 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

- `cargo test --workspace` 합계 (`check.ps1` 출력 합산): **958 passed, 0 failed, 17 ignored** (합계 975, doctest 0). 실제 API 호출(`--ignored`, `RTT_LIVE_TEST`)은 실행하지 않음.

## 3. 인수 기준별 통과 여부와 측정값

| 항목 | 결과 | 측정값 / 확인 방법 |
|---|---|---|
| M1 고정 테스트 사례 수 | 통과 | 총 **65개** 테스트 함수: 통합 `pin_client_*` **58개**(P-1 3, P-2 2, P-3 1, P-4 6, P-5 5, P-6 5, P-7 6, P-8 6, P-9 3, P-10 6, P-11 2, P-12 1, P-13 6, P-14 6) + 단위 `client::pin_tests::*` **7개**(U-1 6, U-2 1). |
| M1 제품 코드 범위 (V-1) | 통과 | `git diff 0883480..c2bcbed -- crates/rtt-llm/src/client.rs`: 파일 끝 `#[cfg(test)] mod pin_tests;` (+3/-0줄)만 변경. |
| M1→M2 테스트 무변경 (C-6, V-2) | 통과 | `git diff --stat c2bcbed..11af4fb -- crates/rtt-llm/tests crates/rtt-llm/src/client/pin_tests.rs` 비어 있음(0줄). `client.rs` 내 `mod tests` 변경 0줄. |
| M2 `git diff --stat` | 통과 | `git diff --stat c2bcbed..11af4fb`: `crates/rtt-llm/src/client.rs \| 629 ++++---------` (230 insertions, 399 deletions, 순감 -169줄). |
| M2 중복 제거 불변식 (4.2) | 통과 | `Select-String`으로 `crates/rtt-llm/src/client.rs` 제품 코드 검사: `read_until(b'\n'` 1곳(`read_sse_text`:818), `MAX_TRANSLATE_BODY_BYTES)` 1곳(`read_body_text`:756), `handle_non_success(resp` 1곳(`send_checked`:192), `unwrap_or(u32::MAX)` 1곳(`elapsed_ms`:874), `serde_json::to_vec(&Value::Object(root))` 1곳(`finish_body`:745). |
| 로그·오류·순서·timeout 계약 (C-1~C-4, V-3) | 통과 | 모든 helper를 `client.rs` 안에 private으로 유지해 target `rtt_llm::client` 불변. `read_chat_content`에 `("translation", "translate id={id}")`/`("compose", "compose")`/`("keynotes", "keynotes")`, `read_sse_text`에 `"reply stream"`/`"summary stream"`을 전달해 오류·warn 문구를 글자 그대로 보존. 6개 호출의 timeout 필드·취소 자리·`_guard` 수명·`brief`의 `response_format` 후 extra 덮어쓰기 유지. |
| 테스트 이름 목록 비교 (4.5) | 통과 | `cargo test --workspace -q -- --list` 중 `: test$` 줄 비교: 기준 `main`(`0883480`) **910개** → M2(`11af4fb`) **975개**, 누락 **0개**, 증가 **65개** 전부 `pin_client_*`(58개)와 `client::pin_tests::*`(7개), 그 외 증가 **0개**. |
| 소유 경로·금지 사항 (C-5, C-7, 4.5) | 통과 | `git diff --name-only main..HEAD`: `crates/rtt-llm/src/client.rs`, `crates/rtt-llm/src/client/pin_tests.rs`, `crates/rtt-llm/tests/client_pin_tests.rs`, `reports/W1-llmclient.md`. W2 소유 파일(`catalog.rs`, `tests/catalog_pin_tests.rs`), `Cargo.toml`, 기존 테스트 5개 무변경. `#[allow(..)]` 추가 0건, 공개/`pub(crate)` 시그니처 무변경, 실제 API/키 읽기/push/merge 없음. |

## 4. 계약에서 벗어난 점, 임시 우회

- 없음.
- 모든 통합 테스트는 `127.0.0.1` 루프백 가짜 서버와 가짜 키(`sk-pin-test-key-0123456789`)만 사용했으며 실제 API·장치·Live Captions·시크릿을 건드리지 않음.

## 5. 열린 질문

- 없음.
