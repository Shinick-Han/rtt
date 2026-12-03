# W2-m4-pipe: `rtt-pipeline` 발화 구간 연동 · `A3` 동일언어 번역 생략 · STT 비용 합산

```text
Goal: Wire `SentenceUpdate.speech_window` into speaker attribution & M3 diarization, add `lang_skip::should_skip_same_language` (`A3`) to skip LLM translation for target-language utterances in streaming STT mode while keeping history/notes/diarization intact, and add `CostMeter::record_direct_usd` for `CaptionEvent::AudioBilled`.
Size: core about 110 lines; stop and report if production code passes 330 lines
Don't: touch any crate outside `crates/rtt-pipeline/**`; change behavior when `config.stt_backend == SttBackend::LiveCaptions`; break any existing `rtt-pipeline` test; add Hangul without `// hangul-ok:`
Done when: `cargo fmt --check`, `cargo clippy -p rtt-pipeline --all-targets -- -D warnings`, `cargo test -p rtt-pipeline`, and `node scripts/check-hangul.mjs` all pass
Objections: one section in `reports/W2-m4-pipe.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w3`, Branch: `feat/m4-pipe`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조 문서: `docs/m4-stt-plan.md`, `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-pipeline/src/cost.rs`, `docs/tasks/COMMON.md`.
- 커밋 author email은 `61560116+Shinick-Han@users.noreply.github.com`을 사용한다.
- `scripts/check-hangul.mjs`: 테스트 내 한국어 문자열 줄마다 `// hangul-ok: M4 same-language skip test` 주석을 단다.

## 1. 소유 경로
- `crates/rtt-pipeline/**`
- `reports/W2-m4-pipe.md`

## 2. 구현 사양

### 2.1 `crates/rtt-pipeline/src/lang_skip.rs` (신규)
- `pub fn should_skip_same_language(text: &str, detected_lang: Option<&str>, target: Lang) -> bool`:
  - `has_hangul_ko(text)`: 한글 음절(`'가'..='힣'`) `>= 2`개.
  - `has_long_latin_run(text)`: ASCII 라틴 문자가 포함된 토큰(`word.chars().any(|c| c.is_ascii_alphabetic())`, 한글/가나/한자/키릴 미포함)이 연속으로 `>= 8`개 이상 나타나면 `true` (한 턴에 긴 영어 문장과 한국어가 함께 묶인 경우 번역 누락 방지).
  - `has_kana(text)`: 히라가나(`'\u{3040}'..='\u{309F}'`) 또는 가타카나(`'\u{30A0}'..='\u{30FF}'`) `>= 2`개.
  - `has_han(text)`: CJK 통합 한자(`'\u{4E00}'..='\u{9FFF}'`) `>= 2`개.
  - `has_cyrillic(text)`: 키릴 문자(`'\u{0400}'..='\u{04FF}'`) `>= 2`개.
  - `detected_matches_target(code: &str, target: Lang) -> bool`: 소문자/앞 2글자 기준 (`"ko"` ↔ `Ko`, `"en"` ↔ `En`, `"ja"` ↔ `Ja`, `"zh"` ↔ `ZhHans | ZhHant`, `"fr"` ↔ `Fr`, `"de"` ↔ `De`, `"es"` ↔ `Es`, `"pt"` ↔ `Pt`, `"it"` ↔ `It`, `"da"` ↔ `Da`, `"vi"` ↔ `Vi`, `"id"` ↔ `Id`, `"ru"` ↔ `Ru`).
  - 판정:
    - `Lang::Ko`: `(detected_lang.is_some_and(|c| detected_matches_target(c, Lang::Ko)) || has_hangul_ko(text)) && !has_long_latin_run(text)`
    - `Lang::Ja`: `(detected_lang.is_some_and(|c| detected_matches_target(c, Lang::Ja)) || has_kana(text)) && !has_long_latin_run(text)`
    - `Lang::ZhHans | Lang::ZhHant`: `(detected_lang.is_some_and(|c| detected_matches_target(c, target)) || (has_han(text) && !has_hangul_ko(text) && !has_kana(text))) && !has_long_latin_run(text)`
    - `Lang::Ru`: `(detected_lang.is_some_and(|c| detected_matches_target(c, Lang::Ru)) || has_cyrillic(text)) && !has_long_latin_run(text)`
    - 라틴 문자권(`En`, `Fr`, `De`, `Es`, `Pt`, `It`, `Da`, `Vi`, `Id`): `detected_lang.is_some_and(|c| detected_matches_target(c, target))` (서버가 명시적 언어를 준 경우에만 생략, 스크립트 단독 추측 금지).

### 2.2 `crates/rtt-pipeline/src/cost.rs`
- `pub fn record_direct_usd(&mut self, usd: f64, now: Timestamp) -> Option<(String, f64)>`:
  - `check_rollover(now)` 호출 후, `usd.is_finite() && usd > 0.0`일 때 `session_usd += usd`, `today_usd += usd`, `recent.push_back((now, usd))`, `dirty = true`, `prune_recent(now)` 수행.

### 2.3 `crates/rtt-pipeline/src/engine.rs`
1. `SentenceState`에 `speech_window: Option<(Timestamp, Timestamp)>` 및 `detected_lang: Option<String>` 필드 추가 (`SentenceUpdate` 수신 시 `Some`이면 갱신).
2. **발화 구간 우선 사용 (`speech_window`)**:
   - `evaluate_speaker_for_sentence`와 `maybe_dispatch_embedding`에서 `state.speech_window`가 `Some((from, to))`이고 `to > from`이면 `attribution_window(first_at, last_growth_at, &attr.params)` 대신 `(from, to)`를 직접 사용!
   - `None`일 때는 기존 `attribution_window(...)` 100% 그대로 유지.
3. **`A3` 동일언어 번역 생략**:
   - `should_skip_same_language_sentence(&self, state: &SentenceState) -> bool`:
     - `self.config.stt_backend.is_streaming()`이 `true`일 때만 활성 (`LiveCaptions`에서는 항상 `false` — 기존 동작 무변화).
     - `let target = self.languages.current().target;`
     - `lang_skip::should_skip_same_language(&state.latest_text, state.detected_lang.as_deref(), target)` 반환.
   - 문장 수신 처리에서 기존 `should_skip_translation_for_speaker(speaker)`와 나란히 `|| should_skip_same_language_sentence(state)`로 체크해 기존 `handle_skipped_me_sentence` 경로를 그대로 재사용(필요 시 이름만 중립적으로 유지/공유):
     - 번역 요청·partial 번역 생략, `EntryState::Done`, `translation: None`, `completed_without_translation = true`, 히스토리 저장(`""`), 실시간 노트 및 M3 화자 임베딩 정상 실행!
4. **`CaptionEvent::AudioBilled { audio_ms: _, usd_micros }`**:
   - `usd = usd_micros as f64 / 1_000_000.0` → `self.cost_meter.record_direct_usd(usd, now)` 호출, rollover 발생 시 기존 방식대로 `usage.json` 저장, `self.emit_stats()`로 `Today $...` UI 갱신.

### 2.4 단위/통합 테스트 (`crates/rtt-pipeline/tests/m4_stt_pipeline_tests.rs`)
1. `lang_skip` 단위 테스트: 순수 한국어, 한영 개발 문장(`"이번 PR에서 WASAPI loopback fix 했어요"` → `true`), 순수 영어(`false`), 한 턴 내 긴 영어+한국어 병합(`false`), 일본어·러시아어, 라틴권 `detected_lang = Some("en")` vs `None`.
2. `stt_backend = OpenAi` + `target = Ko`:
   - 한국어 문장 Closed → 번역 LLM 호출 0회, `EntryState::Done`, `translation: None`, 히스토리 및 노트 기록, M3 화자 임베딩 요청 정상 발생.
   - 영어 문장 Closed → 번역 LLM 호출 1회 정상 번역.
   - `stt_backend = LiveCaptions`일 때는 같은 한국어 문장도 기존처럼 번역 호출(하위 호환 유지).
3. `speech_window: Some((t0, t1))` 전달 시 `Me/Them` 활동 판정과 M3 `system_pcm_16k(from, to, ...)`가 `attribution_window` 지연 보정 없이 정확히 `(t0, t1)` 구간을 조회함을 검증.
4. `CaptionEvent::AudioBilled { audio_ms: 30_000, usd_micros: 1500 }` → `StatsSnapshot.today_usd` 및 `session_usd`에 `$0.0015` 반영 검증.

## 3. 완료 보고 (`reports/W2-m4-pipe.md`)
1. 첫 줄 완료 여부 + 커밋 해시
2. `Core: estimated 110, actual M. Added: code X lines, tests Y lines.`
3. Added guards 표, Left out 목록, Objections(있으면)
4. 검증 결과: `cargo fmt --check`, `cargo clippy -p rtt-pipeline --all-targets -- -D warnings`, `cargo test -p rtt-pipeline`, `node scripts/check-hangul.mjs`.
5. `stackbite-room report --state completed --message-file <요약파일>` 전송.
