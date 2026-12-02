# W2-m3p-polyvoice: 후보 A (`polyvoice` 1.0 순수 Rust INT8 WeSpeaker) 프로브 구현

```text
Goal: Wire `polyvoice` 1.0's pure-Rust native INT8 WeSpeaker ResNet34 embedder into `probes/diarize-probe/probe-polyvoice`, build `--release` with inherited `+crt-static`, verify `scripts/check-imports.ps1`, and record binary size + exact model download details.
Size: core about 70 lines; stop and report if production code passes 210 lines
Don't: touch `harness/`, `probe-tract/`, `probes/diarize-probe/Cargo.toml`, or `crates/*`; fall back to `ort` / ONNX Runtime / dummy vectors if native INT8 fails; add model auto-download code or extra CLI flags
Done when: `probe-polyvoice` compiles cleanly with `--release`, passes `fmt`/`clippy`/`test`, passes `scripts/check-imports.ps1` (or clearly documents the exact Go/No-Go blocker with compiler/API/DLL evidence)
Objections: one section in `reports/W2-m3p-polyvoice.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w2`, Branch: `feat/m3p-polyvoice`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조 문서: `docs/m3-diarize-probe-plan.md`, `probes/diarize-probe/harness/src/lib.rs`, `docs/tasks/COMMON.md`.
- 커밋 author email은 `61560116+Shinick-Han@users.noreply.github.com`을 사용한다.

## 1. 소유 경로
- `probes/diarize-probe/probe-polyvoice/**`
- `reports/W2-m3p-polyvoice.md`

## 2. 구현 절차 (추측 금지, 실제 크레이트 소스 확인 우선)
1. `probes/diarize-probe/probe-polyvoice/Cargo.toml`에 `polyvoice = { version = "1", default-features = false, ... }`를 추가해 의존성을 받고, Cargo 캐시(`$USERPROFILE\.cargo\registry\src\...\polyvoice-*`)의 실제 `Cargo.toml`과 `src/`를 직접 읽어 다음을 확인한다:
   - 순수 Rust INT8 WeSpeaker 임베더에 필요한 최소 feature 조합 (`embedder-native`, `pipeline-local` 등 — 네트워크/ONNX Runtime feature는 제외).
   - 16 kHz mono `&[f32]`에서 직접 임베딩 `Vec<f32>`를 뽑는 공개 API (`Embedder` / `NativeEmbedder` 등).
   - 모델 가중치 파일 형식(경로가 단일 파일인지 디렉터리인지)과 공식 다운로드 URL / SHA256 (리포트에 그대로 적어 오케스트레이터가 바로 다운로드할 수 있게 한다).
2. `probes/diarize-probe/probe-polyvoice/src/main.rs` 구현:
   - `harness::parse_args()` 호출
   - `Instant::now()`로 `--model <path>`에서 순수 Rust INT8 WeSpeaker 임베더 로드 시간(`load_ms`) 측정
   - `harness::SpeakerEmbedder` 구현
   - `harness::run_probe(&args, load_ms, &mut embedder)` 호출
3. **실패 시 원칙 (`anti-defensive-build`)**:
   - 만약 `polyvoice 1.0`이 (a) standalone embedder API를 공개하지 않거나, (b) Windows MSVC `+crt-static`에서 링크 실패하거나, (c) `scripts/check-imports.ps1`에서 금지된 동적 CRT/DLL을 import하면 **우회(`ort` 전환, 더미 벡터 등)하지 않는다**. 정확한 에러·API·DLL 증거를 `reports/W2-m3p-polyvoice.md`에 기록하고 `completed`로 Go/No-Go 탈락 사유를 보고한다.
4. 빌드 & 정적 검증 (`probes/diarize-probe` 디렉터리에서):
   - `cargo fmt --check`
   - `cargo clippy -p probe-polyvoice --all-targets -- -D warnings`
   - `cargo test -p probe-polyvoice`
   - `cargo build --release -p probe-polyvoice` (루트 `.cargo/config.toml`의 `+crt-static` 자동 상속 확인)
   - `pwsh -File ..\..\scripts\check-imports.ps1 target\release\probe-polyvoice.exe`
   - `target\release\probe-polyvoice.exe` 정확한 파일 크기(bytes / MB) 기록.

## 3. 완료 보고 (`reports/W2-m3p-polyvoice.md`)
1. 첫 줄: Go 가능(빌드/CRT 통과) 또는 No-Go 차단 사유 + 커밋 해시
2. `Core: estimated 70, actual M. Added: code X lines, tests Y lines.`
3. 사용한 `polyvoice` 정확한 버전·features·공개 API 시그니처
4. **모델 파일 정보**: 파일명/형식, 공식 다운로드 URL, 크기(확인된 경우)
5. 검증 출력: `check-imports.ps1` 전체 import DLL 목록, `probe-polyvoice.exe` 크기(MB), `clippy`/`test` 결과
6. Added guards / Left out / Objections
7. `stackbite-room report --state completed --message-file <요약파일>` 전송.
