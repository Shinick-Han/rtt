# W3 보고서 — Settings 키맵 전환·거대 함수 분할·RenderCtx 적용 (SCREENS-M1)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w4`
- Branch: `rtt/w3-screens`
- Merged `main`: `cd38ecf` (`Merge rtt/w1-screens: Live and chrome onto keymap (SCREENS M1)`)
- Code commits:
  - `5bc01d2` — `w3: add pinned settings screen and hint tests before keymap refactor` (전환 전 고정 버퍼/안내 줄/히트 테스트 9개 선행 추가)
  - `93c6e53` — `w3: migrate settings keys and hints to keymap bindings and split handle_settings_key` (Settings 전체 컨텍스트 키맵·안내 줄·`perform` 전환 및 `handle_settings_key` 분할)
  - `304dbe9` — `w3: split settings renderers, adopt RenderCtx, and add settings keymap invariants` (`render_settings_tab_content`·`render_model_picker`·`render_review_db_picker` 분할, `RenderCtx` 적용, 불변식 테스트 추가)
  - `dfc76f7` — `w3: merge main (W2 screens M1)` (`keymap.rs`의 `// W2`·`// W3` 변형 병합)
  - `ca07200` — `Merge branch 'main' into rtt/w3-screens` (W1 M1 포함 최신 `main` 무충돌 병합)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w4\target`

---

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료 (`docs/screens-plan.md` 5.2 W3 및 `docs/tasks/W3-screens.md` 전체)

1. **전환 전 고정 테스트 선행 추가 (`5bc01d2`, 계획서 8장)**:
   - 기존 캡처 테스트가 덮지 않는 Settings 상태(`SettingsOverview` 3단계 폭 구간 바닥 안내 줄·히트, `KeyInput`, `ModelPicker` 인라인/Notes 전체 화면, `DestinationPicker`, `ReviewMenu`, `ReviewDbPicker`, `LangEdit`, 로딩 스피너 5종 및 `Esc` 취소, 좁은 화면 스크롤·알림)를 `crates/rtt-tui/src/screens/settings/tests.rs`에 9개 단위 테스트로 먼저 추가하고 전환 전 코드에서 통과 확인.
   - 전환 후 Settings 7개 컨텍스트에 대한 키맵 불변식 테스트(`settings_keymap_invariants_i1_i2_i3`) 1개 추가(총 10개 신규 테스트, 기존 테스트 삭제·변경 0건).
2. **`SettingsOverview` 및 하위 화면 전체 키맵 바인딩·안내 줄·`perform` 전환 (`93c6e53`, 계획서 4.1, 4.2, 5.2)**:
   - `crates/rtt-tui/src/keymap.rs`의 `Action`에 `Settings(crate::screens::settings::keys::SettingsAction), // W3` 한 줄 추가(계획서 6장).
   - `crates/rtt-tui/src/screens/settings/keys.rs`에 7개 컨텍스트(`SettingsOverview`, `SettingsKeyInput`, `SettingsModelPicker`, `SettingsDestinationPicker`, `SettingsReviewMenu`, `SettingsReviewDbPicker`, `SettingsLangEdit`)의 바인딩 표(`bindings`), 안내 줄 후보(`hint_candidates`), `perform` 분배기 구현.
   - `KeyInputState::handle_key`, `ModelPickerState::handle_key`, `DestinationPickerState::handle_key`, `ReviewMenuState::handle_key`, `ReviewDbPickerState::handle_key`가 모두 `keymap::lookup` + `perform_action`을 경유하도록 전환(문자 입력 폴백은 K-4 규칙에 따라 `handle_char_key`로 유지, 공개 시그니처 P-1 불변).
   - Settings 바닥 안내 줄(`SettingsOverview`)과 하위 화면 5곳의 안쪽 안내 줄(`KeyInput`, `ModelPicker`, `DestinationPicker`, `ReviewMenu`, `ReviewDbPicker`)이 모두 `keymap::hint_candidates` + `chrome::hints::expand_hint_items`를 통해 단일 바인딩 정의에서 렌더링되도록 전환하고, 각 파일의 옛 하드코딩 `HitSpanLine` 표 제거.
3. **거대 함수 분할 (`93c6e53`, `304dbe9`, 계획서 5.2 & D-4)**:
   - `handle_settings_key` (421줄) → 20줄 진입 함수 + `perform` 및 하위 화면별 함수(`perform_key_input`, `perform_loading_cancel`, `perform_destination_picker`, `perform_review_menu`, `perform_review_db_picker`, `perform_model_picker`, `perform_lang_edit`, `perform_overview`, `step_overview_row`, `cycle_overview_language`, `activate_overview_row`, `activate_notes_review_row`)로 분할(전체 <= 75줄).
   - `render_settings_tab_content` (662줄) → `render_settings_tab_with_ctx` 및 섹션/하위 화면별 도우미(`render_full_pane_subview`, `render_key_input_subview`, `render_loading_subview`, `render_bottom_notice`, `render_inline_model_overview`, `build_overview_lines`, `push_api_section_lines`, `push_language_section_lines`, `push_notes_section_lines`, `format_version_line`, `render_overview_viewport`)로 분할(최대 133줄).
   - 추가로 `render_model_picker` (236줄) → `render_model_picker_with_ctx` + `render_model_picker_header`/`render_model_picker_rows`/`render_model_entry_row_inner`/`render_model_picker_footer`로 분할, `render_review_db_picker` (156줄) → `render_review_db_rows` 분리. `screens/settings/` 전체에서 150줄 초과 함수 **0개**.
4. **`too_many_arguments` 3곳 정리 및 `RenderCtx` 적용 (`304dbe9`, 계획서 4.3 R-1 & C-CCR 승인)**:
   - `render_inline_model_subview` (`screens/settings/model_picker.rs`): 9인자 → 5인자(`area`, `sb_area`, `sub_view`, `&mut RenderCtx`, `buf`)로 축소하고 `#[allow(clippy::too_many_arguments)]` 제거.
   - `render_settings_tab_content` (`screens/settings/render.rs`) 및 `render_model_picker` (`screens/settings/model_picker.rs`): 오케스트레이터 C-CCR 결정에 따라 실제 구현을 `#[allow]` 없는 `pub(crate)` `RenderCtx` 기반 함수(`render_settings_tab_with_ctx` 6인자 + `SettingsTabView`, `render_model_picker_with_ctx` 6인자)로 분리하고, 공개 `pub fn` 두 개는 P-1 시그니처를 유지하는 얇은 포워딩 어댑터로 유지(`chrome/mod.rs`·`onboarding.rs` 무변경, M2에서 W1이 내부 호출 전환).

### 미완료 / 미검증 항목
- `chrome/mod.rs` 및 `onboarding.rs`의 `RenderCtx` 내부 호출 전환과 M2 통합 불변식·옛 표 정리: M2(W1) 범위.
- 실제 오디오 장치·라이브 캡션·LLM·노트 CLI 호출, 창 띄우기, 설치본 수동 확인: **미검증** (지시서 금지 / 오케스트레이터 몫).

---

## 2. `check.ps1` 실행 결과

실행 명령: 최신 `main` 병합 커밋 `ca07200`에서 `.\scripts\check.ps1` 및 `cargo build --release -p rtt-tui` 실행.

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Checking rtt-tui v0.7.0 (C:\Users\user\source\RTT\.worktrees\w4\crates\rtt-tui)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2.52s
==> cargo test --workspace
    Total: 586 passed, 0 failed, 17 ignored
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.7.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 152 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

---

## 3. 인수 기준별 통과 여부와 측정값

| 기준 | 결과 | 측정값 / 근거 |
|---|---|---|
| 9.1 `scripts\check.ps1` 통과 | **통과** | fmt 0 diff, clippy `-D warnings` 0 warnings, `cargo test --workspace` **586 passed, 0 failed, 17 ignored** (기준 570개 이상 충족; Settings 신규 단위 테스트 10개 포함), `sync-version` `0.7.0`, `check-hangul` 152 files clean, `check-deps` 4 deps OK |
| 9.2 캡처·통합 테스트 무변경 | **통과** | `git diff main -- reports/*-captures.md crates/rtt-tui/tests` 출력 0줄 |
| 9.3 `cargo build --release -p rtt-tui` 통과 | **통과** | exit 0 (`Finished release profile [optimized] target(s) in 1m 30s`) |
| 9.4 W3 소유 범위 준수 | **통과** | `git diff main --stat` 변경 파일은 `crates/rtt-tui/src/screens/settings/**` 8개, `crates/rtt-tui/src/keymap.rs` (`Action`에 `// W3` 한 줄 추가), `reports/W3-screens.md`만 포함 |
| 5.2 / D-4 파일·함수 크기 (`screens/settings/` 제품 파일) | **통과** | 테스트 제외 최대 파일 `keys.rs` 1,117줄(< 1,500줄), 150줄 초과 함수 **0개** (최대 `push_language_section_lines` 133줄, `render_destination_picker` 132줄, `mouse_settings` 127줄, `ModelPickerState::perform_action` 123줄, `render_overview_viewport` 115줄) |
| 4.3 R-1 `too_many_arguments` 정리 | **통과(C-CCR 반영)** | `render_inline_model_subview` `#[allow]` 제거(0건). 실제 구현(`render_settings_tab_with_ctx`, `render_model_picker_with_ctx`)은 `#[allow]` 0건. 공개 포워딩 어댑터 2곳만 C-CCR 결정에 따라 유지 |

### `screens/settings/` 제품 파일 줄 수 (테스트 제외, `tests.rs` 별도 657줄)

| 파일 | 줄 수 | 최대 함수 줄 수 |
|---|---:|---:|
| `keys.rs` | 1,117 | 75 (`activate_overview_row`) |
| `render.rs` | 1,040 | 133 (`push_language_section_lines`) |
| `model_picker.rs` | 860 | 123 (`perform_action`) |
| `key_input.rs` | 547 | 112 (`render_key_input_rows`) |
| `review_db_picker.rs` | 418 | 97 (`render_review_db_rows`) |
| `destination_picker.rs` | 343 | 132 (`render_destination_picker`) |
| `mod.rs` | 312 | 36 (`format_review_setting_value`) |
| `review_menu.rs` | 239 | 58 (`perform_action`) |
| `mouse.rs` | 150 | 127 (`mouse_settings`) |

---

## 4. 계약에서 벗어난 점, 임시 우회

- **계약 이탈 없음.**
- **오케스트레이터 C-CCR 승인으로 유지한 공개 포워딩 어댑터 2곳 (P-1 보존, M2에서 W1이 내부 호출 전환 대상):**
  1. `crates/rtt-tui/src/screens/settings/render.rs`: `pub fn render_settings_tab_content(...)` (`#[allow(clippy::too_many_arguments)]`) → 내부적으로 `SettingsTabView`와 `RenderCtx`를 묶어 `pub(crate) fn render_settings_tab_with_ctx(...)`로 즉시 위임. (외부 호출처: `chrome/mod.rs`, M2에서 전환)
  2. `crates/rtt-tui/src/screens/settings/model_picker.rs`: `pub fn render_model_picker(...)` (`#[allow(clippy::too_many_arguments)]`) → 내부적으로 `RenderCtx`를 묶어 `pub(crate) fn render_model_picker_with_ctx(...)`로 즉시 위임. (외부 호출처: `onboarding.rs`, M2에서 전환)

---

## 5. 열린 질문

- 없음. W3 M1 작업 완료; `main` 병합 및 다음 지시를 대기한다.
