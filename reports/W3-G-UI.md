# W3 보고서 — 단계 1: 게이트 G-UI

- 작업자: W3 (`rtt/w3-ui`)
- worktree: `C:\Users\user\source\RTT\.worktrees\w3`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w3\probes\g-ui\target\` (WorkBite Task ID 없음, 계획서 12장 D3 적용)
- 스크린샷 증거: `C:\Users\user\source\evidence\rtt\g-ui.png`
- 판정: **PASS** (기록 300개 30초 유휴 working set **35.59 MiB** ≤ 60 MiB, 기록 2,000개에서도 **36.42 MiB**)

---

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료
- **G-UI (단계 1 / 계획서 T0.4 재배정)**:
  - `probes/g-ui/` 독립 crate 생성(빈 `[workspace]`), `slint 1.19.1` software renderer 최소 기능 조합 구성:
    - `slint`: `default-features = false`, `features = ["std", "backend-winit", "renderer-software", "compat-1-18"]`
    - `slint-build`: `default-features = false`, `features = ["compat-1-18"]` (`fluent-dark` 스타일)
    - release 프로필: `lto = true`, `strip = true` (`panic = "abort"` 미사용, 계획서 T0.1 준수), `#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]`
    - `cargo tree -e normal` 확인 결과 `renderer-femtovg`, `renderer-skia`, `accessibility`, `system-tray` 미포함(`i-slint-backend-winit` + `i-slint-renderer-software [path, std, systemfonts]`만 링크).
  - 계획서 7.3 배치 흉내(`ui/main.slint`): 제목 `RTT`, 520×620, `always-on-top: true`, `#1e1f22`, `Malgun Gothic`, 상단 가상화 `ListView`(시각/원문/번역 3줄 항목 300개), 분할 막대 경계 끌기, 하단 버튼(`답변 추천 (Ctrl+Alt+R)`)/비용 줄/상태 줄/답변 영역(`▶` 줄 + 영·한 3쌍).
  - Release 빌드 메모리·CPU·바이너리 크기·기동 시간 측정 및 기능/시각/라이선스 확인 완료.
  - 스크린샷 `C:\Users\user\source\evidence\rtt\g-ui.png` 저장 및 프로세스 정상 종료 확인.

### 미완료 (다음 단계 대기)
- **단계 2 (`rtt-ui`, T3.1~T3.8)**: 오케스트레이터의 `core-ready` 지시 대기 중(지시 전 미착수).
- **경계 끌기 실마우스 조작 테스트**: 코드 구현 및 컴파일은 완료했으나 실제 포인터 입력으로 드래그하는 수동 테스트는 **미검증**(`probes/g-ui` 자동 실행에서 마우스 입력을 주입하지 않음).

---

## 2. `check.ps1` 실행 결과(마지막 출력)

저장소에 `scripts\check.ps1`이 아직 없어 `COMMON.md`에 따라 `probes/g-ui`에서 C-QA 3개 명령을 직접 실행했다.

실행 명령:
```powershell
Set-Location -LiteralPath 'C:\Users\user\source\RTT\.worktrees\w3\probes\g-ui'
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```

마지막 출력:
```text
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.09s
    Finished `test` profile [unoptimized + debuginfo] target(s) in 24.95s
     Running unittests src\main.rs (target\debug\deps\g_ui-a299da67fc4e54b8.exe)

running 0 tests

test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
```
- `cargo fmt --check`: 통과 (exit 0)
- `cargo clippy --all-targets -- -D warnings`: 경고 0건 통과 (exit 0)
- `cargo test`: 통과 (exit 0, 프로브 내 단위 테스트 0개)

---

## 3. 인수 기준별 통과 여부와 측정값

### 3.1 핵심 게이트 판정
| 기준 | 목표 | 실측 | 판정 |
|---|---|---|---|
| G-UI: 기록 300개 working set | ≤ 60 MiB | **35.59 MiB** (30초 유휴) / **35.80 MiB** (전체 스크롤 후) | **PASS** |
| 참고: 기록 2,000개 + 20Hz 갱신 working set (A3.2 예고) | ≤ 60 MiB | **36.42 MiB** (2,000개) / **36.40 MiB** (20Hz 갱신 중, Peak 36.45 MiB) | **PASS** |
| 참고: 최소화 CPU (A3.3 예고) | 코어 1개 0.5% 이하 | **0.000%** (10.01초 동안 CPU 0.0000초) | **PASS** |

### 3.2 상세 측정표 (Release 빌드)

측정 환경: Windows, 논리 코어 32개, 디스플레이 배율 150% (`802×986` 물리 px = `520×620` 논리 클라이언트 + 창 프레임).

실행 파일 크기 및 기동 시간:
| 항목 | 실측값 | 측정 방법 |
|---|---|---|
| 실행 파일 크기 (`target\release\g-ui.exe`) | **11,500,544 bytes (10.97 MiB)** | `(Get-Item target\release\g-ui.exe).Length` |
| 기동 시간 (내부: `main()` → `show()` + 첫 이벤트 루프 틱) | **24 / 25 / 29 ms** (3회) | `Instant::now()` → `Timer::single_shot(16ms)` 로그(`startup_ready_ms`) |
| 기동 시간 (외부: `Start-Process` → 가시 HWND 검출) | **209.2 / 38.6 / 36.3 ms** (3회: 첫 회 콜드, 2·3회 웜) | `Stopwatch` + 10ms 간격 `EnumWindows`+`IsWindowVisible` |

메모리 및 CPU (단일 연속 실행, `probes/g-ui/measure.ps1`):
| 상태 | Working Set (MiB) | Private Bytes (MiB) | Peak WS (MiB) | CPU (코어 1개 대비 %) | CPU (전체 32코어 대비 %) | 비고 |
|---|---:|---:|---:|---:|---:|---|
| 300개, 30초 유휴 | **35.59** | **9.64** | — | **0.078%** | 0.002% | t=10~30s (20.01s, ΔCPU 0.0156s) |
| 300개, 끝까지 스크롤 후 | **35.80** | **9.81** | 35.87 | — | — | bottom→top→bottom 82스텝 스윕 완료 후 |
| 최소화 상태 | **35.83** | **9.80** | — | **0.000%** | 0.000% | 최소화 2s 안정화 후 10.01s (ΔCPU 0.0000s) |
| 2,000개 적재 후 | **36.42** | **10.36** | 36.42 | — | — | 300→2,000 증설 후 맨 아래 렌더 |
| 2,000개 + 초당 20회 갱신 중 | **36.40** | **10.23** | 36.45 | **1.692%** | 0.053% | 백그라운드 스레드 20Hz (`invoke_from_event_loop`, 279틱, 12.01s, ΔCPU 0.2031s) |

### 3.3 측정 명령
```powershell
Set-Location -LiteralPath 'C:\Users\user\source\RTT\.worktrees\w3\probes\g-ui'
cargo build --release
.\measure.ps1
```
- 메모리: `Get-Process -Id $pid`의 `WorkingSet64 / 1MB`, `PrivateMemorySize64 / 1MB`, `PeakWorkingSet64 / 1MB`.
- CPU: 구간 시작·끝 `TotalProcessorTime.TotalSeconds` 차이를 벽시계 경과(`Stopwatch.Elapsed.TotalSeconds`)로 나눠 코어 1개 대비 % 산출(`ΔCPU / ΔWall * 100`), 전체 코어 대비 %는 논리 코어 수(32)로 나눔.
- 스크린샷: `SetProcessDpiAwarenessContext(-4)`(Per-Monitor V2) 적용 후 Win32 `PrintWindow(hwnd, hdc, PW_RENDERFULLCONTENT=2)`로 `C:\Users\user\source\evidence\rtt\g-ui.png` 저장.

### 3.4 기능·표시·구현·라이선스 확인 결과
1. **한글·영어·`▶` 표시**: `g-ui.png` 육안 확인 결과 Malgun Gothic으로 한글·영어·`▶`·`—`·`·`·굵은 글꼴이 깨짐/두부(tofu) 없이 선명하게 렌더링됨. (`i-slint-renderer-software`가 기본 포함한 `fontique`+`parley`+`swash` 시스템 폰트 경로 사용.)
2. **긴 문장 줄바꿈**: `ListView` 항목 내부 `Text { wrap: word-wrap; }`과 `width: history-list.visible-width` 조합으로 긴 영어·한국어 문장 모두 여러 줄 자동 줄바꿈 및 가변 높이 배치가 정상 동작(`g-ui.png` `[#0297]`, `[#0298]`, `[#0300]` 확인).
3. **맨 아래일 때만 자동 스크롤 따라가기**:
   - `ListView`의 `scrolled` 콜백에서 `root.at-bottom = history-list.content-y <= min(0px, visible-height - content-height) + 24px`로 추적하고, 새 항목 추가 전 `at-bottom`이 참일 때만 `Timer::single_shot`으로 `scroll-to-bottom()` 호출(유휴 시 반복 타이머 0개).
   - 자동 검증 로그: 위로 스크롤(`y=-4931.8`, `at_bottom=false`) 상태에서 항목 추가 후 `y_after=-4931.8`로 변동 0.0px(`autofollow_step2_stayed_up=true`), 맨 아래 복귀 후 추가 시 새 바닥(`y_now=-23816.2`, `bottom_y=-23816.2`)으로 추종(`autofollow_step3_followed=true`).
   - 참고 사항: 가상화 `ListView`는 미방문 구간의 높이를 추정치로 계산하므로, 처음 점프한 위치에서 첫 레이아웃 패스 1회 동안 실제 줄바꿈 높이가 반영되며 `content-y`가 미세 보정된다(이후 추가 시에는 움직이지 않음).
4. **다른 스레드에서 UI 갱신 방법**: `slint::invoke_from_event_loop` + `Weak<MainWindow>` 사용. 호출 스레드를 막지 않고 Slint 이벤트 루프 큐에 클로저를 넣는다(계획서 C-RT-4와 부합). 백그라운드 스레드에서 20Hz로 279회 `VecModel::set_row_data` 및 비용 문자열 갱신 검증 완료.
5. **경계 끌기 구현 방법**: 상·하단 패널 사이 6px 분할 `Rectangle`에 `TouchArea { mouse-cursor: row-resize; }`를 배치하고 `moved` 핸들러에서 `dy = self.mouse-y - self.pressed-y` 증분을 `root.top-height + dy`에 더해 `min-top`(80px)~`usable-height - min-bottom`(150px)로 clamp한 뒤 `root.split-ratio`를 갱신한다. (루트 `VerticalLayout`에는 `x: 0px; y: 0px;`를 지정해 Slint 1.19의 레이아웃 바인딩 루프 경고를 제거함.) *실마우스 드래그 동작은 미검증.*
6. **Slint 라이선스 조건(개인용, 배포 없음)**:
   - 크레이트 메타데이터(`slint 1.19.1` `Cargo.toml`): `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0`.
   - 동봉 라이선스 전문(`LICENSES/LicenseRef-Slint-Royalty-free-2.0.md`) 확인 결과:
     - **GPL-3.0-only**: 개인 PC에서 배포(convey) 없이 단독 사용·수정할 때는 소스 공개 의무가 발생하지 않음.
     - **LicenseRef-Slint-Royalty-free-2.0**: 제1조에서 일반 PC용 Desktop Application의 무상 사용·수정·실행을 허가하며, 제2조의 저작자 표시(`AboutSlint` 위젯 또는 다운로드 페이지 배지) 조건은 배포("distribute the Software as part of an Application") 시 적용됨. 제3조는 임베디드 시스템 사용 금지와 Slint 소스 내 라이선스 고지 유지 의무.
   - 결론: **개인 PC 전용·미배포 용도에는 비용·표시·공개 부담 없음**(향후 배포하게 되면 GPLv3 준수 또는 `AboutSlint` 표시 필요).

---

## 4. 계약에서 벗어난 점, 임시 우회

- 없음. 계획서 12장의 재배정에 따라 `probes/g-ui/`에 독립 workspace로 구현했고, 루트 파일 및 타 작업자 경로를 건드리지 않았음.
- WorkBite Task ID가 없어(D3) worktree 내 `probes/g-ui/target/`를 빌드 출력 경로로 사용함.

---

## 5. 열린 질문

- 없음. G-UI 게이트를 큰 여유로 통과(35.59 MiB ≤ 60 MiB)했으므로, W0의 `rtt-core` 준비 완료(`core-ready`) 통보를 받으면 단계 2(`crates/rtt-ui`) 구현을 시작할 준비가 되어 있음.
- 참고 제안(W0 `[workspace.dependencies]` 구성 시): `slint`는 `default-features = false, features = ["std", "backend-winit", "renderer-software", "compat-1-18"]`, `slint-build`는 `default-features = false, features = ["compat-1-18"]` 조합으로 두면 불필요한 OpenGL/FemtoVG/AccessKit 의존성과 메모리를 피할 수 있음.
