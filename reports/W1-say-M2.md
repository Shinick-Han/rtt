# W1 보고서 — 칸 배치 연결·경계 끌기 저장·README·0.9.0 M2 (SAY-M2)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- Branch: `rtt/w1-say`
- Base: `main` (`b96337f`, W1 M1 + W3 M1 + W2 M1 병합 완료)
- Code commit: `657cd58` — `w1: wire live_layout, splitter drag persistence, README Pane sizes, and version 0.9.0`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`

---

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료 (`docs/say-plan.md` 3.5, 4장 W1 M2, 6장 W1(M2) 및 오케스트레이터 M2 지시 전체)

1. **`main` 병합 (`b96337f`) 및 `render_framed_live` → `live_layout` 교체**:
   - `crates/rtt-tui/src/chrome/mod.rs`: `render_framed_live`가 `layout::live_layout`으로 Translation·Notes·Say 및 `splitters` 사각형을 계산하고, W3의 임시 6줄 자리에 있던 `render_say_content` 호출을 `layout.say` 사각형으로 대체(`render_framed_live_only`/`side_by_side`/`stacked` 제거, `render_framed_live` 62줄 + `render_live_splitter` 48줄).
   - `crates/rtt-tui/src/screens/live/mod.rs`: `say_pane_enabled` 기본값을 `false` → `true`로 전환해 Say 칸을 기본 표시하고, 공간 부족 시 숨김 규칙은 `live_layout`이 전담.
   - 각 경계(`NotesWidth` `│`, `NotesHeight` `─ Notes ─`, `SayHeight` `─ Say · … ─`)를 `HitTarget::Splitter(Splitter)`로 마지막에 등록해 경계 클릭이 인접 칸 초점을 바꾸지 않도록 보장.
2. **끌기·저장(뗄 때 1회)·두 번 누름 되돌리기·창 크기 변경 연결**:
   - `crates/rtt-tui/src/screens/live/mouse.rs`: `mouse_live_splitter`(61줄, `mouse_live` 137줄) 추가.
     - `DragStart`: `active_drag` 기록(초점 불변, 저장 안 함).
     - `DragMove`: `drag_splitter_pct`로 즉시 `pane_sizes` 갱신 및 화면 재그리기(**끄는 동안 `pending_layout_save` 설정 안 함 = `tui.json` 쓰기 0회**).
     - `DragEnd`: 실제 이동이 있었던 경우에만 `pending_layout_save = Some(pane_sizes)` 설정(**뗄 때 1회 저장**).
     - `DoubleClick` on `HitTarget::Splitter(s)`: 해당 경계 값만 기본으로 되돌리고 `pending_layout_save` 1회 설정(다른 경계의 사용자 값은 보존, 초점 불변).
   - `crates/rtt-tui/src/state/mod.rs`: `DragMove`/`DragEnd`와 `HitTarget::Splitter(_)`를 `mouse_live`로 라우팅하고, 탭 전환(`select_tab`)·마우스 비활성화(`set_mouse_enabled(false)`) 시 `active_drag` 초기화.
   - `crates/rtt-tui/src/runner.rs` & `crates/rtt-runtime/src/app.rs`:
     - 시작 시 `load_tui_config(data_dir).config.layout`을 `PaneSizes::from_optional`로 불러 `TuiLoopParams::pane_sizes` → `TuiState::set_pane_sizes` 적용(`tui.json` 알림은 기존 `prepared.config_notices` 경로로 전달됨).
     - `persist_layout_config`(내부 `update_tui_layout_config` 호출, 모르는 최상위/하위 키 보존, 깨진 파일 보호) 추가 및 `TuiLoopRunner::handle_input_outcome`에서 `take_pending_layout_save()` 소비 시 1회 저장.
     - `Event::Resize` 시 진행 중 드래그를 취소하고 다시 그려 저장 값을 바꾸지 않은 채 퍼센트 재적용·최소 크기 클램핑 수행.
3. **M2 테스트 4건 추가 및 기존 높이·좌표 의존 테스트 조정**:
   - `crates/rtt-tui/tests/say_layout_tests.rs`에 4건 추가(총 13건):
     - `m2_drag_updates_screen_immediately_and_writes_once_on_release` (드래그 중 쓰기 0회·즉시 화면 갱신·뗄 때 1회 저장·모르는 키 보존·초점 불변)
     - `m2_double_click_splitter_resets_only_that_value_and_writes_once` (두 번 누름 시 해당 경계만 초기화·1회 저장·타 경계 유지)
     - `m2_window_resize_reapplies_percentages_and_clamps_without_saving` (창 크기 변경 시 최소 크기 클램핑·숨김 순서·저장값 불변·쓰기 0회·`mouse: false` 저장값 적용 및 드래그 무시)
     - `m2_live_captures_at_80x24_120x32_and_52x16_and_default_notes_equivalence` (`120×32`·`80×24`·`52×16` Live 캡처 및 기본 노트 크기 동일성 검증)
   - Say 기본 표시로 높이·좌표가 달라진 기존 테스트 조정(단언 삭제 0건, 아래 3.3 표에 전수 기록).
   - Live 캡처 갱신: `reports/W1-liveui-captures.md`(전부 Live 절)와 `reports/W3-review-captures.md`(1~2절 Live만 갱신, 3~5절 Settings는 바이트 단위 무변경). `reports/W1-en-captures.md`·`reports/W3-notes-captures.md` 무변경.
4. **README `Pane sizes` 절 및 버전 `0.9.0`**:
   - `README.md`: `## Pane sizes` 절 추가(경계 끌기·두 번 누름 되돌리기·최소 크기 및 숨김 순서·`mouse: false`·`tui.json` `"layout"` 키 표 및 예시·알림 동작) 및 `## Mouse`의 `Live` 칸 언급에 `Say` 반영.
   - `Cargo.toml`(`[workspace.package] version = "0.9.0"`), `package.json`(`node scripts/sync-version.mjs`로 `0.9.0` 동기화), `Cargo.lock` 갱신.

### 미완료 / 미검증 항목
- 실제 창/TTY·장치·라이브 캡션·LLM·노트 CLI 실행, 릴리스 빌드/`npm-smoke`/설치/게시: **미검증** (지시서 금지 / 오케스트레이터 단계).

---

## 2. `check.ps1` 실행 결과

커밋 `657cd58` 기준 `pwsh -NoProfile -File scripts/check.ps1` 실행 결과:

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.49s
==> cargo test --workspace
    Total: 669 passed, 0 failed, 17 ignored
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.9.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 155 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

---

## 3. 인수 기준별 통과 여부와 측정값

### 3.1 수용 기준 요약

| 기준 | 결과 | 측정값 / 근거 |
|---|---|---|
| `scripts/check.ps1` 통과 | **통과** | fmt 0 diff, clippy `-D warnings` 0 warnings, `cargo test --workspace` **669 passed, 0 failed, 17 ignored** (M2 신규 +4건), `sync-version` `0.9.0`, `check-hangul` 155 files clean, `check-deps` 4 deps OK |
| 함수 길이 ≤ 150줄 / `too_many_arguments` 신규 0건 | **통과** | `chrome/mod.rs` `render_framed_live` 62줄·`render_live_splitter` 48줄, `screens/live/mouse.rs` `mouse_live` 137줄·`mouse_live_splitter` 61줄, `runner.rs` 최대 `run_tui_app` 126줄, `layout.rs` 최대 `drag_splitter_pct` 62줄; 신규 `too_many_arguments` 0건 |
| 끄는 동안 `tui.json` 미쓰기 / 뗄 때 1회 / 더블클릭 1회 | **통과** | `m2_drag_updates_screen_immediately_and_writes_once_on_release`, `m2_double_click_splitter_resets_only_that_value_and_writes_once` 검증 통과 |
| 창 크기 변경 시 저장 값 미변경·최소 크기 클램핑 | **통과** | `m2_window_resize_reapplies_percentages_and_clamps_without_saving` 검증 통과 |
| 캡처 파일 비-Live 절 무변경 | **통과** | Python 바이트 비교: `reports/W3-review-captures.md` 3~5절(Settings) `main`과 100% 바이트 동일; `W1-en-captures.md`·`W3-notes-captures.md` 무변경; `W1-liveui-captures.md`는 전부 Live 절 |
| 버전 `0.9.0` 동기화 | **통과** | `Cargo.toml`·`package.json`·`Cargo.lock` 전부 `0.9.0`, `node scripts/sync-version.mjs --check` 통과 |

### 3.2 사용자 `layout` 값이 없을 때 노트 크기가 전과 같다는 근거

`PaneSizes::default()`는 `notes_width_custom = false`, `notes_height_custom = false`를 유지한다. `live_layout`(`crates/rtt-tui/src/layout.rs`)은 Say 칸이 차지한 높이를 뺀 상단 영역 `upper`에 대해 기존 `render_framed_live`와 **동일한 정수 수식**을 적용한다:

1. **넓은 화면 (`interior.width >= 100`)**:
   - 기존 식 (`chrome/mod.rs`): `notes_box_w = ((inner_w * 40) / 100).max(36)`
   - M2 `compute_wide_upper` (`!notes_width_custom`): `((upper.width * 40) / 100).max(36)` (단 `upper.width == interior.width == inner_w`)
   - 예: `120×32` (`inner_w = 118`) → `((118 * 40) / 100).max(36) = 47`, 경계 `sep_x = 1 + (118 - 47 - 1) = 71` (전과 100% 동일).
   - `say_layout_tests::legacy_notes_dimensions_match_existing_calculation_when_no_user_values`에서 `inner_w ∈ {100, 101, 118, 120, 150, 200}` × `inner_h ∈ {7, 12, 21, 29, 50}` 전수 일치 확인.
2. **좁은 화면 (`interior.width < 100`)**:
   - 기존 식 (`chrome/mod.rs`): `notes_h = ((available_h * 35) / 100).clamp(5, 12)`, `live_h = available_h - (notes_h + 1) >= 6`일 때만 표시.
   - M2 `compute_narrow_upper` (`!notes_height_custom`): Say가 차지한 높이(`say_h + 1`)를 뺀 나머지 `upper_h`에 대해 정확히 `((upper_h * 35) / 100).clamp(5, 12)`와 `live_h >= 6` 조건을 그대로 적용.
   - 예: `80×24` (`content_h = 21`) → Say = `5 + 1 = 6`, 나머지 `upper_h = 15` → `((15 * 35) / 100).clamp(5, 12) = 5`, 번역 `9`줄 (`sep_notes_y = 10`, `sep_say_y = 16`, 노트 안쪽 `5`줄).
   - 예: `52×16` (`content_h = 13`) → Say = `3 + 1 = 4`, 나머지 `upper_h = 9` → `live_h = 9 - 6 = 3 < 6`이므로 3.5 규칙에 따라 노트 먼저 숨김.
   - Say가 없는 경우(`show_say = false`) `upper_h == interior.height`이므로 `inner_w ∈ {38, 50, 78, 99}` × `inner_h ∈ 6..=45` 전수 일치 확인(`legacy_notes_dimensions_match_existing_calculation_when_no_user_values`).

### 3.3 Say 기본 표시로 조정한 기존 테스트 표 (단언 삭제 0건)

| 파일:줄 | 테스트 | 전 → 후 | 이유 |
|---|---|---|---|
| `crates/rtt-tui/src/screens/live/tests.rs:777,802` | `renders_all_four_entry_states_and_current_bold_emphasis` | 렌더 높이 `80×24` → `80×32` | Say 칸 추가로 `80×24`에서 번역 영역이 9줄이 되어 4개 항목(11줄) 중 첫 항목이 위로 밀림; 창 높이만 늘려 모든 원래 단언 유지 |
| `crates/rtt-tui/src/screens/live/tests.rs:985` | `renders_scrollbar_only_when_scrolled_up_and_reserves_inner_column` | `height = 14` → `height = 12` | `height = 14`(`content_h = 11`)에서 Say가 `y=8..=11`을 차지해 `y=8`이 `"─"` 경계선이 됨; `height = 12`(`content_h = 9`)로 Say가 숨겨져 `1..=(height-3)` 전체 번역 칸 스크롤바 단언 그대로 유지 |
| `crates/rtt-tui/src/state/tests.rs:780,835-848` | `renders_dark_and_light_theme_roles_without_dim_or_background` | 렌더 높이 `80×20` → `80×26`, 하단 경계/상태줄 `18`/`19` → `buf.area.height - 2` / `- 1` | Say 칸이 하단을 차지해 2개 항목+답장+오류 알림이 `80×20`에 다 안 들어감; 높이만 늘려 모든 테마 색·굵기 단언 그대로 유지 |
| `crates/rtt-tui/src/state/tests.rs:1077-1092` | `r4_3_reserves_blank_row_above_alert_in_framed_and_narrow_layouts_only_when_present` | `80×14` 프레임 내 알림 `y=11`→`7`, 빈 줄 `y=10`→`6`, 마지막 줄 `y=9`→`5`, 알림 없을 때 `y=11`→`7` | `80×14`(`content_h = 11`)에서 Say가 `y=8..=11`(경계+3줄)을 차지해 번역 칸 끝이 `y=7`로 이동; Say 표시 상태에서도 R4-3 빈 줄 규칙 유지 검증 |
| `crates/rtt-tui/tests/liveui_m1_tests.rs:166,172-182` | `ut4_layouts_side_by_side_stacked_six_row_rule_and_frameless` | `80×24` `notes_lbl_y` `14`→`10`; 좁은 `52`폭 스택 노트 검증을 `52×20`(`sep52_y = 7`)로 수행하고 `52×16`은 노트 우선 숨김+Say 표시 단언 추가 | `80×24`는 Say(6줄) 위 `upper_h=15` 중 `notes_h=5` → `sep_y=10`; `52×16`은 `upper_h=9`로 3.5 규칙상 노트를 먼저 숨기므로 `52×20`에서 좁은 폭 노트 단언 보존 |
| `crates/rtt-tui/tests/liveui_m1_tests.rs:574-634` | `ut4_live_screen_captures_at_120x30_80x24_and_52x16` | `52×16`(`h < 20`)에서 노트 단언 대신 노트 숨김+Say 표시 검증; `Writing summary…` 헤더 단언 `w >= 80` → `w >= 120` | `52×16`은 3.5 규칙상 노트 먼저 숨김; `80×24`에서 노트가 5줄(본문 4줄)이라 스트리밍 요약 마지막 4줄(`Overview` 포함)이 보이고 `Writing summary…`는 1줄 위로 스크롤됨 |
| `crates/rtt-tui/tests/notes_ui_tests.rs:371,373` | `nt9_notes_tab_scroll_follow_and_markdown_rendering` | 렌더 높이 `80×36` → `80×50` | Say 칸 위에서 기존과 동일한 12줄 노트 뷰포트를 확보해 모든 스크롤·마크다운·굵기 단언 그대로 유지 |
| `crates/rtt-tui/tests/notes_ui_tests.rs:625-765` | `nt9_and_nu7_notes_and_settings_captures_at_80x24_and_52x16` | Live 1~6절의 `52×16`(`h < 20`)에서 노트 숨김+Say 표시 검증; 4절 `Writing summary…`는 `80×32` 추가 렌더로 검증 | `52×16`은 3.5 규칙상 노트 먼저 숨김; `80×24`에서 노트 본문이 4줄이라 `Writing summary…` 검증을 `80×32`로 보존 (7절 Settings 무변경) |
| `crates/rtt-tui/tests/say_ui_tests.rs:458` | `w3_say_focus_esc_click_languages_and_height_threshold` | 숨김 경계 렌더 `80×14` → `80×12` | M1 임시 6줄 자리(`content_h < 12`)에서 M2 `live_layout` 3.5 규칙(번역 6 + 경계 1 + Say 최소 3 = `content_h < 10`, 즉 터미널 높이 `< 13`)으로 전환 |

### 3.4 Live 캡처 (`120×32`, `80×24`, `52×16`, `TestBackend`)

#### 120×32 (넓은 화면: 번역 | 노트 좌우 + 맨 아래 Say)

```text
╭ Live · Sessions · Settings ──────────────────────────────────────────────────────────────────────────────────────────╮
│                                                                      │ RTT 2026-11-29 14:00 · 12 lines               │
│                                                                      │                                 Saved locally │
│                                                                      │                                               │
│                                                                      │ 14:32  Release check moved to tomorrow        │
│                                                                      │        morning.                               │
│                                                                      │ 14:32  Updated checklist shared tonight.      │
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
│                                                                                                                      │
│                                                                                                                      │
│ 잠깐 확인해 볼게                                                                                                     │
│ Let me check real quick.                                                                                             │
│ i  Type what you want to say in Korean, Enter to translate                                                           │
╰─────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear · F8 Summary · n Notes ─╯
                                                                                 Translate English→Korean · Today $0.04
```

#### 80×24 (좁은 화면: 번역 / 노트 / Say 위아래)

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
│ RTT 2026-11-29 14:00 · 12 lines                                Saved locally │
│                                                                              │
│ 14:32  Release check moved to tomorrow morning.                              │
│ 14:32  Updated checklist shared tonight.                                     │
│                                                                              │
│─ Say · Korean → English ─────────────────────────────────────────────────────│
│                                                                              │
│                                                                              │
│ 잠깐 확인해 볼게                                                             │
│ Let me check real quick.                                                     │
│ i  Type what you want to say in Korean, Enter to translate                   │
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear ─╯
                                         Translate English→Korean · Today $0.04
```

#### 52×16 (작은 화면: 노트 먼저 숨김, 번역 + Say 최소 3줄 유지)

```text
╭ Live · Sessions · Settings ──────────────────────╮
│ 내일 오전으로 릴리스 점검을 옮겨도               │
│ 될까?                                            │
│ Can we move the release check to                 │
│ tomorrow morning?                                │
│                                                  │
│ 좋아, 오늘 밤에 수정된 체크리스트                │
│ 공유할게.                                        │
│ Sure, I will share the updated                   │
│ checklist tonight.                               │
│─ Say · Korean → English ─────────────────────────│
│ 잠깐 확인해 볼게                                 │
│ Let me check real quick.                         │
│ i  Type what you want to say in Korean, Enter to │
╰ Enter Reply · F2 Record · F9 Mic · Tab Next tab ─╯
             Translate English→Korean · Today $0.04
```

- **기존 캡처 파일 전후 요약**:
  - `reports/W1-liveui-captures.md`: 1~4절(전부 Live)이 Say 칸 포함 레이아웃으로 갱신됨(`120×30`·`80×24`는 번역+노트+Say, `52×16`은 노트 숨김+Say 3줄).
  - `reports/W3-review-captures.md`: 1~2절(Live)만 Say 칸 포함 레이아웃으로 갱신되었고 3~5절(Settings)은 한 글자도 바뀌지 않음.
  - `reports/W1-en-captures.md`, `reports/W3-notes-captures.md`: 변경 없음.

---

## 4. 계약에서 벗어난 점, 임시 우회

- **계약 이탈 없음.**
- **`crates/rtt-runtime/src/app.rs` 재수출 1줄 추가**: `scripts/check-deps.mjs`가 `rtt-tui`의 `rtt-session` 직접 의존을 금지하므로, `runner.rs`에서 `update_tui_layout_config`와 `TuiLayoutConfig`를 호출하기 위해 `crates/rtt-runtime/src/app.rs:26-30`의 기존 `pub use rtt_session::{ ... }` 목록에 두 심볼을 추가했다(W2 M1은 이미 `main` `b96337f`에 병합 완료 상태).

---

## 5. 열린 질문

- 없음. SAY-M2 완료; 오케스트레이터 최종 병합·릴리스 검증을 대기한다.
