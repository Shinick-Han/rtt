# W1 보고서 — Live 키맵 전환·작은 창 footer·틀/Live 거대 함수 분할 M1 (SCREENS-M1)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- Branch: `rtt/w1-screens`
- Base: `main` (`561a4d3`, M0 병합 커밋)
- Code commits:
  - `ee25249` — `w1: add pre-conversion golden tests for Live contexts and frameless footer`
  - `602eac9` — `w1: convert all Live contexts and frameless footer to keymap bindings`
  - `7edd9c6` — `w1: split render_framed, render_status_bar, and Live renderers`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`

---

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료 (`docs/screens-plan.md` 5.2 W1 전체)

1. **전환 전 고정(golden) 테스트 선행 추가 (`ee25249`, 8장)**:
   - 기존 캡처가 덮지 않는 Live 컨텍스트(`LiveReplyGenerating` 80x12/40x12/38x8/30x8, `LiveRecordOnly` 110x12/80x12/38x8, `LiveReplyOpen` 80x14/38x8 + 클릭 대상 검증, `LangPanel` 80x14/38x8 + 클릭 대상 검증, `LiveIdle` 38x8 frameless footer)에 대한 고정 버퍼 문자열 테스트 2건(`m1_golden_live_reply_generating_framed_and_frameless`, `m1_golden_live_record_only_reply_open_lang_panel_and_frameless_footers`)을 전환 전 M0 코드에서 먼저 통과시킴.
2. **Live 전체 컨텍스트 바인딩·`perform` 전환 (`602eac9`, 5.2 W1)**:
   - `LiveRecordOnly`, `LiveReplyOpen`, `LiveReplyGenerating`, `LangPanel` 바인딩 및 `hint_candidates`를 `screens/live/keys.rs`로 통합(`LiveIdle` 포함 Live 5개 컨텍스트 전부 키맵화).
   - `handle_live_key`와 `handle_lang_panel_key`를 완전히 제거하고 `state/mod.rs`에서 `keymap::lookup` → `screens::live::keys::perform`으로 일원화.
   - `screens/live/lang_panel.rs`의 안쪽 안내 줄도 하드코딩 조각 표를 지우고 `select_hint_candidate_or_shortest(KeyContext::LangPanel, ...)`로 전환.
   - `chrome/hints.rs`에서 Live 옛 조각 표(`reply_generating`, `reply_open`, `RecordOnly`) 전부 삭제. (W2·W3 병합 전까지 Sessions/Player/Settings용 임시 폴백 `legacy_border_hint_candidates`만 남김; M2에서 삭제 예정.)
3. **작은 창 footer(`render_frameless_footer`) 키맵화 (`602eac9`, 5.2 W1)**:
   - `keymap::frameless_hint_candidates` / `screens::live::keys::frameless_hint_candidates` 추가, `TuiState::frameless_live_key_context` 추가.
   - `render_frameless_footer`의 인자를 9개 → 5개(`area`, `cost_text`, `key_ctx`, `&mut RenderCtx`, `buf`)로 축소하고 `#[allow(clippy::too_many_arguments)]` 제거, 중복 도우미 `hint_segments_width`/`hint_segments_to_spans` 제거.
4. **거대 함수 분할 (`7edd9c6`, 5.2 W1 & 10장 D-4)**:

| 함수 | 분할 전 줄 수 | 분할 후 줄 수 | 추출된 도우미 / 비고 |
|---|---:|---:|---|
| `chrome/mod.rs::render_framed` | 288 | 137 | `FramedInterior`, `render_framed_live`, `render_framed_live_only`, `render_framed_live_side_by_side`, `render_framed_live_stacked` |
| `chrome/status_bar.rs::render_status_bar` | 396 | 31 | `StatusBarState` 도입(`too_many_arguments` 제거), `build_mic_segment`, `build_right_entry`, `build_right_candidates`(42), `select_idle_right`(29), `append_recording_name`(19), `layout_recording_status`(121), `select_recording_right_core_only`(19) |
| `chrome/hints.rs::render_bottom_border_hints` | 409 | 78 | `render_border_spinner_hints`(53), 임시 폴백 `legacy_border_hint_candidates`(158, M2 제거 예정) |
| `chrome/hints.rs::render_frameless_footer` | 144 | 47 | `render_frameless_spinner_hint`(59), `too_many_arguments` 제거 |
| `screens/live/notes.rs::render_notes_content` | 230 | 56 | `render_notes_header`(84), `build_notes_keynotes_lines`(56), `append_notes_summary_and_review`(53) |
| `screens/live/render.rs::render_dialogue_history` | 151 | 100 | `build_dialogue_before_and_after`(39), `render_positioned_slice`(18) |

- D-4 예외 기록: `state/mod.rs::apply_settings_update`(231줄)는 단일 `match SettingsUpdate` 분배 함수이며 `chrome/hints.rs::legacy_border_hint_candidates`(158줄)는 M2에서 제거될 임시 폴백임. 그 외 W1 M1 소유 파일 내 모든 함수는 150줄 이하.
- W1 M1 소유 파일(`keymap.rs`, `chrome/**`, `state/**`, `screens/live/**`) 내 `#[allow(clippy::too_many_arguments)]`: **0건** (기존 3건 모두 제거).

### 미완료 / 미검증 항목
- M2(옛 조각 표·폴백 제거, 불변식 테스트 I-1..I-3, 최종 크기 보고): W1·W2·W3 M1 병합 후 다음 지시 대기.
- 실제 장치·라이브 캡션·LLM·노트 CLI 호출 및 설치본 수동 확인: **미검증** (지시서 금지 / 오케스트레이터 몫).

---

## 2. `check.ps1` 실행 결과

실행 전 `git merge main --no-edit` 실행(`Already up to date`, 기준 `561a4d3`).

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Checking rtt-tui v0.7.0 (C:\Users\user\source\RTT\.worktrees\w1\crates\rtt-tui)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.32s
==> cargo test --workspace
    Total: 572 passed, 0 failed, 17 ignored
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
| 9.1 `scripts\check.ps1` 통과 | **통과** | fmt 0 diff, clippy `-D warnings` 0 warnings, `cargo test --workspace` **572 passed, 0 failed, 17 ignored** (기존 570 + M1 선행 고정 테스트 2건), `sync-version` `0.7.0`, `check-hangul` 152 files clean, `check-deps` 4 deps OK |
| 9.2 캡처·통합 테스트 무변경 | **통과** | `git diff main -- reports/*-captures.md crates/rtt-tui/tests` 출력 0줄 |
| 9.3 `cargo build --release -p rtt-tui` 통과 | **통과** | exit 0 (`Finished release profile [optimized] target(s) in 57.92s`) |
| 9.4 W1 M1 소유 범위 준수 | **통과** | `git diff main --stat` 변경 파일 10개 + `reports/W1-screens-M1.md` 전부 `keymap.rs`, `chrome/**`, `state/**`, `screens/live/**` 안 |
| 4.3 R-1 `too_many_arguments` (W1 M1 범위) | **통과** | W1 M1 소유 파일 내 0건 (`render_bottom_border_hints`, `render_frameless_footer`, `render_status_bar` 모두 제거) |

---

## 4. 계약에서 벗어난 점, 임시 우회

- **계약 이탈 / 임시 우회 없음.**
- `keymap.rs`에 Live 전용 액션 5개(`Copy(usize)`, `Close`, `LangPanelRow(LangPanelRow)`, `LangPanelCycle(bool)`, `ApplyLangPanel`)와 `frameless_hint_candidates(ctx)`를 추가함(W1 소유 파일).
- `chrome/hints.rs`의 `legacy_border_hint_candidates`는 W2/W3 M1 병합 전까지 Sessions/Player/Settings 바닥 안내 줄을 유지하기 위한 임시 폴백이며, W2/W3가 `hint_candidates`를 채우면 자동으로 바인딩 경로로 전환되고 M2에서 제거됨.

---

## 5. 열린 질문

- 없음. W1 M1 완료; 병합 및 M2 지시를 대기한다.
