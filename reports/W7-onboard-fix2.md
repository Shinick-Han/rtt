# W7 Report — ONBOARD-FIX2 (0.3.1 단일 npm 패키지, 설치 스크립트 제거)

## 1. 변경 요약 (`onboard-plan` 10장 S-1~S-7)

- **버전 (S-4)**: `Cargo.toml` `[workspace.package] version = "0.3.1"` (`Cargo.lock` 버전 반영만). `target\release\rtt.exe --version` → `rtt 0.3.1`.
- **단일 패키지 `package.json` (S-1)**:
  - `"bin": { "rtt": "bin/rtt.exe" }`
  - `"files": ["bin/rtt.exe", "README.md", "LICENSE"]`
  - `optionalDependencies` 제거, `scripts`에서 `postinstall` 제거(`preinstall`/`install`/`postinstall`/`prepare` 없음; 개발용 `sync-version`, `build:npm`만 유지). `license: "MIT"`, `os: ["win32"]`, `cpu: ["x64"]`, `engines.node: ">=18"`, `description` 유지.
- **스크립트·문서·무시 목록 (S-2, S-3, S-4, S-6)**:
  - `scripts/build-npm.mjs`: `scripts/check-imports.ps1` 통과한 `target/release/rtt.exe`를 저장소 루트 `bin/rtt.exe`로 복사(루트 `LICENSE` 존재 확인).
  - `scripts/sync-version.mjs`: 루트 `package.json` 단독 동기화(CRLF 무관 비교 및 기존 줄바꿈 유지).
  - `scripts/npm-smoke.ps1`: 단일 tarball 오프라인 설치·직접 exe shim 검증·Node 제외 PATH 실행·tarball 매니페스트 무설치 스크립트 검증·레지스트리 `0.3.0 → 0.3.1` 업그레이드 검증(S-5 ①~⑤).
  - `.gitignore`: `npm/rtt-win32-x64/bin/`, `npm/rtt-win32-x64/LICENSE` 제거, `bin/rtt.exe` 추가.
  - `README.md`: Node.js는 설치·업데이트에만 쓰이고 실행 시 `rtt.exe`가 직접 실행된다는 안내 및 업데이트 전 실행 중인 `rtt` 종료 안내 추가.
  - `tests/npm-launcher.test.mjs`: 삭제된 `postinstall` 테스트 제거, S-1 `package.json` 모양·`build-npm.mjs` 복사 대상(`bin/rtt.exe`)·루트 단독 `sync-version --check` 및 CRLF 매니페스트 테스트 작성(S-T1).

### 1.1 바꾼 파일 목록
- `.gitignore`
- `Cargo.toml` (버전 `0.3.0` → `0.3.1`)
- `Cargo.lock` (워크스페이스 크레이트 버전 반영)
- `package.json`
- `README.md`
- `scripts/build-npm.mjs`
- `scripts/sync-version.mjs`
- `scripts/npm-smoke.ps1`
- `tests/npm-launcher.test.mjs`
- `crates/rtt-tui/tests/onboard_ui_tests.rs` (**오케스트레이터 질문 승인**: 638·1037행의 하드코딩 리터럴 `"rtt 0.3.0"` 두 곳만 `rtt_runtime::APP_VERSION`으로 변경; 그 외 변경 없음)
- `reports/W7-onboard-fix2.md`

### 1.2 지운 파일 목록 (S-2)
- `bin/rtt.js`
- `scripts/postinstall.mjs`
- `npm/rtt-win32-x64/package.json` (및 `npm/` 디렉터리 전체 삭제)

---

## 2. Tarball 크기와 `npm pack --dry-run` 파일 목록 (S-T2)

- **패키지**: `@bitefoundry/rtt@0.3.1` (`bitefoundry-rtt-0.3.1.tgz`)
- **압축 tarball 크기**: `3,658,256 bytes` (3.7 MB), 압축 해제 크기: `8.9 MB`
- **`npm pack . --dry-run` 파일 목록 (총 4개)**:
  1. `LICENSE` (1.1 kB)
  2. `README.md` (3.7 kB)
  3. `bin/rtt.exe` (8.9 MB — `8,864,256 bytes`, `scripts/check-imports.ps1` 통과, 동적 CRT 0건)
  4. `package.json` (510 B)

---

## 3. 연기 시험 결과 (`scripts/npm-smoke.ps1`, S-5 ①~⑤)

모든 설치는 임시 스크래치 `npm_config_prefix`·`npm_config_cache`에서만 수행했고 종료 시 스크래치 폴더를 삭제했다(사용자 전역 npm 폴더 `%APPDATA%\npm` 및 사용자 PATH 미접촉).

| 항목 | 검증 내용 | 결과 |
|---|---|---|
| S-5 ① | 단일 루트 tarball(`bitefoundry-rtt-0.3.1.tgz`, `3,658,256 bytes`)을 `npm pack` 후 스크래치 prefix 1에 오프라인 전역 설치(`npm install -g --offline --no-audit --no-fund`) | **통과** (`added 1 package in 659ms`) |
| S-5 ② | `rtt.cmd`, `rtt.ps1`, `rtt`(POSIX) 세 shim이 `bin\rtt.exe`(`bin/rtt.exe`)를 직접 호출하며 실행 본문에 `node`/`rtt.js` 없음(`rtt.ps1`의 npm `cmd-shim` 템플릿 주석 줄 제외) | **통과** |
| S-5 ③ | `rtt.cmd --version`과 `rtt.ps1 --version` 모두 `rtt 0.3.1`(exit 0); `PATH`에서 Node를 완전히 제거한 상태에서도 동일하게 `rtt 0.3.1`(exit 0) | **통과** |
| S-5 ④ | tarball 안 `package/package.json`에 `preinstall`/`install`/`postinstall`/`prepare` 및 `optionalDependencies` 없음 | **통과** |
| S-5 ⑤ | 스크래치 prefix 2에 레지스트리 `@bitefoundry/rtt@0.3.0`(`--allow-scripts=@bitefoundry/rtt`) 설치 확인(`rtt 0.3.0`, `rtt-win32-x64` 1개 존재) → 로컬 `0.3.1` tarball 업그레이드 설치(`removed 1 package, and changed 1 package in 605ms`) → 직접 exe shim·`rtt 0.3.1`(Node 없는 PATH 포함)·`@bitefoundry/rtt-win32-x64` 0개 확인 | **통과** |

---

## 4. 실행한 명령과 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w7\target`
- `git merge main` → `904ca59` fast-forward 병합
- `cargo build --release -p rtt-tui` → 통과 (`target\release\rtt.exe`, `8,864,256 bytes`)
- `.\target\release\rtt.exe --version` → `rtt 0.3.1` (exit 0)
- `.\scripts\check-imports.ps1 target\release\rtt.exe` → 통과 (exit 0, 15 DLLs, 동적 CRT 0건)
- `node --test "tests/*.test.mjs"` (S-T1) → **4 passed, 0 failed**
  - 참고: 이 PC의 Node.js v24.19.0에서 `node --test tests/`는 디렉터리 인자 비지원으로 `MODULE_NOT_FOUND`가 나므로 글롭 `node --test "tests/*.test.mjs"`로 실행.
- `.\scripts\npm-smoke.ps1` (S-T2) → `NPM SMOKE TEST PASSED` (S-5 ①~⑤ 전부 통과)
- `npm pack . --dry-run` → 4개 파일(`LICENSE`, `README.md`, `bin/rtt.exe`, `package.json`), 3.7 MB 확인
- `cargo fmt && .\scripts\check.ps1` (S-T3):
  - `cargo fmt --check` → 통과
  - `cargo clippy --workspace --all-targets -- -D warnings` → 통과 (경고 0)
  - `cargo test --workspace` → **447 passed, 0 failed, 12 ignored** (총 459개)
  - `node scripts/sync-version.mjs --check` → `[sync-version] package.json version is 0.3.1` (통과)
- `npm publish`/`npm deprecate`/`npm login`/`npm access`, push, 사용자 전역 npm/PATH/`%LOCALAPPDATA%\RTT` 쓰기, 창/소리 실행: **0회**.

---

## 5. 미검증 항목

- **미검증**: `0.3.1`의 실제 npm 레지스트리 공개 및 공개 후 레지스트리에서 직접 받는 `npm i -g @bitefoundry/rtt@0.3.1`, `@bitefoundry/rtt-win32-x64` deprecate 표시 (10.3 오케스트레이터 범위).
- **미검증**: 다른 PC 또는 신규 Windows 사용자 계정에서의 TTY 실기 실행 (P-O1 범위).

---

## 6. FIX2b 후속 수정 (`scripts/npm-smoke.ps1` Windows bsdtar 명시 호출)

- **원인**: Git Bash 부모 프로세스(`PATH`에 `/usr/bin/tar` 우선)에서 실행 시 Check 4의 `tar -xzOf`가 GNU tar로 해석되어 `C:\...` 경로를 원격 호스트로 오인하고 실패(`exit=2`).
- **수정**: `scripts/npm-smoke.ps1` Check 4에서 `(Join-Path $env:SystemRoot 'System32\tar.exe')`를 명시적으로 호출하고 파일이 없으면 명확한 오류를 던지도록 변경(그 외 변경 없음).
- **검증**:
  - PowerShell 7 (`.\scripts\npm-smoke.ps1`) → `NPM SMOKE TEST PASSED` (S-5 ①~⑤ 전부 통과)
  - Git for Windows Bash (`& 'C:\Program Files\Git\bin\bash.exe' -lc 'which tar; powershell -NoProfile -ExecutionPolicy Bypass -File scripts/npm-smoke.ps1'`, `which tar` = `/usr/bin/tar`) → `NPM SMOKE TEST PASSED` (exit 0, S-5 ①~⑤ 전부 통과)
