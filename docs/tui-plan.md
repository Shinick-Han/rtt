# RTT 터미널 앱(`rtt-tui`) 구현 계획서

- 작성: 2026-11-25, 오케스트레이터
- 기준 커밋: `main` = `fee7f4f`
- 이 문서는 W6 작업의 구속력 있는 명세다. `docs/implementation-plan.md`의 5장(공통 계약)은 그대로 적용하고, 이 문서가 달리 정한 것만 이 문서가 우선한다.

## 1. 목표와 범위

### 1.1 한 줄 목표

지금의 창 버전(`rtt.exe`)과 같은 기능을 터미널 안에서 쓰는 두 번째 실행 파일 `rtt-tui.exe`를 만든다. 엔진(자막·번역·답변·비용·저장)은 한 벌을 공유하고, 화면만 따로 둔다.

### 1.2 범위 안

1. 공용 코드 분리: 창 도구(Slint)와 무관한 표시·입력 보조 코드를 새 crate로 옮긴다.
2. 조립부 분리: 엔진 조립 코드에서 창 의존을 떼어, 창 없이도 쓸 수 있는 crate로 만든다.
3. 터미널 화면: 자막·번역 기록, 현재 문장 강조, 답변 추천, 비용, 상태·알림 표시, 키 입력.
4. 창 버전과 같은 단일 실행 잠금 공유.

### 1.3 범위 밖 (이번에 만들지 않는다)

- 녹음, 재생, 세션 저장, 녹음 전용 모드, 내보내기 명령.
- 글자 크기 키우기(터미널 두 배 크기 줄, 그림으로 그려 넣기, 칸 나누기). 단, 3.4의 갈아 끼울 자리는 만든다.
- 마우스 조작, 설정 화면, 테마 전환.
- 창 버전의 화면 동작 변경. `crates/rtt-ui/ui/main.slint`는 한 글자도 바꾸지 않는다.
- `rtt-core`, `rtt-captions`, `rtt-llm`, `rtt-pipeline`, `rtt-store`, `rtt-testkit`의 변경. 필요하면 C-CCR로 요청한다.

## 2. 구조

### 2.1 작업 후 crate 구성

| crate | 내용 | Slint 의존 |
|---|---|---|
| `rtt-uicommon` (신규) | `format`, `history`, `hotkey`, `clipboard` 모듈 | 없음 |
| `rtt-runtime` (신규) | 엔진 조립(`AssembledRuntime`, `AssemblyConfig`), `logging`, `panic_guard`, `runtime`, `single_instance`, `startup`, `resolve_data_dir` | 없음 |
| `rtt-ui` | Slint 창. `rtt-uicommon`을 쓴다 | 있음 |
| `rtt-app` | 창 실행 파일 `rtt`. `run_desktop_app`과 `main.rs`만 남는다 | 있음 |
| `rtt-tui` (신규) | 터미널 실행 파일 `rtt-tui` | 없음 |

### 2.2 옮기는 규칙 (S1)

1. `crates/rtt-ui/src/format.rs`, `history.rs`, `hotkey.rs`와 `chrome.rs`의 `copy_text_to_clipboard`(및 그것만 쓰는 보조 함수)를 `rtt-uicommon`으로 옮긴다. 로직·문구·공개 이름은 바꾸지 않는다. 딸린 단위 테스트도 같이 옮긴다.
2. `rtt-ui`는 옮긴 것을 `rtt-uicommon`에서 가져다 쓴다. `rtt-ui`의 공개 API(`create_ui`, `UiOptions`, `UiError`, `UiApp`, `SlintUiSink`, `request_quit`)는 그대로 둔다.
3. `crates/rtt-app/src`의 `logging.rs`, `panic_guard.rs`, `runtime.rs`, `single_instance.rs`, `startup.rs`, `lib.rs`의 `resolve_data_dir*`, 그리고 `assembly.rs`에서 `run_desktop_app`과 `AppError`를 뺀 나머지를 `rtt-runtime`으로 옮긴다. 딸린 테스트도 같이 옮긴다.
4. `rtt-app`은 `rtt-runtime`의 모듈을 같은 경로로 다시 내보낸다(`rtt_app::logging`, `rtt_app::single_instance`, `rtt_app::resolve_data_dir` 등). `crates/rtt-app/src/main.rs`는 고치지 않아도 빌드되어야 한다.
5. `run_desktop_app`의 앞부분(설정 읽기, `OpenAiClient` 생성, key 유무 판단, `AssemblyConfig` 구성)은 창과 무관하다. 이 부분을 `rtt-runtime`의 공개 함수로 빼서 `rtt-app`과 `rtt-tui`가 같은 코드를 쓴다. 조립 로직을 두 군데에 복사하지 않는다. 함수 모양은 작업자가 정하고 보고서에 적는다.
6. 시작 순서(파이프라인 → 자막 스레드)와 종료 순서(중지 요청 → 자막 스레드 join → 파이프라인 join)는 바꾸지 않는다.
7. `unsafe` 허용 범위(C-RT 6)에 `rtt-uicommon`의 `hotkey`, `clipboard` 모듈과 `rtt-runtime`의 `single_instance` 모듈을 더한다. 옮긴 코드 그대로일 때만이다. `rtt-tui`에는 `unsafe`를 쓰지 않는다.

### 2.3 의존성

루트 `[workspace.dependencies]`에 아래만 더한다. 그 밖의 새 의존성은 C-CCR로 요청한다.

- `ratatui = "0.30.2"` (crossterm은 `ratatui::crossterm` 재수출을 쓴다. crossterm을 따로 더하지 않는다. 재수출로 안 되는 것이 있으면 보고한다)
- `terminal-colorsaurus = "1.0.3"` (시작 시 1회 OSC 11 터미널 배경 밝기 감지, 최대 200ms)
- `throbber-widgets-tui = "0.11.1"` (답변 생성 중 한 칸 점자 스피너)
- `unicode-width = "0.2"` (줄바꿈 폭 계산에 필요할 때만)
- 내부 crate: `rtt-uicommon`, `rtt-runtime`, `rtt-tui`

async 런타임은 넣지 않는다(C-RT 1).

## 3. 터미널 화면 명세

### 3.1 화면 구성 (위에서 아래로)

화면 전체에 왼쪽 1칸(`x=0`)과 오른쪽 1칸(`x=W-1`) 여백을 둔다(실제 글·가로줄·하단 줄 사용 폭 = `전체 폭 - 2`, `x=1..W-2`).

1. **기록 영역**: 남는 높이 전부. 오래된 것이 위, 최신이 아래. 항목마다 한국어 번역이 위, 영어 원문이 아래, 항목 사이에 빈 줄 하나. 글은 `x=1..W-2` 폭으로 접고, 맨 오른쪽 1칸(`x=W-1`)은 스크롤바 자리로 상시 비워 두어 스크롤 시 재줄바꿈이 생기지 않게 한다. 자동 따라가기가 꺼져 있고 전체 줄 수가 보이는 높이보다 클 때만 `ratatui::widgets::Scrollbar`로 세로 스크롤바 thumb(`│`, `rule` 역할)를 기록 영역 높이 안에서만 그린다(track·화살표 없음).
2. **답변 영역**: 답변이 열려 있을 때만. 위에 가로줄 한 줄(`x=1..W-2`, `rule` 역할), 그 아래 답변 줄들(`x=1..W-2`).
3. **안내 줄**: 자막 연결 상태, 알림, 오류, 상태 문구가 있을 때만(`x=1..W-2`). 상자·아이콘 없이 글자만.
4. **빈 줄**: 전체 높이가 8줄 이상일 때 하단 줄 바로 위에 아무것도 그리지 않는 빈 줄 1줄을 둔다(높이 7줄 이하에서는 생략).
5. **하단 줄**: `x=1..W-2` 안쪽에 왼쪽 `오늘 $0.05`(`muted`), 오른쪽 키 안내 `Enter 답변 · q 종료`(답변 열림 시 `1-3 복사 · Enter 다시 · Esc 닫기`, 답변 생성 중이면 점자 스피너 한 칸 + `추천 중 · q 종료`). 키 안내 오른쪽 끝이 스크롤바 칸 바로 왼쪽(`x=W-2`)에 맞는다. 폭이 좁으면 키 안내부터 줄이고 비용은 남긴다.

표시 문구와 상태 해석은 `rtt-uicommon::format`의 함수와 상수를 쓴다. 문구를 `rtt-tui`에 다시 적지 않는다. 알림·답변 닫기 등 화면 동작은 `crates/rtt-ui/src/lib.rs`의 `apply_updates`, `apply_reply`와 같게 하고, 일부러 다르게 한 것은 보고서에 표로 적는다.

### 3.2 글자 표현과 테마

화면 코드는 스타일을 직접 만들지 않고 역할(role) 기반 테마(`src/theme.rs`)를 통해서만 얻는다. 어떤 테마에서도 배경색은 칠하지 않으며, 색상(hue)은 오류(`danger`) 하나만 쓴다. 테두리, 상자, 이모지, 아이콘, 배경색 칠하기, 제목 장식을 쓰지 않는다(가로줄은 답변 영역 위 한 줄만 허용).

**역할과 쓰이는 곳**
- `primary`: 현재 문장(가장 최신 항목)의 한국어(`Done`·`Pending`, `BOLD` 포함), 답변 영어 문장(굵게 없음).
- `body`: 지난 항목의 한국어(`Done`), 하단 줄 키 안내의 키 이름(`Enter`, `q`, `1-3`, `Esc`).
- `muted`: 모든 영어 원문(현재·지난), 답변 한국어, 답변 번호(`1` `2` `3`), `복사됨`, 지난 항목의 `Pending` 번역, `번역 실패`(현재·지난), 비용(`오늘 $0.05`), 키 안내의 설명과 가운뎃점(`·`), 오류가 아닌 안내 줄, 스피너(`BRAILLE_SIX`, 1칸)와 `추천 중`.
- `rule`: 답변 영역 위 가로줄(`─`), 스크롤바 thumb(`│`).
- `danger`: 오류 안내 줄.

**팔레트 3종**

| 역할 | `dark` (`Rgb`, `DIM` 없음) | `light` (`Rgb`, `DIM` 없음) | `plain` (터미널 기본 전경·배경색) |
|---|---|---|---|
| `primary` | `#ffffff` (+ `BOLD`) | `#000000` (+ `BOLD`) | 기본 전경 (+ `BOLD`; 답변 영어는 굵게 없음) |
| `body` | `#c8c8c8` | `#3c3c3c` | 기본 전경 |
| `muted` | `#8c8c8c` | `#707070` | 기본 전경 + `DIM` |
| `rule` | `#555555` | `#c4c4c4` | 기본 전경 + `DIM` |
| `danger` | `#f14c4c` | `#c62828` | ANSI red |

- 번역 대기(`Pending`)인데 번역 글이 없으면 한국어 줄을 생략한다.
- 실행 인자 `--theme auto|dark|light|plain`(기본 `auto`). `NO_COLOR` 환경변수가 비어 있지 않게 설정되어 있으면 인자와 무관하게 `plain`을 쓴다. `auto`는 화면 모드 진입 전 OSC 11 배경색을 1회(최대 200ms) 질의해 밝기로 `dark`/`light`를 고르고, 실패하면 `plain`으로 폴백한다.

### 3.3 줄바꿈과 스크롤

- 한글(2칸 폭)과 영어가 섞인 문장을 여백 안쪽 폭(`전체 폭 - 2`)에 맞춰 접는다. 어떤 줄도 폭을 넘지 않고, 글자가 빠지지 않는다. 공백 없는 긴 토큰은 폭에서 자른다.
- 기본은 최신 항목이 항상 아래에 보이는 따라가기 상태다.
- `PgUp`/`PgDn`, `↑`/`↓`로 위로 올리면 따라가기를 멈춘다. 그 동안 새 항목이 와도 보는 위치가 움직이지 않는다. `End`로 최신으로 돌아가 따라가기를 다시 켠다.
- 창 크기 변경(Resize)에 즉시 다시 접는다.
- 기록은 `rtt-uicommon::history::HistoryIndex`의 상한(2,000개)을 그대로 쓴다.

### 3.4 현재 문장 그리기의 갈아 끼울 자리

현재 문장을 그리는 부분을 기록 영역의 나머지와 분리한다. 입력은 `(한국어, 영어, 상태, 폭, 테마)`이고 출력은 필요한 줄 수와 그리기다. 폭은 여백을 제외한 내부 폭(`전체 폭 - 2`)을 넘긴다. 지금은 "굵게" 한 가지만 구현한다. 나중에 다른 방식(두 배 크기 줄, 그림)을 더할 때 배치·스크롤 코드를 고치지 않아도 되게 하는 것이 요구 사항이다. 다른 방식은 구현하지 않는다.

### 3.5 키

| 키 | 동작 |
|---|---|
| `Enter`, `Space`, `r`, `R`, `ㄱ` | 답변 추천 요청(`UiCommand::RequestReply`). 생성 중에는 무시 |
| 전역 단축키(`config.hotkey`, 기본 `ctrl+alt+r`) | 위와 같다. `rtt-uicommon::hotkey::HotkeyHandle`을 쓴다. 등록 실패 시 상태 문구로 알린다 |
| `1` `2` `3` | 해당 답변의 영어 문장을 클립보드에 복사하고, 그 줄 끝에 `복사됨`을 1초간 보인다 |
| `Esc` | 답변 영역 닫기(열려 있고 생성 중이 아닐 때) |
| `PgUp` `PgDn` `↑` `↓` `End` | 3.3 |
| `q`, `Q`, `ㅂ`, `Ctrl+C` | 종료(`UiCommand::Quit`) |

`ㄱ`, `ㅂ`은 한글 입력 상태에서 `r`, `q`를 눌렀을 때를 위한 것이다. 한글 조합 중에 키가 실제로 어떻게 들어오는지는 확인되지 않았다. 확인한 만큼만 보고서에 적는다.

마우스 캡처를 켜지 않는다. 터미널 고유의 글자 선택·복사가 그대로 되어야 한다.

### 3.6 실행 모델

- `UiSink` 구현은 채널에 넣고 바로 돌아온다(C-RT 4).
- 주 스레드 루프 하나가 키 입력과 `UiUpdate`를 처리한다. 상태가 바뀌었거나 크기가 바뀌었거나 타이머(복사됨 1초, 또는 답변 생성 중 약 100ms 스피너 프레임)가 끝났을 때만 다시 그린다. 답변 생성 중이 아닐 때는 주기적 다시 그리기가 0회다.
- `UiUpdate`를 받은 뒤 100ms 안에 화면에 반영한다.
- 종료: `q`/`Ctrl+C` 후 3초 안에 엔진을 순서대로 내리고 끝난다.
- 터미널 상태 복구: 정상 종료, 오류 반환, panic 어느 경우에도 raw mode 해제, 대체 화면 나가기, 커서 표시를 한다. 복구는 Drop 가드와 panic hook으로 보장한다.
- 터미널 화면이 떠 있는 동안 stdout/stderr에 로그를 쓰지 않는다. 로그는 창 버전과 같은 `rtt.log` 파일로만 간다. 자막 글은 info 이하 로그에 쓰지 않는다(C-SEC 4).
- 터미널 제목을 `RTT`로 설정한다.

### 3.7 시작과 단일 실행

- 데이터 폴더, 설정, key 처리, 자막 소스(`LiveCaptionsSource::from_config`)는 창 버전과 같다.
- 창 버전과 같은 잠금 이름(`single_instance::DEFAULT_MUTEX_NAME`)을 쓴다. 이미 실행 중이면 터미널 화면에 들어가지 않고 stderr에 `RTT가 이미 실행 중입니다.` 한 줄을 쓰고 종료 코드 1로 끝난다.
- 설정의 `always_on_top`과 `window.json`은 쓰지 않는다.
- stdout이 터미널이 아니면(파이프 등) 화면에 들어가지 않고 한 줄 오류를 내고 종료 코드 1로 끝난다.

### 3.8 시연용 예제

`cargo run -p rtt-tui --example tui-demo`: 라이브 캡션, 네트워크, 데이터 폴더 없이 합성 문장으로 화면을 움직인다. 문장이 열리고, 중간 번역이 오고, 닫히고, 번역 실패가 한 번 있고, `r`을 누르면 가짜 답변 3개가 온다. 문장은 직접 지어낸 것만 쓴다(C-SEC 5).

## 4. 단계와 인수 기준

### S1. 분리 (2.2)

| # | 기준 | 확인 방법 |
|---|---|---|
| S1-1 | `scripts\check.ps1` 통과 | 마지막 출력 |
| S1-2 | 테스트 수가 줄지 않는다(기준: 138 passed, 3 ignored) | crate별 통과 수 표 |
| S1-3 | `rtt-uicommon`, `rtt-runtime`에 Slint가 없다 | `cargo tree -p rtt-runtime -e normal`, `cargo tree -p rtt-uicommon -e normal`에 `slint`, `winit` 없음 |
| S1-4 | 창 버전이 그대로다 | `git diff main -- crates/rtt-ui/ui` 비어 있음, `crates/rtt-app/src/main.rs` 변경 없음, `cargo build -p rtt-app --release` 성공 |
| S1-5 | 옮긴 코드의 로직·문구가 그대로다 | 옮긴 파일별로 이동 외 변경 줄을 보고서에 나열(없으면 "없음") |

S1이 끝나면 `reports/W6-s1-extract.md`를 쓰고 `progress` 보고를 보낸 뒤, 답을 기다리지 않고 S2로 넘어간다. S1 기준 중 통과 못 한 것이 있으면 넘어가지 말고 `question` 보고를 보낸다.

### S2. 터미널 화면 (3장)

| # | 기준 | 확인 방법 |
|---|---|---|
| S2-1 | `scripts\check.ps1` 통과 | 마지막 출력 |
| S2-2 | `rtt-tui`에 Slint가 없다 | `cargo tree -p rtt-tui -e normal`에 `slint`, `winit` 없음 |
| S2-3 | 화면 그리기 자동 테스트(`ratatui`의 `TestBackend`): 빈 상태, 항목 상태 4종(Open, Translating+중간 번역, Done, Failed), 현재 문장 강조, 자막 상태 3종, 알림, 답변 상태 5종(Idle, Generating, Structured, Raw, Failed), 복사됨 표시, 폭 40·80·120, 높이 10·30 | 테스트 이름 목록 |
| S2-4 | 줄바꿈 테스트: 한글만, 영어만, 섞임, 공백 없는 긴 토큰, 폭 1~3의 극단. 폭 초과 0건, 글자 손실 0건 | 테스트 이름 |
| S2-5 | 상태 전이 테스트: `UiUpdate` 6종 적용, 키 입력별 동작(3.5 전부), 따라가기 켜짐/꺼짐, 2,000개 상한 | 테스트 이름 |
| S2-6 | 통합 테스트: `rtt-testkit`의 `ReplaySource`와 가짜 번역기를 `AssembledRuntime`에 묶고 터미널 화면 상태로 받아, 마지막 화면에 기대한 문장·번역이 있다. 네트워크·라이브 캡션·실제 터미널 없이 돈다 | 테스트 이름 |
| S2-7 | 터미널 복구: 가드 Drop과 panic 경로 테스트. 실제 콘솔에서의 확인은 아래 제한 안에서 | 테스트 이름과 수동 확인 결과 |
| S2-8 | 자원: release 빌드의 `demo` 예제를 실제 콘솔에서 60초 돌린 뒤 Working Set, Private Bytes, 평균 CPU(한 코어 대비 %)를 잰다. 목표는 Working Set 20MB 이하, 평균 CPU 1% 이하. 못 미치면 원인을 적는다 | 숫자와 측정 방법 |
| S2-9 | 런타임 경로에 `unwrap`, `expect`, `panic!` 0건, `rtt-tui`에 `unsafe` 0건 | 검색 결과 |
| S2-10 | `crates/rtt-tui/README.md`: 실행 방법, 키, 창 버전과 다른 점 | 파일 |

끝나면 `reports/W6-s2-tui.md`를 쓰고 `completed` 보고를 보낸다.

### 실제 콘솔을 띄우는 확인의 제한

- 새 콘솔 창은 최대 3번, 한 번에 60초 이내로 띄우고, 끝나면 닫는다. 가능하면 최소화 상태로 띄운다.
- `demo` 예제만 띄운다. 실제 `rtt-tui`(라이브 캡션·OpenAI에 붙는 것)는 띄우지 않는다. 사용자가 `rtt.exe`를 쓰고 있다.
- 실제 OpenAI 호출은 0회다.

## 5. 이 작업에서 COMMON.md와 달라지는 점

- 작업자 번호는 W6, 브랜치는 `rtt/w6-tui`, worktree는 `C:\Users\user\source\RTT\.worktrees\w6`.
- 저장소에는 이제 원격(`origin`)이 있다. push하지 않는다.
- W6의 소유 경로: `crates/rtt-uicommon`, `crates/rtt-runtime`, `crates/rtt-tui`, `reports/W6-*.md`.
- W6가 2.2의 이동에 필요한 만큼만 고쳐도 되는 경로: `crates/rtt-ui/src`, `crates/rtt-ui/Cargo.toml`, `crates/rtt-app`, 루트 `Cargo.toml`의 `[workspace.dependencies]`, `Cargo.lock`.
- `rtt_helper.py`와 LiveCaptions Translator는 이미 없다. COMMON.md의 그 항목들은 해당 없다.
- 사용자가 실행 중인 `rtt.exe`와 `LiveCaptions.exe`를 종료하거나 건드리지 않는다. `C:\Users\user\Tools\rtt`에 아무것도 쓰지 않는다.
- 빌드 출력은 worktree의 기본 `target/`를 쓴다(WorkBite Task ID 없음).
