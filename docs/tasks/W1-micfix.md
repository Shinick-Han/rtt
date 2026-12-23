# W1 — Live Captions 마이크 메뉴 경로 수정 (`micfix`)

Goal: Windows 11 26H2의 새 Live Captions 메뉴(`AudioSourceMenuFlyoutSubItem` -> `MicrophoneMenuFlyoutItem`)에서 RTT가 마이크를 켜고 끄게 하고, 기존 `PreferencesButton`/`PreferencesMenuFlyoutSubItem` 경로와 `LegacyMicrophoneMenuFlyoutItem`에서도 계속 동작하게 한다.
Size: core about 42 non-test added lines (`mic_menu.rs`) + `probes/lc-mic/src/mic.rs` 약 48 non-test added lines; 두 파일의 **테스트 제외 추가 줄 수** 합계가 126줄을 넘으면 멈추고 보고한다(`anti-defensive-build` §3의 기존 테스트·개인정보 보호는 이 제한보다 우선).
Don't: 두 서브메뉴를 차례로 펼쳐 보는 대체 경로, 전체 타임아웃·재시도 횟수 증가, `AudioCaptureMode` 쓰기, Windows 빌드 분기, 설정 키·플래그, `probes/lc-mic/src/uia.rs` 수정을 넣지 않는다. 완료 조건에 없는 검사는 하지 않아도 된다.
Done when: `MF-1`~`MF-5`가 끝나고 아래 검사가 통과하며, `reports/W1-micfix.md`까지 `rtt/w1-micfix`에 커밋되어 있다.
Objections: `reports/W1-micfix.md`의 한 절에 `file:line` 근거와 함께 적는다.

---

## Current Contract / Blocker

`rtt 0.13.0`, Windows 11 26H2에서 `F9` Mic transcribe가 다음 오류로 실패한다.

```text
Could not turn on mic transcription: Win32 error: MicrophoneMenuFlyoutItem not found after expanding PreferencesButton
```

2026-12-09 Windows 업데이트의 `resources.pri`에서 마이크 항목이 새 서브메뉴 `AudioSourceMenuFlyoutSubItem`으로 옮겨진 것이 확인됐고, 현재 `open_mic_item`은 `PreferencesButton`만 펼친다. 이 경로 변경을 구현 근거로 삼고, 런타임 `AutomationId`와 패턴은 병합 후 실기기 7장에서 최종 확인한다. 원인 조사는 다시 하지 않는다.

## Repository and Exact Base

- 저장소: `C:\Users\user\source\RTT`, 기준 `58b5d0cf5c34d9b84d9f62dab8c0c002ce8fd2b7` (`v0.13.0`)
- 작업 위치: `.worktrees/w1`, 브랜치 `rtt/w1-micfix`. 시작할 때 `git rev-parse --show-toplevel`과 `git branch --show-current`로 확인한다.

## Mandatory Reading

1. `C:\Users\user\source\RTT\docs\micfix-plan.md` (설계와 범위. `docs/tasks/COMMON.md`와 다르면 이 계획서와 지시서가 우선)
2. `docs/tasks/COMMON.md`의 "이 PC에서 지킬 것"과 "커밋"
3. `C:\Users\user\.gemini\skills\anti-defensive-build\SKILL.md`
4. `crates/rtt-captions/src/mic_menu.rs`: `:41-150`, `:222-245`, `:289-349`, `:449-496`, `mod tests`
5. `probes/lc-mic/src/mic.rs`: `:17-115`, `:219-254`, `:290-362`, `:497-542`, `mod tests`

호출자·영향 요약은 계획서 1.4에 정리돼 있으므로 별도 MCP 도구 없이 위 파일들을 직접 확인한다.

## Owned Paths

- `crates/rtt-captions/src/mic_menu.rs`
- `crates/rtt-captions/src/controller.rs` (`:284` 문서 주석만)
- `probes/lc-mic/src/mic.rs`
- `reports/W1-micfix.md`

다른 파일은 고치지 않는다.

## Tasks

### MF-1: 탐색·정착 변경 (`mic_menu.rs`)
- `TargetSpec.aid`를 `aids: &'a [&'a str]`로 바꾸고, `match_node`는 노드의 `AutomationId`가 목록에 있으면 `ExactAutomationId`를 돌려준다.
- `AUDIO_SOURCE_SPEC` 추가: `aids = &["AudioSourceMenuFlyoutSubItem"]`, `names = &["오디오 원본", "Audio source"]`, `ActionKind::Expand`. 한국어 이름 줄 끝에 `// hangul-ok: B-4 Windows Live Captions UIA label`을 붙인다.
- `PREFERENCES_SPEC.aids` = `&["PreferencesButton", "PreferencesMenuFlyoutSubItem"]` (기존 이름 `"기본 설정"`, `"Preferences"` 유지).
- `MICROPHONE_SPEC.aids` = `&["MicrophoneMenuFlyoutItem", "LegacyMicrophoneMenuFlyoutItem"]`.
- `const SUBMENU_PREFS_SETTLE: Duration = Duration::from_millis(80);`와 `find_mic_submenu(snapshot)` 추가(계획서 2.1~2.2).
- `open_mic_item`:
  - 최초 `snapshot()`에서 마이크 항목이 보이면 즉시 반환, `AudioSource`가 보이면 바로 Expand로 간다.
  - `AudioSource`가 안 보이면(`Preferences`도 안 보이면 먼저 `SettingsButton`을 Invoke해 `depth += 1`), 이미 열려 `Preferences`만 보인 경우를 포함해 `wait_until(wait_timeout, ...)`에서 같은 정착 조건을 적용한다: `AUDIO_SOURCE_SPEC`이나 `MICROPHONE_SPEC`이 보이면 즉시 `true`, `PREFERENCES_SPEC`만 보이면 처음 본 시각부터 `wait_timeout.min(SUBMENU_PREFS_SETTLE)`가 지난 뒤 `true`를 반환한다.
  - 확정된 스냅샷에서 `find_mic_submenu`로 서브메뉴를 **하나만** 골라 Expand한다.
- 오류 문구(대표 식별자 `spec.aids[0]` 출력):
  - `MicrophoneMenuFlyoutItem not found after expanding {submenu}`
  - `AudioSourceMenuFlyoutSubItem or PreferencesButton not found after invoking SettingsButton`
- 파일 머리 주석의 경로 설명을 고친다.
- `close_menus`, `reveal`, `rehide`, `snapshot`, `wait_until`(Win32 구현), `set_revealed`는 고치지 않는다.

### MF-2: 테스트 (`mic_menu.rs` `mod tests`)
- `FakeMenuBackend`가 메뉴 구성(25H2 / 26H2 / Legacy 항목)을 구분하고, **올바른 서브메뉴를 펼쳤을 때만** 마이크 항목을 보이게 한다. 26H2 구성에는 Preferences 서브메뉴와 켜진 `SystemAudioMenuFlyoutItem`도 포함한다. `toggle`은 locator가 가리키는 항목을 바꾼다.
- `FakeMenuBackend::wait_until`이 예약된 스냅샷 시퀀스가 있으면 `pred`가 `true`가 되거나 시퀀스가 끝날 때까지 순회하고, 예약 시퀀스가 비어 있으면 기존처럼 1회 스냅샷을 만들어 즉시 반환한다(지연 0ms).
- 기존 테스트의 기본 구성·`missing_prefs` 의미·`trace` 문자열(`"invoke"`, `"expand"`, `"toggle"`, `"close:N"`)은 바꾸지 않는다. 어느 서브메뉴를 펼쳤는지는 별도 필드에 둔다.
- 추가할 테스트 4개(확인 내용은 계획서 6.1):
  - `mf_t1_26h2_audio_source_submenu_reads_and_sets_mic` — 순수 ID 전용 케이스는 `name = ""`으로 넣어 이름 폴백에 가려지지 않게 한다. `read`와 `set`의 호출 횟수를 각각 측정한다(자동 닫힘 `set` 단독: `invoke=1, expand=1, toggle=1`).
  - `mf_t2_legacy_mic_item_under_preferences` — 부모 `PreferencesMenuFlyoutSubItem`(비한영 이름), 자식 `LegacyMicrophoneMenuFlyoutItem`(비한영 이름).
  - `mf_t3_missing_mic_item_names_submenu_and_rehides`
  - `mf_t4_delayed_audio_source_after_preferences_picks_audio_source` — 스냅샷 1(`PreferencesButton`만) -> 스냅샷 2(`AudioSourceMenuFlyoutSubItem` 추가)에서 `AudioSource` 선택 검증.
- `mf_t1`이 수정 전 `open_mic_item`에서 실패하는 것을 한 번 보고, 그 출력을 보고서에 붙인다.

### MF-3: 문서 주석 (`controller.rs:284`)
- 경로를 `SettingsButton` -> `AudioSourceMenuFlyoutSubItem` (older builds: `PreferencesButton`) -> `MicrophoneMenuFlyoutItem`으로 고친다.

### MF-4: probe 동기화 (`probes/lc-mic/src/mic.rs`)
- **탐색·정착 대기·오류 문구만** MF-1과 동일하게 동기화한다:
  - 기존 `pub const SETTINGS_AUTOMATION_ID`, `PREFERENCES_AUTOMATION_ID`, `MICROPHONE_AUTOMATION_ID`는 유지한다.
  - `TargetSpec.automation_id`를 `automation_ids: &'static [&'static str]`로 바꾸고 `AUDIO_SOURCE_SPEC`, `PREFERENCES_SPEC`(`PreferencesButton`, `PreferencesMenuFlyoutSubItem`), `MICROPHONE_SPEC`(`MicrophoneMenuFlyoutItem`, `LegacyMicrophoneMenuFlyoutItem`)을 적용한다.
  - `open_microphone_item`에 `SUBMENU_PREFS_SETTLE`(80ms) 정착 대기와 `find_mic_submenu`를 넣고, `failed to expand {submenu}`(`:342`)와 두 미발견 오류 문구(`:336`, `:356`)를 선택한 대표 식별자로 갱신한다.
  - 토글 뒤 자동 닫힘 재확인 로직(`:497-542`)과 기존 테스트의 재확인 계약(`:840-865`)은 그대로 유지한다.
- 테스트 추가(계획서 6.1): 26H2 메뉴(순수 ID 전용 `name = ""` + 한/영, `SystemAudioMenuFlyoutItem` 무변경, 자동 닫힘 `set`은 `toggle=1` + 검증 재열기 유지), Legacy(`PreferencesMenuFlyoutSubItem` + `LegacyMicrophoneMenuFlyoutItem`), 지연된 `AudioSource` 시퀀스.
- 이 파일은 한글 검사 대상이 아니므로 `hangul-ok` 주석이 필요 없다.

### MF-5: 보고서
- `reports/W1-micfix.md`. 형식은 아래 Completion.

## Named Regressions

이 다섯 가지가 깨지면 사용자의 마이크가 안 켜지거나, 숨긴 창이 화면에 나오거나, 자막 내용이 새어 나간다.

1. 25H2: `PreferencesButton` -> `MicrophoneMenuFlyoutItem` (ID 전용, 한국어만, 영어만)
2. 26H2: `AudioSourceMenuFlyoutSubItem` -> `MicrophoneMenuFlyoutItem` (ID 전용 `name = ""`, 한국어만, 영어만, `Preferences` 뒤 지연 등장 포함)
3. 구 메뉴 + transcript/비한영: `PreferencesMenuFlyoutSubItem` -> `LegacyMicrophoneMenuFlyoutItem`
4. 오류 시 메뉴 닫기 -> 재숨김; **RTT**는 자동 닫힘 뒤 재열기 금지(`LF-H2`, `LF-T5`), **`probes/lc-mic`**는 자동 닫힘 뒤 검증용 1회 재열기 계약 유지
5. **RTT**는 `CaptionsScrollViewer` 순회 중단 및 보호 노드 `CurrentName()` 미호출 유지 + `check-hangul` 통과; **`probes/lc-mic`**는 기존 matcher 자막 노드 제외 유지

기존 테스트의 단언은 고치거나 지우지 않는다.

## Focused Checks

```powershell
cargo fmt --check
cargo clippy -p rtt-captions --all-targets -- -D warnings
cargo test -p rtt-captions --lib
node scripts/check-hangul.mjs
cargo fmt --check --manifest-path probes/lc-mic/Cargo.toml
cargo clippy --manifest-path probes/lc-mic/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path probes/lc-mic/Cargo.toml
git diff --stat 58b5d0c
git status -sb
```

전체 `scripts\check.ps1`과 실기기 확인은 병합 후 오케스트레이터가 한다.

## Authorized Actions and Constraints

- 허용: 소유 경로 수정, 위 검사, `rtt/w1-micfix`에 커밋(`w1: <summary>`, 영어).
- 금지: `main` 커밋, push, `git worktree prune`, `LiveCaptions.exe`나 `rtt.exe`의 실행·조작·종료, `lc-mic.exe` 실행, 창 띄우기, 소리 재생, `%LOCALAPPDATA%\RTT\` 접근, 자막 글 기록.

## Completion (`reports/W1-micfix.md`)

`anti-defensive-build` 5절 형식:
1. 첫 문장: 끝났는지 여부.
2. `Core: estimated 42, actual M. Added: code X lines, tests Y lines.` probe의 비테스트 추가 줄 수와 테스트 줄 수는 따로 적는다.
3. **Added guards** 표. 계획서 5.1의 네 줄이 예상값이다.
4. **Left out, and the result**.
5. **For the owner**: 이의나 발견한 결함(`file:line`).
6. 검사 명령별 결과와 `mf_t1`의 수정 전 실패 출력.

커밋한 뒤 최종 답변으로 커밋 해시와 위 1~3을 짧게 보고한다.
