# W3 REVIEW 보고서 (`rtt/w3-review`) — M1

작업 경로: `C:\Users\user\source\RTT\.worktrees\r3` (브랜치 `rtt/w3-review`)  
빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\r3\target`

---

## 1. 완료 항목 / 미완료 항목 / 미검증

- **완료 (M1 범위: 5.4 R-U1, R-17~R-20, 4.3, 4.6 RV-1~RV-10, RT-7)**:
  - **설정 명령 처리 (`crates/rtt-session/src/settings.rs`)**:
    - `SettingsCommand::SetReview(bool)`: `rtt_store::update_config_keys`로 `notes_review` 영속 저장, `SharedNotesSettings::set_review` 갱신, `SettingsUpdate::Status` 송신; 저장 실패 시 `Failed(SavingNotes)` 반환 및 메모리 값 유지.
    - `SettingsCommand::SetReviewDatabase { id, title }`: 현재 `NotesExport::Notion`에 `review_db`/`review_db_title` 저장 및 `SharedNotesSettings::set_export` 갱신(Notion 대상이 아니면 `Failed(SavingNotes)`). 같은 Notion 부모 페이지 재선택 시 기존 `review_db` 보존.
    - `SettingsCommand::ListReviewDatabases`: 백그라운드 워커 스레드에서 `ReviewDbLister::list()` 실행(`Busy(ListingReviewDatabases)` → `ReviewDatabases { items, problems }`), `Cancel` 시 세대 번호로 늦은 결과 폐기.
    - `SettingsCommand::CheckReviews`: `ReviewTrigger::check_now()` 호출.
    - 단위 테스트 2건(`review_tests`).
  - **노트 영역 브리프 상태 줄 (`R-17`, `RV-1`~`RV-7`)**:
    - `format_review_state` 및 `REVIEW_*_TEXT` 상수 구현; `render_notes_content`에서 요약 아래에 브리프 상태 한 줄 표시(`Failed`는 `theme.danger()`, 나머지는 `theme.muted()`).
    - `has_notes_content` 및 빈 노트 문구 조건에 비-`Idle` `notes.review` 반영.
  - **Live 상태 줄 승인 대기 수 (`R-18`, `RV-8`)**:
    - `render_framed`·`render_status_bar`에서 Live 탭일 때 `pending > 0`이면 오른쪽 비용 앞(`· {n} in review · Today $...`)에 흐린 색(`muted`)으로 표시, 좁은 화면(예: 52×16 녹음 중)에서는 언어 다음 순위로 자동 생략, 클릭 비활성(M-7).
    - 80×24 Live 하단 안내 줄(`Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+L Clear`) 및 기존 배치 무변경.
  - **설정 탭 `Review` 줄·작은 메뉴·Notion 데이터베이스 고르기 (`R-19`, `R-20`, `RV-9`, `RV-10`)**:
    - `SettingsRow::NotesReview`(`Export to` 아래, 총 10개 행), 값 표시(`Off` / `On · local only` / `On · {folder}/Review` / `On · {db title}` / `On · select database`).
    - `Off` 상태에서 `Enter`: Obsidian/로컬/DB 지정된 Notion은 즉시 `SetReview(true)`, DB 미지정 Notion은 `ListReviewDatabases` → `ReviewDbPicker`에서 유효 DB 선택 시 `SetReviewDatabase` 후 `Status` 수신에서 `SetReview(true)` 자동 연쇄(`pending_enable_review`, 저장 실패 시 해제).
    - `On` 상태에서 `Enter`: 작은 `ReviewMenu`(`Check now` / `Off`, Notion은 `Select database`·`Change database` 포함) 표시.
    - `ReviewDbPicker`: `valid == false`인 데이터베이스는 `muted`(흐린 색)로 표시하며 키보드·마우스 모두 선택 불가, 아래에 `RV-10`(`Needs a Status property with Pending, Approved, Rejected, Merged`) 안내 유지(12개 이상 스크롤 목록·52×16에서도 표시).
    - 마우스(`liveui-plan` 4장): `SettingsRow::NotesReview`, `ReviewMenu`, `ReviewDbPicker`의 `HitTarget` 등록·클릭·더블클릭(무효 DB 차단)·휠(±3)·M-8 모달 차단.
  - **테스트 및 캡처 (`RT-7`)**:
    - `crates/rtt-tui/tests/review_ui_tests.rs` 6건 작성 및 `reports/W3-review-captures.md` (80×24·52×16 각 5장면, 총 10장면) 생성.
- **미완료**: 없음.
- **미검증**:
  - 실제 터미널 창 실행 및 실제 마우스 클릭/휠 조작(창·소리 금지 규칙에 따라 `ratatui::TestBackend`로만 검증).
  - 실제 `bitefoundry-obsidian` / `notion` CLI 및 실제 LLM 호출(금지 규칙에 따라 가짜 `ReviewDbLister`·`ReviewTrigger`·`FakeSettingsBackend`로 검증).

---

## 2. 바꾼 파일

- `crates/rtt-session/src/settings.rs` — `SetReview`, `SetReviewDatabase`, `ListReviewDatabases`, `CheckReviews` 처리, 동일 Notion 부모 재선택 시 `review_db` 보존, `review_tests` 2건.
- `crates/rtt-tui/src/settings_ui.rs` — `format_review_setting_value`, `REVIEW_CHECK_NOW_LABEL`, `REVIEW_DB_INVALID_REASON`, `ReviewMenuItem`/`ReviewMenuAction`/`ReviewMenuState`, `ReviewDbPickerAction`/`ReviewDbPickerState`, `SettingsRow::NotesReview`, `SettingsSubView::{ReviewMenu, LoadingReviewDatabases, ReviewDbPicker}`, `SettingsTabState::pending_enable_review`, `render_review_menu`, `render_review_db_picker`, `Notes` 구역 `Review` 줄 렌더링.
- `crates/rtt-tui/src/render.rs` — `render_notes_content` 브리프 상태 줄(RV-1~RV-7), `render_framed`·`render_status_bar` Live 탭 `{n} in review`(RV-8) 및 축소 우선순위.
- `crates/rtt-tui/src/state.rs` — `REVIEW_*_TEXT` 상수·`format_review_state`, `has_notes_content`, `apply_settings_update` (`Status` `pending_enable_review` 연쇄, `Failed(ListingReviewDatabases/SavingNotes)`, `ReviewDatabases`), `handle_settings_key` (`NotesReview`, `ReviewMenu`, `LoadingReviewDatabases`, `ReviewDbPicker`).
- `crates/rtt-tui/src/mouse_settings.rs` — `ReviewMenu`·`ReviewDbPicker`의 `PickerRow` 클릭·더블클릭(`db.valid` 검사)·휠 처리.
- `crates/rtt-tui/src/fake_backend.rs` — `FakeSettingsBackend`에 `with_review_databases`, `set_review_db_error` 및 Review 명령 4종 구현.
- `crates/rtt-tui/src/lib.rs` — 새 Review UI 공개 타입·상수·함수 재수출.
- `crates/rtt-tui/tests/liveui_m1_w3_tests.rs` — 10번째 설정 줄(`NotesReview`) 추가에 맞춰 휠 하단 클램프 단언 갱신.
- `crates/rtt-tui/tests/review_ui_tests.rs` (신규) — RT-7 통합 테스트 6건(RV-1~RV-10, 상태 줄 축소, 설정 메뉴·DB 고르기, 마우스 대상, 80×24·52×16 캡처 일치).
- `reports/W3-review-captures.md` (신규) — 80×24·52×16 `TestBackend` 화면 캡처 10종.
- `reports/W3-review.md` (신규) — 이 보고서.

---

## 3. 키·마우스 동작 표

| 화면 / 상태 | 키 | 마우스 클릭 | 더블클릭 | 휠 (M-3) | M-8 모달 |
|---|---|---|---|---|---|
| Live 노트 영역 (`R-17`) | 기존 스크롤(`↑↓`/`PgUp`/`PgDn`/`Home`/`End`) 동일 | 초점 이동(기존 `NotesPane`) | — | 노트 스크롤 | — |
| Live 상태 줄 `{n} in review` (`R-18`) | — | 무시(비대화형, 비용과 동일) | 무시 | 무시 | — |
| Settings `Overview` — `Review` 줄 | `↑↓` 이동, `Enter` 활성화(Off→On 또는 Notion DB 조회 / On→`ReviewMenu`) | 미선택 시 선택, 이미 선택된 줄이면 `Enter` | 선택 후 `Enter` | `↑`/`↓` 3회 | — |
| Settings `ReviewMenu` (`Check now` / `[Select/Change database]` / `Off`) | `↑↓`/`Home`/`End` 이동, `Enter` 실행(`CheckReviews` / `ListReviewDatabases` / `SetReview(false)`), `Esc` 닫기 | 항목 선택(`PickerRow`) / 안내 줄 버튼(`Key`) | 선택 후 `Enter` | `↑`/`↓` 3회 | 상단 탭·배경 줄 차단 |
| Settings `LoadingReviewDatabases` | `Esc` 취소(`SettingsCommand::Cancel` 후 `Overview`) | 안내 줄 없음 | — | 무시 | 상단 탭 차단 |
| Settings `ReviewDbPicker` (`valid == true` 행) | `↑↓`/`PgUp`/`PgDn`/`Home`/`End` 유효 행만 이동, `Enter` 저장(`SetReviewDatabase`, Off→On 시 `SetReview(true)` 연쇄), `Esc` 닫기 | 해당 유효 행 선택(`PickerRow`) / 안내 줄 버튼(`Key`) | 선택 후 `Enter` | 유효 행 간 `↑`/`↓` 3회 | 상단 탭·배경 줄 차단 |
| Settings `ReviewDbPicker` (`valid == false` 흐린 행) | 건너뜀(선택·`Enter` 불가, 모두 무효면 `Enter` 무시) | 무시(선택 불가) | 무시(실행 차단) | 포인터 위에서도 목록 스크롤(`↑`/`↓` 3회) | 상단 탭·배경 줄 차단 |

---

## 4. 테스트 결과

- 측정 방법: `C:\Users\user\source\RTT\.worktrees\r3`에서 `cargo fmt` 후 `.\scripts\check.ps1` 실행(네트워크·실제 CLI·창·소리 없음).
- 결과: **`ALL CHECKS PASSED`**
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
  - `cargo test --workspace`: **542 passed, 0 failed, 15 ignored** (총 64 스위트; M0 534 + `rtt-session::settings::review_tests` 2 + `rtt-tui::review_ui_tests` 6)
    - `rtt-session` lib (`review_tests` 포함): 통과
    - `rtt-tui/tests/review_ui_tests.rs` (RT-7): **6 passed, 0 failed**
    - `rtt-tui/tests/liveui_m1_w3_tests.rs` (UT-6): 통과
    - `rtt-tui/tests/notes_ui_tests.rs` (NT-9): **5 passed, 0 failed**
  - `node scripts/sync-version.mjs --check`: 통과 (`0.6.0`)
  - `node scripts/check-hangul.mjs`: 통과 (`no Hangul in 119 files`)
- 기존 프롬프트 4개(`translate_system.txt`, `reply_system.txt`, `keynotes_system.txt`, `summary_system.txt`) 무변경 확인(`git diff main` 비어 있음), 새 외부 의존성 없음.

---

## 5. 계획과 다르게 한 것

1. **Notion `Review` 메뉴의 `Select database` / `Change database` 항목 추가**: 계획서 R-19는 `Off`→`On` 전환 시 DB가 없으면 목록을 띄우고 `On` 상태에서는 `Check now`/`Off` 목록을 명시한다. `notes_review` 기본값이 `true`인 상태에서 사용자가 나중에 `Export to`를 Notion으로 바꾸거나 기존 DB를 교체할 수 있도록, Notion 대상일 때 `ReviewMenu` 안에 `Select database`(미지정 시) 또는 `Change database`(지정 시) 항목을 함께 두고, `Review` 줄에는 `On · select database`를 표시하도록 했다(Obsidian·로컬 대상에서는 정확히 `Check now` / `Off` 2개만 표시).
2. **`ReviewDbPicker`의 `RV-10` 공간 우선 보장**: Notion 데이터베이스가 12개 이상이라 목록이 스크롤되는 52×16 화면에서도 `Needs a Status property with Pending, Approved, Rejected, Merged` 설명이 밀려 사라지지 않도록 목록 최소 표시 높이를 최대 3줄로 잡고 나머지 여유에서 설명 줄을 먼저 확보했다.
3. **`SetReviewDatabase` 후 `SetReview(true)` 2단계 연쇄**: `SettingsBackend` 계약(4.3)의 두 명령(`SetReviewDatabase`, `SetReview`)을 변경하지 않고 Off→On 흐름을 원자적으로 보이게 하기 위해 `SettingsTabState::pending_enable_review`를 두고, `SetReviewDatabase`가 성공 `SettingsUpdate::Status`를 돌려줄 때만 `SetReview(true)`를 이어 보내며 저장 실패 시 플래그를 해제했다.
