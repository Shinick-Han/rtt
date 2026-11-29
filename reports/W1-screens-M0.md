# W1 보고서 — 키맵 뼈대·화면 모듈 분리 M0 (SCREENS-M0)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- Branch: `rtt/w1-screens`
- Base: `main` (`2035e61`)
- Code commits:
  - `625d0d6` — `w1: move rtt-tui screens, state, and chrome into modules` (기계적 이전)
  - `f35638b` — `w1: split TuiState into screen states and distribute apply_session_update` (필드 분리 + `apply_session_update` 분배)
  - `b69297d` — `w1: add keymap contract, RenderCtx, and Global/LiveIdle bindings` (키맵 계약 + `RenderCtx` + `Global`/`LiveIdle` 바인딩 전환)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`

---

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료 (`docs/screens-plan.md` 5.1 M0 전체)

1. **5.1.1 기계적 이전 (`625d0d6`)**: `render.rs`, `state.rs`, `settings_ui.rs`, `mouse_live.rs`, `mouse_browse.rs`, `mouse_settings.rs` 6개 파일을 3장 목표 구조(`chrome/`, `state/`, `screens/{live,sessions,player,settings}/`)로 본문 수정 없이 이전하고 인라인 테스트를 대상 모듈의 `tests.rs`로 옮김. `lib.rs`의 모든 `pub use` 이름·시그니처 유지(P-1).
2. **5.1.2 `TuiState` 필드 분리 (`f35638b`, A-4)**: `TuiState`의 기존 76개 필드를 공통 26개 + 화면 상태 4개(`live: LiveScreen` 33필드, `sessions: SessionsScreen` 10필드, `player: PlayerScreen` 6필드, `settings: SettingsTabState`)로 분리(총 30필드, 크레이트 내부 `pub(crate)`). `RenameInput`, `PendingTrash`는 `screens/sessions/mod.rs`로 이동.
3. **5.1.3 `apply_session_update` 분배 (`f35638b`, A-5)**: 260줄짜리 `apply_session_update`를 15줄 분배 함수로 줄이고 화면별 `apply_*`로 분리:
   - `SessionsScreen::apply_list` (`screens/sessions/mod.rs`)
   - `TuiState::apply_player_status`, `PlayerScreen::apply_transcript`, `PlayerScreen::apply_transcript_upsert` (`screens/player/mod.rs`)
   - `TuiState::apply_languages_update` (`screens/live/mod.rs`)
   - 공통 갱신 도우미 `apply_mode_update`, `apply_recording_update`, `apply_alert_update` (`state/mod.rs`)
4. **5.1.4 키맵 계약·후보 렌더러·예시 전환 (`b69297d`, 4.1 & 4.2)**:
   - `crates/rtt-tui/src/keymap.rs` 신설: `Binding`, `BindingId`, `GlobalBinding`, `KeyMatch`, `ModMatch`, `HintItem`, `HintCandidates`, `KeyContext`, `Action`, `ScrollStep`, `GLOBAL_BINDINGS`, `bindings`, `hint_candidates`, `lookup`, `find_binding`.
   - `state/mod.rs`: `active_key_context`로 우선순위 결정(A-2), `Global`과 `LiveIdle` 키 처리를 `keymap::lookup` + `perform_global` / `screens::live::keys::perform`으로 전환.
   - `chrome/hints.rs`: `expand_hint_items`, `select_hint_candidate` 후보 렌더러 추가 및 `LiveIdle` 바닥 안내 줄을 바인딩 기반으로 전환(기존 `LiveIdle` 옛 조각 표 118줄 제거). 나머지 컨텍스트는 M1에서 각 화면의 `hint_candidates`가 비어 있지 않게 채워지는 즉시 자동으로 새 렌더러를 타며, 그전에는 옛 조각 표로 폴백.
5. **5.1.5 `RenderCtx` 도입 (`b69297d`, 4.3)**:
   - `crates/rtt-tui/src/chrome/ctx.rs`에 `RenderCtx<'a>` 신설.
   - `render_bottom_border_hints` 인자를 13개 → 4개(`area`, `&BorderHintState`, `&mut RenderCtx`, `buf`)로 축소하고 `#[allow(clippy::too_many_arguments)]` 1건 제거(`rtt-tui` 내 8곳 → 7곳).

### 옮긴 파일 표

| 기존 파일 | 옮긴 위치 | 비고 |
|---|---|---|
| `render.rs` (5,429줄) | `chrome/mod.rs`, `chrome/tabs.rs`, `chrome/hints.rs`, `chrome/status_bar.rs`, `screens/live/{render,notes,lang_panel,reply}.rs`, `screens/sessions/render.rs`, `screens/player/render.rs`, `{state,screens/{live,sessions,player}}/tests.rs` | 삭제됨 |
| `state.rs` (4,898줄) | `state/{mod,tests}.rs`, `screens/live/{mod,keys,tests}.rs`, `screens/sessions/{mod,keys,tests}.rs`, `screens/player/{mod,keys,tests}.rs`, `screens/settings/keys.rs` | 삭제됨 |
| `settings_ui.rs` (3,361줄) | `screens/settings/{mod,render,key_input,model_picker,destination_picker,review_menu,review_db_picker,tests}.rs` | 삭제됨 |
| `mouse_live.rs` (107줄) | `screens/live/mouse.rs` | `git mv` 수준 100% 일치 |
| `mouse_browse.rs` (186줄) | `screens/sessions/mouse.rs`, `screens/player/mouse.rs`, `screens/player/tests.rs` | 삭제됨 |
| `mouse_settings.rs` (150줄) | `screens/settings/mouse.rs` | import 경로만 변경 |
| (신규) | `keymap.rs`, `chrome/ctx.rs`, `screens/mod.rs` | 3장·4장 계약 |

### 이름이 바뀐 인라인 테스트 표 (47개 중 경로가 바뀐 39개; `state::tests::*` 8개는 경로 유지)

| 기존 경로 | 새 경로 |
|---|---|
| `state::tests::handles_all_3_5_keys_including_korean_and_release_filtering` | `screens::live::tests::handles_all_3_5_keys_including_korean_and_release_filtering` |
| `state::tests::follow_mode_pauses_on_scroll_up_stays_stationary_on_new_entries_and_resumes_on_end` | `screens::live::tests::follow_mode_pauses_on_scroll_up_stays_stationary_on_new_entries_and_resumes_on_end` |
| `state::tests::enforces_history_2000_entry_cap_via_history_index` | `screens::live::tests::enforces_history_2000_entry_cap_via_history_index` |
| `state::tests::spinner_tick_only_dirties_during_generating_and_is_idle_otherwise` | `screens::live::tests::spinner_tick_only_dirties_during_generating_and_is_idle_otherwise` |
| `state::tests::t1_ctrl_l_keeps_trailing_open_entries_and_sends_keep_from_open_id` | `screens::live::tests::t1_ctrl_l_keeps_trailing_open_entries_and_sends_keep_from_open_id` |
| `state::tests::t2_ctrl_l_clears_all_completed_entries_and_still_sends_command_when_empty` | `screens::live::tests::t2_ctrl_l_clears_all_completed_entries_and_still_sends_command_when_empty` |
| `state::tests::t3_after_clear_upserts_below_floor_are_dropped_and_at_or_above_floor_appear` | `screens::live::tests::t3_after_clear_upserts_below_floor_are_dropped_and_at_or_above_floor_appear` |
| `state::tests::t4_ctrl_l_supports_korean_ime_and_ignores_other_tabs_overlays_and_alt` | `screens::live::tests::t4_ctrl_l_supports_korean_ime_and_ignores_other_tabs_overlays_and_alt` |
| `state::tests::t6_ctrl_l_closes_open_reply_panel_and_resets_scroll_to_follow` | `screens::live::tests::t6_ctrl_l_closes_open_reply_panel_and_resets_scroll_to_follow` |
| `state::tests::t8_runner_style_dispatch_still_forwards_sub_floor_upserts_to_fake_backend` | `screens::live::tests::t8_runner_style_dispatch_still_forwards_sub_floor_upserts_to_fake_backend` |
| `state::tests::lang_t1_f10_opens_panel_closes_reply_and_esc_closes_without_command` | `screens::live::tests::lang_t1_f10_opens_panel_closes_reply_and_esc_closes_without_command` |
| `state::tests::lang_t2_arrows_cycle_installed_and_all_targets_enter_emits_only_changed` | `screens::live::tests::lang_t2_arrows_cycle_installed_and_all_targets_enter_emits_only_changed` |
| `state::tests::lang_t3_panel_ignores_other_keys_and_allows_ctrl_c_quit` | `screens::live::tests::lang_t3_panel_ignores_other_keys_and_allows_ctrl_c_quit` |
| `state::tests::u6_global_and_sessions_keys_emit_commands_rename_and_two_step_trash` | `screens::sessions::tests::u6_global_and_sessions_keys_emit_commands_rename_and_two_step_trash` |
| `state::tests::u6_player_keys_and_session_updates_drive_tab_follow_seek_and_close` | `screens::player::tests::u6_player_keys_and_session_updates_drive_tab_follow_seek_and_close` |
| `state::tests::session_update_transcript_upsert_replaces_and_sorts_by_position` | `screens::player::tests::session_update_transcript_upsert_replaces_and_sorts_by_position` |
| `mouse_browse::tests::progress_bar_seek_ms_endpoints_midpoints_and_clamping` | `screens::player::tests::progress_bar_seek_ms_endpoints_midpoints_and_clamping` |
| `render::tests::renders_empty_state_with_frame_tabs_hints_and_status` | `state::tests::renders_empty_state_with_frame_tabs_hints_and_status` |
| `render::tests::renders_all_three_source_statuses_and_notice` | `state::tests::renders_all_three_source_statuses_and_notice` |
| `render::tests::renders_cleanly_across_widths_40_80_120_and_heights_10_30` | `state::tests::renders_cleanly_across_widths_40_80_120_and_heights_10_30` |
| `render::tests::renders_dark_and_light_theme_roles_without_dim_or_background` | `state::tests::renders_dark_and_light_theme_roles_without_dim_or_background` |
| `render::tests::frameless_narrow_layout_keeps_spacer_at_height_8_and_omits_at_height_7` | `state::tests::frameless_narrow_layout_keeps_spacer_at_height_8_and_omits_at_height_7` |
| `render::tests::s3a_five_sizes_and_three_themes_render_frame_and_39x9_fallback_without_panic` | `state::tests::s3a_five_sizes_and_three_themes_render_frame_and_39x9_fallback_without_panic` |
| `render::tests::s3a_tabs_show_player_only_when_open_and_status_bar_shrinks_in_u3_priority` | `state::tests::s3a_tabs_show_player_only_when_open_and_status_bar_shrinks_in_u3_priority` |
| `render::tests::r4_3_reserves_blank_row_above_alert_in_framed_and_narrow_layouts_only_when_present` | `state::tests::r4_3_reserves_blank_row_above_alert_in_framed_and_narrow_layouts_only_when_present` |
| `render::tests::mu2_mu3_status_bar_mic_states_dual_levels_and_shrink_priority` | `state::tests::mu2_mu3_status_bar_mic_states_dual_levels_and_shrink_priority` |
| `render::tests::lang_t4_status_bar_renders_all_language_states_and_drops_lang_first_when_narrow` | `state::tests::lang_t4_status_bar_renders_all_language_states_and_drops_lang_first_when_narrow` |
| `render::tests::renders_all_four_entry_states_and_current_bold_emphasis` | `screens::live::tests::renders_all_four_entry_states_and_current_bold_emphasis` |
| `render::tests::renders_all_five_reply_states_and_copied_indicator` | `screens::live::tests::renders_all_five_reply_states_and_copied_indicator` |
| `render::tests::custom_current_sentence_renderer_plugs_in_without_layout_changes` | `screens::live::tests::custom_current_sentence_renderer_plugs_in_without_layout_changes` |
| `render::tests::renders_spinner_left_of_generating_label_at_widths_40_and_80` | `screens::live::tests::renders_spinner_left_of_generating_label_at_widths_40_and_80` |
| `render::tests::renders_scrollbar_only_when_scrolled_up_and_reserves_inner_column` | `screens::live::tests::renders_scrollbar_only_when_scrolled_up_and_reserves_inner_column` |
| `render::tests::r4_1_transcribe_done_without_translation_promotes_current_and_past_source_roles` | `screens::live::tests::r4_1_transcribe_done_without_translation_promotes_current_and_past_source_roles` |
| `render::tests::r4_4_record_only_mode_omits_enter_reply_hint_while_transcribe_and_translate_keep_it` | `screens::live::tests::r4_4_record_only_mode_omits_enter_reply_hint_while_transcribe_and_translate_keep_it` |
| `render::tests::mu4_mu8_dialogue_layout_widths_40_80_120_right_edge_highlight_and_mic_off_equivalence` | `screens::live::tests::mu4_mu8_dialogue_layout_widths_40_80_120_right_edge_highlight_and_mic_off_equivalence` |
| `render::tests::t7_live_hints_include_ctrl_l_clear_in_all_modes_and_drop_it_first_when_narrow` | `screens::live::tests::t7_live_hints_include_ctrl_l_clear_in_all_modes_and_drop_it_first_when_narrow` |
| `render::tests::lang_t5_live_hints_include_f10_lang_and_drop_ctrl_l_then_f10_when_narrow` | `screens::live::tests::lang_t5_live_hints_include_f10_lang_and_drop_ctrl_l_then_f10_when_narrow` |
| `render::tests::lang_t6_reply_renders_with_and_without_gloss_and_copies_text` | `screens::live::tests::lang_t6_reply_renders_with_and_without_gloss_and_copies_text` |
| `render::tests::lang_t8_f10_panel_styling_and_single_installed_pack_hint` | `screens::live::tests::lang_t8_f10_panel_styling_and_single_installed_pack_hint` |
| `render::tests::u7_sessions_screen_renders_path_empty_state_rows_recording_dot_and_selected_bg` | `screens::sessions::tests::u7_sessions_screen_renders_path_empty_state_rows_recording_dot_and_selected_bg` |
| `render::tests::s3b_sessions_and_player_never_panic_across_five_sizes_and_three_themes` | `screens::sessions::tests::s3b_sessions_and_player_never_panic_across_five_sizes_and_three_themes` |
| `render::tests::u8_player_screen_renders_title_transcript_highlight_progress_bar_and_empty_state` | `screens::player::tests::u8_player_screen_renders_title_transcript_highlight_progress_bar_and_empty_state` |
| `render::tests::mu5_player_dialogue_layout_and_full_width_selected_background` | `screens::player::tests::mu5_player_dialogue_layout_and_full_width_selected_background` |

(기존 `state::tests::*` 8개 — `applies_all_six_ui_update_variants_and_alert_priority`, `tab_and_shift_tab_cycle_visible_tabs_and_hide_player_when_closed`, `formats_recording_hms_and_single_cell_level_meter`, `r4_2_hides_partial_off_only_in_non_translate_modes_while_keeping_hotkey_and_notice`, `mu1_f9_cycles_mic_globally_and_explorer_takes_precedence`, `level_meter_uses_dbfs_scale`, `t5_f4_clears_live_and_emits_clear_live_before_new_session_on_all_tabs`, `lang_t4_one_shot_alerts_for_same_language_needs_restart_and_failed` — 는 경로 변경 없음. 함수 이름 변경 0건, 삭제 0건.)

### 미완료 / 미검증 항목
- M1(W1 Live+틀, W2 Sessions+Player+Explorer, W3 Settings) 및 M2(옛 코드 제거, 불변식 테스트 I-1..I-3, 최종 크기 보고): M0 병합 후 다음 지시 대기.
- 실제 장치·라이브 캡션·LLM·노트 CLI 호출 및 설치본 수동 확인: **미검증** (지시서 금지 / 오케스트레이터 몫).

---

## 2. `check.ps1` 실행 결과

실행 명령: 각 커밋(`625d0d6`, `f35638b`, `b69297d`)에서 `cargo fmt` 후 `.\scripts\check.ps1` 실행. 최종 커밋 `b69297d` 결과:

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Checking rtt-tui v0.7.0 (C:\Users\user\source\RTT\.worktrees\w1\crates\rtt-tui)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 2.07s
==> cargo test --workspace
    Total: 570 passed, 0 failed, 17 ignored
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
| 9.1 `scripts\check.ps1` 통과 | **통과** | 커밋 3건 모두 fmt 0 diff, clippy `-D warnings` 0 warnings, `cargo test --workspace` **570 passed, 0 failed, 17 ignored** (기준 570개 이상 충족), `sync-version` `0.7.0`, `check-hangul` 152 files clean, `check-deps` 4 deps OK |
| 9.2 캡처·통합 테스트 무변경 | **통과** | `git diff main -- reports/*-captures.md crates/rtt-tui/tests` 출력 0줄 |
| 9.3 `cargo build --release -p rtt-tui` 통과 | **통과** | exit 0 (`Finished release profile [optimized] target(s) in 1m 08s`) |
| 9.4 M0 소유 범위 준수 | **통과** | `git diff main --stat`의 변경 파일 전체가 `crates/rtt-tui/src/**` 및 `reports/W1-screens-M0.md` 안 |
| 5.1.1 기존 6개 모놀리식 파일 제거 | **통과** | `render.rs`, `state.rs`, `settings_ui.rs`, `mouse_live.rs`, `mouse_browse.rs`, `mouse_settings.rs` 삭제 확인 |
| 5.1.5 `render_bottom_border_hints` `RenderCtx` 적용 | **통과** | 인자 13개 → 4개, `#[allow(clippy::too_many_arguments)]` 8건 → 7건 |

---

## 4. 계약에서 벗어난 점, 임시 우회 및 4.1 계약에서 다듬은 점

- **계약 이탈 / 임시 우회 없음.**
- **4.1 계약에서 다듬은 점 (계획서 4.1 "이름·필드는 M0이 다듬을 수 있다"에 따라 M1 병렬 충돌 방지를 위해 정교화):**
  1. **`BindingId` 화면별 중첩 열거형**: `BindingId::{Global(GlobalBinding), Live(LiveBinding), Sessions(SessionsBinding), Player(PlayerBinding), Settings(SettingsBinding)}`. 각 화면의 열거형(`SessionsBinding`, `PlayerBinding`, `SettingsBinding`)이 해당 화면의 `keys.rs`에 있으므로, M1에서 W1·W2·W3가 `keymap.rs`를 건드리지 않고(C-CCR 없이) 자기 화면의 바인딩 ID를 자유롭게 추가할 수 있음.
  2. **`KeyContext::SettingsLangEdit` 추가**: 기존 `SettingsSubView::LangEdit`에 대응하는 컨텍스트를 `KeyContext`에 추가(총 17개). W3가 M1에서 C-CCR 없이 사용 가능.
  3. **`ModMatch` 변형 정교화**: 현재 RTT의 실제 수식키 판별을 한 글자도 바꾸지 않도록 `None`, `NoCtrlAlt`, `NoCtrlAltNoShift`(`Tab`과 `Shift+Tab` 구분), `ShiftNoCtrlAlt`, `CtrlNoAlt`, `Any`로 정의. `KeyMatch::to_hit_target()`이 첫 번째 `KeyMatch`에서 `HitTarget::Key` / `HitTarget::KeyWith`를 일관되게 생성.
  4. **`keymap::find_binding(ctx, id)` 추가**: `LiveIdle` 같은 화면 안내 줄이 `Global` 바인딩(`F2`, `F8`, `F9`, `Tab`)을 중복 정의 없이(K-1) 참조할 수 있도록 `ctx` 표를 먼저 찾고 `ctx.inherits_global()`이면 `GLOBAL_BINDINGS`를 조회(단, `SettingsOverview`는 `NextTab`/`PrevTab`만 허용).
  5. **M1 자동 연동 훅(`chrome/hints.rs`)**: `render_bottom_border_hints`가 `keymap::hint_candidates(ctx, inner_w)`가 비어 있지 않으면 자동으로 `select_hint_candidate`로 그리도록 연결함. M1에서 W2·W3가 자기 `keys.rs`의 `bindings`·`hint_candidates`만 채우면 `chrome/hints.rs`를 수정하지 않고도 바닥 안내 줄이 바인딩 기반으로 전환됨. Settings 하위 화면 안쪽 안내 줄도 `chrome::hints::{expand_hint_items, select_hint_candidate}`를 그대로 재사용 가능.
  6. **`tests.rs`와 `check-hangul.mjs` 호환**: `scripts/check-hangul.mjs`가 `#[cfg(test)]` 줄에서 검사를 중단하므로, 한글 테스트 문자열이 들어 있는 `tests.rs` 파일 첫 줄에 `#[cfg(test)]`를 두어 스크립트 수정 없이 152개 파일 검사를 통과시킴.

---

## 5. 열린 질문

- 없음. M0 작업 완료; `main` 병합 및 M1 지시를 대기한다.
