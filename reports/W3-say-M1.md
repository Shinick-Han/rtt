# W3 Report — SAY-M1 (Say 칸 화면·입력·키)

## 1. 구현 요약

- **기준 커밋**: `fcf2699` (`main` 병합: W2 M0 `rtt-core` 공용 계약 타입)
- **구현 커밋**: `79c110c` (`w3: add Say pane UI, input editor, LiveSay keymap, and say rebinding (SAY-M1)`)
- **오케스트레이터 질문 결정 (C) 반영**:
  - `TuiState` 내부 스위치 `say_pane_enabled` (기본 `false`, 공개 접근자 `say_pane_enabled()` / `set_say_pane_enabled(bool)`)로 M1에서 기본 렌더링을 가려 기존 통합 테스트 파일(`tests/*.rs`)과 기존 캡처 파일(`reports/W1-liveui-captures.md`, `reports/W3-review-captures.md` 등)을 일절 수정하지 않음.
  - `render_framed_live`의 임시 6줄 부착(경계 1 + 안쪽 5, `content_h >= 12`일 때만 표시해 번역 최소 6줄 보장)과 `render_say_content(text: Rect, sb: Rect, state, buf)` 단일 함수 호출 계약을 완성해 M2 W1이 스위치 전환 및 `live_layout` 교체만 하면 바로 연결되도록 준비함.
- **소유 경로 변경**:
  - `crates/rtt-tui/src/screens/live/say.rs` (신규): `SayState`, `SayEntry`, `resolve_say_languages`(3.2 언어 규칙 6가지), `say_border_label`(` Say · Korean → English `), `layout_input_window`(한글 2칸 폭·가로 스크롤·더블폭 경계 스냅), `SayLinesCache`(목록 줄 캐시로 프레임당 재할당 방지), `render_say_content(text, sb, state, buf)`.
  - `crates/rtt-tui/src/screens/live/keys.rs`, `crates/rtt-tui/src/keymap.rs`, `crates/rtt-tui/src/key_config.rs`:
    - `KeyContext::LiveSay`(Global 상속) 및 바인딩(`Enter` 보내기, `Esc` 나가기, `←/→/Home/End` 커서, `Backspace/Delete`, `Ctrl+U`/`Ctrl+ㅕ` 줄 지우기, `↑/↓` 목록 스크롤)과 하단 안내 줄(`Enter Send · ↑↓ Scroll · Ctrl+U Clear · Esc Back`).
    - 바꿀 수 있는 동작 `RebindableAction::Say`(이름 `"say"`, 기본 `"i"`, 두벌식 `'ㅑ'`, 총 10개) 추가 및 `rtt --keys`·충돌 검사 반영(`LiveSay`의 고정 `Ctrl+U`도 Global 충돌 대상에 포함).
  - `crates/rtt-tui/src/state/mod.rs`, `crates/rtt-tui/src/screens/live/mod.rs`, `crates/rtt-tui/src/screens/live/mouse.rs`, `crates/rtt-tui/src/hit.rs`, `crates/rtt-tui/src/lib.rs`:
    - `LiveFocus::Say` 추가(노트 칸 숨김 시에도 `Say` 초점 유지), `HitTarget::{SayPane, SayEntry(usize)}` 끝에 추가.
    - `UiUpdate::Compose { id, state }` 반영, `ClearLive`와 독립 유지, 클릭 복사(`TuiAction::CopyToClipboard` + `Copied` 1초 타이머) 및 휠 스크롤(초점 유지).
    - `KeyContext::LiveSay`에서 일반 문자(`KeyCode::Char` without Ctrl/Alt)는 바인딩 밖 입력 경로(`handle_say_char`)로 먼저 보내 `q`/`ㅂ`/`n`/`ㅜ`/`1` 등 모든 글자 단축키가 입력으로만 처리되도록 격리하고, Global F키(`F2`/`F3`/`F4`/`F8`/`F9`)·`Tab`·`Ctrl+C`는 그대로 동작.
  - `crates/rtt-tui/src/chrome/mod.rs`: `render_framed_live` 맨 아래 임시 6줄 자리에 `render_say_content(text, sb, state, buf)` 한 함수로 부착, `render_framed` 끝에서 `Frame::set_cursor_position` 호출.
  - `crates/rtt-tui/src/state/tests.rs`: `keymap_invariants` I-1~I-3에 `KeyContext::LiveSay` 포함 + `i4_live_say_never_triggers_live_or_global_plain_character_bindings` 불변식 추가.
  - `crates/rtt-tui/tests/say_ui_tests.rs` (신규): 6장 W3 테스트 8개 추가.
  - `README.md`: `## Say` 절, `## Key bindings`의 `i` 줄, `## Keys` 표의 `say` 줄(10개) 갱신.

---

## 2. 규칙 ↔ 테스트 표

| 규칙 / 항목 | 구현 위치 | 테스트 | 결과 |
|---|---|---|---|
| 3.2 언어 결정 6가지 + 경계 줄 ` Say · Korean → English ` | `screens/live/say.rs` (`resolve_say_languages`, `say_border_label`), `chrome/mod.rs` | `say_ui_tests::w3_say_focus_esc_click_languages_and_height_threshold` | 통과 |
| 3.4 입력 편집(한글 2칸 폭·커서·가로 밀기·더블폭 경계 스냅·500자 절단) | `screens/live/say.rs` (`SayState`, `layout_input_window`, `MAX_SAY_INPUT_CHARS`) | `say_ui_tests::w3_say_input_editing_hangul_width_cursor_horizontal_scroll_and_500_char_cap`, `screens::live::say::tests::layout_input_window_snaps_past_straddling_hangul_and_keeps_cursor_in_bounds` | 통과 |
| 3.4 Enter 빈 줄/공백 무시, `ComposeId` 1부터 채번, 목록 30개 제한, `UiUpdate::Compose` 반영 | `screens/live/say.rs` (`submit`, `apply_compose`, `MAX_SAY_ENTRIES`), `screens/live/mod.rs` | `say_ui_tests::w3_say_enter_ignores_empty_and_caps_list_at_30_with_compose_updates` | 통과 |
| 3.4 `LiveSay`에서 `n`·`1`·`ㅜ`·`q`·`ㅂ` 등 모든 글자 바인딩이 입력이 됨 + Global F키 유지 | `state/mod.rs` (`handle_key`), `screens/live/keys.rs` (`LIVE_SAY_BINDINGS`) | `state::tests::keymap_invariants::i4_live_say_never_triggers_live_or_global_plain_character_bindings`, `say_ui_tests::w3_say_live_say_types_n_1_jamo_q_and_keeps_global_f_keys` | 통과 |
| 3.4 초점(`i`/`ㅑ`/클릭 진입, `Esc` 복귀, 초안 보존, `content_h < 12` 숨김) | `screens/live/mod.rs`, `screens/live/mouse.rs`, `chrome/mod.rs` | `say_ui_tests::w3_say_focus_esc_click_languages_and_height_threshold` | 통과 |
| 3.4 `Frame::set_cursor_position` 커서 위치 설정(한글 2칸 이동·비초점 해제) | `screens/live/say.rs`, `chrome/mod.rs` (`render_framed`) | `say_ui_tests::w3_say_sets_terminal_cursor_position_for_hangul_and_clears_when_unfocused` | 통과 |
| 3.4 클릭 복사 + `Copied` 1초 만료, 휠/↑↓ 스크롤, `ClearLive` 독립 | `screens/live/say.rs`, `screens/live/mouse.rs`, `state/mod.rs` (`tick`, `next_timer_deadline`) | `say_ui_tests::w3_say_click_copy_wheel_scroll_and_clear_live_preserves_say_list` | 통과 |
| 3.4 키맵 불변식 I-1~I-3 (`LiveSay` 포함) | `keymap.rs`, `screens/live/keys.rs`, `state/tests.rs` | `state::tests::keymap_invariants::{i1,i2,i3}_*` | 통과 |
| 3.4 `say` 키 바꾸기(10개)·두벌식·안내 줄 키 반영·충돌·`rtt --keys` | `key_config.rs`, `screens/live/say.rs` | `say_ui_tests::w3_say_key_rebinding_conflicts_placeholder_and_cli_keys` | 통과 |
| 5장 프레임당 재할당 억제(목록 줄 캐시) | `screens/live/say.rs` (`SayLinesCache`) | `screens::live::say::tests::say_line_cache_reuses_entries_until_version_width_theme_or_copied_changes` | 통과 |

---

## 3. 새로 추가한 `unsafe` 블록 목록과 SAFETY 근거

없음 (`crates/rtt-tui`는 `#![forbid(unsafe_code)]` 유지, 0건).

---

## 4. 실제로 돌린 검증과 결과 (및 Live 캡처 전후)

- **빌드 출력 경로**: `C:\Users\user\source\RTT\.worktrees\w4\target`
- **테스트 수**: 전체 워크스페이스 **`635 passed, 0 failed, 17 ignored`** (M1 신규 추가: 단위 테스트 4개(`say.rs` 3 + `keymap_invariants::i4` 1) + 통합 테스트 8개(`tests/say_ui_tests.rs`) = 순증 +12).
- **품질 게이트 (`pwsh -NoProfile -File scripts/check.ps1`)**:
  1. `cargo fmt --check` → **통과**
  2. `cargo clippy --workspace --all-targets -- -D warnings` → **통과** (경고 0, 신규 `too_many_arguments` 0)
  3. `cargo test --workspace` → **통과** (`635 passed, 0 failed, 17 ignored`)
  4. `node scripts/sync-version.mjs --check` → **통과** (`0.8.0`)
  5. `node scripts/check-hangul.mjs` → **통과** (`no Hangul in 154 files`)
  6. `node scripts/check-deps.mjs` → **통과** (`rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon`)
- **소유·금지 규칙 확인**: `layout.rs`·`rtt-session`·기존 통합 테스트 파일·기존 캡처 파일 무변경, `hit.rs`는 끝 변형 추가만 수행, 실제 창·장치·라이브 캡션·LLM·노트 CLI·push·npm 호출 0건.

### Live 화면 캡처 전후 (`say_pane_enabled = false` vs `true`, `TestBackend`)

#### 120×30 — 전 (`say_pane_enabled = false`)

```text
╭ Live · Sessions · Settings ──────────────────────────────────────────────────────────────────────────────────────────╮
│                                                                      │ Notes                                         │
│                                                                      │                                               │
│                                                                      │ Key points appear here a few minutes into a   │
│                                                                      │ conversation.                                 │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│ 내일 오전으로 릴리스 점검을 옮겨도 될까?                             │                                               │
│ Can we move the release check to tomorrow morning?                   │                                               │
│                                                                      │                                               │
│ 좋아, 오늘 밤에 수정된 체크리스트 공유할게.                          │                                               │
│ Sure, I will share the updated checklist tonight.                    │                                               │
╰─────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes ─╯
                                                                                 Translate English→Korean · Today $0.04
```

#### 120×30 — 후 (`say_pane_enabled = true`, Say 초점 + 번역 결과 + 입력 중)

```text
╭ Live · Sessions · Settings ──────────────────────────────────────────────────────────────────────────────────────────╮
│                                                                      │ Notes                                         │
│                                                                      │                                               │
│                                                                      │ Key points appear here a few minutes into a   │
│                                                                      │ conversation.                                 │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│                                                                      │                                               │
│ 내일 오전으로 릴리스 점검을 옮겨도 될까?                             │                                               │
│ Can we move the release check to tomorrow morning?                   │                                               │
│                                                                      │                                               │
│ 좋아, 오늘 밤에 수정된 체크리스트 공유할게.                          │                                               │
│ Sure, I will share the updated checklist tonight.                    │                                               │
│─ Say · Korean → English ─────────────────────────────────────────────────────────────────────────────────────────────│
│                                                                                                                      │
│                                                                                                                      │
│ 오전 10시에 잠깐 볼 수 있을까?                                                                                       │
│ Could we meet briefly at 10 AM?                                                                                      │
│ › 지금 화면 공유할게                                                                                                 │
╰─────────────────────────────────────────────────────────────────── Enter Send · ↑↓ Scroll · Ctrl+U Clear · Esc Back ─╯
                                                                                 Translate English→Korean · Today $0.04
```

#### 80×24 — 전 (`say_pane_enabled = false`)

```text
╭ Live · Sessions · Settings ──────────────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ 내일 오전으로 릴리스 점검을 옮겨도 될까?                                     │
│ Can we move the release check to tomorrow morning?                           │
│                                                                              │
│ 좋아, 오늘 밤에 수정된 체크리스트 공유할게.                                  │
│ Sure, I will share the updated checklist tonight.                            │
│─ Notes ──────────────────────────────────────────────────────────────────────│
│ Key points appear here a few minutes into a conversation.                    │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.04
```

#### 80×24 — 후 (`say_pane_enabled = true`, Say 초점 + 번역 결과 + 입력 중)

```text
╭ Live · Sessions · Settings ──────────────────────────────────────────────────╮
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│ 내일 오전으로 릴리스 점검을 옮겨도 될까?                                     │
│ Can we move the release check to tomorrow morning?                           │
│                                                                              │
│ 좋아, 오늘 밤에 수정된 체크리스트 공유할게.                                  │
│ Sure, I will share the updated checklist tonight.                            │
│─ Notes ──────────────────────────────────────────────────────────────────────│
│ Key points appear here a few minutes into a conversation.                    │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│─ Say · Korean → English ─────────────────────────────────────────────────────│
│                                                                              │
│                                                                              │
│ 오전 10시에 잠깐 볼 수 있을까?                                               │
│ Could we meet briefly at 10 AM?                                              │
│ › 지금 화면 공유할게                                                         │
╰─────────────────────────── Enter Send · ↑↓ Scroll · Ctrl+U Clear · Esc Back ─╯
                                         Translate English→Korean · Today $0.04
```

---

## 5. 미검증 항목

- **미검증**: 실제 Windows Terminal에서 한국어 IME 조합 중인 글자(preedit)가 `Frame::set_cursor_position` 위치에 표시되는 실기 동작 (규칙상 실제 창을 띄우지 않고 `TestBackend`의 `terminal.get_cursor_position()` 좌표 검증으로 대체함).
- **미검증**: 실제 백엔드(`rtt-pipeline` + `rtt-llm`, W2 M1 범위)와의 종단 간 `UiCommand::Compose` → `UiUpdate::Compose` 왕복 및 `say_pane_enabled` 기본 활성화·`live_layout` 연동(M2 W1 범위).
