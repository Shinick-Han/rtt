# W6 R4 보고서 — 실기기 확인 화면 수정 4건

- 작업 브랜치: `rtt/w6-tui` (기준 커밋: `c4c6105`)
- 수정 범위: `crates/rtt-tui` 및 `reports/W6-r4-fixes.md`만 수정 (`rtt-uicommon`, `rtt-core`, 창 버전 수정 0건)

## 1. 변경 요약

- **R4-1 전사 모드의 현재·지난 문장 강조**
  - `crates/rtt-tui/src/current_renderer.rs`: `BoldCurrentRenderer::build_lines`에서 번역 문자열이 비어 있고 상태가 `RowStateKind::Done`일 때 원문(`english`)에 `primary_bold` 적용. 번역이 있는 항목 및 `Pending`/`Failed` 항목은 기존 그대로 유지.
  - `crates/rtt-tui/src/render.rs`: `build_past_entry_lines`에서 번역이 비어 있고 상태가 `RowStateKind::Done`인 지난 항목의 원문에 `body` 적용. 번역이 있는 항목 및 `Pending`/`Failed` 항목은 기존 그대로 유지.
- **R4-2 비번역 모드에서 `"중간 번역 꺼짐"` 숨김**
  - `crates/rtt-tui/src/state.rs`: `TuiState::active_alert`에서 `display_mode != DisplayMode::Translate`(`Transcribe`, `RecordOnly`)일 때 상태 대체 문구 생성 시 `partial_translation_on = true`로 마스킹해 `PARTIAL_OFF_TEXT`만 제외. `"단축키 등록 실패"`와 `Notice`/세션 알림은 그대로 표시되며, 번역 모드에서는 기존과 동일.
- **R4-3 알림 줄과 내용 사이 빈 줄 1개 확보**
  - `crates/rtt-tui/src/render.rs`: `render_live_content`(틀 있는 배치와 좁은 창 배치 공용) 및 `render_sessions_content`에서 알림/상태 줄이 표시될 때 남은 높이가 있으면 그 위에 빈 줄 1줄을 확보. 알림이 없을 때는 기존 배치와 동일.
- **R4-4 녹음만 모드의 실시간 키 안내에서 `"Enter 답변"` 제거**
  - `crates/rtt-tui/src/render.rs`: `render_bottom_border_hints` 및 `render_frameless_footer`에 `display_mode`를 전달해 `DisplayMode::RecordOnly`일 때 실시간 화면 키 안내를 `F2 녹음 · Tab 화면`(좁은 창에서는 `F2 녹음 · q 종료`)으로 표시. 전사·번역 모드는 기존과 동일.

## 2. 규칙 번호 ↔ 테스트 이름 표

| 규칙 | 내용 | 테스트 이름 |
|---|---|---|
| R4-1 | 번역 없는 `Done` 최신 문장 `primary + BOLD`, 지난 문장 `body`; 번역 있는 항목·`Pending`·`Failed` 무회귀 | `current_renderer::tests::r4_1_current_done_without_translation_uses_primary_bold_while_pending_and_failed_stay_muted`, `render::tests::r4_1_transcribe_done_without_translation_promotes_current_and_past_source_roles` |
| R4-2 | 전사·녹음만 모드에서 `"중간 번역 꺼짐"` 숨김, `"단축키 등록 실패"`·`Notice` 유지, 번역 모드 기존 유지 | `state::tests::r4_2_hides_partial_off_only_in_non_translate_modes_while_keeping_hotkey_and_notice` |
| R4-3 | 틀 있는 배치·좁은 창 배치 모두 알림 줄 위 빈 줄 1줄 확보, 알림 없을 때 무변화 | `render::tests::r4_3_reserves_blank_row_above_alert_in_framed_and_narrow_layouts_only_when_present` |
| R4-4 | 녹음만 모드 실시간 키 안내에서 `"Enter 답변"` 제외(`F2 녹음 · Tab 화면`), 전사·번역 모드 유지 | `render::tests::r4_4_record_only_mode_omits_enter_reply_hint_while_transcribe_and_translate_keep_it` |

- R4-3으로 인해 수정한 기존 스냅샷성 테스트: **0건** (기존 테스트 전부 무수정 통과).

## 3. 검증 결과

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace`: **290 passed / 0 failed / 6 ignored** (`rtt-tui`: 단위 55 + 통합 6 = 61 passed, 1 ignored)
- 비-테스트 코드(`crates/rtt-tui/src/*.rs`, `crates/rtt-tui/examples/*.rs`) `unwrap`/`expect`/`panic!`/`unsafe` 감사: **0건**
- 실제 OpenAI 호출: **0회**, 소리 내는 시험: **0회**

## 4. 미검증 항목

- **미검증**: 실제 `LiveCaptions.exe`·실제 Windows Terminal 창에서 R4-1~R4-4 수동 육안 확인(비대화형 환경; `TestBackend` 단위 렌더링 테스트로 대체 검증).
