# RTT 마이크 녹음·전사 + 화자 구분 구현 계획서 (mic-plan)

대상: `rtt-tui`. 창 버전 `rtt`의 동작은 바꾸지 않는다(3.1의 `rtt-core` 필드 추가는 컴파일을 맞추는 변경뿐이다).
작업자: W7(계약 + 세션), W8(오디오 + 시험 기록 도구), W9(자막 + 엔진 + 런타임), W6(화면 + 조립). 오케스트레이터는 사전 시험(P)을 사용자와 함께 진행하고, 검증과 병합을 맡는다.
문서끼리 다르면 이 문서의 3장(계약)과 4장(규칙)이 우선한다. 여기 없는 것은 `docs/session-plan.md`(9장 R1 포함)와 `docs/tasks/COMMON.md`를 따른다.

## 1. 목표와 범위

### 1.1 넣는 것
1. **마이크 녹음**: 녹음할 때 마이크를 별도 파일(part마다 `part-NNN.mic.flac`)로 함께 저장한다. 시스템 소리 파일은 지금과 같다.
2. **마이크 모드**: F9를 누를 때마다 `끔 → 녹음 → 녹음·전사 → 끔` 순서로 바뀐다. 처음 값은 `tui.json`의 `default_mic`(기본 `off`)이고, `--mic`가 있으면 그것이 우선한다.
3. **마이크 전사**: `녹음·전사`이고 자막이 켜져 있으면 LiveCaptions의 "마이크 오디오 포함"(Include microphone audio)을 RTT가 켠다. 끝나면 원래 값으로 돌려 놓는다.
4. **화자 구분**: 문장마다 그 시간대에 시스템 소리와 마이크 중 어느 쪽에 말소리가 있었는지 보고 `상대`·`나`·`미확인`을 판정한다. 화면에서는 상대를 왼쪽, 나를 오른쪽에 둔다(카톡 방식). 전사 파일에도 화자를 저장한다.
5. **내 말은 번역하지 않는다**: `speaker.translate_me`로 켤 수 있다. 비용이 줄어든다.
6. **답변 추천**: 판정이 켜져 있으면 마지막 **상대** 문장에 답하고, 문맥 줄에 화자를 붙인다.
7. **재생**: 마이크 트랙이 있는 세션은 두 트랙을 함께 재생한다.
8. **사전 시험(P)**: 다음 세 가지를 실제로 잰다.
   - LiveCaptions 마이크 옵션을 프로그램으로 바꿀 수 있는지
   - 자막 지연
   - 판정 정확도

   3·4·6은 시험을 통과해야 켠다. 1·2·7은 시험 결과와 상관없이 내보낸다.

### 1.2 넣지 않는 것
- 창 버전 `rtt`에 같은 기능을 넣는 것.
- 한국어로 말한 것의 전사. LiveCaptions는 한 번에 한 언어만 받아 적는다. 마이크 전용 인식 엔진도 넣지 않는다.
- 동시 발화 분리, 그리고 상대가 여러 명일 때 사람별 구분. 상대는 하나로 묶는다.
- 헤드셋이 아닌 스피커 환경의 정확도. 스피커로 들으면 상대 소리가 마이크로 새어 들어간다.
- 재생 중 트랙별 음소거·볼륨 조절, 저장된 마이크 트랙만 다시 전사하기.

### 1.3 알려진 제약 (P-2에서 실제로 잰다)
- **마이크는 다른 소리가 없을 때만 받아 적는다**: Microsoft 지원 문서는 "기기의 다른 소리를 받아 적고 있지 않을 때만 마이크 소리를 받아 적는다"고 설명한다(검색 결과 요약이며, 원문은 아직 확인하지 않았다). 그래서 상대가 쉬지 않고 말하거나 방송에 배경 소리가 계속 깔리면, 내 말이 자막에 안 나올 수 있다.
- **이 PC 환경** (2026-11-25 확인):
  - Windows 11 25H2, LiveCaptions 10.0.26100.9818
  - `HKCU\Software\Microsoft\LiveCaptions\UI`에 마이크 관련 값이 없다
  - 헤드셋은 SteelSeries Arctis Nova 5

## 2. 구조

### 2.1 crate와 소유
| crate | 소유 | 이번 변경 |
|---|---|---|
| `rtt-core` | W7 (M0, 3.1만) | `Speaker`, `LogEntry.speaker`, `CONTRACT_VERSION = 2` |
| `rtt-session-core` | W7 (M0) | 3.2 전부 |
| `rtt-session` | W7 (M2) | 마이크 트랙 녹음·매니페스트·재생, 마이크 모드, 화자 저장, 설정 |
| `rtt-audio` | W8 | `WasapiActivityMeter`, `RodioPlayer::load_tracks`, 마이크 녹음 실기기 확인, `probes/mic-drill` |
| `rtt-captions` | W9 | LiveCaptions 마이크 옵션 읽기·쓰기, 소스의 적용 루프, `probes/lc-mic` |
| `rtt-pipeline`, `rtt-store` | W9 | 화자 판정(SP), 내 말 번역 생략, 답변 문맥, 기록에 화자 저장 |
| `rtt-runtime` | W9 | 게이트 확장, 계측기·판정 연결, `probes/mic-drill-analyze` |
| `rtt-tui` (+ `rtt-uicommon` 필드 추가만) | W6 | 대화형 배치, F9, 상태 줄, `--mic`, 최종 조립 |

- M0에서 W7은 계약을 바꾸면서 **모든 crate**의 생성 코드와 `match`를 컴파일되게 채운다(3.5). 그 외에는 각자 자기 crate만 고친다.
- `rtt-ui`, `rtt-app`, `rtt-llm`은 수정 금지다(M0의 기계적 변경은 예외). `rtt-tui` 의존 트리에 slint/winit이 들어오면 안 된다(기존 규칙).
- **새로 허용하는 crate 간 의존은 아래 셋뿐이다.** 외부 의존성은 새로 넣지 않는다(필요하면 question).
  - `rtt-pipeline → rtt-session-core` (W9): `SpeakerParams`, `Activity`, `ActivityMeter`, `MicCaptionsSwitch`
  - `rtt-captions → rtt-session-core` (W9): `MicCaptionsSwitch`, `MicCaptionsState`
  - `rtt-audio → rtt-core` (W8): `Timestamp`, `Clock`

  창 버전도 `rtt-session-core`에 간접 의존하게 된다. 이 crate는 `rtt-core`와 serde만 쓰는 타입 모음이라 문제없다.
- **다른 작업자 crate가 쓰는 공개 API는 깨지 않게 바꾼다**: 구조체 필드는 기본값이 있는 생성자나 `Default`로, 함수 인자는 빌더 메서드로 더한다. main은 병합할 때마다 `scripts\check.ps1`을 통과해야 한다. 예외는 M0(3.5)뿐이다.

### 2.2 흐름
```
시스템 소리 ─┬─ Recorder(SystemOutput) ──→ part-001.flac
             └─ ActivityMeter ──────────┐
마이크 ──────┬─ Recorder(Microphone) ───→ part-001.mic.flac
             └─ ActivityMeter ──────────┤ 소스별 음성 구간 타임라인(최근 120초)
LiveCaptions(시스템 + 마이크) → rtt-captions → 엔진: 화자 판정(SP) ┘
   → LogEntry{speaker} → TUI 실시간 화면(좌·우)
                       → SessionController → TranscriptLine{speaker} → transcript.jsonl / .txt
```
- **녹음과 계측은 따로 돈다**: 녹음(Recorder)과 판정용 계측(ActivityMeter)은 서로 독립이다. 녹음하지 않을 때도 판정이 켜져 있으면 계측은 돈다. WASAPI 공유 모드에서는 여러 스트림이 같은 장치를 동시에 읽을 수 있다.
- **시각 기준은 하나다**: `rtt_core::Timestamp`(UTC 밀리초, `SystemClock`). 자막 `SentenceUpdate.at`과 계측 프레임 시각이 같은 시계를 쓴다.

### 2.3 상태 조합
| 작업 모드 \ 마이크 | 끔 | 녹음 | 녹음·전사 |
|---|---|---|---|
| 녹음만 | 지금과 같음 | 녹음하면 두 트랙 | 녹음하면 두 트랙. 자막이 꺼져 있어서 전사·판정은 없음 |
| 전사 / 번역 | 지금과 같음 | 녹음하면 두 트랙. 마이크는 자막을 만들지 않음 | 녹음하면 두 트랙 + 마이크 자막 + 화자 판정. 판정은 녹음하지 않아도 돈다 |

- 재생기가 열려 있는 동안에는 마이크 자막과 판정을 끈다. 재생 파일의 소리를 받아 적는 중이기 때문이다.
- `tui.json`의 `record_source`가 `microphone`이면 주 트랙이 이미 마이크다. 이때는 마이크 트랙을 따로 녹음하지 않는다.

## 3. 계약

### 3.1 `rtt-core` (M0, W7)
```rust
pub const CONTRACT_VERSION: u32 = 2;

/// Who said a caption sentence. Set only when speaker attribution is active (TUI).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Speaker {
    /// Heard through the system output (the other side).
    Them,
    /// Captured by the user's microphone.
    Me,
    /// Attribution ran but could not decide.
    Unknown,
}

pub struct LogEntry {
    // 기존 다섯 필드 그대로
    /// Speaker attribution; `None` when attribution is off (always `None` in the window app).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<Speaker>,
}
```
- `speaker == None`이면 직렬화 결과가 지금과 바이트 단위로 같다.
- 창 버전(`rtt-ui`)은 이 필드를 읽지 않는다.

### 3.2 `rtt-session-core` (M0, W7, `SESSION_CONTRACT_VERSION = 2`)
```rust
pub use rtt_core::Speaker;

/// Microphone handling selected with F9.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MicMode {
    /// Microphone is neither recorded nor captioned.
    #[default]
    Off,
    /// Microphone is recorded as a separate track but not captioned.
    Record,
    /// Microphone is recorded and captioned; caption lines get a speaker.
    Transcribe,
}

impl MicMode {
    /// `Record | Transcribe`.
    pub const fn records(self) -> bool;
    /// `Transcribe`.
    pub const fn captions(self) -> bool;
    /// `Off -> Record -> Transcribe -> Off`.
    pub const fn next(self) -> Self;
    /// `"off" | "record" | "transcribe"`.
    pub const fn as_str(self) -> &'static str;
    /// Inverse of `as_str`.
    pub fn parse(raw: &str) -> Option<Self>;
}

/// Tuning for voice-activity metering (rtt-audio) and speaker attribution (rtt-pipeline).
/// Defaults are provisional until P-3 fixes them.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SpeakerParams {
    /// A frame is voiced when its RMS is at least this many dB above the source's noise floor.
    pub floor_margin_db: f32, // 12.0
    /// ...and at least this loud, in dBFS.
    pub abs_floor_db: f32, // -50.0
    /// Caption text appears at least this long after the speech (ms).
    pub lag_min_ms: u64, // 300
    /// ...and at most this long (ms). Must be greater than `lag_min_ms`.
    pub lag_max_ms: u64, // 1800
    /// Minimum voiced time for a side to win (ms).
    pub min_voiced_ms: u64, // 300
    /// The winner needs at least this multiple of the other side's voiced time.
    pub dominance: f32, // 2.0
    /// Translate lines attributed to `Me`.
    pub translate_me: bool, // false
}

/// Voice activity of one capture source over a time window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Activity {
    /// Milliseconds of the window judged as voiced.
    pub voiced_ms: u64,
    /// Milliseconds of the window covered while metering was running.
    pub covered_ms: u64,
}

/// Continuous voice-activity metering of system output and microphone, independent of recording.
pub trait ActivityMeter: Send + Sync {
    /// Starts metering both sources (idempotent). Errors only if neither source opens;
    /// a source that failed reports `is_running(source) == false`.
    fn start(&self) -> Result<(), AudioError>;
    /// Stops metering and releases both devices (idempotent).
    fn stop(&self);
    /// Whether `source` is being metered right now.
    fn is_running(&self, source: CaptureSource) -> bool;
    /// Activity of `source` in the half-open window `[from, to)`. Never blocks for long.
    fn activity(
        &self,
        source: CaptureSource,
        from: rtt_core::Timestamp,
        to: rtt_core::Timestamp,
    ) -> Activity;
    /// Asynchronous failure (for example, device removed), reported once.
    fn take_failure(&self) -> Option<AudioError>;
}

/// One track of a multi-track playback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackSpec {
    /// Audio file path.
    pub path: PathBuf,
    /// Start of this track relative to the primary track's start, in ms (negative = earlier).
    pub offset_ms: i64,
}

/// Applied state of the Live Captions microphone option.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum MicCaptionsState {
    /// Not requested.
    #[default]
    Off,
    /// Requested but not applied yet (Live Captions not ready, or applying).
    Pending,
    /// Applied: Live Captions includes microphone audio.
    On,
    /// Could not be applied. User-facing Korean reason.
    Failed(String),
}

/// Request and applied state of the Live Captions microphone option, shared by the engine
/// gate (writes the request), the caption source (applies it, writes the state) and the
/// pipeline (reads both). Never panics, including on a poisoned lock.
#[derive(Debug, Default)]
pub struct MicCaptionsSwitch { /* private: AtomicBool + Mutex<MicCaptionsState> */ }

impl MicCaptionsSwitch {
    pub fn new() -> Self;
    /// Requested value, written by the gate.
    pub fn set_desired(&self, on: bool);
    pub fn desired(&self) -> bool;
    /// Applied state, written by the caption source.
    pub fn set_state(&self, state: MicCaptionsState);
    pub fn state(&self) -> MicCaptionsState;
}
```

기존 타입·trait에 더하는 것:
```rust
// trait Player
    /// Loads `tracks` to play together, paused. `tracks[0]` is primary: `MediaInfo`, position,
    /// seek targets and end detection follow it. A track is silent outside its own span.
    /// Fails (leaving nothing loaded) if any track fails to open.
    fn load_tracks(&mut self, tracks: &[TrackSpec]) -> Result<MediaInfo, AudioError>;

// trait EngineGate
    /// Requests microphone captioning and speaker attribution on or off.
    fn set_mic_captions(&self, on: bool);
    /// Whether microphone captioning is requested.
    fn mic_captions(&self) -> bool;
    /// Applied state of the Live Captions microphone option.
    fn mic_captions_state(&self) -> MicCaptionsState;

// struct TranscriptLine
    /// Speaker copied from `LogEntry.speaker`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speaker: Option<Speaker>,

// enum RecordingStatus, variant Active
        /// Microphone level while the microphone track is being recorded.
        mic_level: Option<Level>,

// enum SessionCommand
    /// Sets the microphone mode.
    SetMic(MicMode),
    /// Cycles to the next microphone mode.
    CycleMic,

// enum SessionUpdate
    /// Microphone mode and the applied Live Captions microphone state.
    Mic {
        /// Selected mode.
        mode: MicMode,
        /// Applied state (`Off` unless microphone captioning is requested).
        captions: MicCaptionsState,
    },
```
- `SessionBackend::snapshot()`은 `Mic`도 내보낸다.
- `PlayerStatus`와 `SessionSummary`는 바꾸지 않는다.

### 3.3 파일 형식 (W7, 일일 기록만 W9)
- **`session.json`**: `PartRecord`에 선택 필드 `mic`를 더한다. 매니페스트 `version`은 1로 둔다. 필드를 더하기만 하므로 이전 `rtt-tui`도 그대로 읽을 수 있다.
```rust
/// Microphone track recorded alongside a part (optional in session.json).
pub struct MicTrackRecord {
    /// File name inside the session directory, e.g. `part-001.mic.flac`.
    pub file: String,
    pub codec: AudioCodec,
    pub sample_rate: u32,
    pub channels: u16,
    pub duration_ms: u64,
    /// Microphone start minus system start (ms), measured around the two `start` calls.
    pub offset_ms: i64,
    pub complete: bool,
}
// PartRecord
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mic: Option<MicTrackRecord>,
```
```
{"index":1, "file":"part-001.flac", "origin":{"kind":"recorded"}, "codec":"flac",
 "sample_rate":48000, "channels":1, "duration_ms":61234, "started_at":…, "complete":true,
 "mic":{"file":"part-001.mic.flac", "codec":"flac", "sample_rate":48000, "channels":1,
        "duration_ms":61230, "offset_ms":4, "complete":true}}
```
- **`transcript.jsonl`**: 줄마다 `"speaker":"them"|"me"|"unknown"`를 넣는다. None이면 키를 쓰지 않는다.
- **`transcript.txt`**: 그 세션에 speaker가 있는 줄이 하나라도 있으면 영어 줄 앞에 `상대: `·`나: `·`미확인: `을 붙인다. speaker가 없는 줄에는 붙이지 않는다. 세션 전체에 speaker가 하나도 없으면 지금 형식 그대로다.
- **`tui.json`** 새 키:
  - `default_mic`: 기본 `"off"`
  - `speaker`: SpeakerParams 객체. 빠진 키는 기본값을 쓴다.
- **일일 기록**(`rtt-store` history jsonl): 줄에 `speaker`를 넣는다(None이면 키 없음). 읽을 때 `LogEntry.speaker`로 되살린다. 이 부분은 W9 담당이다.

### 3.4 시험 기록 형식 (P-2: W8이 쓰고 W9가 읽는다)
폴더는 `%TEMP%\rtt-mic-drill-<YYYYMMDD-HHMMSS>\`이다. **음성 파일은 저장하지 않는다.**

| 파일 | 한 줄(또는 내용) |
|---|---|
| `script.json` | `[{"turn":1,"speaker":"them","kind":"normal","text":"…"}, …]` (4.1의 대본) |
| `turns.jsonl` | `{"turn":1,"speaker":"them","start":<ms>,"end":<ms>}`. them은 TTS 재생 시작·끝, me는 첫 음성 프레임·마지막 음성 프레임 |
| `activity.jsonl` | `{"source":"system-output","at":<ms>,"rms_db":-32.5,"floor_db":-71.0,"voiced":true}`. 20ms 프레임마다 한 줄이고, `at`은 프레임 끝 시각 |
| `captions.jsonl` | `SentenceUpdate` 직렬화 그대로(rtt-core) |
| `meta.json` | 소스별 샘플레이트·채널, 시작 시각, SpeakerParams, LiveCaptions 마이크 옵션 상태, 도구 커밋. 장치 이름·사용자 이름은 넣지 않는다 |

시각은 모두 `Timestamp` 밀리초다.

### 3.5 M0 기계적 변경 (W7)
M0 커밋 하나만으로 워크스페이스 전체가 `scripts\check.ps1`을 통과해야 한다.
- **새 필드 채우기**:
  - `LogEntry { … }` 생성 코드(약 30곳)에 `speaker: None`
  - `TranscriptLine`에 `speaker: None`
  - `RecordingStatus::Active`에 `mic_level: None`
- **버전 테스트**: `CONTRACT_VERSION`·`SESSION_CONTRACT_VERSION` 값을 확인하는 테스트는 2로 고친다.
- **새 trait 메서드의 임시 구현**(이후 단계에서 주인이 바꾼다):
  - `Player::load_tracks` — `RodioPlayer`(rtt-audio), `FakePlayer`(rtt-session `testing`): 트랙이 1개면 `load(&tracks[0].path)`와 같고, 2개 이상이면 `AudioErrorKind::Unsupported` 오류.
  - `EngineGate`의 새 메서드 — `SharedEngineGate`(rtt-runtime), `FakeEngineGate`(rtt-session `testing`): 요청 값만 저장한다. `mic_captions_state()`는 요청이 꺼져 있으면 `Off`, 켜져 있으면 `Pending`.
- **`MicCaptionsSwitch`는 M0에서 완성한다**: 단위 테스트를 붙인다.
- **새 enum 변형을 다루는 `match`**: `SessionController::handle`의 `SetMic`·`CycleMic`은 `vec![]`을 돌려준다. `rtt-tui`의 `SessionUpdate::Mic`은 무시한다.
- 그 밖의 동작 변경은 금지다. 기존 테스트는 위 보충 말고는 고치지 않는다.

## 4. 규칙

### 4.1 사전 시험 (P)

**P-1 LiveCaptions 마이크 옵션.** W9가 `probes/lc-mic`을 만들고, 실행은 오케스트레이터가 한다.
- **시도할 방법**:
  - (a) UI Automation: 설정(톱니) 버튼 → Preferences → "Include microphone audio" 토글을 누른다. 상태는 TogglePattern 등으로 읽는다.
  - (b) 레지스트리: `HKCU\Software\Microsoft\LiveCaptions\UI\AudioCaptureMode`(DWORD; 0 없음, 1 시스템, 2 마이크, 3 둘 다)를 쓰고 LiveCaptions를 다시 실행한다. 출처는 Insider 빌드를 다룬 Elevenforum 글이어서, 이 빌드에서 동작하는지는 모른다.
- **search-first**: 먼저 LiveCaptions 설정 메뉴를 UIA로 다루는 기존 코드가 있는지 찾는다(LiveCaptions-Translator, Apache-2.0 등).
- **두 번에 나눠 진행한다**:
  1. W9: `lc-mic dump`를 만든다.
     - 기본: LiveCaptions 창의 UIA 요소 트리(컨트롤 종류, 이름, AutomationId, 지원 패턴)를 출력한다. 자막 글은 출력하지 않는다.
     - `dump --invoke <AutomationId|Name>`: 그 요소를 Invoke 또는 Expand하고, 새로 생긴 팝업까지 출력한 뒤 Esc로 닫는다.
  2. 오케스트레이터가 실행해서 결과를 W9에 넘긴다.
  3. W9: 그 결과를 보고 다음을 만든다.
     - `lc-mic get`, `lc-mic set on|off`. `set`은 바꾸기 전 값을 출력한다.
     - `lc-mic reg get`, `lc-mic reg set <0-3>`, `lc-mic reg restore`
     - 모든 명령에 `--hide`: RTT처럼 창을 숨긴 상태에서 동작한다.
     - CAP-1 구현
  4. 오케스트레이터가 통과 시험을 한다.
- **실행 규칙**:
  - 메뉴를 열었으면 반드시 닫는다.
  - 창 위치와 숨김 상태는 원래대로 둔다.
  - W9는 LiveCaptions에 붙는 실행을 하지 않는다. 빌드와 가짜 트리 단위 시험까지만 한다.
- **통과 조건**:
  - 보이는 상태와 숨긴 상태 각각에서 `set` → `get`이 5회 연속 일치한다.
  - 한 번에 3초 이내다.
  - 끝난 뒤 창 상태가 원래대로다.

**P-2 대화 연습.** W8이 `probes/mic-drill`, W9가 `probes/mic-drill-analyze`를 만든다. 실행은 오케스트레이터와 사용자가 함께 한다(약 5분).
- **준비**:
  - 사용자가 `rtt-tui`를 닫고, 헤드셋을 쓰고, 다른 소리를 끈다.
  - LiveCaptions 마이크 옵션을 켠다(P-1 도구로, 또는 직접).
- **진행**:
  - 상대 차례: Windows 기본 영어 음성(TTS)을 헤드셋으로 재생한다.
  - 내 차례: 화면에 문장을 띄우면 사용자가 읽는다. 마이크 음성이 끝나고 1.0초 조용하면 다음으로 넘어간다(Enter로 건너뛸 수 있다).
  - 다음에 읽을 내 문장은 상대 차례 동안 미리 보여 준다.
- **대본** (16턴, 상대 8·나 8):

| 턴 | 화자 | 종류 | 문장 |
|---|---|---|---|
| 1 | them | normal | Hey, welcome back to the stream. How was your weekend? |
| 2 | me | normal | It was pretty good. I finally finished that new game. |
| 3 | them | normal | Oh nice, which one did you end up playing? |
| 4 | me | normal | The space exploration one everyone keeps talking about. |
| 5 | them | normal | I heard the ending is kind of controversial. What did you think? |
| 6 | me | normal | Honestly I liked it, but the last boss was way too easy. |
| 7 | them | quick | Too easy? I died like ten times on that boss. |
| 8 | me | quick | Maybe you just need a better build. |
| 9 | them | normal | Fair enough, I was mostly using the starter weapons. |
| 10 | me | backchannel | Yeah. |
| 11 | them | normal | Anyway, are you joining the tournament next Friday? |
| 12 | me | normal | I want to, but I need to check my work schedule first. |
| 13 | them | overlap | No pressure, we can always find another player if you can't make it. |
| 14 | me | overlap | Let me get back to you by Wednesday. |
| 15 | them | normal | Sounds good, just send me a message on Discord. |
| 16 | me | backchannel | Right, will do. |

- **턴 간격**:
  - normal, backchannel: 앞 턴이 끝나고 1.5초 뒤에 시작한다.
  - quick: 0.3초 뒤에 시작한다.
  - overlap(14): 13의 TTS가 끝나기 1초 전에 화면에 "지금 읽으세요"를 띄운다.
- **기록**: 3.4 형식으로 남기고, 끝나면 폴더 경로만 출력한다.
- **분석기**:
  - 자막 문장을 대본 턴에 맞춘다(`rtt_captions::similarity` ≥ 0.6). 한 문장이 두 턴에 걸치면 "합쳐짐"으로 따로 센다.
  - 기록된 `rms_db`·`floor_db`로 voiced를 다시 계산하고, SP-3·SP-4를 아래 격자로 돌린다.
    - lag_min {200, 300, 500}
    - lag_max {1200, 1500, 1800, 2500}
    - dominance {1.5, 2, 3}
    - min_voiced {200, 300, 500}
    - floor_margin {9, 12, 15}
- **보고할 것** (기본값과 최적값 각각):
  - 종류별 정확도. 미확인은 오답으로 센다.
  - 내 턴 중 자막이 아예 안 나온 수
  - 합쳐진 문장 수
  - 지연 분포 p5·p50·p95. 지연 = 자막 첫 등장 − 말 시작(them은 TTS 시작, me는 첫 음성 프레임)

**P-3 판정.** 오케스트레이터가 한다.
- **통과 조건**: 다음 셋을 모두 만족한다.
  - P-1 통과
  - normal 턴 자막 문장의 정확도 ≥ 90%
  - 내 normal 턴 중 자막이 안 나온 것 ≤ 1
- **통과하면**:
  - 결과로 SpeakerParams 기본값을 정해 알린다. 3.2의 기본값 수정은 W7이 한다.
  - `caption_latency_ms` 기본값도 지연 p50으로 다시 본다.
- **P-1만 실패하면**:
  - 상태 읽기가 되는 경우: "LiveCaptions 설정 > Preferences > Include microphone audio를 켜 주세요" 안내로 대신하고, 켜졌는지만 확인한다.
  - 읽기도 안 되는 경우: `녹음·전사`를 숨긴다.
- **정확도가 모자라면**: 수치를 사용자에게 보고하고 결정을 받는다. 선택지는 세 가지다.
  - 파라미터 조정
  - 글 증가분 단위 판정으로 확장
  - 판정 없이 마이크 자막만 표시

### 4.2 오디오 (W8)
- **AU-1 마이크 녹음 확인**: 기존 `WasapiRecorder`(Microphone)를 시스템 녹음기와 **동시에** 돌려서 확인한다.
  - 가짜 시계 시험: 두 녹음기의 길이가 벽시계와 맞는지 확인한다(A-3과 같은 기준).
  - 실기기 확인: 1회, 10초 이하. 장치가 열리는지, 기본 형식(샘플레이트·채널·샘플 형식), 두 녹음기 합계 CPU·메모리만 본다. 파일은 바로 지우고, 내용은 듣지도 분석하지도 않는다.
- **AU-2 `WasapiActivityMeter`** (ActivityMeter 구현, 생성자 `new(params: SpeakerParams, clock: Arc<dyn Clock>)`):
  - **캡처**: 소스마다 녹음기와 별개의 스트림을 연다. 콜백은 할당·잠금·파일 쓰기 없이 링버퍼로만 넘긴다(A-4).
  - **프레임**: 계측 스레드 하나가 20ms마다 모노 RMS(dBFS)를 계산한다.
  - **시각**: 프레임 시각은 벽시계를 따른다. 루프백이 데이터를 주지 않는 구간은 무음 프레임으로 채운다(A-3과 같은 원리). 계측 중 |타임라인 − 벽시계| ≤ 100ms.
  - **잡음 바닥**: 소스별 최근 10초 프레임 dB의 10번째 백분위수. 디지털 무음은 −90dB로 자른다.
  - **voiced**: dB ≥ max(바닥 + floor_margin_db, abs_floor_db)
  - **보관**: 소스별 최근 120초(6,000프레임), 고정 크기. `covered_ms`는 그 소스의 스트림이 돌던 구간이다.
  - **조회**: `activity()`는 이진 탐색으로 찾고, 잠금은 1ms 이하로 잡는다. 엔진 스레드가 부른다.
  - **장치 실패**: 한 소스의 장치가 사라지면 그 소스만 멈추고 `take_failure`로 1회 알린다.
  - **자원 목표** (이 PC, release): 두 소스를 계측하는 동안 평균 CPU ≤ 1%, 이 crate가 더하는 메모리 ≤ 5MB. 실기기 확인은 10초 이하이고, 값은 저장하지 않는다.
  - **테스트** (가짜 입력·가짜 시계): 바닥 추정, voiced 경계, 무음 채움, 창 경계(half-open), 120초 넘김.
- **AU-3 `RodioPlayer::load_tracks`**:
  - 하나의 `MixerDeviceSink`에 트랙마다 `rodio::Player::connect_new`로 붙인다.
  - 일시정지 상태에서 모든 트랙을 같은 위치로 seek한 뒤 연달아 play한다. play·pause·seek는 모든 트랙에 함께 적용한다.
  - 위치·길이·끝 판정은 첫 트랙을 따른다. 첫 트랙이 끝나면 나머지도 멈춘다.
  - `offset_ms`가 양수면 그 트랙 시작을 늦추고, 음수면 앞당긴다.
  - 트랙이 하나뿐이면 `load`와 같다.
  - 두 트랙의 위치 차가 ≤ 30ms인지 측정해서 보고한다. 소리 내는 시험은 A-9 한도를 지킨다.
- **AU-4 `probes/mic-drill`** (4.1 P-2, 3.4 형식):
  - 계측: `WasapiActivityMeter`
  - 자막: `rtt_captions::LiveCaptionsSource`(떠 있는 LiveCaptions에 붙거나 새로 띄운다)
  - TTS: PowerShell `System.Speech`로 임시 WAV를 만들어 `RodioPlayer`로 재생한다. 사용자가 참여하는 시험이므로 A-9 한도 대신 볼륨 0.5를 쓴다.
  - 화면: crossterm 한 화면, 문구는 한국어.
  - W8은 가짜 입력 모드(자막·TTS 없음)로 기록 형식만 확인한다. 실제 실행은 오케스트레이터가 한다.

### 4.3 세션 (W7, M2)
- **MS-1 마이크 모드**: `SetMic`·`CycleMic` → 상태 갱신 → `Mic` 업데이트 → 게이트 재계산. 처음 값은 `SessionControllerConfig.initial_mic`이다. W6가 `--mic` > `default_mic` 순서로 정해서 넣는다.
- **MS-2 게이트**: 기존 C-1에 더해 `gate.set_mic_captions(mic.captions() && mode.captions() && 재생기 닫힘)`.
- **MS-3 생성자**: `SessionController::new`는 그대로 둔다.
  - 빌더 `with_mic_recorder(self, mic_recorder: Box<dyn Recorder>) -> Self`를 더한다.
  - 마이크 녹음기가 없는데 `mic.records()`이면, MS-4의 마이크 시작 실패와 같이 처리한다.
  - `SessionControllerConfig`에 `initial_mic`를 더하고, `new()`에서 기본값 `Off`로 채운다.
- **MS-4 녹음 시작** (C-3, R1-11):
  - 조건: `mic.records()`이고 `record_source == SystemOutput`.
  - 시스템 녹음기를 start한 직후 마이크 녹음기를 start한다. 파일은 `part-NNN.mic.flac`, channels 1, codec은 시스템 트랙과 같게 한다(Flac→Wav 대체도 같게).
  - `offset_ms` = 마이크 start 호출 직전 시각 − 시스템 start 호출 직전 시각.
  - 매니페스트에는 두 트랙 모두 `complete:false`로 먼저 기록한다.
  - 마이크 시작이 실패하면: 시스템 녹음은 계속하고, mic 항목은 빼고, Error `마이크를 녹음할 수 없습니다: <이유>`를 1회 낸다.
  - `record_source == Microphone`이면: 마이크 트랙 없이 녹음하고, Notice `주 녹음이 마이크라서 마이크 트랙은 따로 녹음하지 않습니다`를 1회 낸다.
- **MS-5 정지·마무리** (C-3, C-4, C-10):
  - 두 녹음기를 모두 stop하고 각 트랙 정보를 갱신한다.
  - 마이크 녹음기만 스스로 죽으면(take_failure): 마이크 트랙만 마무리하고 시스템 녹음은 계속한다. Error `마이크 녹음이 멈췄습니다: <이유>`를 1회 낸다.
  - 시스템 녹음기가 죽으면: 지금처럼 전체를 마무리한다. 마이크도 멈춘다.
- **MS-6 녹음 중 마이크 모드 변경**:
  - `records()` 값이 바뀌면: 지금 part를 마무리하고 곧바로 다음 part로 이어서 녹음한다(같은 세션). Notice `마이크 설정이 바뀌어 새 part로 이어서 녹음합니다`.
  - `records()`가 그대로면(녹음 ↔ 녹음·전사): part를 나누지 않는다.
- **MS-7 전사 탭** (C-6): 줄을 확정할 때 `LogEntry.speaker`를 복사한다. 확정 뒤 같은 엔진 id의 speaker만 바뀌어도 다시 추가한다(S-4).
- **MS-8 재생** (C-7):
  - part에 mic가 있고 파일도 있으면 `load_tracks([시스템, 마이크(offset_ms)])`로 연다.
  - 마이크 파일이 없거나 `load_tracks`가 실패하면 `load(시스템)`으로 재생한다. Notice `마이크 트랙을 열 수 없어 상대 소리만 재생합니다`를 세션을 열 때 1회 낸다.
  - part 전환과 SeekToLine으로 part를 다시 열 때도 같은 방식이다.
- **MS-9 상태** (C-9): 마이크 트랙을 녹음 중이면 `RecordingStatus::Active.mic_level` = `Some(마이크 녹음기 level)`. 업데이트는 표시 단계가 바뀔 때만 낸다(기존 규칙).
- **MS-10 `wants_tick`**:
  - 조건: 기존(R1-3) || 마지막으로 알린 `MicCaptionsState`가 `Pending`.
  - tick과 명령 처리 뒤 `gate.mic_captions_state()`가 마지막으로 알린 값과 다르면 `Mic` 업데이트를 낸다.
  - `Failed`로 바뀌면 Error `마이크 전사를 켜지 못했습니다: <이유>`를 1회 낸다.
- **MS-11** `transcript.txt` 화자 접두(3.3).
- **MS-12 `tui.json`**:
  - `default_mic`, `speaker`를 읽는다.
  - 깨진 값은 그 키만 기본값으로 쓰고 기존 Notice를 낸다(S-9). `lag_max_ms <= lag_min_ms`도 깨진 값으로 본다.
  - 파일에 쓰지는 않는다. F9는 실행 중 상태만 바꾼다.
  - `TuiConfig`의 `Eq` derive는 f32 필드 때문에 빼도 된다.
- **MS-13 복구** (S-8, R1-11): part 번호 계산에 `part-NNN.mic.*`도 넣는다. `complete:false`인 mic 트랙은 시스템 트랙과 같은 규칙으로 복구한다.
- **MS-14** 휴지통, 외부 파일 등 나머지 규칙은 그대로다. 외부 파일 세션에는 마이크 트랙이 없다.

### 4.4 자막·엔진·런타임 (W9)

**자막 (`rtt-captions`)**
- **CAP-1**: `LiveCaptionsController`에 두 메서드를 더한다. 방법은 P-1 결과를 따른다.
  - `include_microphone(&self) -> Result<bool, ControllerError>`
  - `set_include_microphone(&mut self, on: bool) -> Result<(), ControllerError>`

  창을 잠깐 보여야 한다면, 끝난 뒤 RTT의 숨김 상태(`fix_and_hide`)로 되돌린다.
- **CAP-2**: 빌더 `LiveCaptionsSource::with_mic_switch(self, switch: Arc<MicCaptionsSwitch>) -> Self`를 더한다. `from_config(…)` 뒤에 이어 쓸 수 있어야 한다.
  - 소스 스레드가 적용하는 때: 연결 직후, 재연결·LiveCaptions 재실행 직후, `switch.desired()`가 바뀌었을 때.
  - 원하는 값은 폴링 주기마다 비교한다. 같은 값을 반복해서 적용하지 않는다.
  - `switch.set_state`로 기록하는 값:
    - 적용하는 중: `Pending`
    - 적용 결과: `On` 또는 `Failed(이유)`
    - 원하는 값이 꺼졌을 때: CAP-3대로 되돌린 뒤 `Off`
- **CAP-3 원상 복구**: 처음 바꾸기 전 값을 기억해 둔다.
  - 되돌리는 때: 원하는 값이 꺼질 때, 소스를 정지·종료할 때
  - RTT가 띄운 LiveCaptions는 기존대로 닫는다.
- **CAP-4 실패**: `Failed(이유)`로 두고 30초 뒤 한 번 다시 시도한다. 자막 읽기는 계속한다.
- **CAP-5**: 스위치가 없거나 원하는 값이 한 번도 켜지지 않았으면 LiveCaptions 설정을 읽지도 바꾸지도 않는다. 마이크를 안 쓰는 사람에게는 동작 변화가 0이다.

**엔진 (`rtt-pipeline`)**
- **SP-1 판정 조건**: 아래가 모두 성립해야 한다. 아니면 새 항목의 speaker는 None이다. 이미 정해진 speaker는 지우지 않는다.
  - 엔진에 계측기와 스위치가 연결되어 있다(RT-2).
  - `switch.desired()`가 켜져 있다.
  - `switch.state() == MicCaptionsState::On`이다.
  - 계측기가 두 소스 모두 돌고 있다(`is_running`).
- **SP-2 문장 시각**:
  - `first_at` = 그 문장 첫 업데이트의 `at`
  - `last_growth_at` = 글이 바뀐 마지막 업데이트의 `at`
- **SP-3 창**: `[first_at − lag_max_ms, last_growth_at − lag_min_ms)`.
- **SP-4 판정**: `s = activity(SystemOutput, 창)`, `m = activity(Microphone, 창)`로 계산한다. 위에서부터 순서대로 본다.
  1. 어느 쪽이든 `covered_ms`가 창 길이의 50% 미만 → Unknown
  2. `m.voiced ≥ min_voiced` && `m.voiced ≥ dominance × s.voiced` → Me
  3. `s.voiced ≥ min_voiced` && `s.voiced ≥ dominance × m.voiced` → Them
  4. 그 외 → Unknown

  이 판정은 순수 함수 `speaker::judge(window_ms, s, m, &params) -> Speaker`로 공개한다. 분석기가 이 함수를 쓴다.
- **SP-5 다시 판정**: 그 문장의 업데이트가 올 때마다 다시 판정한다. speaker가 바뀔 때만 `EntryUpsert`를 낸다.
- **SP-6 번역**:
  - speaker가 Me이고 `translate_me`가 꺼져 있으면, 중간 번역·확정 번역 요청을 만들지 않는다.
  - 문장이 닫히면 `Done`, `translation = None`으로 둔다(G-1에서 번역이 꺼졌을 때와 같은 처리).
  - 이미 나간 요청의 결과는 버린다(G-2와 같은 방식).
  - 뒤에 Me가 아니게 바뀌면 그때부터 일반 규칙을 따른다. Them·Unknown·None은 기존 규칙 그대로다.
- **SP-7 답변**:
  - SP-1 조건이 성립하면 `collect_reply_lines`가 줄 앞에 `Them: ` 또는 `Me: `를 붙인다. Unknown·None은 `Them: `이다.
  - 마지막 Them 줄 뒤에 오는 Me 줄은 뺀다. 프롬프트는 마지막 문장에 답하기 때문이다.
  - Them 줄이 하나도 없으면 기존 실패 문구를 낸다.
  - SP-1 조건이 성립하지 않으면 지금과 바이트 단위로 같다. `rtt-llm` 프롬프트는 바꾸지 않는다.
- **SP-8 기록**: 저장할 때의 speaker를 일일 기록에 함께 저장하고(3.3), `HistoryLoaded`에서 되살린다. 저장 뒤 바뀐 speaker는 반영하지 않아도 된다. 정본은 세션 전사다.
- **SP-9 로그**: debug 로그에는 문장 id, 창 길이, s·m의 voiced, 결과만 남긴다. 글 내용은 남기지 않는다(C-SEC-4).

**런타임 (`rtt-runtime`)**
- **RT-1 `SharedEngineGate`**:
  - `new(captions, translation)`은 그대로 둔다. 다음 둘을 더한다.
    - 빌더 `with_speaker(self, meter: Arc<dyn ActivityMeter>, params: SpeakerParams) -> Self`
    - `mic_switch(&self) -> Arc<MicCaptionsSwitch>`. 스위치는 게이트가 항상 하나 갖고 있다.
  - 실제 효과는 `captions() && mic_captions()`일 때 켜진다.
    - 켜질 때: `meter.start()` 다음 `switch.set_desired(true)`
    - 꺼질 때: `switch.set_desired(false)` 다음 `meter.stop()`
  - G-6(200ms 디바운스)은 그대로다.
  - `mic_captions_state()`는 위에서부터 처음 맞는 것을 돌려준다.
    1. 요청이 꺼져 있다 → `Off`
    2. 계측기가 없거나 `start`가 실패했다 → `Failed("화자 구분 계측기를 열 수 없습니다")`
    3. 자막이 꺼져 있다 → `Off`
    4. 그 외 → `switch.state()`
- **RT-2 `start_gated`**: 시그니처는 그대로 둔다.
  - 게이트에 계측기가 있으면 계측기·`SpeakerParams`·스위치를 `PipelineDeps` 빌더로 엔진에 넘긴다.
  - 계측기가 없으면 넘기지 않는다. 판정은 하지 않는다.
- **RT-3 계측기 실패**: 엔진 tick에서 `meter.take_failure()`를 확인한다. 실패가 있으면 `UiUpdate::Notice("화자 구분을 멈췄습니다: <이유>")`를 1회 낸다. 판정은 SP-1의 `is_running` 조건 때문에 저절로 멈춘다.
- **RT-4**: `probes/mic-drill-analyze`(4.1 P-2).

### 4.5 화면 (W6)
- **MU-1 F9**: 모든 화면에서 `CycleMic`. 탐색기가 열려 있으면 탐색기가 키를 먼저 받는다. 실시간 화면 키 안내에는 폭이 될 때 `F9 마이크`를 F2 다음에 넣는다.
- **MU-2 상태 줄 오른쪽**:
  - 예: `번역 · 마이크 녹음 · 오늘 $0.03`, `번역 · 마이크 전사 · …`
  - 마이크가 꺼져 있으면 생략한다.
  - `Pending`이면 `마이크 전사…`, `Failed`면 `마이크 전사 실패`(danger).
  - 녹음만 모드에서 `녹음·전사`는 `마이크 전사`를 muted로 보여 준다.
  - 폭이 모자라면 비용 → 마이크 표시 순으로 줄인다. 모드는 끝까지 남긴다(U-3).
- **MU-3 상태 줄 왼쪽** (녹음 중이고 마이크 트랙도 녹음 중일 때):
  - `● 00:12:34 상대 ▃▅▂ 나 ▂▁▁ 회의-1125`. 레이블과 레벨은 muted다.
  - 마이크 트랙이 없으면 지금 그대로다.
  - 폭이 모자라면 세션 이름 → 마이크 레벨 → 레벨 순으로 줄인다(U-3 확장).
- **MU-4 대화형 배치**:
  - **켜지는 조건**: 그 화면의 항목 목록 전체(실시간은 메모리에 있는 기록 전체, 재생은 전사 전체) 중 speaker가 Some인 것이 하나라도 있으면 실시간·재생 화면을 대화형으로 그린다. 하나도 없으면 지금과 **완전히 같게** 그린다(렌더 결과 동일).
  - **상대·미확인·None**: 왼쪽 정렬. 한 항목의 폭은 내용 폭의 80%다(내림, 최소 30칸, 내용 폭보다 크면 내용 폭). 한국어 위·영어 아래, 색 규칙은 지금 그대로.
  - **나**: 줄마다 오른쪽 끝을 내용의 오른쪽 끝에 맞춘다(한글 폭 2칸 기준). 폭 80%. 영어만 body로 보여 준다. 번역이 있으면(`translate_me`) 그 아래에 한국어를 muted로. 굵게나 강조는 쓰지 않는다.
  - **강조**(primary 굵게): 마지막 상대·미확인·None 항목 하나에만 준다. 내 항목은 가장 최신이어도 강조하지 않는다.
  - **순서**: 새 항목이 아래로 오는 시간 순서를 항상 지킨다. 지금의 "현재 문장 칸" 구조로 이게 어렵다면, 구조를 바꾸기 전에 question을 보낸다.
  - **장식 금지**: 말풍선·테두리·배경·이름표 없이 정렬만으로 구분한다. 항목 사이 간격은 지금 규칙 그대로다.
  - **좁은 창**(U-4 대체 배치): 같은 규칙을 쓴다. 폭이 40 미만이면 80% 대신 100%를 쓰고, 오른쪽 정렬은 유지한다.
- **MU-5 재생 화면**: 전사 목록(U-8)도 MU-4와 같은 배치로 그린다. selected 배경은 그 항목이 차지한 줄의 내용 폭 전체에 깐다.
- **MU-6**: `--mic off|record|transcribe` (U-10에 추가).
- **MU-7 조립** (M5): 자막 소스·계측기·엔진은 같은 `SystemClock`을 쓴다.
  - 계측기: `Arc::new(WasapiActivityMeter::new(params, clock))`
  - 게이트: `SharedEngineGate::new(…).with_speaker(meter, params)`
  - 자막 소스: `LiveCaptionsSource::from_config(…).with_mic_switch(gate.mic_switch())`
  - 세션: `SessionController::new(…).with_mic_recorder(마이크용 WasapiRecorder)`
  - `cfg.initial_mic`: `--mic`가 있으면 그 값, 없으면 `default_mic`
- **MU-8 테스트**:
  - 폭 40·80·120
  - 한글·영어가 섞인 오른쪽 정렬 줄이 정확히 오른쪽 끝에 닿는지
  - 배경색 0
  - 마이크가 꺼져 있을 때 기존 렌더 결과와 같은지
  - F9 순환
  - 상태 줄 축약 순서
- **MU-9 demo**: 가짜 백엔드 demo에 대화형 장면을 넣는다(상대·나·미확인, 내 문장이 최신인 경우 포함). 오케스트레이터가 Windows Terminal에서 캡처해 확인한다.

## 5. 단계와 병합 순서
1. **M0** (W7): 3.1·3.2·3.5 → 오케스트레이터 검증(창 버전 빌드·테스트 포함) → main.
   - M0을 기다리지 않고 시작할 수 있는 것:
     - W9: `probes/lc-mic dump`
     - W8: AU-1, 계측 내부(프레임 RMS·잡음 바닥·타임라인)
   - 나머지(`ActivityMeter` 구현, `probes/mic-drill`, `speaker::judge`, 분석기)는 M0 병합 뒤에 한다. 계약 타입을 쓰기 때문이다.
2. **P-1 → P-2 → P-3** (오케스트레이터, P-2는 사용자 참여): 도구가 준비되는 대로 진행한다.
3. **병렬** (M0 병합 뒤 각자 `git merge main`):
   - W7: M2
   - W8: AU-2·AU-3 trait 구현
   - W9: CAP·SP·RT
   - W6: MU-1~6, MU-9(가짜 백엔드)
4. **M5** (W6): 나머지가 main에 들어간 뒤 조립한다(MU-7).
5. **오케스트레이터 실기기 확인 후 설치**:
   - 두 트랙 녹음·재생
   - 사용자가 말하면서 좌우 배치 확인
   - 내 문장 번역 요청 0건
   - 마이크를 끄면 기존과 같은지

P-3 결과가 늦어지더라도 3·4는 진행한다. P-3 판정은 5보다 먼저 끝낸다.

## 6. 인수 기준
- `scripts\check.ps1`을 통과한다.
- 비-테스트 코드에 unwrap/expect/panic!이 0건이다. `unsafe`는 `rtt-captions`의 Win32/UIA 호출에서만, 기존처럼 SAFETY 주석과 함께 허용한다.
- 4장의 규칙마다 이름으로 찾을 수 있는 테스트가 있다. 보고서에 규칙 ↔ 테스트 표를 넣는다.
- **마이크를 끄면 지금과 같다**:
  - 렌더 결과가 같다.
  - `session.json`에 mic 키가 없다.
  - `transcript.jsonl`에 speaker 키가 없다.
  - 번역 요청 수가 같다.
  - LiveCaptions 설정 접근이 0회다.
- 실제 OpenAI 호출은 0회다.
- 사용자가 실행 중인 `rtt.exe`, `rtt-tui.exe`, `LiveCaptions.exe`를 건드리지 않는다. LiveCaptions 설정을 바꾸는 실행은 오케스트레이터만 한다.
- 보고서는 `reports/<번호>-mic-<단계>.md`. session-plan 6장 항목에 실측값을 더한다.

## 7. 정해 둔 것과 이유
- **rtt-core에 필드를 더하는 이유**: 화자는 문장의 속성이고, 엔진(번역 생략)·화면·세션 저장이 같은 값을 써야 한다. 화자를 별도 메시지로 보내면 문장 갱신과 화자 갱신의 순서를 맞추는 규칙이 하나 더 필요해진다. 선택 필드라서 None이면 직렬화가 같고, 창 버전 동작은 바뀌지 않는다. session-plan 7장의 "rtt-core 수정 안 함"에 대한 예외다.
- **파일을 두 개로 저장하는 이유**: 두 장치는 샘플레이트와 시계가 다를 수 있다. 스테레오 한 파일로 합치려면 리샘플링과 시계 보정이 필요하고, 한쪽 장치가 죽으면 다른 쪽도 영향을 받는다. 지금 녹음기를 그대로 두 번 쓰면 된다.
- **녹음과 계측을 나누는 이유**: 녹음하지 않을 때도 실시간 화면에서 화자를 구분해야 한다.
- **문장 단위로 판정하는 이유**: LiveCaptions는 화자도 단어 시각도 주지 않는다. 한 문장 안에서 화자가 바뀌면 미확인으로 남긴다. 부족하면 P-3에서 글 증가분 단위로 넓힌다.
- **미확인을 왼쪽에 두고 번역하는 이유**: 마이크 전사를 켜기 전에는 모든 문장이 상대였다. 모를 때는 지금 동작에 가깝게 둔다.
- **내 말을 번역하지 않는 이유**: 내가 한 말이라 번역이 필요 없고, 비용이 줄어든다.
- **part를 나누는 이유**(MS-6): 한 part 안에서 트랙 구성이 바뀌지 않아야 재생·정렬 규칙이 단순해진다.
- **F9를 쓰는 이유**: IME와 상관없이 동작하고, 기존 F2~F7과 겹치지 않는다. F8은 탐색기에서 드라이브 선택에 쓰고 있다.
- **사전 시험을 먼저 하는 이유**: LiveCaptions 마이크 옵션을 프로그램으로 바꿀 수 있는지, 지연이 얼마인지, 판정이 맞는지는 문서로 알 수 없다.
- **판정을 엔진에서 하는 이유**: 엔진이 이미 문장 상태와 번역 결정을 갖고 있다. 판정 결과로 번역 요청 여부가 바로 정해진다.

## 8. COMMON.md·session-plan 8장과 달라지는 점
- **작업 폴더·브랜치**: 그대로 쓴다(W6 `rtt/w6-tui`, W7 `rtt/w7-session`, W8 `rtt/w8-audio`, W9 `rtt/w9-gate`). 시작 전에 `git merge main`을 한다. 커밋 메시지 끝에 단계를 붙인다: `(M0)`, `(M2)`, `(P-1)` 등.
- **수정 허용 범위**:
  - W9: `rtt-captions`, `rtt-store` (이 문서 범위 안에서)
  - W7: M0에서만 다른 crate의 생성 코드·`match` 보충(3.5)
  - W6: `rtt-uicommon`은 필드 추가만(창 버전 동작 불변)
- **사용자가 지금 `rtt-tui`를 쓰고 있다**: LiveCaptions에 붙거나 설정을 바꾸는 실행, 마이크를 켜는 실행은 하지 않는다. 예외는 두 가지다.
  - W8의 AU-1·AU-2 실기기 확인(각 10초 이하, 내용 확인 금지, 즉시 삭제)
  - A-9 한도 안의 재생 시험
- **P단계 도구**: 실행은 오케스트레이터가 한다. 작업자는 빌드와 가짜 입력 시험까지만 한다.
- **시험 데이터**(자막 글, 계측값): 임시 폴더에만 두고 끝나면 지운다. 커밋하거나 보고서에 인용하지 않는다.

## 9. 사용자에게 필요한 것
- **P-2 연습** (약 5분):
  - `rtt-tui`를 닫는다.
  - 헤드셋을 쓰고 다른 소리를 끈다.
  - 화면에 뜨는 영어 문장 8개를 읽는다. 그 사이에 영어 음성이 8번 나온다.
- **마이크 전사는 영어로 말할 때만 쓸모가 있다**: 한국어로 말할 때는 `녹음`(전사 없음)을 쓴다.
