# W3 Notes 보고서 (`rtt/w3-notes`) — M1

## 1. 완료 항목 / 미완료 항목

- **완료**:
  - **5.4 설정 (`crates/rtt-session/src/settings.rs`)**:
    - `N-S1`: `Choose { purpose: ModelPurpose::Notes, model }` — 빈 문자열이면 시험 호출(`CatalogOps::probe_model`) 없이 `"Same as translation"`으로 기록하고 `Apply` 시 `notes_model: ""`만 기록; 비어 있지 않으면 번역·답변 모델과 같은 시험 호출 사다리 후 `Apply` 시 `notes_model`·`notes_extra`를 저장하고 `LlmSwitch`를 새 클라이언트로 교체.
    - `N-S2`: `SetNotesEnabled(bool)`·`SetExport(NotesExport)` — 시험 호출 없이 `rtt_store::update_config_keys`로 해당 키만 저장, `SharedNotesSettings` 갱신, `SettingsUpdate::Status` 송신; 저장 실패 시 `SettingsUpdate::Failed { task: SettingsTask::SavingNotes, .. }` 반환 및 메모리 값 유지.
    - `N-S3`: `ListDestinations` — 작업 스레드에서 `DestinationLister::list` 실행(`Busy(ListingDestinations)` → `Destinations { items, problems }`), `Cancel` 시 세대 번호 증가로 늦은 결과 폐기.
    - `N-S4`: `price-plan` P-6 가격 저장 및 시작 시 `start_price_backfill` 규칙을 커스텀 `notes_model`에도 동일하게 적용.
  - **5.5 화면 (`crates/rtt-tui`) & 4.7 고정 문구 (`N-C1`·`N-C2`·`N-C7`~`N-C10`)**:
    - `N-U1`: 탭 순서 `Live · Sessions · (Playback) · Notes · Settings`.
    - `N-U2`: Notes 탭 머리줄(`{title} · {n} lines`, 오른쪽 N-C7 내보내기 상태 및 `Updating…`), 키노트(`HH:MM  글`, 시각 muted·들여쓰기 줄바꿈), 요약 구분 줄(`Summary · HH:MM`), Markdown 요약(`#` 제목 굵게+`#` 숨김, 목록 기호 유지), 스트리밍(`Writing summary…`), 실패 오류 색, 빈 노트 문구(`N-C1`/`N-C2`), 아래 안내 줄(`N-C9`: `F8 Summary · ↑↓ Scroll · Tab Next tab`).
    - `N-U3`: Notes 탭 스크롤(`↑↓`, `PgUp`/`PgDn`, `Home`/`End`) 및 맨 아래 자동 따라가기/위로 올렸을 때 자리 유지.
    - `N-U4`: `F8` 전역 처리 — `Live`·`Sessions`·`Playback`·`Notes`에서 `UiCommand::RequestSummary` 송신 + `Notes` 탭 이동; `Settings`, 첫 실행(`OnboardingState`), 이름 바꾸기(`F6`), 파일 탐색기(`F7`), F10 언어 패널에서는 무시. Live 탭 아래 안내 줄은 무변경.
    - `N-U5`: 설정 탭 `Notes` 구역(`Language` 아래) — `Live notes`(`On`/`Off`), `Notes model`(기존 모델 고르기 목록 맨 위 `Same as translation`, 가격 표시 유지), `Export to`(목록 받기 → `Off` + 목적지, 문제는 흐린 색으로 아래에 표시하고 선택 불가).
    - `N-U6`: 80×24·52×16에서 안내 줄과 설정 줄 무절단, 52×16 설정 탭 스크롤 구현.
    - `N-U7`: `TestBackend` 화면 캡처 14종(7개 상태 × 80×24·52×16) → `reports/W3-notes-captures.md`.
  - **8장 테스트**: `NT-8`(4개), `NT-9`(4개), `NT-10`(`scripts/check.ps1` 전체 통과).
- **미완료**: 없음.
- **미검증**:
  - 실제 LLM 호출 및 실제 `@bitefoundry/obsidian`·`@bitefoundry/notion` CLI 연동(지시서상 금지, 가짜 `CatalogOps`·`DestinationLister`·`FakeSettingsBackend`로 검증).
  - 실제 터미널 창 실행(지시서상 금지, `TestBackend` 글자 캡처로 검증).

---

## 2. 바꾼 파일

- `crates/rtt-session/src/settings.rs` — N-S1~N-S4 구현(`Notes` 모델 선택·적용·가격 저장·백필, `SetNotesEnabled`, `SetExport`, `ListDestinations`).
- `crates/rtt-session/tests/settings_tests.rs` — NT-8 테스트 4개 추가.
- `crates/rtt-tui/src/settings_ui.rs` — `ModelPickerState` `"Same as translation"` 지원, `DestinationPickerState`/`render_destination_picker`, `SettingsRow` 3개 추가, `SettingsSubView` 2개 추가, `Notes` 구역 및 52×16 스크롤 렌더링.
- `crates/rtt-tui/src/state.rs` — `ActiveTab::Notes`, N-C1/N-C2/N-C7/N-C8 상수, `format_note_hm`, `UiUpdate::Notes`/`NotesExport` 반영, `F8` 동작(무시 영역 포함), Notes 탭 스크롤/따라가기, 설정 Notes 명령·응답 처리, 기존 탭 순서 단위 테스트 갱신.
- `crates/rtt-tui/src/render.rs` — `render_notes_content`, `build_notes_markdown_lines`, Notes 탭 아래 안내 줄(`N-C9`), 기존 탭 순서 렌더 테스트 갱신.
- `crates/rtt-tui/src/fake_backend.rs` — `FakeSettingsBackend`에 `ModelPurpose::Notes`, `SetNotesEnabled`, `ListDestinations`, `SetExport` 및 `with_destinations`/`set_save_notes_error` 추가.
- `crates/rtt-tui/src/lib.rs` — 새 공개 심볼 재수출.
- `crates/rtt-tui/tests/onboard_ui_tests.rs` — 기존 탭 순서 단언을 `Live · Sessions · (Playback) · Notes · Settings`로 갱신.
- `crates/rtt-tui/tests/notes_ui_tests.rs` (신규) — NT-9 테스트 4개 및 N-U7 캡처 생성 테스트.
- `reports/W3-notes-captures.md` (신규) — N-U7 `TestBackend` 글자 캡처(80×24, 52×16).
- `reports/W3-notes.md` (신규) — 이 보고서.

---

## 3. 새 `pub` 항목

- `crates/rtt-tui` (`settings_ui` 및 `lib.rs` 재수출):
  - `SAME_AS_TRANSLATION_LABEL` (`"Same as translation"`)
  - `ModelPickerState::{has_same_as_translation_row, is_same_as_translation_selected, total_filtered_rows}`
  - `DestinationPickerAction`, `DestinationPickerState` (`new`, `items`, `problems`, `selected`, `selected_export`, `sync_scroll`, `handle_key`), `render_destination_picker`
  - `SettingsRow::{NotesEnabled, NotesModel, NotesExport}` (`SettingsRow::ALL` 길이 9)
  - `SettingsSubView::{LoadingDestinations, DestinationPicker}`
  - `SettingsTabState::{notes_probe, overview_scroll_top}`
- `crates/rtt-tui` (`state` 및 `lib.rs` 재수출):
  - `ActiveTab::Notes`
  - `NOTES_EMPTY_ENABLED_TEXT`, `NOTES_EMPTY_DISABLED_TEXT`, `NOTES_EXPORT_LOCAL_TEXT`, `NOTES_EXPORT_PENDING_TEXT`, `NOTES_WRITING_SUMMARY_TEXT`, `NOTES_UPDATING_TEXT`
  - `format_note_hm`
  - `TuiState::{notes_view, notes_export, is_notes_following, notes_scroll_top}`
- `crates/rtt-tui` (`fake_backend`):
  - `FakeSettingsBackend::{with_destinations, set_save_notes_error}`

---

## 4. 키 동작 표

| 위치 | 키 | 동작 |
|---|---|---|
| Live / Sessions / Playback / Notes | `F8` | `UiCommand::RequestSummary` 송신 후 `Notes` 탭으로 이동 |
| Settings / 첫 실행 / 이름 바꾸기(`F6`) / F10 언어 패널 | `F8` | 무시(상태·탭 유지, `RequestSummary` 미송신) |
| 파일 탐색기(`F7`) | `F8` | 기존 드라이브 전환 유지(`RequestSummary` 미송신) |
| 전역(Settings 서브뷰·모달 제외) | `Tab` / `Shift+Tab` | `Live · Sessions · (Playback) · Notes · Settings` 순환 |
| Notes 탭 | `↑` / `↓` / `PgUp` / `PgDn` | 1줄 / 1페이지 스크롤; 위로 올리면 따라가기 해제, 맨 아래 도달 시 따라가기 복원 |
| Notes 탭 | `Home` / `End` | 맨 위 이동(따라가기 해제) / 맨 아래 이동(따라가기 복원) |
| Settings — `Live notes` | `Enter` | `On`/`Off` 토글(`SettingsCommand::SetNotesEnabled`) |
| Settings — `Notes model` | `Enter` | 모델 목록 조회(`Refresh`) 후 맨 위 `Same as translation` 포함 목록 표시 |
| Settings — `Notes model` 목록 | `↑↓`/`PgUp`/`PgDn`/`Home`/`End`, 문자 입력, `Enter`, `Esc` | 필터·이동; `Same as translation` 선택 시 시험 호출 없이 `Choose(Notes, "")` → `Apply`; 모델 선택 시 시험 호출 후 `Apply` |
| Settings — `Export to` | `Enter` | 목적지 목록 조회(`SettingsCommand::ListDestinations`) |
| Settings — `Export to` 목록 | `↑↓`/`PgUp`/`PgDn`/`Home`/`End`, `Enter`, `Esc` | `Off` + 목적지 사이만 이동(아래 흐린 문제 줄은 선택 불가), `Enter`로 `SettingsCommand::SetExport`, `Esc`로 닫기 |

---

## 5. 52×16에서 설정 줄을 보이게 한 방법 (N-U6)

- 설정 탭 Overview의 모든 줄(`API` 5줄 + 공백 1줄 + `Language` 3줄 + 공백 1줄 + `Notes` 4줄 = 총 14줄)을 가상 줄 목록으로 구성하고, 각 `SettingsRow`의 줄 번호와 섹션 머리줄 번호를 추적한다.
- 높이가 여유 있는 화면(예: 80×24, 내부 21줄)에서는 기존처럼 공백 1줄 + `rtt <버전> · <경로>`를 아래에 붙여 스크롤 없이 모두 그린다.
- 높이가 좁은 화면(예: 52×16, 내부 13줄)에서는 하단 알림이 없을 때 맨 아래 1줄에 `rtt <버전> · <경로>`를 고정하고 위쪽 12줄 뷰포트에서 `SettingsTabState::overview_scroll_top`으로 스크롤한다. 선택 줄(`selected_row`)이 뷰포트 밖으로 나가면 `overview_scroll_top`을 자동 조정해 선택 줄(및 섹션 첫 줄로 올라갈 때는 해당 섹션 머리줄)이 항상 화면 안에 보이게 하며, 내용이 넘칠 때 오른쪽 안쪽 열에 세로 스크롤바를 표시한다.
- `Notes model` 목록과 `Export to` 목적지 목록은 52×16에서도 하단 행 아래에 찌그러지지 않도록 `KeyInput`과 같이 설정 탭 본문 전체 영역을 사용해 표시한다.
- Notes 탭 머리줄도 52×16에서 제목·줄 수와 긴 내보내기 대상(`Saved to Obsidian · Vault` 등)이 한 줄에 안 들어가면 2번째 줄로 내보내기/갱신 상태를 내려 절단을 막았다.

---

## 6. 테스트 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w3\target`
- 측정 방법: worktree 루트에서 `scripts/check.ps1` 실행(네트워크·실제 CLI·창·소리 없음).
- 결과: **`ALL CHECKS PASSED`**
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과(경고 0)
  - `cargo test --workspace`: **477 passed, 0 failed, 13 ignored** (M0 기준 469 + 신규 NT-8 4개 + 신규 NT-9 4개)
    - `rtt-session/tests/settings_tests.rs`: 12 passed (기존 8 + NT-8 4개)
    - `rtt-tui` 전체: 114 passed, 1 ignored (lib 84 + `en_ui_tests` 4 + `integration_tests` 14/1 ignored + `notes_ui_tests` 4 + `onboard_ui_tests` 8)
  - `node scripts/sync-version.mjs --check`: `[sync-version] package.json version is 0.4.1`
  - `node scripts/check-hangul.mjs`: `[check-hangul] no Hangul in 108 files`
- 프롬프트 무변경 확인: `git diff main -- crates/rtt-llm/prompts/translate_system.txt crates/rtt-llm/prompts/reply_system.txt` 비어 있음.

---

## 7. 계획과 다르게 한 것

- **`Choose { purpose: ModelPurpose::Notes, model: "" }` 응답 처리**: 시험 호출(`CatalogOps::probe_model`)과 `Busy` 없이 즉시 `SettingsUpdate::Probed { purpose: Notes, model: "", latency_ms: 0 }`를 큐에 넣어, 기존 `Choose -> Probed -> Apply` 흐름을 쓰는 UI(`ModelPickerState`)와 바로 `Choose -> Apply`를 부르는 호출자 양쪽 모두 동작하도록 했다(실제 프로브 호출 0회, `"Same as translation"` 옆에 `Test 0.0s`는 표시하지 않음).
- **`Notes model` / `Export to` 서브뷰 배치**: 52×16에서 `Notes` 구역 아래에 인라인 확장할 공간이 부족하므로 `KeyInput`과 동일하게 설정 탭 내부 전체 영역으로 열어 목록·가격·문제 문구·안내 줄이 잘리지 않게 했다(기존 `Translation model`/`Reply model` 인라인 확장은 유지).
- **좁은 화면 Notes 탭 머리줄 2줄 배치**: 52×16(내부 48칸)에서 `RTT 2026-11-27 14:30 · 48 lines`와 `Saved to Obsidian · Vault` 또는 `Saved locally · Updating…`가 한 줄에 들어가지 않을 때 2번째 줄 오른쪽에 상태를 내려 N-C7/N-C8 문구가 잘리지 않게 했다(80×24에서는 한 줄 유지).
