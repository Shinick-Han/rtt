# W2 Report — 작은 정리 (tidy: T-1, T-2, T-3)

- 기준 브랜치/커밋: `main` (`3660941`)
- 작업 브랜치/worktree: `rtt/w2-tidy` (`C:\Users\user\source\RTT\.worktrees\td2`)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\td2\target`

## 1. 커밋 해시 및 지점별 diff 요약

| 단계 | 커밋 | 메시지 | 변경 요약 |
|---|---|---|---|
| T-1 | `9d892bd` | `w2: share the same-language alert helper` | 2 files changed, 27 insertions(+), 27 deletions(-) |
| T-2 | `6b28636` | `w2: build the pipeline engine in one place` | 1 file changed, 34 insertions(+), 37 deletions(-) |
| T-3 | `ee11c02` | `w2: drop or narrow dead_code allows` | 12 files changed, 7 insertions(+), 30 deletions(-) |

전체 diff (`main..ee11c02`): `15 files changed, 68 insertions(+), 94 deletions(-)` (모든 파일이 `docs/tidy-plan.md` 4장 W2 소유 범위 내).

### T-1: "같은 언어" 경고를 한 곳으로 (`9d892bd`)
- `crates/rtt-tui/src/state/mod.rs`:
  - `const SAME_LANGUAGE_ALERT_TEXT: &str = "Caption language and target language are the same, so nothing is translated";` 상수 추가.
  - `impl TuiState`에 `pub(crate) fn refresh_same_language_alert(&mut self, prev_same: bool) -> bool` helper 추가.
  - `apply_mode_update`에서 중복 블록을 `if self.refresh_same_language_alert(prev_same) { changed = true; }`로 치환.
- `crates/rtt-tui/src/screens/live/mod.rs`:
  - `apply_languages_update`의 `CaptionLocaleState::Set(_)` 갈래를 `if self.refresh_same_language_alert(prev_same) { changed = true; }`로 치환. `Applying`/`Unknown` 갈래는 그대로 유지.

### T-2: `PipelineEngine` 생성 체인을 한 곳으로 (`6b28636`)
- `crates/rtt-pipeline/src/runtime.rs`:
  - private `fn build_engine(deps: PipelineDeps, translation_switch: TranslationSwitch, speaker_attribution: Option<SpeakerAttribution>, shared_prices: SharedPriceTable) -> PipelineEngine` 추가 (`start()` 미호출, `.with_*` 7개 및 `speaker_attribution` 순서·인자 동일).
  - `spawn_pipeline_with_prices`와 `PipelineDriver::new_with_prices`가 모두 `build_engine`을 호출하도록 변경(`new_with_prices`는 호출 전에 `translator`, `reply_suggester`, `note_taker`를 `Arc::clone`으로 분리).

### T-3: `#[allow(dead_code)]` 네 곳 정리 (`ee11c02`)
- **a (`ModMatch::None` 제거)**:
  - `crates/rtt-tui/src/keymap.rs`: `ModMatch::None` variant 및 `#[allow(dead_code)]`, `ModMatch::matches`의 `Self::None` 갈래, `KeyMatch::to_hit_target`의 `ModMatch::None |` 패턴 제거.
  - `crates/rtt-tui/src/state/tests.rs`(:1559), `crates/rtt-tui/src/screens/settings/tests.rs`(:594): `ModMatch::None |` 패턴 제거.
- **b (`RenderCtx.now` 제거)**:
  - `crates/rtt-tui/src/chrome/ctx.rs`: `now: Instant` 필드, 위 주석, `#[allow(dead_code)]`, 미사용 `use std::time::Instant;` 제거 및 struct doc 주석 정리.
  - `RenderCtx` 생성 7곳(`onboarding.rs`, `chrome/mod.rs` 2곳, `screens/range_summary.rs`, `screens/settings/render.rs`, `screens/player/tests.rs`, `screens/sessions/tests.rs`)에서 `now: Instant::now(),` 제거.
  - 미사용이 된 `use std::time::Instant;` import 제거(`chrome/mod.rs`, `screens/settings/render.rs`).
- **c (`on_request_summary`)**:
  - `crates/rtt-pipeline/src/notes.rs`(:942): `#[cfg_attr(not(test), allow(dead_code))]` → `#[cfg(test)]`.
- **d (`RevealStrategy::Restore`)**:
  - `crates/rtt-captions/src/mic_menu.rs`(:65): variant 유지, `#[allow(dead_code)]` → `#[cfg_attr(not(test), allow(dead_code))]`로 축소 및 한 줄 doc 주석 추가.
- 작업 후 `git grep -n "dead_code" crates/` 결과: `crates/rtt-captions/src/mic_menu.rs:66` 1곳만 잔존.

## 2. 테스트 이름 목록 비교

- 측정 방법: 작업 전(`3660941`)과 T-3 완료 후(`ee11c02`) 각각 `cargo test --workspace -q -- --list` 출력에서 `: test$` 줄을 추출·정렬해 `Compare-Object`로 비교.
- 기준(`main` `3660941`): **868개**
- 작업 후(`ee11c02`): **868개**
- 차이: **0건** (추가·삭제·이름 변경 없음; 테스트 기대값 무변경).

## 3. 검증 및 `scripts/check.ps1` 결과

- `pwsh -NoProfile -File scripts\check.ps1`: **ALL CHECKS PASSED** (종료 코드 0)
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0건)
  - `cargo test --workspace`: 통과 (**851 passed; 0 failed; 17 ignored**, 총 868개; 기존 `#[ignore]` 테스트 포함)
  - `node scripts/sync-version.mjs --check`: 통과 (`0.11.0`)
  - `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 167 files`)
  - `node scripts/check-deps.mjs`: 통과
- `cargo check --workspace --all-targets`: 통과 (종료 코드 0, 경고 **0건**)
- `cargo check --workspace --lib --bins`: 통과 (종료 코드 0, 경고 **0건**)
- 실제 장치, Live Captions, LLM, 노트 CLI 호출 및 창 띄우기: **0회**.

## 4. 추가한 의존성과 근거

- 없음 (`Cargo.toml`, `Cargo.lock` 무변경).

## 5. 미검증 항목

- **미검증**: 실제 Windows `LiveCaptions.exe` UIA, 오디오 장치, LLM API, 외부 노트 CLI 연동 및 릴리스 빌드/`check-imports`/`npm-smoke` (본 작업 범위 밖이며 `docs/tidy-plan.md` 3장 금지 항목 및 5장 오케스트레이터 검증 대상).
