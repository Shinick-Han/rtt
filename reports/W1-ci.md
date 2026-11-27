# W1 CI-M1 보고서

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- 브랜치: `rtt/w1-ci`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`
- 생성 파일(소유 경로 내):
  - `.github/workflows/release.yml`
  - `release-notes/README.md`
  - `reports/W1-ci.md`

## 1. 완료한 작업 항목과 미완료 항목

### 완료
1. `.github/workflows/release.yml` 작성 (`docs/ci-plan.md` 2장 C-1~C-5 준수).
2. `release-notes/README.md` 작성 (`docs/ci-plan.md` 3장 규칙, 영문; 버전 노트는 생성하지 않음).
3. 로컬 검증 수행:
   - PyYAML(`yaml.safe_load`) 구문 파싱 및 정적 가드 검사(`secrets.*` 0건, `--provenance` 0건, `NODE_AUTH_TOKEN`/`NPM_TOKEN`/`.npmrc` 0건).
   - workflow의 실제 PowerShell 조각을 YAML에서 추출해 1단계(태그/노트), npm 버전 체크, 3~8단계(릴리스 빌드, `build-npm.mjs` + `check-imports.ps1`, `--version`, `npm-smoke.ps1`, `npm pack --dry-run --json` 파일 목록, `SHA256SUMS.txt` + `GITHUB_STEP_SUMMARY`), 10단계(로컬 stub `gh.cmd`로 제목/노트 생성만 검증) 실행 확인.
   - 실패 케이스 검증: 태그 불일치(`v0.4.9`, 대소문자 `V0.5.0`), `release-notes/v0.5.0.md` 누락, 첫 줄 제목 형식 위반, 바이너리 버전 불일치(`9.9.9`), `npm pack` 파일 누락(`bin/rtt.exe` 없음) 및 추가 파일(`EXTRA.txt`) 모두 비정상 종료(exit 1) 확인.
4. 금지 사항 준수: `git push`, `gh` Actions 실행, `npm publish/login/access/trust`, repository secret 생성, 전역 도구 설치 모두 미실행.
5. `pwsh -NoProfile -File scripts/check.ps1` 통과 확인.

### 미완료 / 미검증
- `actionlint`: 이 PC에 미설치(전역 설치 금지 규칙에 따라 설치하지 않음) — **미검증**. 대신 PyYAML 파싱과 아래 3장의 workflow 구조 설명으로 대체.
- GitHub Actions 실제 실행(`workflow_dispatch` dry-run, OIDC `npm publish --access public`, 실제 `gh release create`): 작업자 금지 범위 — **미검증**(오케스트레이터 6장 검증 단계 대상).

## 2. `check.ps1` 실행 결과

실행 명령: `pwsh -NoProfile -File scripts/check.ps1` (exit 0)

마지막 출력:
```text
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.5.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 113 files
ALL CHECKS PASSED
```

## 3. 인수 기준별 통과 여부와 측정값

| 기준 | 결과 | 근거 / 측정값 |
|---|---|---|
| C-1 트리거 및 dry-run 안전장치 | 통과(정적 확인) | `push.tags: ['v*']`, `workflow_dispatch.inputs.dry_run` (`boolean`, `default: true`). 1·9·10단계 모두 `if: github.event_name == 'push' && github.ref_type == 'tag'`로 제한해 `workflow_dispatch`에서 `dry_run: false`이거나 태그 ref로 수동 실행해도 배포하지 않음 |
| C-2 실행 환경 및 권한 | 통과(정적 확인) | 단일 job `release`, `runs-on: windows-latest`. 최상위 `permissions: { contents: read }`, job `permissions: { contents: write, id-token: write }` |
| C-3 도구 설정 | 통과(정적+로컬 확인) | `actions/checkout@v5`, `dtolnay/rust-toolchain@master`(`toolchain: '1.99.1'`, `components: rustfmt, clippy`), `Swatinem/rust-cache@v2`, `actions/setup-node@v6`(`node-version: 24`, `registry-url` 미설정), `actions/upload-artifact@v4`. npm >= 11.5.1 검사 로컬 통과(`npm 11.17.0`, exit 0) |
| C-4.1 태그·notes 검증 | 통과(로컬 확인) | YAML에서 추출한 스크립트 실행: `v0.4.9` 불일치(exit 1), `V0.5.0` 대소문자 불일치(exit 1), `release-notes/v0.5.0.md` 누락(exit 1), `# ` 없는 첫 줄(exit 1), 정상 `v0.5.0` + `# live notes`(exit 0) |
| C-4.2 `scripts/check.ps1` | 통과 | exit 0 (`ALL CHECKS PASSED`, 113 files Hangul 0건, version 0.5.0) |
| C-4.3 `cargo build --release -p rtt-tui` | 통과 | exit 0, 소요 74.6s (`rustc 1.99.1`) |
| C-4.4 `node scripts/build-npm.mjs` | 통과 | exit 0, `bin/rtt.exe` 9,527,296 bytes (`scripts/check-imports.ps1` 포함) |
| C-4.5 `bin/rtt.exe --version` | 통과 | 정상 `rtt 0.5.0` 일치(exit 0), 임시 `package.json` `9.9.9` 불일치 실패(exit 1) |
| C-4.6 `scripts/npm-smoke.ps1` | 통과 | exit 0, 5/5 항목 통과(`bitefoundry-rtt-0.5.0.tgz` 3,923,429 bytes, 0.3.0→0.5.0 업그레이드 포함) |
| C-4.7 `npm pack --dry-run --json` 파일 4개 검증 | 통과 | 정상 `LICENSE, README.md, bin/rtt.exe, package.json` 통과(exit 0). `bin/rtt.exe` 누락 실패(exit 1), `EXTRA.txt` 추가 실패(exit 1). `[System.StringComparer]::Ordinal` 정렬·비교로 로케일 무관 |
| C-4.8 `SHA256SUMS.txt` · summary · artifact | 통과(로컬 생성) / 미검증(Actions upload) | 로컬 `SHA256SUMS.txt`: `75c4aa542faba8cf78da4d76460ce30dc8a1c9fc65c9e01c5dfa8a7d3a34b0ba  rtt.exe` (74 bytes, UTF-8 no-BOM, LF). `GITHUB_STEP_SUMMARY` 출력 확인. `actions/upload-artifact@v4` 실제 업로드는 Actions 미검증 |
| C-4.9 `npm publish --access public` | 미검증(실행 금지) | 정적 확인: 태그 push 조건, `--provenance` 없음, 토큰/`NODE_AUTH_TOKEN`/`.npmrc` 없음 |
| C-4.10 `gh release create` | 부분 통과(로컬 stub) / 미검증(실제 API) | 로컬 stub `gh.cmd`로 호출 인자 확인: `release create v0.5.0 release-staging/rtt.exe release-staging/SHA256SUMS.txt --title "rtt 0.5.0 — live notes" --notes-file .../release-staging/release-notes.md`, 본문 끝 `SHA256 (\`rtt.exe\`): \`<hash>\`` 추가 확인 |
| C-5 비밀값 없음 | 통과(정적 확인) | `secrets.*` 0건, `${{ github.token }}`만 `GH_TOKEN`에 사용 |
| YAML 파싱 (`actionlint` 대체) | 통과(PyYAML) / `actionlint` 미검증 | `python` `yaml.safe_load` 통과(최상위 키 `name`, `on`, `permissions`, `env`, `jobs`; `jobs.release.steps` 16개) |

### `.github/workflows/release.yml` 구조 요약 (`actionlint` 미검증 대체)
- 최상위: `name: Release`, `on` (`push.tags: ['v*']`, `workflow_dispatch.inputs.dry_run`), `permissions: { contents: read }`, `env: { CARGO_TERM_COLOR: always }`.
- 단일 job `release` (`runs-on: windows-latest`, `permissions: { contents: write, id-token: write }`), 총 16개 step:
  1. `Checkout` (`actions/checkout@v5`)
  2. `Verify tag and release notes` (태그 push 전용, fail-fast)
  3. `Install Rust toolchain` (`dtolnay/rust-toolchain@master`, `1.99.1`, `rustfmt, clippy`)
  4. `Cache Cargo artifacts` (`Swatinem/rust-cache@v2`)
  5. `Setup Node.js` (`actions/setup-node@v6`, `24`)
  6. `Ensure npm supports Trusted Publishing (>= 11.5.1)`
  7. `Run quality checks` (`scripts/check.ps1`)
  8. `Build release binary` (`cargo build --release -p rtt-tui`)
  9. `Stage npm binary and verify PE imports` (`node scripts/build-npm.mjs`)
  10. `Verify staged binary version` (`bin/rtt.exe --version` == `rtt <version>`)
  11. `Run npm smoke test` (`scripts/npm-smoke.ps1`)
  12. `Verify npm pack file list` (`npm pack --dry-run --json` 정확히 4개)
  13. `Stage release files and compute SHA256` (`release-staging/rtt.exe`, `SHA256SUMS.txt`, `GITHUB_STEP_SUMMARY`)
  14. `Upload release artifacts` (`actions/upload-artifact@v4`, dry-run 포함)
  15. `Publish to npm via Trusted Publishing (OIDC)` (태그 push 전용, `npm publish --access public`)
  16. `Create GitHub Release` (태그 push 전용, `GH_TOKEN: ${{ github.token }}`, `gh release create`)

## 4. 계약에서 벗어난 점, 임시 우회

- **계약 이탈 없음**. 아래 구현 세부 사항을 명시한다:
  1. `dtolnay/rust-toolchain`은 `@master` + `with.toolchain: '1.99.1'`을 사용했다(`@1.99.1` ref 유무와 무관하게 패치 버전을 안정적으로 고정).
  2. C-4.1(태그·notes 검증)을 `checkout` 직후(Rust/Node 설치 전)에 배치하고 첫 줄 `# <제목>` 형식까지 사전 검사해, 태그 오타·notes 누락·제목 형식 오류 시 빌드·npm 배포 전에 즉시 실패하도록 했다.
  3. C-4.10과 3장("SHA256 줄은 workflow가 notes 끝에 덧붙인다")을 함께 만족하기 위해, 추적 중인 `release-notes/<태그>.md`를 수정하지 않고 `release-staging/release-notes.md`를 생성해 첫 줄 `# <제목>`(`--title`에 이미 반영)과 선행 빈 줄을 제거한 본문 끝에 ``SHA256 (`rtt.exe`): `<hash>` ``를 붙여 `--notes-file`로 전달한다.

## 5. 열린 질문

- 없음. 오케스트레이터는 `main` 병합·push 후 `gh workflow run release.yml`(dry-run)로 1~8단계 및 artifact 해시를 확인한 뒤 5장의 `npm trust github` 등록과 첫 태그 배포를 진행하면 된다.
