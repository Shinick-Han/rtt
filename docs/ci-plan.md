# CI 배포 계획 (trusted publishing)

작성 2026-11-27. 목적: `@bitefoundry/rtt`를 GitHub Actions에서 npm trusted publishing(OIDC)으로 올려, 배포할 때마다 사람이 2단계 인증을 승인하지 않게 한다. 참고 구현: `C:\Users\user\source\notion\.github\workflows\release.yml`.

## 1. 범위

- 새 파일 `.github/workflows/release.yml` 하나와 `release-notes/` 폴더 규칙, 이 계획서의 배포 절차.
- 앱 코드(`crates/`), `scripts/`의 기존 동작, `package.json`의 `files`·`bin`은 바꾸지 않는다.
- 저장소는 비공개다. trusted publishing은 되지만 provenance는 생성되지 않으므로 `--provenance`를 쓰지 않는다.

## 2. workflow 계약 (`.github/workflows/release.yml`)

- **C-1 트리거**: `push` 태그 `v*`, 그리고 `workflow_dispatch`(입력 `dry_run`, boolean, 기본 `true`). 수동 실행은 항상 dry-run으로 취급해 올리지 않는다(입력이 false여도 태그가 아니면 올리지 않는다).
- **C-2 실행 환경**: 한 job, `runs-on: windows-latest`(GitHub-hosted, trusted publishing 조건). `permissions`: workflow 기본 `contents: read`, 배포 job에 `contents: write`(release), `id-token: write`(OIDC).
- **C-3 도구**: Rust는 `1.99.1`로 고정(`dtolnay/rust-toolchain`, components `rustfmt, clippy`; 로컬과 같은 버전이어야 clippy `-D warnings` 결과가 같다). `Swatinem/rust-cache`. Node는 `actions/setup-node` 24, npm이 11.5.1 미만이면 `npm install -g npm@latest`. 액션은 메이저 버전 태그로 지정(notion과 같은 수준).
- **C-4 순서** (하나라도 실패하면 이후 단계 없음):
  1. 태그 실행이면 `GITHUB_REF_NAME` == `v<package.json version>` 확인, 그리고 `release-notes/<태그>.md` 존재 확인.
  2. `pwsh -NoProfile -File scripts/check.ps1`
  3. `cargo build --release -p rtt-tui`
  4. `node scripts/build-npm.mjs` (check-imports 포함)
  5. `bin/rtt.exe --version` == `rtt <version>`
  6. `pwsh -NoProfile -File scripts/npm-smoke.ps1`
  7. `npm pack --dry-run --json`의 파일 목록이 정확히 `LICENSE`, `README.md`, `bin/rtt.exe`, `package.json` 네 개인지 확인
  8. `rtt.exe` SHA256을 계산해 `SHA256SUMS.txt`(형식: `<hash>  rtt.exe`)를 만들고 job summary에 적는다. 이 두 파일을 artifact로 올린다(dry-run 포함).
  9. 태그 실행일 때만: `npm publish --access public` (토큰·`NODE_AUTH_TOKEN`·`.npmrc` 쓰기 없음. OIDC로만 인증)
  10. 태그 실행일 때만: `gh release create <태그> rtt.exe SHA256SUMS.txt --title "rtt <version> — <release-notes 첫 줄 제목>" --notes-file release-notes/<태그>.md` (`GH_TOKEN: ${{ github.token }}`). 제목은 notes 파일 첫 줄 `# <제목>`에서 가져온다.
- **C-5 비밀값**: repository secret을 하나도 쓰지 않는다. 로그에 토큰을 출력하지 않는다.

## 3. release-notes 규칙

- `release-notes/vX.Y.Z.md`: 첫 줄 `# <짧은 영어 제목>`(예: `# live notes`), 빈 줄, 본문(영어, 지금 릴리스 본문 형식: 변경 목록, Install/Update 줄). SHA256 줄은 workflow가 notes 끝에 덧붙인다.
- 기존 릴리스(`v0.5.0` 등)의 노트를 소급해 만들지 않는다.

## 4. 배포 절차 (오케스트레이터, 이 계획 이후)

1. 버전 올림(`Cargo.toml` + `node scripts/sync-version.mjs`), `release-notes/vX.Y.Z.md` 작성, 로컬 `check.ps1`, 사용자에게 파일 목록 확인(파일 4개 고정이면 변경 없음을 알린다).
2. `main` push → `git tag vX.Y.Z` → 태그 push. Actions 결과 확인.
3. 레지스트리에서 스크래치 설치로 확인(실행 명령이 exe 직접 호출, `--version`, 해시가 release의 `SHA256SUMS.txt`와 같음).
4. 이 PC `npm update -g @bitefoundry/rtt`(rtt 종료 확인 후).

## 5. 일회성 설정 (사용자 승인 필요)

- `npm trust github @bitefoundry/rtt --file release.yml --repo Shinick-Han/rtt --allow-publish -y` — 웹 2단계 인증 1회. TTY가 필요하므로 Stackbite 터미널 Seat에서 실행하고 승인 주소를 Aside로 연다.
- 등록 뒤 첫 OIDC 배포가 늦어지면 설정이 만료될 수 있으므로(npm 문서: 2일), 등록은 첫 태그 배포 직전에 한다.
- 선택: 동작 확인 뒤 npm 패키지 설정에서 "Require two-factor authentication and disallow tokens". 사용자 결정.

## 6. 검증

- 작업자: `actionlint`가 있으면 돌리고, 없으면 YAML 파싱(`node`로 `js-yaml` 없이 가능한 범위) 대신 구조를 보고서에 설명한다. 실제 Actions 실행은 작업자가 하지 않는다(push 금지).
- 오케스트레이터: main 병합·push 뒤 `gh workflow run release.yml`(dry-run)으로 1~8단계 통과 확인, artifact 해시 확인. 그다음 일회성 설정과 첫 태그 배포.
