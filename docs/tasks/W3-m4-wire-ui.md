# W3-m4-wire-ui: 스트리밍 STT 런타임 연결 · `--stt` CLI · Settings `Caption engine` · `Auto` 언어 표시 · README

```text
Goal: Wire `rtt-stt` into `rtt-runtime` (`SharedEngineGate` audio metering, `build_streaming_caption_source`, `save_stt_backend`), add `--stt <live-captions|openai|soniox>` CLI, Settings `Caption engine` row (`(next launch)`), `Auto` caption language indicator when streaming STT is active, and README docs.
Size: core about 190 lines (excluding tests, golden capture update, `README.md`, and mechanical struct-literal updates); stop and report if non-mechanical production code passes 570 lines
Don't: add `rtt-stt` or `tungstenite` to `crates/rtt-tui/Cargo.toml` (`check-deps.mjs` must pass); touch `crates/rtt-core`, `crates/rtt-audio`, `crates/rtt-pipeline`, `crates/rtt-stt`, or `docs/HANDOVER.md`; add a Settings API key popup for Soniox or a Settings `stt_model` text input; print/log API keys; launch `LiveCaptions.exe` when `stt_backend != LiveCaptions`
Done when: `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1` prints `ALL CHECKS PASSED`, `cargo build --release -p rtt-tui` succeeds, and `scripts/check-imports.ps1 target/release/rtt.exe` exits 0
Objections: one section in `reports/W3-m4-wire-ui.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w4`, Branch: `feat/m4-wire-ui`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조 문서: `docs/m4-stt-plan.md`, `reports/W3-m3-wire-ui.md` (Settings 행 추가 및 골든 갱신 패턴 참고), `docs/tasks/COMMON.md`.
- 커밋 author email은 `61560116+Shinick-Han@users.noreply.github.com`을 사용한다.
- `scripts/check-hangul.mjs`: `README.md`와 UI 문자열은 영문 ASCII만 사용한다.

## 1. 소유 경로
- `crates/rtt-runtime/**` (단 `logging.rs`는 W1 완료 상태 유지)
- `crates/rtt-tui/**`
- `README.md`
- `reports/W3-review-captures.md` (Settings 행 추가로 골든이 바뀔 경우 `RTT_UPDATE_CAPTURES=1` 재생성만 허용)
- `reports/W3-m4-wire-ui.md`

## 2. 구현 사양

### 2.1 `crates/rtt-runtime`
- `crates/rtt-runtime/Cargo.toml`: `rtt-stt.workspace = true` 추가 (`rtt-tui`에는 절대 추가 금지!).
- `crates/rtt-runtime/src/gate.rs` (`SharedEngineGate`):
  - `stt_needs_audio: AtomicBool`, `pub fn set_stt_needs_audio(&self, on: bool)` 추가 (`reconcile_mic_effect()` 호출).
  - `reconcile_mic_effect()`:
    - `captions && mic` → `MeterMode::Full`
    - `captions && !mic && (diarization_enabled || stt_needs_audio)` → `MeterMode::SystemOnly` (마이크 미개방!)
    - 그 외 → `MeterMode::Off`
  - `stt_needs_audio == true`일 때 `apply_pending_locale_if_offline` 등 Live Captions 레지스트리 쓰기를 건너뜀.
  - `pub fn subscribe_stt_audio(&self) -> Option<std::sync::mpsc::Receiver<SttAudioFrame>>`: `self.speaker.as_ref()?.meter.subscribe_stt_audio()`.
- `crates/rtt-runtime/src/assembly.rs`:
  - `PreparedAssembly`에 `pub openai_stt_key: Option<rtt_core::SecretText>` (또는 `resolve_openai_stt_key(key_store, &key_source, &config)` 헬퍼) 제공:
    - 우선순위: (1) `config.provider == Provider::OpenAi`로 이미 해소된 키, (2) `key_store.load()`의 `Provider::OpenAi` 키, (3) `OPENAI_API_KEY` 환경변수. (값 절대 로그/출력 금지!)
  - `pub fn build_streaming_caption_source(config: &Config, glossary: &[GlossaryEntry], gate: &SharedEngineGate, openai_key: Option<SecretText>, clock: Arc<dyn Clock>) -> Option<Box<dyn CaptionSource>>`:
    - `SttBackend::LiveCaptions` → `None` (호출자가 기존 `LiveCaptionsSource` 사용).
    - `SttBackend::OpenAi`:
      - 키 없음 → `Some(Box::new(UnavailableCaptionSource::new("OpenAI API key required for OpenAI Realtime captions (set key in Settings or OPENAI_API_KEY).")))`
      - `gate.subscribe_stt_audio()` 없음 → `UnavailableCaptionSource`
      - 정상 → `OpenAiSttSource::new(key, SttConfig { model: config.stt_model.clone(), terms }, rx, clock)`.
    - `SttBackend::Soniox`:
      - `std::env::var("SONIOX_API_KEY")` (trim, 비어있지 않을 때) 없으면 `UnavailableCaptionSource::new("Set SONIOX_API_KEY environment variable to use Soniox captions.")`.
      - 정상 → `SonioxSttSource::new(key, SttConfig { model: config.stt_model.clone(), terms }, rx, clock)`.
  - `pub fn save_stt_backend(data_dir: &Path, backend: SttBackend) -> Result<(), String>`: `update_config_keys(data_dir, &[("stt_backend", serde_json::Value::String(backend.as_str().to_string()))])`.
  - `start_gated_inner`: `cfg.config.stt_backend.is_streaming()`이면 `gate.set_stt_needs_audio(true)` 호출 후 `reconcile_mic_effect()` 실행.

### 2.2 `crates/rtt-tui`
- **CLI (`cli.rs`, `main.rs`, `runner.rs`)**:
  - `--stt <backend>` 플래그 파싱 (`SttBackend::parse`: `live-captions`, `openai`, `soniox`).
  - `USAGE` / `help_text()`에 `--stt <backend>  Caption engine: live-captions, openai, soniox (this run only)` 추가.
  - `TuiLaunchConfig.stt_override: Option<SttBackend>` 추가. `--stt` 지정 시 실행 중에만 `assembly_cfg.config.stt_backend`를 덮어쓰고 `config.json`에는 저장하지 않음.
- **캡션 소스 조립 (`runner.rs`)**:
  - `assembly_cfg.config.stt_backend.is_streaming()`이면 `source_factory`가 `build_streaming_caption_source(...)`를 호출해 `OpenAiSttSource` / `SonioxSttSource` / `UnavailableCaptionSource`를 반환 (`make_caption_source` / `LiveCaptionsSource`를 호출하지 않아 `LiveCaptions.exe`가 절대 실행되지 않음!).
  - `SttBackend::LiveCaptions`이면 기존 `make_caption_source(...)` 100% 그대로 유지.
  - 스트리밍 STT 활성 시 `onboarding` / `first_run`이 Windows Live Captions 미지원 경고를 띄우지 않도록 처리(필요한 최소 조건만).
- **Settings (`screens/settings/`)**:
  - `Language` 섹션에 `Caption engine` 행 추가(`Speaker voices` 패턴 그대로 재사용!):
    - 값 표시: `Live Captions` / `OpenAI Realtime` / `Soniox` + 현재 실행 중인 엔진과 다르면 ` (next launch)`.
    - Enter / 좌우 / 더블클릭으로 `SttBackend::next()` 순환 → `runner.rs`가 `save_stt_backend(data_dir, backend)` 호출.
  - 스트리밍 STT 실행 중일 때 `Caption language` 행(및 `F10` 팝업/상태 표시)에서 `Auto` 표시 및 Live Captions 언어 전환 비활성/무시 (`Translate to`는 정상 작동).
- **기존 Settings 행 수 증가에 따른 테스트·골든 맞춤**: `W3-m3-wire-ui`와 동일하게 기존 의도를 유지하며 인덱스/높이/골든(`RTT_UPDATE_CAPTURES=1`) 갱신.

### 2.3 `README.md`
- `### Streaming STT (multilingual auto-detect)` 섹션 추가(ASCII-only):
  - 기본값 Windows Live Captions(무료·로컬) 유지, `rtt --stt openai` / `rtt --stt soniox` 또는 `F1` Settings → `Caption engine` 전환.
  - OpenAI Realtime(`gpt-4o-mini-transcribe`, 기존 OpenAI 키 재사용, ~$0.18/hr, `server_vad`) 및 Soniox(`stt-rt-v6`, `SONIOX_API_KEY`, ~$0.12/hr) 안내.
  - `Translate to`와 같은 언어 발화는 번역 생략(원문 1줄 표시), 3초 무음 시 송신 일시 정지(유휴 과금 방지), M1 `glossary.json` 자동 반영, `config.json` `stt_backend` / `stt_model` 안내.
- CLI 옵션 목록에 `--stt` 추가.

### 2.4 테스트 & 최종 검증
- `rtt-runtime` 테스트:
  - `gate.rs`: `Mic: Off` + `diarization=false` + `stt_needs_audio=true` → `start_system_only()` 1회, `start()` 0회, `Mic: On` → `start()`, Live Captions 레지스트리 미기록 확인.
  - `assembly.rs`: `build_streaming_caption_source`가 OpenAI 키 누락/Soniox 키 누락 시 `UnavailableCaptionSource` 반환, `LiveCaptions`일 때 `None` 반환.
- `rtt-tui` 테스트:
  - `cli.rs`: `--stt openai`, `--stt soniox`, `--stt live-captions`, 잘못된 값 에러 확인.
  - `tests/m4_stt_ui_tests.rs`: Settings `Caption engine` 순환 + `(next launch)` 표시 + 저장 값 확인, 스트리밍 STT 활성 시 `Caption language` `Auto` 표시 확인.
- 전체 검증 (루트 `C:\Users\user\source\RTT\.worktrees\w4`에서):
  1. `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1` → `ALL CHECKS PASSED`
  2. `cargo build --release -p rtt-tui` (루트 `.cargo/config.toml` `+crt-static` 적용 확인)
  3. `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check-imports.ps1 target/release/rtt.exe` → exit 0 + 전체 DLL 목록 및 정확한 바이트 크기 기록.

## 3. 완료 보고 (`reports/W3-m4-wire-ui.md`)
1. 첫 줄 완료 여부 + 커밋 해시
2. `Core: estimated 190, actual M. Added: code X lines, tests Y lines.`
3. Added guards 표, Left out 목록, Objections(있으면)
4. 검증 결과: `scripts/check.ps1`, `target/release/rtt.exe` 바이트 크기(v0.14.0 `12,662,784` bytes 대비 증분 포함), `check-imports.ps1` exit 0 및 전체 DLL 목록.
5. `stackbite-room report --state completed --message-file <요약파일>` 전송.
