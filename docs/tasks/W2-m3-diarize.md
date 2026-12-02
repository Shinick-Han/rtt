# W2-m3-diarize: `crates/rtt-diarize` (`polyvoice 1.0` 순수 Rust INT8 임베더 + SHA-256 온디맨드 모델 로더)

```text
Goal: Create `crates/rtt-diarize` implementing `rtt_core::SpeakerEmbedder` backed by `polyvoice 1` (`embedder-native` pure-Rust INT8 WeSpeaker ResNet34) with one-time `ureq` download + SHA-256 verification into `<models_dir>/resnet34_int8.onnx`, and register it in root `Cargo.toml`.
Size: core about 130 lines; stop and report if production code passes 390 lines
Don't: touch any crate other than `crates/rtt-diarize` and root `Cargo.toml`/`Cargo.lock`; bundle model weights into the binary; enable `ort`/ONNX Runtime features on `polyvoice`; auto-download during unit tests
Done when: `cargo fmt --check`, `cargo clippy -p rtt-diarize --all-targets -- -D warnings`, `cargo test -p rtt-diarize` pass cleanly on `feat/m3-diarize` (with zero dynamic CRT DLLs confirmed)
Objections: one section in `reports/W2-m3-diarize.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w3`, Branch: `feat/m3-diarize`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조: `docs/m3-diarization-plan.md`, `reports/W2-m3p-polyvoice.md`, `probes/diarize-probe/probe-polyvoice/src/main.rs`, `crates/rtt-core/src/speaker.rs`, `docs/tasks/COMMON.md`.
- 커밋 author email: `61560116+Shinick-Han@users.noreply.github.com`. `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`, 한글 금지(`scripts/check-hangul.mjs`).

## 1. 소유 경로
- 루트 `Cargo.toml` (`[workspace.dependencies]`에 `polyvoice`, `sha2`, `rtt-diarize` 추가만)
- 루트 `Cargo.lock`
- `crates/rtt-diarize/**`
- `reports/W2-m3-diarize.md`

## 2. 구현 사양

### 2.1 의존성 (루트 `Cargo.toml` & `crates/rtt-diarize/Cargo.toml`)
- 루트 `Cargo.toml` `[workspace.dependencies]`:
  - `polyvoice = { version = "1", default-features = false, features = ["embedder-native"] }`
  - `sha2 = "0.10"`
  - `rtt-diarize = { path = "crates/rtt-diarize" }`
- `crates/rtt-diarize/Cargo.toml`: `rtt-core`, `polyvoice`, `ureq` (workspace — `platform-verifier` 포함), `sha2`, `log`.

### 2.2 공개 API (`crates/rtt-diarize/src/lib.rs`)
```rust
pub const MODEL_FILE_NAME: &str = "resnet34_int8.onnx";
pub const MODEL_URL: &str =
    "https://github.com/ekhodzitsky/polyvoice/releases/download/models-int8-v2/resnet34_int8.onnx";
pub const MODEL_SHA256: &str =
    "24b58559fefb2af624a5d371c43ebae891a9a8ca363b2f9e7c31fd8e440a36b3";
pub const MODEL_DISPLAY_SIZE_MB: &str = "6.5 MB";
```
- `PolyVoiceEmbedder`:
  - `pub fn new(models_dir: PathBuf) -> Self` (기본 `MODEL_URL`, `MODEL_SHA256` 사용)
  - `pub fn with_source(models_dir: PathBuf, url: String, expected_sha256: String) -> Self` (테스트/커스텀 미러용)
  - `pub fn model_path(&self) -> PathBuf` (`models_dir.join(MODEL_FILE_NAME)`)
  - 내부 상태: `net: OnceLock<ResNet34Native>` + `init_lock: Mutex<()>` (중복 다운로드 방지).
- `rtt_core::SpeakerEmbedder` 구현:
  - `is_model_cached(&self) -> bool`: `self.model_path().is_file()`.
  - `warm_up(&self) -> Result<(), String>`:
    1. 이미 `net.get().is_some()`이면 `Ok(())`.
    2. `init_lock` 획득 후 재확인.
    3. `model_path`가 없으면 `download_and_verify(&self.url, &self.expected_sha256, &path)`:
       - `models_dir` 생성, `<path>.part`에 스트리밍 기록하면서 동시에 `Sha256` 계산(`ureq::Agent` 타임아웃 60초, 최대 바이트 상한 20 MB로 HTML 오류/무한 스트림 방어).
       - 계산된 hex digest(소문자)가 `expected_sha256`과 다르면 `.part` 삭제 후 원인 반환.
       - 일치하면 `.part` → `model_path`로 rename (기존 파일 있으면 제거 후 rename).
    4. `ResNet34Native::from_onnx_path(&path)` 로드 후 `OnceLock::set`.
  - `embed(&self, pcm_16k_mono: &[f32]) -> Result<Vec<f32>, String>`:
    - `net.get()`이 없으면 `warm_up()` 시도.
    - `Embedder::embed(net, pcm_16k_mono)` 호출.
    - 모든 원소가 `is_finite()`이고 L2 norm `> 1e-12`인지 확인 후 L2 정규화해 반환.

### 2.3 오프라인 단위 테스트 (`cargo test -p rtt-diarize`, 네트워크 호출 0)
- `verify_sha256_and_finalize` / `download_and_verify` (로컬 `std::net::TcpListener` HTTP 테스트 서버로 정상 다운로드 + SHA-256 일치 → 파일 생성, 불일치 → `.part` 삭제 & 에러, HTTP 404 → 에러 검증).
- `is_model_cached`: 빈 임시 디렉터리 `false`, 파일 존재 시 `true`.
- 잘못된 바이트가 든 캐시 파일로 `warm_up()` 시 패닉 없이 깔끔한 `Err(String)`.
- `assert_send_sync::<PolyVoiceEmbedder>()`.

## 3. 완료 보고 (`reports/W2-m3-diarize.md`)
`anti-defensive-build` §5 형식 + `cargo fmt --check`, `cargo clippy -p rtt-diarize --all-targets -- -D warnings`, `cargo test -p rtt-diarize` 결과 커밋 후 `stackbite-room report --state completed --message-file <요약파일>` 전송.
