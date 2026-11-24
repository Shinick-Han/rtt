# W5 보고서 — RTT UI 개선 계획 (`ui-plan`)

- 작업자: W5 (`rtt/w5-ui-plan`)
- worktree: `C:\Users\user\source\RTT\.worktrees\w5`
- 빌드 출력 경로:
  - 워크스페이스(`demo` 진단 실행): `C:\Users\user\source\RTT\.worktrees\w5\target\`
  - 목업 프로토타입: `C:\Users\user\source\RTT\.worktrees\w5\probes\ui-mock\target\` (WorkBite Task ID 없음, 계획서 12장 D3 적용)
- 핵심 산출물:
  - 계획서: `docs/ui-improvement-plan.md` (1~7장 완비)
  - 목업 프로토타입: `probes/ui-mock/` (독립 `[workspace]` Slint 1.19.1 software renderer crate)
  - 증거 이미지·실측 CSV: `C:\Users\user\source\evidence\rtt\ui-plan\` (이미지 9장 + CSV 3건)

---

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료 (지시서 1~7 전 항목)
1. **현재 UI 진단 (계획서 1장)**: 기존 스크린샷 6장(`ui-demo-*.png`) + `demo` 직접 실행 진단 캡처 2장(`diag-current-banners.png`, `diag-current-minsize.png`) 기반으로 8개 원인(D-01~D-08, P0 4건·P1 3건·P2 1건) 진단 완료. 사용자 피드백 원문(`"UI가 너무 후지다."`)과 W5 자체 진단 근거를 엄격히 구분해 서술.
2. **시각 방향 3안 제안 및 추천 (계획서 2장)**:
   - **방향 A (추천안) — Studio Cue**: 네이티브 Windows 11 DWM 다크 타이틀바 + SVG 아이콘 + 3단 슬레이트 깊이 + 인라인 고정폭 시각 + 한국어 우선 자막 + 번호 배지 큐 카드 3장 + 24px 텔레메트리 푸터.
   - **방향 B — Compact HUD**: 프레임리스(`no-frame: true`) 28px 통합 드래그 바 + IRC 좌측 시각 컬럼 + 최대 밀도 리스트.
   - **방향 C — Warm Editorial Reader**: 웜 다크(`#181715`/`#211F1C`) + 앰버 액센트 + `Noto Sans KR` + 여유로운 호흡의 리더 시트.
3. **실제 Slint 렌더링 목업 및 Working Set 실측 (계획서 3장)**:
   - `probes/ui-mock/` 독립 crate 작성 및 Release 빌드(12.02 MiB).
   - 150% DPI 실렌더링 목업 7장 캡처: 방향 A 5상태(`mock-a-done.png`, `mock-a-idle.png`, `mock-a-streaming.png`, `mock-a-alert.png`, `mock-a-minsize.png`), 방향 B 1장(`mock-b-hud.png`), 방향 C 1장(`mock-c-warm.png`).
   - 3개 방향 모두 기록 300행 적재 상태로 `scripts\measure.ps1` 15초 실측 완료.
4. **추천안(방향 A) 상세 명세 (계획서 4장)**: 창 크롬(DWM 4속성 exact COLORREF), 5단 레이아웃·간격 수치, 3글꼴 스케일, 색 토큰 및 Python 계산 WCAG 2.1 실측 대비비(전 본문 AA 4.53:1 ~ AAA 15.74:1), 컴포넌트별 전 상태 모습·문구, 상호작용, 150% DPI 및 `360×300` 반응형 규칙(`is-narrow < 430px`) 명세 완료.
5. **계약 영향 분석 (계획서 5장)**: 계약 변경 0건으로 `rtt-ui` 단독 구현 가능한 Phase 1 범위와, C-CCR이 필요한 선택적 Phase 2(`config.json` 테마/배율 키 등) 구분 완료.
6. **작업 분해 및 검증 계획 (계획서 6장)**: `U1~U7` 소유 경로·선행 조건·병렬성·인수 기준·검증 방법 및 Working Set ≤ 60 MB / CPU ≤ 3% 검증 절차 수립.
7. **위험·미검증 사항·사용자 결정 질문 (계획서 7장)**: 기술 위험 6건, 미검증 사항 4건, 사용자 결정 질문 Q1~Q6 정리 완료.

### 미완료 / 미검증
- **제품 코드 구현**: 본 작업은 계획 수립 전용이므로 제품 코드(`crates/`, 루트 `Cargo.toml`, `Cargo.lock`, `scripts/`)는 일절 수정하지 않았음.
- **2,000행 20Hz 스트레스·최소화 CPU·반투명/GPU 렌더러·프레임리스 `WM_NCHITTEST` 드래그**: 본 계획 단계 프로토타입에서는 300행 유휴 15초만 실측했으며, 위 항목들은 `docs/ui-improvement-plan.md` 3.3절 및 7.2절에 **미검증**으로 명시함.

---

## 2. `check.ps1` 실행 결과(마지막 출력)

1) `probes/ui-mock` 품질 게이트(`cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`): **전부 통과 (exit 0)**.
2) 루트 워크스페이스 `.\scripts\check.ps1`: **전부 통과 (exit 0)**.

마지막 출력:
```text
     Running unittests src\lib.rs (target\debug\deps\rtt_ui-fa31feb78c403655.exe)
test result: ok. 17 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s
...
ALL CHECKS PASSED
```

`git status --short --branch` 확인 결과 소유 경로(`docs/ui-improvement-plan.md`, `probes/ui-mock/`, `reports/W5-ui-plan.md`) 외 수정 파일 0건.

---

## 3. 인수 기준별 통과 여부와 측정값

| 항목 | 기준 | 판정 | 실측값 / 근거 |
|---|---|---|---|
| 현재 UI 전 상태 진단 | `demo` 직접 실행 + 스크린샷 근거·심각도 | **PASS** | 기존 6장 + 추가 2장(`diag-current-minsize.png`, `diag-current-banners.png`)으로 D-01~D-08 진단 |
| 시각 방향 2~3개 + 추천안 | 뚜렷이 다른 3개 방향 비교 및 추천 | **PASS** | 방향 A(Studio Cue, 추천) / B(Compact HUD) / C(Warm Editorial Reader) |
| 목업 이미지 | 방향별 ≥ 1장, 추천안 ≥ 3장, `evidence\rtt\ui-plan\` 절대 경로 | **PASS** | 총 7장(추천안 A 5장 + B 1장 + C 1장) + 현재 진단 2장 = 9장 저장 및 육안 검수 |
| 방향 A Working Set / CPU (300행, 15s) | ≤ 60 MB, CPU ≤ 코어 1개 3% | **PASS** | **avg 37.655 / max 37.660 MB**, Private 10.020 MB, CPU **0.21%** (`measure-dir-a-studio-cue.csv`) |
| 방향 B Working Set / CPU (300행, 15s) | ≤ 60 MB, CPU ≤ 코어 1개 3% | **PASS** | **avg 37.487 / max 37.496 MB**, Private 10.195 MB, CPU **0.00%** (`measure-dir-b-compact-hud.csv`) |
| 방향 C Working Set / CPU (300행, 15s) | ≤ 60 MB, CPU ≤ 코어 1개 3% | **PASS** | **avg 37.819 / max 37.820 MB**, Private 10.152 MB, CPU **0.10%** (`measure-dir-c-warm-reader.csv`) |
| 상세 명세·계약 영향·작업 분해 | 구현 가능한 수준의 명세 및 검증 계획 | **PASS** | `docs/ui-improvement-plan.md` 4~7장(WCAG 대비비·DWM COLORREF·U1~U7·Q1~Q6) |
| PC 보호 규칙 준수 | 설치된 `rtt.exe`·`%LOCALAPPDATA%\RTT` 미접촉, 소유 경로 준수 | **PASS** | 모든 실행에 `--no-hotkey` 및 임시 `--window-state` 사용, 띄운 프로세스 전부 정상 종료 |

---

## 4. 계약에서 벗어난 점, 임시 우회

- 없음. 루트 `Cargo.toml`, `Cargo.lock`, `crates/`, `scripts/`는 일절 수정하지 않았고 `probes/ui-mock/`은 `probes/g-ui/`와 동일하게 독립 `[workspace]`로 구성했다.
- 참고: 추천안(방향 A)을 실제 구현할 때는 기존 7.3절 문구 일부(`Open` 대기 문구 `번역 대기 중…`, 비용 줄 `*` 축약, `Idle` 안내 카드 문구)가 개선되므로, 구현 착수 전 7.3절 명세 갱신에 대한 W0 확인이 필요하다(`docs/ui-improvement-plan.md` 5.1절 명시).

---

## 5. 열린 질문 (사용자 결정 필요)

`docs/ui-improvement-plan.md` 7.3절의 **Q1~Q6** 요약:
- **Q1 (시각 방향)**: A Studio Cue(**추천**) vs B Compact HUD(프레임리스) vs C Warm Editorial Reader(웜 다크)
- **Q2 (한국어 글꼴)**: 1. `Malgun Gothic` + `Segoe UI` + `Cascadia Mono`(**추천**) vs 2. `Noto Sans KR` + `Cascadia Mono` (+0.16 MB)
- **Q3 (자막 언어 비중)**: 1. 한국어 번역 우선(**추천**) vs 2. 영·한 동등 vs 3. 영어 원문 우선
- **Q4 (답변 카드 클릭 복사)**: 1. 포함(**추천**, 새 crate 없음) vs 2. 미포함
- **Q5 (`PIN` 클릭 임시 토글)**: 1. 포함(**추천**, 계약 변경 없음) vs 2. 표시 전용
- **Q6 (적용 범위)**: 1. 계약 변경 없는 Phase 1(`rtt-ui` 단독 개편) 우선(**추천**) vs 2. `config.json` 테마·배율 키(Phase 2 C-CCR) 동시 진행

구현은 시작하지 않고 다음 지시를 대기합니다.
