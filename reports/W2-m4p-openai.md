[W2] M4-P OpenAI Realtime Transcription 프로브 구현·오프라인 검증 완료 commit=5fda265

Core: estimated 75, actual 138. Added: code 180 lines, tests 79 lines.

코어는 `probe-openai/src/main.rs:22`부터 `run` 끝(165행)까지의 CLI·프로토콜·송수신 코드에서 빈 줄과 주석을 제외해 셌다. 추가 행은 Git diff 기준이며 테스트에는 모듈 선언 2행이 포함된다. 의존성 선언은 별도 3행이다. 포맷 후 운영 Rust 코드는 파일 앞부분 180행으로 225행 한도 이내다.

## 구현 및 검증

배정 항목 2.1–2.4 완료. 매니페스트를 24 kHz 모노 PCM으로 읽어 100 ms마다 전송하고, 항목별 부분 전사와 확정 전사를 공통 평가기에 전달한다. 마지막 청크 직후 한 번 커밋하고, 후속 서버 이벤트를 받을 때마다 3초 대기 시간을 갱신한다.

| `probes/stt-bench`에서 실행한 검사 | 결과 |
|---|---|
| `cargo fmt --check` | exit 0 |
| `cargo clippy -p probe-openai --all-targets -- -D warnings` | exit 0 |
| `cargo test -p probe-openai` | exit 0, 4 passed |
| `cargo build --release -p probe-openai` | exit 0, Cargo release fingerprint에서 `target-feature=+crt-static` 확인 |
| `pwsh -NoProfile -ExecutionPolicy Bypass -File ..\..\scripts\check-imports.ps1 target\release\probe-openai.exe` | exit 0, 동적 VC++ CRT import 0개 |

산출물 `probes/stt-bench/target/release/probe-openai.exe`의 파일 길이는 2,370,560 bytes (2.2607421875 MiB)다. 전체 PE import는 `ADVAPI32.dll`, `api-ms-win-core-synch-l1-2-0.dll`, `bcrypt.dll`, `bcryptprimitives.dll`, `crypt32.dll`, `kernel32.dll`, `ntdll.dll`, `WS2_32.dll`이다.

순수 테스트로 두 VAD 설정, 용어 유무, PCM 바이트 순서, 교차 수신한 항목의 누적·정리, 언어 필드, 빈 전사와 서버 오류를 확인했다. 릴리스 실행 파일에서 키 누락 시 지정 문구 한 줄과 exit 1을 확인했다. 오프라인 경로 오류에 넣은 합성 문자열도 진단 출력에서 가려졌다.

## Added guards

| 검사 | 발생 조건 | 결과 |
|---|---|---|
| 키·CLI 입력 | 키 누락·공백, 필수 인자 누락, 잘못된 옵션·VAD | 필요한 변수명 또는 사용법 출력 후 exit 1 |
| 파일·서버 입력 | 읽기 실패, 잘못된 이벤트 필드, 서버 또는 개별 전사 오류 | 원인 출력 후 exit 1. 오류에 포함된 키 값은 가림 |
| 소켓 쓰기와 종료 | 송신 버퍼가 찼거나 커밋 전에 서버가 연결 종료 | 버퍼가 비면 이어서 전송. 조기 종료 시 오류로 종료 |

## Left out

- 실서비스 연결과 한·영 음성의 지연·인식률 실측은 병합 후 오케스트레이터가 수행한다.
- CLI 출력은 공통 Markdown 평가 보고서를 쓴다. 비용 파서, 추가 출력 플래그, 로컬 TLS 서버는 범위에서 제외했다.

## Objections

`probes/stt-bench/harness/src/ws.rs:7`은 소켓 타입을 공개한다. 프레임을 생성하고 Close를 판별하려면 `Message` 타입도 필요해 프로브에서 같은 `tungstenite 0.26`을 직접 참조했다(`probes/stt-bench/probe-openai/Cargo.toml:10`). TLS 연결은 공통 harness가 담당한다.
