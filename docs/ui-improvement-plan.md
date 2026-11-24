# RTT UI 개선 계획서

- 작성자: W5 (`rtt/w5-ui-plan`)
- 작성일: 2026-11-24
- 대상 앱: `rtt.exe` (`crates/rtt-ui`, Slint 1.19.1 software renderer)
- 목표 성격: **계획 수립 전용** (본 문서 단계에서는 제품 코드 미수정)
- 기준 환경: Windows 11, 디스플레이 배율 **150% DPI** (기본 창 `520×620` 논리 px → `802×986` 물리 px), Working Set **60 MB 이하**(목표 ~40 MB), CPU **코어 1개의 3% 이하**(최소화 0.5% 이하)
- 사용자 피드백 원문: **"UI가 너무 후지다."** *(사용자가 언급한 피드백은 이 한 문장뿐이며, 아래의 세부 원인 진단은 W5가 실제 `demo` 실행과 스크린샷·소스코드를 근거로 도출한 평가다.)*

---

## 1. 현재 UI 진단

### 1.1 점검 대상 및 방법

기존 증거 스크린샷 6장(`C:\Users\user\source\evidence\rtt\ui-demo-*.png`)을 전수 확인하고, `crates/rtt-ui`의 `demo` 예제를 직접 실행해 기존 캡처에 없던 **복합 배너 상태**와 **최소 창 크기(`360×300`)**까지 추가 캡처했다.

- 기존 증거:
  - `C:\Users\user\source\evidence\rtt\ui-demo-idle.png` (`EntryState` 4종, `ReplyState::Idle`, `SourceStatus::Ready`)
  - `C:\Users\user\source\evidence\rtt\ui-demo-streaming.png` (`SourceStatus::Starting`, `ReplyState::Generating`)
  - `C:\Users\user\source\evidence\rtt\ui-demo-done.png` (`ReplyState::Done(Some(ReplySet))`)
  - `C:\Users\user\source\evidence\rtt\ui-demo-raw-lost.png` (`SourceStatus::Lost`, `Notice`, `Done(None)` raw, 비용/오류/중간번역꺼짐)
  - `C:\Users\user\source\evidence\rtt\ui-demo-failed-unavail.png` (`SourceStatus::Unavailable`, `ReplyState::Failed`, `단축키 등록 실패`)
  - `C:\Users\user\source\evidence\rtt\ui-demo-splitter-dragged.png` (스플리터 드래그 후)
- W5 추가 진단 캡처:
  - `C:\Users\user\source\evidence\rtt\ui-plan\diag-current-banners.png` (`--scene banners`, 520×620)
  - `C:\Users\user\source\evidence\rtt\ui-plan\diag-current-minsize.png` (`--scene raw`, 360×300 최소 크기)

### 1.2 "후지다"는 인상의 원인 진단표

| ID | 심각도 | 영역 | 문제 요약 | 근거(스크린샷 위치 및 코드) | 왜 문제인가 |
|---|---|---|---|---|---|
| D-01 | **P0** | 창 테두리·타이틀바 | 다크 UI 위에 **밝은 흰색 Win32 타이틀바**와 **Windows 기본 빈 창 아이콘** 노출 | `ui-demo-*.png` 전 이미지 최상단; `crates/rtt-ui/ui/main.slint` (`icon` 미지정), `src/lib.rs` (Win32 DWM 다크 속성 미호출) | 다크 모드 Discord 옆에 항상-위로 띄우는 앱인데 상단 32px 흰 띠가 시선을 강하게 깨고 "다크모드조차 안 입힌 개발용 테스트 창" 인상을 줌 |
| D-02 | **P0** | 색·표면 위계 | **단일 평면 배경(`#1e1f22`)** 위에 **고채도 원색 5종**이 무질서하게 충돌 + **시선 역전** | `ui-demo-done.png`, `ui-demo-raw-lost.png`; `ui/main.slint` L102·L214(`#1e1f22`), L230(`#3b5bdb`), L262(`#69db7c` bold), L303(`#ffd43b`), L179(`#a5d8ff`, `#ff8787`) | 카드·패널 깊이 구분이 없어 터미널 로그 덤프처럼 보이며, 정작 부가 정보인 **형광 초록 비용 줄(`#69db7c` bold)**과 **파란 버튼**이 핵심 콘텐츠(번역·답변)보다 먼저 눈에 띔 |
| D-03 | **P0** | 상단 기록 위계·호흡 | 원문과 번역의 **크기·굵기가 완전 동일(13px)**, 항목 경계 부재, 시각 줄 낭비, 라이브 발화 앵커 부족 | `ui-demo-idle.png` 상단; `ui/main.slint` L157~L183 (`spacing: 1px`, `padding-bottom: 6px`, 원문·번역 모두 13px regular, 구분선 없음, 시각이 별도 줄 차지) | 방송을 보며 곁눈으로 0.5초 만에 읽어야 하는데 문장 간 경계가 흐리고, 현재 말하고 있는 `Open`/`Translating` 항목이 흐린 `…`(`#7c8794`) 하나뿐이라 시선이 바닥에 고정되지 않음 |
| D-04 | **P0** | 하단 답변 가독성·구조 | 답변 3쌍이 **카드·번호 없이 단순 텍스트 덩어리**로 나열, 대상 문장과 경계 약함, `Idle`이 텅 빈 검은 화면 | `ui-demo-done.png` 하단, `ui-demo-idle.png` 하단; `ui/main.slint` L290~L334 (`padding-top: 8px`만 부여, 번호/카드/배경 분리 없음) | 말할 대본 3개 중 하나를 즉시 골라 읽어야 하는 용도인데 상대 발화(`▶`)와 내 답변 3개가 같은 평면에 섞여 있고, 대기(`Idle`) 화면은 회색 한 줄만 좌상단에 덩그러니 떠 있어 미완성처럼 보임 |
| D-05 | **P1** | 정보 밀도·최소 크기 | 하단 컨트롤 바가 **520px에서도 고아 줄바꿈**, **360px 최소 크기에서는 3줄 분절**로 레이아웃 붕괴 | `ui-demo-raw-lost.png` 우측(`제외` 한 글자 꺾임), `diag-current-minsize.png` 중앙(`세션 $0.085 · 오늘 $0.214 · 시 / 간당 ~$0.92 · 단가 없는 모델 제 / 외`), `ui-demo-failed-unavail.png` (긴 단축키로 버튼 폭 팽창) | 버튼과 통계·비용을 한 줄에 억지로 우겨 넣어 작은 창에서 사용 불가능할 정도로 헤더가 부풀고, 통계 정보가 노른자위 공간을 점유함 |
| D-06 | **P1** | 상호작용·상태 표현 | `Generating` 중 버튼 로딩/비활성 없음, **위로 스크롤 시 복귀 버튼 없음**, **스플리터 그립 부재**, `Notice` 닫기 불가 | `ui-demo-streaming.png`(버튼 그대로 파람), `ui-demo-splitter-dragged.png`(스크롤 복귀 단서 없음, 스플리터가 단순 6px 회색 띠), `diag-current-banners.png`(`Notice` 영구 잔류 + 상단 자막 첫 줄 클리핑) | 상태 변화에 대한 즉각적 피드백이 없고, 사용자가 스플리터를 끌 수 있는지·자동 따라가기가 멈췄는지 직관적으로 알 수 없음 |
| D-07 | **P1** | 타이포그래피 | `Malgun Gothic` 단일 글꼴에 가변폭 숫자 사용 → **영문 조형 투박 + 1초마다 비용 숫자 흔들림** | `ui-demo-done.png`, `ui/main.slint` L24 (`default-font-family: "Malgun Gothic"` 단일 지정) | `Malgun Gothic`은 한글 가독성은 준수하나 영문 문장·고정밀 숫자(`21:00:22`, `$0.012`, `42,150/11,820`) 정렬감이 떨어져 1초마다 비용이 갱신될 때 우측 정렬 줄이 좌우로 미세하게 떨림 |
| D-08 | **P2** | 스크롤바·우측 정렬 | 우측 스크롤바와 본문 간격 불균형(`parent.width - 14px` 하드코딩) | `ui/main.slint` L283 (`width: parent.width - 14px`), `ui-demo-splitter-dragged.png` 우측 | 창 크기·DPI 변화 시 우측 여백이 들쑥날쑥하고 스크롤바 썸이 본문에 바짝 붙음 |

### 1.3 진단 요약

현재 UI는 기능 계약(7.3절)을 충실히 구현했지만, **(1) 하얀 Win32 타이틀바와 기본 아이콘, (2) 표면 위계 없는 단색 배경 + 형광 원색 5종 충돌, (3) 곁눈 읽기(glanceability)에 맞지 않는 평면 텍스트 덤프 구조, (4) 버튼·비용·통계의 혼재로 인한 좁은 창 붕괴** 네 가지가 겹쳐 첫인상부터 "급조한 개발용 유틸리티"로 인식된다.

---

## 2. 시각 방향 제안 (3안)

사용 환경(Discord 옆 항상-위 사이드킥 창, 곁눈 읽기, 빠른 답변 발화, Working Set ≤ 60 MB)을 전제로 **창 크롬·색 온도·정보 밀도·레이아웃 구조가 뚜렷이 다른 3개 방향**을 설계하고 모두 Slint 프로토타입으로 실렌더링했다.

### 2.1 방향별 요약

#### 방향 A (추천안): **Studio Cue** — 방송 사이드킥 / 다크 스튜디오 프로파일
- **컨셉**: 방송 부스 텔레프롬프터 + 모던 Windows 11 네이티브 다크 앱(Linear / Raycast / Discord-native 감성). 장식은 배제하고 "지금 읽을 번역"과 "바로 말할 답변 3장"만 또렷하게 띄운다.
- **핵심 변화**:
  1. **네이티브 창 유지 + Win32 DWM 다크 타이틀바 매칭(`#111318`) + 커스텀 SVG 아이콘**: Windows 11 Snap·그림자·둥근 모서리·리사이즈·단일 실행(`FindWindowW`)을 100% 보존하면서 하얀 띠를 완전히 제거.
  2. **3단 슬레이트 깊이(`#111318` 크롬 → `#151820` 자막 캔버스 → `#1A1F2B` 답변 카드)**로 영역 역할 명확화.
  3. **상단 28px 슬림 상태 바**(`● LIVE` 도트 + `PIN` 배지 + 단축키 오류 칩)와 **최하단 24px 고정폭 텔레메트리 푸터**로 메타 정보를 상·하단 가장자리로 격리.
  4. **자막 행 재구성**: 타임스탬프를 별도 줄에서 **우측 인라인 고정폭(`Cascadia Mono`)**으로 올려 세로 공간 절약, 한국어 번역을 밝은 주 시선(`#E8F1FF` 13.5px)으로 전면 배치, 진행 중(`Open`/`Translating`) 행은 좌측 2.5px 블루 바 + 배경 틴트로 앵커 고정, 스크롤 업 시 `↓ 최신 자막` 플로팅 버튼 표시.
  5. **답변 "큐 카드(Cue Card)"**: 상대 발화 인용 스트립(좌측 3px 앰버 바) 아래에 **번호 배지 `1` `2` `3`이 붙은 3장의 독립 카드**를 배치해 기본 크기(`520×620`)에서 스크롤 없이 3장이 전부 한눈에 들어오도록 설계. 버튼은 키캡 배지(`Ctrl+Alt+R`) 분리 + `Generating` 시 로딩 비활성 전환.

#### 방향 B: **Compact HUD** — 초슬림 프레임리스 오버레이형
- **컨셉**: 게임/방송 화면 가장자리에 얹어 두는 최소 점유 HUD.
- **핵심 변화**: `no-frame: true`로 OS 타이틀바를 완전히 제거하고 28px 커스텀 드래그 바에 `RTT`·상태 점·비용·최소화/닫기 버튼을 압축. 자막은 IRC/채팅 로그 스타일의 **좌측 52px 고정 시각 컬럼**, 답변은 초콤팩트 3행 리스트 + 1줄 요약 대상 문장.
- **장점**: 동일 물리 높이에서 표시되는 자막 줄 수가 가장 많음(현재 대비 약 +30%).
- **단점/대가**: `no-frame: true`는 Windows 네이티브 리사이즈 테두리·Snap Layout·그림자·Alt+Space 시스템 메뉴를 잃으므로 Win32 `WM_NCHITTEST` + `DwmExtendFrameIntoClientArea` 커스텀 구현이 필요하고, 유지보수·엣지 케이스 위험이 가장 높음.

#### 방향 C: **Warm Editorial Reader** — 저피로 웜 다크 리더형
- **컨셉**: 2~4시간 장시간 시청에도 눈 피로를 최소화하는 웜 차콜(`#181715` / `#211F1C`) + 앰버 액센트(`#E5A94C`) + `Noto Sans KR` 타이포그래피.
- **핵심 변화**: Discord의 차가운 블루-그레이와 의도적으로 색 온도를 분리해 곁눈으로 볼 때 두 창이 섞이지 않게 함. 상단 기록은 넉넉한 행간과 크림 화이트(`#F3EFE6`) 번역, 하단은 한 톤 올라온 웜 시트 위에 여유로운 답변 카드 3장을 배치.
- **장점**: 장시간 가독성과 시각적 고급감이 뛰어나고, Discord 창과의 영역 구분이 가장 분명함.
- **단점/대가**: 패딩이 넉넉해 한 화면에 보이는 자막 문장 수가 방향 A/B보다 적고, `Noto Sans KR`은 Windows 기본 내장 글꼴이 아니므로 다른 PC에서는 폴백 처리가 필요(현재 PC에는 `NotoSansKR-VF.ttf` 설치 확인됨).

### 2.2 3개 방향 비교표

| 항목 | 방향 A: Studio Cue (**추천**) | 방향 B: Compact HUD | 방향 C: Warm Editorial Reader |
|---|---|---|---|
| **창 크롬** | 네이티브 + Win32 DWM 다크 타이틀바 + SVG 아이콘 | 프레임리스(`no-frame: true`) + 커스텀 28px 바 | 네이티브 + Win32 DWM 웜 다크 타이틀바 + SVG 아이콘 |
| **색 온도·액센트** | 쿨 슬레이트(`#111318`/`#151820`) + 블루(`#2563EB`)/앰버(`#F5B942`) | 딥 차콜(`#0D0F13`) + 시안(`#22D3EE`) | 웜 차콜(`#181715`/`#211F1C`) + 앰버(`#D99026`) |
| **글꼴 조합** | `Malgun Gothic` + `Segoe UI` + `Cascadia Mono` | `Malgun Gothic` + `Segoe UI` + `Cascadia Mono` | `Noto Sans KR` + `Cascadia Mono` |
| **자막 밀도 (520×620)** | 높음 (5~6문장 + 3장 카드 무스크롤) | 매우 높음 (6~7문장 + 3행 리스트) | 보통 (4~5문장 + 3장 카드 무스크롤) |
| **Windows 11 Snap/리사이즈** | 네이티브 100% 유지 | Win32 `WM_NCHITTEST` 직접 구현 필요 | 네이티브 100% 유지 |
| **실측 Working Set (300행)** | **37.66 MB** (Private 10.02 MB) | **37.49 MB** (Private 10.20 MB) | **37.82 MB** (Private 10.15 MB) |
| **구현 난이도 / 위험** | 낮음~보통 (계약 변경 0건 가능) | 높음 (프레임리스 Win32 엣지 케이스) | 낮음~보통 (계약 변경 0건 가능) |

### 2.3 추천 근거 (왜 방향 A인가)

1. **가독성과 정보 밀도의 최적 균형**: 기본 `520×620`에서 상단 최근 발화 5개(완료·실패·진행·열림 포함)와 하단 대상 문장 + 답변 3장이 **단 한 줄의 잘림도 없이** 동시에 표시된다.
2. **네이티브 완성도와 낮은 구현 위험**: Win32 DWM 4개 속성만으로 흰 타이틀바 문제를 0ms·~0MB 비용으로 해결하면서 Windows 11 Snap·그림자·리사이즈·단일 실행을 모두 유지한다.
3. **최소 창 크기(`360×300`) 대응력**: 430px 미만 브레이크포인트에서 키캡·토큰 통계를 깔끔히 접어 좁은 창에서도 레이아웃이 깨지지 않는다.
4. **향후 확장 여지**: 취향에 따라 방향 C의 웜 팔레트나 `Noto Sans KR` 글꼴은 추후 테마/글꼴 토큰 교체만으로 손쉽게 얹을 수 있다(사용자 결정 Q1·Q2).

---

## 3. 목업 및 메모리·CPU 실측 결과

### 3.1 프로토타입 위치 및 재현 방법

- 독립 프로토타입 crate: `probes/ui-mock/` (자체 `[workspace]`, 루트 workspace·`Cargo.lock`·`crates/` 미접촉)
- 슬린트 구성: `slint 1.19.1` (`std`, `backend-winit`, `renderer-software`, `compat-1-18`) + `windows 0.62.2` (`Win32_Graphics_Dwm` 포함), Release 프로필(`lto = true`, `strip = true`), 바이너리 크기 **12,607,488 bytes (12.02 MiB)**
- 캡처·측정 일괄 재현:
  ```powershell
  Set-Location -LiteralPath 'C:\Users\user\source\RTT\.worktrees\w5\probes\ui-mock'
  cargo build --release
  .\capture_and_measure.ps1
  ```

### 3.2 렌더링 목업 이미지 목록 (`C:\Users\user\source\evidence\rtt\ui-plan\`)

| 구분 | 상태 / 시나리오 | 해상도 (150% DPI) | 절대 경로 |
|---|---|---|---|
| 현재 UI 진단 | 최소 크기(360×300) 깨짐 확인 | 562×506 | `C:\Users\user\source\evidence\rtt\ui-plan\diag-current-minsize.png` |
| 현재 UI 진단 | 복합 배너(Lost + Notice) 확인 | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\diag-current-banners.png` |
| **방향 A (추천)** | **정상 LIVE + 기록 4상태 + 답변 3카드 완료** | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\mock-a-done.png` |
| **방향 A (추천)** | **답변 Idle 안내 카드 + `↓ 최신 자막` 플로팅 버튼** | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\mock-a-idle.png` |
| **방향 A (추천)** | **연결 중 배너 + 답변 `Generating` 스트리밍 + 버튼 로딩** | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\mock-a-streaming.png` |
| **방향 A (추천)** | **복합 경고(Lost + 닫기 가능 Notice + 단축키 실패 + Reply Failed + 오류/중간번역 꺼짐)** | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\mock-a-alert.png` |
| **방향 A (추천)** | **최소 크기(360×300) 반응형 축약** | 562×506 | `C:\Users\user\source\evidence\rtt\ui-plan\mock-a-minsize.png` |
| **방향 B (HUD)** | **프레임리스(`no-frame: true`) + IRC 좌측 시각 컬럼 + 콤팩트 답변** | 780×930 | `C:\Users\user\source\evidence\rtt\ui-plan\mock-b-hud.png` |
| **방향 C (Warm)** | **웜 다크 DWM 타이틀바 + `Noto Sans KR` + 여유로운 리더 시트** | 802×986 | `C:\Users\user\source\evidence\rtt\ui-plan\mock-c-warm.png` |

### 3.3 새 기능별 메모리·CPU 실측 (`scripts\measure.ps1`)

각 변형을 **Release 빌드 + 기록 300행 적재 + 520×620 창 표시** 상태에서 2초 안정화 후 `scripts\measure.ps1 -DurationSeconds 15 -IntervalSeconds 1`로 실측했다.

| 대상 | 도입한 새 기능 | Working Set 평균 / 최대 (MB) | Private Bytes 평균 (MB) | CPU 평균 (1코어 %) | G-UI 기준선(35.59 MB) 대비 | 측정 CSV |
|---|---|---:|---:|---:|---:|---|
| 기준선 (`probes/g-ui`, W3 보고) | 단일 `Malgun Gothic`, 흰 기본 타이틀바, 아이콘 없음 | 35.59 / — | 9.64 | 0.078% | 0.00 MB | `reports/W3-G-UI.md` |
| **방향 A (`Studio Cue`)** | DWM 다크 타이틀바 + SVG 아이콘(`@image-url`) + 3글꼴(`Malgun Gothic`/`Segoe UI`/`Cascadia Mono`) + 카드/테두리 + `drop-shadow` 지원 | **37.66 / 37.66** | **10.02** | **0.21%** *(δCPU 0.0312s)* | **+2.07 MB** | `C:\Users\user\source\evidence\rtt\ui-plan\measure-dir-a-studio-cue.csv` |
| **방향 B (`Compact HUD`)** | 프레임리스(`no-frame: true`) + 커스텀 타이틀바 + 3글꼴 | **37.49 / 37.50** | **10.20** | **0.00%** *(δCPU 0.0000s)* | **+1.90 MB** | `C:\Users\user\source\evidence\rtt\ui-plan\measure-dir-b-compact-hud.csv` |
| **방향 C (`Warm Reader`)** | DWM 웜 다크 타이틀바 + SVG 아이콘 + **`Noto Sans KR` 가변 글꼴** + `Cascadia Mono` | **37.82 / 37.82** | **10.15** | **0.10%** *(δCPU 0.0156s)* | **+2.23 MB** | `C:\Users\user\source\evidence\rtt\ui-plan\measure-dir-c-warm-reader.csv` |

- **핵심 결론**:
  - 방향 A·B·C 모두 **37.5~37.8 MB**로 60 MB 상한 대비 **22 MB 이상 여유**를 유지했다.
  - DWM 다크 타이틀바 + SVG 아이콘 + 다중 글꼴(심지어 `Noto Sans KR` 가변 글꼴 포함) 추가 비용은 모두 합쳐 **약 +2.1~2.2 MB** 수준이다.
  - 유휴 CPU는 0.00%~0.21%로 코어 1개 기준 3% 상한에 비해 무시 가능한 수준이다.
- **미검증 항목 (솔직 표기)**:
  - 방향 A의 **2,000행 + 20Hz 스트레스 갱신** 시 Working Set·CPU, **최소화 상태** 10초 CPU, **Acrylic/Mica 반투명 배경** 적용 시 메모리·CPU, **GPU 렌더러(FemtoVG/Skia)** 전환 시 메모리 영향은 이번 프로토타입에서 재지 않았으므로 **미검증**이다. (반투명·GPU 렌더러는 본 추천안에서 사용하지 않는다.)

---

## 4. 추천안(방향 A: Studio Cue) 상세 명세

다른 작업자(W3 등)가 이 장만 보고 구현을 완료할 수 있도록 모든 수치·토큰·상태·동작을 명시한다.

### 4.1 창 구성과 크롬

| 속성 | 명세 값 | 비고 |
|---|---|---|
| 창 제목 (`title`) | `"RTT"` | **변경 금지** — `rtt-app/src/single_instance.rs`의 `FindWindowW(None, "RTT")`가 정확히 이 제목을 찾는다 |
| 창 아이콘 (`icon`) | `@image-url("rtt-icon.svg")` (64×64 다크 라운드 사각형 + 3단 자막 바) | 기본 Win32 빈 아이콘 대체 |
| 기본 논리 크기 | `520px × 620px` | 150% DPI에서 클라이언트 780×930, 프레임 포함 약 802×986 물리 px |
| 최소 논리 크기 | `360px × 300px` | `window_state.rs` `MIN_WIDTH`/`MIN_HEIGHT` 유지 |
| 항상 위 (`always-on-top`) | `Config.always_on_top` 반영 (기본 `true`) | 상단 상태 바 우측 `PIN` 배지로 현재 상태 시각화 |
| 루트 배경 (`background`) | `#111318` | DWM 타이틀바 색과 1:1 일치시켜 경계선 제거 |
| 프레임 | 네이티브 OS 프레임 유지 (`no-frame: false`) | Windows 11 Snap, 둥근 모서리, 그림자, 리사이즈 100% 유지 |

**Win32 DWM 다크 크롬 적용 (`crates/rtt-ui/src/chrome.rs` 신설)**

`window.show()` 직후(첫 이벤트 루프 틱 또는 직후 동기 호출) 현재 프로세스(`GetCurrentProcessId`)의 가시 메인 `HWND`를 찾아 아래 4개 속성을 순서대로 적용한다. 모든 호출은 `Result`를 무시(로그만 `debug`)해 Windows 10 구버전이나 비지원 환경에서도 절대 실패하지 않게 한다.

| Win32 속성 | 상수 값 | 설정 값 | 비고 |
|---|---:|---|---|
| `DWMWA_USE_IMMERSIVE_DARK_MODE` | 20 | `BOOL(1)` (`i32 = 1`) | Windows 10 20H1+ / Windows 11 다크 캡션 활성 |
| `DWMWA_CAPTION_COLOR` | 35 | `0x00181311` (`RGB(0x11, 0x13, 0x18)`) | Windows 11 타이틀바 배경 `#111318` 통일 |
| `DWMWA_BORDER_COLOR` | 34 | `0x003D2D26` (`RGB(0x26, 0x2D, 0x3D)`) | Windows 11 1px 외곽 테두리 `#262D3D` |
| `DWMWA_TEXT_COLOR` | 36 | `0x00E1D5CB` (`RGB(0xCB, 0xD5, 0xE1)`) | Windows 11 타이틀 텍스트 `#CBD5E1` |

*(COLORREF는 리틀엔디언 `0x00BBGGRR` 순서임에 주의.)*

### 4.2 레이아웃과 간격 규칙

루트는 5개 영역의 수직 스택(`VerticalLayout { x: 0px; y: 0px; padding: 0px; spacing: 0px; }`)으로 구성한다.

```text
┌───────────────────────────────────────────────────────────┐
│ [OS DWM 다크 타이틀바: 아이콘 + RTT         ─   □   × ] │  ← Win32 네이티브 (#111318)
├───────────────────────────────────────────────────────────┤
│ 1. 상단 상태 바 (28px, #111318)                           │  ● LIVE · 라이브 캡션 연결됨    [PIN] [단축키 실패?]
├───────────────────────────────────────────────────────────┤
│ 2. 상단 기록 패널 (가변, 기본 split_ratio = 0.49, min 90) │  [Source 배너?] / [Notice 배너?]
│    배경 #151820, 가상화 ListView                          │  각 항목: EN + 인라인 HH:MM:SS / KO 번역
│                                              [↓ 최신 자막]│  (at_bottom == false 일 때만 오버레이)
├────────────────────────── ─── ────────────────────────────┤  3. 스플리터 (10px 히트 영역, 36×3px 그립 알약)
│ 4. 하단 답변 패널 (가변, min 136px, #13161E)              │  답변 후보 [생성 중?]        [답변 추천 | Ctrl+Alt+R]
│    ScrollView (width: visible-width - 4px)                │  [대상 문장 앰버 인용 스트립]
│                                                           │  [1] 영어(Bold) / 한국어  (카드 × 3)
├───────────────────────────────────────────────────────────┤
│ 5. 최하단 텔레메트리 푸터 (24px, #0E1015)                 │  세션 $0.012 · 오늘 $0.048 · ~$0.34/h   번역 312 · 42.1k/11.8k
└───────────────────────────────────────────────────────────┘
```

| 영역 / 요소 | 수치 명세 |
|---|---|
| 상단 상태 바 | 높이 `28px`, 좌우 패딩 `12px`, 하단 `1px` 구분선 `#1F2430` |
| 기록 행 (`HistoryRow`) | 패딩 `top: 7px, bottom: 8px, left: 12px, right: 12px`, 내부 `spacing: 3px`, 하단 구분선 `1px` (`x: 12px`, `width: parent.width - 24px`, `#1D212D`) |
| 기록 행 좌측 상태 바 | `x: 0px, y: 4px, width: 2.5px, height: parent.height - 8px, radius: 1.25px` (`Open`/`Translating`/`Failed`에만 표시) |
| `↓ 최신 자막` 플로팅 버튼 | `width: 106px, height: 26px, radius: 13px`, 우하단 오프셋 `right: 14px, bottom: 10px`, `drop-shadow-blur: 8px, offset-y: 2px, color: #00000088` |
| 스플리터 | 히트 영역 높이 `10px`, 상하 `1px` 보더 `#222736`, 중앙 그립 `36px × 3px, radius: 1.5px` |
| 기본 분할 비율 | `DEFAULT_SPLIT_RATIO = 0.49` (`window_state.rs` 기본값; 기존 `window.json`이 있는 사용자는 저장값 유지, `MIN=0.18, MAX=0.82`) |
| 하단 답변 패널 | 패딩 `left/right: 12px, top/bottom: 6px`, 헤더-본문 `spacing: 6px` |
| 답변 스크롤 뷰 내부 | `width: reply-scroll.visible-width - 4px`, `alignment: start`, `padding-right: 6px`, `spacing: 6px` |
| 대상 문장 인용 스트립 | `radius: 6px`, 좌측 `3px` 앰버 바, 패딩 `left: 11px, right: 10px, top/bottom: 5px`, 내부 `spacing: 1px` |
| 답변 큐 카드 (×3) | `radius: 7px`, 패딩 `left: 9px, right: 10px, top: 6px, bottom: 7px`, 배지-텍스트 `spacing: 9px`, 번호 배지 `20×20px, radius: 5px`, 영/한 `spacing: 1px` |
| 프라이머리 버튼 | 높이 `28px, radius: 6px`, 패딩 `left: 10px, right: 8px`(좁은 창 `10px`), 텍스트-키캡 `spacing: 7px`, 키캡 높이 `18px, radius: 4px, padding-x: 5px` |
| 최하단 텔레메트리 푸터 | 높이 `24px`, 좌우 패딩 `10px`, 상단 `1px` 구분선 `#1F2430` |

### 4.3 글꼴·크기·굵기 규칙

Windows 11 기본 내장 글꼴 3종을 역할별로 조합한다(별도 폰트 파일 배포 불필요).

| 역할 | 글꼴 (`font-family`) | 폴백 | 크기 | 굵기 | 비고 |
|---|---|---|---:|---:|---|
| 기본/한국어 UI | `"Malgun Gothic"` | 시스템 기본 | 아래 표 | 400 / 700 | `Malgun Gothic`은 Windows에서 400/700만 실재(500 지정 시 400 폴백 실측 확인) |
| 영문 원문·답변 | `"Segoe UI"` | `"Malgun Gothic"` | 12~13.5px | 400 / 600 / 700 | 영문 자간·소문자 조형이 `Malgun Gothic`보다 월등히 정돈됨 |
| 시각·비용·번호·키캡 | `"Cascadia Mono"` | `"Consolas"` | 9.5~11px | 400 / 600 / 700 | 고정폭 숫자로 1초마다 비용 갱신 시 좌우 떨림(jitter) 완전 제거 |

**슬롯별 타이포그래피 스케일**

| 슬롯 | 글꼴 | 크기 | 굵기 | 줄바꿈 |
|---|---|---:|---:|---|
| 자막 한국어 번역 (주 시선) | `Malgun Gothic` | `13.5px` | `400` | `word-wrap` |
| 자막 영어 원문 (보조) | `Segoe UI` | `12.5px` | `400` | `word-wrap` |
| 자막 인라인 시각 (`HH:MM:SS`) | `Cascadia Mono` | `10px` | `400` | 없음(1줄 고정) |
| 답변 후보 영어 문장 (말할 대본) | `Segoe UI` | `13.5px` | `700` | `word-wrap` |
| 답변 후보 한국어 뜻 | `Malgun Gothic` | `12px` | `400` | `word-wrap` |
| 대상 문장 영어 (`target_en`) | `Segoe UI` | `12px` | `600` | `word-wrap` |
| 대상 문장 한국어 (`target_ko`) | `Malgun Gothic` | `11px` | `400` | `word-wrap` |
| 섹션 제목 (`답변 후보`) / 버튼 라벨 | `Malgun Gothic` | `12px` | `700` | 없음 |
| 상단 상태 / 배너 본문 | `Malgun Gothic` | `11~11.5px` | `400` / `600` | 배너 `word-wrap` |
| 푸터 비용 / 통계 / 키캡 / 번호 | `Cascadia Mono` | `10~11px` | `400` / `700` | 없음 |

*(참고: 사용자가 Q2에서 `Noto Sans KR`을 선택하면 한국어·영문 기본 글꼴을 `"Noto Sans KR"` 400/500/700으로 단일화하고 숫자/메타만 `"Cascadia Mono"`를 유지한다. 프로토타입 실측상 메모리 차이는 +0.16 MB에 불과하다.)*

### 4.4 색 토큰 및 WCAG 2.1 대비비

모든 본문 텍스트는 WCAG 2.1 **AA(4.5:1) 이상**, 핵심 읽기 텍스트는 **AAA(7.0:1) 이상**을 충족한다. *(목업 프로토타입에서 대비비가 낮았던 타임스탬프 `#555E70`(2.72:1)과 푸터 통계 `#6B7280`(3.94:1)은 최종 명세에서 AA 이상인 `#768296`·`#848E9F`로 상향 조정했다.)*

#### 표면·테두리 토큰

| 토큰명 | HEX | 용도 |
|---|---|---|
| `surface.chrome` | `#111318` | DWM 타이틀바, 상단 상태 바, 스플리터 배경 |
| `surface.footer` | `#0E1015` | 최하단 텔레메트리 푸터 배경 |
| `surface.transcript` | `#151820` | 상단 자막 리스트 캔버스 |
| `surface.transcript-live` | `#1B2230` | `Open`/`Translating` 활성 자막 행 배경 |
| `surface.reply-pane` | `#13161E` | 하단 답변 패널 배경 |
| `surface.card` | `#1A1F2B` | 답변 큐 카드 / Raw 카드 기본 배경 |
| `surface.card-hover` | `#212736` | 답변 큐 카드 호버 배경 |
| `surface.card-muted` | `#181C26` | `Idle` / `Generating` 카드 배경 |
| `surface.target` | `#1E1C16` | 대상 문장 인용 스트립 배경 |
| `surface.banner-warn` | `#262015` | `Starting` / `Lost` 경고 배너 배경 |
| `surface.banner-err` | `#2C171B` | `Unavailable` 오류 배너 배경 (`Reply::Failed` 카드 `#2A171B`) |
| `surface.banner-info` | `#1A2130` | `Notice` 알림 배너 배경 |
| `border.subtle` | `#1D212D` | 자막 행 간 1px 구분선 |
| `border.chrome` | `#1F2430` | 상단 바·푸터 경계선 |
| `border.card` | `#262D3D` | 카드 기본 1px 테두리, DWM 창 외곽선 |
| `border.card-hover` | `#3B4966` | 카드 호버 1px 테두리 |

#### 텍스트·시맨틱 토큰 및 실측 대비비

| 토큰명 | 전경 HEX | 기준 배경 HEX | WCAG 2.1 대비비 | 등급 | 용도 |
|---|---|---|---:|:---:|---|
| `text.ko-done` | `#E8F1FF` | `#151820` | **15.60 : 1** | AAA | 완료된 한국어 번역 (주 시선) |
| `text.en-done` | `#949EB0` | `#151820` | **6.57 : 1** | AA | 완료된 영어 원문 (보조) |
| `text.en-live` | `#C5D0E0` | `#1B2230` | **10.22 : 1** | AAA | `Open`/`Translating` 영어 원문 |
| `text.ko-live` | `#93B4E8` | `#1B2230` | **7.54 : 1** | AAA | `Open`/`Translating` 중간 번역·대기 문구 |
| `text.failed` | `#FCA5A5` | `#151820` | **9.35 : 1** | AAA | `(번역 실패)` |
| `text.timestamp` | `#768296` | `#151820` | **4.53 : 1** | AA | 인라인 `HH:MM:SS` *(목업 `#555E70`에서 상향)* |
| `text.reply-en` | `#F8FAFC` | `#1A1F2B` | **15.74 : 1** | AAA | 답변 후보 영어 문장 (Bold) |
| `text.reply-ko` | `#93C5FD` | `#1A1F2B` | **9.14 : 1** | AAA | 답변 후보 한국어 뜻 |
| `text.reply-idx` | `#93C5FD` | `#252E42` | **7.52 : 1** | AAA | 번호 배지 `1` `2` `3` |
| `text.target-en` | `#FDE08D` | `#1E1C16` | **13.16 : 1** | AAA | 대상 문장 영어 |
| `text.target-ko` | `#B8B2A2` | `#1E1C16` | **8.05 : 1** | AAA | 대상 문장 한국어 |
| `text.btn-primary` | `#FFFFFF` | `#2563EB` | **5.17 : 1** | AA | 프라이머리 버튼 라벨 (`hover #3B82F6`, `pressed #1D4ED8`) |
| `text.keycap` | `#DBEAFE` | `#1E40AF` | **7.15 : 1** | AAA | 버튼 내 단축키 키캡 |
| `text.cost` | `#5CC98B` | `#0E1015` | **9.23 : 1** | AAA | 푸터 비용 요약 (형광 `#69db7c` 완화) |
| `text.footer-stats` | `#848E9F` | `#0E1015` | **5.75 : 1** | AA | 푸터 번역 수·토큰 *(목업 `#6B7280`에서 상향)* |
| `text.footer-warn` | `#FBBF24` | `#0E1015` | **11.40 : 1** | AAA | 푸터 오류·중간 번역 꺼짐 경고 |
| `text.banner-warn` | `#FDE68A` | `#262015` | **12.97 : 1** | AAA | `Starting` / `Lost` 배너 텍스트 |
| `text.banner-err` | `#FECACA` | `#2C171B` | **11.65 : 1** | AAA | `Unavailable` 배너 / `Reply::Failed` (`11.74:1`) |
| `text.banner-info` | `#CBD5E1` | `#1A2130` | **10.85 : 1** | AAA | `Notice` 알림 배너 텍스트 |

### 4.5 컴포넌트별 모든 상태의 모습과 문구

#### (1) 상단 상태 바 & `SourceStatus` 배너

| `SourceStatus` | 상태 도트 색 | 좌측 라벨 문구 | 상단 배너 표시 여부 및 문구 |
|---|---|---|---|
| `Ready` | `#34D399` (초록) | `LIVE · 라이브 캡션 연결됨` *(좁은 창: `LIVE`)* | 숨김 (0px) |
| `Starting` | `#FBBF24` (호박) | `연결 중…` | 경고 배너(`#262015` + 좌측 3px `#F5B942`): `라이브 캡션 연결 중…` |
| `Lost { .. }` | `#FBBF24` (호박) | `재연결 중…` | 경고 배너(`#262015` + 좌측 3px `#F5B942`): `라이브 캡션이 끊겼습니다. 다시 연결 중…` |
| `Unavailable { reason }` | `#F87171` (빨강) | `캡션 사용 불가` | 오류 배너(`#2C171B` + 좌측 3px `#F87171`): `라이브 캡션을 사용할 수 없습니다: {reason}` |

- 우측 칩:
  - `always_on_top == true`: `PIN` 배지(`#1B202C`, 보더 `#262D3D`, 텍스트 `#7C8CA8`)
  - `hotkey_failed == true`: `단축키 실패` 오류 칩(`#351C21`, 보더 `#6E323C`, 텍스트 `#FCA5A5`)

#### (2) `Notice` 배너
- `notice_text`가 비어 있지 않으면 `SourceStatus` 배너 바로 아래에 표시(`#1A2130` + 좌측 3px `#60A5FA`).
- 우측 끝에 `18×18px` 닫기 버튼(`×`)을 두어 사용자가 확인 후 닫을 수 있게 한다(새 `UiUpdate::Notice`가 도착하면 다시 표시, 빈 문자열이면 숨김).

#### (3) 상단 기록 행 (`EntryState` 4상태)

| `EntryState` | 행 배경 / 좌측 바 | 원문 색 | 번역 자리 표시 및 색 |
|---|---|---|---|
| `Done` | 투명 / 없음 | `#949EB0` | 번역문 그대로 (`#E8F1FF`, 13.5px) |
| `Translating` | `#1B2230` / 2.5px `#3B82F6` | `#C5D0E0` | 부분 번역이 있으면 `{부분 번역} …`, 없으면 `번역 중…` (`#93B4E8`) |
| `Open` | `#1B2230` / 2.5px `#3B82F6` | `#C5D0E0` | 부분 번역이 있으면 `{부분 번역} …`, 없으면 `번역 대기 중…` (`#93B4E8`) |
| `Failed` | 투명 / 2.5px `#F87171` | `#949EB0` | `(번역 실패)` (`#FCA5A5`) |

- 기록이 0건일 때(초기 빈 화면): 리스트 중앙에 `라이브 캡션 자막을 기다리고 있습니다…` 안내 문구 표시(`#7E8A9E`, 12px).

#### (4) 하단 답변 패널 (`ReplyState` 5경로)

| `ReplyState` | 헤더 배지 | 프라이머리 버튼 상태 | 본문 모습 및 문구 |
|---|---|---|---|
| `Idle` | 없음 | 활성 (`#2563EB`): `답변 추천` + 키캡 `Ctrl+Alt+R` | 컴팩트 안내 카드(`#181C26`): 굵은 제목 `마지막 문장에 바로 쓸 영어 답변 3개를 추천합니다` + 보조 문구 `방송을 보다가 말할 타이밍에 {단축키} 또는 위 버튼을 누르세요.` |
| `Generating { text }` | `생성 중…` 알약(`#1E293B`) | 로딩/비활성(`#243047`, 커서 `default`): `생성 중…` (키캡 숨김, 클릭 무시 — R1과 일관) | 컴팩트 카드(`#181C26`, 보더 `#2A3852`)에 스트리밍 누적 텍스트 표시(빈 문자열이면 `답변 생성 중…`) |
| `Done(Some(ReplySet))` | 없음 | 활성 | ① 대상 문장 인용 스트립(`#1E1C16`, 좌측 3px `#F5B942`): 영어(`#FDE08D` 12px 600) + 한국어(`#B8B2A2` 11px) ② 번호 배지 `1`·`2`·`3` 큐 카드 3장(`#1A1F2B`): 영어(`#F8FAFC` 13.5px Bold) + 한국어(`#93C5FD` 12px) |
| `Done(None)` (raw) | 없음 | 활성 | 컴팩트 카드(`#1A1F2B`)에 `output.raw` 원문 표시(`#E2E8F0` 13px) |
| `Failed { message }` | 없음 | 활성 | 컴팩트 오류 카드(`#2A171B`, 보더 `#5E2831`, 좌측 3px `#F87171`): `오류: {message}` (`#FECACA` 12.5px) |

#### (5) 최하단 텔레메트리 푸터 (`StatsSnapshot`)
- 좌측(비용, `#5CC98B` 고정폭):
  - 기본(`width >= 430px`): `세션 $0.012 · 오늘 $0.048 · ~$0.34/h` (`unpriced_model_seen == true`이면 끝에 `*` 부여, 예: `~$0.92/h*` — 긴 문자열 `· 단가 없는 모델 제외`로 인한 줄바꿈 붕괴 방지. 필요 시 툴팁/호버 또는 Notice로 안내)
  - 좁은 창(`width < 430px`): `$0.012 · 오늘 $0.048` (`unpriced_model_seen`이면 `*`)
- 우측(통계, `width >= 430px`에서만 표시):
  - 정상(`errors == 0 && partial_translation_on`): `번역 312 · 42.1k/11.8k` (`#848E9F`, 토큰은 10,000 미만은 천 단위 쉼표 `9,850`, 10,000 이상은 소수 1자리 축약 `42.1k`로 표시해 폭 고정)
  - 경고 있음(`errors > 0 || !partial_translation_on`): 경고 항목을 `#FBBF24`로 강조 표시(예: `오류 3 · 중간 번역 꺼짐`).

### 4.6 상호작용 명세

- **기존 유지**: 스플리터 드래그, 맨 아래일 때만 자동 따라가기, 버튼/전역 단축키 → `UiCommand::RequestReply`, 창 닫기 → `window.json` 1회 저장 후 `UiCommand::Quit`, 전역 단축키 포커스 미탈취.
- **추가 제안 (전부 `rtt-ui` 단독 구현 가능, 계약 변경 없음)**:
  1. **`↓ 최신 자막` 플로팅 점프 버튼** *(강력 추천)*: 사용자가 과거 자막을 보려고 위로 스크롤(`!at_bottom`)했을 때만 우하단에 노출. 클릭 시 `scroll-to-bottom()` 즉시 실행 후 자동 따라가기 재개. *(근거: 현재는 따라가기가 멈췄는지조차 시각 단서가 없고 수동으로 바닥까지 내려야 함.)*
  2. **`Notice` 배너 닫기(`×`)** *(강력 추천)*: 한 번 표시된 알림이 세션 내내 상단 자막 1줄을 잡아먹는 문제 해소.
  3. **`Generating` 중 버튼 로딩/비활성 피드백** *(강력 추천)*: 파이프라인 규칙 R1(생성 중 재요청 무시)을 UI에 정직하게 반영.
  4. **답변 카드 클릭 시 영어 문장 클립보드 복사** *(선택 — Q4)*: 방송 중 말로 하기 애매할 때 Discord 채팅창에 바로 붙여넣는 용도. 클릭 시 Win32 클립보드에 `card.en` 복사 후 1.2초간 카드 번호 배지가 `✓`로 변경.
  5. **상단 `PIN` 배지 클릭으로 `always-on-top` 임시 토글** *(선택 — Q5)*: 잠깐 다른 창을 전체 화면으로 볼 때 `config.json` 편집 없이 즉시 핀 해제/복원.

### 4.7 150% DPI 및 최소 창 크기(`360×300`) 동작

- **150% DPI**: 모든 좌표·글꼴은 Slint 논리 px(`px`) 기준이며 `winit`이 Per-Monitor DPI v2로 자동 스케일링한다(`520×620` → `802×986`, `360×300` → `562×506` 실측 확인). `1px` 구분선과 `2.5px` 강조 바가 150%에서 뭉개지지 않음을 `mock-a-*.png` 전 이미지에서 확인했다.
- **반응형 브레이크포인트 (`is-narrow: root.width < 430px`)**:
  - 상단 상태 바: `LIVE · 라이브 캡션 연결됨` → `LIVE`로 축약.
  - 프라이머리 버튼: 키캡 배지(`Ctrl+Alt+R`) 숨기고 `답변 추천`만 표시해 버튼 폭 고정.
  - 하단 푸터: 우측 통계 문자열 숨기고 좌측을 `$0.012 · 오늘 $0.048` 1줄 고정 표시(줄바꿈 0건 — `mock-a-minsize.png` 실증 완료).
- **최소 높이(`300px`)**: 상단 바 `28` + 스플리터 `10` + 푸터 `24` = 고정 크롬 `62px`, 잔여 `238px`를 기록(`min-top: 90px`)과 답변(`min-bottom: 136px`)에 할당해 양쪽 모두 스크롤 가능하며 어떤 텍스트도 겹치지 않는다.

---

## 5. 계약 영향 분석

### 5.1 Phase 1 (추천 기본 구현): 계약 변경 **0건**

방향 A의 핵심 개선 전체(DWM 다크 타이틀바, SVG 아이콘, 3단 표면·색 토큰, 인라인 시각, 3장 큐 카드, `↓ 최신 자막`, `Notice` 닫기, `Generating` 버튼 로딩, 24px 텔레메트리 푸터, 360px 반응형, 선택적 클립보드 복사·세션 내 PIN 토글)는 **`rtt-core` / `rtt-pipeline` / `rtt-store` / `rtt-captions` / `rtt-llm` / `rtt-app`을 단 한 줄도 고치지 않고 구현할 수 있다.**

| 대상 | 변경 필요 여부 | 세부 내용 |
|---|---|---|
| `crates/rtt-core` (`UiUpdate`, `UiCommand`, `UiSink`, `Config`, `CONTRACT_VERSION`) | **변경 없음** | 기존 `UiUpdate` 6종·`UiCommand` 2종·`StatsSnapshot` 필드만으로 100% 표현 가능 |
| `crates/rtt-pipeline`, `rtt-store`, `rtt-captions`, `rtt-llm`, `rtt-app` | **변경 없음** | `MainWindow.title`을 `"RTT"`로 유지하므로 `rtt-app`의 `focus_existing_window("RTT")`도 그대로 동작 |
| 루트 `Cargo.toml`, `Cargo.lock` | **변경 없음** | 새 외부 crate 없음 (`windows = "0.62.2"`는 이미 `[workspace.dependencies]`에 등록됨) |
| `crates/rtt-ui/Cargo.toml` | **Feature 추가** | 기존 `windows` 의존성에 `"Win32_Graphics_Dwm"` 추가 (클립보드 복사 포함 시 `"Win32_System_DataExchange"`, `"Win32_System_Memory"` 추가) |
| `crates/rtt-ui/` 소스·UI | **수정/추가** | `ui/main.slint` 전면 개편, `ui/rtt-icon.svg` 추가, `src/chrome.rs` 신설(DWM 다크 크롬), `src/format.rs` 포맷 헬퍼 확장, `src/window_state.rs` 기본 분할 비율 `0.49` 조정, `src/lib.rs` 연결, `examples/demo.rs` 시나리오 보강 |
| 기존 문서/테스트 영향 | **확인 필요** | 계획서 7.3절의 기존 문구 테스트(`format.rs`의 `format_cost_line` / `format_status_line` / `format_reply_button` / `IDLE_REPLY_TEXT` 등)가 새 포맷에 맞춰 갱신돼야 하므로, 7.3절 UI 명세 업데이트(문서 정합성)를 W0 승인 하에 동반 진행 |

### 5.2 Phase 2 (선택 확장 — 사용자 요청 시 C-CCR 필요)

아래 기능은 사용자가 원할 경우에만 별도 계약 변경 요청(C-CCR)으로 진행한다.

| 선택 기능 | 영향받는 계약 / crate | 변경 내용 |
|---|---|---|
| 테마 선택 (`studio` / `warm`) 또는 글꼴 크기 배율 (`0.85~1.30`) 영구 설정 | `rtt-core` (`Config`), `rtt-store` (`config.rs`), `rtt-ui` (`UiOptions`), `rtt-app` (`assembly.rs`) | `config.json` 선택 키 `ui_theme`, `ui_font_scale`, `ui_korean_emphasis` 추가 (전부 선택 키·기본값 유지 → 기존 `config.json` 하위 호환 100%) |
| `always-on-top` 토글의 `config.json` 영구 저장 | `rtt-core` (`UiCommand`), `rtt-store`, `rtt-pipeline` | 세션 내 임시 토글만 하면 계약 변경 불필요; 영구 저장을 원하면 `UiCommand::SetAlwaysOnTop(bool)` 추가 필요 |
| 실패한 자막 행 개별 재번역 버튼 | `rtt-core` (`UiCommand::RetrySentence(SentenceId)`), `rtt-pipeline` (`engine.rs`), `rtt-ui` | `EntryState::Failed` 행에 `재시도` 미니 버튼 배치 시 필요 |

---

## 6. 작업 분해 및 검증 계획

### 6.1 구현 작업 분해 (Phase 1 기준)

| ID | 작업 내용 | 소유 경로 | 선행 조건 | 병렬 가능 | 측정 가능한 인수 기준 | 검증 방법 |
|---|---|---|---|---|---|---|
| **U1** | DWM 다크 크롬 모듈(`src/chrome.rs`) 및 커스텀 SVG 아이콘(`ui/rtt-icon.svg`) 추가, `Cargo.toml`에 `Win32_Graphics_Dwm` feature 추가 | `crates/rtt-ui/` | 사용자 방향 확정(Q1) | U2와 병렬 가능 | Windows 11에서 흰 타이틀바·기본 아이콘 미노출, `FindWindowW("RTT")` 정상 탐색, `unsafe` 블록마다 `// SAFETY:` 주석, Windows 10 폴백 무패닉 | `demo --scene done` 캡처 육안 확인 + `cargo clippy -- -D warnings` + 단일 실행 중복 기동 테스트 |
| **U2** | 포맷·축약 로직(`src/format.rs`) 및 기본 분할 비율(`src/window_state.rs` `0.49`) 갱신 | `crates/rtt-ui/` | Q2·Q3 확정 | U1과 병렬 가능 | 비용 2종(기본/좁은 창), 토큰 `k` 축약, `EntryState` 4종(`Open` vs `Translating` 구분), `SourceStatus` 4종, `ReplyState` 5경로 단위 테스트 100% 통과 | `cargo test -p rtt-ui` |
| **U3** | `ui/main.slint` 전면 개편(5단 레이아웃, 색 토큰, 3글꼴, 인라인 시각, 큐 카드, 스플리터 그립, `↓ 최신 자막`, `Notice` 닫기, 430px 반응형) 및 `src/lib.rs` 바인딩 | `crates/rtt-ui/` | U1, U2 | 직렬(U1·U2 이후) | 기본 `520×620`에서 답변 3장 무스크롤 표시, `360×300`에서 헤더/푸터 줄바꿈 0건, 모든 상태(`Idle`/`Generating`/`Done`/`Raw`/`Failed`/`Starting`/`Lost`/`Unavailable`/`Notice`/`단축키 실패`) 정상 표시 | `demo` 전 시나리오(520×620 및 360×300) 150% DPI 캡처 검수 |
| **U4** | (선택) 답변 카드 클릭 클립보드 복사 및/또는 `PIN` 임시 토글 구현 | `crates/rtt-ui/` | U3, Q4·Q5 승인 | U5와 병렬 가능 | 카드 클릭 시 `card.en` 정확 복사 + 1.2초 피드백, `PIN` 클릭 시 `always_on_top` 전환 및 시각 상태 동기화 | 수동 확인 + 단위 테스트 |
| **U5** | `examples/demo.rs`에 새 시나리오(`minsize`, `scrolled-up` 등) 보강 및 `probes/ui-mock/` 정리 여부 결정 | `crates/rtt-ui/examples/`, `probes/ui-mock/` | U3 | U4와 병렬 가능 | `demo`로 모든 UI 상태 재현 가능 | `cargo run -p rtt-ui --example demo -- --scene <all>` |
| **U6** | 성능·메모리·품질 게이트 검증 및 통합 확인 | `crates/rtt-ui/` (W3) → 통합 검증(W0) | U3~U5 | 직렬 | 아래 6.2절 수치 전부 PASS + `scripts\check.ps1` 전부 PASS | `scripts\check.ps1`, `scripts\measure.ps1` |
| **U7** | (Phase 2 승인 시) `config.json` UI 선택 키 C-CCR 반영 | `crates/rtt-core/`, `crates/rtt-store/`, `crates/rtt-app/`, `crates/rtt-ui/` | Q6 승인 + W0 C-CCR | W0·W4·W3 순차 | 누락/오타입 키 폴백 + `Notice` 출력 단위 테스트 통과 | `scripts\check.ps1` |

### 6.2 메모리·CPU·품질 검증 절차

구현 완료 후 반드시 아래 4단계 게이트를 순서대로 통과해야 한다.

1. **정적·단위 게이트**: `.\scripts\check.ps1` (`cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`) 통과.
2. **스트레스 메모리·CPU 게이트 (A3.2)**:
   - Release 빌드 `cargo build --release -p rtt-ui --example demo`
   - `demo --scene stress --no-hotkey` (2,000행 적재 + 초당 20회 `EntryUpsert`) 실행 후 `.\scripts\measure.ps1 -TargetPid <pid> -DurationSeconds 15 -IntervalSeconds 1`
   - **통과 기준**: Working Set **≤ 60.0 MB** (목표 ≤ 42 MB), 1코어 CPU 평균 **≤ 3.0%**, 15초간 메모리 우상향 추세 없음.
3. **최소화 유휴 CPU 게이트 (A3.3)**:
   - Release `demo --scene done` 최소화 후 `.\scripts\measure.ps1 -DurationSeconds 10 -IntervalSeconds 1`
   - **통과 기준**: 1코어 CPU 평균 **≤ 0.5%**.
4. **시각·150% DPI 회귀 게이트 (A3.1, A3.5, A3.6)**:
   - 150% DPI에서 `520×620` 5상태 + `360×300` 1상태 스크린샷을 `C:\Users\user\source\evidence\rtt\`에 저장해 육안 검수.
   - `window.json` 저장·복원 및 화면 밖 폴백 확인.
   - 실제 `rtt.exe` 통합 빌드 후 10분 실사용 시 Working Set ≤ 60 MB, 평균 CPU ≤ 3%(계획서 8장 I1·I2) 재확인.

---

## 7. 위험, 미검증 사항, 사용자 결정이 필요한 질문

### 7.1 기술적 위험 및 완화 방안

| 위험 | 영향 | 완화 방안 |
|---|---|---|
| **Windows 10 구버전 DWM 속성 미지원** | `DWMWA_CAPTION_COLOR`(35)·`DWMWA_BORDER_COLOR`(34)는 Windows 11(Build 22000+) 전용. Windows 10에서는 `DWMWA_USE_IMMERSIVE_DARK_MODE`(20)만 적용되거나 무시됨 | 반환 오류를 무시(graceful fallback)하므로 크래시 없음. Windows 10에서는 기본 다크 캡션으로 안전 폴백 |
| **`Cascadia Mono` 미설치 환경** | 일부 Windows 10 PC에 `Cascadia Mono`가 없을 수 있음 | `Consolas`로 폴백되므로 고정폭 특성 유지. 단, 현재 사용자 PC에는 `CascadiaMono.ttf` 설치 확인됨 |
| **`Malgun Gothic` 중간 굵기(500/600) 부재** | Windows 기본 `Malgun Gothic`은 300/400/700만 제공해 500·600이 400으로 폴백됨 | 색 명도(`#E8F1FF` vs `#949EB0`)와 크기(`13.5px` vs `12.5px`) 차이로 위계를 확보해 굵기 폴백에 의존하지 않음 |
| **Slint software renderer의 `drop-shadow-blur` 부하** | 매 프레임 광범위한 그림자를 그리면 CPU 사용량이 증가할 수 있음 | 그림자는 평소 숨겨진 `↓ 최신 자막` 플로팅 버튼 1곳에만 제한 적용(유휴 시 0회 렌더링). 카드에는 1px 테두리와 배경 명도 차만 사용 |
| **기존 사용자의 `window.json` 분할 비율** | 기존 `window.json`에 `split_ratio: 0.56`이 저장된 경우 첫 실행 시 3번 카드 하단이 살짝 스크롤 영역에 걸릴 수 있음 | 사용자가 스플리터를 한 번 조절하면 즉시 원하는 비율이 저장됨. 신규 기본값은 `0.49`로 설정 |
| **기존 7.3절 UI 문구와의 미세 차이** | 비용 줄의 `단가 없는 모델 제외`를 `*` 축약하고 `Open` 상태를 `번역 대기 중…`으로 구체화함 | W0 승인 후 계획서 7.3절 및 `format.rs` 단위 테스트를 함께 갱신해 계약-구현 불일치 방지 |

### 7.2 미검증 사항

1. **2,000행 + 20Hz 스트레스 상태에서의 방향 A 실측**: 이번 프로토타입 측정은 **300행 유휴 15초** 기준이다(37.66 MB). 2,000행 20Hz 갱신과 최소화 CPU는 구현 단계(U6)에서 `demo --scene stress`로 검증해야 한다.
2. **방향 B(`no-frame: true`)의 Win32 리사이즈·드래그·Snap 동작**: 목업은 렌더링과 메모리(37.49 MB)만 검증했고, 커스텀 타이틀바 드래그·8방향 리사이즈(`WM_NCHITTEST`)는 구현·검증하지 않았다.
3. **실제 10분 Discord 방송 시청 환경에서의 가독성**: 정적/샘플 문장 목업만 확인했으며, 빠른 실시간 자막 수정(S4) 시 행 높이 변동과 시선 안정성은 실사용 통합 테스트(M2)에서 확인해야 한다.
4. **반투명(Acrylic/Mica) 및 GPU 렌더러 전환**: 이번 계획의 추천안 범위 밖이며 메모리·CPU 영향은 미검증이다.

### 7.3 사용자 결정이 필요한 질문

구현 착수 전 아래 6개 항목에 대한 선호를 선택해 주세요. (답변이 없으면 각 항목의 **기본 추천안**으로 진행할 수 있습니다.)

| # | 결정 항목 | 선택지 | 기본 추천안 |
|---|---|---|---|
| **Q1** | **전체 시각 방향** | **A.** Studio Cue (네이티브 다크 + 3단 슬레이트 + 큐 카드) / **B.** Compact HUD (프레임리스 초슬림 고밀도) / **C.** Warm Editorial Reader (웜 다크 + 앰버 + 여유로운 호흡) *(목업 3장 비교 참고)* | **A (Studio Cue)** |
| **Q2** | **한국어 글꼴** | **1.** Windows 기본 조합 (`Malgun Gothic` + `Segoe UI` + `Cascadia Mono`) / **2.** `Noto Sans KR` + `Cascadia Mono` *(현재 PC 설치 확인, +0.16 MB)* | **1** *(단, `mock-c-warm.png`의 `Noto Sans KR` 조형이 더 마음에 들면 2 선택 가능)* |
| **Q3** | **상단 자막 행의 언어 비중** | **1.** 한국어 번역 우선 (한국어 13.5px 밝게, 영어 12.5px 차분하게) / **2.** 영어·한국어 동등 비중 / **3.** 영어 원문 우선 (영어 밝게, 한국어 보조) | **1 (한국어 번역 우선)** |
| **Q4** | **답변 카드 클릭 시 클립보드 복사** | **1.** 넣는다 (카드 클릭 → 영어 문장 복사 + 1.2초 `✓` 피드백, 새 crate 없음) / **2.** 넣지 않는다 (말로만 읽으므로 불필요) | **1 (넣는다)** |
| **Q5** | **상단 `PIN` 배지 클릭으로 항상-위 임시 토글** | **1.** 넣는다 (세션 내 즉시 토글, 계약 변경 없음) / **2.** 상태 표시만 두고 클릭은 막는다 (`config.json` 기준 유지) | **1 (넣는다)** |
| **Q6** | **적용 범위 (계약 변경 여부)** | **1.** Phase 1 먼저 — 계약 변경 0건으로 `rtt-ui`만 즉시 개편 / **2.** Phase 1 + Phase 2 동시 — `config.json`에 `ui_theme`·`ui_font_scale` 등 설정 키까지 함께 추가(C-CCR 필요) | **1 (Phase 1 먼저)** |
