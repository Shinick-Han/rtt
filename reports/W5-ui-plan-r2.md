# W5 보고서 — 2차 UI 재설계 계획 (`ui-plan-r2`)

- 작업자: W5 (`rtt/w5-ui-plan`)
- worktree: `C:\Users\user\source\RTT\.worktrees\w5`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w5\probes\ui-mock\target\` (WorkBite Task ID 없음, 계획서 12장 D3 적용)
- 핵심 산출물:
  - 제품/디자인 기준 문서: `PRODUCT.md`, `DESIGN.md`, `.impeccable/surfaces/crates-rtt-ui-ui-main-slint.md`
  - 갱신된 계획서: `docs/ui-improvement-plan.md` (1차 기각 기록 + 2차 비평 + 3안 비교·실측 + 추천안 명세)
  - 2차 프로토타입: `probes/ui-mock/` (`r2_cue_sheet.slint`, `r2_whisper_ribbon.slint`, `r2_live_stage.slint`, `logo-a/b/c.svg`, `capture_r2.ps1`)
  - 2차 증거 폴더: `C:\Users\user\source\evidence\rtt\ui-plan\r2\` (비교 시트 `r2-compare.png`, 아이콘 검증 `logo-concepts.png`, 목업 13장, `measure.ps1` CSV 3건; 1차 이미지는 미삭제 보존)

---

## 1. 완료한 작업 항목 및 적용한 Skill 내역

### 실제로 읽고 적용한 Skill 목록
1. **`impeccable`** (`C:\Users\user\.agents\skills\impeccable\SKILL.md`, `impeccable.cmd context`, `concept-seed`, `surface-brief`, reference: `init.md`, `new-work.md`, `critique.md`, `shape.md`, `operate.md`, `typeset.md`, `colorize.md`, `layout.md`, `adapt.native.md`, `audit.native.md`, `bolder.md`, `distill.md`, `polish.md`, `delight.md`, `craft-floor.md`):
   - **적용한 것**: `PRODUCT.md` 작성(`미확인` 항목 미조작), `impeccable.cmd concept-seed --scope direction --mode operate` 실행(시드 키 `b193fec7`, Assigned #4 + Challenger #1/#3/#6 규율 반영), 독립 서브에이전트(Assessment A) 기반 1차 비평(Nielsen 10 휴리스틱·인지 부하·페르소나 레드플래그), Surface Brief Direction Contract 기록, `craft-floor.md` Refuse 규칙(SaaS 3카드·좌측 >1px 컬러바·ALL-CAPS 필·유니코드 아이콘 대용 금지) 적용, 유한 패스(1회 일괄 점검 → 1회 일괄 수정 → 1회 최종 확인 후 종료), `DESIGN.md` 마감 작성.
   - **Slint 네이티브 환경이라 건너뛴 것**: HTML/CSS 정적 검사기(`impeccable detect`), 브라우저 인터랙티브 변형 모드(`live` / `live-server` / DOM 오버레이 주입), `serve-question` 웹 보드, 이미지 생성 기반 `comp-led` 파이프라인(본 작업은 Slint 실렌더링 프로토타입이 요구 산출물).
2. **`frontend-design`** (`C:\Users\user\.claude\plugins\marketplaces\claude-plugins-official\plugins\frontend-design\skills\frontend-design\SKILL.md`):
   - AI-slop 캘리브레이션(4번 동일 SaaS 카드 키트, 5번 가운뎃점 메타 문자열·모노스페이스 소형 라벨·ALL-CAPS 아이브로우) 제거, 1문장 POV·ASCII 레이아웃·최소 복사 카피 원칙 적용.
3. **`logo-design`** (`C:\Users\user\.codex\skills\logo-design\SKILL.md`, `references\svg-construction.md`, `scripts\search_library.py`, `svg_audit.py`, `concept_sheet.py`, `render_png.py`):
   - speech/wave 카테고리 클리셰 조사 후 3개 기하 아이콘(`logo-a/b/c.svg`) 제작, `svg_audit.py` 3종 모두 **100/100** 통과, Chrome으로 16×16 / 32×32 / 64×64 실렌더링(`logo-concepts.png`) 검수 완료.
4. **`game-ui-frontend`** (`C:\Users\user\.codex\.tmp\plugins\plugins\game-studio\skills\game-ui-frontend\SKILL.md`):
   - 플레이필드 보호(상시 풀폭 헤더+다중 카드+풀폭 푸터 거부, 점진적 공개, 컨텍스트 트리거) 철학을 R2-2 `Whisper Ribbon`과 R2-1 `Cue Sheet`의 Idle 88% 자막 구조에 직접 적용.

### 완료한 2차 할 일 (1~7 전 항목)
1. 1차 3안 및 현재 UI 독립 비평 완료(현재 UI 13/40, R1-A 17/40, R1-C 15/40; 사용자 피드백 원문과 W5 가설 명확 분리).
2. 뼈대·크롬·정보 구조가 서로 다른 새 후보 3안 설계(`R2-1 Cue Sheet` [추천], `R2-2 Whisper Ribbon`, `R2-3 Live Stage`), 각 1문장 POV 부여.
3. 3개 후보 × 주요 상태(완료·대기·생성중/경고·최소 크기 `360×300`) 총 13장 실렌더링 캡처 (`150% DPI`).
4. 3안 답변 완료 나란히 비교 이미지 `r2-compare.png` (`2574×1286`) 생성 및 1회 일괄 수정 후 최종 검수 완료.
5. 3개 후보 Release(300행, 15s) `scripts\measure.ps1` 실측 및 `Noto Sans KR` 라이선스(SIL OFL 1.1)·10.42 MB 내장 대비 시스템 로드 비용 분석 완료.
6. `impeccable` 유한 검수 루프 준수(1차 검수 5건 일괄 수정 → 최종 1회 확인 후 중단).
7. `docs/ui-improvement-plan.md` 전면 갱신(1차 기각 명시, 모순 제거, 추천안 상세 명세·계약 영향·작업 분해·질문 Q1~Q6).

---

## 2. `check.ps1` 실행 결과(마지막 출력)

1) `probes/ui-mock` (`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`): **통과 (exit 0)**.
2) 루트 워크스페이스 `.\scripts\check.ps1`: **통과 (exit 0)** *(아래 커밋 직전 재실행 결과 기록)*.

```text
ALL CHECKS PASSED
```

---

## 3. 인수 기준별 통과 여부와 측정값

| 항목 | 기준 | 판정 | 실측값 / 경로 |
|---|---|---|---|
| 1차 비평 및 원인 가설 분리 | `impeccable critique` + 원문/가설 구분 | **PASS** | 독립 Assessment A 수행, `docs/ui-improvement-plan.md` 0~1장 |
| 뼈대가 다른 새 후보 2~3안 | C 발전안 ≥ 1 + 구조 다른 안 ≥ 1 + POV | **PASS** | R2-1 `Cue Sheet`(이중 자세), R2-2 `Whisper Ribbon`(프레임리스 리본), R2-3 `Live Stage`(3단 고정 포커스) |
| 후보별 목업 4장+ & 비교 이미지 | `evidence\rtt\ui-plan\r2\`, 150% DPI, 1차 보존 | **PASS** | 13장(R2-1 5장, R2-2 4장, R2-3 4장) + `r2-compare.png` + `logo-concepts.png` |
| 앱 아이콘 16px 검증 | `logo-design` 감사 + 16px 판독 | **PASS** | `svg_audit.py` 3종 100/100; 16px 판독 통과(`logo-a.svg`, `logo-c.svg`) |
| **R2-1 Cue Sheet** WS / CPU | ≤ 60 MB, CPU ≤ 3% (300행, 15s) | **PASS** | **avg 38.365 / max 38.375 MB** (Private 10.364 MB), CPU **0.00%** (`measure-r2-1-cuesheet.csv`) |
| **R2-2 Whisper Ribbon** WS / CPU | ≤ 60 MB, CPU ≤ 3% (300행, 15s) | **PASS** | **avg 37.288 / max 37.297 MB** (Private 9.569 MB), CPU **0.10%** (`measure-r2-2-whisper.csv`) |
| **R2-3 Live Stage** WS / CPU | ≤ 60 MB, CPU ≤ 3% (300행, 15s) | **PASS** | **avg 37.221 / max 37.230 MB** (Private 9.602 MB), CPU **0.21%** (`measure-r2-3-livestage.csv`) |
| 제품 코드·PC 보호 규칙 | `crates/`·`Cargo.toml`·`Cargo.lock`·`scripts/` 미수정 | **PASS** | 소유 경로 외 변경 0건, 시스템 폰트 설치 없음 |

---

## 4. 계약에서 벗어난 점, 임시 우회

- 없음. 이번 지시로 추가 허용된 `PRODUCT.md`, `DESIGN.md`, `.impeccable/`과 기존 소유 경로(`docs/ui-improvement-plan.md`, `probes/ui-mock/`, `reports/W5-ui-plan-r2.md`) 및 증거 폴더만 생성·수정했다.
- 미검증 항목: 2,000행 20Hz 스트레스 및 최소화 10초 CPU, R2-2 프레임리스 `WM_NCHITTEST` 리사이즈, 180ms 시트 슬라이드 애니메이션의 소프트웨어 렌더러 CPU 비용, 실제 10분 Discord 방송 체감(모두 계획서 7.2절에 미검증 표기).

---

## 5. 열린 질문 (사용자 결정 필요)

`C:\Users\user\source\evidence\rtt\ui-plan\r2\r2-compare.png`와 `logo-concepts.png` 확인 후:
- **Q1 (후보 선택)**: R2-1 `Cue Sheet`(**추천**) / R2-2 `Whisper Ribbon` / R2-3 `Live Stage`
- **Q2 (앱 아이콘)**: `Logo A (Echo Bars)`(**추천**) / `Logo C (Cue R)`
- **Q3 (자막 언어 순서)**: 영문 위→한글 아래(**추천**) / 한글 위→영문 아래
- **Q4 (답변 행 클릭 클립보드 복사)**: 포함(**추천**) / 미포함
- **Q5 (비용 표시)**: 평소 `오늘 $0.048` + 클릭 확장(**추천**) / 상시 전체 표시
- **Q6 (범위)**: Phase 1(`rtt-ui` 단독, 계약 변경 0건) 우선(**추천**) / Phase 2 `config.json` 키 동시 진행

구현은 시작하지 않고 다음 지시를 대기합니다.
