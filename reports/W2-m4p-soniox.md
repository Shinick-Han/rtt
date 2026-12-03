[W2] M4-P Soniox 프로브 구현 및 오프라인 검증 완료. 구현 commit=7100618

Core: estimated 70, actual 149. Added: code 199 lines, tests 97 lines.

`cargo fmt` 후 물리 행 기준이다. 설정 생성부터 토큰 조립·송수신까지가 149줄(`main.rs:14–162`), CLI와 진입점을 포함한 프로덕션 Rust 코드가 199줄이다. 테스트는 `tests.rs` 95줄과 테스트 모듈 선언 2줄이다.

## 구현 및 검증

§2.1–2.4 완료. `stt-rt-v6` 프로브는 16 kHz 모노 PCM을 100 ms 단위로 전송한다. 수정 가능한 토큰은 응답마다 교체하고, 확정 토큰은 턴 경계까지 누적한다. 대표 언어는 확정 토큰의 비공백 문자 수로 선택한다. 동률일 때는 언어 코드의 사전순 마지막 값을 택한다. 실제 전사와 지연 측정은 병합 후 오케스트레이터가 수행한다.

아래 명령은 `probes/stt-bench`에서 실행했다. 빌드 출력은 같은 디렉터리의 `target/release/probe-soniox.exe`다.

| 검증 | 결과 |
|---|---|
| `cargo fmt --check` | exit 0 |
| `cargo clippy -p probe-soniox --all-targets -- -D warnings` | exit 0 |
| `cargo test -p probe-soniox` | exit 0, 5개 통과. 초기 설정·용어 옵션, partial 교체·중복 억제, 두 종료 마커·언어 가중치, finished flush, 서버 오류 처리 |
| `cargo build --release -p probe-soniox` | exit 0. rustc 1.99.1, x86_64-pc-windows-msvc. Cargo 릴리스 fingerprint에서 `-C target-feature=+crt-static` 확인 |
| 실행 파일 크기 | `Get-Item`의 Length 기준 **2,412,032 bytes (2.3003 MiB)** |
| `pwsh -NoProfile -ExecutionPolicy Bypass -File ..\..\scripts\check-imports.ps1 target\release\probe-soniox.exe` | exit 0. 동적 VC++ CRT import 0개 |
| 릴리스 CLI | 키 누락·빈 값 각각 exit 1, stdout 0줄, stderr에 `Missing SONIOX_API_KEY environment variable` 1줄 |

전체 DLL import 8개는 `ADVAPI32.dll`, `api-ms-win-core-synch-l1-2-0.dll`, `bcrypt.dll`, `bcryptprimitives.dll`, `crypt32.dll`, `kernel32.dll`, `ntdll.dll`, `WS2_32.dll`이다.

## Added guards

| 검사 | 발생 조건 | 사용자 결과 |
|---|---|---|
| 환경변수와 CLI | 키 누락·빈 값, 미지원 옵션 또는 필수 값 누락 | 필요한 환경변수명 또는 사용법을 출력하고 exit 1 |
| 응답 JSON과 서버 오류 | 해석 불가능한 응답, 인증 실패, 전사 요청 거부 | exit 1. 숫자 오류 코드는 표시하고 자유 형식 서버 오류 내용은 출력에서 제외 |
| 쓰기 시 WouldBlock | 전송 버퍼가 찬 경우 | 수신을 계속 처리하고 기존 프레임의 flush를 재시도해 중복 전송 방지 |

## Left out

- 오디오 로딩, OS 인증서 검증, 지표 출력은 공용 하네스를 사용한다. 비동기 런타임, 별도 CLI 라이브러리, 비용·화자·출력 형식 옵션은 추가하지 않았다.
- 모의 TLS 서버와 실제 API 호출은 이번 검증에서 제외했다. 업그레이드 요청의 Bearer 인증 방식은 공급자 문서에서 확인했다. [Soniox WebSocket 인증](https://docs.soniox.com/authentication/websocket-authentication)

## Objections

계약 변경 요청이나 열린 질문 없음. 오프라인 검증과 병합 후 실측의 구분은 `docs/tasks/W2-m4p-soniox.md:16`과 `docs/m4-stt-bench-plan.md:184`를 따른다.
