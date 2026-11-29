# W1 KEEP-M2 완료 보고서

- 작업자: W1 (`rtt/w1-keep`, worktree `C:\Users\user\source\RTT\.worktrees\w1`)
- 기준 `main`: `22241bd` (`git merge main` 완료 후 작업)
- 구현 커밋: `ad688be` (`w1: wire Selection save row, README keep docs, 0.10.0, and Live captures`)

---

## 1. 구현 요약

### 1.1 저장 칸 `Selection` 줄 연결 (`selection_time_range()`)
- `crates/rtt-tui/src/screens/live/save.rs`:
  - `SavePanelState::with_selection(selection: Option<(Timestamp, Timestamp, usize)>) -> Self` 추가(`SavePanelState::new()`는 `Self::with_selection(None)` 위임).
  - 번역 칸 선택 범위가 있으면 맨 위(인덱스 `0`, 기본 선택)에 `Selection ({lines} lines)` 항목을 `SaveRange::Between { from, to }`로 추가하고, 없으면 기존 5개 범위만 표시.
- `crates/rtt-tui/src/screens/live/mod.rs`:
  - `open_save_panel(&mut self)`에서 `self.selection_time_range()`를 조회하고, 번역 칸 선택이 있을 때 `[from, to]` 구간에 속하는 항목 수(`self.live.row_meta.iter().filter(|m| m.at >= from && m.at <= to).count().max(1)`)를 계산해 `SavePanelState::with_selection(Some((from, to, lines)))`로 전달.
  - 노트 칸·Say 목록 칸 선택 시에는 `selection_time_range()`가 `None`을 반환하므로 `Selection` 줄이 표시되지 않음.

### 1.2 README 및 `crates/rtt-tui/README.md` 갱신 (영문 전용, 한글 0건)
- `README.md`:
  - `## History` 절 추가: 시작 시 최근 300줄 불러오기, `── Earlier ──` / 날짜 구분선(`── Nov 28 ──`), 위로 스크롤 시 `history_retention_days` 범위 내 이전 페이지 추가 불러오기 및 `Start of saved history`, 메모리 20,000줄 상한·재불러오기, `Ctrl+L` 전체 비우기 및 추가 불러오기 중단, 이전 노트(`Previous note · Nov 29 14:36`) 읽기 전용 표시 및 현재 노트 자동 전환.
  - `## Saving` 절 추가: `Ctrl+S`(`save` 동작), 범위 6종(`Selection (N lines)`, `Last 10 minutes`, `Last 30 minutes`, `Last hour`, `Since last clear`, `Today`), `Documents\RTT\Saved\Live YYYY-MM-DD HHMM-HHMM.md` 파일 이름·중복 접미사(` (2)` 등)·빈 범위 무생성·Markdown 형식(`# Live ...`, `- **HH:MM:SS**`, `(Me) `, 원문 아래 번역 들여쓰기, `Say` 제외).
  - `## Selecting and copying` 절 추가: 번역·노트(이전 노트 포함)·Say 목록 칸 안 끌기 선택(1칸 이상 이동 시작, 칸 경계 고정, 가장자리 자동 스크롤), `Ctrl+C` 복사 전용·메인 탭 비종료(종료는 `q`)·글자 입력 화면(첫 실행 설정·API 키/URL 입력·Say 입력·세션 이름 바꾸기) 예외, `Esc` 선택 해제 우선, `Ctrl+V`/터미널 붙여넣기 → `Say` 입력 줄(줄바꿈 공백 치환·500자 제한), `Shift`+끌기 터미널 자체 선택 유지.
  - `## Key bindings` 표 갱신: `reports/W3-keep-M1.md` 2.2절 문구 반영(`Ctrl+C`, `Ctrl+V`, `Ctrl+S`, `Esc`, `q` 단독 종료).
  - `## Keys` 표 갱신: 재지정 가능 동작 10개 → 11개(`save` / `Ctrl+S` 추가).
  - `## Data locations`: `Documents\RTT\Saved` 경로 안내 반영.
- `crates/rtt-tui/README.md`:
  - `reports/W3-keep-M1.md` 2.2절 반영: `Key bindings` 표의 `q`, `Q` 단독 종료 + `Ctrl+C`/`Ctrl+V`/`Ctrl+S`/`Esc` 갱신, 62행의 오래된 마우스 비활성 문구를 현재 마우스 지원 + `Shift`+끌기 터미널 선택 유지 설명으로 교체.

### 1.3 버전 `0.10.0` 반영
- `Cargo.toml` `[workspace.package] version = "0.10.0"` 변경.
- `node scripts/sync-version.mjs` 실행으로 `package.json` `0.9.0 -> 0.10.0` 동기화.
- 워크스페이스 빌드·테스트로 `Cargo.lock` 멤버 버전 `0.10.0` 갱신.

### 1.4 Live 캡처 새 절 추가 (`80×24` · `120×30`)
- `reports/W1-liveui-captures.md` 기존 1–4절(1–352행)을 1바이트도 변경하지 않고 파일 끝에만 `## 5. Live — Keep (Older History, Previous Note, Selection Highlight, Save Panel)` 절 추가(`200 insertions(+), 0 deletions(-)`):
  - 옛 기록 묶음 + `── Earlier ──` 구분선 + 이전 노트(`Previous note · Nov 29 14:36`) — `120×30`, `80×24`
  - 번역 칸 선택 강조(`Theme::Dark.selected()` 배경 `#37373d` 셀 좌표 검증 포함) — `120×30`, `80×24`
  - 저장 칸 열림(`> Selection (2 lines)` 기본 선택 + 나머지 5종) — `120×30`, `80×24`

---

## 2. 신규 테스트 및 검증 내용

`crates/rtt-tui/tests/keep_ui_tests.rs`에 2개 통합 테스트 추가(기존 테스트 무변경):
1. `w1_m2_save_panel_selection_row_connects_translation_selection_only`:
   - 번역 칸 3개 항목 드래그 선택 후 `Ctrl+S` → 6개 옵션 중 맨 위 기본 선택이 `Selection (3 lines)`이고 `Enter` 시 `UiCommand::SaveLive { range: SaveRange::Between { from, to } }` 전송 검증.
   - 노트 칸·Say 목록 칸 선택 후 `Ctrl+S` → `Selection` 줄이 나타나지 않고 5개 옵션만 표시됨을 검증.
2. `w1_m2_live_captures_at_80x24_and_120x30_older_previous_note_save_and_selection`:
   - `120×30`, `80×24` 두 크기에서 옛 기록 + `── Earlier ──` + `Previous note · Nov 29 14:36`, 번역 칸 선택 강조(`Theme::Dark.selected().bg` 셀 좌표 `(17, 2..=38)`, `(19, 2..=37)`, `(20, 2..=14)` @ `120×30` / `(6, 2..=38)`, `(8, 2..=37)`, `(9, 2..=14)` @ `80×24`), 저장 칸 열림(`Selection (2 lines)` + `Last 10 minutes`..`Today`)을 `TestBackend`로 렌더링·단언(`RTT_PRINT_KEEP_CAPTURES=1`로 캡처 원문 출력).

---

## 3. `unsafe` 사용량

- 변경·추가된 코드의 `unsafe` 사용: **0줄** (`rtt-tui`는 `#![forbid(unsafe_code)]` 유지).

---

## 4. `scripts/check.ps1` 결과 및 빌드 산출물

`pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1` 실행 결과:

| 검사 | 결과 | 상세 |
|---|---|---|
| `cargo fmt --check` | 통과 | 위반 0건 |
| `cargo clippy --workspace --all-targets -- -D warnings` | 통과 | 경고 0건 |
| `cargo test --workspace` | 통과 | **709 passed**, 0 failed, 17 ignored |
| `node scripts/sync-version.mjs --check` | 통과 | `package.json` `0.10.0` 일치 |
| `node scripts/check-hangul.mjs` | 통과 | 158개 파일 한글 위반 0건 |
| `node scripts/check-deps.mjs` | 통과 | `rtt-tui` 정상 의존성 일치 |

- 빌드 산출물 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`

---

## 5. 미검증 항목

- 실제 Windows 터미널 창 실행, 실제 오디오 장치·Windows Live Captions·LLM API·노트 CLI 호출, 사용자 데이터 폴더(`%LOCALAPPDATA%\RTT`, `Documents\RTT`) 실기록, 릴리스 빌드/`check-imports`/`npm-smoke`/로컬 설치 확인은 지시서 규칙상 수행하지 않았으며 오케스트레이터 통합 검증(계획서 7장) 대상입니다.
