# W7 Report — ONBOARD-M0 (계약 3.1~3.4, `crt-static`, `0.3.0`, npm 패키지, 자리·배선)

## 0. M1 작업자용 배선·시그니처 변경 요약 (`onboard-plan` 3.4)

M1(W7·W9·W6 병렬)에서는 아래 배선과 시그니처를 그대로 사용한다.

- **`run_tui_app` (`crates/rtt-tui/src/runner.rs`)**:
  - `key_store: Arc<dyn KeyStore>` 인자를 `data_dir` 바로 뒤에 추가:
    ```rust
    pub fn run_tui_app(
        data_dir: &Path,
        key_store: Arc<dyn KeyStore>,
        key_source: KeySource,
        launch: TuiLaunchConfig,
        make_caption_source: impl Fn(
                &Config,
                Arc<dyn Clock>,
                Arc<MicCaptionsSwitch>,
                Arc<CaptionLocaleSwitch>,
            ) -> Box<dyn CaptionSource>
            + Send
            + 'static,
    ) -> Result<(), TuiError>
    ```
  - 내부 순서: `prepare_assembly(data_dir, key_store.as_ref(), key_source.clone())` → `SettingsController::new(...)`를 **런타임 시작 전** 생성 → `AssembledRuntime::start_gated(...)` → `run_tui_loop_with_backends(..., Box::new(prepared.controller), Box::new(settings_controller))`.
  - `crates/rtt-tui/src/main.rs`에서 `Arc::new(CredentialKeyStore)`를 넘긴다.
  - 추가 함수/타입: `run_tui_loop_with_backends(..., Box<dyn SessionBackend>, Box<dyn SettingsBackend>)` 및 `NoopSettingsBackend` (`run_tui_loop_with_backend`는 기존 호출부 호환을 위해 `NoopSettingsBackend`로 위임).
- **`PipelineDeps` (`crates/rtt-pipeline/src/runtime.rs`)**:
  - 필드 변경: `pub has_api_key: bool` → `pub llm_available: Arc<dyn LlmAvailability>` (`PipelineDeps::production` 기본값 `Arc::new(FixedAvailability(true))`).
  - 빌더 변경: `with_api_key_state(bool)` → `pub fn with_llm_available(mut self, llm_available: Arc<dyn LlmAvailability>) -> Self`.
  - M0에서는 `spawn_pipeline_with_speaker`와 `PipelineDriver::new_with_speaker`가 시작 시 `deps.llm_available.available()`을 1회 읽어 기존 동작을 유지한다(M1 W9에서 요청 직전 조회로 교체).
- **`AssembledRuntime::start_gated` 및 `prepare_assembly` (`crates/rtt-runtime/src/assembly.rs`)**:
  - `AssembledRuntime::start_gated` 외부 시그니처는 유지:
    `pub fn start_gated(cfg: AssemblyConfig, make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send>, ui_sink: Arc<dyn UiSink>, gate: Arc<SharedEngineGate>) -> io::Result<(Self, UiCommandSink)>`
  - `AssemblyConfig.has_api_key: bool` → `pub llm_available: Arc<dyn LlmAvailability>`.
  - `prepare_assembly` 시그니처 및 반환형 변경:
    `pub fn prepare_assembly(data_dir: &Path, key_store: &dyn KeyStore, key_source: KeySource) -> PreparedAssembly`
    (`PreparedAssembly { pub assembly: AssemblyConfig, pub llm_switch: Arc<LlmSwitch>, pub initial_key: Option<KeyHint> }`).
  - 내부 배선: `resolve_key` → `LlmSwitch::new(client)` → `AssemblyConfig`의 `translator`, `reply_suggester`, `llm_available` 세 필드 모두에 같은 `Arc<LlmSwitch>` 주입.
  - `start_gated` 내부에서 `.with_llm_available(cfg.llm_available)`로 `PipelineDeps`에 연결.
- **`SettingsController` 생성 (`crates/rtt-session/src/settings.rs`)**:
  ```rust
  pub fn new(
      data_dir: PathBuf,
      config: Config,
      key_store: Arc<dyn KeyStore>,
      key_source: KeySource,
      llm_switch: Arc<LlmSwitch>,
      initial_key: Option<KeyHint>,
  ) -> Self
  ```
  - `SettingsBackend` 구현(M0 자리: `send` 시 현재 `SettingsUpdate::Status`만 큐에 넣음).
- **`rtt-runtime`·`rtt-captions` 3.4 자리**:
  - `rtt-runtime`: `pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");`, `rtt_runtime::credential::CredentialKeyStore` (M0: `load`=`Ok(None)`, `save`/`delete`=`Ok(())`), `Cargo.toml`에 `windows` feature `Win32_Security_Credentials` 추가.
  - `rtt-captions::first_run`: `LiveCaptionsAvailability`, `live_captions_availability()` (M0: `Ready`), `ConsentProgress`, `ConsentHelper::{start, poll, finish}` (M0: `poll`=`Ready`).

---

## 1. 바뀐 계약 목록 (3.1~3.4)

- **`crates/rtt-core` (`CONTRACT_VERSION`: 4 → 5, 3.1)**:
  - 새 모듈 `provider.rs` 및 루트 재수출: `Provider` (`PRESETS`, `code`, `from_code`, `label`, `base_url`, `key_page`, `detect`), `KeyOrigin`, `SecretText` (`new`, `expose`, `last4`, redacted `Debug`, `Display`/`Serialize` 없음), `ModelKind`, `ModelPurpose`, `ModelInfo`, `LlmAvailability`, `FixedAvailability`.
  - `Config`: `pub provider: Provider` (기본 `OpenAi`), `Config::effective_api_base(&self) -> String`.
  - 참고: Anthropic `key_page`는 공식 콘솔 경로 `https://platform.claude.com/settings/keys`로 넣어 두었으며 M1에서 목록 API 헤더와 함께 공식 문서를 재확인해 기록한다.
- **`crates/rtt-llm` (3.2)**:
  - `KeyStore` trait, `StoredKey`, `KeyStoreError`, `MemoryKeyStore`, `ResolvedKey`, `resolve_key` (C-9 우선순위), `PROVIDER_MISMATCH_NOTICE`.
  - `ApiKey::from_secret(&SecretText) -> ApiKey`, `ApiKey::last4(&self) -> String`.
  - `LlmSwitch` (`new`, `replace`, `Translator`, `ReplySuggester`, `LlmAvailability`).
  - `pub mod catalog`: `ModelCatalog`, `Probe`, `CatalogError`, `list_models`, `probe_model` (M0 자리).
  - `OpenAiClient::with_timeouts`가 `config.effective_api_base()`를 사용하도록 변경 (`tests/llm_tests.rs`의 목 서버 테스트에 `provider: Provider::Custom` 보충).
  - `Cargo.toml`에 워크스페이스 기존 의존성 `thiserror.workspace = true` 연결(신규 외부 crate 없음).
- **`crates/rtt-session-core` (`SESSION_CONTRACT_VERSION`: 3 → 4, 3.3)**:
  - `SettingsCommand` (serde 없음, 수동 redacted `Debug`), `SettingsTask`, `KeyHint`, `SettingsStatus`, `SettingsUpdate`, `SettingsBackend`. `SessionCommand`/`SessionUpdate` 변경 없음.
- **`crates/rtt-store` (3.1 / K-3)**:
  - `parse_config_str`에서 `provider`를 읽고, `provider` 키가 없으면서 `api_base`가 OpenAI 기본값(`https://api.openai.com/v1`)과 다르면 `Provider::Custom`으로 읽는다(옛 설정 호환).
- **버전·CLI·문서 (4.1 B-2, B-3)**:
  - `[workspace.package] version = "0.3.0"`.
  - `rtt --version`: 단일 실행 잠금·TTY 확인·로그 초기화 전에 `rtt 0.3.0` 한 줄을 출력하고 종료 코드 0으로 종료(`CliArgs.version`, `USAGE` 갱신).
  - 루트 `README.md`(한국어, 사용자명·로컬 경로·비공개 저장소 URL·배지·이모지 없음) 및 루트 `LICENSE`(`UNLICENSED`, 권리 유보) 작성.

---

## 2. 테스트 수 변화 및 규칙 ↔ 테스트 표

### 2.1 Rust 워크스페이스 테스트 수
- **이전 (`743dee9`)**: 총 **419**개 (`409 passed`, `0 failed`, `10 ignored`)
- **이후**: 총 **428**개 (`418 passed`, `0 failed`, `10 ignored`) — 순변화 **+9** (삭제 0, 추가 9)

추가한 Rust 테스트 (9개):
1. `rtt_core::provider::tests::k1_provider_roundtrip_presets_and_detect` (K-1)
2. `rtt_core::provider::tests::k2_secret_text_debug_redacts_and_last4_masks_short` (K-2)
3. `rtt_core::provider::tests::fixed_availability_implements_llm_availability` (3.1)
4. `rtt_core::config::tests::k3_effective_api_base_uses_preset_or_custom_api_base` (K-3)
5. `rtt_session_core::tests::k2_settings_command_debug_never_prints_secret` (K-2)
6. `rtt_llm::keystore::tests::k2_stored_key_and_api_key_from_secret_never_expose_secret_in_debug` (K-2)
7. `rtt_llm::keystore::tests::memory_key_store_roundtrip_and_resolve_key_defaults_to_env_for_openai` (3.2)
8. `rtt_store::store_tests::k3_legacy_config_with_non_default_api_base_loads_as_custom_provider` (K-3)
9. `rtt_tui::integration_tests::b2_version_flag_prints_version_and_exits_zero_without_tty` (B-2)

### 2.2 Node 테스트 및 스크립트 검증
| 항목 | 테스트 / 스크립트 | 결과 |
|---|---|---|
| K-1 | `rtt_core::provider::tests::k1_provider_roundtrip_presets_and_detect` | 통과 |
| K-2 | `k2_secret_text_debug_redacts_and_last4_masks_short`, `k2_stored_key_and_api_key_from_secret_never_expose_secret_in_debug`, `k2_settings_command_debug_never_prints_secret` | 통과 |
| K-3 | `k3_effective_api_base_uses_preset_or_custom_api_base`, `k3_legacy_config_with_non_default_api_base_loads_as_custom_provider` | 통과 |
| B-T1 | `.\scripts\check-imports.ps1 target\release\rtt.exe` | 통과 (exit 0) |
| N-T1 | `tests/npm-launcher.test.mjs` 4건 (dev_repo 건너뜀, 전역 shim `.cmd`/`.ps1`/`rtt` 재작성, 읽기 전용 shim 무실패, symlink/junction 실행) | 통과 (4/4) |
| N-T2 | `node scripts/sync-version.mjs --check` + `tests/npm-launcher.test.mjs` 불일치 실패 검증 | 통과 (1/1) |
| N-T3 | `.\scripts\npm-smoke.ps1` (오프라인 pack·설치·shim·`--version`·Node 비의존 실행) | 통과 (exit 0) |

---

## 3. `crt-static` 전후 `rtt.exe` 크기와 PE Import DLL 목록 (B-1, B-T1)

설정: `.cargo/config.toml`에 `[target.x86_64-pc-windows-msvc] rustflags = ["-C", "target-feature=+crt-static"]` 추가.
측정 방법: `cargo build --release -p rtt-tui` 후 `(Get-Item target\release\rtt.exe).Length` 및 `.\scripts\check-imports.ps1 target\release\rtt.exe`.

| 항목 | 적용 전 (`743dee9`) | 적용 후 (`+crt-static`) | 변화 |
|---|---|---|---|
| `target\release\rtt.exe` 크기 | `8,302,592 bytes` (7.92 MiB) | `8,482,816 bytes` (8.09 MiB) | `+180,224 bytes` (+2.17%) |
| `scripts/check-imports.ps1` 결과 | **실패 (exit 1)** — 동적 CRT 7개 검출 | **통과 (exit 0)** — 동적 CRT 0개 | 통과 |
| Import DLL 수 | 22개 | 15개 | -7개 |

- **적용 전 import DLL (22개)**:
  `ADVAPI32.dll`, `api-ms-win-core-handle-l1-1-0.dll`, `api-ms-win-core-synch-l1-2-0.dll`, `api-ms-win-core-winrt-error-l1-1-0.dll`, `api-ms-win-crt-heap-l1-1-0.dll`, `api-ms-win-crt-locale-l1-1-0.dll`, `api-ms-win-crt-math-l1-1-0.dll`, `api-ms-win-crt-runtime-l1-1-0.dll`, `api-ms-win-crt-stdio-l1-1-0.dll`, `api-ms-win-crt-string-l1-1-0.dll`, `bcrypt.dll`, `bcryptprimitives.dll`, `combase.dll`, `KERNEL32.dll`, `mmdevapi.dll`, `ntdll.dll`, `ole32.dll`, `oleaut32.dll`, `propsys.dll`, `user32.dll`, `VCRUNTIME140.dll`, `WS2_32.dll`
- **적용 후 import DLL (15개)**:
  `advapi32.dll`, `api-ms-win-core-handle-l1-1-0.dll`, `api-ms-win-core-synch-l1-2-0.dll`, `api-ms-win-core-winrt-error-l1-1-0.dll`, `bcrypt.dll`, `bcryptprimitives.dll`, `combase.dll`, `kernel32.dll`, `mmdevapi.dll`, `ntdll.dll`, `ole32.dll`, `oleaut32.dll`, `propsys.dll`, `user32.dll`, `WS2_32.dll`

---

## 4. `notion`에서 가져온 파일과 바꾼 점 (N-1~N-5)

원본 저장소 `C:\Users\user\source\notion`은 읽기 전용으로 참조만 했다.

| 원본 (`notion`) | 대상 (`RTT`) | 바꾼 점 |
|---|---|---|
| `package.json` | `package.json` | 이름 `@bitefoundry/rtt`, 버전 `0.3.0`, `description` 변경, `license: "UNLICENSED"`, `repository` 제거, `os: ["win32"]`, `cpu: ["x64"]`, `bin.rtt = "bin/rtt.js"`, `files`를 `bin/rtt.js`, `scripts/postinstall.mjs`, `README.md`, `LICENSE` 4개로 축소, `optionalDependencies`를 `@bitefoundry/rtt-win32-x64` 하나로 축소 |
| `npm/notion-win32-x64/package.json` | `npm/rtt-win32-x64/package.json` | 이름 `@bitefoundry/rtt-win32-x64`, 버전 `0.3.0`, `license: "UNLICENSED"`, `repository` 제거, `files: ["bin/rtt.exe", "LICENSE"]` |
| `bin/notion.js` | `bin/rtt.js` | 패키지·바이너리·환경 변수(`RTT_BIN_PATH`) 이름을 `rtt`로 변경, `PLATFORM_PACKAGES`를 `win32-x64` 하나로 축소 |
| `scripts/build-npm.mjs` | `scripts/build-npm.mjs` | `x86_64-pc-windows-msvc` 하나만 지원, `verify-glibc` 제거, 복사 전 `scripts/check-imports.ps1` 실행·통과 필수(N-4) |
| `scripts/postinstall.mjs` | `scripts/postinstall.mjs` | `BIN_NAMES = ['rtt']`, 패키지 `@bitefoundry/rtt`·`@bitefoundry/rtt-<platform>-<arch>`, 바이너리 `rtt.exe`로 변경. 개발 저장소 보호(`Cargo.toml`/`.git`), 무실패 예외 처리, `.cmd`/`.ps1`/POSIX shim 재작성 로직 유지 |
| `scripts/sync-version.mjs` | `scripts/sync-version.mjs` | `[package]` 대신 `[workspace.package]`에서 버전을 읽도록 변경(N-3), 단위 테스트용 `syncVersions` export 추가, `scripts/check.ps1`에 `--check` 추가 |
| `tests/npm-launcher.test.mjs` | `tests/npm-launcher.test.mjs` | `rtt` 이름으로 변경하고 전역 prefix의 `rtt.cmd`/`rtt.ps1`/`rtt` 3종 shim 재작성, 읽기 전용 shim 무실패(N-T1), `sync-version --check` 성공/실패(N-T2) 테스트 추가 |

---

## 5. Tarball 크기·파일 목록 및 npm 연기 시험 결과 (N-6, N-T3)

### 5.1 `npm pack --dry-run` 결과
- **`@bitefoundry/rtt-win32-x64@0.3.0`** (`bitefoundry-rtt-win32-x64-0.3.0.tgz`):
  - 압축 tarball 크기: **3,504,334 bytes** (3.5 MB), 압축 해제 크기: 8.5 MB
  - 파일 목록 (3개):
    1. `LICENSE` (146 B)
    2. `bin/rtt.exe` (8.5 MB)
    3. `package.json` (252 B)
- **`@bitefoundry/rtt@0.3.0`** (`bitefoundry-rtt-0.3.0.tgz`):
  - 압축 tarball 크기: **5,483 bytes** (5.5 kB), 압축 해제 크기: 13.9 kB
  - 파일 목록 (5개):
    1. `LICENSE` (146 B)
    2. `README.md` (3.5 kB)
    3. `bin/rtt.js` (1.7 kB)
    4. `package.json` (672 B)
    5. `scripts/postinstall.mjs` (7.9 kB)

### 5.2 오프라인 설치 방법 및 연기 시험 (`scripts/npm-smoke.ps1`)
- **레지스트리 조회 방지 방법**: `npm_config_prefix`와 `npm_config_cache`를 모두 임시 스크래치 폴더로 격리한 뒤, 두 로컬 tarball을 한 명령으로 `npm install -g --offline --no-audit --no-fund <platform.tgz> <root.tgz>`로 함께 설치한다. npm 11.17.0의 Arborist가 `@bitefoundry/rtt`의 `optionalDependencies["@bitefoundry/rtt-win32-x64"]`를 명령에 같이 넘긴 로컬 tarball로 충족하므로 npmjs.org 레지스트리를 조회하지 않고 오프라인으로 설치·`postinstall`까지 완료한다.
- **검증 결과**:
  1. `rtt.cmd`, `rtt.ps1`, `rtt`(POSIX) 세 shim 모두 `rtt.exe`를 직접 호출하며 `node`나 `rtt.js` 참조 없음 (`PASS 1/3`).
  2. `rtt.cmd --version` 출력 `rtt 0.3.0`, 종료 코드 0 (`PASS 2/3`).
  3. `PATH`를 `%SystemRoot%\System32;%SystemRoot%`(Node 없음)로 제한하고 스크래치 설치본의 `node_modules\@bitefoundry\rtt\bin\rtt.js`를 삭제한 상태에서도 `rtt.cmd --version`이 `rtt 0.3.0`(exit 0)으로 실행되어 Node 자식 프로세스 없이 직접 실행됨을 확인 (`PASS 3/3`).
  4. 종료 시 `finally`에서 스크래치 폴더 삭제 및 환경 변수 원복 완료(사용자 전역 npm 폴더 `%APPDATA%\npm` 미접촉).

---

## 6. 실행한 명령과 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w7\target`
- `cargo fmt` → exit 0
- `.\scripts\check.ps1`:
  - `cargo fmt --check` → 통과
  - `cargo clippy --workspace --all-targets -- -D warnings` → 통과 (경고 0)
  - `cargo test --workspace` → **418 passed, 0 failed, 10 ignored**
  - `node scripts/sync-version.mjs --check` → `[sync-version] all package versions are 0.3.0` (통과)
- `cargo build --release -p rtt-tui` → 통과 (`target\release\rtt.exe`, 8,482,816 bytes)
- `.\target\release\rtt.exe --version` → `rtt 0.3.0` (exit 0)
- `.\scripts\check-imports.ps1 target\release\rtt.exe` → 통과 (exit 0, 15 DLLs, 동적 CRT 0건)
- `node --test` 및 `node --test "tests/*.test.mjs"` → **5 passed, 0 failed**
  - 참고: 이 PC의 Node.js v24.19.0에서는 `node --test tests/`처럼 디렉터리 경로를 넘기면 디렉터리 재귀 탐색을 하지 않고 모듈 로드 오류(`MODULE_NOT_FOUND`)가 난다. 인자 없이 `node --test` 또는 글롭 `node --test "tests/*.test.mjs"`를 사용하면 `tests/npm-launcher.test.mjs` 전체가 실행된다.
- `.\scripts\npm-smoke.ps1` → `NPM SMOKE TEST PASSED` (exit 0)
- `npm pack ./npm/rtt-win32-x64 --dry-run` / `npm pack . --dry-run` → 파일 수·크기 확인 완료
- 실제 API 호출, `npm publish`/`npm login`/`npm access`, 창/소리 실행, 사용자 전역 npm/PATH/`%LOCALAPPDATA%\RTT` 쓰기: **0회**.

---

## 7. 미검증 항목

- **미검증**: 실제 TTY 터미널에서 `rtt.exe` 인터랙티브 실행 및 라이브 캡션·오디오·실제 LLM 호출 (M0 범위 외).
- **미검증**: npm 레지스트리 공개 후 다른 PC 또는 신규 Windows 사용자 계정에서의 `npm i -g @bitefoundry/rtt` 및 SmartScreen 동작 (M2 / P-O1 범위).
- **미검증**: `probes/` 디렉터리 하위 독립 프로브 크레이트(워크스페이스 `exclude` 대상, M0 범위 외).
