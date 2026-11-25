# W4 Report — `reopen-fix` (다시 열린 문장의 번역 낭비·지연 수정)

- 브랜치: `rtt/w4-pipeline` (기준 병합 `main`: `ce36f7a`)
- 코드 수정 커밋: `89726be` (`w4: fix reopened-sentence translation waste, partial drop, and history source`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w4\target`

## 1. 세 가지 문제 재현 여부 (수정 전 `ce36f7a` 기준)

세 가지 관찰 모두 `crates/rtt-pipeline/tests/reopen_tests.rs` (`ReplaySource` + `FakeTranslator` + `ManualClock`)에서 **수정 전 실제 실패로 100% 재현**됨.

| # | 관찰 내용 | 재현 테스트 | 수정 전 결과 (`ce36f7a`) | 수정 후 결과 (`89726be`) |
|---|---|---|---|---|
| 1 | 같은 글자로 다시 닫혀도 `Closed` 재번역 호출 | `reopen_1_same_text_reclose_does_not_retranslate_closed` | **실패**: `translator.call_count()` 기대 `1`, 실제 `3` (동일 텍스트 재닫힘 2회 모두 `Closed` 재요청) | **통과**: 동일/공백 차이 재닫힘 재요청 `0`건, `Done` 유지, 실제 수정(P7) 시에만 2번째 호출 |
| 2 | 다시 열린 문장의 구두점만 빠진 중간 번역 요청 및 늘어난 중간 번역 결과 폐기 | `reopen_2_reopened_sentence_skips_punctuation_only_partial_and_applies_grown_partial` + `reopen_2b_late_partial_after_reclose_is_still_dropped` | **실패**: 구두점만 빠진 재열림 2회에서 불필요한 `Partial` 2회 호출(`left: 3, right: 1`), 늘어난 뒤의 `Partial` 결과도 `translated_is_closed == true`로 폐기됨(95초 시나리오에서 `dropped_partial(open)=14`) | **통과**: 끝 구두점(`. ? ! ,`)·공백만 다른 재열림은 `Partial` 미요청, 실제 성장 시 요청 및 UI 반영, 다시 닫힌 뒤 도착한 지연 `Partial`은 계속 폐기(P5/P6) |
| 3 | `persist_closed_sentence`가 번역 요청 원문 대신 나중의 `latest_text`를 기록 | `reopen_3_history_persists_requested_source_text_not_later_reopened_latest_text` | **실패**: 기록된 `source` 기대 `"Well, that was fast."`, 실제 `"Well, that was fast"` (응답 도착 전 다시 열린 마침표 없는 문장이 저장됨) | **통과**: 요청 시 보낸 `source_text`(`"Well, that was fast."`) 그대로 저장 |

## 2. 수정 내용 (`crates/rtt-pipeline/src/engine.rs`, `docs/implementation-plan.md`)

- **(a) 동일 글자 재닫힘 방지**: `SentenceState`에 `translated_source`, `last_closed_translated_source`, `last_closed_translated_seq`를 분리 추적하고 `InFlightTranslate`에 `source_text`를 저장. `Phase::Closed` 수신 시 `latest_text.trim()`이 이미 반영된 `Closed` 번역 원문(및 현재 표시 중인 `translated_source`)과 같으면 큐 등록·재번역 없이 `EntryState::Done` 유지. 동일한 글자의 `Closed` 번역이 이미 진행 중이면 취소·중복 큐잉하지 않음. 글자가 달라졌으면 기존처럼 P7 재번역.
- **(b) 다시 열린 문장의 중간 번역**: `strip_trailing_punct_and_space`로 끝 구두점(`. ? ! ,`)과 공백만 제거했을 때 직전 번역 원문(`translated_source`) 또는 진행 중인 동일 id의 `Closed` 원문과 같으면 `Partial` 미요청. 실제로 늘어나거나 바뀐 경우에는 P3대로 요청하며, `apply_translation_success`의 폐기 조건을 `state.phase == Phase::Closed || seq <= state.last_closed_translated_seq`로 고쳐 다시 열린 뒤 늘어난 `Partial` 결과가 정상 반영되도록 함(다시 닫힌 뒤 도착한 `Partial`은 계속 폐기).
- **(c) 이전 번역 유지**: `state.translation`은 빈 문자열이나 `None`으로 되돌리지 않으며, provider가 공백/빈 문자열을 반환해도 기존 표시 번역을 유지.
- **(d) 기록 원문 일치**: `persist_closed_sentence`가 `s.latest_text` 대신 `TranslateResult.source_text`(번역 요청에 보낸 원문)를 인자로 받아 저장하도록 수정. `rtt-store` 수정은 불필요했음.
- **(e) `rtt-store` 기록 중복 제거 확인**: `crates/rtt-store/src/history.rs`의 `read_daily_file`(245~285행)을 확인한 결과, 같은 날짜 파일 안에서 `(session, id)` 키로 `HashMap`을 유지해 같은 id가 여러 줄 남아 있어도 제자리(`rows[idx] = row`)에서 마지막 줄로 덮어써 중복 제거함. 또한 (a) 수정으로 같은 글자 재닫힘은 기록 파일에 중복 줄 자체를 쓰지 않음.
  - **참고 제안(미수정)**: 현재 중복 제거는 일별 파일 단위(`read_daily_file`)이므로 문장 하나가 로컬 자정(`23:59:59` → `00:00:01`)을 걸쳐 두 날짜 파일에 걸쳐 수정(P7)되면 불러오기 시 두 줄이 남을 수 있음(계약 6.6 "같은 날짜·같은 세션의 마지막 줄"과 일치하므로 현 상태 유지, 필요 시 추후 `load_recent_history`의 다일 병합 단계에서 `(session, id)` 중복 제거 추가 검토 가능).
- **계획서 반영**: `docs/implementation-plan.md` 7.4절 W4 번역 규칙 표의 `P5`, `P7` 두 행만 갱신.

## 3. 합성 95초 시나리오 수정 전·후 비교

- 측정 방법: `cargo test -p rtt-pipeline --test reopen_tests reopen_bench_95s_18_sentences_42_reopens -- --nocapture`
- 시나리오 구성: 18문장, 약 95초, 문장당 "닫힘 → 50~1,300ms(p50 300ms) 뒤 다시 열림 → 닫힘" 총 42회(6문장×3 + 12문장×2). 그중 28회(2/3)는 마침표만 빠졌다가 같은 글자로 재닫힘, 14회(1/3)는 다시 열린 뒤 글자가 늘어나고(2.1초 후 추가 어구) 긴 글자로 재닫힘.

| 항목 | 수정 전 (중간 번역 켬) | 수정 후 (중간 번역 켬) | 수정 전 (중간 번역 끔) | 수정 후 (중간 번역 끔) |
|---|---:|---:|---:|---:|
| Closed 요청 수 | 60 (동일 재닫힘 28) | **32 (동일 재닫힘 0)** | 60 (동일 재닫힘 28) | **32 (동일 재닫힘 0)** |
| Partial 요청 수 | 32 | 32 | 0 | 0 |
| 버려진 Partial 결과 수 (열린 상태 / 닫힌 뒤) | **14** (14 / 0) | **0** (0 / 0) | 0 (0 / 0) | 0 (0 / 0) |
| 화면 번역이 빈 값이 된 횟수 | 0 | **0** | 0 | **0** |

- 비고: 위 95초 시나리오는 매 문장이 시작 `Open` 직후 `Closed` 되어 직전 `last_partial_req_text`가 이미 `stem`이었기 때문에, 구두점만 빠진 재열림의 `Partial` 억제 효과(2회 → 0회)는 `reopen_2_reopened_sentence_skips_punctuation_only_partial_and_applies_grown_partial`에서 별도 검증함.

## 4. 품질 검사 (`.\scripts\check.ps1`) 결과

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
- `cargo test --workspace`: 통과 — **128 passed, 0 failed, 3 ignored**
  - `rtt-app`: 16 passed (13 unit + 3 assembly)
  - `rtt-captions`: 19 passed, 2 ignored (17 unit + 2 fixtures)
  - `rtt-core`: 6 passed
  - `rtt-llm`: 21 passed, 1 ignored (11 unit + 10 integration)
  - `rtt-pipeline`: **29 passed** (`pipeline_tests` 24 + `reopen_tests` 5)
  - `rtt-store`: 9 passed
  - `rtt-testkit`: 10 passed
  - `rtt-ui`: 18 passed
- 마지막 출력: `ALL CHECKS PASSED`
- 런타임 코드(`crates/rtt-pipeline/src/*.rs`, `crates/rtt-store/src/*.rs`) `.unwrap(`, `.expect(`, `panic!(` 검색 결과: **0건**.

## 5. 계약 이탈·못 한 것·열린 질문

- 계약 이탈: 없음 (`rtt-core` 및 다른 crate 무변경, `docs/implementation-plan.md`는 `P5`, `P7` 두 행만 수정).
- 못 한 것: 없음. 실제 방송 실측(`rtt.exe` 실행, LiveCaptions, OpenAI 호출)은 지시 금지 사항이므로 수행하지 않음(미검증).
- 열린 질문: 없음. 다음 지시를 대기합니다.
