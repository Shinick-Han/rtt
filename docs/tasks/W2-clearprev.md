# W2 지시서 — Ctrl+L 이전 노트 치우기 (clearprev) + 마우스 시험 프로그램 (annot M0)

- worktree: `C:\Users\user\source\RTT\.worktrees\w3`
- 브랜치: `rtt/w2-clearprev`. 지금 main(`cff5636` 이후)에서 바로 만든다: `git fetch` 불필요, `git switch -c rtt/w2-clearprev main`.
- 읽을 것: `docs/annot-plan.md` 전체, `docs/clearprev-plan.md`, `docs/tasks/COMMON.md`
- 금지:
  - 창 띄우기
  - 실제 장치·LLM·노트 CLI(Obsidian·Notion) 호출
  - 사용자 데이터 폴더 건드리기
  - `npm publish`·`npm login`·push
- 단계마다 커밋하고, 커밋마다 `scripts/check.ps1`을 통과시킨다.
- 보고 첫 줄 형식: `[W2] CLEARPREV-<단계> <결과> commit=<hash>`
- 기존 테스트·캡처를 바꿔야 하면 **고치기 전에** 목록을 보고하고 답을 기다린다.

## 할 일

1. 시작 보고.
2. **clearprev** (`docs/clearprev-plan.md` 전체): CP-1~CP-4와 3장 테스트 3개. 보고 `[W2] CLEARPREV-M1 ...`. 오케스트레이터가 바로 합친다.
3. 이어서 같은 브랜치에서 **annot M0** (`docs/annot-plan.md` 5장): `crates/rtt-tui/examples/mouse-probe.rs`.
   - 제품 코드는 바꾸지 않는다. `cargo build --release --example mouse-probe -p rtt-tui`가 되어야 한다.
   - 직접 실행하지 않는다(창·터미널 점유 금지). 빌드만 확인한다.
   - 보고 `[W2] CLEARPREV-M0 probe ready commit=<hash>`.
4. 그 뒤 W2-annot.md를 기다린다(C0 합쳐졌다는 알림).
