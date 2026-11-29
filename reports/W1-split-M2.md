# W1 보고서 — 키 바꾸기, `rtt --keys`, README `Keys`, 0.8.0 (SPLIT-M2)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- Branch: `rtt/w1-split`
- Base: `main` (`8580f1f`, M1 W1·W2·W3 병합 커밋을 `git merge main`으로 fast-forward)
- Code commits:
  - `ac10745` — `w1: add configurable key bindings and --keys CLI`
  - `0179d98` — `w1: document Keys section and bump version to 0.8.0`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`

---

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료 (`docs/split-plan.md` 5장 및 `docs/tasks/W1-split.md` 3항 전체)

1. **`tui.json` `"keys"` 읽기 (`crates/rtt-session/src/config.rs`, 5.1)**:
   - `TuiConfig`에 `#[serde(default, skip_serializing_if = "BTreeMap::is_empty")] pub keys: BTreeMap<String, String>` 추가.
   - `parse_keys`만 추가: `"keys"`가 객체가 아니면 기존 필드와 같은 `Invalid 'keys' value in tui.json; using default.` 알림, 값이 문자열이 아닌 항목은 해당 항목만 무시하고 `Key setting ignored: <action> (expected a string)` 알림을 기록.
   - 기존 키 읽기, 모르는 상위 키 보존, 깨진 `tui.json` 덮어쓰지 않기, `"keys"` 없을 때 직렬화 형태 그대로 유지.
2. **런타임 키맵·키 표기·두벌식 자모·겹침 검사 (`crates/rtt-tui/src/key_config.rs`, 5.1~5.3)**:
   - 바꿀 수 있는 9개 동작(`record`, `mode`, `new_session`, `summary`, `mic`, `language`, `clear`, `notes`, `reply`)을 `RebindableAction`으로 정의.
   - 지원 키 표기(대소문자 무시): `F1`~`F12`, `Shift+F1`~`Shift+F12`, `Ctrl+<영문자>`, 영문자·숫자 한 글자(`m`, `7`). `reply`에 기본값 `"Enter"`를 명시한 경우도 오류 없이 기본값 유지로 허용.
   - 영문자 한 글자 및 `Ctrl+<영문자>`에는 표준 두벌식 26자모 대체 키를 자동 부여(`q`→`ㅂ`, `l`→`ㅣ`, `r`→`ㄱ`, `n`→`ㅜ`, `m`→`ㅡ`, `k`→`ㅏ`, `g`→`ㅎ` 등). 바꾼 동작의 원래 키와 원래 자모 대체 키는 더 이상 동작하지 않음.
   - `Shift+F1`~`Shift+F12`가 기본 `F2`~`F10`·`Sessions`의 `F5`~`F7`과 가림 충돌을 일으키지 않도록 해당 기본 F키의 `ModMatch`를 `NoCtrlAltNoShift`로 조정(`ClickTarget`·일반 입력 동작 동일).
   - 3단계 검증(1: 동작 이름·키 표기·고정 바인딩/`Ctrl+C` 충돌 → 2: 사용자 지정끼리 겹침 시 양쪽 모두 무시 → 3: 수정되지 않은 다른 동작의 기본 키와 겹침을 고정점 반복 검사해 맞바꾸기(`summary=F9`, `mic=F8`)는 허용하고 연쇄 충돌은 모두 차단).
3. **TUI 입력·안내 줄·클릭·상태 줄·빈 화면 안내 연동 (`5.3`)**:
   - `TuiState`가 시작 시 한 번 만든 `RuntimeKeymap`을 보유(`TuiState::set_keymap` / `keymap`). `runner.rs` `run_tui_app`이 `tui.json`의 `"keys"`를 읽어 키맵을 만들고 무시 알림을 `assembly_cfg.startup_notices`로 전달.
   - `TuiState::handle_key`, `chrome/hints.rs`(하단 테두리 안내 줄 + frameless 푸터), `chrome/status_bar.rs`(Mode/Mic/Lang 클릭 대상), `screens/live/notes.rs`(라이브 노트 꺼짐 안내의 요약 키), `screens/sessions/render.rs`(빈 세션 안내의 녹음 키)가 모두 `RuntimeKeymap` 단일 출처를 참조.
   - `state/tests.rs` `keymap_invariants` I-1·I-2·I-3을 기본 키맵과 사용자 지정 예시 키맵(`summary=F12`, `notes=m`, `clear=Ctrl+K`) 양쪽 모두에 대해 22개 컨텍스트 전수 실행.
4. **`rtt --keys` 및 `--help` (`cli.rs`, `main.rs`, 5.3)**:
   - `--keys` 플래그 추가: TTY 확인과 단일 실행 잠금 이전에 `resolve_data_dir()`(`RTT_DATA_DIR` 포함)의 `tui.json`을 읽어 적용 키·기본 키 표와 무시 알림을 출력하고 `ExitCode::SUCCESS`로 종료.
   - `--help`에 `--keys           Print active key bindings and exit` 한 줄 추가.
5. **README `Keys` 절 및 버전 `0.8.0` (`README.md`, `Cargo.toml`, `Cargo.lock`, `package.json`, 5.4)**:
   - `README.md`에 `## Keys` 절(9개 동작 표, 키 표기, 두벌식 자모·겹침 규칙, `tui.json` 예시, `rtt --keys`) 추가.
   - `Cargo.toml` workspace 버전을 `0.8.0`으로 올리고 `node scripts/sync-version.mjs`로 `package.json`을 `0.8.0`으로 동기화, `Cargo.lock` 갱신.

### 미완료 / 미검증 항목
- 실제 TTY/창 실행, 장치·라이브 캡션·LLM·노트 CLI 호출, 이 PC 설치본 교체, `npm publish`·GitHub release: **미검증** (지시서 금지 / 오케스트레이터·사용자 확인 몫).

---

## 2. `check.ps1` 실행 결과 및 릴리스 확인

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 5.89s
==> cargo test --workspace
    Total: 623 passed, 0 failed, 17 ignored
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.8.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 153 files
==> node scripts/check-deps.mjs
[check-deps] rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)
ALL CHECKS PASSED
```

- `cargo build --release -p rtt-tui`: **통과** (`Finished release profile [optimized] target(s) in 1m 01s`, exit 0).
- Headless 릴리스 실행 확인(임시 `RTT_DATA_DIR`, 창/TTY 없음):
  - `target\release\rtt.exe --version` → `rtt 0.8.0` (exit 0)
  - `target\release\rtt.exe --keys` (기본값 / 사용자 지정+무시 항목 혼합 `tui.json`) → 표와 `Notices:` 출력 후 exit 0.

---

## 3. 인수 기준별 통과 여부와 측정값

### 3.1 수용 기준 요약 (`docs/split-plan.md` 9장)

| 기준 | 결과 | 측정값 / 근거 |
|---|---|---|
| 9.1 `scripts\check.ps1` 통과 | **통과** | fmt 0 diff, clippy `-D warnings` 0 warnings, `cargo test --workspace` **623 passed, 0 failed, 17 ignored** (M1 병합 617 + M2 신규 6건), `sync-version` `0.8.0`, `check-hangul` 153 files clean, `check-deps` 4 deps OK |
| 9.2 기존 캡처·기존 통합 테스트·`prompts/` 무변경 | **통과** | `git diff main -- reports/*-captures.md prompts/ crates/rtt-tui/tests/<기존 9개 파일>` 출력 0줄 (신규 `crates/rtt-tui/tests/key_rebinding_tests.rs`만 추가) |
| 9.3 `cargo build --release -p rtt-tui` 통과 | **통과** | exit 0 (`1m 01s`), `rtt --version` = `rtt 0.8.0` |
| 9.4 M2 소유 범위 준수 | **통과** | 변경 파일 전부 `crates/rtt-tui/**`, `crates/rtt-session/src/config.rs`, `README.md`, `Cargo.toml`, `Cargo.lock`, `package.json` + 본 보고서 `reports/W1-split-M2.md` |
| 9.6 `"keys"` 없을 때 캡처·통합 테스트 그대로, M2 테스트 통과, `rtt --keys` 동작 | **통과** | 기존 캡처·통합 테스트 전수 통과(0.8.0 포함), 신규 6건 + 불변식 양쪽 실행 통과, `rtt --keys` headless 동작 확인 |
| 제품 함수 150줄 이하 유지 | **통과** | `crates/rtt-tui/src` 제품 파일(테스트 제외) 150줄 초과 함수 **0개** |

### 3.2 런타임 키맵 방식 (`docs/split-plan.md` 5.3)

- 가능한 모든 유효 키 표기가 `F1`~`F12`(12) + `Shift+F1`~`Shift+F12`(12) + `Ctrl+A`~`Ctrl+Z`(26) + `a`~`z`(26) + `0`~`9`(10) = **86개**로 유한하므로, 각 키의 정규 표시 문자열(`hint_key: &'static str`)과 트리거 목록(`keys: &'static [KeyMatch]`)을 `key_config.rs`의 정적 `const` 표(`F_KEYS`, `SHIFT_F_KEYS`, `LETTER_KEYS`, `CTRL_LETTER_KEYS`, `DIGIT_KEYS`)에 고정했다.
- 따라서 덮어쓴 `Binding`도 `Copy` 값(`&'static str` + `&'static [KeyMatch]`) 그대로 유지된다.
- `RuntimeKeymap`은 9개 동작의 덮어쓰기 슬롯(`[Option<ParsedKey>; 9]`)과 9개 동작이 속한 5개 컨텍스트(`Global`, `LiveIdle`, `LiveRecordOnly`, `LiveReplyOpen`, `LiveReplyGenerating`)의 `Option<Vec<Binding>>`만 가진다.
  - `"keys"`가 없거나 변경된 항목이 없는 컨텍스트는 `None`으로 두어 힙 할당 **0회**로 기존 `&'static [Binding]` 표를 그대로 빌려 쓴다(`DEFAULT_KEYMAP: RuntimeKeymap = RuntimeKeymap::new_default()`).
  - 사용자 지정이 있는 컨텍스트만 시작 시 `RuntimeKeymap::from_overrides`에서 **1회** 복사해 덮어쓰며, 그리기·키 조회 매 프레임에는 `bindings(ctx) -> &[Binding]`이 슬라이스만 빌려 주므로 프레임당 키맵 할당은 **0회**다.

### 3.3 알림 문구 목록 (`docs/split-plan.md` 5.2)

| 원인 | 알림 문구 (영어, `en-plan` 문체) |
|---|---|
| `"keys"` 자체가 JSON 객체가 아님 | `Invalid 'keys' value in tui.json; using default.` |
| `"keys"` 내부 항목 값이 문자열이 아님 | `Key setting ignored: <action> (expected a string)` |
| 모르는 동작 이름 | `Key setting ignored: <action> (unknown action)` |
| 읽을 수 없거나 지원하지 않는 키 표기 | `Key setting ignored: <action> = "<raw>" (unsupported key)` |
| 고정 바인딩·`Ctrl+C`·다른 기본 키와 겹침 | `Key setting ignored: <action> = "<raw>" (already used by <Owner>)` |
| 사용자 지정 항목 둘이 서로 겹침(양쪽 모두 무시) | `Key setting ignored: <action> = "<raw>" (conflicts with <other_action>)` |

### 3.4 새 테스트 목록

- `crates/rtt-tui/tests/key_rebinding_tests.rs` (신규 통합 테스트 6건):
  1. `m2_key_spec_parsing_valid_invalid_and_tui_config_resilience` — 4가지 키 표기(대소문자 무시), `reply="enter"`, 잘못된 키/모르는 동작 알림, `tui.json` 비문자열 항목 무시 및 상위 모르는 키 보존.
  2. `m2_collision_checks_fixed_bindings_pairwise_swaps_and_chains` — `Tab`/`Ctrl+C`/`q`/`1`/`F7`(Sessions `File`) 고정 충돌, Live 전용 `notes="F7"` 허용, 사용자 지정 쌍방 충돌(양쪽 무시), 맞바꾸기(`summary=F9`/`mic=F8`) 허용, 연쇄 무효화(`mic=Tab` → `summary=F9` 차단).
  3. `m2_korean_jamo_aliases_and_old_keys_disabled_after_rebind` — 영문자 26개 두벌식 자모 1:1 매핑, `notes="m"`(`ㅡ`)·`clear="Ctrl+K"`(`Ctrl+ㅏ`)·`reply="g"`(`ㅎ`) 동작 확인 및 원래 키·원래 자모(`F8`/`Ctrl+L`/`Ctrl+ㅣ`/`n`/`ㅜ`/`Enter`/`Space`/`r`/`ㄱ`) 비활성 확인.
  4. `m2_rebound_hints_clicks_status_bar_and_empty_prompts_follow_single_binding` — 바뀐 키가 하단 안내 줄·클릭 대상·상태 줄 클릭(`Mode`/`Mic`/`Lang`)·라이브 노트 꺼짐 안내(`Press F12`)·빈 세션 안내(`Shift+F2 Record`)에 단일 바인딩으로 반영됨을 확인.
  5. `m2_custom_example_hint_bar_shrinks_cleanly_at_80x24_and_52x16` — 사용자 지정 예시(`summary=F12`, `clear=Ctrl+K`, `notes=m`)의 80×24·52×16(+120×30) 안내 줄 축소 순서 검증.
  6. `m2_cli_keys_flag_runs_headless_without_tty_and_reports_overrides_and_notices` — 실제 `rtt` 바이너리를 TTY 없이 `RTT_DATA_DIR`로 실행해 `--keys`(기본·사용자 지정+무시 알림)와 `--help` 검증.
- `crates/rtt-tui/src/state/tests.rs` `keymap_invariants` (기존 3건 확장):
  - `i1_all_hint_items_exist_in_context_bindings`, `i2_no_duplicate_or_overlapping_key_matches_within_context`, `i3_clickable_hints_resolve_to_same_binding_in_active_state` 모두 **기본 키맵**과 **사용자 지정 예시 키맵(`summary=F12`, `notes=m`, `clear=Ctrl+K`)** 양쪽에서 22개 컨텍스트 전수 검증.

### 3.5 사용자 지정 예시 안내 줄 캡처 (`summary=F12`, `clear=Ctrl+K`, `notes=m`)

`RTT_PRINT_M2_HINTS=1 cargo test -p rtt-tui --test key_rebinding_tests -- --nocapture`로 `TestBackend`에서 직접 렌더링한 하단 테두리 줄:

```text
80x24:
╰── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+K Clear ─╯

52x16:
╰ Enter Reply · F2 Record · F9 Mic · Tab Next tab ─╯

120x30 (참고 — 전체 후보가 다 들어가는 폭):
╰────────────────── Enter Reply · F2 Record · F9 Mic · Tab Next tab · F10 Lang · Ctrl+K Clear · F12 Summary · m Notes ─╯
```

---

## 4. 계약에서 벗어난 점, 임시 우회

- **계약 이탈 / 임시 우회 없음.**
- **계획서 예시(`summary = "F7"`) 관련 확인 사항**: `summary`는 `Global` 바인딩이라 `Sessions` 탭에서도 활성인데, `Sessions` 탭은 이미 `F7`을 `File`(파일 탐색기 열기)로 바꿀 수 없는 키로 쓰고 있다(`screens/sessions/keys.rs:68`). 계획서 5.2의 충돌 규칙("그 동작이 쓰이는 어느 컨텍스트에서든 다른 바인딩과 겹치는 키는 무시")과 불변식 I-2를 엄격히 지키므로 `summary = "F7"`은 `Key setting ignored: summary = "F7" (already used by File)`로 올바르게 거부된다(반면 Live 전용 동작인 `notes = "F7"`은 허용). 이에 따라 README 예시, 불변식 커스텀 키맵, 80×24·52×16 캡처 예시에서는 어느 컨텍스트와도 겹치지 않는 `summary = "F12"`(`clear = "Ctrl+K"`, `notes = "m"`)를 사용했다.

---

## 5. 열린 질문

- 없음. SPLIT-M2 완료; 병합 및 오케스트레이터 최종 확인을 대기한다.
