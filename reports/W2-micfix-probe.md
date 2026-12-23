# W2 Report — `lc-mic` 마이크 메뉴 경로 동기화 (micfix-probe: MF-4)

완료. `lc-mic get/set`이 26H2 메뉴(`AudioSourceMenuFlyoutSubItem`)에서 마이크 항목을 찾아 켜고 끄며, 25H2와 구 메뉴 경로도 그대로 동작한다(오프라인 테스트 기준, 실기기 실행은 이 작업에서 금지되어 하지 않음).

Core: estimated 48, actual 70. Added: code 70 lines, tests 237 lines.

- code 70줄 가운데 14줄은 `SettingsButton` Invoke 블록의 들여쓰기만 바뀐 줄이다(`git diff -w` 기준 56줄). 중단선은 110줄이다.
- 기준: `58b5d0cf5c34d9b84d9f62dab8c0c002ce8fd2b7`, 브랜치 `rtt/w2-micfix-probe`, worktree `C:\Users\user\source\RTT\.worktrees\w2`
- 변경 파일: `probes/lc-mic/src/mic.rs`, `reports/W2-micfix-probe.md`

## 바뀐 것

- `TargetSpec.automation_id` -> `automation_ids` (`mic.rs:90`). 첫 번째 ID가 오류 문구에 쓰는 대표 식별자다. 구조체가 원래 `TargetSpec<'a>`라서 타입은 `&'a [&'a str]`이고, 상수들은 모두 `TargetSpec<'static>`이다.
- `AUDIO_SOURCE_AUTOMATION_ID`, `AUDIO_SOURCE_NAMES`, `AUDIO_SOURCE_SPEC` 추가. `PREFERENCES_SPEC`에 `PreferencesMenuFlyoutSubItem`, `MICROPHONE_SPEC`에 `LegacyMicrophoneMenuFlyoutItem` 추가. 기존 공개 상수는 그대로다.
- `find_mic_submenu`가 `AudioSource`를 `Preferences`보다 먼저 고르고, `open_microphone_item`은 고른 서브메뉴 하나만 펼친다.
- `AudioSource`가 안 보이면 메뉴를 새로 열었든 이미 열려 있었든 같은 정착 조건(`SUBMENU_PREFS_SETTLE` 80ms, `wait_timeout` 이하)으로 기다린다.
- 토글 뒤 자동 닫힘 재확인 로직, 자막 노드 제외 규칙, 기존 테스트의 단언은 고치지 않았다.

## Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| `AudioSource` 한국어·영어 이름 대체 | 런타임 `AutomationId`가 예상과 다른 26H2에서 `lc-mic get/set`을 실행한다 | 마이크 상태를 읽고 바꾼다 |
| `Preferences` 대체 경로 (두 ID) | 25H2 또는 새 메뉴가 꺼진 PC에서 실행한다 | 마이크 상태를 읽고 바꾼다 |
| `LegacyMicrophoneMenuFlyoutItem` ID | 구 메뉴 구성의 비한영 Windows에서 실행한다 | 마이크 상태를 읽고 바꾼다 |
| `SUBMENU_PREFS_SETTLE` (80ms) | 26H2에서 `Preferences`가 `AudioSource`보다 먼저 보일 때 실행한다 | `AudioSource`를 펼쳐 성공한다 |

모두 지시서와 `docs/micfix-plan.md` 5.1에 있는 항목이다.

## Left out, and the result

- `AudioSource`에서 실패했을 때 `Preferences`도 펼쳐 보기: 실패하면 `MicrophoneMenuFlyoutItem not found after expanding AudioSourceMenuFlyoutSubItem` 오류가 한 번 나온다.
- 한국어·영어 외 이름 목록: ID도 없고 한/영도 아닌 환경에서는 찾지 못한다.

## For the owner

이의 없음. 참고할 점 두 가지:

- 25H2에서 메뉴를 한 번 열 때마다 최대 80ms와 폴링 한 번이 더 걸린다. 자동 닫힘 뒤 재확인이 있는 `set`은 메뉴를 두 번 열어(`mic.rs:546`) 두 번 더해진다.
- `AudioSourceMenuFlyoutSubItem`의 런타임 `AutomationId`와 `Toggle` 패턴은 `micfix-plan.md` 7장 1~2번의 실기기 확인이 남아 있다. ID가 다르면 `AUDIO_SOURCE_AUTOMATION_ID`(`mic.rs:26`) 한 줄을 고치면 된다.

## 검사 결과

| 명령 | 결과 |
|---|---|
| `cargo fmt --check --manifest-path probes/lc-mic/Cargo.toml` | 종료 코드 0, 출력 없음 |
| `cargo clippy --manifest-path probes/lc-mic/Cargo.toml --all-targets -- -D warnings` | 종료 코드 0, 경고 0건 |
| `cargo test --manifest-path probes/lc-mic/Cargo.toml` | `test result: ok. 20 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out` |

새 테스트 3개를 수정 전 탐색 코드에서 먼저 실행한 결과(기존 `mic::tests` 2개는 통과):

```text
win26h2_audio_source_submenu_gets_and_sets_mic_without_touching_system_audio
  get: "MicrophoneMenuFlyoutItem not found after expanding PreferencesButton"
legacy_mic_item_under_preferences_sub_item_works_in_other_languages
  set on succeeds: "PreferencesButton not found after invoking SettingsButton"
audio_source_appearing_after_preferences_is_still_selected
  set on succeeds: "MicrophoneMenuFlyoutItem not found after expanding PreferencesButton"
test result: FAILED. 2 passed; 3 failed; 0 ignored; 0 measured; 15 filtered out
```

`SUBMENU_PREFS_SETTLE`를 잠시 0으로 바꾸면 `audio_source_appearing_after_preferences_is_still_selected`만 실패한다(확인 뒤 80ms로 되돌림).
