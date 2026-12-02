# W1-m3p-harness: `probes/diarize-probe` 공용 평가 하네스

```text
Goal: Build the standalone `probes/diarize-probe` mini-workspace and `harness` crate (WAV/FLAC loader, `SpeakerEmbedder` trait, duration-bucketed latency/EER/online-clustering/stranger-FAR evaluator, CLI) with tiny compiling stubs for `probe-polyvoice` and `probe-tract`.
Size: core about 150 lines; stop and report if production code passes 450 lines
Don't: touch `crates/*` or root `Cargo.toml`; add `rodio`/`symphonia`/`clap`/`--rtt-session`/`--json`; add extra CLI flags beyond `--model`, `--manifest`, `--pad-ms`; invent limits the plan did not set
Done when: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` pass inside `probes/diarize-probe` AND `cargo build --release -p probe-polyvoice` passes `scripts/check-imports.ps1` (baseline size recorded)
Objections: one section in `reports/W1-m3p-harness.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`, Branch: `feat/m3p-harness`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조 문서: `docs/m3-diarize-probe-plan.md`, `docs/tasks/COMMON.md`.
- `crates/*`와 루트 `Cargo.toml`, `docs/HANDOVER.md`는 절대 수정하지 않는다.
- 커밋 author email은 `61560116+Shinick-Han@users.noreply.github.com`을 사용한다.

## 1. 소유 경로
- `probes/diarize-probe/.gitignore`
- `probes/diarize-probe/Cargo.toml`
- `probes/diarize-probe/harness/**`
- `probes/diarize-probe/probe-polyvoice/{Cargo.toml,src/main.rs}` (Wave 2가 교체할 최소 컴파일 스텁)
- `probes/diarize-probe/probe-tract/{Cargo.toml,src/main.rs}` (Wave 2가 교체할 최소 컴파일 스텁)
- `reports/W1-m3p-harness.md`

## 2. 구현 사양

### 2.1 미니 워크스페이스 및 `.gitignore`
- `probes/diarize-probe/.gitignore`: `target/`, `models/`, `fixtures/`, `*.onnx`, `*.wav`, `*.flac`, `*.bin`, `*.safetensors`.
- `probes/diarize-probe/Cargo.toml`:
  - `[workspace]`, `resolver = "2"`, `members = ["harness", "probe-polyvoice", "probe-tract"]`
  - `[profile.release]`: `lto = true`, `strip = true`
- 두 스텁 바이너리(`probe-polyvoice`, `probe-tract`)는 `harness`에 의존하고 `eprintln!("stub")`로 종료 코드 2를 반환하는 최소 스텁으로 둔다(Wave 2에서 `Cargo.toml` 충돌 방지 + 베이스라인 `.exe` 크기 실측용).

### 2.2 `harness` 공개 계약 (`src/lib.rs`)
```rust
pub trait SpeakerEmbedder {
    fn name(&self) -> &'static str;
    fn dim(&self) -> usize;
    /// Input: 16 kHz mono PCM in [-1.0, 1.0].
    fn embed(&mut self, pcm_16k_mono: &[f32]) -> Result<Vec<f32>, String>;
}

pub struct CliArgs {
    pub model: std::path::PathBuf,
    pub manifest: std::path::PathBuf,
    pub pad_ms: Option<u64>,
}

pub fn parse_args() -> Result<CliArgs, String>;
pub fn run_probe(args: &CliArgs, load_ms: f64, embedder: &mut dyn SpeakerEmbedder) -> Result<(), String>;
```
- CLI 인자 파싱은 `std::env::args()` 직접 파싱(`--model <path>`, `--manifest <path>`, 선택 `--pad-ms <u64>`, `-h`/`--help`).

### 2.3 오디오 로드 (`src/audio.rs`)
- 의존성: `hound = "3.5"` (WAV: i16/i24/i32/f32), `claxon = "0.4"` (FLAC: 16/24-bit). `rodio`/`symphonia` 금지.
- 채널 다운믹스(평균) → `f32` `[-1.0, 1.0]`, 샘플레이트가 `16_000`이 아니면 선형 보간 리샘플 → `16_000 Hz` mono.
- 매니페스트의 선택 `start_ms`/`end_ms`가 있으면 해당 구간만 슬라이스(생략 시 파일 전체).
- `pad_silence(pcm, pad_ms)`: 앞뒤 `pad_ms`만큼 `0.0` 패딩.
- `trim_silence(pcm)`: 20ms(320샘플) 프레임 RMS 기준 `max(peak_rms * 0.05, 0.005)` 초과 첫~마지막 프레임(앞뒤 40ms 여유)만 유지; 전부 임계 미만이면 원본 반환.

### 2.4 평가 및 출력 (`src/eval.rs`)
매니페스트 JSON:
```json
{
  "name": "ko-4spk",
  "same_gender_pairs": [["ko_m1", "ko_m2"], ["ko_f1", "ko_f2"]],
  "segments": [
    { "speaker": "ko_m1", "file": "ko/m1_01.flac" }
  ]
}
```
(`same_gender_pairs`, `start_ms`, `end_ms` 모두 optional. `file`은 매니페스트 디렉터리 기준 상대 경로 허용.)

`run_probe` 동작:
1. 모든 세그먼트 오디오 로드. 빈 매니페스트나 파일 오류 시 원인 1줄로 즉시 에러 반환.
2. 세그먼트 0으로 1회 warm-up 임베딩(타이밍 제외).
3. 각 세그먼트에 대해 `embed()` 시간 측정, 반환 벡터에 `NaN`/`Inf`가 있거나 L2 norm `<= 1e-12`이면 즉시 에러 반환, 정상일 때 L2 정규화.
4. 아래 5개 섹션을 깔끔한 Markdown/텍스트 표로 stdout 출력:
   - **Summary**: backend name, dim, load_ms, segment count, speaker count.
   - **Duration Buckets** (`short <1.8s`, `medium 1.8-3.5s`, `long >=3.5s`, `all`): count, warm latency `p50 / p95 / max (ms)`, `RTF`, pairwise `EER(%)` (해당 구간에 화자 2명 이상일 때).
   - **Cosine Separation**: same-speaker `mean / min / max`, diff-speaker `mean / min / max`, margin (`same_mean - diff_mean`), overall `EER(%)` + best threshold; `same_gender_pairs`가 있으면 해당 쌍만의 diff-speaker `mean / max` 별도 출력.
   - **Online Cosine Clustering** (화자를 라운드 로빈으로 번갈아 섞은 대화 순서): 임계값 `0.45, 0.50, 0.55, 0.60, 0.65, 0.70, 0.75` 스윕 — 새 발화와 기존 클러스터 centroid(누적 L2 정규화 평균) 최대 코사인 `>= thr`이면 할당 및 centroid 갱신, 아니면 새 클러스터 생성. 각 임계값의 `clusters` 수와 최적 라벨 매핑 정확도(`accuracy%`) 출력.
   - **Cross-Session Multi-Prototype Re-ID + Stranger FAR**: 화자가 4명 이상이면 마지막 화자를 **미등록(stranger)**으로 제외하고 앞 화자들의 첫 3발화씩 등록(3개 프로토타입 유지, 점수는 화자 프로토타입 중 max cosine). 나머지 등록 화자 발화 `enrolled_top1%`와 미등록 화자 전체의 오인식률 `stranger_far%`를 임계값 `0.45..0.75` 별로 출력. (화자가 2~3명이면 stranger 없이 Re-ID만 출력.)
5. `--pad-ms <ms>` 지정 시 `padded` 및 `padded + trim_silence` 패스를 추가 실행해 3줄 비교표(`raw / padded / padded+trim`: EER, best online cluster acc)를 출력.

### 2.5 단위 테스트
가짜 결정론적 `SpeakerEmbedder`로 아래를 검증:
- WAV(`hound`) 로드 + 스테레오→모노 + 리샘플 + `start_ms/end_ms` 슬라이스 + `pad_silence`/`trim_silence`
- 코사인 유사도·EER (완벽 분리 = 0.0%, 겹침 > 0.0%)
- 온라인 클러스터링 라운드 로빈 순서 및 최적 매핑 정확도
- Multi-prototype Re-ID + 미등록 화자 FAR 계산
- `NaN` 및 영벡터 임베딩 즉시 실패

## 3. 완료 보고 (`reports/W1-m3p-harness.md`)
`anti-defensive-build` §5 형식 포함:
1. 첫 줄 완료 여부 + 커밋 해시
2. `Core: estimated 150, actual M. Added: code X lines, tests Y lines.`
3. Added guards 표, Left out 목록, Objections(있으면)
4. 검증 결과: `cargo fmt --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`, 스텁 `target/release/probe-polyvoice.exe` 크기(bytes) 및 `scripts/check-imports.ps1` 출력.
5. `stackbite-room report --state completed --message-file <요약파일>` 전송.
