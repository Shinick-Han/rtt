# RTT

Windows 라이브 캡션의 음성을 터미널에서 실시간으로 받아 적고, 번역하고, 답변을 추천하는 도구입니다.

## 필요한 것

- Windows 11 22H2 이상 (라이브 캡션 기능 포함; 라이브 캡션이 없는 환경에서는 녹음과 재생만 사용할 수 있습니다)
- Node.js 18 이상 (설치와 업데이트에만 쓰이며, `rtt`를 실행할 때는 `rtt.exe`가 바로 실행됩니다)
- 지원하는 LLM API 키 (선택: 키 없이도 받아 적기와 녹음·재생은 사용할 수 있습니다)

## 처음 쓰는 법

1. 전역 패키지를 설치합니다.

```powershell
npm i -g @bitefoundry/rtt
```

2. 터미널에서 `rtt`를 실행합니다.

```powershell
rtt
```

3. 라이브 캡션을 처음 쓰는 Windows 계정이면 화면에 라이브 캡션 창이 열립니다. 창에서 동의하고 음성 인식 파일 다운로드가 끝나면 자동으로 다음 단계로 이어집니다.
4. API 키 입력 화면이 나오면 보유한 API 키를 붙여 넣고 `Enter`를 누릅니다. 키 접두사로 공급자를 자동으로 판별하고 사용 가능한 대화 모델 목록을 불러옵니다.
5. 목록에서 번역에 쓸 모델을 고르고 `Enter`를 누르면 짧은 시험 호출 뒤 저장되고 실시간 화면으로 들어갑니다. 키 없이 시작하려면 `Esc`를 누릅니다.

버전 확인:

```powershell
rtt --version
```

## 업데이트

실행 중인 `rtt`가 있으면 먼저 닫은 뒤 업데이트하세요(실행 중인 `rtt.exe`는 Windows가 잠급니다).

```powershell
npm update -g @bitefoundry/rtt
```

## 지원 공급자

모든 대화 호출은 OpenAI 호환 Chat Completions 형식으로 동작합니다.

| 공급자 | 코드 | 키 접두사 | 키 발급 페이지 |
|---|---|---|---|
| OpenAI | `openai` | `sk-` | https://platform.openai.com/api-keys |
| Google Gemini | `gemini` | `AIza` | https://aistudio.google.com/apikey |
| Anthropic | `anthropic` | `sk-ant-` | https://platform.claude.com/settings/keys |
| OpenRouter | `openrouter` | `sk-or-` | https://openrouter.ai/keys |
| Groq | `groq` | `gsk_` | https://console.groq.com/keys |
| NVIDIA | `nvidia` | `nvapi-` | https://build.nvidia.com |
| 직접 입력 | `custom` | - | OpenAI 호환 `https://` 주소 직접 입력 |

## 주요 키

| 키 | 동작 |
|---|---|
| `Tab` | 탭 전환 (실시간, 세션, 재생, 설정) |
| `Enter` / `Space` / `r` | 최근 문장에 대한 답변 추천 요청 |
| `Ctrl+Alt+R` | 전역 단축키로 답변 추천 요청 (`config.json`의 `hotkey`로 변경 가능) |
| `1`, `2`, `3` | 추천 답변 복사 |
| `F2` | 녹음 시작/중지 |
| `F3` | 동작 모드 전환 (번역 / 받아 적기 / 녹음만) |
| `F9` | 마이크 모드 전환 (끔 / 녹음 / 받아 적기) |
| `F10` | 듣는 언어 및 번역 언어 선택 |
| `Ctrl+L` | 실시간 화면 비우기 |
| `↑` / `↓` / `PgUp` / `PgDn` / `End` | 기록 스크롤 및 최신 위치로 복귀 |
| `q` / `Ctrl+C` | 종료 |

## 데이터가 저장되는 곳

- 설정, 일별 사용량, 자막 기록, 로그: `%LOCALAPPDATA%\RTT` (`config.json`, `tui.json`, `usage.json`, `history\`, `rtt.log`)
- 녹음 세션과 오디오·전사 파일: `문서\RTT` (설정으로 변경 가능)
- API 키: Windows 자격 증명 관리자 일반 자격 증명 `RTT/api-key` (`config.json`이나 로그에 키를 저장하지 않습니다)

## 지우는 법

1. `rtt`를 실행해 설정 탭의 키 줄에서 `Del`을 두 번 눌러 Windows 자격 증명 관리자에 저장된 키를 지웁니다.
2. 패키지를 제거합니다.

```powershell
npm uninstall -g @bitefoundry/rtt
```

필요하면 `%LOCALAPPDATA%\RTT`와 `문서\RTT` 폴더도 직접 삭제합니다.
