# W5 4차 보고서 — 시안 B Slint 프로토타입 이식 및 검증 (`r4-b`)

- 작성자: W5 (`rtt/w5-ui-plan`)
- 작성일: 2026-11-25
- 빌드 산출물 경로: `C:\Users\user\source\RTT\.worktrees\w5\probes\ui-mock\r4-b\target\`
- 기준 자료(정답): [ui-mock-r4.html](file:///C:/Users/user/source/RTT/.worktrees/w5/docs/reference/ui-r4/ui-mock-r4.html) (`?dir=b`), [r4-b-type.png](file:///C:/Users/user/source/RTT/.worktrees/w5/docs/reference/ui-r4/r4-b-type.png)

---

## 1. 요약

사용자가 확정한 **시안 B**(`"B로 가자, W5한테 Slint로 옮기라고 해줘"`)를 장식 추가 없이 독립 Slint 프로토타입([probes/ui-mock/r4-b/](file:///C:/Users/user/source/RTT/.worktrees/w5/probes/ui-mock/r4-b/ui/main.slint))으로 충실 이식하고, 150% DPI 렌더링·Win11 DWM 타이틀바·Windows 앱 테마 추종·`Noto Sans KR` 400/500/600/700 가변 굵기·상단 22px 페이드 및 호버 CPU/Working Set을 실측 검증했다.

- **핵심 결론**:
  1. **시각 충실도**: 2×2 비교 시트(`C:\Users\user\source\evidence\rtt\ui-plan\r4\slint\r4-b-slint-sheet.png`)에서 밝은/어두운 테마 및 듣는 중/답변 표시 4장면 모두 `r4-b-type.png`와 거의 동일한 색·타이포·여백·호버 구조를 재현했다.
  2. **성능·메모리 목표 전 항목 통과**: Release 빌드(`slint 1.19.1` software renderer) 기준 300줄 대기 **35.97 MB / 0.00% CPU**, 2,000줄 대기 **36.33 MB / 0.00% CPU**, 답변 행 호버 이동 **5 Hz 0.83% / 10 Hz 1.04% / 30 Hz 스트레스 2.60% CPU (36.0~36.1 MB)**, 4 Hz 상단 22px 페이드 통과 스크롤 **2.60% CPU**로 목표(Working Set ≤ 60 MB, CPU ≤ 3%)를 모두 충족한다.
  3. **계약 영향 0건**: `crates/rtt-core` 및 타 크레이트 변경 없이 `crates/rtt-ui` 단독 이식이 가능하다.

---

## 2. 변경 파일과 근거

| 파일 / 경로 | 성격 | 내용 및 근거 |
|---|---|---|
| [docs/reference/ui-r4/ui-mock-r4.html](file:///C:/Users/user/source/RTT/.worktrees/w5/docs/reference/ui-r4/ui-mock-r4.html) | 기준 원본 복사 | 오케스트레이터 HTML 명세(`?dir=b`, `.b` 규칙) 저장소 커밋 |
| [docs/reference/ui-r4/r4-b-type.png](file:///C:/Users/user/source/RTT/.worktrees/w5/docs/reference/ui-r4/r4-b-type.png) | 기준 렌더 복사 | 2배율 기준 렌더링 저장소 커밋 |
| [probes/ui-mock/r4-b/Cargo.toml](file:///C:/Users/user/source/RTT/.worktrees/w5/probes/ui-mock/r4-b/Cargo.toml), [build.rs](file:///C:/Users/user/source/RTT/.worktrees/w5/probes/ui-mock/r4-b/build.rs) | 독립 프로토타입 | 자체 `[workspace]`, `slint 1.19.1` software renderer + `fluent` 스타일, `windows 0.62.2`(DWM·클립보드·레지스트리 읽기 전용), `lto = true`, `strip = true` |
| [probes/ui-mock/r4-b/ui/main.slint](file:///C:/Users/user/source/RTT/.worktrees/w5/probes/ui-mock/r4-b/ui/main.slint) | Slint UI 이식 | `crates/rtt-ui/ui/main.slint`의 `HistoryRow`, `ReplyOption`, `MainWindow` 속성·콜백 이름 유지 + R4-B 토큰·레이아웃·미명세 상태 반영(무장식) |
| [probes/ui-mock/r4-b/src/main.rs](file:///C:/Users/user/source/RTT/.worktrees/w5/probes/ui-mock/r4-b/src/main.rs) | 프로토타입 러너 | HTML 원문 10문장·답변 3행, Win11 DWM 타이틀바, Windows 앱 테마 읽기 전용 점검, Win32 클립보드 복사, A/B 벤치마크 플래그(`--no-fade`, `--bench-hover-hz`, `--bench-scroll-hz`) |
| [probes/ui-mock/r4-b/capture_and_measure.ps1](file:///C:/Users/user/source/RTT/.worktrees/w5/probes/ui-mock/r4-b/capture_and_measure.ps1) | 캡처·측정 자동화 | `DWMWA_EXTENDED_FRAME_BOUNDS` 크롭 캡처, 2×2 시트 합성, 굵기 2.5× 최근접 확대 크롭, `scripts\measure.ps1` 9시나리오 자동 실행 |
| [docs/ui-improvement-plan.md](file:///C:/Users/user/source/RTT/.worktrees/w5/docs/ui-improvement-plan.md) | 계획서 갱신 | 최상단에 `"4차 — 시안 B 확정"` 절 추가, 기존 R1·R2 추천안·후보 전원 `"기각"` 표시, `rtt-ui` 이식 작업 분해(B1~B5) 수록 |
| [reports/W5-ui-r4-slint.md](file:///C:/Users/user/source/RTT/.worktrees/w5/reports/W5-ui-r4-slint.md) | 본 보고서 | 4차 기술 검증·차이 목록·상태 매핑·계약 영향·제안 기록 |

*(제품 코드 `crates/`, 루트 `Cargo.toml`, `Cargo.lock`, `scripts/`, 기존 R1/R2 프로토타입 및 R1/R2 증거 이미지는 일체 수정·삭제하지 않았다.)*

---

## 3. 검증 결과

### 3.1 기술 검증 4항목 (실측 결과)

1. **Win11 DWM 타이틀바 (`DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_CAPTION_COLOR = bg`, `DWMWA_TEXT_COLOR = t3`)**:
   - **결과: 정상 동작**. 진단 로그에서 밝은 테마(`#ffffff` / `#8b95a1`)·어두운 테마(`#17171c` / `#74777f`) 모두 `dark_mode=true caption=true text=true` 반환 확인.
   - `r4-b-slint-sheet.png`에서 타이틀바 배경이 창 본문과 완전히 이어지고 `"RTT"` 및 `- □ ×` 색상이 각 테마와 자연스럽게 일치함을 육안 확인.
   - *(구현 참고: `win.show()` 직후 ~20ms 뒤에 첫 `HWND`가 열거되어 적용되며, 그 이전 콜백에서는 `hwnd_not_found`가 1회 나올 수 있으므로 `show()` 직후 타이머/이벤트에서 1회 적용하는 패턴이 안전하다.)*
2. **Windows 앱 테마 추종**:
   - **시작 시 감지: 정상 동작**. `HKCU\Software\Microsoft\Windows\CurrentVersion\Themes\Personalize\AppsUseLightTheme` 읽기 전용 조회 결과(`reg_apps_dark=Some(false)`, 밝은 테마)와 Slint `Palette.color-scheme == ColorScheme.dark` (`false`)가 정확히 일치했으며 `r4-b-system-check.png`가 밝은 테마로 렌더링됨.
   - **실행 중 전환: 코드 경로 연결 완료 / `실제 전환 미검증`**. Slint 1.19의 `changed is-dark => { root.theme-changed(root.is-dark); }` → `apply_dwm_titlebar(dark)` 경로를 연결했으나, 사용자의 Windows 개인 설정을 변경하지 않는 원칙에 따라 실제 OS 테마 토글 시의 라이브 전환은 실행하지 않았다.
3. **`Noto Sans KR` 시스템 글꼴 굵기 400 / 500 / 600 / 700 (Slint software renderer)**:
   - **결과: 전 단계 정상 구분**. 시스템 설치 `C:\Windows\Fonts\NotoSansKR-VF.ttf`(가변 글꼴, 내장 0 bytes)를 지정한 상태에서 `r4-b-weight-probe.png` 및 2.5× 최근접 확대 크롭 `r4-b-weight-zoom.png`을 검수했다.
   - 한글(`너는 어때, 어떻게 시작하게`)과 영문(`Same, by hand first.`) 모두 **400(Regular) → 500(Medium) → 600(SemiBold) → 700(Bold) → 800 → 900**으로 갈수록 획 두께와 자폭이 단계적으로 증가함을 픽셀 단위로 확인(400 폴백·유사 굵게 깨짐 없음).
4. **상단 22px 페이드 + 마우스 호버 배경의 CPU·Working Set 실측 (`scripts\measure.ps1`, Release, 15초, 1초 간격)**:

| 시나리오 | 조건 | WS 평균 / 최대 (MB) | Private 평균 (MB) | CPU 평균 (1코어 %) | 구간 최대 CPU | δCPU (15s) | CSV (`evidence\rtt\ui-plan\r4\slint\`) |
|---|---|---:|---:|---:|---:|---:|---|
| **300줄 대기 (페이드 ON)** | `listen`, 300행 | **35.97 / 35.98** | 9.26 | **0.00%** | 0.00% | 0.0000s | `measure-r4-b-300-idle.csv` |
| 300줄 대기 (페이드 OFF, A/B) | `listen`, 300행, `--no-fade` | 35.81 / 35.82 | 9.07 | 0.00% | 0.00% | 0.0000s | `measure-r4-b-300-idle-nofade.csv` |
| **2,000줄 대기 (페이드 ON)** | `listen`, 2,000행 | **36.33 / 36.34** | 9.61 | **0.00%** | 0.00% | 0.0000s | `measure-r4-b-2000-idle.csv` |
| **호버 5 Hz (일반 이동)** | `replies`, 300행 | **36.08 / 36.08** | 9.28 | **0.83%** | 3.07% | 0.1250s | `measure-r4-b-hover-5hz.csv` |
| **호버 10 Hz (빠른 이동, 페이드 ON)** | `replies`, 300행 | **36.12 / 36.12** | 9.32 | **1.04%** | 1.55% | 0.1562s | `measure-r4-b-hover-10hz.csv` |
| 호버 10 Hz (페이드 OFF, A/B) | `replies`, 300행, `--no-fade` | 36.05 / 36.05 | 9.27 | 0.94% | 2.02% | 0.1406s | `measure-r4-b-hover-10hz-nofade.csv` |
| **호버 30 Hz (연속 스트레스)** | `replies`, 300행 | **35.99 / 36.00** | 9.17 | **2.60%** | 6.14% | 0.3906s | `measure-r4-b-hover-30hz.csv` |
| 4 Hz 스크롤 (페이드 ON, A/B) | `listen`, 300행 | 35.93 / 35.95 | 9.22 | 2.60% | 6.16% | 0.3906s | `measure-r4-b-scroll-4hz-fade.csv` |
| 4 Hz 스크롤 (페이드 OFF, A/B) | `listen`, 300행, `--no-fade` | 35.86 / 35.88 | 9.17 | 2.39% | 6.17% | 0.3594s | `measure-r4-b-scroll-4hz-nofade.csv` |

- **A/B 분석 및 최적화 성과**:
  - **상단 22px `@linear-gradient` 페이드 비용**: 대기 시 WS `+0.16 MB` / CPU `+0.00%p`, 하단 호버(10 Hz) 시 `+0.10%p` (부분 더티 영역 렌더링 덕분에 상단 페이드가 재합성되지 않음), 상단 페이드를 실제로 통과하는 4 Hz 연속 스크롤 시 `+0.21%p`로 무시 가능한 수준이다.
  - **호버 리플로우 제거 최적화(중요 이식 포인트)**: 초기 프로토타입에서 `"복사"` 라벨을 `if is-hovered: VerticalLayout { ... }`로 조건부 생성하자 호버 전환마다 형제 텍스트 줄바꿈과 `.dock` 레이아웃이 재계산되어 30 Hz 스트레스에서 **4.47% CPU**가 나왔다. 이를 항상 슬롯을 유지하고 `Text { visible: is-hovered; }`로만 토글하도록 수정하자 **2.60% CPU(-42%)**로 떨어져 30 Hz 연속 스트레스에서도 3% 목표 안으로 들어왔고, 긴 답변 문장이 호버 시 줄바꿈 점프하는 문제도 동시에 해결되었다.

### 3.2 캡처 산출물 목록 (`C:\Users\user\source\evidence\rtt\ui-plan\r4\slint\`, 150% DPI)

| 파일명 | 해상도 (px) | 검증 내용 |
|---|---:|---|
| `r4-b-slint-sheet.png` | 1508×2346 | `r4-b-type.png`와 동일 2×2 배치(밝은/어두운 × 듣는 중/답변) |
| `r4-b-light-listen.png` / `r4-b-light-replies.png` | 664×1037 | 밝은 테마 듣는 중 / 답변(2행 호버) |
| `r4-b-dark-listen.png` / `r4-b-dark-replies.png` | 664×1037 | 어두운 테마 듣는 중 / 답변(2행 호버) |
| `r4-b-system-check.png` | 664×1037 | `--theme system` Windows 앱 테마 자동 감지 실측 |
| `r4-b-generating.png` | 664×1037 | 답변 생성 중(목록 숨김, 버튼 `"추천 중…"` 비활성) |
| `r4-b-alert.png` | 664×1037 | 단일 경고 줄(박스·배경·테두리·아이콘 없이 오류 글자색 1줄) |
| `r4-b-failed-row.png` | 664×1037 | 과거 행 번역 실패(`"번역 실패"` 12.5px/`t3`) |
| `r4-b-no-translation.png` | 664×1037 | 번역 아직 없는 현재 행(한국어 줄 생략, 영어만 표시) |
| `r4-b-minsize.png` | 544×497 | 최소 크기 `360×300` 답변 열림 상태(클리핑·겹침 0건) |
| `r4-b-weight-probe.png` / `r4-b-weight-zoom.png` | 784×737 / 1300×1025 | `Noto Sans KR` 400~900 굵기 실측 및 2.5× 확대 검증 |

### 3.3 HTML(`r4-b-type.png`) 대비 Slint 차이 목록

| 항목 | HTML (`ui-mock-r4.html` `.b`) | Slint (`r4-b`) | 분류 |
|---|---|---|---|
| **줄높이(`line-height`)** | `1.55` / `1.5` / `1.42` / `1.4` 지정 | Slint 1.19 `Text`는 `line-height` 미지원 → 글꼴 기본 행간 사용(다중 줄 행이 약간 조밀) | **Slint 한계** |
| **창 전체 높이 vs 클라이언트 높이** | `.win { height: 660px }`가 32px `.tb` 포함(클라이언트 628px) | `preferred-height: 660px`는 클라이언트 영역 기준(타이틀바 포함 논리 ~692px). 위 `line-height` 차이와 맞물려 듣는 중 10행이 상단 오버플로 없이 모두 들어옴(답변 열림 시 상단 22px 페이드 정상 확인) | **Win32/Slint 구조 차이** |
| **고정폭 숫자(`tabular-nums`)** | `.cost { font-variant-numeric: tabular-nums }` | Slint 1.19 `Text`는 OpenType `tnum` 피처 미노출 | **Slint 한계** |
| **타이틀바 좌측 아이콘** | `.tb`에 아이콘 없이 `"RTT"`만 표시 | Win32 기본 창 스타일은 앱 아이콘 미지정 시 기본 빈 창 아이콘을 좌측에 표시 | **Win32 기본 크롬 동작** *(아래 5절에 제안 기록)* |
| **자막 스크롤바** | `.log { overflow: hidden }` (정적 목업) | 실제 스크롤 가능한 `ListView`가 오버플로 시 우측에 Fluent 얇은 오버레이 스크롤바 표시(`padding-right: 24px` 밖 영역이므로 텍스트 침범 없음) | **동작 UI 차이** |
| **답변 행 세로 확장 / 호버 리플로우** | 초기 Slint 캡처에서 `.dock` stretch 누락 및 `if is-hovered` 리플로우 발생 | `vertical-stretch: 0; alignment: start;` 및 `visible: is-hovered` 슬롯 고정으로 수정 완료 | **해결 완료** |
| **답변 행 `"복사"` 수직 정렬** | `align-items: baseline` | Slint `HorizontalLayout`은 텍스트 베이스라인 정렬 미지원 → `padding-top: 2px; alignment: start;`로 시각적 근사 일치 | **해결(근사) / Slint 한계** |

### 3.4 품질 게이트 실행 결과
- `probes/ui-mock/r4-b`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`, `cargo build --release` 통과.
- 저장소 루트 `.\scripts\check.ps1`: 커밋 직전 실행 검증(아래 최종 보고 참조).

---

## 4. 계약·범위·미검증·위험

### 4.1 `UiUpdate` 전체 상태 매핑 (오케스트레이터 지정 vs W5 판단)

| 입력 (`rtt-core` / UI 이벤트) | R4-B 표시 규칙 | 구분 |
|---|---|---|
| `EntryUpsert` — `Done` (과거 행) | 한국어 `15px/400/t2` + 간격 `1px` + 영어 `12.5px/400/t3` | **오케스트레이터 지정** |
| `EntryUpsert` — `Done` (현재 마지막 행) | 위쪽 추가 `+8px`(`25px`), 한국어 `21px/700/-0.02em/t1` + 간격 `7px` + 영어 `14px/400/t2` | **오케스트레이터 지정** |
| `EntryUpsert` — `Open` / `Translating` (부분 번역 있음, 현재 행) | 한국어 `21px/700/-0.02em/t3` (`…` 꼬리표 생략), 영어 `14px/400/t2` | **오케스트레이터 지정** *(꼬리표 생략은 HTML LIVE 일치)* |
| `EntryUpsert` — `Open` / `Translating` (번역 없음) | 한국어 줄 생략, 영어 줄만 표시 | **오케스트레이터 지정** |
| `EntryUpsert` — `Open` / `Translating` (과거 행에 남은 경우) | 한국어 `15px/400/t3`, 영어 `12.5px/400/t3` | **W5 판단** *(일관된 `t3` 미확정 규칙 적용)* |
| `EntryUpsert` — `Failed` | 한국어 자리에 `"번역 실패"` `12.5px/400/t3` + 간격 `1px` + 영어 | **오케스트레이터 지정** |
| `HistoryLoaded` | 기존과 동일하게 `VecModel` 적재 후 최하단 스크롤; 행 수가 적으면 `y: max(0px, parent.height - content-height)`로 하단 정렬 | **W5 판단** *(HTML `justify-content: flex-end` 재현)* |
| `ReplyState::Idle` | 답변 목록 숨김, 버튼 `"답변 추천"`(`accent`/흰색) | **오케스트레이터 지정** |
| `ReplyState::Generating { .. }` | 답변 목록 숨김, 버튼 `"추천 중…"`(`fill`/`t3`/클릭 비활성). 스트리밍 중 텍스트는 목록을 띄우지 않는 원칙에 따라 표시하지 않음 | **오케스트레이터 지정** |
| `ReplyState::Done(Some(ReplySet))` | 상단 `1px line` + 답변 3행(제목·인용·번호 없음), 버튼 `"다시 추천"`(`fill`/`t1`), 좌측 `16px` `"닫기"`(`14px/t3`), 호버 시 `fill` + `"복사"`, 클릭 시 `opt.en` 클립보드 복사 | **오케스트레이터 지정** |
| `ReplyState::Done(None)` (raw 원문) | 답변 목록 대신 `.bar` 위 단일 경고 줄에 `t2` 색으로 `elide` 표시 | **W5 판단** *(단일 경고 줄 원칙 재사용; 다중 줄 원문은 5절 제안 참고)* |
| `ReplyState::Failed { message }` | 답변 목록 숨김, `.bar` 위 단일 경고 줄에 오류 색(`#d92d20` / `#f97066`)으로 표시 | **오케스트레이터 지정** |
| `SourceStatus::Ready` | 경고 줄 숨김 | **오케스트레이터 지정** |
| `SourceStatus::Starting` / `Lost` | `.bar` 위 단일 경고 줄, 안내 색(`t2`) | **오케스트레이터 지정** |
| `SourceStatus::Unavailable { reason }` | `.bar` 위 단일 경고 줄, 오류 색(`#d92d20` / `#f97066`) | **오케스트레이터 지정** |
| `UiUpdate::Notice(text)` | `.bar` 위 단일 경고 줄, 안내 색(`t2`) | **오케스트레이터 지정** |
| `hotkey_failed` / `!partial_translation_on` | 별도 푸터를 두지 않고, 상위 오류가 없을 때만 단일 경고 줄(`t2`)로 폴백 표시 | **W5 판단** |
| `UiUpdate::Stats(stats)` | 좌하단 `"오늘 ${:.2}"` (`stats.today_usd`, `13px/t3`). 세션·시간당·토큰 상세는 표시하지 않음 | **오케스트레이터 지정** *(소수 둘째 자리 포맷은 HTML `"오늘 $0.05"` 기준 W5 판단)* |
| 단일 경고 줄 동시 발생 시 우선순위 | `source_banner(error)` → `reply_failed(error)` → `source_banner(warn)` → `notice_text` → `reply_raw` → `hotkey_failed`/`partial_off` | **W5 판단** |

### 4.2 `rtt-core` 계약 영향 분석
- **`crates/rtt-core` 변경 0건**: `UiUpdate`, `UiCommand`, `UiSink`, `UiCommandSink`, `Config`, `CONTRACT_VERSION` 모두 그대로 유지된다.
- `"닫기"`(`dismiss-replies`)와 `"복사"`(`copy-reply`)는 `rtt-ui` 내부 로컬 상태/Win32 클립보드 호출만으로 완결된다.
- `crates/rtt-ui/Cargo.toml`에 이미 workspace에 존재하는 `windows = "0.62.2"`의 feature 3개(`Win32_Graphics_Dwm`, `Win32_System_DataExchange`, `Win32_System_Memory`)만 추가하면 되며 신규 외부 크레이트는 없다.

### 4.3 미검증 사항 및 위험
1. **Windows 실행 중 테마 전환 (`실제 전환 미검증`)**: 시작 시 테마 감지와 DWM 콜백 경로(`changed is-dark => theme-changed`)는 구현·확인했으나, 사용자 OS 설정을 건드리지 않기 위해 런타임 OS 설정 전환은 실행하지 않았다. 구현 단계에서 수동 1회 확인 권장.
2. **Windows 10 호환**: `DWMWA_CAPTION_COLOR`(35)·`DWMWA_TEXT_COLOR`(36)는 Windows 11(Build 22000+) 전용이므로, `rtt-ui` 이식 시 `probes/ui-mock/r4-b/src/main.rs`처럼 반환 오류를 무시하고 `DWMWA_USE_IMMERSIVE_DARK_MODE`로 안전 폴백해야 한다.
3. **최소 크기 `360×300`에서 답변 3행 열림 시 자막 공간**: `r4-b-minsize.png`에서 3행이 각각 2줄로 감기면서 `.dock`이 ~285px을 점유해 `.log`가 ~15px만 남는다(답변·하단 바 클리핑은 0건이며 `"닫기"` 클릭 시 즉시 자막 복원).
4. **기존 `crates/rtt-ui/src/format.rs` 단위 테스트 충돌**: 기존 테스트가 구 7.3절 문구(`세션 $... · 오늘 $...`, `(번역 실패)`, `답변 추천 (Ctrl+Alt+R)`)를 고정 검증하므로, `rtt-ui` 이식 시 `format.rs` 테스트를 R4-B 기준으로 갱신해야 한다.

---

## 5. 다음 단계 제안 (프로토타입에는 넣지 않은 제안 항목)

시안 충실 이식 원칙에 따라 프로토타입에 넣지 않고 보고서에만 제안으로 남기는 항목이다.

1. **Win32 기본 타이틀바 아이콘 처리**: 현재 기본 창 아이콘(빈 사각형)이 `"RTT"` 왼쪽에 노출된다. `WS_EX_DLGMODALFRAME`+`WM_SETICON(NULL)`으로 타이틀바 아이콘을 숨겨 HTML `.tb`처럼 `"RTT"` 글자만 깔끔히 둘지, 또는 `logo-a.svg` 등 단순 아이콘을 넣을지 이식 전 결정 권장.
2. **클립보드 복사 후 1초 피드백**: 답변 행 클릭 시 조용히 복사되는 대신, 해당 행 우측 `"복사"` 글자만 1초간 `"복사됨"`(`t3` 그대로, 색·배지 추가 없음)으로 바꾸면 복사 성공 여부를 즉시 인지할 수 있다.
3. **`Esc` 키로 답변 닫기**: 창에 포커스가 있을 때만 `Esc`로 `"닫기"`와 동일하게 답변 목록을 접는 단축키 지원(외부 앱 입력 가로채기 없음).
4. **`ReplyState::Done(None)` (파싱 실패 원문) 표시**: 현재 단일 줄 `elide`로 처리했으나, LLM이 지정 형식을 어겨 긴 원문이 온 경우에만 임시로 3~4줄 `word-wrap`을 허용할지 검토 여지가 있다.
5. **실행 착수**: 위 1~4번 선택 여부를 확정한 뒤 `docs/ui-improvement-plan.md` 4.5절의 `B1 → B2 → B3 → B4 → B5` 순서로 `crates/rtt-ui` 구현에 착수한다.
