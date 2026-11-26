# RTT UI 개선 계획서 (4차 — 시안 B 확정)

- 작성자: W5 (`rtt/w5-ui-plan`)
- 최종 갱신일: 2026-11-25 (5차 `crates/rtt-ui` 시안 B 구현·검증 완료 반영)
- 대상 앱: `rtt.exe` (`crates/rtt-ui`, Slint 1.19.1 software renderer)
- 작업 상태: **5차 `crates/rtt-ui` 적용 및 오프라인 60초 검증 완료** (상세 보고: [reports/W5-ui-r4-impl.md](file:///C:/Users/user/source/RTT/.worktrees/w5/reports/W5-ui-r4-impl.md), Release `rtt.exe` SHA-256: `D451955D19DAAB37043192FB8775D3067B78ED16EC6ABD17FF21759593890C0E`)
- 기준 환경: Windows 11, **150% DPI** (기본 `440×660` 논리 px, 최소 `360×300`), Working Set **60 MB 이하**, CPU **코어 1개의 3% 이하**(최소화 0.5% 이하)

---

## 4차 — 시안 B 확정 (Slint 이식 검증 및 구현 계획)

### 4.1 결정 경과 및 기준 자료 (정답)
- **사용자 결정 경과 (원문)**:
  - 2차(`R2-1~3`) 검토 후: `"이거 AI티가 너무 많이나서 도저히 쓰기가 어려워."` → **2차 3안(R2-1 Cue Sheet 추천안 포함) 전원 기각(Rejected)**
  - 3차(Lovable 웹 시안 3종) 검토 후: `"별로 안이쁜디.. 더 깔끔하고 slop같지 않은 디자인 없나"` → **3차 3안 전원 기각(Rejected)**
  - 4차(오케스트레이터 HTML 시안 A·B) 검토 후: **`"B로 가자, W5한테 Slint로 옮기라고 해줘"`** → **시안 B 확정(Approved)**
- **저장소 내 기준 자료** (이식 시 이 두 파일이 단일 진실 원천이며, 수치 충돌 시 HTML `.b` 규칙이 우선한다):
  - HTML 원본 (`?dir=b`): [ui-mock-r4.html](file:///C:/Users/user/source/RTT/.worktrees/w5/docs/reference/ui-r4/ui-mock-r4.html)
  - 2배율 기준 렌더링: [r4-b-type.png](file:///C:/Users/user/source/RTT/.worktrees/w5/docs/reference/ui-r4/r4-b-type.png)
- **Slint 프로토타입 및 검증 산출물**:
  - 독립 Slint 크레이트: [probes/ui-mock/r4-b/](file:///C:/Users/user/source/RTT/.worktrees/w5/probes/ui-mock/r4-b/ui/main.slint) (`crates/rtt-ui/ui/main.slint` 속성·콜백 이름 호환)
  - 150% DPI 캡처 및 측정 CSV: `C:\Users\user\source\evidence\rtt\ui-plan\r4\slint\` (2×2 비교 시트: `r4-b-slint-sheet.png`)
  - 상세 검증 보고서: [reports/W5-ui-r4-slint.md](file:///C:/Users/user/source/RTT/.worktrees/w5/reports/W5-ui-r4-slint.md)

### 4.2 확정 시안 B 핵심 명세 (무장식 충실 이식)
- **원칙**: 시안에 없는 아이콘·그림자·그라데이션(자막 상단 22px 페이드 제외)·애니메이션·강조색·섹션 제목·배지·카드·테두리를 추가하지 않는다.
- **창**: 기본 `440×660` 논리 px, 최소 `360×300`, 제목 `"RTT"`, Windows 기본 타이틀바 유지(프레임리스 금지) + Win11 DWM 캡션색(`bg`)·제목 글자색(`t3`).
- **테마**: Windows 앱 테마(`AppsUseLightTheme` / Slint `Palette.color-scheme`) 추종, 앱 내 전환 버튼 없음.
  - 밝은 테마: `bg #ffffff`, `t1 #191f28`, `t2 #4e5968`, `t3 #8b95a1`, `line #eceef1`, `fill #f2f4f6`, `accent #3182f6`, 오류 글자색 `#d92d20`
  - 어두운 테마: `bg #17171c`, `t1 #f2f3f5`, `t2 #aeb2ba`, `t3 #74777f`, `line #25262c`, `fill #23242a`, `accent #3d8bfd`, 오류 글자색 `#f97066`
- **글꼴**: 시스템 설치 `"Noto Sans KR"`(내장 금지), 굵기 `400/500/600/700`.
- **자막 영역(`.log`)**: 좌우 `24px`, 아래 `22px`, 항목 간격 `17px`, 최신이 아래, 상단 `22px` 구간 배경색 페이드.
  - 지난 문장: 한국어 `15px / 400 / t2`, 간격 `1px`, 영어 `12.5px / 400 / t3`
  - 현재 문장(마지막 1건): 위쪽 추가 `+8px`(`25px`), 한국어 `21px / 700 / 자간 -0.02em(-0.42px) / t1`, 간격 `7px`, 영어 `14px / 400 / t2`
  - 말하는 중(`Open`/`Translating`) 현재 문장: 한국어만 `t3`(크기·굵기 동일), 영어 `t2` 유지
  - 번역 없음: 한국어 줄 생략, 영어만 표시 / 번역 실패: 한국어 자리에 `"번역 실패"` `12.5px / t3`
- **하단 도크(`.dock`)**: 좌우 `20px`, 아래 `18px`.
  - 하단 줄(`.bar`, 높이 `42px`): 좌측 `"오늘 $0.05"` `13px / t3`, 우측 버튼 `"답변 추천"`(높이 `42px`, 좌우 `20px`, 모서리 `12px`, `accent`, 흰색 `15px / 600 / -0.01em`).
  - 답변 표시 시: 버튼 `"다시 추천"`(`fill` / `t1`), 좌측 `16px` 간격에 글자만 `"닫기"`(`14px / t3`).
  - 답변 생성 중: 목록 숨김, 버튼 `"추천 중…"`(`fill` / `t3` / 클릭 비활성).
  - 답변 목록(`.rep`): 상단 `1px line`, 패딩 위 `12 / 좌우 4 / 아래 10`, 3행(패딩 `9×12`, 좌우 `-12px` 확장, 모서리 `10px`), 영어 `16px / 500 / -0.01em / t1` + 간격 `2px` + 한국어 `13px / 400 / t2`. 호버 행만 배경 `fill` + 우측 `"복사"` `12px / t3`, 클릭 시 영어 클립보드 복사. 제목·대상 문장 인용·번호 없음.
  - 단일 경고 줄: `.bar` 바로 위에 박스·배경·테두리·아이콘 없이 1줄 텍스트(오류는 오류 글자색, 안내는 `t2`).

### 4.3 4차 기술 검증 및 실측 요약 (`probes/ui-mock/r4-b` Release, 150% DPI)
1. **Win11 DWM 타이틀바**: 밝은/어두운 테마 모두 `DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_CAPTION_COLOR`, `DWMWA_TEXT_COLOR`가 `Ok` 반환, `r4-b-slint-sheet.png`에서 배경·제목색 일치 확인.
2. **Windows 앱 테마 추종**: 시작 시 레지스트리(`AppsUseLightTheme` 읽기 전용)와 Slint `Palette.color-scheme` 일치 확인(`Light`). 실행 중 전환 경로(`changed is-dark => theme-changed`)는 연결 완료, 실제 Windows 설정 변경을 통한 런타임 전환은 **실제 전환 미검증**(사용자 OS 설정 미변경 원칙).
3. **`Noto Sans KR` 굵기 400/500/600/700**: 소프트웨어 렌더러 확대 크롭(`r4-b-weight-zoom.png`)으로 400·500·600·700(및 800·900) 전 단계 가변 글꼴 획 두께 구분 실증.
4. **메모리·CPU 실측 (`scripts\measure.ps1`, 15초)**:
   - `300줄 대기 (페이드 ON)`: WS 평균 **35.97 MB** (최대 35.98 MB, Private 9.26 MB), CPU **0.00%** (`nofade` 대비 WS `+0.16 MB`, CPU `+0.00%p`)
   - `2,000줄 대기 (페이드 ON)`: WS 평균 **36.33 MB** (최대 36.34 MB, Private 9.61 MB), CPU **0.00%**
   - `답변 행 호버 이동`: 5 Hz **0.83%** (36.08 MB) / 10 Hz **1.04%** (36.12 MB; `nofade` 0.94%) / 30 Hz 연속 스트레스 **2.60%** (35.99 MB)
   - `4 Hz 스크롤 (상단 22px 페이드 통과)`: 페이드 ON **2.60%** vs OFF **2.39%** (`+0.21%p`)
   - **결론**: 전 시나리오 WS **≤ 36.34 MB** (목표 60 MB 이하), CPU **≤ 2.60%** (목표 3% 이하) 통과. *(호버 시 `"복사"` 슬롯을 `if` 대신 `visible: is-hovered`로 고정해 리플로우를 제거한 결과 30 Hz CPU가 4.47% → 2.60%로 42% 감소함.)*
5. **HTML 대비 Slint 한계(차이)**:
   - Slint `Text`는 CSS `line-height`(1.55/1.5/1.42/1.4) 및 OpenType `tabular-nums`를 직접 지정할 수 없어 줄간격이 약간 조밀하고 숫자 폭이 비고정임.
   - Win32 기본 타이틀바는 좌측에 기본 앱 아이콘을 표시하며, `preferred-height: 660px`는 클라이언트 영역 기준(HTML `.win`은 32px 타이틀바 포함 660px).
   - 실제 스크롤 가능한 `ListView`는 오버플로 시 우측에 Fluent 얇은 오버레이 스크롤바를 표시함.

### 4.4 계약 영향 분석 (`rtt-core` 및 타 크레이트)
- **`crates/rtt-core` (`UiUpdate`, `UiCommand`, `UiSink`, `Config`, `CONTRACT_VERSION`) 변경: 0건.**
- `rtt-pipeline`, `rtt-store`, `rtt-captions`, `rtt-llm`, `rtt-app`, 루트 `Cargo.toml`, `Cargo.lock`: **변경 없음.**
- `crates/rtt-ui/Cargo.toml`: 이미 workspace에 있는 `windows = "0.62.2"`에 feature 3개(`Win32_Graphics_Dwm`, `Win32_System_DataExchange`, `Win32_System_Memory`)만 추가. 새 외부 crate **0개**.
- 주의사항: `crates/rtt-ui/src/format.rs`의 기존 단위 테스트는 계획서 7.3절 구 문구(`세션 $... · 오늘 $...`, `(번역 실패)`, `답변 추천 (Ctrl+Alt+R)`, `…`)를 단언하므로 구현 착수 시 R4-B 문구로 갱신 필요(W0 확인 권장).

### 4.5 `rtt-ui` 이식 작업 분해 (구현자용)

| ID | 작업 내용 | 소유 경로 | 선행 조건 | 병렬 가능 | 측정 가능한 인수 기준 | 검증 방법 |
|---|---|---|---|---|---|---|
| **B1** | `src/chrome.rs` 신설(Win11 DWM 타이틀바 `bg`/`t3` + 테마 변경 콜백) 및 Win32 클립보드 복사 유틸, `Cargo.toml` feature 추가 | `crates/rtt-ui/` | 없음 | B2와 병렬 | 밝은/어두운 테마 DWM 적용, Win10 미지원 속성 무시 폴백, `FindWindowW("RTT")` 정상, 모든 `unsafe`에 `// SAFETY:` | `clippy -D warnings` + 캡처 확인 |
| **B2** | `src/format.rs` 및 `src/window_state.rs` 갱신(기본 크기 `440×660`, `split_ratio` 하위 호환 보존, `오늘 $0.05`·빈 번역 생략·`번역 실패`·단일 경고 줄 우선순위) | `crates/rtt-ui/` | 없음 | B1과 병렬 | 모든 `UiUpdate` 전이·비용·경고·`window.json` 하위 호환 단위 테스트 통과 | `cargo test -p rtt-ui` |
| **B3** | `probes/ui-mock/r4-b/ui/main.slint`을 `crates/rtt-ui/ui/main.slint`로 이식, `src/lib.rs`에 `dismiss-replies`·`copy-reply`·`theme-changed`·`reply-generating` 연결 | `crates/rtt-ui/` | B1, B2 | 직렬 | `r4-b-slint-sheet.png`와 동일 레이아웃·토큰, `360×300` 깨짐 0건, 호버 시 `visible: is-hovered` 무리플로우 | `demo` 전 상태 150% DPI 캡처 육안 검수 |
| **B4** | `examples/demo.rs`에 R4-B 시나리오(듣는 중/답변/생성 중/경고/번역 실패/미번역/스트레스) 반영 | `crates/rtt-ui/examples/` | B3 | 직렬 | `demo`로 전 상태 및 2,000행 20 Hz 스트레스 재현 | `cargo run -p rtt-ui --example demo` |
| **B5** | 최종 품질·성능 게이트 검증 및 통합 | `crates/rtt-ui/` → 통합 | B4 | 직렬 | `.\scripts\check.ps1` PASS + 2,000행 20 Hz WS ≤ 60 MB·CPU ≤ 3% + 최소화 CPU ≤ 0.5% | `.\scripts\check.ps1`, `.\scripts\measure.ps1` |

---

## [기각됨 — 이력 보존] 1~2차 재설계 기록 (R1·R2 전원 기각)

> [!CAUTION]
> 아래 0~7절은 1·2차 탐색 이력 보존용이며, **R1(A·B·C) 및 R2(R2-1 Cue Sheet 추천안, R2-2 Whisper Ribbon, R2-3 Live Stage) 및 3차 Lovable 시안은 모두 사용자 검토에서 기각되었다.** 구현 시 아래 섹션이 아니라 **상단 "4차 — 시안 B 확정"**과 `docs/reference/ui-r4/`를 따른다.

### 0. 사용자 피드백 원문 및 1차 안 기각 기록

- **1차 직전 사용자 피드백 (현재 앱 대상)**: `"UI가 너무 후지다."`
- **1차 목업(A·B·C)에 대한 사용자 피드백 원문**:
  > **"다 별로야. 일단은 C가 낫긴한데, impeccable이랑 여러가지 design skill들 사용해서 다시한번 꾸며달라고해봐"**
- **1차 판정**: 1차 3안(`mock-a-*`, `mock-b-hud`, `mock-c-warm`)은 **전원 기각(Rejected)**되었다. 특히 1차 추천안(A: Studio Cue)은 폐기한다. C 역시 승인이 아니라 셋 중 덜 거슬렸을 뿐이며, C의 무엇이 나았는지(색·여백·글꼴·구조 등)는 사용자가 말하지 않았으므로 **미확인**으로 둔다.
- *(1차 증거 파일은 참고 이력으로 `C:\Users\user\source\evidence\rtt\ui-plan\`에 보존하되, 본 문서의 모든 활성 제안·명세·결정은 **2차(R2)** 기준이다.)*

---

## 1. 2차 비평 — 현재 UI와 1차 목업 3종이 "다 별로"였던 구조적 원인

`impeccable` 비평 절차(`reference/critique.md`: 독립 디자인 디렉터 서브에이전트 Assessment A)와 `frontend-design`·`game-ui-frontend`·`craft-floor.md` 기준을 교차 적용해 현재 UI와 1차 목업 3종을 재진단했다. *(HTML/CSS 대상 `impeccable detect`와 브라우저 `live` 오버레이는 Slint 네이티브 앱에 적용 불가하므로 건너뛰고 `audit.native.md` 기준으로 대체했다.)*

### 1.1 Design Specificity Verdict (제품 고유성 판정)

**판정: 1차 A·B·C 모두 "동일한 50:50 AI SaaS 대시보드 골격의 색놀이"였다.**

Discord 옆 주변시야(peripheral vision)에서 0.5초 만에 한국어 번역을 훑고, 끼어들 타이밍에만 영어로 한 문장 말하는 개인 사이드킥 도구가 아니라, Linear/Vercel형 개발자 대시보드를 그대로 복제했다.

| 1차에서 드러난 구체적 결함 (근거: 1차 스크린샷 및 `craft-floor.md` / `frontend-design` 대조) | 해당 안 | 왜 "별로"로 느껴지는가 |
|---|---|---|
| **영구 50:50 분할 골격** (`ui-demo-idle.png`, `mock-a-idle.png`) | 현재 UI, R1 A·B·C 전부 | 방송을 듣는 90%의 대기 시간에도 하단 45%가 거대한 빈 상자로 남아 자막 영역을 절반으로 갉아먹음 |
| **동일 크기의 1px 박스형 SaaS 카드 3장** (`mock-a/b/c`) | R1 A·B·C 전부 | 즉시 소리 내어 읽을 발화 대본을 "선택지 카드 UI"로 포장해 시선 스캔 속도를 늦추고 전형적 AI 템플릿 인상을 줌 |
| **컬러 좌측 액센트 스트라이프 (>1px)** (`mock-a-done.png` 파랑/빨강/노랑 3px 바) | R1 A | `craft-floor.md`가 명시적으로 거부하는 대표 AI 알림 카드 클리셰 |
| **ALL-CAPS 상태 필·배지 + 모노스페이스 가운뎃점 푸터** (`LIVE · ...`, `PIN`, `세션 $0.012 · 오늘 $0.048 · ~$0.34/h \| 번역 312 · 42.1k/11.8k`) | R1 A·B·C | `frontend-design`이 지목한 AI-slop 5번 패턴 그대로. 방송 시청 중 상시 띄울 필요 없는 DevOps 텔레메트리가 화면 상·하단을 봉쇄 |
| **서버 로그형 자막 목록** (매 행 가로 구분선 + 반복 `HH:MM:SS` 시각) | 현재 UI, R1 A·B·C | 사람 대화가 아니라 로그 뷰어처럼 보이고, 최신 발화에 시선이 자연스럽게 모이지 않음 |
| **흰 기본 Win32 타이틀바 + 깨진 빈 아이콘 + 360px 최소 크기 붕괴** (`diag-current-minsize.png`) | 현재 UI | 다크 UI 상단에 흰 띠가 번쩍이며, 360px 폭에서 비용이 `단가 없는 모델 제\n외` 3줄로 찢어짐 |

### 1.2 Nielsen's 10 Heuristics 평가 (독립 Assessment A, /40)

| # | Heuristic | 현재 UI | R1 A (기각) | R1 C (기각) | 핵심 결함 근거 |
|---|---|---:|---:|---:|---|
| 1 | Visibility of System Status | 2 | 3 | 1 | 현재 UI는 배너가 자막 침범; R1-C는 연결 상태 자체를 제거 |
| 2 | Match System / Real World | 1 | 2 | 2 | `토큰 42,150/11,820`, `PIN`, `[#0012]` 등 내부 개발자 어휘 노출 |
| 3 | User Control & Freedom | 1 | 1 | 1 | 답변 패널을 접거나 닫아 자막 전체를 보는 탈출구 없음 |
| 4 | Consistency & Standards | 1 | 2 | 2 | 현재 UI 흰 타이틀바 충돌; R1-C는 단축키 힌트 누락 |
| 5 | Error Prevention | 1 | 2 | 2 | 360px 최소 창에서 비용 3줄 붕괴 및 자막 클리핑 |
| 6 | Recognition vs. Recall | 2 | 2 | 1 | R1-C에서 `Ctrl+Alt+R` 단축키 힌트 소실 |
| 7 | Flexibility & Efficiency | 2 | 2 | 2 | 발화 후 빠르게 접기 / 빠른 시선 고정 장치 부재 |
| 8 | Aesthetic & Minimalist | 1 | 1 | 2 | Idle 시 40% 공백 + 박스 카드·상단바·푸터 과밀 |
| 9 | Error Recovery | 1 | 1 | 1 | `(번역 실패)`만 표시, 복구 안내 없음 |
| 10 | Help & Documentation | 1 | 1 | 1 | 대기 문구 1줄 외 맥락 안내 부재 |
| **Total** | | **13/40 (Poor)** | **17/40 (Poor)** | **15/40 (Poor)** | **부분 다듬기가 아닌 뼈대 전면 재설계 필요** |

- **인지 부하(Cognitive Load)**: 8개 항목 중 6개 실패(동시 처리 시각 요소 7~9개로 작업기억 한계 ≤4 초과).
- **C가 "일단은 낫긴 했던" 이유에 대한 W5의 가설 *(사용자 미확인 — 단정 금지)***:
  - 가설 ① 차가운 블루-슬레이트 대신 따뜻한 차콜 톤이 Discord 옆에서 눈을 덜 찔렀을 가능성.
  - 가설 ② A의 상단 `LIVE`/`PIN` 바, 좌측 3px 컬러 바, 사각 `[1][2][3]` 배지가 빠져 표면 소음이 줄었을 가능성.
  - 가설 ③ `Noto Sans KR` 글꼴과 더 넉넉한 여백이 `Malgun Gothic`보다 정돈되어 보였을 가능성.
  - **그럼에도 기각된 이유**: 50:50 영구 분할 + 박스 카드 3장 + 가운뎃점 푸터라는 SaaS 골격은 그대로였고, 단축키 힌트·연결 상태까지 빠져 실용성마저 떨어졌다.

---

## 2. 2차 재설계 후보 3안 (뼈대·크롬·정보 구조가 서로 다름)

`impeccable concept-seed --scope direction --mode operate` 실행 결과(시드 키 `b193fec7`, **Assigned Index #4**)와 도전자 6종의 교차 평가에서 도출된 3대 규율 — ① **인플레이스 라이브 스포트라이트**(Challenger #1), ② **액션 전용 단일 액센트**(Challenger #3), ③ **색 배지 대신 명도·헤어라인으로 상태 표현**(Challenger #6) — 및 `game-ui-frontend`의 **플레이필드 보호 원칙**을 반영해 **뼈대부터 완전히 다른 3개 후보**를 설계했다.

### 한눈에 보는 2차 비교 이미지 (사용자 우선 검토용)
- **3안 나란히 비교 (`답변 완료 · 150% DPI`)**: `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-compare.png`
- **앱 아이콘 3안 (`logo-design` 16/32/64px 검증)**: `C:\Users\user\source\evidence\rtt\ui-plan\r2\logo-concepts.png`

---

### 후보 R2-1 ~~(추천안)~~ **[기각]**: **Cue Sheet** — 투-포스처(Two-Posture) 웜 텔레프롬프터 시트
> **한 문장 관점(POV)**: *"듣는 시간(90%)에는 자막이 창 전체를 부드럽게 채우고, 말할 타이밍(10%)에만 보더 없는 텔레프롬프터 큐 시트가 올라와 0.5초 만에 영어로 읽고 접는다."*

- **1차 C에서 끌어올린 점 + 뼈대 혁신**:
  - **C의 따뜻함·여유 계승**: 웜 에스프레소 캔버스(`#151412`) + 상승 시트(`#1F1D1A`) + `Noto Sans KR` + 단일 액션 앰버(`#E5A243`).
  - **영구 50:50 분할 폐기 → 이중 자세(Two-Posture)**:
    - **대기(Listening) 자세**: 자막이 창의 **88%**를 점유하고, 하단에는 빈 상자 대신 50px 단일 액션 도크(`● 오늘 $0.048` + `답변 추천 Ctrl+Alt+R`)만 둔다.
    - **발화(Speaking) 자세**: `Ctrl+Alt+R` 시 상단 모서리가 둥근(`14px`) **Cue Sheet**가 내용 높이에 맞게 올라온다(`Done`은 ~56%, `Generating`/`Failed`는 컴팩트 `148px`). 우상단 접기 화살표(또는 `Esc`)로 즉시 대기 자세 복귀.
  - **SaaS 카드 3장·좌측 컬러바·DevOps 푸터 전면 철거**: 답변 3개는 박스 없이 1px 헤어라인과 여유로운 행간, 크고 선명한 **14.5px Bold 영어(`#FAF7F0`)** + 조용한 **12px 한국어(`#A69E92`)**로 배치. 자막은 **3단 시간 감쇠(Recency Fade)**로 최신 문장에 자연스럽게 시선을 모으고, 반복 타임스탬프와 행 구분선을 없앴다.
  - **크롬**: 네이티브 Win11 DWM 웜 다크 타이틀바(`#151412`) + `logo-a.svg` (Echo Bars, 16px 검증).

### 후보 R2-2 **[기각]**: **Whisper Ribbon** — 프레임리스 시네마 자막 오버레이
> **한 문장 관점(POV)**: *"창이라는 존재감을 지워 Discord 옆에 떠 있는 영화 자막 리본처럼 두고, 끼어들 때만 발화 웰이 조용히 겹쳐 뜬다."*

- **뼈대·크롬·정보 구조 혁신 (`game-ui-frontend` 적용)**:
  - **프레임리스(`no-frame: true`)**: OS 타이틀바·상단 헤더·하단 푸터를 모두 없애고, 최상단 26px 가장자리에 상태 점·`$0.048`·미니 벡터 창 제어(`—`, `×`)만 둔다.
  - **한국어 우선 시네마 자막 순서**: 영어 위에 한글이 아니라, **큰 한국어 자막(15px)**을 최전면에 놓고 영문 원문(`11.5px`)을 바로 아래에 속삭이듯 배치. 3단 명도 감쇠 적용.
  - **대기 vs 발화**: 대기 시 90% 이상 순수 자막 리본 + 하단 중앙 플로팅 세이지-틸(`#2DD4BF`) 알약 버튼(`답변 추천 Ctrl+Alt+R`). 발화 시 단일 매트 다크 웰(`#161B1F`, 중첩 카드 0개)이 하단에 떠서 3개 발화문을 제시.
  - **트레이드오프**: `no-frame: true`이므로 Windows 11 네이티브 리사이즈/Snap을 되살리려면 Win32 `WM_NCHITTEST` 구현 비용이 추가된다.

### 후보 R2-3 **[기각]**: **Live Stage** — 3단 고정 포커스 통역 모니터
> **한 문장 관점(POV)**: *"지나간 기록은 위로 조용히 흘려보내고, 지금 말하는 '현재 한 문장'을 중앙의 대형 포커스 스테이지에 고정해 곁눈 한 번으로 현재 맥락과 답변 3개를 한눈에 잡는다."*

- **뼈대·정보 구조 혁신 (2분할 → 3단 고정 포커스)**:
  - **Tier 1 (상단)**: 지나간 과거 맥락만 저명도·소형으로 스크롤(현재 문장과 중복 없음).
  - **Tier 2 (중앙 고정 포커스 스테이지 `#1A1F1C`)**: 지금 들리는 단 한 문장이 항상 화면의 정확히 같은 높이에서 **15.5px 굵은 한국어(`#F5F2EB`) + 12.5px 영어**로 고정 표시(상단 1px 세이지 헤어라인으로 라이브/확정 상태 구분).
  - **Tier 3 (하단 직결 답변 스트립)**: 포커스 스테이지가 곧 대상 문장 역할을 겸하므로 **대상 문장 중복 인용이 0건**! 바로 아래에 3개 답변이 이어져 "지나간 맥락 → 지금 들은 말 → 바로 할 말 3개"가 하나의 수직 시선으로 완성된다.
  - **크롬·색**: 네이티브 Win11 DWM 딥 그라파이트-파인 타이틀바(`#121513`) + `logo-c.svg` (Cue R 모노그램, 16px 검증) + 단일 세이지 액션(`#7CC49E`).

### 2.1 2차 후보 3안 비교표

| 항목 | R2-1: Cue Sheet (기각) | R2-2: Whisper Ribbon (기각) | R2-3: Live Stage (기각) |
|---|---|---|---|
| **핵심 구조** | **이중 자세**(대기 88% 자막 → 발화 시 상승 큐 시트) | **프레임리스 시네마 리본** + 플로팅 답변 웰 | **3단 고정 포커스**(과거 → 중앙 현재 문장 → 직결 답변) |
| **창 크롬** | 네이티브 Win11 DWM + `Echo Bars` 아이콘 | 프레임리스(`no-frame: true`) + 벡터 미니 제어 | 네이티브 Win11 DWM + `Cue R` 아이콘 |
| **색 온도·액션색** | 웜 에스프레소(`#151412`/`#1F1D1A`) + 앰버(`#E5A243`) | 스모크 차콜(`#0F1215`) + 세이지-틸(`#2DD4BF`) | 딥 그라파이트-파인(`#121513`/`#1A1F1C`) + 세이지(`#7CC49E`) |
| **자막 순서** | 영문(위, 12px) → 한글(아래, 14.5px) + 시간 감쇠 | **한글(위, 15px) → 영문(아래, 11.5px)** + 3단 감쇠 | 과거(위) → **중앙 고정 현재 문장(15.5px)** |
| **대기(Idle) 시 자막 비율** | **~88%** (50px 하단 도크) | **~90%** (플로팅 알약) | **~75%** (과거 + 고정 포커스 스테이지 + 48px 바) |
| **답변 표현** | 보더리스 텔레프롬프터 3행 + 1px 헤어라인 | 단일 매트 웰 안 3행(중첩 카드 0개) | 포커스 스테이지 직결 3행(대상 문장 중복 없음) |
| **Win11 Snap/리사이즈** | 네이티브 100% 유지 | `WM_NCHITTEST` 추가 구현 필요 | 네이티브 100% 유지 |
| **실측 Working Set (300행)** | **38.37 MB** (Private 10.36 MB) | **37.29 MB** (Private 9.57 MB) | **37.22 MB** (Private 9.60 MB) |
| **실측 Idle CPU (1코어)** | **0.00%** | **0.10%** | **0.21%** |

---

## 3. 2차 목업 목록, 앱 아이콘 검증 및 메모리·CPU 실측

### 3.1 2차 목업 이미지 전체 (`C:\Users\user\source\evidence\rtt\ui-plan\r2\`, 150% DPI)

| 후보 | 상태 | 해상도 | 절대 경로 |
|---|---|---:|---|
| **전체 비교** | **3안 답변 완료 나란히 비교** | 2574×1286 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-compare.png` |
| **앱 아이콘** | **3안 16/32/64px 검증 시트** | — | `C:\Users\user\source\evidence\rtt\ui-plan\r2\logo-concepts.png` |
| **R2-1 Cue Sheet** | 답변 완료 (상승 큐 시트) | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-1-cuesheet-done.png` |
| **R2-1 Cue Sheet** | 대기 (88% 전면 자막 + 50px 도크) | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-1-cuesheet-idle.png` |
| **R2-1 Cue Sheet** | 생성 중 (컴팩트 148px 시트 + 연결 중) | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-1-cuesheet-streaming.png` |
| **R2-1 Cue Sheet** | 복합 경고 (`Lost` + `Notice` + `Reply::Failed`) | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-1-cuesheet-alert.png` |
| **R2-1 Cue Sheet** | 최소 크기 (`360×300`) | 562×506 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-1-cuesheet-minsize.png` |
| R2-2 Whisper Ribbon | 답변 완료 (플로팅 매트 웰) | 780×930 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-2-whisper-done.png` |
| R2-2 Whisper Ribbon | 대기 (90% 시네마 리본 + 플로팅 알약) | 780×930 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-2-whisper-idle.png` |
| R2-2 Whisper Ribbon | 복합 경고 (`Lost` + `Notice` + `Failed`) | 780×930 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-2-whisper-alert.png` |
| R2-2 Whisper Ribbon | 최소 크기 (`360×300`) | 540×450 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-2-whisper-minsize.png` |
| R2-3 Live Stage | 답변 완료 (3단 직결 스테이지) | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-3-livestage-done.png` |
| R2-3 Live Stage | 대기 (과거 + 중앙 라이브 스테이지) | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-3-livestage-idle.png` |
| R2-3 Live Stage | 복합 경고 (`Lost` + `Notice` + `Failed`) | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-3-livestage-alert.png` |
| R2-3 Live Stage | 최소 크기 (`360×300`) | 562×506 | `C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-3-livestage-minsize.png` |

### 3.2 앱 아이콘 16px 검증 (`logo-design` skill 적용)

`logo-design`의 라이브러리 조사(`search_library.py --subject speech/wave`)로 클리셰(말풍선 100%, 파랑 40.7%)를 회피하고 3개 기하 마크를 256×256 정수 그리드·플랫 3색·`<text>` 0개로 제작했다.
- `svg_audit.py` 결과: `logo-a.svg` (Echo Bars), `logo-b.svg` (Relay), `logo-c.svg` (Cue R) **3종 모두 100/100 (이슈 0건)**.
- Chrome 16×16 / 32×32 / 64×64 실렌더링(`logo-concepts.png`) 육안 판정:
  - **Logo A (`Echo Bars`)**: 16px에서도 44u 두께의 상·하 어긋난 두 바가 또렷하게 식별됨(R2-1 적용).
  - **Logo C (`Cue R`)**: 16px 타이틀바에서 앰버 다리가 달린 기하 `R`이 즉각 "RTT"로 읽힘(R2-3 적용).
  - Logo B (`Relay`): 16px에서 중앙 대각 노치가 미세하게 뭉개져 보류.

### 3.3 메모리·CPU 실측 (`scripts\measure.ps1`) 및 글꼴 라이선스·비용 분석

모든 후보는 `probes/ui-mock/` Release 빌드(`lto = true`, `strip = true`, `slint 1.19.1` software renderer)에서 **기록 300행 적재 + `520×620` 표시** 상태로 2초 안정화 후 `scripts\measure.ps1 -DurationSeconds 15 -IntervalSeconds 1`을 실행했다.

| 대상 | 도입한 새 기능 | Working Set 평균 / 최대 (MB) | Private Bytes 평균 (MB) | CPU 평균 (1코어 %) | G-UI 기준(35.59 MB) 대비 | 측정 CSV |
|---|---|---:|---:|---:|---:|---|
| 기준선 (`probes/g-ui`) | 단일 `Malgun Gothic`, 흰 타이틀바, 아이콘 없음 | 35.59 / — | 9.64 | 0.078% | 0.00 MB | `reports/W3-G-UI.md` |
| **R2-1 `Cue Sheet`** | DWM 웜 다크 타이틀바 + `logo-a.svg` + `Noto Sans KR` + `Segoe UI` + Slint `Path` 벡터 아이콘 + 둥근 상승 시트 + `drop-shadow`(점프 버튼) | **38.37 / 38.38** | **10.36** | **0.00%** *(δCPU 0.0000s)* | **+2.78 MB** | `C:\Users\user\source\evidence\rtt\ui-plan\r2\measure-r2-1-cuesheet.csv` |
| **R2-2 `Whisper Ribbon`** | 프레임리스(`no-frame: true`) + 벡터 창 제어 + `Noto Sans KR` + 플로팅 웰 + `drop-shadow` | **37.29 / 37.30** | **9.57** | **0.10%** *(δCPU 0.0157s)* | **+1.70 MB** | `C:\Users\user\source\evidence\rtt\ui-plan\r2\measure-r2-2-whisper.csv` |
| **R2-3 `Live Stage`** | DWM 딥 그라파이트 타이틀바 + `logo-c.svg` + 3단 레이아웃 + `Noto Sans KR` | **37.22 / 37.23** | **9.60** | **0.21%** *(δCPU 0.0312s)* | **+1.63 MB** | `C:\Users\user\source\evidence\rtt\ui-plan\r2\measure-r2-3-livestage.csv` |

- **글꼴 파일 내장 여부 및 라이선스 분석**:
  - `NotoSansKR-VF.ttf` (Google Noto Sans KR, **SIL Open Font License 1.1**, 상업·개인·재배포 무료)는 이 PC의 `C:\Windows\Fonts\NotoSansKR-VF.ttf`에 이미 설치되어 있으며 파일 크기가 **10.42 MB (`10,415,532 bytes`)**다.
  - 이를 바이너리에 내장(`import "./fonts/..."`)하면 `rtt.exe` 크기가 ~11 MB → ~21.5 MB로 거의 2배 늘어나고 내장 버퍼만큼 메모리도 증가한다. 반면 Slint `fontique` 시스템 글꼴 경로로 `"Noto Sans KR"`을 지정하면 **바이너리 증가 0 bytes, Working Set 증가 ~+0.2~0.8 MB**로 동일한 렌더링을 얻으며, 미설치 PC에서는 Windows 기본 `"Malgun Gothic"`으로 자동 폴백된다. 따라서 **내장하지 않고 시스템 `Noto Sans KR` 우선 + `Malgun Gothic` 폴백**을 채택한다. (`Segoe UI`, `Cascadia Mono` 역시 Windows 기본 제공; `Cascadia Mono`는 SIL OFL 1.1.)

---

## 4. ~~추천안(`R2-1 Cue Sheet`)~~ **[기각]** 상세 명세 및 추천 근거 (이력 보존)

### 4.1 왜 R2-1 `Cue Sheet`를 추천하는가
1. **실제 사용 시간의 90%(듣기)를 해방**: 대기 시 거대한 빈 답변 영역을 없애고 88% 전체를 고요한 자막 스트림으로 돌려주어, 작은 사이드킥 창에서도 문맥을 2배 가까이 더 길게 읽을 수 있다.
2. **발화(10%) 순간의 즉각적 명료성**: `Ctrl+Alt+R` 시 올라오는 보더리스 큐 시트는 박스 테두리 소음 없이 14.5px Bold 영어 3줄만 시선에 꽂히게 하며, 말하고 나면 `Esc` 또는 접기 버튼 하나로 즉시 닫힌다.
3. **네이티브 Windows 11 완성도 + 최저 구현 위험**: Win11 DWM 다크 타이틀바·Snap·리사이즈·단일 실행(`FindWindowW("RTT")`)을 100% 보존하면서, 계약 변경 0건으로 `crates/rtt-ui` 단독 구현이 가능하고 Working Set은 **38.37 MB**로 60 MB 상한 대비 21.6 MB 여유가 있다.

### 4.2 창 구성과 크롬
- **제목**: `"RTT"` 고정(`rtt-app/src/single_instance.rs` `FindWindowW` 호환 필수).
- **아이콘**: `ui/logo-a.svg` (Echo Bars; 사용자 선택 Q2에 따라 `logo-c.svg` Cue R 교체 가능).
- **크기**: 기본 `520×620` 논리 px, 최소 `360×300` 논리 px, `always-on-top: config.always_on_top`.
- **Win32 DWM 다크 크롬 (`src/chrome.rs` 신설)**: `window.show()` 직후 현재 PID 메인 `HWND`에 아래 4속성 적용(Windows 10 비지원 속성은 오류 무시 폴백):
  - `DWMWA_USE_IMMERSIVE_DARK_MODE (20)` = `1`
  - `DWMWA_CAPTION_COLOR (35)` = `0x00121415` (`#151412`)
  - `DWMWA_BORDER_COLOR (34)` = `0x00202427` (`#272420`)
  - `DWMWA_TEXT_COLOR (36)` = `0x00C6D0D6` (`#D6D0C6`)

### 4.3 레이아웃과 간격 규칙 (이중 자세)
- **상단 인라인 알림 스트립**: 정상(`SourceStatus::Ready` && `notice == ""`)일 때는 **0px(완전 숨김)**. 비정상 시에만 `padding: 7px 18px` 1~2줄 스트립 표시(우측 벡터 `×`로 `Notice` 닫기 가능).
- **자막 캔버스 (`#151412`, `vertical-stretch: 1`)**:
  - 행 패딩: 완료 행 `top: 8px, bottom: 9px, left/right: 20px`(좁은 창 `14px`), 진행 중(`Open`/`Translating`) 행 `top: 10px, bottom: 11px`, 행간 구분선 **없음**.
  - `Open`/`Translating` 행만 `#1D1B17` 배경 + 5px 앰버 점으로 라이브 엣지 표시(좌측 컬러 세로바 금지).
  - 타임스탬프(`HH:MM:SS`, `Cascadia Mono 10px`): 매 행 반복하지 않고 라이브(`Open`) 또는 `Failed` 행 우상단에만 표시(또는 60초 이상 침묵 간격 시만 표시).
  - 스크롤 업(`!at_bottom`) 시 우하단(`right: 14px, bottom: 10px`)에 `108×28px` 플로팅 `↓ 최신 자막` 알약 표시(`drop-shadow-blur: 14px, y: 4px, #000000A0`).
- **자세 1 — Idle 하단 도크 (`height: 50px`, `#1A1815`)**: 상단 1px `#282520`, 좌측 `6px` 연결 상태 점 + `오늘 $0.048`(클릭 시 세션·시간당·번역·토큰 인라인 상세 토글), 우측 단일 앰버 액션 버튼(`height: 32px, radius: 8px`, `답변 추천  Ctrl+Alt+R`).
- **자세 2 — Speaking 상승 Cue Sheet (`#1F1D1A`, `border-top-left/right-radius: 14px`, `1px #2E2A24`)**:
  - 높이 규칙: `Done(Some)`일 때 `clamp(height * sheet_ratio, min_sheet_h, height - min_transcript_h)`(기본 `sheet_ratio = 0.56`, 상단 `34×3px` 핸들 드래그 조절 가능); `Generating` / `Raw` / `Failed`일 때는 컴팩트 `148px`(좁은 창 `132px`)로 자동 축소해 자막 75% 유지.
  - 내부 본문(`padding: 2px 18px 8px 20px`, 좁은 창 `14px`):
    - 상단: 대상 문장(`target_en` 12px + `target_ko` 11px) 좌측 + 벡터 접기 화살표(`26×26px`) 우측, 하단 1px `#2D2923`.
    - 답변 3행: 박스 없음, `padding-y: 10px`(좁은 창 `8px`), 좌측 `14px` 여백에 unboxed 번호(`1`/`2`/`3`), 우측 `14.5px Bold` 영어 + `12px` 한국어, 행 사이 `x: 26px` 1px `#282520` 헤어라인.
  - 시트 하단 40px 바(`#1A1815`): 좌측 `오늘 $0.048`(경고 시 `오늘 $0.214 · 중간 번역 꺼짐` 앰버 표시), 우측 `새 답변 Ctrl+Alt+R` (`Generating` 중에는 색을 완전히 빼고 `#2C2924` 비활성 `생성 중…`).

### 4.4 글꼴·색 토큰·WCAG 대비비
상세 토큰표와 Python 실측 WCAG 2.1 대비비는 [DESIGN.md](file:///C:/Users/user/source/RTT/.worktrees/w5/DESIGN.md)를 단일 진실 원천으로 사용한다. 핵심 요약:
- **본문/발화 대비비**: 최신 한국어 번역 **16.33:1 (AAA)**, 발화 영어 답변 **15.72:1 (AAA)**, 라이브 중간 번역 **10.48:1 (AAA)**, 액션 버튼 **8.39:1 (AAA)**, 도크 비용 **4.86:1 (AA)**, 오래된 감쇠 자막 **5.39:1 (AA)**.
- **3단 시간 감쇠(Recency Fade)**: 목록 끝에서 `0`번째 완료 행 `#F5F1E8` (14.5px 500) → `1~2`번째 `#C7C0B5` (13.5px 400) → `3+`번째 `#918A80` (13.5px 400).

### 4.5 컴포넌트별 전 상태 문구
- **`SourceStatus`**: `Ready`(스트립 숨김, 도크 6px 초록 점 `#6BBF8E`) / `Starting`(`라이브 캡션 연결 중…`) / `Lost`(`라이브 캡션이 끊겼습니다. 다시 연결 중…`) / `Unavailable`(`라이브 캡션을 사용할 수 없습니다: {reason}`, 오류 배경 `#291816`).
- **`EntryState`**: `Done`(번역문) / `Translating`(`{부분번역} …` 또는 `번역 중…`) / `Open`(`번역 중…`) / `Failed`(`번역 실패` 또는 `(번역 실패)`, `#E88A7E`).
- **`ReplyState`**:
  - `Idle`: 시트 닫힘 → 50px 도크만 표시(거대 안내 박스 폐지).
  - `Generating { text }`: 컴팩트 148px 시트 열림, `답변을 만들고 있습니다…` + 스트리밍 누적 텍스트, 버튼 `#2C2924` 비활성 `생성 중…`.
  - `Done(Some(ReplySet))`: 전체 큐 시트 열림, 대상 문장 + 보더리스 3행.
  - `Done(None)` (raw): 컴팩트 148px 시트에 `output.raw` 원문 표시.
  - `Failed { message }`: 컴팩트 148px 시트에 `{message}` (`#F2A89E`) + 복구 안내 `자막이 한 문장 이상 쌓인 뒤 다시 눌러 주세요.` (`#9A9186`).
- **비용 상세 팝오버/토글**: 평상시는 `오늘 $0.048` 1개만 표시(`unpriced_model_seen`이면 `*` 부여). 사용자가 좌하단 비용을 클릭하면 1줄 상세(`세션 $0.012 · 시간당 ~$0.34 · 번역 312회 · 토큰 42.1k/11.8k`)가 인라인으로 펼쳐지고 다시 클릭하면 접힌다.

### 4.6 상호작용 & 150% DPI / 최소 크기(`360×300`) 동작
- **새 상호작용 (모두 `rtt-ui` 단독, 계약 변경 0건)**:
  1. **시트 접기 (`Esc` 키 또는 우상단 `⌄` 버튼)**: 발화 완료 후 1초 만에 88% 전면 자막 모드로 복귀.
  2. **비용 클릭 상세 토글**: 평상시 텔레메트리 소음 제거 + 필요 시 세션·시간당·번역·토큰 전체 확인 가능.
  3. **`↓ 최신 자막` 플로팅 점프 버튼** (`!at_bottom` 시 우하단 노출) 및 **`Notice` 닫기(`×`)**.
  4. **(선택 Q4) 답변 행 클릭 → 영어 문장 클립보드 복사** + 1.2초 `복사됨` 피드백.
- **`360×300` 반응형 (`is-narrow: root.width < 430px`)**: 좌우 여백 `20px → 14px`, 버튼 내 단축키 힌트 숨김, 영어 답변 `14.5px → 13.5px`, `min_transcript_h: 96px` / `min_sheet_h: 164px`로 축소해 줄바꿈 붕괴 0건(`r2-1-cuesheet-minsize.png` 실증).

---

## 5. 계약 영향 분석

### 5.1 Phase 1 (추천 기본 범위): 계약 변경 **0건**
- `crates/rtt-core` (`UiUpdate`, `UiCommand`, `UiSink`, `Config`, `CONTRACT_VERSION`), `rtt-pipeline`, `rtt-store`, `rtt-captions`, `rtt-llm`, `rtt-app`, 루트 `Cargo.toml`, `Cargo.lock`: **변경 없음**.
- `crates/rtt-ui/Cargo.toml`: 이미 workspace에 있는 `windows = "0.62.2"`에 `"Win32_Graphics_Dwm"` feature만 추가(클립보드 복사 채택 시 `"Win32_System_DataExchange"`, `"Win32_System_Memory"` 추가). 새 외부 crate **0개**.
- `crates/rtt-ui/` 내부 변경: `ui/main.slint` 전면 개편, `ui/logo-a.svg`(또는 `logo-c.svg`) 추가, `src/chrome.rs` 신설(DWM 다크 크롬), `src/format.rs` 포맷 갱신(Recency 계산 + 비용 요약/상세 분리), `src/window_state.rs` `split_ratio`를 시트 비율(`sheet_ratio`, 기존 JSON 키 하위 호환 유지)로 연결, `examples/demo.rs` 갱신.
- **문서 정합성**: 구현 착수 전 계획서 7.3절의 기존 고정 문구 테스트(`format.rs`의 비용·상태 줄 직렬화 문자열 등) 변경에 대한 W0 확인 필요.

### 5.2 Phase 2 (선택 확장 — 사용자 요청 시 C-CCR)
- `config.json`에 `ui_variant` (`cue_sheet` / `whisper_ribbon` / `live_stage`), `ui_font_scale` (`0.85~1.30`) 등을 추가하려면 `rtt-core/src/config.rs`, `rtt-store/src/config.rs`, `rtt-app/src/assembly.rs`에 선택 키 추가 필요(하위 호환 100%).
- 만약 사용자가 **R2-2 (`Whisper Ribbon`, 프레임리스)**를 선택하면 `crates/rtt-ui/src/chrome.rs`에 Win32 `WM_NCHITTEST` 8방향 리사이즈·드래그 서브클래싱 구현이 추가된다(계약 변경은 여전히 0건이나 `rtt-ui` 내부 Win32 `unsafe` 복잡도 증가).

---

## 6. 작업 분해 및 검증 계획 (Phase 1 기준)

| ID | 작업 내용 | 소유 경로 | 선행 조건 | 병렬 가능 | 측정 가능한 인수 기준 | 검증 방법 |
|---|---|---|---|---|---|---|
| **U1** | `src/chrome.rs` (DWM 다크 4속성 + Windows 10 폴백) 및 확정 아이콘(`ui/logo-*.svg`) 추가, `Cargo.toml` feature 추가 | `crates/rtt-ui/` | Q1·Q2 확정 | U2와 병렬 | Win11 흰 타이틀바·기본 아이콘 제거, `FindWindowW("RTT")` 정상, `unsafe`마다 `// SAFETY:` | `demo` 캡처 + `clippy -D warnings` + 단일 실행 중복 기동 확인 |
| **U2** | `src/format.rs` (3단 `recency` 계산, 비용 요약/상세 분리, 상태 문구) 및 `src/window_state.rs` 호환 갱신 | `crates/rtt-ui/` | Q1 확정 | U1과 병렬 | 모든 상태·비용 포맷·`window.json` 하위 호환 단위 테스트 통과 | `cargo test -p rtt-ui` |
| **U3** | `ui/main.slint` 및 `src/lib.rs` 전면 개편(이중 자세 `Idle` 88% / `Active` 큐 시트, `Esc`/접기, 비용 상세 토글, `↓ 최신 자막`, `Notice` 닫기, 430px 반응형) | `crates/rtt-ui/` | U1, U2 | 직렬 | `520×620`에서 `Done` 3행 무스크롤·`Idle` 88% 자막, `360×300` 깨짐 0건 | `demo` 전 시나리오 150% DPI 캡처 육안 검수 |
| **U4** | (선택) 답변 행 클릭 클립보드 복사 + 1.2초 피드백 | `crates/rtt-ui/` | U3, Q4 승인 | U5와 병렬 | 클릭 시 `card.en` 정확 복사, 새 crate 0개 | 수동 확인 + 단위 테스트 |
| **U5** | `examples/demo.rs` 시나리오 보강 및 `probes/ui-mock/` 유지/제거 정리 | `crates/rtt-ui/examples/`, `probes/ui-mock/` | U3 | U4와 병렬 | `demo`로 전 상태·스트레스 재현 | `cargo run -p rtt-ui --example demo` |
| **U6** | 품질·성능·메모리 최종 게이트 검증 | `crates/rtt-ui/` (W3) → 통합(W0) | U3~U5 | 직렬 | `check.ps1` PASS + 2,000행 20Hz WS **≤ 60 MB**·CPU **≤ 3%** + 최소화 CPU **≤ 0.5%** | `.\scripts\check.ps1`, `demo --scene stress` + `.\scripts\measure.ps1` |

---

## 7. 위험, 미검증 사항, 사용자 결정 질문

### 7.1 위험 및 완화
- **Windows 10 DWM 속성 미지원**: `DWMWA_CAPTION_COLOR`·`BORDER_COLOR` 실패를 무시하고 `DWMWA_USE_IMMERSIVE_DARK_MODE`로 안전 폴백.
- **`Noto Sans KR` 미설치 PC**: 시스템 글꼴 폴백으로 `Malgun Gothic` 자동 적용(바이너리 10.4 MB 비대화 방지).
- **`Esc` 키 전역 충돌 방지**: `Esc` 접기는 **RTT 창에 포커스가 있을 때만**(Slint `FocusScope`) 동작하도록 제한해 Discord 등 다른 앱 입력을 절대 가로채지 않는다.
- **과거 행 `recency` 갱신 비용**: `EntryUpsert`로 새 행이 추가될 때 전체 2,000행을 재계산하지 않고 **마지막 4개 행의 `recency` 필드만 O(1) 갱신**해 20Hz 스트레스에서도 CPU 오버헤드를 0에 가깝게 유지한다.

### 7.2 미검증 사항
1. **2,000행 + 20Hz 스트레스 갱신 및 최소화 CPU**: 이번 R2 측정은 300행 15초 유휴 기준(37.2~38.4 MB, 0.00~0.21% CPU)이다. 2,000행 20Hz와 최소화 10초는 구현 단계(U6)에서 검증해야 한다.
2. **R2-2 (`Whisper Ribbon`) 프레임리스 `WM_NCHITTEST` 리사이즈/Snap**: 목업은 시각·메모리만 검증했고 Win32 프레임리스 리사이즈/드래그는 미검증이다.
3. **실제 10분 Discord 방송 시청 중 시선 이동과 이중 자세(`Idle ↔ Speaking`) 전환 체감**: 정적 목업만 확인했으며, 실제 방송 통합 테스트에서 확인이 필요하다.
4. **Slint 시트 높이 애니메이션(`animate height`) 적용 시 소프트웨어 렌더러 프레임률**: 목업에서는 정적 자세 전환만 검증했고, 180ms 슬라이드 애니메이션의 CPU 비용은 미검증이다(저사양·CPU 부담 시 즉시 전환으로 단순화 가능).

### 7.3 사용자 결정이 필요한 질문

먼저 **`C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-compare.png`**(3안 비교)와 **`logo-concepts.png`**(아이콘 3안)를 보신 뒤 아래를 정해 주세요.

| # | 결정 항목 | 선택지 | 추천안 |
|---|---|---|---|
| **Q1** | **2차 후보 선택** | **R2-1 Cue Sheet** (웜 다크 · 대기 88% 자막 → 상승 보더리스 시트) / **R2-2 Whisper Ribbon** (프레임리스 시네마 리본 · 한글 위/영어 아래) / **R2-3 Live Stage** (3단 고정 중앙 포커스 스테이지) | **R2-1 Cue Sheet** |
| **Q2** | **앱 아이콘 선택** | **Logo A (Echo Bars)** (상·하 어긋난 두 바) / **Logo C (Cue R)** (앰버 다리 기하 R 모노그램) | **Logo A** *(R2-3 선택 시 Logo C 추천)* |
| **Q3** | **자막 언어 순서 (R2-1 기준)** | **1.** 영문(위, 작게) → 한국어(아래, 크게) / **2.** R2-2처럼 한국어(위, 크게) → 영문(아래, 작게) | **1** *(R2-2 스타일 순서가 편하면 2)* |
| **Q4** | **답변 행 클릭 시 클립보드 복사** | **1.** 넣는다 (영어 문장 복사 + 1.2초 피드백) / **2.** 넣지 않는다 | **1 (넣는다)** |
| **Q5** | **비용 상세 확인 방식** | **1.** 평소 `오늘 $0.048`만 두고 클릭 시 세션·시간당·토큰 확장 / **2.** 항상 1줄 전체 표시 | **1 (클릭 확장)** |
| **Q6** | **착수 범위** | **1.** Phase 1(`crates/rtt-ui` 단독, 계약 변경 0건) 즉시 구현 / **2.** `config.json` 테마·글꼴 배율 키(Phase 2 C-CCR) 동시 진행 | **1 (Phase 1 먼저)** |
