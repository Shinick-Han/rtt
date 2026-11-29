# W1 보고서 — 칸 배치 계산·경계 끌기·크기 저장 M1 (SAY-M1)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- Branch: `rtt/w1-say`
- Base: `main` (`fcf2699`, W2 M0 공용 타입 병합 완료)
- Code commits:
  - `3e311c8` — `w1: add tui.json layout config and pure live_layout module`
  - `a7b4b93` — `w1: add HitTarget::Splitter and drag gestures to MouseTracker`
  - `302f7f9` — `Merge branch 'main' into rtt/w1-say`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`

---

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료 (`docs/say-plan.md` 3.5, 4장 W1 M1, 6장 W1(M1) 전체)

1. **`rtt-session/src/config.rs` (`tui.json` `layout` 읽기·쓰기·알림)**:
   - `TuiLayoutConfig { notes_width: Option<u8>, notes_height: Option<u8>, say_height: Option<u8> }`, `LAYOUT_PCT_MIN = 10`, `LAYOUT_PCT_MAX = 90`, `TuiConfig::layout` 추가 및 `rtt_session` 루트 재수출.
   - `parse_tui_config_str`에 `parse_layout` 추가: `10..=90` 정수가 아닌 항목만 기본값(`None`)으로 두고 시작 알림 `Layout setting ignored: <field> = <raw> (expected 10–90)`(U+2013) 기록. 형제 유효 항목과 다른 최상위 키는 그대로 유지.
   - `update_tui_layout_config` 추가: 다른 최상위 키와 `layout` 안의 모르는 하위 키를 보존하고, 깨졌거나 JSON 객체가 아닌 `tui.json`은 덮어쓰지 않고 `Ok(false)` 반환.
   - 신규 테스트 `crates/rtt-session/tests/layout_config_tests.rs` 6건.
2. **`rtt-tui/src/layout.rs` (순수 배치 계산 모듈, 화면 미연결)**:
   - `Splitter::{NotesWidth, NotesHeight, SayHeight}`, `PaneSizes`(기본값 `40 / 35 / 25` 및 항목별 사용자 지정 여부 `*_custom` 플래그), `LiveLayoutFlags`, `LiveLayout { translation, notes, say, splitters }`, `live_layout`, `drag_splitter_pct` 구현 및 `rtt_tui` 재수출.
   - 넓은 화면(`interior.width >= 100`): 아래 전체 폭 Say, 위쪽 `Translation | Notes`. 좁은 화면(`< 100`): 위에서부터 `Translation / Notes / Say`.
   - 최소 크기(번역 30×6, 노트 24×4, Say 3줄) 및 공간 부족 시 숨김 순서(노트 먼저, 번역이 6줄 못 받으면 Say 숨김), 좁은 화면 F10 언어 패널·답장 열림 시 노트 숨김 규칙 적용.
   - 사용자 값이 없으면(`*_custom == false`) 기존 노트 계산(`40%·최소 36`, `35%·5~12줄`)과 정확히 일치; 사용자 값이 있으면 `5~12줄` 제한을 풀고 최소 크기만 적용.
   - 신규 테스트 `crates/rtt-tui/tests/say_layout_tests.rs` 배치 표 테스트 6건.
3. **`rtt-tui/src/hit.rs` (`HitTarget::Splitter` 및 끌기 제스처)**:
   - `HitTarget` 끝에 `Splitter(Splitter)` 추가.
   - `MouseInput`에 `DragStart { splitter, x, y }`, `DragMove { x, y }`, `DragEnd` 추가 및 `MouseInput::target(self) -> Option<HitTarget>` 변경.
   - `MouseTracker`에 `active_drag: Option<Splitter>` 추가: 경계 위 왼쪽 누름 → `DragStart`, 경계 밖 이동 포함 끌기 유지 → `DragMove`(드래그 중 휠 무시 및 `last_click` 초기화로 드래그 직후 오작동 더블클릭 방지), 왼쪽 떼기 → `DragEnd`, 끄지 않은 두 번 누름 → `DoubleClick`, `Shift`/`Ctrl`/`Alt` 누름 무시, `reset()` 및 누락된 `Up` 복구 처리.
   - 신규 테스트 `crates/rtt-tui/tests/say_layout_tests.rs` 끌기 제스처 테스트 3건.
4. **C-CCR 승인(A) 컴파일 고침 3곳 (동작 변화 없음)**:
   - `crates/rtt-tui/src/state/mod.rs`: `605-607` (`let Some(target) = input.target() else { return (false, TuiAction::None); };`), `618`·`624`·`630` (`MouseInput::Wheel { .. }` → `_`), `641` (`HitTarget::Splitter(_) => (false, TuiAction::None)`).
   - `crates/rtt-tui/src/screens/player/mouse.rs`: `33-36` (`Some(HitTarget::PlayerLine / PlayerProgress)`), `63` (`_ => (false, TuiAction::None)`), `91` (`MouseInput::Wheel { .. }` → `_`).
   - `crates/rtt-tui/src/screens/sessions/mouse.rs`: `13-14` (`Some(HitTarget::SessionRow / ExplorerRow)`), `44`·`73` (`_ => (false, TuiAction::None)`).

### 미완료 / 미검증 항목
- **M2** (`render_framed_live` → `live_layout` 교체, W3 Say 임시 자리 대체, 끌기·저장·두 번 누름 되돌리기·창 크기 변경 연결, README `Pane sizes`, 0.9.0, Live 캡처 3종): 지시서 3항에 따라 M1 병합 후 지시를 기다림.
- 실제 창/TTY·장치·라이브 캡션·LLM·노트 CLI 호출: **미검증** (지시서 금지).

---

## 2. `check.ps1` 실행 결과

`main` (`fcf2699`) 병합 커밋(`302f7f9`) 기준 `pwsh -NoProfile -File scripts/check.ps1` 실행 결과:

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 6.94s
==> cargo test --workspace
    Total: 638 passed, 0 failed, 17 ignored
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.8.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 154 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

---

## 3. 인수 기준별 통과 여부와 측정값

| 기준 | 결과 | 측정값 / 근거 |
|---|---|---|
| `scripts/check.ps1` 통과 | **통과** | fmt 0 diff, clippy `-D warnings` 0 warnings, `cargo test --workspace` **638 passed, 0 failed, 17 ignored** (신규 15건: `layout_config_tests` 6건 + `say_layout_tests` 9건), `check-hangul` 154 files clean, `check-deps` OK |
| 기존 테스트·캡처 무변경 | **통과** | `git diff --name-status main -- reports/ crates/*/tests/ prompts/` 결과 기존 파일 변경 0건, 신규 테스트 파일 2건만 추가 |
| 소유 범위 및 C-CCR 준수 | **통과** | `chrome/` 무변경. `config.rs`·`layout.rs`·`hit.rs`(+ `lib.rs` 재수출) 외 수정은 오케스트레이터 C-CCR 승인(A) 3개 파일(`state/mod.rs`, `screens/player/mouse.rs`, `screens/sessions/mouse.rs`)의 컴파일 고침 팔 추가만 포함 |
| 함수 길이 ≤ 150줄 / `too_many_arguments` 신규 0건 | **통과** | Python AST/중괄호 집계: `layout.rs` 최대 `drag_splitter_pct` 62줄, `hit.rs` 최대 `classify` 89줄, `config.rs` 최대 `parse_speaker_params` 72줄; 신규 `too_many_arguments` 0건 |
| 사용자 값 없을 때 노트 크기 동일 | **통과** | `say_layout_tests::legacy_notes_dimensions_match_existing_calculation_when_no_user_values`에서 넓은 폭 6종×높이 5종, 좁은 폭 4종×높이 40종(`6..=45`) 전수 검증 통과 |
| `layout` 알림·보존·깨진 파일 보호 | **통과** | `layout_config_tests` 6건에서 범위 밖(`120`, `9`, `91`, `-5`)·비정수(`"tall"`, `40.5`, `true`, `null`) 알림 문구, 모르는 최상위/하위 키 보존, 깨진/배열 `tui.json` 미덮어쓰기 검증 통과 |

---

## 4. 계약에서 벗어난 점, 임시 우회

- **계약 이탈 없음.**
- **C-CCR 승인(A) 적용**: `HitTarget::Splitter` 및 `MouseInput::{DragStart, DragMove, DragEnd}` 추가로 인한 소진 `match` 컴파일 오류 해소를 위해 오케스트레이터 승인(A)에 따라 `state/mod.rs`, `screens/player/mouse.rs`, `screens/sessions/mouse.rs` 3개 파일에 `Option<HitTarget>` 언래핑과 무시 팔(`_ => (false, TuiAction::None)`)만 추가했다(동작 변화 없음).

---

## 5. 열린 질문

- 없음. SAY-M1 완료; 병합 및 M2 지시를 대기한다.
