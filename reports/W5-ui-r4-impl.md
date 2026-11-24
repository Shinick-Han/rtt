# W5 5차 보고서 — 시안 B (`r4-b`) `crates/rtt-ui` 적용 및 검증

- 작성자: W5 (`rtt/w5-ui-plan`)
- 작성일: 2026-11-25
- 빌드 산출물 경로: `C:\Users\user\source\RTT\.worktrees\w5\target\`
- Release 바이너리: `C:\Users\user\source\RTT\.worktrees\w5\target\release\rtt.exe`
  - 크기: `16,090,112` bytes (`15.34 MiB`)
  - SHA-256: `D451955D19DAAB37043192FB8775D3067B78ED16EC6ABD17FF21759593890C0E`
- 150% DPI 캡처 및 측정 CSV: `C:\Users\user\source\evidence\rtt\ui-r4\`

---

## 1. 요약

사용자가 승인한 **시안 B (`r4-b`) + 기본안(타이틀바 아이콘 숨김, 호버 전용 스크롤바) + 4차 채택 제안(`복사됨` 1초, 포커스 `Esc` 닫기, `Done(None)` 최대 3줄 줄바꿈·말줄임)**을 `crates/rtt-ui`에 적용하고, 4차 캡처에서 발견된 **답변 열림 시 현재 문장 영어 줄 잘림 결함**을 수정했다.

- **외부 API·계약 보존**: `crates/rtt-ui` 공개 API(`UiOptions`, `SlintUiSink`, `UiApp`, `create_ui`, `request_quit`, `UiError`)와 `crates/rtt-core` (`UiUpdate`, `UiCommand`, `UiSink`, `UiCommandSink`, `Config`) **변경 0건**.
- **품질 게이트**: `.\scripts\check.ps1` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`) **ALL CHECKS PASSED**. 런타임 코드 `unwrap`/`expect`/`panic` 0건, 모든 `unsafe` 블록에 `// SAFETY:` 주석 포함.
- **리소스 실측**: `demo` 300줄 대기 **36.11 MB / 0.10% CPU**, 2,000줄 대기 **36.61 MB / 0.00% CPU**, 호버 이동 **10 Hz 0.62% / 30 Hz 1.98% CPU (36.0~36.2 MB)**. 전체 앱 `rtt.exe` 오프라인 60초 측정 **52.13 MB WS (Private 9.87 MB) / 1.95% CPU / 종료 130 ms**로 전 기준(≤ 60 MB, ≤ 3%, ≤ 3,000 ms) 통과.

---

## 2. 변경 파일과 근거

| 파일 | 변경 내용 |
|---|---|
| [crates/rtt-ui/Cargo.toml](file:///C:/Users/user/source/RTT/.worktrees/w5/crates/rtt-ui/Cargo.toml) | 이미 workspace에 있는 `windows = "0.62.2"`에 feature 4개(`Win32_Graphics_Dwm`, `Win32_System_DataExchange`, `Win32_System_Memory`, `Win32_UI_Controls`) 추가. 신규 외부 크레이트 0개, 루트 `Cargo.toml` 무수정 |
| [crates/rtt-ui/build.rs](file:///C:/Users/user/source/RTT/.worktrees/w5/crates/rtt-ui/build.rs) | `fluent-dark` → `fluent` 전환(Windows 앱 밝은/어두운 테마 자동 추종 및 스크롤바 색상 적응) |
| [crates/rtt-ui/src/chrome.rs](file:///C:/Users/user/source/RTT/.worktrees/w5/crates/rtt-ui/src/chrome.rs) | Win11 DWM 타이틀바(`DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_CAPTION_COLOR = bg`, `DWMWA_TEXT_COLOR = t3`), `SetWindowThemeAttribute(WTA_NONCLIENT, WTNCA_NODRAWICON \| WTNCA_NOSYSMENU)`로 타이틀바 아이콘 숨김(작업 표시줄·창 스타일 유지), Win32 클립보드 복사(`CF_UNICODETEXT`) |
| [crates/rtt-ui/ui/main.slint](file:///C:/Users/user/source/RTT/.worktrees/w5/crates/rtt-ui/ui/main.slint) | R4-B 레이아웃·색 토큰·`Noto Sans KR`·상단 22px 페이드 이식, 드래그 경계선·상세 푸터·배너 배경 상자 제거, `visible-height`/`content-height` 반응형 하단 고정(`pin-bottom-if-following` + `ensure-row-visible`), `.log` 호버 전용 스크롤바(`log-hover.has-hover`), 포커스 `FocusScope` `Esc` 닫기, `"복사"`/`"복사됨"` 고정 슬롯, `Done(None)` `max-height: 58px` 3줄 `word-wrap` + `elide` |
| [crates/rtt-ui/src/lib.rs](file:///C:/Users/user/source/RTT/.worktrees/w5/crates/rtt-ui/src/lib.rs) | `dismiss-replies`, `copy-reply`(1,000ms 세대 카운터 타이머), `theme-changed`, `show()` 후 DWM + 아이콘 숨김 + 하단 고정 연결, 상태 전이 시 `at-bottom` 유지. 공개 API 무변경 |
| [crates/rtt-ui/src/format.rs](file:///C:/Users/user/source/RTT/.worktrees/w5/crates/rtt-ui/src/format.rs) | R4-B 문구/포맷(`오늘 $0.05`, 빈 번역 생략, `번역 실패`, `답변 추천`, `FormattedReply::Idle/Generating/Structured/Raw/Failed`) 및 단위 테스트 갱신 |
| [crates/rtt-ui/src/window_state.rs](file:///C:/Users/user/source/RTT/.worktrees/w5/crates/rtt-ui/src/window_state.rs) | 기본 창 크기 `520×620` → `440×660` (`MIN_WIDTH=360`, `MIN_HEIGHT=300` 및 `window.json` `split_ratio` 하위 호환 유지) |
| [crates/rtt-ui/examples/demo.rs](file:///C:/Users/user/source/RTT/.worktrees/w5/crates/rtt-ui/examples/demo.rs) | 전 R4-B 시나리오(`idle`/`streaming`/`done`/`raw`/`failed`/`alert`/`banners`/`failed-row`/`notrans`/`stress`/`cycle`) 및 `--rows` 지원 |
| [crates/rtt-ui/README.md](file:///C:/Users/user/source/RTT/.worktrees/w5/crates/rtt-ui/README.md) | R4-B UI 동작과 `demo` 플래그 문서 갱신 |
| [probes/ui-mock/r4-b/verify_rtt_ui.ps1](file:///C:/Users/user/source/RTT/.worktrees/w5/probes/ui-mock/r4-b/verify_rtt_ui.ps1) | `demo` 전 상태 150% DPI 캡처, before/after 합성, Win32 창 제어 검증, `measure.ps1` 자동화 스크립트 |
| [docs/ui-improvement-plan.md](file:///C:/Users/user/source/RTT/.worktrees/w5/docs/ui-improvement-plan.md) | 5차 `crates/rtt-ui` 적용 완료 결과 기록 |

*(루트 `Cargo.toml`, `Cargo.lock`, 다른 크레이트, `C:\Users\user\Tools\rtt\rtt.exe`, `%LOCALAPPDATA%\RTT` 무수정.)*

### 4차 결함(답변 열림 시 현재 문장 영어 줄 잘림) 원인·수정 및 누락 반성
- **원인**: Slint 가상화 `ListView`가 초기 `scroll-to-bottom()` 시 마지막 항목(일반 행보다 ~2배 높은 21px 한국어 + 영어 + 22px 하단 여백)을 아직 측정하지 못한 추정 높이로 스크롤한 뒤, 실제 행 높이가 반영되거나 `.dock` 높이 변화로 `visible-height`가 줄어들 때 `content-y`를 다시 맞추지 않아 마지막 영어 줄과 하단 여백이 잘렸다.
- **수정**: `history-list`에 `changed visible-height =>` 및 `changed content-height =>`에서 `pin-bottom-if-following()`(`ensure-row-visible(last, instant)` + `content-y = min(0px, visible-height - content-height)`)을 호출하고, `scrolled =>`에서는 레이아웃 높이 변화가 아닐 때만 `update-at-bottom()`을 갱신해 위로 스크롤해 읽는 중에는 절대 끌려 내려가지 않도록 했다.
- **4차 보고서에서 놓친 이유 (한 줄)**: 4차 `r4-b-slint-sheet.png` 검수 시 굵은 한국어 현재 문장과 구분선·답변 행·상단 페이드만 확인하고, 그 바로 아래 있어야 할 현재 문장의 영어 줄(`"What about you, how did you get into this?"`) 유무를 항목별로 대조하지 못했다.

---

## 3. 검증 결과

### 3.1 `.\scripts\check.ps1`
- `cargo fmt --check`: PASS
- `cargo clippy --workspace --all-targets -- -D warnings`: PASS (경고 0)
- `cargo test --workspace`: PASS (`rtt-ui` 18 passed — 신규 `chrome::tests::converts_rgb_to_win32_bgr_colorref` 포함, 전 워크스페이스 통과, 실패 0)
- 결과: **`ALL CHECKS PASSED`**

### 3.2 `demo` 150% DPI 캡처 검수 (`C:\Users\user\source\evidence\rtt\ui-r4\`)

| 파일명 | 해상도 | 육안 검수 결과 |
|---|---:|---|
| `r4-before-after-replies.png` | 1472×2298 | 4차 `r4-b` 대비 5차 `rtt-ui`에서 밝은/어두운 테마 모두 현재 문장 영어 줄(`"What about you, how did you get into this?"`) + 22px 여백 정상 노출, 타이틀바 아이콘 제거(`RTT` 좌측 정렬), 비호버 시 스크롤바 숨김 확인 |
| `r4-light-listen.png` / `r4-dark-listen.png` | 664×1037 | 밝은/어두운 듣는 중: DWM 타이틀바·아이콘 숨김·라이브 한국어 `t3`·영어 `t2`·`"오늘 $0.05"`·`"답변 추천"` 정상 |
| `r4-light-replies.png` / `r4-dark-replies.png` | 664×1037 | 밝은/어두운 답변 표시(2행 호버): 영어 줄 완전 노출, 상단 22px 페이드, 1px `line`, 2행 `fill` + `"복사"`, `"닫기"` + `"다시 추천"` 정상 |
| `r4-generating.png` | 664×1037 | 목록 숨김, 버튼 `"추천 중…"` (`fill`/`t3`/비활성) 정상 |
| `r4-reply-failed.png` | 664×1037 | `"오류: 최근 자막이 없습니다."` 오류 글자색 1줄, 상자·배경·아이콘 없음 |
| `r4-alert.png` | 664×1037 | `"라이브 캡션을 사용할 수 없습니다: LiveCaptions.exe를 찾을 수 없음"` 오류 글자색 1줄, 자막 하단 고정 유지 |
| `r4-failed-row.png` | 664×1037 | 과거 행 `"번역 실패"` `12.5px/t3` 정상 |
| `r4-no-translation.png` | 664×1037 | 현재 행 번역 없음 → 한국어 줄 생략, 영어 줄만 표시 |
| `r4-done-raw.png` | 664×1037 | `Done(None)` 긴 원문이 `t2`로 정확히 3줄 줄바꿈 + 말줄임(`…`) 표시, 상단 자막 하단 고정 유지 |
| `r4-minsize.png` | 544×497 | 최소 크기 `360×300` 답변 열림 상태 클리핑·겹침 0건 |
| `r4-copied.png` | 664×1037 | 2행 우측 `"복사됨"` (`t3`) 표시, 줄바꿈 밀림 0건 |

### 3.3 타이틀바 아이콘 숨김 상태에서 Win32 창 동작 검증
`SetWindowThemeAttribute(WTA_NONCLIENT, WTNCA_NODRAWICON | WTNCA_NOSYSMENU)` 적용 상태에서 실측(`verify_rtt_ui.ps1`):
- 스타일 플래그 보존: `WS_THICKFRAME=True` (크기 조절), `WS_MINIMIZEBOX=True` (최소화), `WS_MAXIMIZEBOX=True` (최대화·Win11 Snap), `WS_EX_TOPMOST=True` (항상 위), `WS_EX_TOOLWINDOW=False` (작업 표시줄 유지).
- 실동작 확인: 크기 조절 `682×1046 → 762×986` (`resize=True`), 최소화(`IsIconic=True`), 복원(`IsIconic=False`), `WM_CLOSE` 종료 **15 ms** (`exitCode=0`).

### 3.4 `scripts\measure.ps1` 리소스 측정

| 대상 / 시나리오 | 기간 | WS 평균 / 최대 (MB) | Private 평균 (MB) | CPU 평균 (1코어 %) | 구간 최대 CPU | CSV (`evidence\rtt\ui-r4\`) |
|---|---|---:|---:|---:|---:|---|
| `demo` 300줄 대기 | 15s | **36.11 / 36.11** | 9.33 | **0.10%** | 1.53% | `measure-demo-300-idle.csv` |
| `demo` 2,000줄 대기 | 15s | **36.61 / 36.62** | 9.85 | **0.00%** | 0.00% | `measure-demo-2000-idle.csv` |
| `demo` 답변 행 호버 (10 Hz) | 15s | **36.01 / 36.02** | 9.27 | **0.62%** | 3.05% | `measure-demo-hover-10hz.csv` |
| `demo` 답변 행 호버 (30 Hz 스트레스) | 15s | **36.17 / 36.18** | 9.42 | **1.98%** | 4.59% | `measure-demo-hover-30hz.csv` |
| **전체 앱 `rtt.exe` 오프라인** | **60s** | **52.13 / 52.16** *(final 52.10)* | **9.87** *(final 9.80)* | **1.95%** | 7.71% | `measure-rtt-offline-60s.csv` |

- **전체 앱 오프라인 60초 상세** (`Get-Process rtt, LiveCaptions` 0건 확인 후 격리 임시 `RTT_DATA_DIR`, `api_base=http://127.0.0.1:9/v1`, `history_enabled=false`, `partial_translation=false`):
  - 창 기동 **245 ms**, `LiveCaptionsSource ready (launched_by_us=true)` **~1,990 ms**.
  - 60초 Working Set `52.07~52.16 MB` (증가 추세 없음, ≤ 60 MB 기준 충족). *(참고: Private Bytes는 **9.87 MB**로 M2의 10.12 MB보다 오히려 낮으며, Working Set이 M2 39.4 MB 대비 ~12.7 MB 높은 것은 시스템 `NotoSansKR-VF.ttf`(10.42 MB)의 공유 읽기 전용 메모리 매핑 페이지 때문이다.)*
  - `WM_CLOSE` 종료 **130 ms** (`exitCode=0`), `rtt_remaining=0`, `livecaptions_remaining=0`, 임시 폴더 삭제 확인.

---

## 4. 계약·범위·미검증·위험

- **계약 변경**: `rtt-core` 및 `rtt-ui` 공개 API **0건**.
- **못 한 것 / 미검증 항목**:
  1. **Windows 실행 중 테마 전환**: 사용자 Windows 개인 설정을 변경하지 않기 위해 라이브 OS 테마 토글 전환은 **미검증**(`Palette.color-scheme` + `changed is-dark => apply_dwm_titlebar` 경로는 연결 완료).
  2. **실제 마우스 포인터를 자막 위로 올렸을 때의 호버 스크롤바 노출·휠 스크롤 및 `Esc` 키·클릭 복사 후 1초 뒤 자동 복귀**: Slint 코드(`log-hover.has-hover`, `FocusScope` `Key.Escape`, `Timer::single_shot(1000ms)`) 구현 및 정적 상태(`r4-copied.png` 등) 검증 완료; 실제 사용자 수동 마우스/키보드 조작 확인은 미실행.
  3. **실방송 + 실제 OpenAI API 환경 10분 실측**: 지시 범위 외(OpenAI 호출·소리 재생 금지).

---

## 5. 다음 단계 제안

1. 오케스트레이터가 `rtt/w5-ui-plan` 브랜치의 `crates/rtt-ui` 변경분과 `C:\Users\user\source\evidence\rtt\ui-r4\r4-before-after-replies.png`를 검수한 뒤 `main` 병합 및 `C:\Users\user\Tools\rtt\rtt.exe` 설치 여부를 결정한다.
2. 설치 후 사용자가 실제 Discord 방송 중 1분간 (a) 답변 행 클릭 복사 → 1초 `"복사됨"`, (b) 포커스 `Esc` 닫기, (c) 자막 위 마우스 호버 스크롤바·위로 스크롤 시 하단 고정 해제 동작을 확인하면 최종 마무리된다.
