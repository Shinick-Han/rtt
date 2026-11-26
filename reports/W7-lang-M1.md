# W7 작업 보고서 — 언어 선택 (LANG) M1: LLM·세션

- 작업자: W7 (`rtt/w7-lang`)
- 작업 폴더: `C:\Users\user\source\RTT\.worktrees\w7`
- 기준 커밋: `9b8ee66` (`main` 병합 후 M1 구현)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w7\target`

## 1. 변경 요약

M1 소유 범위(`crates/rtt-llm`, `crates/rtt-session`, `crates/rtt-testkit`, `reports/W7-lang-M1.md`) 안에서 `docs/lang-plan.md` 4.2(L-1~L-5)와 4.3(S-L1~S-L5) 및 5장 필수 테스트(L-T1~L-T5, S-T1~S-T6)를 구현했습니다. 계약(3장)과 배선(3.4)은 변경하지 않았습니다.

### 변경 파일
- `crates/rtt-llm/src/prompts.rs` (신규): 동적 시스템 프롬프트 빌더 `translate_system_prompt(source, target)` (L-1, L-4) 및 `reply_system_prompt(conversation, gloss)` (L-2, L-4) 구현, 단위 테스트 L-T1~L-T3 추가.
- `crates/rtt-llm/src/lib.rs`: `translate_system_prompt`, `reply_system_prompt` 공개 re-export.
- `crates/rtt-llm/src/client.rs`: `build_translate_body`, `build_reply_body`가 요청의 언어 필드(`source`, `target`, `conversation`, `gloss`)로 동적 시스템 프롬프트를 생성하도록 변경. `OpenAiClient::suggest`에서 `glossed = req.conversation != Some(req.gloss)`를 계산해 `parse_reply(&accumulated, glossed)` 호출.
- `crates/rtt-llm/src/parse.rs`: `parse_reply(raw: &str, glossed: bool) -> Option<ReplySet>` (L-3) 구현. `glossed = true`(8줄 형식, `Some`)와 `glossed = false`(4줄 형식, `None`) 모두 공통 라벨 제거 규칙 적용, 답변 0개면 `None`. L-T4 단위 테스트(7개) 구성.
- `crates/rtt-llm/tests/llm_tests.rs`: mock HTTP 서버 테스트 L-T5(`l_t5_requests_use_dynamic_system_prompts_for_requested_languages`) 및 `#[ignore]` 실호출 검증 테스트 L-5(`l_5_live_multilang_verification`, 합성 문장 6회) 추가.
- `crates/rtt-llm/README.md`: `parse_reply(raw, glossed)` 및 동적 프롬프트 함수 설명 갱신.
- `crates/rtt-session/src/controller.rs`:
  - **S-L5**: `SessionController::new` 시작 시 `gate.set_target_language(cfg.target_language)` 호출 및 초기 언어 상태 스냅샷 저장.
  - **S-L1**: `SetTarget(lang)` 처리 — `gate.set_target_language(lang)`, `update_tui_config_key(data_dir, "target_language", ...)`, `SessionUpdate::Languages` 방출.
  - **S-L2**: `SetCaptionLocale(locale)` 처리 — `installed_caption_locales`에 없으면 `SessionUpdate::Error("<label> 음성 언어팩이 이 PC에 없습니다")`만 반환하고 게이트 미접근; 있으면 `gate.request_caption_locale(locale)` 호출 후 `Languages` 방출.
  - **S-L3**: `poll_mic_captions_state`와 같은 폴링 시점에 `poll_language_state` 호출, `caption_locale_state` 또는 `target_language`가 바뀔 때만 `Languages` 1회 방출. `CaptionLocaleState::Applying` 동안 `wants_tick() == true`.
  - **S-L4**: `on_ui_update` 및 `flush_pending_tap`에서 `TranscriptLine.lang`을 `LogEntry.lang`에서 복사.
- `crates/rtt-session/tests/lang_tests.rs` (신규): S-T1~S-T6(6개) 통합 테스트 추가.
- `crates/rtt-testkit/src/llm.rs`: `default_reply_action`이 `conversation == Some(gloss)`일 때 해설 없는 4줄(`target_gloss: None`, `gloss: None`) 응답도 생성하도록 업데이트.

### 문자열/시그니처가 바뀐 기존 테스트 수정 내역
- `crates/rtt-llm/tests/llm_tests.rs`:
  - `a2_1_translate_success_and_context_body_shape`: 시스템 프롬프트 기대값을 정적 `TRANSLATE_SYSTEM_PROMPT`에서 `translate_system_prompt(Some(Lang::En), Lang::Ko)`로 변경.
  - `a2_2_sse_streaming_mid_line_mid_utf8_usage_and_done`: 시스템 프롬프트 기대값을 정적 `REPLY_SYSTEM_PROMPT`에서 `reply_system_prompt(Some(Lang::En), Lang::Ko)`로 변경.
  - `t2_5_prompts_are_non_empty_and_well_formed`: `parse_reply(sample)` → `parse_reply(sample, true)` (L-3 시그니처 반영).
- `crates/rtt-llm/src/parse.rs`:
  - 기존 4개 파서 테스트를 `parse_reply(raw, true)` 호출로 이전하고 `l_t4_` 접두사로 정리(`l_t4_parse_reply_glossed_*`), 해설 없는 형식 테스트 3개(`l_t4_parse_reply_unglossed_*`) 추가.

## 2. 규칙 ↔ 테스트 표

| 규칙 | 구현 위치 | 테스트 ID | 테스트 함수 | 결과 |
| --- | --- | --- | --- | --- |
| L-1 번역 프롬프트 | `crates/rtt-llm/src/prompts.rs` (`translate_system_prompt`) | L-T1, L-T2 | `prompts::tests::l_t1_en_to_ko_translate_prompt_retains_all_original_instructions`, `prompts::tests::l_t2_translate_prompt_handles_ja_ko_none_source_and_non_korean_target` | 통과 |
| L-2 답변 프롬프트 | `crates/rtt-llm/src/prompts.rs` (`reply_system_prompt`) | L-T3 | `prompts::tests::l_t3_reply_prompt_supports_glossed_unglossed_and_unknown_conversation` | 통과 |
| L-3 답변 파서 | `crates/rtt-llm/src/parse.rs` (`parse_reply(raw, glossed)`) | L-T4 | `parse::tests::l_t4_parse_reply_glossed_*` (4개), `parse::tests::l_t4_parse_reply_unglossed_*` (3개) | 통과 |
| L-4 en→ko 지시 유지 | `crates/rtt-llm/src/prompts.rs` | L-T1, L-T3 | `l_t1_en_to_ko_translate_prompt_retains_all_original_instructions`, `l_t3_reply_prompt_supports_glossed_unglossed_and_unknown_conversation` | 통과 |
| L-1~L-3 요청 배선 | `crates/rtt-llm/src/client.rs` | L-T5 | `llm_tests::l_t5_requests_use_dynamic_system_prompts_for_requested_languages` | 통과 |
| L-5 실제 OpenAI 호출 (≤8회) | `crates/rtt-llm/tests/llm_tests.rs` | L-5 | `llm_tests::l_5_live_multilang_verification` (6회, `#[ignore]`) | 통과 |
| S-L1 `SetTarget` | `crates/rtt-session/src/controller.rs` (`set_target_language`) | S-T1 | `lang_tests::s_t1_set_target_updates_gate_persists_tui_json_preserving_unknown_keys_and_emits_languages` | 통과 |
| S-L2 `SetCaptionLocale` | `crates/rtt-session/src/controller.rs` (`set_caption_locale`) | S-T2 | `lang_tests::s_t2_set_caption_locale_requests_installed_and_rejects_uninstalled_with_error_only` | 통과 |
| S-L3 상태 폴링 | `crates/rtt-session/src/controller.rs` (`poll_mic_captions_state`, `poll_language_state`, `wants_tick`) | S-T3 | `lang_tests::s_t3_caption_locale_state_polling_emits_languages_only_on_change_and_ticks_while_applying` | 통과 |
| S-L4 `TranscriptLine.lang` 복사 | `crates/rtt-session/src/controller.rs` (`on_ui_update`, `flush_pending_tap`) | S-T4 | `lang_tests::s_t4_transcript_line_copies_log_entry_lang_and_startup_applies_target_language` | 통과 |
| S-L5 시작 시 target 적용 | `crates/rtt-session/src/controller.rs` (`SessionController::new`) | S-T4 | `lang_tests::s_t4_transcript_line_copies_log_entry_lang_and_startup_applies_target_language` | 통과 |
| 3.3 `tui.json` `target_language` | `crates/rtt-session/src/config.rs` (`parse_target_language`) | S-T5 | `lang_tests::s_t5_tui_config_target_language_missing_invalid_and_valid` | 통과 |
| 3.2 `snapshot()`에 `Languages` | `crates/rtt-session/src/controller.rs` (`snapshot`) | S-T6 | `lang_tests::s_t6_snapshot_includes_languages_update` | 통과 |

## 3. 렌더된 프롬프트 전문

### 3.1 en → ko 번역 프롬프트 (`translate_system_prompt(Some(Lang::En), Lang::Ko)`)

```text
You are a simultaneous interpreter for a casual voice chat between streamers and friends (games, tech, YouTube, everyday talk). The speech is in English. Translate the sentence enclosed in 🔤 into natural spoken Korean within a single line. The input is live speech-to-text, so it may be cut off or contain recognition errors: translate what is there, do not complete or explain it. Use casual 반말 consistently. Keep product names, game titles and technical terms in their original form. Output only the translation and REMOVE all 🔤.
```

### 3.2 en → ko 답변 프롬프트 (`reply_system_prompt(Some(Lang::En), Lang::Ko)`)

```text
You help a Korean speaker join a casual voice chat held in English on Discord (streamers and friends talking). You receive the most recent transcript lines, oldest first. They come from live speech-to-text, so lines may be cut off, overlap each other or contain recognition errors.
Find the LAST SENTENCE that was said: the final complete thought in the transcript. If the final line is only a short cut-off fragment, use the last complete sentence instead, merged with the fragment when the fragment continues it. Write replies to that sentence only. Use earlier lines only to understand what it means. Do not reply to older topics.
Output exactly these 8 lines and nothing else, following this template:
▶ <the last sentence in English, lightly cleaned up>
<its Korean translation>
<reply 1: a natural, casual sentence in English I could say right now>
<Korean translation of reply 1>
<reply 2 in English>
<Korean translation of reply 2>
<reply 3 in English>
<Korean translation of reply 3>
For the Korean translations: Use casual 반말 consistently. Always give 3 different replies. Never write labels such as 'Line 1:' or 'Reply 1:', numbering, headings or intro text. Never invent facts that are not in the transcript. If nothing intelligible was said, say so in one Korean line instead.
```

### 3.3 ko → ko 답변 프롬프트 (`reply_system_prompt(Some(Lang::Ko), Lang::Ko)`)

```text
You help a Korean speaker join a casual voice chat held in Korean on Discord (streamers and friends talking). You receive the most recent transcript lines, oldest first. They come from live speech-to-text, so lines may be cut off, overlap each other or contain recognition errors.
Find the LAST SENTENCE that was said: the final complete thought in the transcript. If the final line is only a short cut-off fragment, use the last complete sentence instead, merged with the fragment when the fragment continues it. Write replies to that sentence only. Use earlier lines only to understand what it means. Do not reply to older topics.
Output exactly these 4 lines and nothing else, following this template:
▶ <the last sentence in Korean, lightly cleaned up>
<reply 1: a natural, casual sentence in Korean I could say right now>
<reply 2 in Korean>
<reply 3 in Korean>
Use casual 반말 consistently. Always give 3 different replies. Never write labels such as 'Line 1:' or 'Reply 1:', numbering, headings or intro text. Never invent facts that are not in the transcript. If nothing intelligible was said, say so in one Korean line instead.
```

## 4. 실제 OpenAI 호출 검증 (L-5)

- 모델: `gpt-5.4-mini` (기본 `Config::default()`)
- 호출 횟수: **6회** (한도 8회 이내), 모든 입력은 직접 지은 합성 문장만 사용. API 키는 출력/기록하지 않음.
- 총 추정 비용 (`PriceTable::with_defaults().cost_usd` 기준): **$0.001708**

| # | 종류 / 언어 | 입력 | 출력 요약 / 파싱 | 토큰 (in / cached / out) | 지연 | 추정 비용 (USD) |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | translate `en → ko` | `"Wait, did the server just crash right before the boss died?"` | `"잠깐, 보스 죽기 직전에 서버가 그냥 터진 거야?"` | 136 / 0 / 21 | 1563 ms | $0.000197 |
| 2 | translate `ja → ko` | `"あ、ちょっと待って、マイクミュートになってたかも。"` | `"아, 잠깐만, 마이크 뮤트돼 있었을지도."` | 142 / 0 / 20 | 1564 ms | $0.000197 |
| 3 | translate `None → en` | `"오늘 저녁에 한 판 더 돌릴래?"` | `"Wanna run one more round tonight?"` | 122 / 0 / 11 | 1894 ms | $0.000141 |
| 4 | translate `en → ja` | `"I'll be right back, just grabbing some water."` | `"すぐ戻るね、水取ってくる。"` | 127 / 0 / 14 | 581 ms | $0.000158 |
| 5 | reply `en / ko` (8줄 해설) | `["That boss fight took forever.", "Are we queuing one more match before calling it a night?"]` | 파싱 성공: 답변 3개, `target_gloss: Some`, 모든 `gloss: Some` | 316 / 0 / 81 | 1195 ms | $0.000602 |
| 6 | reply `ko / ko` (4줄 무해설) | `["방금 판 진짜 아슬아슬했다.", "한 판만 더 돌리고 잘래?"]` | 파싱 성공: 답변 3개, `target_gloss: None`, 모든 `gloss: None` | 283 / 0 / 45 | 968 ms | $0.000415 |

### 호출 5 (`reply en / ko`) 원문 출력
```text
▶ Are we queuing one more match before calling it a night?
오늘 밤 끝내기 전에 한 판 더 돌릴까?
Yeah, I’m down for one more.
응, 나 한 판 더 괜찮아.
Sure, one more sounds good.
응, 한 판 더 좋다.
I’m in if everyone else is.
다들 하면 나도 할게.
```

### 호출 6 (`reply ko / ko`) 원문 출력
```text
▶ 한 판만 더 돌리고 잘래?
응 나도 한 판만 더 하고 잘게
오케이 그럼 한 판만 더 하자
좋아, 마지막 판만 하고 자자
```

## 5. 실행한 명령과 결과

1. `cargo fmt && .\scripts\check.ps1`
   - `cargo fmt --check`: 통과
   - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
   - `cargo test --workspace`: **382 passed, 0 failed, 10 ignored** (`ALL CHECKS PASSED`)
2. `$env:RTT_LIVE_TEST='1'; cargo test -p rtt-llm --test llm_tests l_5_live_multilang_verification -- --ignored --nocapture`
   - 결과: **1 passed, 0 failed** (합성 문장 6회 호출, 총 추정 비용 $0.001708)

## 6. 의존성 변화

- 없음 (`Cargo.toml`, `Cargo.lock` 변경 없음).

## 7. 미검증 항목

- **실제 Live Captions 등록부 읽기/쓰기·재시작·파이프라인 언어 분기**: W9 소유 범위(`rtt-captions`, `rtt-runtime`, `rtt-pipeline`)로 M1에서 미검증(가짜 `FakeEngineGate`로 세션 동작만 검증).
- **TUI F10 언어 패널, 상태 줄 언어 표시, CLI `--to`/`--from`**: W6 소유 범위(`rtt-tui`)로 M1에서 미검증.
- **실제 OpenAI 호출 미포함 언어 조합**: L-5는 한도(8회) 내에서 대표 6개 조합(`en→ko`, `ja→ko`, `None→en`, `en→ja`, `en/ko` 8줄, `ko/ko` 4줄)만 실호출했으며, 나머지 11개 `Lang` 값의 실모델 응답 품질은 미검증(프롬프트 생성 규칙은 모든 `Lang` 공통 경로 사용).
- **장시간/실장치 통합 확인**: 실제 오디오 장치·실제 Live Captions 창 연동은 M2 병합 후 검증 대상.
