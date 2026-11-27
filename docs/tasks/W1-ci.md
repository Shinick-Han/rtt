# W1-ci 지시서

먼저 `docs/tasks/COMMON.md`(작업 위치·커밋·보고 규칙만 적용), `docs/ci-plan.md` 전체를 읽는다. 계획서가 우선한다.

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`, 브랜치 `rtt/w1-ci`
- 소유 경로: `.github/`, `release-notes/`(이번엔 `release-notes/README.md`에 규칙만 적고 버전 노트는 만들지 않는다), `reports/W1-ci.md`
- 참고: `C:\Users\user\source\notion\.github\workflows\release.yml` (읽기만)

## 할 일 (CI-M1)

1. `.github/workflows/release.yml`을 계획서 2장 C-1~C-5대로 작성.
2. `release-notes/README.md`에 3장 규칙(영어).
3. 로컬 확인: 4~7단계에 해당하는 명령을 로컬에서 그대로 실행해 workflow의 셸 코드(버전·파일 목록·태그 확인 스크립트)가 실제로 통과/실패하는지 확인한다. 특히 태그 불일치·notes 누락·파일 목록 불일치 각각에서 실패하는지 셸 조각을 따로 돌려 본다(임시 값으로). `actionlint`는 전역 설치 금지; 없으면 생략하고 "미검증"으로 쓴다.
4. 금지: push, `gh` 로 Actions 실행, `npm publish/login/access/trust`, repository secret 생성.
5. `scripts/check.ps1` 통과 확인(앱 코드는 바꾸지 않으므로 그대로 통과해야 한다).

보고 첫 줄: `[W1] CI-M1 <결과> commit=<해시>`
