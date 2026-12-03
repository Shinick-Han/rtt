[W1] M4-P 공용 하네스 완료. 구현 커밋 `ea1767e`.

Core: estimated 140, actual 368. Added: code 410 lines, tests 189 lines.

`cargo fmt` 이후 물리 행 기준이다. 세 기능 모듈은 audio 102줄, ws 63줄, eval 203줄이다. 공개 타입·모듈 선언과 두 스텁을 더하면 Rust 프로덕션 코드는 410줄이다. 테스트는 두 테스트 파일과 `#[cfg(test)]` 블록·선언을 센 값이다. 두 블록 앞 구분용 빈 줄 2개와 설정 파일은 별도다.

## 구현 결과

- §2.1–2.2. 독립 workspace와 세 crate, 공개 타입을 추가했다. 두 바이너리는 각각 `stderr`에 `stub`을 출력하고 종료 코드 2를 반환한다.
- §2.3. M3-P의 hound/claxon 디코딩·채널 평균·선형 보간 방식을 두 샘플레이트에 적용했다. 턴마다 지정한 무음을 붙인 다음 마지막에 2,000 ms를 추가한다.
- §2.4. ring과 OS 인증서 검증을 사용하는 동기 WSS를 연결한 뒤 논블로킹으로 전환한다. tungstenite의 `IntoClientRequest`가 Host, Upgrade, 버전, 임의 handshake key를 생성한다.
- §2.5. 수신 시각순으로 이벤트를 매칭한다. Summary는 지연 p50/p95(nearest rank), 언어별 평균 CER/WER, partial 재작성률, 용어 재현율, 영어 false skip 건수를 제공한다. 용어는 정답에 등장한 턴마다 한 번씩 세며, 언어는 턴의 마지막으로 보고된 언어를 쓴다. Per-Turn에는 정답·두 생략 판정과 음수 가능한 확정 지연을 함께 표시한다.

## 검증

작업 디렉터리는 `probes/stt-bench`, 빌드 출력은 그 아래의 `target/`이다. `rustc 1.99.1`, `x86_64-pc-windows-msvc`, 저장소의 `+crt-static` 설정으로 실행했다.

| 항목 | 결과 |
|---|---|
| `cargo fmt --check` | exit 0 |
| `cargo clippy --workspace --all-targets -- -D warnings` | exit 0 |
| `cargo test --workspace` | exit 0. 평가 3개, TLS·헤더 3개, 오디오 1개 통과 |
| `cargo build --release -p probe-openai` | exit 0. `target/release/probe-openai.exe` **209,920 bytes** (`Get-Item`의 Length) |
| `pwsh -NoProfile -ExecutionPolicy Bypass -File ..\..\scripts\check-imports.ps1 target\release\probe-openai.exe` | exit 0. 전체 import 목록은 `api-ms-win-core-synch-l1-2-0.dll`, `KERNEL32.dll`, `ntdll.dll` |
| 실측 디코딩 | FFmpeg로 48 kHz 스테레오 100 ms 클립 6개 생성. WAV i16/i24/i32/f32와 FLAC 16/24-bit 모두 16·24 kHz에서 각 턴 길이 100 ms, 모든 모노 PCM 샘플 8192 확인 |
| 의존성 | Windows `cargo tree -e normal`에서 rustls 0.23.47, rustls-platform-verifier 0.7.1, tungstenite 0.26.2 확인. tokio, aws-lc-rs, native-tls 항목 0개 |

## Added guards

| 검사 | 발생 조건 | 결과 |
|---|---|---|
| 매니페스트·오디오 입력 검사 | 경로 오류, 잘못된 JSON/오디오, 빈 턴 목록·오디오, 샘플레이트 0 | 파일 경로와 원인을 반환 |
| WSS 스킴, 호스트, 헤더 문법, OS 인증서 검증 | 잘못된 URL·헤더·인증서 | 연결 오류를 반환. 헤더 원문과 HTTP 응답 본문을 오류 문자열에서 제외 |
| 지표 분모 및 타임스탬프 | 정답·이벤트·대상 용어가 없거나 첫 턴 이전 이벤트가 있음 | 해당 지표는 `-`, 첫 턴 이전 이벤트는 집계 제외 |
| Markdown 셀 처리 | 전사에 파이프, 역슬래시, 줄바꿈이 포함됨 | 해당 턴의 같은 셀에 표시 |

## Left out

- 공급자 메시지·인증·실제 스트리밍은 Wave 2 소유다. 여기서 측정한 크기는 최소 스텁의 기준값이다.
- 벤치 실행으로 생성된 `probes/stt-bench/Cargo.lock`은 W1 소유 목록 밖이므로 로컬에 남겼다. 이번 검증본의 SHA-256은 `4c919cc82778cdd6d4387e9e41e216ed5833451fcaa2f38cf8c3535b7442f3ed`이다.

## Objections

- 턴 매칭은 수신 시각을 사용하므로 앞 턴의 Final이 다음 턴 시작 이후에 도착하면 다음 턴의 전사·지연으로 집계된다. `probes/stt-bench/harness/src/eval.rs:76`의 지정 구간 규칙을 따른다.
- Wave 2에서 로거를 연결할 경우 tungstenite handshake의 trace를 끄고 사용해야 한다. 0.26.2의 `src/handshake/client.rs:183`이 직렬화한 요청 헤더를 trace에 넘긴다. 현재 스텁은 로거를 등록하지 않는다.

W1 미완료 항목 및 열린 질문 없음. 실제 공급자 연결은 후속 실측 단계다.
