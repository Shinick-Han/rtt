# `rtt-tui`

RTT의 터미널 실행 파일(`rtt-tui.exe`)이다. 창 버전(`rtt.exe`)과 같은 엔진(`rtt-runtime`, `rtt-uicommon`, `rtt-captions`, `rtt-llm`, `rtt-pipeline`, `rtt-store`)을 공유하고, 화면만 `ratatui` 터미널 인터페이스로 대체한다.

## 실행 방법

### 실제 실행

터미널(Windows Terminal, PowerShell, cmd 등)에서 실행한다.

```powershell
cargo run -p rtt-tui --release -- --theme auto
```

- `--theme auto|dark|light|plain` (기본 `auto`):
  - `auto`: 화면 모드에 들어가기 전 OSC 11로 터미널 배경 밝기를 1회(최대 200ms) 질의해 `dark` 또는 `light`를 고르고, 응답이 없으면 `plain`으로 폴백한다.
  - `dark` / `light`: 배경색을 칠하지 않고 회색 단계(`Color::Rgb`, `DIM` 미사용)로 위계를 표현하며 오류 문구에만 빨강을 쓴다.
  - `plain`: 터미널 기본 전경·배경색에 `BOLD`/`DIM`과 오류 ANSI 빨강만 사용한다.
  - `NO_COLOR` 환경변수가 비어 있지 않게 설정되어 있으면 `--theme` 인자와 무관하게 항상 `plain`으로 동작한다.
- 창 버전(`rtt.exe`)과 같은 단일 실행 잠금(`Local\RTT_SingleInstance_Mutex_v1`)을 공유한다. 이미 RTT가 실행 중이면 터미널 화면에 들어가지 않고 stderr에 `RTT가 이미 실행 중입니다.`를 출력한 뒤 종료 코드 1로 종료한다.
- 표준 출력이 터미널(TTY)이 아닌 경우(파이프·리다이렉션) 화면에 들어가지 않고 한 줄 오류를 출력한 뒤 종료 코드 1로 종료한다.
- 데이터 폴더(`%LOCALAPPDATA%\RTT` 또는 `RTT_DATA_DIR`), `config.json`, `usage.json`, `history\YYYY-MM-DD.jsonl`, `rtt.log`, `OPENAI_API_KEY` 규칙은 창 버전과 같다.

### 오프라인 시연 예제 (`tui-demo`)

라이브 캡션·네트워크·데이터 폴더 없이 합성 문장으로 화면 동작을 확인한다.

```powershell
cargo run -p rtt-tui --example tui-demo
```

자동 종료 시간(밀리초)을 주면 지정 시간 후 정상 종료한다:

```powershell
cargo run -p rtt-tui --release --example tui-demo -- --exit-after-ms 60000
```

## 키 조작

| 키 | 동작 |
|---|---|
| `Enter`, `Space`, `r`, `R`, `ㄱ` | 마지막 문장에 대한 답변 추천 요청 (생성 중에는 무시) |
| 전역 단축키 (`config.hotkey`, 기본 `ctrl+alt+r`) | 위와 동일. 등록 실패 시 안내 줄에 `단축키 등록 실패` 표시 |
| `1`, `2`, `3` | 답변이 열려 있을 때 해당 영어 답변을 클립보드에 복사하고 1초간 `복사됨` 표시 |
| `Esc` | 답변 영역 닫기 (답변이 열려 있고 생성 중이 아닐 때) |
| `↑`, `↓`, `PgUp`, `PgDn` | 기록 영역 스크롤 (위로 올리면 자동 따라가기 일시 중지) |
| `End` | 기록 맨 아래(최신)로 이동하고 자동 따라가기 다시 켜기 |
| `q`, `Q`, `ㅂ`, `Ctrl+C` | 종료 |

한글 입력 상태에서는 `r`·`q`가 조합 중으로 잡혀 한 번에 전달되지 않을 수 있다. `Enter`와 `Ctrl+C`는 항상 동작한다(`Space`, 숫자 `1`~`3`, `Esc`, 방향키도 입력기 조합을 타지 않는다).

마우스 캡처는 켜지 않으므로 터미널 고유의 드래그 선택·복사를 그대로 사용할 수 있다.

## 창 버전(`rtt`)과 다른 점

- **화면 도구**: Slint 창 대신 `ratatui` 터미널 대체 화면을 사용한다. `always_on_top`과 `window.json`은 사용하지 않는다.
- **시각 표현과 여백**: 배경색을 칠하지 않고 5개 역할(`primary`, `body`, `muted`, `rule`, `danger`) 기반 테마(`dark`/`light`/`plain`)로 회색 단계 위계를 만든다. 테두리·상자·이모지·아이콘·제목 장식을 쓰지 않고 답변 영역 위 가로줄(`─`) 한 줄만 표시하며, 화면 좌우 1칸씩 여백을 둔다(오른쪽 1칸은 기록 스크롤바 자리).
- **단일 실행 충돌 처리**: 창 버전은 기존 창을 앞으로 가져오고 종료 코드 0으로 끝나지만, `rtt-tui`는 stderr에 `RTT가 이미 실행 중입니다.`를 쓰고 종료 코드 1로 끝난다.
- **답변 생성 중 표시**: 버튼이 없으므로 하단 오른쪽 키 안내 자리에 1칸 점자 스피너(`BRAILLE_SIX`, `muted`)와 함께 `추천 중 · q 종료`를 표시한다. 생성 중일 때만 약 100ms 간격으로 스피너를 갱신하며, 평상시에는 주기적 다시 그리기를 하지 않는다.
- **기록 영역 스크롤바**: 기록 영역 오른쪽 1칸을 항상 비워 두어(글 줄바꿈 폭 = 전체 폭 - 2) 스크롤 시 재줄바꿈이 생기지 않게 한다. 위로 올려 자동 따라가기가 꺼졌고 내용이 화면보다 길 때만 세로선 thumb(`│`, `rule`)를 표시하고, `End`로 따라가기에 복귀하면 사라진다.
- **현재 문장 렌더러 분리**: 최신 문장 그리기는 `CurrentSentenceRenderer` trait(`BoldCurrentRenderer` 기본 구현)으로 분리되어 있어, 배치·스크롤 코드를 바꾸지 않고 다른 렌더러로 교체할 수 있다.
