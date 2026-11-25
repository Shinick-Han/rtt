# W6 R3 보고서 — 역할 기반 회색 단계 테마 + OSC 11 자동 감지 + 좌우 여백

- 작성일: 2026-11-25
- 브랜치: `rtt/w6-tui`
- worktree: `C:\Users\user\source\RTT\.worktrees\w6`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w6\target` (WorkBite Task ID 없음)
- 증거 CSV: `C:\Users\user\source\evidence\rtt\w6-r3-demo-60s.csv`

## 1. 완료한 작업 항목과 미완료 항목

### 완료 (R3-1 ~ R3-3)

#### R3-1. 역할(role) 기반 회색 단계 테마 (`crates/rtt-tui/src/theme.rs`, `src/render.rs`, `src/current_renderer.rs`)
- `crates/rtt-tui/src/theme.rs` 신설: `ThemeChoice`(`Auto`, `Dark`, `Light`, `Plain`), `Theme`(`Dark`, `Light`, `Plain`), 5개 역할(`primary_bold`, `primary`, `body`, `muted`, `rule`, `danger`).
- `render.rs`와 `current_renderer.rs`에서 직접 `Style::default().add_modifier(...)`나 `Color::Red`를 생성하지 않고 모든 스타일을 `Theme` 역할 메서드를 통해 조회하도록 교체.
- 팔레트 3종 구현:
  - `dark` (`Color::Rgb`, `DIM` 0건, 배경색 0건): `primary` `#ffffff` (+ 현재 문장 `BOLD`, 답변 영어 굵게 없음), `body` `#c8c8c8`, `muted` `#8c8c8c`, `rule` `#555555`, `danger` `#f14c4c`.
  - `light` (`Color::Rgb`, `DIM` 0건, 배경색 0건): `primary` `#000000` (+ 현재 문장 `BOLD`, 답변 영어 굵게 없음), `body` `#3c3c3c`, `muted` `#707070`, `rule` `#c4c4c4`, `danger` `#c62828`.
  - `plain` (R2와 동일, 배경색 0건): 기본 전경 + `BOLD`/`DIM` + 오류 ANSI `Red`.
- 답변 줄을 span 단위로 분리해 번호(`1`..`3`)·`복사됨`·한국어는 `muted`, 영어 본문은 `primary`(굵게 없음)로 지정; 하단 키 안내는 키 이름(`Enter`, `q`, `1-3`, `Esc`)을 `body`, 설명과 `·`·비용·스피너·`추천 중`을 `muted`로 지정.

#### R3-2. 테마 선택 (`--theme`, `NO_COLOR`, OSC 11 자동 감지)
- `parse_theme_from_args`: `rtt-tui` 본체(`src/main.rs`)와 `examples/demo.rs` 모두 `--theme auto|dark|light|plain`(기본 `auto`) 지원. 잘못된 값이면 화면 모드 진입 전 stderr에 한 줄 오류 출력 후 종료 코드 1 반환.
- `NO_COLOR`: 비어 있지 않게 설정되어 있으면 `--theme` 인자와 무관하게 OSC 11 질의 없이 즉시 `plain` 선택.
- `auto`: raw mode·대체 화면 진입 전에 `terminal_colorsaurus::background_color`로 OSC 11을 1회만(최대 200ms, `AUTO_DETECT_TIMEOUT`) 질의해 `perceived_lightness() > 0.5`이면 `light`, 아니면 `dark`, 응답 실패 시 `plain`으로 폴백. 실행 중 주기적 질의 없음.
- 시작 시 `ThemeResolution::log_info()`로 선택한 테마·요청값·`NO_COLOR`·자동 감지 성공 여부를 `log::info!(target: "rtt_tui", ...)` 한 줄로 기록.

#### R3-3. 좌우 1칸 여백
- 화면 전체에 왼쪽 1칸(`x = 0`)과 오른쪽 1칸(`x = W - 1`) 여백 적용(`inner_w = W - 2`, `x = 1..W-2`).
- 기록 영역 글 줄바꿈·`CurrentSentenceRenderer` 폭과 영역은 `W - 2` (`x = 1`), 오른쪽 끝 열(`x = W - 1`)은 스크롤바 thumb(`│`, `rule` 역할) 전용으로 유지.
- 답변 영역(상단 가로줄 `─` 포함)·안내 줄·하단 줄 모두 `x = 1..W-2`에 맞춰 하단 키 안내 오른쪽 끝과 스크롤바 바로 왼쪽 열(`x = W - 2`)이 일치.
- `CurrentSentenceInput`에 `pub theme: Theme` 추가(교체 가능 trait 구조 유지).
- 전체 폭 0~4 극단에서도 패닉 및 폭 초과 없이 안전 처리.

#### 문서 갱신
- `docs/tui-plan.md` 2.3, 3.1, 3.2, 3.3, 3.4 갱신(3.2에 역할 표 및 팔레트 3종 표 추가, 기존 기본색 설명을 `plain`으로 이동).
- `crates/rtt-tui/README.md` `--theme`, `NO_COLOR`, 역할 테마, 좌우 여백 설명 갱신.

### 미완료 / 미검증
- 실제 `LiveCaptions.exe`·실제 OpenAI API 연동 실행: 지시서 제한에 따라 **미검증**(실호출 0회).
- Windows Terminal 실화면 육안 확인(dark/light OSC 11 자동 감지 결과 및 회색 위계): 오케스트레이터 확인 예정.

## 2. 추가한 의존성 및 search-first 확인 근거

| 후보 | 버전 | 라이선스 | Windows OSC 11 | 의존성/충돌 평가 | 결정 |
|---|---|---|---|---|---|
| **`terminal-colorsaurus`** | **`1.0.3`** | **`MIT OR Apache-2.0`** | **지원** (Windows Terminal 1.22+, Win32 `WaitForSingleObject` + OSC 11, timeout 지정 가능) | 추가 신규 crate 3개뿐(`terminal-colorsaurus 1.0.3`, `terminal-trx 0.2.6`, `xterm-color 1.0.2`; `cfg-if`/`memchr`/`windows-sys 0.61`는 기존 워크스페이스 재사용). `crossterm`·`slint`·`winit` 의존 없음 | **채택** |
| `termbg` | `0.6.2` | `MIT OR Apache-2.0` | 부분(Win32/OSC) | `crossterm 0.28` 의존(워크스페이스 `crossterm 0.29`와 버전 충돌) + `mockall 0.13`·`simplelog 0.12`가 일반 의존성으로 포함 | 탈락 |
| `terminal-light` | `1.9.1` | `MIT` | 미지원(`xterm-query`가 `cfg(unix)` 전용) | Windows에서 OSC 11 대신 레거시 콘솔 속성 기반 | 탈락 |

- `cargo tree -p rtt-tui -e normal` 에서 `slint|winit` 일치: **0건**.

## 3. `scripts\check.ps1` 실행 결과

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 7.68s
==> cargo test --workspace
...
ALL CHECKS PASSED
```

- 전체 워크스페이스 테스트 합계: **173 passed, 0 failed, 3 ignored** (R2 기준 166 + 신규 R3 테스트 7개; `rtt-tui` unit 31 + integration 3 = 34개).
- `crates/rtt-tui/src`·`examples` 비-테스트 영역 `unwrap`/`expect`/`panic!`/`unsafe` 검사: **0건**.

## 4. R3 테스트 목록 및 60초 자원 측정

### 신규·갱신 테스트 목록
- **테마·CLI·`NO_COLOR` (`crates/rtt-tui/src/theme.rs`, `tests/integration_tests.rs`)**:
  - `theme::tests::parses_all_four_theme_choices_default_and_rejects_invalid`
  - `theme::tests::no_color_overrides_all_choices_without_invoking_auto_detector`
  - `theme::tests::auto_uses_detected_theme_and_falls_back_to_plain_on_failure`
  - `theme::tests::palette_roles_match_spec_with_no_bg_and_no_dim_on_dark_and_light`
  - `invalid_theme_flag_exits_with_code_one_and_error_line`
- **역할별 렌더링·`DIM` 0건·`bg` 0건·좌우 여백 (`crates/rtt-tui/src/render.rs`, `src/current_renderer.rs`)**:
  - `render::tests::renders_dark_and_light_theme_roles_without_dim_or_background` — `dark`/`light` 각각에서 현재 한국어=`primary+BOLD`, 지난 한국어=`body`, 영어=`muted`, 가로줄·thumb=`rule`, 오류=`danger`, 키 이름=`body`, 설명=`muted`, 답변 영어=`primary`(굵게 없음), 답변 번호·`복사됨`·답변 한국어=`muted`, `DIM` 0건, `bg` 0건 검증
  - `render::tests::enforces_side_padding_and_narrow_widths_without_panic_or_overflow` — 세 테마 모두 폭 `0, 1, 2, 3, 4, 10, 40, 80, 120` 패닉 0건·`bg` 0건, 왼쪽 여백(`x=0`) 및 오른쪽 끝 열(`x=W-1`) 공백, 하단 키 안내 오른쪽 끝 `x=W-2` 정렬 검증
  - `render::tests::renders_scrollbar_only_when_scrolled_up_and_reserves_rightmost_column` — 새 여백 폭(`80 → 78`)과 `theme`이 `CurrentSentenceRenderer`로 전달됨을 검증
  - `current_renderer::tests::bold_renderer_bolds_done_and_partial_korean_and_dims_failed_and_english` — `Plain` 및 `Dark` 역할 스타일 검증
  - 기존 `Plain` 스타일 렌더링 테스트 6종 전부 유지 통과

### release `demo` 60초 idle CPU 측정 (`--theme auto`)
- 측정 방법: `cargo build -p rtt-tui --release --example demo --bin rtt-tui` 후 최소화 콘솔(`Start-Process -WindowStyle Minimized`)에서 `target\release\examples\demo.exe --theme auto --exit-after-ms 60000` 실행, `scripts\measure.ps1 -TargetPid <PID> -DurationSeconds 60 -IntervalSeconds 1 -OutCsv C:\Users\user\source\evidence\rtt\w6-r3-demo-60s.csv` 측정(59샘플, 59.25s 구간, `demo.exe` 60초 타이머로 정상 종료 코드 0).
- 결과:
  - Working Set: `min=5.906 MB`, `avg=5.929 MB`, `max=5.953 MB`, `final=5.930 MB` (목표 ≤ 20 MB)
  - Private Bytes: `min=1.340 MB`, `avg=1.383 MB`, `max=1.430 MB`, `final=1.359 MB`
  - **평균 CPU (1코어 대비)**: **`0.18%`** (`max_interval=3.06%`, `delta_cpu=0.1094s`, 목표 ≤ 1% 통과)

## 5. 계약에서 벗어난 점, 임시 우회 / 열린 질문

- 계약 이탈 및 임시 우회: **없음**. 변경 범위는 `crates/rtt-tui`, 루트 `Cargo.toml`, `Cargo.lock`, `docs/tui-plan.md`, `reports/W6-r3-theme.md`에만 국한했고 다른 crate는 수정하지 않았다.
- 열린 질문: **없음**.

---

## 6. R3b 추기 — 하단 줄 위 빈 줄 1줄 추가

- **변경 (`crates/rtt-tui/src/render.rs`, `docs/tui-plan.md` 3.1)**:
  - `MIN_HEIGHT_FOR_FOOTER_SPACER = 8` 상수를 두고, 전체 높이 `>= 8`이면 하단 줄 바로 위에 아무것도 그리지 않는 빈 줄 1줄을 항상 배치한다(순서: 기록 → 답변 → 안내 줄 → 빈 줄 1 → 하단 줄; 스크롤바 thumb도 기록 영역 높이 안에서만 렌더링).
  - 전체 높이 `< 8`(7 이하)이면 빈 줄 없이 기존 밀착 배치 유지.
- **테스트**:
  - 신규 `render::tests::leaves_blank_row_above_footer_at_height_8_plus_and_omits_at_height_7`:
    - (a) 높이 8·16에서 답변 닫힘(따라가기·스크롤 올림 포함)·답변 열림·안내 줄 있음 3가지 모두 하단 줄 바로 윗줄(`height - 2`) 전 칸 공백 확인
    - (b) 높이 7에서 기록 마지막 줄 및 안내 줄이 하단 줄 바로 위(`y = 5`)에 붙어 빈 줄 없음 확인
    - (c) 답변 열림 상태에서 답변 마지막 줄(`전혀 나쁘지 않아.`)과 하단 줄 사이에 정확히 빈 줄 1줄 확인
  - 기존 높이/행 인덱스 의존 렌더링 테스트(`renders_all_four_entry_states_and_current_bold_emphasis`, `renders_all_three_source_statuses_and_notice`, `renders_all_five_reply_states_and_copied_indicator`, `renders_scrollbar_only_when_scrolled_up_and_reserves_rightmost_column`, `renders_dark_and_light_theme_roles_without_dim_or_background`) 갱신 및 통과.
- **`scripts\check.ps1` 결과**: `ALL CHECKS PASSED` (**174 passed, 0 failed, 3 ignored**).
