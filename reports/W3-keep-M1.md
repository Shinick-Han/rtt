# W3 Report — KEEP-M1 (칸별 끌어서 선택 · Ctrl+C · Ctrl+V)

## 1. 구현 요약

- **작업 위치**: `C:\Users\user\source\RTT\.worktrees\w4`, 브랜치 `rtt/w3-keep`
- **병합 기준**: `main` `cd0d669` (W2 M0/M1 + W1 M1) 병합 및 충돌 해결 완료
- **빌드 출력 경로**: `C:\Users\user\source\RTT\.worktrees\w4\target`
- **주요 구현 (`docs/keep-plan.md` 3.5)**:
  - **`crates/rtt-uicommon/src/clipboard.rs` · `src/lib.rs`**:
    - Win32 `CF_UNICODETEXT` 읽기 헬퍼 `read_text_from_clipboard() -> Option<String>` 추가(`OpenClipboard` → `GetClipboardData` → `GlobalSize`/`GlobalLock` → UTF-16 NUL 디코드 → `GlobalUnlock` → `CloseClipboard`), 크레이트 루트 재내보내기.
  - **`crates/rtt-tui/src/selection.rs` (신규)** · **`src/lib.rs`**:
    - `SelectablePane::{Translation, Notes, Say}`, `Selection { pane, anchor: (line, col), head: (line, col) }`, `SelectableLine`, `SelectableLines`, `PaneViewport`, `SELECTION_COPY_FEEDBACK_DURATION`(1500ms).
    - `annotate_wrapped_lines`: 원문과 줄바꿈 결과로부터 `(continued, join_with_space)`를 계산해 영어/띄어쓰기 한글 줄바꿈은 공백 1칸으로 잇고, 공백 없는 한글·긴 토큰 분할은 공백 없이 이으며, 명시적 개행·항목 경계는 `\n` 유지.
    - `extract_selected_text` · `selected_cell_range_for_line` · `apply_selection_highlight`: `unicode-width` 2칸 한글 폭 반영(반쪽 셀 걸침 시 온전한 글자 선택·강조), 우측 정렬(`Me`) 및 내어쓰기(`Notes`) `x_offset` 반영, `theme.selected()` 후처리 강조(매 프레임 0할당).
    - `sync_translation_selectable_lines` · `sync_notes_selectable_lines` · `build_say_selectable_lines`: 64비트 핑거프린트/버전 캐시로 줄 목록·폭이 바뀔 때만 `SelectableLines` 재구성(매 프레임 할당 금지).
    - `TuiState` 공개 API: `selection()`, `selected_text()`, `selection_time_range() -> Option<(Timestamp, Timestamp)>`, `clear_selection()`, `is_selection_copied()`, `pane_selectable_lines()`.
  - **`crates/rtt-tui/src/hit.rs`**:
    - `MouseInput::{SelectStart, SelectMove, SelectEnd}` 및 `MouseTracker::active_select()` 추가.
    - 칸 안에서 왼쪽 버튼을 누른 채 **1칸 이상 이동**해야 `SelectStart` 시작. 움직이지 않은 클릭은 기존 `Click`/`DoubleClick` 동작(초점·Say 항목 복사 등) 그대로 유지. 경계(`HitTarget::Splitter`) 끌기 및 `Shift`/`Ctrl`/`Alt` 수식키 무시(터미널 자체 선택) 유지.
  - **`crates/rtt-tui/src/screens/live/mouse.rs` · `say.rs`**:
    - 끌기 중 칸 좌우 밖으로 나가면 해당 칸 가장자리에 고정(옆 칸 침범 금지), 위·아래로 나가면 이벤트당 1줄씩 자동 스크롤.
    - `SayLinesCache`가 `SelectableLines`를 함께 캐시(`"Copied"` 임시 배지는 복사 텍스트에서 제외). `SayState::paste()`는 `\r\n`·`\n`·`\r`을 공백으로 바꾸고 제어문자 제거 후 500자(`MAX_SAY_INPUT_CHARS`)로 제한.
  - **`crates/rtt-tui/src/state/mod.rs` · `screens/settings/mod.rs` · `runner.rs` · `chrome/{mod,status_bar}.rs`**:
    - `Ctrl+C`: 선택이 있으면 복사(LiveSay 포함 최우선)·선택 해제·상태 줄에 1.5초 `Copied` 표시(`next_timer_deadline`/`tick` 연동). 선택이 없을 때 글자 입력 4곳(`Onboarding` 전 단계, `SettingsKeyInput`, `LiveSay`, `SessionsRename`)만 기존 종료 유지, 나머지 모든 컨텍스트(메인 탭·F10 언어 칸·Explorer·Settings 픽커/메뉴 등)는 복사 전용(종료 안 함).
    - `Esc`: 선택이 있으면 선택만 지우고 다른 `Esc` 동작(답장 닫기·Say 벗어나기 등) 미수행. 다른 곳 클릭·빈 공간 클릭·탭 전환·모달 열기 시 선택 해제.
    - 붙여넣기: Live 탭의 `Event::Paste` 및 `Ctrl+V`(한글 IME `Ctrl+ㅍ` 포함, `TuiAction::PasteFromClipboard` → `runner.rs`에서 `read_text_from_clipboard()`)는 Say에 초점 후 입력 줄에 삽입. Settings 탭 붙여넣기는 기존 동작 유지.
  - **`crates/rtt-tui/src/key_config.rs`**:
    - `find_fixed_conflict`의 `Ctrl+C` 소유 표시를 `"Quit"` → `"Copy"`로 갱신.
  - **W1 소유 파일 최소 변경**:
    - `screens/live/mod.rs`: W1의 `RowMeta { id, at, state, is_older }`를 그대로 재사용해 중복 `row_timestamps`를 제거하고, `rows_version`, `selection` 필드 및 `apply_history_loaded`/`apply_entry_upsert`/`apply_history_older`/`apply_notes_update`/`clear_live`/`retain_rows_from_floor` 동기화만 연결.
    - `screens/live/render.rs` · `screens/live/notes.rs`: `SelectableLines` 동기화 및 `apply_selection_highlight` 호출만 추가.
- **규칙 확인**: 제품 함수 모두 150줄 이하, `too_many_arguments` 신규 추가 0건, 매 프레임 신규 할당 없음, 기존 캡처·비선택 렌더 결과 무변경.

### 1.1 `main` (`cd0d669`, W1 M1) 병합 충돌 해결 방식

`git merge main` 시 발생한 4개 파일(`screens/live/{mod,notes,render}.rs`, `state/mod.rs`)의 충돌을 W1의 모든 동작(옛 기록 묶음 K-2, 날짜/`── Earlier ──` 구분선, `Loading earlier…`/`Start of saved history` 배너, 보던 줄 고정, 이전 노트 표시, `Ctrl+S` 저장 칸)을 그대로 살리면서 W3 선택·복사 기능을 그 위에 얹는 방식으로 해결했습니다. `screens/live/mod.rs`에서는 중복 `row_timestamps`를 제거하고 W1의 `RowMeta.at`을 직접 사용해 옛 기록과 현재 실행 기록 모두의 시각을 1:1로 연동했으며, `apply_history_older` 앞쪽 삽입 시 선택 앵커를 행 기준 `(row_index + kept, offset)`으로 재매핑하도록 연결했습니다. `screens/live/render.rs`와 `selection.rs`에서는 상단 배너·날짜/Earlier 구분선 및 뒤따르는 빈 줄을 `copyable: false`로 `SelectableLines`에 포함시켜 화면 줄 번호를 1:1로 맞추되, 복사(`extract_selected_text`) 시에는 배너·구분선 텍스트를 제외하고 `selection_time_range()`는 옛 기록 줄의 `at`까지 포함해 반환하도록 맞췄습니다. `screens/live/notes.rs`와 `selection.rs`는 현재 표시 중인 `&NotesView`(이전 노트 포함, `id: None`이면서 내용이 있는 경우 포함)를 그대로 선택·강조하도록 일치시켰고, `state/mod.rs`·`screens/settings/mod.rs`에서는 `LiveSave` 모달이 열려 있는 동안 번역 칸 선택을 유지하고 `Esc`가 선택 대신 `LiveSave`를 먼저 닫으며 붙여넣기를 차단하도록 조정했습니다.

---

## 2. 승인된 기존 테스트 단언 변경 표 및 W1 M2용 README 전달 항목

### 2.1 기존 테스트 단언 변경 (오케스트레이터 승인 1)·3), 삭제 0건)

| 파일 | 줄 | 변경 전 | 변경 후 |
|---|---|---|---|
| `crates/rtt-tui/src/screens/live/tests.rs` | 109–123 | `LiveIdle`에서 `Ctrl+C` → `UiCommand::Quit` | `q`/`Q`/`ㅂ` → `UiCommand::Quit` 유지, `Ctrl+C`(선택 없음) → `(false, TuiAction::None)` |
| `crates/rtt-tui/src/screens/live/tests.rs` | 725–736 | `LangPanel`에서 `Ctrl+C` → `UiCommand::Quit` | `LangPanel`에서 `Ctrl+C` → `(false, TuiAction::None)`, `Esc` 닫기 후 `q` → `UiCommand::Quit` 단언 추가 |
| `crates/rtt-tui/tests/onboard_ui_tests.rs` | 946–969 | `SettingsOverview`에서 `Ctrl+C` → `UiCommand::Quit` | `SettingsOverview`에서 `q` 무시·`Ctrl+C` → `(false, TuiAction::None)`, `Tab`으로 Live 복귀 후 `q` → `UiCommand::Quit` 단언 추가(`SettingsKeyInput`·Onboarding `Ctrl+C` 종료 단언은 그대로 유지) |
| `crates/rtt-tui/tests/key_rebinding_tests.rs` | 218–224 | `clear = "Ctrl+C"` 충돌 문구 `(already used by Quit)` | `(already used by Copy)` |

### 2.2 W1 M2용 README 갱신 전달 문구

W3는 소유표(4장)에 따라 `README.md`를 직접 수정하지 않았습니다. W1 M2에서 아래 두 곳을 반영해 주세요.

1. `README.md` Key bindings 표 (126·137행 부근):
   - `| \`Ctrl+C\` | Copy the selected text in the \`Live\` translation, notes, or Say list pane (exits only in text-input screens such as first-run setup, API key entry, Say input, and session rename) |`
   - `| \`Ctrl+V\` | Paste clipboard text into the \`Live\` Say input line |`
   - `| \`Esc\` | Clear active text selection, or close the reply panel or active overlay |`
   - 기존 137행 `| \`q\` / \`Ctrl+C\` | Quit |` → `| \`q\` | Quit |`
2. `crates/rtt-tui/README.md` Key bindings 표 (60·62행 부근):
   - 기존 60행 `| \`q\`, \`Q\`, \`Ctrl+C\` | Quit |` → `| \`q\`, \`Q\` | Quit |` + `Ctrl+C` 복사·`Ctrl+V` 붙여넣기 행 추가.
   - 기존 62행(`Mouse capture is not enabled...`)은 현재 마우스 지원 + `Shift`+끌기 터미널 선택 유지 설명으로 갱신 권장.

---

## 3. 테스트 및 검증 결과

`pwsh -NoProfile -File scripts/check.ps1` 실행 결과 (`main` `cd0d669` 병합 후 기준):

| 검사 | 결과 | 측정값 |
|---|---|---|
| `cargo fmt --check` | 통과 | 위반 0건 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 통과 | 경고 0건 |
| `cargo test --workspace` | 통과 | 총 **707 passed**, 0 failed |
| `node scripts/sync-version.mjs --check` | 통과 | `0.9.0` 일치 |
| `node scripts/check-hangul.mjs` | 통과 | 158개 파일 위반 0건 |
| `node scripts/check-deps.mjs` | 통과 | `rtt-tui` 의존성 정상 |

### 신규 추가 테스트 (총 14개)

- `crates/rtt-uicommon/src/clipboard.rs` (1):
  - `wide_roundtrip_handles_ascii_korean_and_nul_truncation`
- `crates/rtt-tui/src/selection.rs` (2):
  - `annotate_wrapped_lines_distinguishes_spaces_unbroken_korean_and_newlines`
  - `extract_selected_text_handles_hangul_width_and_continuation_joining`
- `crates/rtt-tui/src/state/tests.rs` (1):
  - `i5_ctrl_c_quits_only_in_text_input_contexts_and_is_copy_only_elsewhere` (전체 `ALL_CONTEXTS`(새 `KeyContext::LiveSave` 포함) 불변식 + `LiveSay` 선택 우선 복사 검증)
- `crates/rtt-tui/src/runner.rs` (1):
  - `apply_tui_action_paste_from_clipboard_reads_and_pastes_into_say` (클립보드 리더 주입으로 OS 클립보드 미접촉 검증)
- `crates/rtt-tui/tests/keep_selection_tests.rs` (9):
  - `w3_drag_requires_one_cell_movement_and_preserves_plain_click_splitter_and_shift`
  - `w3_drag_clamps_to_pane_edges_and_scrolls_one_line_when_dragging_outside_vertically`
  - `w3_selection_survives_new_captions_and_scrolling_without_per_frame_realloc`
  - `w3_hangul_width_wrapped_joining_ctrl_c_status_bar_copied_and_esc`
  - `w3_notes_and_say_list_selection_copy_cleanly`
  - `w3_paste_on_live_tab_focuses_say_replaces_newlines_caps_500_and_keeps_settings_paste`
  - `w3_selection_time_range_returns_inclusive_entry_timestamps_for_translation_only`
  - `w3_older_history_dividers_and_banners_omit_chrome_on_copy_and_return_older_timestamps`
  - `w3_previous_note_selection_and_live_save_preserves_selection`

---

## 4. 미검증 항목

- 실제 OS 클립보드(`OpenClipboard`/`GetClipboardData`) 왕복과 실제 터미널 창에서의 마우스 끌기·`Shift+끌기` 동작: 이 PC 규칙(창 띄우기 금지·사용자 클립보드 오염 금지)에 따라 미검증. 대신 UTF-16 NUL 디코딩 단위 테스트, 주입 클립보드 리더 테스트, `TestBackend` 버퍼 + `MouseTracker` 통합 테스트로 로직 검증 완료.

---

## 5. 다음 단계 / 비고

- W3 KEEP-M1 및 `main`(`cd0d669`, W1 M1) 병합 완료. 오케스트레이터의 `main` 병합 및 다음 지시를 대기합니다.
- W1 M2에서 `SavePanelState`를 열 때 `TuiState::selection_time_range()`와 `Selection::line_count()`를 바로 연결할 수 있으며, `Ctrl+S`를 눌러 저장 칸을 열어도 기존 번역 칸 선택이 유지됩니다.
