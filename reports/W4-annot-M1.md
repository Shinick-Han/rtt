# W4 Report — ANNOT-M1 (메모 입력·키 포인트 지정·노트 칸 항목 고르기/고치기/지우기)

## 1. 구현 요약

- **브랜치 / 기준 커밋**: `rtt/w4-annot` (`main` `469491f` 분기, 구현 커밋 `3599f1b`)
- **새 모듈 및 테스트**:
  - `crates/rtt-tui/src/screens/live/memo_input.rs`:
    - `MemoInputState`(`Add` / `Edit` 모드), `MAX_MEMO_INPUT_CHARS = 500`, `MAX_PIN_KEYNOTE_CHARS = 300`, `PIN_EMPTY_NOTICE = "Select lines to pin first."`, `NOTE_DELETE_CONFIRM_TEXT = "Delete? Enter / Esc"`.
    - `Say`의 `layout_input_window`를 재사용해 한글 2셀 폭/수평 스크롤/터미널 커서 위치를 맞추고, 붙여넣기 시 줄바꿈→공백 치환·제어문자 제거·500자 제한을 동일 규칙으로 적용(`A-1`, `D-3`).
    - `normalize_pin_text`: 선택 텍스트의 공백 정리 및 300자 절단(`A-2`).
  - `crates/rtt-tui/tests/annot_ui_tests.rs`: A-1·A-2·A-5·D-1~D-3·재바인딩(15개, `rtt --keys`)·분할 노트 스크롤·좁은 폭 수평 스크롤·화면 캡처 검증 8개 테스트 추가.
- **기존 파일 변경**:
  - `crates/rtt-tui/src/screens/live/mod.rs`, `say.rs`, `render.rs`, `chrome/mod.rs`, `screens/settings/mod.rs`, `lib.rs`:
    - `m` 입력 시 Say 입력 줄 자리에 `Memo · HH:MM  _` 표시(번역 선택 시작 시각 우선, 없으면 최신 기록 줄 시각), Say 숨김 시 Live 하단 1줄 폴백, `Event::Paste` 및 `Ctrl+V`의 메모 입력 라우팅.
    - `k` 입력 시 번역 칸 선택 → `UiCommand::PinKeynote { at, text }`, 선택 없음 → `Select lines to pin first.` 알림.
    - 노트 칸 항목 고르기(`selected_note_item`), 지우기 확인(`pending_note_delete`), 이전 노트(`previous_note`)에서의 지우기·고치기 즉시 반영 및 커맨드 송출(`RemoveNoteItem`, `EditNoteItem`).
  - `crates/rtt-tui/src/screens/live/notes.rs`, `selection.rs`, `hit.rs`, `screens/live/mouse.rs`:
    - A-5 표시: 자동 `HH:MM  text`, 지정 `HH:MM ★ text`, 메모 흐린 `Memo` 뒤 본문(`HH:MM Memo text`). `keynote_prefix_text`를 `notes.rs`와 `selection.rs`가 공유하고 `notes_fingerprint`에 `kn.kind`를 포함해 드래그 선택 정렬 일치.
    - 각 키 포인트/메모 줄에 `HitTarget::NoteItem(idx)` 등록, 고른 항목은 `theme.selected()` 반전 강조, `Del` 시 해당 줄에 `Delete? Enter / Esc` 표시.
    - `hit.rs`의 `is_selectable_target`과 `mouse.rs`에 `HitTarget::NoteItem(_)`를 추가해 기존 끌어서 선택(keep 3.5)과 휠 스크롤을 그대로 유지.
  - `crates/rtt-tui/src/keymap.rs`, `key_config.rs`, `screens/live/keys.rs`, `state/mod.rs`:
    - `KeyContext::LiveMemo`와 `LIVE_MEMO_BINDINGS`/`LIVE_MEMO_HINTS` 추가(글자 키는 Say와 동일하게 차단, Global 기능 키 유지, `Ctrl+C` 선택 복사 우선/없으면 종료).
    - 고른 항목 상태의 `↑↓` 이동(뷰포트 자동 추적)·`Del`·`e`(`ㄷ`)·`Enter`/`Esc` 처리.
  - `README.md`: `Key bindings`에 `m`/`k`/`e`/`Del` 추가, `Keys` 절을 15개(`memo`, `pin` 포함)로 갱신.
- **승인된 기존 테스트 수정**:
  - `crates/rtt-tui/tests/liveui_m1_tests.rs:155`, `crates/rtt-tui/tests/notesplit_ui_tests.rs:514`: 키 포인트 줄 hit 단언을 `HitTarget::NoteItem(2)` / `HitTarget::NoteItem(17)`로 갱신(클릭 시 노트 칸 초점 단언 유지).
  - `crates/rtt-tui/src/state/tests.rs`: `KeyContext::LiveMemo`를 `ALL_CONTEXTS`·`assert_context_listed`·`state_for_context`·`i5_ctrl_c_...`에 추가.

---

## 2. 규칙 ↔ 테스트 표

| 규칙 | 구현 위치 | 테스트 | 결과 |
|---|---|---|---|
| A-1 (메모 입력 줄·시각·500자·글자 키 차단·붙여넣기) | `screens/live/memo_input.rs`, `say.rs`, `keys.rs`, `state/mod.rs`, `screens/settings/mod.rs` | `annot_ui_tests::w4_a1_memo_input_renders_in_say_slot_blocks_char_keys_handles_paste_and_submits`, `w4_split_notes_item_navigation_scrolls_into_view_and_narrow_memo_scrolls_horizontally`, `memo_input::tests::memo_input_enforces_500_char_cap_and_sanitizes_paste` | 통과 |
| A-2 (`k` 키 포인트 지정·300자·빈 선택 알림) | `screens/live/mod.rs`, `memo_input.rs` | `annot_ui_tests::w4_a2_pin_keynote_uses_selection_start_time_normalizes_text_or_warns_when_empty`, `memo_input::tests::normalize_pin_text_collapses_whitespace_and_caps_at_300_chars` | 통과 |
| A-5 (노트 칸 지정 `★`·흐린 `Memo`) | `screens/live/notes.rs`, `selection.rs` | `annot_ui_tests::w4_a5_notes_pane_renders_auto_pinned_star_and_muted_memo_and_preserves_drag_selection` | 통과 |
| D-1 (항목 클릭 고르기 반전·`↑↓`·`Esc`·드래그 선택 유지) | `screens/live/notes.rs`, `mouse.rs`, `keys.rs`, `hit.rs`, `state/mod.rs` | `annot_ui_tests::w4_d1_d2_d3_notes_item_click_pick_navigate_delete_confirm_and_edit_flow`, `w4_a5_...`, `w4_split_notes_...`, `liveui_m1_tests`, `notesplit_ui_tests` | 통과 |
| D-2 (`Del` → `Delete? Enter / Esc`·현재/이전 노트 지우기) | `screens/live/notes.rs`, `mod.rs`, `state/mod.rs` | `annot_ui_tests::w4_d1_d2_d3_...`, `w4_d2_previous_note_item_can_be_deleted_and_edited_with_previous_note_id` | 통과 |
| D-3 (`e` 고치기·메모/지정만 허용·자동 제외) | `screens/live/mod.rs`, `memo_input.rs`, `state/mod.rs` | `annot_ui_tests::w4_d1_d2_d3_...`, `w4_d2_previous_note_item_...` | 통과 |
| 15개 재바인딩·`rtt --keys`·키맵 불변식 | `keymap.rs`, `key_config.rs`, `README.md` | `annot_ui_tests::w4_rebindable_memo_and_pin_keys_15_actions_and_cli_keys_output`, `state::tests::keymap_invariants::i1..i5`, `key_rebinding_tests` | 통과 |

---

## 3. `unsafe` 및 품질 제약 확인

- `crates/rtt-tui`는 `#![forbid(unsafe_code)]` 유지 (`unsafe` 0건).
- 새로 추가한 `#[allow(clippy::too_many_arguments)]` 0건(`KeynotesBuildCtx` 구조체 사용).
- 새로 추가·수정한 제품 함수 모두 150줄 이하 유지.
- `note_item_line_ranges` 버퍼 재사용 및 `selection.rs` 지문 캐시 유지.

---

## 4. 실제로 돌린 검증과 결과 (화면 캡처 포함)

- **빌드 출력 경로**: `C:\Users\user\source\RTT\.worktrees\w5\target`
- **실행한 명령**:
  1. `cargo fmt` → exit 0
  2. `pwsh -File scripts/check.ps1`:
     - `cargo fmt --check` → 통과
     - `cargo clippy --workspace --all-targets -- -D warnings` → 통과 (경고 0)
     - `cargo test --workspace` → 통과 (`rtt-tui` 단위 137건 + `annot_ui_tests` 8건 포함 전체 워크스페이스 통과)
     - `node scripts/sync-version.mjs --check` → 통과 (`0.11.0`)
     - `node scripts/check-hangul.mjs` → 통과 (`no Hangul in 165 files`)
     - `node scripts/check-deps.mjs` → 통과
  3. `RTT_PRINT_W4_ANNOT_CAPTURES=1 cargo test -p rtt-tui --test annot_ui_tests w4_capture_screens_when_requested -- --nocapture` → 통과

### 화면 캡처 (120×22, `TestBackend`)

#### Capture 1 — 혼합 노트(Auto / Pinned `★` / Memo) + Say 입력 줄 자리의 인라인 메모 입력 (`Memo · 14:40  _`)

```text
╭ Live · Sessions ────────────────────────────────────────────────────────────────────────────────────────── Settings ─╮
│                                                                      │ RTT 2026-11-29 14:36 · 12 lines               │
│                                                                      │                                 Saved locally │
│                                                                      │                                               │
│                                                                      │ 14:36  Ship v0.11 on Friday                   │
│                                                                      │ 14:38 ★ Double-check export migration         │
│ 금요일에 0.11 버전을 배포해야 합니다.                                │ 14:40 Memo Ask QA about release checklist     │
│ We should ship version 0.11 on Friday.                               │                                               │
│                                                                      │                                               │
│ 내보내기 마이그레이션을 다시 확인합시다.                             │                                               │
│ Let's double-check the export migration.                             │                                               │
│                                                                      │                                               │
│ QA가 내일 최종 체크리스트를 실행합니다.                              │                                               │
│ QA will run the final checklist tomorrow.                            │                                               │
│─ Say · Korean → English ─────────────────────────────────────────────────────────────────────────────────────────────│
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ Memo · 14:40  Follow up with QA before 5pm                                                                           │
│ 14:36 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ now │
╰───────────────────────────────────────────────────────────────────────────── Enter Save · Ctrl+U Clear · Esc Cancel ─╯
                                                                                                Translate · Today $0.00
```

#### Capture 2 — 노트 항목 클릭 고르기 + `Del` 인라인 지우기 확인 (`Delete? Enter / Esc`)

```text
╭ Live · Sessions ────────────────────────────────────────────────────────────────────────────────────────── Settings ─╮
│                                                                      │ RTT 2026-11-29 14:36 · 12 lines               │
│                                                                      │                                 Saved locally │
│                                                                      │                                               │
│                                                                      │ 14:36  Ship v0.11 on Friday                   │
│                                                                      │ Delete? Enter / Esc                           │
│ 금요일에 0.11 버전을 배포해야 합니다.                                │ 14:40 Memo Ask QA about release checklist     │
│ We should ship version 0.11 on Friday.                               │                                               │
│                                                                      │                                               │
│ 내보내기 마이그레이션을 다시 확인합시다.                             │                                               │
│ Let's double-check the export migration.                             │                                               │
│                                                                      │                                               │
│ QA가 내일 최종 체크리스트를 실행합니다.                              │                                               │
│ QA will run the final checklist tomorrow.                            │                                               │
│─ Say · Korean → English ─────────────────────────────────────────────────────────────────────────────────────────────│
│                                                                                                                      │
│                                                                                                                      │
│                                                                                                                      │
│ i  Type what you want to say in Korean, Enter to translate                                                           │
│ 14:36 ━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━ now │
╰─────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes ─╯
                                                                                                Translate · Today $0.00
```

---

## 5. 미검증 항목 및 다음 단계

- **미검증**: 실제 터미널 창 실행·엔진(`rtt-pipeline` W1)·노트 저장/내보내기(`rtt-notes` W3)·타임라인 마커/호버(`rtt-tui` W2)와의 종단 통합은 W1~W4 병합 후 오케스트레이터 통합 단계에서 검증.
- **다음 단계**: 오케스트레이터 병합 및 후속 지시 대기.

---

## 6. 추가 과제 — langsync (LS-1~LS-3)

- **원인 해결**:
  - **LS-1** (`crates/rtt-tui/src/state/mod.rs`): `open_settings()`에서 `self.live.lang_panel = None;`을 추가해 Settings 팝업을 열 때 열린 F10 언어 칸을 적용 없이 닫음.
  - **LS-2** (`crates/rtt-tui/src/screens/live/keys.rs`, `screens/live/mod.rs`): `resolve_lang_panel_caption` 추출 및 `sync_lang_panel_with_languages()` 추가, `apply_languages_update()`에서 호출. 열린 F10 칸의 `original_caption`/`original_target`을 새 값으로 갱신하고, 사용자가 고르지 않은 값(`selected == 이전 original`)은 `selected`도 함께 갱신하되 사용자가 직접 고른 값은 유지.
  - **LS-3** (`crates/rtt-tui/tests/langsync_tests.rs`, 신규 3건, 기존 테스트·캡처 diff 0):
    1. `ls1_open_settings_closes_f10_panel_so_settings_target_change_is_not_reverted`: F10 열기 → Settings 열기(`open_settings`) → `Languages` target 변경 → Settings 닫기 → F10 닫힘 유지, 재열기 후 Enter 시 옛 값 `SetTarget` 미발생 확인.
    2. `ls2_languages_update_while_f10_open_updates_untouched_values_and_enter_is_noop`: F10 열린 상태에서 `Languages` 갱신 시 화면 표시가 새 값으로 바뀌고 Enter가 명령을 보내지 않음을 확인.
    3. `ls2_user_picked_values_in_f10_panel_survive_languages_update_and_apply_on_enter`: 사용자가 F10 칸에서 고른 target/caption은 `Languages` 갱신 뒤에도 유지되어 Enter로 해당 명령만 송출됨을 확인.
- **검증**: `pwsh -File scripts/check.ps1` 전체 통과(`langsync_tests` 3/3 포함, 기존 테스트·캡처 변경 0건).
