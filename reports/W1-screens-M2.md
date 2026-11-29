# W1 보고서 — 화면 구조 개편 마무리 M2 (SCREENS-M2)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- Branch: `rtt/w1-screens`
- Base: `main` (`8f042a3`, W1·W2·W3 M1 모두 병합 커밋)
- Code commits:
  - `9dddfe9` — `w1: remove legacy border hints and switch internal callers to RenderCtx`
  - `12c98fd` — `w1: move screen-owned TuiState methods into screen modules`
  - `8ce5069` — `w1: add keymap_invariants I-1, I-2, I-3 across all contexts`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`

---

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료 (`docs/screens-plan.md` 5.3 M2 및 오케스트레이터 지시 전체)

1. **남은 옛 조각 표·호환 필드 제거 및 내부 호출자 `RenderCtx` 전환 (`9dddfe9`, 5.3 M2)**:
   - `crates/rtt-tui/src/chrome/hints.rs`에서 임시 폴백 `legacy_border_hint_candidates`(158줄)를 완전히 제거.
   - `BorderHintState`에서 M0 호환 필드(`display_mode`, `reply_open`, `reply_generating`, `rename_active`, `explorer_open`)를 제거하고 실제 사용 필드 4개(`context`, `active_tab`, `lang_panel_open`, `settings_subview_open`)만 유지. 테스트용 생성자 `#[cfg(test)] BorderHintState::for_context(context, active_tab)`를 추가하고 W2의 `screens/sessions/tests.rs`·`screens/player/tests.rs`가 이 도우미만 쓰도록 조정(단언 내용 무변경).
   - `crates/rtt-tui/src/chrome/mod.rs`가 W3의 `pub(crate) render_settings_tab_with_ctx`(+ `SettingsTabView`, `RenderCtx`)를 호출하도록 전환.
   - `crates/rtt-tui/src/onboarding.rs`가 W3의 `pub(crate) render_model_picker_with_ctx`(+ `RenderCtx`)를 호출하도록 전환.
   - 공개 어댑터 `render_settings_tab_content`와 `render_model_picker` 및 `lib.rs` P-1 시그니처는 그대로 유지.
   - `crates/rtt-tui/src/keymap.rs`에서 불필요해진 `#[allow(dead_code)]` 3개 제거.
2. **`state/mod.rs` 1,500줄 이하 분할 및 `apply_settings_update` 분할 (`12c98fd`, 9장 5항 & 10장 D-4)**:
   - M1 병합 시점 `state/mod.rs`가 2,249줄(테스트 제외)이었던 것을 화면별 소유 `impl TuiState` 메서드로 분배(`screens/live/mod.rs`, `screens/settings/mod.rs`, `screens/sessions/mod.rs`, `screens/player/mod.rs`)하여 **`state/mod.rs` 1,252줄**로 축소(외부 공개 시그니처·동작 무변경).
   - `apply_settings_update`(231줄)를 `screens/settings/mod.rs`로 옮기면서 `apply_settings_models`, `apply_settings_probed`, `apply_settings_failed`, `apply_settings_destinations`, `apply_settings_review_dbs`로 분할하여 개편 대상 모듈 전체에서 150줄 초과 함수 **0개** 달성.
3. **전 컨텍스트 키맵 불변식 테스트 `keymap_invariants` 추가 (`8ce5069`, 5.3 M2)**:
   - `crates/rtt-tui/src/state/tests.rs`에 `mod keymap_invariants` 추가(기존 화면별 불변식 테스트 3건 유지 + 전 컨텍스트 17개 검증 3건 추가):
     - **I-1 (`i1_all_hint_items_exist_in_context_bindings`)**: 컴파일 타임 전수 검사 가드(`assert_context_listed`)와 함께 17개 `KeyContext`의 좁은/넓은(`40`, `120`) `hint_candidates` 및 Live 5개 컨텍스트의 `frameless_hint_candidates`의 모든 `Full`/`KeyOnly` 항목이 `keymap::find_binding(ctx, id)`에 존재하는지 검증.
     - **I-2 (`i2_no_duplicate_or_overlapping_key_matches_within_context`)**: 17개 컨텍스트 각 표 안에서 `BindingId` 중복, 동일 `KeyMatch` 중복, 모디파이어 겹침/가림(shadowing)이 없고, `inherits_global()` 컨텍스트가 `Global` 바인딩과 충돌하지 않음을 검증.
     - **I-3 (`i3_clickable_hints_resolve_to_same_binding_in_active_state`)**: `Global`을 제외한 16개 화면 컨텍스트 각각에 대해 실제 `TuiState`를 구성하고 `state.active_key_context() == ctx` 확인 후, 모든 클릭 가능한 안내 줄 조각(`Full`/`KeyOnly`, wide/narrow + frameless)의 `click_target()`으로 합성한 `KeyEvent`가 실제 분배 체인(`dispatch_lookup`)에서 동일한 `BindingId`를 돌려주는지 검증.

### 미완료 / 미검증 항목
- 실제 장치·라이브 캡션·LLM·노트 CLI 호출 및 설치본 수동 확인: **미검증** (지시서 금지 / 오케스트레이터 몫).
- M2 이후 `repo-atlas` 재실행 및 `docs/atlas-review.md` 전후 표 갱신: **미검증** (11장 오케스트레이터 확인 몫).

---

## 2. `check.ps1` 실행 결과

실행 전 `git merge main` 완료(`8f042a3`, fast-forward).

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 0.21s
==> cargo test --workspace
    Total: 589 passed, 0 failed, 17 ignored
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.7.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 152 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

- `cargo build --release -p rtt-tui`: **통과** (`Finished release profile [optimized] target(s) in 49.40s`, exit 0).

---

## 3. 인수 기준별 통과 여부와 측정값

### 3.1 수용 기준 요약 (`docs/screens-plan.md` 9장)

| 기준 | 결과 | 측정값 / 근거 |
|---|---|---|
| 9.1 `scripts\check.ps1` 통과 | **통과** | fmt 0 diff, clippy `-D warnings` 0 warnings, `cargo test --workspace` **589 passed, 0 failed, 17 ignored** (M1 병합 586 + `keymap_invariants` 3건), `sync-version` `0.7.0`, `check-hangul` 152 files clean, `check-deps` 4 deps OK |
| 9.2 캡처·통합 테스트 무변경 | **통과** | `git diff main -- reports/*-captures.md crates/rtt-tui/tests` 출력 0줄 |
| 9.3 `cargo build --release -p rtt-tui` 통과 | **통과** | exit 0 (`49.40s`) |
| 9.4 M2 소유 범위 준수 | **통과** | `git diff --stat main` 변경 파일 14개 전부 `crates/rtt-tui/src/**` + 본 보고서 `reports/W1-screens-M2.md` |
| 9.5 레거시 파일 부재 / 1,500줄 제한 / `" Summary"` 단일 정의 | **통과** | 아래 3.2~3.5 상세 측정값 참고 (`render.rs`·`state.rs`·`settings_ui.rs` 없음, 제품 파일 최대 `state/mod.rs` 1,252줄, `" Summary"` 바인딩 정의 1곳) |

### 3.2 `crates/rtt-tui/src` 파일별 줄 수 (테스트 제외)

측정 방법: Python 스크립트로 `crates/rtt-tui/src/**/*.rs` 전체를 순회하여 전용 테스트 파일(`tests.rs`) 및 인라인 `#[cfg(test)] mod ... { ... }` 블록을 제외한 줄 수를 집계. (`#[cfg(test)] mod tests;` 2줄 선언은 포함.)

#### 제품 모듈 (`#[cfg(not(test))]` 포함 일반 모듈)

| 파일 (`crates/rtt-tui/src/...`) | 테스트 제외 줄 수 | 전체 줄 수 |
|---|---:|---:|
| `state/mod.rs` | 1,252 | 1,252 |
| `screens/settings/keys.rs` | 1,117 | 1,117 |
| `screens/settings/render.rs` | 1,040 | 1,040 |
| `runner.rs` | 1,014 | 1,061 |
| `onboarding.rs` | 972 | 972 |
| `screens/settings/model_picker.rs` | 860 | 860 |
| `screens/live/keys.rs` | 833 | 833 |
| `screens/live/mod.rs` | 758 | 758 |
| `explorer.rs` | 649 | 849 |
| `chrome/mod.rs` | 620 | 620 |
| `screens/sessions/keys.rs` | 604 | 604 |
| `screens/settings/mod.rs` | 585 | 585 |
| `screens/settings/key_input.rs` | 547 | 547 |
| `screens/live/render.rs` | 508 | 508 |
| `chrome/status_bar.rs` | 491 | 491 |
| `screens/settings/review_db_picker.rs` | 418 | 418 |
| `screens/player/render.rs` | 414 | 414 |
| `keymap.rs` | 411 | 411 |
| `chrome/hints.rs` | 399 | 409 |
| `screens/live/notes.rs` | 367 | 367 |
| `screens/settings/destination_picker.rs` | 343 | 343 |
| `terminal.rs` | 292 | 522 |
| `theme.rs` | 289 | 476 |
| `screens/player/keys.rs` | 277 | 277 |
| `cli.rs` | 246 | 459 |
| `wrap.rs` | 242 | 418 |
| `screens/settings/review_menu.rs` | 239 | 239 |
| `hit.rs` | 234 | 234 |
| `screens/sessions/render.rs` | 209 | 209 |
| `screens/player/mod.rs` | 186 | 186 |
| `screens/sessions/mod.rs` | 186 | 186 |
| `screens/settings/mouse.rs` | 150 | 150 |
| `main.rs` | 116 | 116 |
| `current_renderer.rs` | 113 | 233 |
| `screens/live/mouse.rs` | 107 | 107 |
| `screens/player/mouse.rs` | 101 | 101 |
| `lib.rs` | 87 | 87 |
| `screens/sessions/mouse.rs` | 84 | 84 |
| `chrome/tabs.rs` | 77 | 77 |
| `screens/live/reply.rs` | 75 | 75 |
| `screens/live/lang_panel.rs` | 68 | 68 |
| `chrome/ctx.rs` | 18 | 18 |
| `screens/mod.rs` | 6 | 6 |
| **제품 모듈 소계** | **17,604** | **18,864** |

- **제품 모듈 중 1,500줄 초과 파일: 0개** (최대 `state/mod.rs` 1,252줄).
- 레거시 단일 파일 확인: `render.rs` 없음, `state.rs` 없음, `settings_ui.rs` 없음.
- `TuiState` 요약: 필드 **30개**(공통 26 + 화면 구조체 4: `live`, `sessions`, `player`, `settings`; 기존 76개에서 축소), `impl TuiState` 메서드 총 150개 중 `state/mod.rs` 56개, 나머지 94개는 4개 화면 모듈에 분산.

#### 테스트 전용 모듈 (`#[cfg(any(test, feature = "testing"))]` 및 `tests.rs`)

| 파일 (`crates/rtt-tui/src/...`) | 본문 줄 수 | 전체 줄 수 | 비고 |
|---|---:|---:|---|
| `fake_backend.rs` | 1,571 | 1,723 | `#[cfg(any(test, feature = "testing"))]` 테스트용 가짜 백엔드(제품 빌드에 미포함) |
| `test_support.rs` | 259 | 290 | `#[cfg(any(test, feature = "testing"))]` 테스트 도우미(제품 빌드에 미포함) |
| `screens/live/tests.rs` | 0 | 1,854 | `#[cfg(test)]` 단위 테스트 |
| `state/tests.rs` | 0 | 1,742 | `#[cfg(test)]` 단위 테스트 + `keymap_invariants` |
| `screens/settings/tests.rs` | 0 | 657 | `#[cfg(test)]` 단위 테스트 |
| `screens/sessions/tests.rs` | 0 | 504 | `#[cfg(test)]` 단위 테스트 |
| `screens/player/tests.rs` | 0 | 441 | `#[cfg(test)]` 단위 테스트 |

### 3.3 150줄 초과 함수 목록 (`crates/rtt-tui/src`, 테스트 제외)

측정 방법: Python 파서로 `crates/rtt-tui/src/**/*.rs`의 비테스트 코드 내 모든 `fn` 본문 줄 수 집계.

| 줄 수 | 위치 | 함수 | 비고 |
|---:|---|---|---|
| 273 | `onboarding.rs:660-932` | `render_onboarding_in_buffer` | 첫 실행 화면(10장 D-2 범위 밖) |
| 241 | `runner.rs:597-837` | `run_tui_loop_on_terminal` | 이벤트 루프(`runner.rs`, 범위 밖) |
| 158 | `runner.rs:856-1013` | `run_tui_app` | 앱 진입 조립(`runner.rs`, 범위 밖) |
| 276 | `fake_backend.rs:567-842` | `FakeSessionBackend::handle` | `#[cfg(any(test, feature = "testing"))]` 테스트용 |
| 266 | `fake_backend.rs:1206-1471` | `FakeSettingsBackend::send` | `#[cfg(any(test, feature = "testing"))]` 테스트용 |
| 152 | `fake_backend.rs:100-251` | `FakeSessionBackend::new_demo` | `#[cfg(any(test, feature = "testing"))]` 테스트용 |

- **개편 대상 모듈(`keymap.rs`, `chrome/**`, `state/**`, `screens/**`) 내 150줄 초과 함수: 0개.**

### 3.4 `#[allow(clippy::too_many_arguments)]` 현황 (`crates/rtt-tui/src`)

총 **3건** (기존 7건 → 3건; 개편 대상 내부 구현 함수는 **0건**):

| 위치 | 함수 | 외부 호출자 여부 및 유지 사유 |
|---|---|---|
| `runner.rs:596` | `run_tui_loop_on_terminal` | `runner.rs` 내부 루프(4.3 R-1 범위 밖) |
| `screens/settings/render.rs:153` | `pub fn render_settings_tab_content` (인자 11개) | **워크스페이스 내 호출자 0곳** (`chrome/mod.rs`는 `render_settings_tab_with_ctx`로 전환 완료). `lib.rs:58` 공개 재수출 P-1 시그니처 보존을 위해 얇은 어댑터로 유지하며, 11개 인자 시그니처상 `clippy -D warnings` 통과에 필요하여 `#[allow]` 유지. (추후 공개 API 정리 시 제거 가능 후보.) |
| `screens/settings/model_picker.rs:518` | `pub fn render_model_picker` (인자 8개) | **워크스페이스 내 호출자 0곳** (`onboarding.rs`는 `render_model_picker_with_ctx`로 전환 완료). `lib.rs:57` 공개 재수출 P-1 시그니처 보존을 위해 얇은 어댑터로 유지하며, 8개 인자 시그니처상 `clippy -D warnings` 통과에 필요하여 `#[allow]` 유지. (추후 공개 API 정리 시 제거 가능 후보.) |

### 3.5 `" Summary"` 검색 결과 (`docs/screens-plan.md` 9장 5항)

이 PC PATH에 `rg`가 없어 PowerShell `Select-String -SimpleMatch '" Summary"'`로 `crates/rtt-tui/src/**/*.rs` 전체 검색:

```text
crates\rtt-tui\src\keymap.rs: 179: /// Leading space as rendered today (e.g. `" Summary"`), or `""` when unlabeled.
crates\rtt-tui\src\keymap.rs: 302: hint_label: " Summary",
```

- 바인딩 정의 **1곳**(`keymap.rs:302`) + 문서 주석 1곳(`keymap.rs:179`), 그 외 하드코딩 0곳.

---

## 4. 계약에서 벗어난 점, 임시 우회

- **계약 이탈 / 임시 우회 없음.**
- `render_settings_tab_content`와 `render_model_picker` 두 공개 어댑터는 P-1(`lib.rs` 공개 이름·시그니처 불변) 준수를 위해 시그니처와 `#[allow(clippy::too_many_arguments)]`를 유지했고, 워크스페이스 내 호출자가 0곳임을 3.4에 명시함.
- `fake_backend.rs`(1,571줄)는 `#[cfg(any(test, feature = "testing"))]` 테스트용 가짜 백엔드이므로 제품 파일이 아니며 이번 M2에서는 건드리지 않고 3.2·3.3에 별도 표기함.

---

## 5. 열린 질문

- 없음. SCREENS-M2 완료; 병합 및 다음 지시를 대기한다.
