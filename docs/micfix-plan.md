# Live Captions 마이크 켜기 실패 수정 계획서 (micfix-plan)

작성: 2026-12-23 (개정 2: Codex 독립 검수 반영). 기준: `main` `58b5d0c` (`v0.13.0`).
목표: Windows 11 26H2의 새 Live Captions 메뉴에서 `F9` Mic transcribe가 마이크를 다시 켜게 한다. 이전 메뉴와 transcript 화면에서도 계속 동작한다.

---

## 1. 문제와 확인된 원인

### 1.1 증상
- 화면: `Could not turn on mic transcription: Win32 error: MicrophoneMenuFlyoutItem not found after expanding PreferencesButton` (접두사 `crates/rtt-session/src/controller.rs:450-455`, 원인 문자열 `crates/rtt-captions/src/mic_menu.rs:342`).
- `rtt.log`에 같은 오류가 반복 기록됐다(12-21 2회, 12-23 4회, 최초 두 건 간격 31.928초).
- 결과: Live Captions가 마이크 소리를 받지 않아 내 말이 전사되지 않는다.

### 1.2 근본 원인: 마이크 항목이 다른 서브메뉴로 옮겨졌다
- RTT가 아는 경로는 `SettingsButton` -> `PreferencesButton` -> `MicrophoneMenuFlyoutItem` 하나다(`crates/rtt-captions/src/mic_menu.rs:289-349`).
- 2026-12-09에 갱신된 `C:\Windows\SystemApps\MicrosoftWindows.Client.Core_cw5n1h2txyewy\`의 `LiveCaptions.dll`, `LiveCaptionsDesktop.dll`, `LiveCaptionsBackendDll.dll`, `LiveCaptionsXamlApplication.dll`, `resources.pri`에서 확인한 `SettingsMenuFlyout` 정의는 다음 순서다. 막대 화면과 transcript 화면 두 XBF의 항목과 순서가 같다. 별도 `AutomationId` 문자열 `PreferencesButton`은 막대 화면에만 있고, transcript 화면의 Preferences는 `PreferencesMenuFlyoutSubItem`과 이름("기본 설정" / "Preferences")을 갖는다.

```text
SettingsMenuFlyout
  DockPositionMenuFlyoutSubItem
  ChangeLanguageMenuFlyoutItem
  AudioSourceMenuFlyoutSubItem        "오디오 원본" / "Audio source"      <- 새로 생김
    SystemAudioMenuFlyoutItem         "시스템 오디오 포함" / "Include system audio"
    MicrophoneMenuFlyoutItem          "마이크 오디오 포함" / "Include microphone audio"
  PreferencesMenuFlyoutSubItem        (막대 화면 AutomationId: PreferencesButton)
    ProfanityFilterMenuFlyoutItem
    LegacyMicrophoneMenuFlyoutItem    (구 메뉴 구성용)
  CaptionStylesMenuFlyoutItem
  LearnMoreMenuFlyoutItem
```

- `PreferencesButton`은 새 메뉴에도 남아 있다. 그래서 RTT는 이것을 찾아 펼치는 데까지 성공하고, 그 안에서 마이크 항목을 찾지 못해 1.5초 뒤 실패한다.
- `LiveCaptions.exe` 실행 파일(11월 11일)은 그대로이고 관련 DLL과 `resources.pri`만 바뀌었다. 실행 파일 버전으로는 새 메뉴인지 알 수 없다.
- 레지스트리 `HKCU\Software\Microsoft\LiveCaptions\UI`에 이전(25H2)에 없던 `AudioCaptureMode = 1`이 생겼다.
- 런타임 `AutomationId`와 패턴 제공 여부는 7장 1번 실기기 확인에서 최종 확인한다.

### 1.3 함께 의심한 요인과 판정

| 요인 | 판정 | 근거 |
|---|---|---|
| (a) 팝업 투명화 `apply_stealth_to_hwnd` (`mic_menu.rs:753-757`, `controller.rs:371-392`) | 주원인 아님 | 1단계 팝업이 투명한 상태에서 `PreferencesButton` 찾기와 `Expand()`가 성공했고 2단계 팝업(`156x93`)도 생겼다. 투명 상태의 새 `Toggle()` 성공 여부는 7장 3번에서 확인한다 |
| (b) `POLL_SLICE = 10ms` (`mic_menu.rs:42-44`) | 주원인 아님 | `wait_until`은 조건이 맞을 때까지 최대 1.5초 본다(`mic_menu.rs:821-834`). 12-23 로그의 두 실패 간격은 31.928초로, 재시도 대기 30초에 메뉴 조작 약 1.9초를 더한 값이다 |
| (c) `AudioSourceMenuFlyoutSubItem`의 `AutomationId` | 합리적 가설, 7장에서 확인 | XBF에서 `PreferencesMenuFlyoutSubItem` 뒤에는 별도 문자열 `PreferencesButton`이 있지만 `AudioSourceMenuFlyoutSubItem` 뒤에는 없다. 같은 조건인 `MicrophoneMenuFlyoutItem`은 P-1에서 `x:Name`이 곧 `AutomationId`였다. 한국어·영어 이름도 대체 수단으로 넣는다 |
| (d) `SystemAudioMenuFlyoutItem` | 직접 조작 없음 | RTT는 `MICROPHONE_SPEC`으로 찾은 locator에만 `Toggle()`을 부른다(`mic_menu.rs:442`). 실제 독립 동작은 T1과 7장 2번에서 확인한다 |
| (e) `AudioCaptureMode` 레지스트리 | UIA 유지 | P-1에서 값을 써도 동작하지 않았다(`reports/W9-mic-p1b.md:14`). 값의 의미(`0..=3`)는 `probes/lc-mic/src/reg.rs:20-21`과 같다. 이 값은 실기기 확인 때 읽기만 한다 |
| (f) 오류 문구·한글 검사 | 규칙 유지 | 오류에는 정적 대표 식별자만 넣고 자막 글은 넣지 않는다. 새 한국어 이름에는 `// hangul-ok: B-4 Windows Live Captions UIA label`을 붙인다 |

`LegacyMicrophoneMenuFlyoutItem`은 `resources.pri`에 별도 라벨 자원이 없고, 펼친 Preferences 안에서 "마이크 오디오 포함"도 찾지 못했다. 구 메뉴 구성에서만 노출되는 항목으로 보고 `MICROPHONE_SPEC`의 보조 ID로 포함한다.

### 1.4 영향 범위 (`repo-atlas`, `58b5d0c`, change = body)

| 함수 | 직접 호출자 | 간접 | 명령 | 위험 | 정적으로 닿는 테스트 (전체 / `AppRuntime::start` 제외) |
|---|---|---|---|---|---|
| `open_mic_item` | 2 (`read_include_microphone_with_backend:363`, `set_revealed:415`) | 4 | `bin:rtt` | low (20) | 63 / 59 |
| `win32_set_include_microphone_returning_prev` | 1 (`controller.rs:297`) | 4 | `bin:rtt` | low (17) | 60 / 56 |
| `win32_include_microphone` | 1 (`controller.rs:288`) | 1 | 없음 | low (24) | 0 / 0 |

- 메뉴 탐색을 실제로 실행하는 RTT 단위 테스트는 `mic_menu::tests`의 3개다: `cap1_reads_and_toggles_via_automation_id_korean_and_english_fallbacks`, `cap1_hidden_window_reveals_closes_menus_and_rehides_even_on_error`, `lf_t5_auto_close_on_toggle_does_not_reopen_and_returns_prev`.
- 켜기, `F9` 끄기, 종료 시 원래대로 돌리기가 모두 `open_mic_item`을 지난다. 이 함수 하나를 고치면 세 동작이 같이 고쳐진다.
- `probes/lc-mic`은 atlas 범위 밖이다. 같은 탐색 코드가 `probes/lc-mic/src/mic.rs:294-362`에 따로 있다.

---

## 2. 수정 설계

### 2.1 탐색 순서와 정착 조건
1. 마이크 항목이 이미 보이면 그대로 쓴다(지금과 같음).
2. `AudioSource`가 아직 안 보이면,
   - `Preferences`도 안 보이면 `SettingsButton`을 Invoke한다(`depth += 1`).
   - 어느 경우든(이미 열려 `Preferences`만 보인 경우 포함) 기존 `wait_timeout`(1.5초) 안에서 같은 정착 조건으로 기다린다:
     - `AudioSourceMenuFlyoutSubItem` 또는 마이크 항목이 보이면 즉시 반환(26H2 정상 경로 추가 지연 **0ms**).
     - `Preferences`만 보이면 처음 발견한 시각부터 `SUBMENU_PREFS_SETTLE`(**80ms**, `wait_timeout` 이하로 제한)가 지나도 `AudioSource`가 안 나올 때 `Preferences`로 확정한다.
     - 26H2에서 `SettingsMenuFlyout`이 점진적으로 채워져 `Preferences`가 먼저 보이고 `AudioSource`가 수십 ms 뒤따라오는 경우(초기 스냅샷·Invoke 직후 모두)에도 `AudioSource`를 고른다.
     - 25H2(또는 구 메뉴)의 80ms 정착 대기는 기존 `wait_timeout`(1.5초) 안에 포함된다(작업당 최종 벽시계 시간은 7장 실측으로 확인).
3. 확정된 스냅샷에서 서브메뉴를 **하나만** 고른다: `AudioSourceMenuFlyoutSubItem`이 있으면 그것, 없으면 `Preferences`.
4. 고른 서브메뉴를 Expand하고 마이크 항목을 기다린다.

메뉴 구성별 경로:

| 메뉴 | 펼치는 서브메뉴 | 토글 항목 |
|---|---|---|
| 26H2 새 메뉴 | `AudioSourceMenuFlyoutSubItem` (`"오디오 원본"` / `"Audio source"`) | `MicrophoneMenuFlyoutItem` |
| 25H2 (막대/transcript) | `PreferencesButton` / `PreferencesMenuFlyoutSubItem` | `MicrophoneMenuFlyoutItem` |
| 새 DLL + 구 메뉴 (막대/transcript) | `PreferencesButton` / `PreferencesMenuFlyoutSubItem` | `LegacyMicrophoneMenuFlyoutItem` |

### 2.2 코드 모양 (`mic_menu.rs`)
- `TargetSpec.aid: &str`를 `aids: &[&str]`로 바꾸고 `match_node`는 `AutomationId`가 목록에 있으면 `ExactAutomationId`로 본다.
- `AUDIO_SOURCE_SPEC`(Expand): `aids = &["AudioSourceMenuFlyoutSubItem"]`, `names = &["오디오 원본", "Audio source"]`.
- `PREFERENCES_SPEC`(Expand): `aids = &["PreferencesButton", "PreferencesMenuFlyoutSubItem"]`, `names = &["기본 설정", "Preferences"]`.
- `MICROPHONE_SPEC`(Toggle): `aids = &["MicrophoneMenuFlyoutItem", "LegacyMicrophoneMenuFlyoutItem"]`, `names = &["마이크 오디오 포함", "Include microphone audio"]`.
- `const SUBMENU_PREFS_SETTLE: Duration = Duration::from_millis(80);`
- 서브메뉴를 고르는 함수 하나를 더하고, `open_mic_item`이 이것과 위 정착 조건을 쓴다:

```rust
fn find_mic_submenu(snapshot: &MenuSnapshot) -> Option<(&'static str, Locator)> {
    [&AUDIO_SOURCE_SPEC, &PREFERENCES_SPEC]
        .into_iter()
        .find_map(|spec| find_target(snapshot, spec).map(|loc| (spec.aids[0], loc)))
}
```

- 오류 문구는 `spec.aids[0]` 대표 식별자(이름이나 두 번째 ID로 매칭돼도 동일)를 적는다:
  - `MicrophoneMenuFlyoutItem not found after expanding {submenu}`
  - `AudioSourceMenuFlyoutSubItem or PreferencesButton not found after invoking SettingsButton` (기존 `contains("PreferencesButton")` 테스트 단언 호환)
- 파일 머리 주석과 `controller.rs:284` 문서 주석의 경로 설명을 새 경로에 맞춘다.

### 2.3 그대로 두는 정리·계약·개인정보 동작
- 서브메뉴를 하나만 펼치므로 깊이는 최대 2다. `close_menus`, `reveal`, `rehide`, `snapshot`, `set_revealed`는 고치지 않는다.
- 오류가 나도 메뉴 닫기 -> 재숨김 순서를 지킨다.
- **자동 닫힘 계약 (RTT vs probe 구분)**:
  - **RTT** (`LF-H2`, `mic_menu.rs:486-495`, `source.rs:390-394`): 토글 뒤 플라이아웃이 자동으로 닫히면 다시 열지 않고 `Ok(before)`를 반환(`source.rs`가 `On` 반영).
  - **`probes/lc-mic`** (`probes/lc-mic/src/mic.rs:497-542`, 기존 테스트 `:840-865`): 검증 도구 특성상 토글 뒤 자동 닫힘이면 한 번 다시 열어 `after`를 재확인하는 계약을 그대로 유지한다.
- **개인정보 보호 (RTT vs probe 구분)**:
  - **RTT** (`mic_menu.rs:873-883,904-915`): `CaptionsScrollViewer` 하위 순회를 중단하고 보호 노드의 `CurrentName()`을 호출하지 않는다.
  - **`probes/lc-mic`** (`probes/lc-mic/src/mic.rs`): 기존 matcher의 자막 노드/서브트리 제외 규칙을 그대로 유지한다(`probes/lc-mic/src/uia.rs`는 소유 범위 밖이며 기존 마스킹 동작을 유지한다).

### 2.4 `probes/lc-mic` 동기화
실기기에서 RTT와 따로 상태를 읽는 도구가 `lc-mic get/set`인데, 지금은 같은 이유로 26H2에서 실패한다. `probes/lc-mic/src/mic.rs`에 **탐색·대상 선택·정착 대기·오류 문구**만 2.1~2.2와 동일하게 맞춘다:
- 기존 공개 상수 `SETTINGS_AUTOMATION_ID`, `PREFERENCES_AUTOMATION_ID`, `MICROPHONE_AUTOMATION_ID`는 유지한다.
- `TargetSpec.automation_id`를 `automation_ids: &'static [&'static str]`로 바꾸고 `AUDIO_SOURCE_SPEC`, `PREFERENCES_SPEC`(`PreferencesButton`, `PreferencesMenuFlyoutSubItem`), `MICROPHONE_SPEC`(`MicrophoneMenuFlyoutItem`, `LegacyMicrophoneMenuFlyoutItem`)을 맞춘다.
- `open_microphone_item`에서 `failed to expand {submenu}`(`:342`)와 두 미발견 오류 문구(`:336`, `:356`)를 선택한 대표 식별자로 갱신한다.
- 토글 뒤 자동 닫힘 재확인 로직(`:497-542`)은 손대지 않는다.

---

## 3. 크기

`Core: AudioSource 우선 탐색·80ms Preferences 정착 대기·다중 AutomationId 매칭, about 42 lines.` (`mic_menu.rs` 비테스트 추가 줄 기준)

- `probes/lc-mic/src/mic.rs` 비테스트 추가 줄 약 48줄.
- 중단선: 두 파일의 **테스트 제외 추가 줄 수** 합계 **126줄**(3 x 42). 넘으면 멈추고 보고한다. (`anti-defensive-build` §1·§3에 따라 기존 테스트·개인정보 보호가 크기 제한보다 우선한다.)
- 테스트(두 가짜 백엔드 확장 + 신규 7개 테스트: RTT 4개 + probe 3개)는 약 160~220줄로 본다.

---

## 4. 범위와 소유 (작업자 W1 한 명)

브랜치 `rtt/w1-micfix`, worktree `.worktrees/w1`, 기준 `58b5d0c` (오케스트레이터가 배정 전 worktree를 생성).

| 항목 | 경로 | 변경 |
|---|---|---|
| `MF-1` | `crates/rtt-captions/src/mic_menu.rs` | 2.1~2.2 탐색·정착·다중 ID 매칭 변경 |
| `MF-2` | `crates/rtt-captions/src/mic_menu.rs` (`mod tests`) | 6.1의 `FakeMenuBackend` 개선 및 테스트 |
| `MF-3` | `crates/rtt-captions/src/controller.rs` | `:284` 문서 주석만 |
| `MF-4` | `probes/lc-mic/src/mic.rs` | 2.4의 탐색·정착·오류 문구 동기화 및 테스트 |
| `MF-5` | `reports/W1-micfix.md` | 완료 보고 |

한글 검사: `scripts/check-hangul.mjs`는 `crates/*/src/**/*.rs`를 `#[cfg(test)]` 앞까지 본다. `mic_menu.rs`의 새 한국어 이름 줄에는 `// hangul-ok: B-4 Windows Live Captions UIA label`을 붙인다. `probes/`는 검사 대상이 아니므로 기존 방식을 따른다.

---

## 5. 추가한 가드 / 뺀 것

### 5.1 Added Guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| `AudioSource` 한국어·영어 이름 대체 | 새 서브메뉴의 런타임 `AutomationId`가 없거나 예상과 다를 때 `F9`를 누른다 | 해당 언어 Windows에서 마이크가 켜진다 |
| `Preferences` 대체 경로 (`PreferencesButton` / `PreferencesMenuFlyoutSubItem`) | 25H2 PC, 또는 새 메뉴가 꺼진 PC(막대/transcript)에서 `F9`를 누른다 | 마이크가 켜진다 |
| `LegacyMicrophoneMenuFlyoutItem` ID 인식 | 새 DLL이지만 구 메뉴가 켜진 비한영 Windows에서 `F9`를 누른다 | 마이크가 켜진다 |
| `SUBMENU_PREFS_SETTLE` (80ms 정착 대기) | 26H2 플라이아웃이 점진적으로 열려 `Preferences`가 `AudioSource`보다 먼저 보일 때 `F9`를 누른다 | 잘못 `Preferences`를 펼치지 않고 `AudioSource`에서 마이크를 켠다(25H2는 최대 80ms만 추가) |

### 5.2 Left Out, and the Result
- **AudioSource를 펼쳐 실패하면 Preferences도 펼쳐 보기**: AudioSource가 보이면서 마이크가 Preferences에 있는 구성은 `resources.pri`에 없다. 실패하면 펼친 대표 서브메뉴 이름이 적힌 오류가 한 번에 나온다.
- **`AudioCaptureMode` 쓰기**: 자막 재시작 없이 UIA로 켠다.
- **전체 타임아웃·재시도 횟수 증가**: 원인이 총 대기 시간이 아니다. 기존 1.5초 대기와 30초 뒤 1회 재시도를 그대로 쓴다.
- **Windows 빌드 번호 분기**: 같은 빌드에서도 메뉴가 다를 수 있어 화면에 있는 항목으로 고른다.
- **추가 언어별 라벨 목록**: `AutomationId`로 찾으므로 ID가 있는 환경에서는 언어와 무관하게 동작한다. ID도 없고 한/영도 아닌 환경에서는 탐색이 실패한다.
- **`SystemAudioMenuFlyoutItem` 조작**: 시스템 오디오는 사용자가 정한 값 그대로 유지된다.

---

## 6. 검증과 완료 조건

### 6.1 오프라인 테스트 (`mic_menu::tests` & `probes/lc-mic`)
가짜 백엔드는 다음 두 가지를 실제로 검증해야 한다:
1. **올바른 서브메뉴를 펼쳤을 때만** 마이크 항목을 보인다(현재 `mic_menu.rs:1225-1230`은 어느 것을 펼쳐도 마이크 항목을 보여 버그를 놓침).
2. **`wait_until`이 예약된 스냅샷 시퀀스를 순회**한다(시퀀스가 비어 있으면 기존처럼 1회 스냅샷 후 즉시 반환해 테스트 지연을 0ms로 유지).

`mic_menu::tests` 추가 테스트:

| 테스트 | 확인하는 것 |
|---|---|
| `mf_t1_26h2_audio_source_submenu_reads_and_sets_mic` | AudioSource와 Preferences가 함께 있는 26H2 메뉴에서 **순수 ID 전용(`name = ""`)**·한국어만·영어만 각각 읽기와 켜기가 된다. `SystemAudioMenuFlyoutItem`은 켜진 채로 남는다. 자동 닫힘 `set` 단독 호출에서 `invoke=1, expand=1, toggle=1`이다(`read`와 `set` trace를 분리 측정). 수정 전 `open_mic_item`에서는 실패한다 |
| `mf_t2_legacy_mic_item_under_preferences` | AudioSource가 없고 부모가 `PreferencesMenuFlyoutSubItem`(이름 비한영), 자식이 `LegacyMicrophoneMenuFlyoutItem`(이름 비한영)이어도 켜진다 |
| `mf_t3_missing_mic_item_names_submenu_and_rehides` | 숨긴 창에서 AudioSource 안에 마이크 항목이 없으면 오류에 `AudioSourceMenuFlyoutSubItem`이 있고, `close:2` 다음에 `rehide`가 온다 |
| `mf_t4_delayed_audio_source_after_preferences_picks_audio_source` | 첫 스냅샷에 `PreferencesButton`만 있고 다음 스냅샷에 `AudioSourceMenuFlyoutSubItem`이 추가되면 `AudioSource`를 골라 마이크를 켠다 |

기존 `cap1_*`, `lf_t5_*` 테스트는 단언을 고치지 않고 통과해야 한다(25H2 경로 보호).

`probes/lc-mic/src/mic.rs` 추가 테스트(기존 `get_and_set_work_*`의 자동 닫힘 검증 재열기 계약 유지):
- 26H2 메뉴(순수 ID 전용 `name = ""` + 한/영, 자동 닫힘 `set`은 `toggle=1` + 검증 재열기 유지, `SystemAudioMenuFlyoutItem` 무변경)
- `PreferencesMenuFlyoutSubItem` + `LegacyMicrophoneMenuFlyoutItem` (비한영)
- 지연된 `AudioSource` 스냅샷 시퀀스

### 6.2 작업자 검사
1. `cargo fmt --check`, `cargo clippy -p rtt-captions --all-targets -- -D warnings`
2. `cargo test -p rtt-captions --lib`
3. `node scripts/check-hangul.mjs`
4. `probes/lc-mic`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test`

### 6.3 오케스트레이터: 병합 후
1. `scripts\check.ps1` 통과.
2. 사용자가 `rtt.exe`를 닫아도 된다고 하면 7장을 한 번에 진행한다.

---

## 7. 실기기 확인 (사용자 허락 후 1회)

준비: 사용자가 `rtt.exe`를 닫고 Live Captions를 막대 화면(transcript 패널 닫힌 상태 — `TranscriptScrollViewer`는 현재 dump 마스킹 목록에 없으므로 transcript 화면 전체 dump 금지)으로 띄운다. `$exe`는 병합본에서 빌드한 `lc-mic.exe`다.

| 순서 | 실행 | 통과 기준 |
|---|---|---|
| 0 | `& $exe get`, `& $exe reg get` | 원래 마이크 상태(`$origMic`: on/off)와 초기 `AudioCaptureMode`(`$origReg`) 기록. 이후 실패가 나도 마지막에 `$origMic`로 복구한 뒤 `& $exe get`·`& $exe reg get`으로 두 초기값 일치를 확인한다(시스템 오디오는 건드리지 않음) |
| 1 | `& $exe dump --invoke SettingsButton` 후 확인된 ID/이름으로 `--invoke SettingsButton --invoke AudioSourceMenuFlyoutSubItem` | 1단계 팝업에서 새 서브메뉴의 실제 `AutomationId` 확인(예상과 다르면 1단계 출력의 ID/이름으로 2단계 실행 후 RTT `AUDIO_SOURCE_SPEC.aids`와 probe `AUDIO_SOURCE_SPEC.automation_ids` 1줄씩 수정). 2단계 팝업에 `SystemAudioMenuFlyoutItem`과 `MicrophoneMenuFlyoutItem`이 Toggle 패턴으로 나온다 |
| 2 | `& $exe set on` -> `& $exe get` -> `& $exe reg get` -> `& $exe set $origMic` -> `& $exe get` -> `& $exe reg get` | `set on` 뒤 `get`이 `on`이고(초기값이 `1`이었다면 `AudioCaptureMode`가 `1 -> 3 -> 1`, 시스템 오디오 유지 확인), 원복 뒤 `$origMic`/`$origReg`와 일치 |
| 3 | 새 `rtt.exe --stt live-captions --mode transcribe --mic off` 실행 -> `F9`로 Mic transcribe -> `& $exe reg get` | 상태 줄에 오류가 없고 `AudioCaptureMode`에 마이크 비트가 켜진다(시스템 오디오가 켜져 있었다면 `3`). 설정 팝업이 화면에 보이지 않는다 |
| 4 | 마이크로 한 문장 말한다(초기 `$origReg`에서 시스템 오디오 비트가 켜져 있던 경우 — `1` 또는 `3` — 소리가 나는 영상도 함께 튼다) | 마이크 발화가 자막에 나온다(초기 시스템 오디오가 켜져 있던 경우 영상 소리도 함께 자막에 나온다) |
| 5 | `F9`로 끄기 -> `& $exe reg get`, 이어서 다시 켠 뒤 `rtt` 종료 -> `& $exe reg get` | `$origMic`가 `off`였다면 두 번 모두 원래 값(`$origReg`)으로 돌아온다(`$origMic`가 원래 `on`이었으면 `MicOptionSync` 계약대로 켜진 상태를 유지) |
| 6 | `rtt` 종료 후 Live Captions 설정 메뉴를 직접 연다 | 메뉴가 보인다(8장 3번 확인) |

---

## 8. Open Questions / Live Verification Points

1. **`AudioSourceMenuFlyoutSubItem`·`PreferencesMenuFlyoutSubItem`의 실제 `AutomationId`** (`mic_menu.rs:222-238`). 자원 파일로 판단한 값이며 7장 1번에서 확인한다. 한국어·영어 Windows는 값이 달라도 이름으로 찾는다.
2. **투명한 팝업에서 `Toggle()`** (`mic_menu.rs:753-757`, `:809-819`). 26H2에서는 이 단계까지 간 적이 없다. 토글 뒤 메뉴가 닫히면 RTT는 값을 다시 읽지 않고 `Ok(before)`를 돌려주어 `source.rs:390-394`가 `On`으로 표시하므로, 7장 3번에서 `AudioCaptureMode`로 실제 반영을 확인한다.
3. **별도 결함 후보: 종료 뒤에도 투명한 설정 팝업.** RTT는 Live Captions 팝업에 `alpha=0`을 적용하지만(`mic_menu.rs:755`), `restore_if_hidden`은 주 창만 되돌린다(`controller.rs:238-280`). 실행 중인 프로세스에 남은 팝업 두 개가 실제로 `alpha=0`이었다. XAML이 이 창을 다시 쓰면, 사용자가 띄운 Live Captions에서 RTT 종료 뒤 설정 메뉴가 안 보인다. RTT가 띄운 Live Captions는 함께 닫히므로 해당 없다. 이번 수정에는 넣지 않고, 7장 6번에서 재현되면 따로 고친다.
