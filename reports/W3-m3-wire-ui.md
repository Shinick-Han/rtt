# W3-m3-wire-ui 완료 보고서 — 화자 분리 런타임 연결 · Live 화자 헤더 · `p` 팝업 · Settings 토글 · `--no-diarize` · README

완료. `scripts/check.ps1` 전체 통과(ALL CHECKS PASSED), `cargo build --release -p rtt-tui` 성공, `scripts/check-imports.ps1 target/release/rtt.exe` exit 0.

- **작업자**: W3-m3-wire-ui (`feat/m3-wire-ui`, worktree `C:\Users\user\source\RTT\.worktrees\w5`)
- **기반**: `d0349df` (merge: feat/m3-pipe)

Core: estimated 260, actual 517 (net). Added: code +599/-82 lines, tests +509 lines.

---

## 1. 변경 요약

### 1.1 `crates/rtt-runtime`
- `Cargo.toml`: `rtt-diarize`, `serde_json`(설정 저장용 `serde_json::Value`) 추가. `rtt-tui`에는 추가하지 않음(`check-deps` OK).
- `assembly.rs`
  - `AssemblyConfig.speaker_embedder` / `speaker_profiles` 필드.
  - `build_diarizer(data_dir, enabled)` (`crates/rtt-runtime/src/assembly.rs:78`): `PolyVoiceEmbedder::new(data_dir/models)` + `FileSpeakerStore::new(data_dir)` 또는 `(None, None)`. `prepare_assembly`가 `config.speaker_diarization`으로 호출.
  - `save_speaker_diarization(data_dir, on)` (`assembly.rs:92`): 기존 `update_config_keys`로 `config.json`의 `speaker_diarization`만 갱신.
  - `start_gated_inner`: 두 값이 모두 있을 때 `deps.with_diarizer(...)` + `gate.set_diarization_enabled(true)` (`assembly.rs:361-363`).
- `gate.rs` (`SharedEngineGate`)
  - `diarization_enabled: AtomicBool`, `set_diarization_enabled` (`gate.rs:324`).
  - `reconcile_mic_effect` (`gate.rs:332`): 미터 상태를 `bool` 대신 `MeterMode { Off, SystemOnly, Full }`로 관리.
    - `captions && mic_captions` → `meter.start()` + `mic_switch.set_desired(true)` (기존 동작 유지)
    - `captions && !mic_captions && diarization_enabled` → `set_desired(false)` + `meter.start_system_only()` (`gate.rs:363`). 마이크 장치는 열지 않음.
    - 그 외 → `set_desired(false)` + `meter.stop()`
    - Full ↔ SystemOnly 전환은 `rtt-audio` `start_sources`가 기존 런타임을 내리고 다시 여는 방식이라 그대로 동작(`crates/rtt-audio/src/meter.rs:148-153`).
  - `speaker_attribution()` (`gate.rs:314`)은 원래부터 `meter`를 조건 없이 넘기므로 변경 없음. `is_speaker_attribution_active()`의 Me/Them 판정도 그대로 `mic_captions` 기준.
- `no_diarize`: `TuiLaunchConfig`는 `rtt-tui/src/runner.rs`에 있어 거기에 추가. `--no-diarize`면 조립 직전에 두 필드를 `None`으로 비움(`runner.rs:1183`). `config.json`에는 쓰지 않음.

### 1.2 `crates/rtt-tui`
- **CLI** (`cli.rs`): `--no-diarize` 플래그, `USAGE`·`help_text()` 갱신, `main.rs`에서 `TuiLaunchConfig.no_diarize`로 전달.
- **상태**: `LiveScreen.speakers: Vec<SpeakerSummary>`(`UiUpdate::Speakers`로 갱신), `speaker_popup: Option<SpeakerPopupState>`.
  - `SpeakerPopupState { selected, input: MemoInputState }` (`screens/live/speakers.rs`, 신규). 입력 편집기는 memo 입력(`MemoInputState`)을 그대로 재사용하고, `KeyContext::LiveMemo` 키 경로도 공유(`LiveScreen::active_input_mut`).
  - 열기/Up/Down 시 `tentative`면 `label.trim_end_matches('?')`로 미리 채움 → `p`, `Enter` 2타로 확정.
- **Live 렌더링**
  - `speaker_header(rows, idx)` (`speakers.rs:43`): `speaker_label`이 있고, `Speaker::Me`가 아니고, 직전 행 라벨과 다를 때만 1줄 헤더.
  - 렌더 경로 3곳(일반 `render_history` `render.rs:673,685`, dialogue before/after `render.rs:376,392,421`)과 선택 라인 매핑 2곳(`selection.rs:889,918`, 헤더는 복사 대상 아님)에 같은 함수를 사용. `speaker_label == None`이면 줄 수가 바뀌지 않음(기존 스냅샷·선택 테스트 무수정 통과).
  - 색: 라벨(`?` 제거) 바이트 해시로 다크/라이트 각 6색 뮤트 팔레트에서 선택, `Theme::Plain`은 `primary_bold`(`speakers.rs:76`).
  - 팝업(`render.rs:145`): Live 텍스트 영역 하단에 `Name speaker` 제목, 화자 목록(`> ` 선택 표시), 선택 화자 최근 발화 `"..."`, `Name: ` 입력줄, 힌트 `Up/Down select · Enter save · Esc cancel`.
- **키맵** (`screens/live/keys.rs:218`): `p`/`P`/`ㅔ`(`hangul-ok` 마커) → `Action::OpenSpeakerPopup`. 화자가 없으면 `No remote speakers detected yet.` notice. 팝업 안: Up/Down 선택, 문자/Backspace/Delete/Left/Right/Home/End/Ctrl+U(memo 바인딩 공유), Enter → 비어있지 않으면 `UiCommand::RenameSpeaker { cluster_id, name }` 후 닫기(`keys.rs:1206`, `speakers.rs:205`), Esc 닫기. 하단 힌트 바는 `m`/`k`처럼 기존 후보를 유지(`p`는 README Key bindings 표에 추가).
- **Settings**: Language 섹션 끝에 `Speaker voices  On/Off` 행. Enter/좌우/더블클릭으로 토글 → runner가 `save_speaker_diarization`으로 저장, 현재 실행 상태와 다르면 ` (next launch)` 표시(`settings/render.rs:827`). 행이 하나 늘어 `OVERVIEW_CONTENT_LINES` 17 → 18(`settings/render.rs:39`).

### 1.3 `README.md`
- `## Context & Glossary` 끝(`### Obsidian vault context` 다음)에 `### Speaker voices` 섹션: `Mic: Off` 포함 자동 분리, `p`로 이름 지정·확정·병합, `%LOCALAPPDATA%\RTT\speakers.json`(로컬 전용, 선택 `note`), `--no-diarize` / `F1` Settings 토글, 겹친 발화는 우세 화자로 표시, `resnet34_int8.onnx`(6.5 MB, `%LOCALAPPDATA%\RTT\models\` 캐시, SHA-256 확인), `polyvoice` (MIT) + WeSpeaker VoxCeleb ResNet34 (**CC-BY-4.0**) 출처.
- Key bindings 표에 `p` 행, Data locations에 `speakers.json`, `models\` 추가. 추가 문장은 모두 ASCII.

## 2. 테스트

| 테스트 | 검증 내용 |
|---|---|
| `gate.rs:723` `m3_diarization_with_mic_off_meters_system_output_only` | Mic Off + diarization → `start_system_only()` 1회, `start()` 0회, mic desired false. Mic On → `start()`, 다시 Off → system-only 복귀, captions Off → `stop()` |
| `gate.rs:749` `m3_diarization_off_with_mic_off_never_starts_the_meter` | diarization off면 `start`/`start_system_only` 모두 0회 |
| `tests/speaker_gate_tests.rs:601` `m3_start_gated_labels_remote_speaker_with_mic_off_and_renames_it` | 가짜 `SpeakerEmbedder` + 메모리 프로필로 `AssembledRuntime::start_gated` end-to-end: 마이크 미개방, `Speaker 1` 라벨이 `EntryUpsert`·`UiUpdate::Speakers`에 도착, `RenameSpeaker` → `Alice` + 프로필 저장 |
| `cli.rs:485` `m3_parses_no_diarize_flag` | `--no-diarize` 파싱, help/usage 문구 |
| `tests/m3_speaker_ui_tests.rs:73` | 턴 전환마다 헤더 1회, 같은 화자 연속 시 미반복, Me 행 헤더 없음 |
| `tests/m3_speaker_ui_tests.rs:102` | 화자 없음 → notice, 팝업 미표시 |
| `tests/m3_speaker_ui_tests.rs:111` | `p` → `Alice?` 선택·`Name: Alice` 자동 채움 → `Enter` → `RenameSpeaker { 2, "Alice" }`; Down → 빈 입력, `Bob` 입력 → `RenameSpeaker { 1, "Bob" }`; 빈 Enter·Esc → 명령 없음 |
| `tests/m3_speaker_ui_tests.rs:175` | Settings 토글 → `Off (next launch)` 표시 + 저장 값 `Some(false)` 1회 |

기존 테스트 수정(의도 유지, 기계적 맞춤):
- `AssemblyConfig` 리터럴에 `speaker_embedder: None, speaker_profiles: None` 추가(runtime 테스트 6개 파일, `rtt-tui/tests/integration_tests.rs`).
- Settings 행 1개 증가에 따른 인덱스/좌표: `langfix_ui_tests.rs`(ALL 12, step 순서), `liveui_m1_w3_tests.rs`(wheel 착지 행 이름, 스크롤 상태 클릭 대상을 아직 선택되지 않은 `Speaker voices`로), `notes_ui_tests.rs`(Down/Up 횟수 9→10), `review_ui_tests.rs`(Down 10→11), `settings/tests.rs`(팝업 하단 행 20→21), `setpop_ui_tests.rs`(팝업 높이 19→20).
- `annot_ui_tests.rs:717`: pin 재바인딩 대상 `p`(`ㅔ`) → `j`(`ㅓ`). `p`가 기본 Speakers 키가 되어 충돌하기 때문(아래 For the owner 2).
- `reports/W3-review-captures.md`: `RTT_UPDATE_CAPTURES=1`로 재생성(Settings 캡처에 `Speaker voices` 행 반영, 12줄).

## 3. 검증 결과

1. `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1` → `ALL CHECKS PASSED` (fmt, clippy, 전체 테스트, `sync-version`, `check-hangul` "no Hangul in 183 files", `check-deps` "rtt-tui normal rtt-* deps OK (rtt-core, rtt-runtime, rtt-session-core, rtt-uicommon)").
2. `cargo build --release -p rtt-tui` → 성공. `target/release/rtt.exe` = **12,662,784 bytes**.
3. `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check-imports.ps1 target/release/rtt.exe` → exit 0. DLL 목록:

```text
ADVAPI32.dll
api-ms-win-core-handle-l1-1-0.dll
api-ms-win-core-synch-l1-2-0.dll
api-ms-win-core-winrt-error-l1-1-0.dll
bcrypt.dll
bcryptprimitives.dll
combase.dll
crypt32.dll
dwmapi.dll
kernel32.dll
mmdevapi.dll
ntdll.dll
ole32.dll
oleaut32.dll
propsys.dll
user32.dll
WS2_32.dll
```

## 4. Added guards

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| `p` with no speakers → notice instead of popup (`speakers.rs:169`, 지시서 요구) | 회의 시작 직후 또는 `--no-diarize`로 `p` | `No remote speakers detected yet.` |
| Empty name on Enter → close without command (`speakers.rs:205`, 지시서 요구) | 확정되지 않은 화자 선택 후 바로 Enter | 팝업 닫힘, 변경 없음 |
| Popup follows its speaker by `cluster_id` when the list updates; closes if that speaker is gone (`speakers.rs:216-226`) | 팝업이 열린 동안 새 문장이 와서 목록 순서가 바뀌거나, 재대조로 클러스터가 합쳐짐 | 선택이 같은 화자에 머무름 / 사라진 화자면 팝업 닫힘 |
| Popup list window of 6 rows (`speakers.rs:19`) | 상대 화자 7명 이상 | 목록이 선택을 따라 스크롤, 모든 화자 선택 가능 |
| ` (next launch)` suffix (`settings/render.rs:827`) | Settings에서 토글, 또는 `--no-diarize` 실행 중 Settings 열기 | 값 옆 `(next launch)` |
| SystemOnly meter start failure → `log::warn`, mode Off, next reconcile retries (`gate.rs` 기존 Full 실패 처리와 동일 경로) | 시스템 출력 장치가 없는 PC | 화자 헤더가 나오지 않음(자막은 정상) |
| `save_speaker_diarization` error → `log::warn` (`runner.rs:935-936`, 기존 `persist_layout_config` 패턴) | 일반 사용에서 없음(`config.json` 쓰기 실패) | 토글은 바뀌어 보이나 다음 실행에 반영 안 됨, `rtt.log`에 기록 |

## 5. Left out, and the result

- 팝업 마우스 클릭 대상 없음: 팝업이 열려 있는 동안 Live 마우스 클릭은 무시되고 키보드로만 조작.
- `p`를 `tui.json` `"keys"` 재바인딩 대상(현재 15개)에 넣지 않음: `p`는 고정 키.
- Settings 토글은 실행 중 즉시 적용하지 않음: 다음 실행부터 반영(`(next launch)` 표시).
- 하단 힌트 바에 `p` 미노출: `m`/`k`와 같이 README Key bindings 표로만 안내.
- `ㅔ` IME 별칭 전용 테스트 없음(`m`/`k` 별칭과 같은 `KeyMatch` 테이블 경로).

## 6. For the owner

1. **크기**: 지시서 core 추정 260줄 대비 production net 517줄(+599/-82), 중단선 780줄 이하. 증가분은 `speakers.rs` 233줄(헤더·색 ~45, 팝업 렌더 ~75, 열기/이동/제출/목록 갱신 ~70, 문서 주석), Settings 토글 저장 경로(~90줄: `assembly.rs` 저장 함수, `runner.rs` 저장 호출, `state`/`settings` 행·렌더), memo 입력 공유 리팩터(`keys.rs` +47/-21).
2. **`p` 기본 키 충돌**: 사용자가 `tui.json`에서 다른 동작을 `p`로 재바인딩해 두었다면, 이제 기본 Speakers 키와 충돌해 그 항목이 무시되고 시작 notice가 뜸. 기존 테스트 `annot_ui_tests.rs:717`이 바로 이 경우(pin → `p`)여서 `j`로 바꿈. `p`를 재바인딩 대상으로 만들지는 지시서 범위 밖이라 하지 않음.
3. **소유 경로 밖 파일 1개**: `reports/W3-review-captures.md`는 `review_ui_tests.rs`의 골든이라 Settings 행 추가로 반드시 바뀜. `RTT_UPDATE_CAPTURES=1` 재생성만 했고 수작업 편집 없음.
4. **`Cargo.lock`**: `rtt-runtime` 의존 추가에 따른 2줄 변경.
