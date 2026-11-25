# W6 S3b 보고서 — 세션·재생 화면, 탐색기, 가짜 SessionBackend 및 다시 그리기 규칙

- 작업 브랜치: `rtt/w6-tui` (기준 병합 커밋: `b218807`, S0 `rtt-session-core` 포함)
- 소유 범위 준수: `crates/rtt-tui`, 루트 `Cargo.toml` (`[workspace.dependencies]` 한 줄 추가), `Cargo.lock`, `reports/W6-s3b-screens.md` (다른 crate 수정 0건)

## 1. 변경 요약

- **`crates/rtt-tui/src/state.rs` (U-6, SessionUpdate 상태 적용)**
  - `TuiAction::Session(SessionCommand)` 추가, `DisplayMode::from(WorkMode)` 연결.
  - 세션 목록·모드·녹음 상태(레벨 3칸 히스토리)·재생 상태·전사 목록·안내/오류는 전부 `TuiState::apply_session_update` / `apply_session_updates`를 통해서만 갱신.
  - `SessionUpdate::Player(Open)` 수신 시 재생 탭 자동 열기·전환, `Closed` 수신 시 재생 탭 숨김·세션 탭 복귀.
  - `SessionUpdate::TranscriptUpsert` 수신 시 `sentence` 키 기준 제자리 교체 및 `(pos.part, pos.offset_ms, sentence)` 정렬 유지.
  - U-6 키 바인딩 구현:
    - 전역: `Tab`/`Shift+Tab`(화면 전환), `F2`(녹음 토글), `F3`(모드 순환), `F4`(새 세션), `q`/`Q`/`ㅂ`/`Ctrl+C`(종료).
    - 실시간: 기존 문구·동작·테마 무수정 유지(U-11).
    - 세션: `↑↓ PgUp PgDn Home End`(선택 이동), `Enter`(열기), `F5`(이어서 녹음), `F6`(인라인 이름 바꾸기 — `Enter` 확정, `Esc` 취소, 입력 중 전역 키 차단), `Delete`(2단계 확인 — 같은 줄에서 3초 안에 한 번 더 눌러야 `Trash` 발행, 이동/Esc/3초 경과 시 취소), `F7`(오디오 파일 탐색기 열기).
    - 재생: `Space`(재생/일시정지), `←→`(±5초), `Shift+←→`(±30초), `↑↓`(문장 선택 및 따라가기 해제), `Enter`(선택 문장 시점으로 이동), `End`(따라가기 재활성화), `Esc`(재생기 닫기).
  - `format_duration_compact`, `format_session_datetime` 헬퍼 추가.
- **`crates/rtt-tui/src/render.rs` & `crates/rtt-tui/src/wrap.rs` (U-7, U-8, U-9)**
  - `wrap::middle_truncate_path`: 긴 경로를 표시 폭에 맞춰 가운데 생략(`…`)하여 루트와 끝 폴더명을 보존.
  - 세션 화면(U-7): 첫 줄 저장 폴더 경로(`muted`, 가운데 생략), 빈 목록 문구(`세션이 없습니다 · F2 녹음 · F7 파일 열기`), 줄 형식(`[● ]MM-DD HH:MM  이름[(외부)]  길이  전사 n줄` / `원본 없음`), 선택 줄만 `selected` 배경, 인라인 이름 변경·삭제 확인·알림 줄, 오버플로 시 스크롤바, 하단 틀 키 안내(세션/이름변경/탐색기별 분기).
  - 재생 화면(U-8): 상단 제목(+ `실시간 전사 중`), 중앙 전사 목록(한국어 위·영어 아래, 현재 문장 `primary_bold`, 비추적 선택 문장 `selected` 배경, 전사 없으면 `전사 없음`), 하단 진행 막대(`━` `body`, `─` `rule`, 오른쪽 `MM:SS / MM:SS · 재생|일시정지|끝`), 하단 틀 키 안내.
- **`crates/rtt-tui/src/explorer.rs` (U-9)**
  - `ratatui-explorer` 0.3.0 래퍼 `AudioFileExplorer` 구현.
  - 기본 지원 확장자 상수 `DEFAULT_SUPPORTED_EXTENSIONS = &["wav", "flac", "mp3", "m4a", "ogg"]` 적용(S4에서 `rtt_audio::SUPPORTED_EXTENSIONS`로 교체 예정), 시작 폴더 `last_open_dir`, 파일 선택 시 `last_open_dir` 갱신.
  - `ratatui-explorer` 0.3.0 소스 검증 시 발견한 빈 디렉터리(`files().is_empty()`) 인덱싱/언더플로 패닉 및 `Input::Right`의 `swap_remove` 권한 오류 문제를 래퍼에서 사전 차단.
  - Windows 드라이브 전환 수단(`F8` 또는 드라이브 루트에서 `←`/`Backspace`) 추가.
  - `Theme::new()` 기반으로 내부 테두리·임의 색을 제거하고 역할 색(`body`, `primary`, `selected`)만 적용.
- **`crates/rtt-tui/src/runner.rs` (계획서 2.2)**
  - `run_tui_loop_with_backend` + `NoopSessionBackend` + `SessionTickScheduler` 구현.
  - 단일 스레드 소유(잠금 없음): `UiUpdate` → `on_ui_update`, 키 → `handle`, 종료 시 `backend.shutdown()` 선행 호출 후 `UiCommand::Quit`.
  - 다시 그리기 규칙(2.2): `backend.wants_tick()`이 `true`일 때만 최대 4 Hz(`SESSION_TICK_INTERVAL = 250ms`)로 `tick()` 호출. `wants_tick() == false` 대기 상태에서는 주기적 tick 및 다시 그리기 0회.
- **`crates/rtt-tui/src/fake_backend.rs` & `crates/rtt-tui/examples/demo.rs`**
  - 소리·디스크·네트워크 없이 동작하는 `FakeSessionBackend`를 `examples/demo.rs`에 연결(합성 녹음/외부/원본없음 세션 3종, 녹음 레벨/경과, 재생/탐색/따라가기, 실시간 전사 탭).

## 2. 규칙 번호 ↔ 테스트 이름 표

| 규칙 | 내용 | 테스트 이름 |
|---|---|---|
| 2.2 | 대기 중 주기적 다시 그리기 0회, `wants_tick()` 활성 시 최대 4 Hz tick | `runner::tests::redraw_rule_produces_zero_ticks_when_idle_and_caps_at_4hz_when_active`, `fake_backend::tests::fake_backend_wants_tick_only_when_recording_or_playing` |
| U-6 | 전역(`F2`/`F3`/`F4`/`Tab`/`Shift+Tab`/`q`)·세션(`↑↓HomeEnd`/`Enter`/`F5`/`F6` 이름변경/`Delete` 2단계·3초 만료/`F7`)·재생(`Space`/`←→`/`Shift+←→`/`↑↓`/`Enter`/`End`/`Esc`) 키 바인딩 | `state::tests::u6_global_and_sessions_keys_emit_commands_rename_and_two_step_trash`, `state::tests::u6_player_keys_and_session_updates_drive_tab_follow_seek_and_close`, `state::tests::tab_switching_hides_closed_player_and_cycles_visible_tabs` |
| U-7 | 세션 화면 경로 가운데 생략, 빈 목록 문구, 행 형식(`(외부)`, `원본 없음`, `●`), 선택 줄만 `selected` 배경 | `render::tests::u7_sessions_screen_renders_path_empty_state_rows_recording_dot_and_selected_bg`, `wrap::tests::middle_truncate_path_preserves_prefix_and_tail_within_width` |
| U-8 | 재생 화면 제목, 전사 목록(현재 `primary_bold`, 선택 `selected` 배경, `전사 없음`, `TranscriptUpsert` 정렬/교체), 진행 막대 `━`/`─` 및 `MM:SS / MM:SS` | `render::tests::u8_player_screen_renders_title_transcript_highlight_progress_bar_and_empty_state`, `state::tests::session_update_transcript_upsert_replaces_and_sorts_by_position`, `fake_backend::tests::fake_backend_enforces_exclusivity_seek_and_live_transcribe_upsert` |
| U-9 | `ratatui-explorer` 0.3.0 한글 경로/파일명, 확장자 필터, 드라이브 전환, 빈/읽기불가 폴더 무패닉, 역할 테마 적용 | `explorer::tests::explorer_filters_extensions_and_handles_korean_paths`, `explorer::tests::explorer_drive_picker_switches_working_directory`, `explorer::tests::explorer_handles_empty_or_unreadable_directory_without_panicking` |
| U-4/U-5/U-11 | 5종 창 크기(120x40, 80x24, 60x16, 40x10, 39x9) × 3종 테마 무패닉, 기존 실시간 화면 무회귀 | `render::tests::s3b_sessions_and_player_never_panic_across_five_sizes_and_three_themes`, `render::tests::s3a_five_sizes_and_three_themes_render_frame_and_39x9_fallback_without_panic`, `render::tests::renders_dark_and_light_theme_roles_without_dim_or_background` |

## 3. 검증 결과 (`scripts\check.ps1` 및 감사)

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace`: **197 passed / 0 failed / 3 ignored** (`rtt-tui`: 단위 48 + 통합 3 = 51 passed)
- 비-테스트 코드(`crates/rtt-tui/src/*.rs`, `crates/rtt-tui/examples/*.rs`) `unwrap`/`expect`/`panic!`/`unsafe` 감사: **0건**
- `cargo tree -p rtt-tui -e normal` 중 `slint`/`winit` 검색: **0건**
- 실제 OpenAI 호출: **0회**

## 4. 추가 의존성과 근거 (search-first)

| 크레이트 | 버전 | 라이선스 | 추가된 하위 크레이트 (`Cargo.lock`) | 채택 근거 및 주의점 |
|---|---|---|---|---|
| `ratatui-explorer` | `0.3.0` (`default-features = false`) | MIT | `educe 0.6.0` (proc-macro), `enum-ordinalize 4.4.2`, `enum-ordinalize-derive 4.4.2` (proc-macro) | `ratatui 0.30.2` 호환, `slint`/`winit`/`tokio` 없음, `Theme::new()`로 무테두리·역할색 적용 가능, Windows 한글 경로·숨김 파일 지원 확인. 단 0.3.0 소스에서 빈 목록(`files.is_empty()`) 인덱싱 패닉과 `Input::Right`의 `swap_remove` 문제를 확인하여 `AudioFileExplorer` 래퍼에서 사전 차단하고 드라이브 전환(`F8`/루트 `←`)을 보강함. |

## 5. 미검증 항목

- **미검증**: 실제 Windows Terminal 대화형 창에서 `cargo run -p rtt-tui --example demo` 수동 키 조작·시각 확인(비대화형 에이전트 환경; 단위·`TestBackend` 렌더링 테스트로 대체 검증).
- **미검증**: 실제 `SessionController`(`rtt-session`)·`rtt-audio`·`start_gated` 연동 및 실기기 녹음/재생/CPU·메모리 측정(다음 단계 S4 범위).
