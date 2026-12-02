# W2-m3p-tract: 후보 B (`tract-onnx` 0.23 + 3D-Speaker CAM++ 순수 Rust Kaldi Fbank) 프로브 구현

```text
Goal: Wire `tract-onnx` 0.23 + pure-Rust Kaldi 80-dim log-mel fbank + utterance CMVN into `probes/diarize-probe/probe-tract` for `3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx`, build `--release` with inherited `+crt-static`, and verify `scripts/check-imports.ps1`.
Size: core about 120 lines; stop and report if production code passes 360 lines
Don't: touch `harness/`, `probe-polyvoice/`, `probes/diarize-probe/Cargo.toml`, or `crates/*`; pull C/C++ fbank wrappers (`knf-rs`/`kaldi-native-fbank`) or `ort`; re-optimize the ONNX graph on every utterance
Done when: `probe-tract` compiles cleanly with `--release`, passes `fmt`/`clippy`/`test` (including fbank parity unit tests), and passes `scripts/check-imports.ps1` (or clearly documents the exact blocker with evidence)
Objections: one section in `reports/W2-m3p-tract.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w3`, Branch: `feat/m3p-tract`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조 문서: `docs/m3-diarize-probe-plan.md`, `probes/diarize-probe/harness/src/lib.rs`, `docs/tasks/COMMON.md`.
- 커밋 author email은 `61560116+Shinick-Han@users.noreply.github.com`을 사용한다.

## 1. 소유 경로
- `probes/diarize-probe/probe-tract/**`
- `reports/W2-m3p-tract.md`

## 2. 구현 사양

### 2.1 순수 Rust Kaldi 80-dim Log-Mel Fbank (`src/fbank.rs`)
3D-Speaker CAM++ (`3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx`) 입력 스펙:
- Sample rate: `16_000 Hz`, input PCM `[-1.0, 1.0]` (`f32`)
- 입력 텐서: `[1, T, 80]` (`f32`)
- 출력 텐서: `[1, 192]` (`f32`)
- **전처리 패리티 (매우 중요)**:
  1. 먼저 `diaric = "0.2"` (MIT/Apache-2.0, backend-free)의 공개 API가 Kaldi 80-dim fbank을 깔끔하게 노출하고 C 의존성 0개인지 확인한다. 맞으면 재사용하고 발화별 CMVN(각 80개 bin의 시간축 평균 차감)을 적용한다.
  2. `diaric` API가 맞지 않거나 과한 의존성을 끌면 `rustfft = "6"`만으로 순수 Rust Kaldi 80-dim fbank을 직접 작성한다(~100줄):
     - Kaldi 기본값: `frame_length = 400` (25ms), `frame_shift = 160` (10ms), `snip_edges = true` → `T = (N - 400) / 160 + 1` (단, `N < 400`이면 0-pad해 최소 1프레임).
     - `remove_dc_offset = true` (프레임 평균 제거), `preemphasis = 0.97`, Povey window (`(0.5 - 0.5 * cos(2*pi*i/(L-1)))^0.85`).
     - 512-point FFT power spectrum, 80개 Kaldi mel triangular filterbanks (`low_freq = 20.0`, `high_freq = 7600.0` 또는 `8000.0`, Kaldi mel formula `1127 * ln(1 + f / 700)`), `ln(max(energy, f32::EPSILON))`.
     - **Scale 확인**: `sherpa-onnx` / `torchaudio.compliance.kaldi.fbank`는 보통 16-bit scale (`x * 32768.0`) 또는 `[-1, 1]`에 대해 log + utterance mean subtraction(CMVN)을 적용하므로, log 상수항(`ln(32768^2)`)은 CMVN에서 상쇄되지만 floor(`eps`) 동작이 일관되도록 `x * 32768.0` 스케일에서 계산한다(이 사실과 수식을 주석·리포트에 명시).
     - 마지막으로 시간축 평균을 bin별로 빼는 **utterance-level CMVN** 적용.

### 2.2 `tract-onnx` 런너 (`src/main.rs`)
- `tract-onnx = "0.23"` 사용.
- 모델 로드 시 동적 시간 축 `T`를 살려 **1회만** `into_optimized()?.into_runnable()?`로 컴파일한다(매 발화마다 재최적화 금지!).
  - 모델의 입력 fact에 심볼릭 `T`가 이미 있으면 그대로 유지하고, 만약 `tract-onnx`가 심볼릭 `T` 최적화(`into_optimized`)에서 실패하면 `into_decluttered()?.into_runnable()?` 또는 원인 에러를 명확히 테스트·기록한다.
  - 출력 shape에서 `[1, 192]`(또는 임의 `[1, D]`)를 읽어 `dim()`과 `Vec<f32>`를 반환한다.
- `harness::parse_args()` → 모델 로드 타이밍(`load_ms`) → `harness::run_probe(&args, load_ms, &mut embedder)`.

### 2.3 단위 테스트
- `fbank`: 16,000샘플(1.0초) 입력 시 `T == 98`, `80` bins 확인; CMVN 후 각 bin 평균 `|mean| < 1e-4`; 모든 값 `is_finite()`; 사인파/처프에서 서로 다른 스펙트럼 패턴 생성; `< 400` 샘플 패딩 안전 동작.
- 모델 파일 없이도 `cargo test -p probe-tract` 100% 통과.

### 2.4 빌드 & 정적 검증 (`probes/diarize-probe` 디렉터리에서)
- `cargo fmt --check`
- `cargo clippy -p probe-tract --all-targets -- -D warnings`
- `cargo test -p probe-tract`
- `cargo build --release -p probe-tract` (루트 `.cargo/config.toml`의 `+crt-static` 자동 상속 확인)
- `pwsh -File ..\..\scripts\check-imports.ps1 target\release\probe-tract.exe`
- `target\release\probe-tract.exe` 정확한 파일 크기(bytes / MB) 기록.

## 3. 완료 보고 (`reports/W2-m3p-tract.md`)
1. 첫 줄: 빌드/CRT 통과 여부 + 커밋 해시
2. `Core: estimated 120, actual M. Added: code X lines, tests Y lines.`
3. `fbank` 구현 방식 (`diaric` 재사용 vs 순수 `rustfft`, 적용한 Kaldi 파라미터 및 CMVN 수식)
4. `tract-onnx` 버전 및 동적 `T` 처리 방식
5. 검증 출력: `check-imports.ps1` 전체 import DLL 목록, `probe-tract.exe` 크기(MB), `clippy`/`test` 결과
6. Added guards / Left out / Objections
7. `stackbite-room report --state completed --message-file <요약파일>` 전송.
