Goal: Fix misleading Caption language display and no-op Enter/confirm in F10, F1 Settings, and status bar, and expose `Translate my speech` (`speaker.translate_me`) in F1 Settings.
Size: core about 90 lines; stop and report if non-test code passes 270 lines.
Don't: states, receipts or flags for re-runnable actions; decorative badges, cards or borders; Hangul in UI strings (`check-hangul`); new keybindings; checks the acceptance criteria did not ask for.
Done when: LF-U1..LF-U3 and tests LF-T7..LF-T10 pass, `powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1` is green, and `reports/W2-langfix.md` is committed.
Objections: one section in the report, with file:line evidence.

---

# W2 작업 지시서 — langfix TUI 화면 (`crates/rtt-tui`)

## 0. 먼저 읽을 문서와 충돌 규칙
1. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md` — 구현과 보고서 작성에 그대로 적용한다.
2. `docs/langfix-plan.md` — 3.4(계약), 4.3(LF-U1~LF-U3), 6장(LF-T7~LF-T10).
3. `docs/tasks/COMMON.md` — 오래된 항목은 무시한다.

규칙 충돌 시 우선순위:
- **`lang-plan.md` U-L2 vs `langfix-plan.md` LF-U2**: 상태 줄의 `NeedsRestart`/`Failed` 문구는 `LF-U2`(`Korean (restart)`, `Korean (failed)`)가 이긴다.
- **기존 테스트 vs 바뀐 동작**: 새 상태 줄 문자열(`lang_t4`)과 `SettingsRow` 행 추가(`SettingsRow::ALL` 10 → 11, 예: `crates/rtt-tui/tests/liveui_m1_w3_tests.rs`의 `NotesEnabled` 행 인덱스)에 직접 영향받는 테스트만 갱신하고 보고서에 목록을 적는다. 그 밖의 기존 테스트는 고치지 않는다.

## 1. 작업 위치와 소유
- Worktree: `C:\Users\user\source\RTT\.worktrees\w2` / Branch: `rtt/w2-langfix` (W1 병합이 반영된 최신 `main` 기반)
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`가 위와 다르면 작업하지 않고 보고한다.
- 소유: `crates/rtt-tui`, `reports/W2-langfix.md`. 다른 crate와 루트 `Cargo.toml`/`Cargo.lock` 수정 금지.

## 2. 구현할 것 (완료 기준 포함)

### 2.1 `F10`·`F1 Settings` 재적용 버그 수정 (`LF-U1`)
- `crates/rtt-tui/src/screens/live/keys.rs` (`resolve_lang_panel_caption`):
  - `original_caption`을 `Set(loc)`과 `Applying { to }`일 때만 `Some(loc)`으로 두고, `Unknown`·`NeedsRestart`·`Failed`에서는 `None`으로 둔다.
  - 완료 기준: 비-`Set` 상태에서 `F10` → `Enter` 시 `apply_lang_panel()`이 `SessionCommand::SetCaptionLocale(selected)`를 반환하고, `sync_lang_panel_with_languages()`가 사용자가 고르지 않은 선택값을 기존처럼 동기화한다.
- `crates/rtt-tui/src/state/mod.rs` · `screens/settings/keys.rs` · `screens/settings/dropdown.rs`:
  - `SettingsDropdownState::caption_locale()`에서 초기 커서(`selected`)와 확정 원본(`original`: `Set`/`Applying`만 `Some`)을 분리한다.
  - 완료 기준: `Unknown`·`NeedsRestart`·`Failed`에서 드롭다운 항목 확인 시 `ConfirmUnchanged` 대신 `SelectCaptionLocale(loc)`를 반환한다.

### 2.2 정직한 언어 상태 표시 (`LF-U2`)
장식·카드·배지 없이 텍스트 굵기·`muted`/`danger` 색만 사용한다.
- **`F10` 언어 패널** (`screens/live/lang_panel.rs`, `screens/live/render.rs`):
  - `build_lang_panel_lines()`에 `caption_state: &CaptionLocaleState`를 넘긴다.
  - 표시 중인 `panel.selected_caption`이 현재 비-`Set` 상태의 대상과 같을 때(또는 `Unknown`에서 선택값이 있을 때)만 접미사를 붙인다(`←`/`→`로 다른 언어로 옮기면 접미사 없음):
    - `Set(_)` → `Korean`
    - `Applying { to }` → `Korean…`
    - `NeedsRestart { to }` → `Korean` + `(" (restart Live Captions)", muted)`
    - `Failed { to, .. }` → `Korean` + `(" (failed)", theme.danger())`
    - `Unknown` → `Korean` + `(" (not set)", muted)` (`None`이면 `"-"`)
- **`F1 Settings` Overview** (`screens/settings/render.rs` `push_language_section_lines`):
  - `Set(loc)` → `loc.label()`, `Applying { to }` → `format!("{}…", to.label())`, `NeedsRestart { to }` → `to.label()` + `(" (restart Live Captions)", muted)`, `Failed { to, .. }` → `to.label()` + `(" (failed)", theme.danger())`, `Unknown` → `"-"`.
- **하단 상태 줄** (`chrome/status_bar.rs` `build_mode_with_lang_spans`):
  - `NeedsRestart { to }` → `format!("{} (restart)", to.lang().label())` (`muted`)
  - `Failed { to, .. }` → `format!("{} (failed)", to.lang().label())` (`theme.danger()`)
  - `Applying { to }` → `format!("{}…", to.lang().label())` (`muted`, 기존 유지)

### 2.3 `Translate my speech` 설정 행 (`LF-U3`)
- `crates/rtt-tui/src/state/mod.rs`: `translate_me: bool`(기본 `false`, `pub fn translate_me(&self) -> bool`) 추가. W1의 임시 `SessionUpdate::TranslateMe(_) => false`를 실제 상태 갱신으로 교체.
- `crates/rtt-tui/src/fake_backend.rs`, `crates/rtt-tui/src/runner.rs`: `FakeSessionBackend`에 `translate_me: bool`, `snapshot()`의 `SessionUpdate::TranslateMe`, `handle(SessionCommand::SetTranslateMe)` 구현(W1 임시 arm 교체). `NoopSessionBackend::snapshot()`에도 `SessionUpdate::TranslateMe(false)` 추가.
- `crates/rtt-tui/src/screens/settings/` (`mod.rs`, `render.rs`, `keys.rs`, `dropdown.rs`):
  - `SettingsRow::TranslateMe`를 `TargetLang` 바로 뒤에 추가(`ALL` 10 → 11개).
  - `push_language_section_lines()`: 라벨 `"  Translate my speech "`(22칸 폭), 값 `On` / `Off`.
  - `←`/`→` 즉시 토글(`SessionCommand::SetTranslateMe(!state.translate_me())`) + `Enter` 드롭다운(`On`/`Off` → `SessionCommand::SetTranslateMe(on)`).

## 3. 하지 않아도 되는 것 (May skip)
- `F10` 패널에 `Translate my speech` 행 추가(`F1 Settings`에만 둔다).
- `Translate my speech`용 새 단축키나 CLI 플래그 추가.
- `status_bar.rs`의 좁은 폭 생략 우선순위나 `Settings` 레이아웃·테두리 변경.
- 영향 없는 기존 테스트·골든 캡처 수정(`LF-T7..LF-T10`과 직접 영향받는 기존 테스트 갱신 + `scripts\check.ps1`로 검증을 마친다).

## 4. 엄격히 지킬 4가지
1. Worktree(`.worktrees\w2`)와 `crates/rtt-tui`·`reports/W2-langfix.md` 밖은 건드리지 않는다(`main` 커밋·`push` 금지).
2. 창 띄우기, 소리 재생, `LiveCaptions.exe` 실행, 실제 `%LOCALAPPDATA%\RTT` 쓰기를 하지 않는다.
3. UI 문구에는 영어만 쓴다(`scripts/check-hangul.mjs` 통과).
4. 마무리 검증은 아래 두 명령으로 끝낸다:
   ```powershell
   cargo fmt
   powershell -NoProfile -ExecutionPolicy Bypass -File scripts\check.ps1
   ```

## 5. 커밋과 보고
- 커밋: `w2: <english summary>`
- 보고서 `reports/W2-langfix.md`에 `anti-defensive-build` 5장 형식(완료 여부, `Core: estimated 90, actual M. Added: code X lines, tests Y lines.`, Added guards 표, Left out, Objections, 갱신한 기존 테스트 목록, `check.ps1` 출력 요약, 미검증 항목, 빌드 출력 경로)을 작성해 커밋하고 `stackbite-room report`로 알린다.
