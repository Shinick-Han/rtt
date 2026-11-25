# W6 M4 보고서 — 대화형 화면, F9, 상태 줄, `--mic`, 대화형 demo (M4a 포함)

- 작업 브랜치: `rtt/w6-tui` (M0 병합 기준: `f4ea97d`, 선행 커밋 M4a: `a45d8f9`)
- 소유 범위 준수: `crates/rtt-tui`, `crates/rtt-uicommon/src/format.rs`(`FormattedRow.speaker` 필드 추가만, 창 버전 동작 불변), `reports/W6-mic-m4.md` (외부 의존성 추가 0건)

## 1. 변경 요약

- **M4a (`a45d8f9`) — 대화형 오른쪽 정렬 줄바꿈 바탕 함수**
  - `crates/rtt-tui/src/wrap.rs`: `dialogue_item_width`(폭 40 미만 100%, 40 이상 `floor(w * 0.8)` 최소 30칸·내용 폭 이하), `right_align_offset`, `wrap_right_aligned`(`AlignedLine`, 한글 2칸 폭 기준 오른쪽 끝 밀착).
- **`crates/rtt-uicommon/src/format.rs`**
  - `FormattedRow`에 `pub speaker: Option<Speaker>` 추가 및 `format_entry`에서 `entry.speaker` 복사(창 버전 `rtt-ui`/`rtt-app` 수정 0건).
- **MU-1 F9 및 키 안내 (`state.rs`, `render.rs`)**
  - 모든 화면에서 `F9` → `SessionCommand::CycleMic`. 파일 탐색기·인라인 이름 변경이 열려 있으면 그쪽이 먼저 키를 받음.
  - 실시간 화면 하단 틀 키 안내에서 폭이 허락할 때 `F2 녹음` 뒤에 `F9 마이크` 추가(`Enter 답변 · F2 녹음 · F9 마이크 · Tab 화면`, 녹음만 모드 `F2 녹음 · F9 마이크 · Tab 화면`).
- **MU-2·MU-3 상태 줄 좌·우 확장 (`state.rs`, `render.rs`)**
  - `SessionUpdate::Mic { mode, captions }`로 `TuiState` 갱신. 마이크 끔(`Off`)이면 오른쪽 표시 생략, `Record`→`마이크 녹음`(`body`), `Transcribe`+`On`→`마이크 전사`(`body`), `Pending`→`마이크 전사…`(`muted`), `Failed`→`마이크 전사 실패`(`danger`), 녹음만 모드의 `Transcribe`→`마이크 전사`(`muted`).
  - `RecordingBadge.mic_level_bars` 추가: 마이크 트랙 녹음 중일 때 왼쪽에 `● HH:MM:SS 상대 ▃▅▂ 나 ▂▁▁  이름`(레이블·레벨 `muted`), 마이크 트랙 없으면 기존과 동일.
  - 축약 우선순위: 세션 이름 → 마이크 레벨 → 시스템 레벨 → 비용 → 마이크 표시 순으로 생략하고 `● HH:MM:SS`와 모드는 끝까지 유지.
- **MU-4·MU-5 대화형 좌·우 배치 (`render.rs`)**
  - 화면 목록 전체(실시간 기록 / 재생 전사) 중 `speaker.is_some()`인 항목이 하나라도 있을 때만 대화형으로 전환. 하나도 없으면 기존 렌더 경로 그대로 실행(출력 동일).
  - `Them`·`Unknown`·`None`: 왼쪽 정렬, 폭 `dialogue_item_width`, 한국어 위·영어 아래, 기존 색 규칙 유지.
  - `Me`: 줄마다 오른쪽 끝 밀착, 폭 `dialogue_item_width`, 영어 `body`(굵게 없음), 번역이 있으면(`translate_me`) 아래에 한국어 `muted`.
  - 강조(`primary + BOLD`): 마지막 `Them`/`Unknown`/`None` 항목 하나에만 부여(`Me`가 최신이어도 강조하지 않음). 시간 순서(새 항목이 아래) 엄격 보존 — 기존 `CurrentSentenceRenderer` 트레이트 구조 변경 없이 강조 항목을 시간 순서 슬롯에서 렌더링.
  - 말풍선·테두리·배경·이름표 없음(장식 0). 좁은 창(U-4 대체 배치)에서도 동일 규칙(40 미만 100% 폭 + 오른쪽 정렬).
  - 재생 화면(MU-5): 전사 목록에 동일 대화형 배치 적용, 선택 줄의 `selected` 배경은 항목이 차지한 줄의 내용 폭 전체에 표시.
- **MU-6 `--mic` CLI (`cli.rs`, `main.rs`, `runner.rs`)**
  - `--mic off|record|transcribe` (`--mic=...` 포함) 파싱 및 `TuiLaunchConfig.mic_override` 연결.
- **MU-9 가짜 백엔드 및 대화형 demo (`fake_backend.rs`, `examples/demo.rs`)**
  - `FakeSessionBackend`: `SetMic`/`CycleMic`, `SessionUpdate::Mic`, 듀얼 트랙 `mic_level`, MS-6 녹음 중 마이크 토글 part 전환, 대화형 세션(`대화형 시연 세션`: `Them`/`Me`/`Unknown` 혼합 + `Me` 최신) 지원.

## 2. demo 실행 방법 (Windows Terminal 확인용, MU-9)

실제 LiveCaptions·마이크·스피커·OpenAI 호출 없이 가짜 백엔드로 바로 확인할 수 있습니다.

```powershell
# 1. 기본 대화형 장면 (상대·나·미확인 혼합 + 내 문장이 최신 + 마이크 전사 상태 줄)
cargo run -p rtt-tui --example tui-demo -- --theme dark

# 2. 듀얼 트랙 녹음 상태 줄(● HH:MM:SS 상대 ▃▅▂ 나 ▂▁▁) + 정지 스냅샷(캡처용)
cargo run -p rtt-tui --example tui-demo -- --theme dark --recording --static

# 3. 밝은 테마 / plain 테마 확인
cargo run -p rtt-tui --example tui-demo -- --theme light --recording --static
cargo run -p rtt-tui --example tui-demo -- --theme plain --recording --static

# 4. 마이크 끔(기존 비대화형 화면과 동일 확인)
cargo run -p rtt-tui --example tui-demo -- --theme dark --mic off
```

- 실행 중 키 확인: `F9`(마이크 모드 순환), `F2`(녹음 토글), `Tab`(세션 화면 → `대화형 시연 세션` `Enter`로 재생 화면 MU-5 확인), 창 폭 40 미만으로 줄여 좁은 창(100% 폭 오른쪽 정렬) 확인.

## 3. 규칙 번호 ↔ 테스트 이름 표

| 규칙 | 내용 | 테스트 이름 |
|---|---|---|
| M4a | 항목 폭 80%(최소 30칸, 40 미만 100%), 한글 2칸 오른쪽 정렬 줄바꿈 | `wrap::tests::m4a_dialogue_item_width_follows_80_pct_min_30_and_100_pct_below_40`, `wrap::tests::m4a_wrap_right_aligned_korean_english_mixed_touches_exact_right_edge` |
| MU-1 | 전역 `F9` → `CycleMic`, 탐색기 우선 수신, 실시간 키 안내 `F9 마이크` | `state::tests::mu1_f9_cycles_mic_globally_and_explorer_takes_precedence`, `fake_backend::tests::fake_backend_cycles_mic_and_emits_mic_level_when_recording`, `render::tests::r4_4_record_only_mode_omits_enter_reply_hint_while_transcribe_and_translate_keep_it` |
| MU-2·MU-3 | 상태 줄 오른쪽 마이크 5종 상태(`Off`/`Record`/`Pending`/`On`/`Failed`/녹음만 muted), 왼쪽 `상대`/`나` 이중 레벨, 축약 순서 | `render::tests::mu2_mu3_status_bar_mic_states_dual_levels_and_shrink_priority` |
| MU-4·MU-8 | 폭 40·80·120 + 좁은 창 38x12 대화형 배치, 한글·영어 혼합 오른쪽 끝 밀착, `Me` 최신 시 마지막 비-`Me` 강조·시간 순서 유지, 배경색 0, 마이크 끔 시 기존 렌더 동등 | `render::tests::mu4_mu8_dialogue_layout_widths_40_80_120_right_edge_highlight_and_mic_off_equivalence` |
| MU-5 | 재생 화면 대화형 좌·우 배치 및 `selected` 배경 내용 폭 전체 적용 | `render::tests::mu5_player_dialogue_layout_and_full_width_selected_background` |
| MU-6 | `--mic off|record|transcribe` 파싱 및 잘못된 값 거부 | `cli::tests::mu6_parses_mic_flag_and_rejects_invalid_values` |

- MU-1(`F9 마이크` 키 안내 추가)으로 기존 80칸 하단 키 안내 단언을 갱신한 테스트 3건: `render::tests::renders_empty_state_with_frame_tabs_hints_and_status`, `render::tests::renders_all_five_reply_states_and_copied_indicator`, `render::tests::r4_4_record_only_mode_omits_enter_reply_hint_while_transcribe_and_translate_keep_it`.

## 4. 검증 결과

- `cargo fmt --check`: 통과
- `cargo clippy --workspace --all-targets -- -D warnings`: 통과
- `cargo test --workspace`: **305 passed / 0 failed / 6 ignored** (`rtt-tui`: 단위 63 + 통합 6 = 69 passed, 1 ignored; `rtt-uicommon`: 12 passed; `rtt-ui`: 6 passed)
- 비-테스트 코드 `unwrap`/`expect`/`panic!`/`unsafe` 감사(`crates/rtt-tui/src/*.rs`, `examples/*.rs`, `crates/rtt-uicommon/src/format.rs`): **0건**
- `cargo tree -p rtt-tui -e normal` 중 `slint`/`winit`: **0건**
- 실제 OpenAI 호출·실제 장치(LiveCaptions·마이크·스피커) 실행: **0회**

## 5. 미검증 항목

- **미검증**: 실제 Windows Terminal 창에서 `demo` 육안 캡처 확인(오케스트레이터 확인 예정).
- **미검증**: 실제 `WasapiActivityMeter`·`SessionController::with_mic_recorder`·`LiveCaptionsSource::with_mic_switch` 조립(M5 범위).

## 6. R5 — example 이름 충돌 해결 (`demo` → `tui-demo`)

- `crates/rtt-tui/examples/demo.rs`를 `crates/rtt-tui/examples/tui-demo.rs`로 변경해 `rtt-ui`의 `demo` 예제와의 출력 파일 충돌(`output filename collision` / `LNK1104`)을 제거함(`rtt-ui` 미수정).
- `docs/tui-plan.md`, `docs/tasks/W6-session.md`, `crates/rtt-tui/README.md`, `crates/rtt-tui/src/fake_backend.rs`, 본 보고서 2절의 실행 명령을 `--example tui-demo`로 갱신함.
- 검증: `scripts\check.ps1` 통과 (**305 passed / 0 failed / 6 ignored**), 전체 출력에 `"output filename collision"` **0건** 확인.

