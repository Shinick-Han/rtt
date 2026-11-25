# RTT 녹음·재생·세션 + 화면 구조 구현 계획서 (session-plan)

대상: `rtt-tui` (터미널 앱). 창 버전 `rtt`(crates/rtt-ui, rtt-app)와 `rtt-core`(CONTRACT_VERSION 1)는 이 작업에서 **수정하지 않는다**.
작업자: W7(계약 crate + 세션), W8(오디오), W9(엔진 게이트), W6(화면). 오케스트레이터가 검증·병합한다.
문서끼리 다르면 이 문서의 3장(계약)과 4장(규칙)이 우선한다. 공통 작업 규칙은 docs/tasks/COMMON.md 를 따르되, 이 문서 8장이 달라지는 점이다.

## 1. 목표와 범위

### 1.1 넣는 것
1. **녹음**: 시스템 소리(헤드셋으로 들리는 소리)를 파일로 저장. 마이크를 대신 고를 수 있다.
2. **세션**: 세션 폴더 하나에 녹음 파일(part)들과 전사 파일을 따로 저장. 새 세션으로 바꾸기, 기존 세션에 이어서 저장.
3. **모드 3가지**: 번역(자막+번역), 전사(자막만, API 호출 0), 녹음만(자막도 끔, LiveCaptions를 띄우지 않음).
4. **재생기**: 세션 또는 외부 오디오 파일 재생. 전사가 있으면 재생 위치를 따라 문장 강조, 문장을 골라 그 시점으로 이동. 전사가 없는 외부 파일은 재생하면서 실시간 전사(모드에 따라 번역).
5. **탐색**: 세션 목록 화면 + 외부 파일을 고르는 파일 탐색기 + `rtt-tui play <파일>`.
6. **화면 구조**: 가는 틀, 틀 윗선의 탭(실시간·세션·재생), 틀 아랫선의 키 안내, 틀 밖 상태 줄.

### 1.2 이번에 넣지 않는 것
- 창 버전 `rtt`에 같은 기능 넣기. 시스템 소리와 마이크 동시(혼합) 녹음. 배속 재생. 손실 압축(Opus/MP3) 녹음.
- 전사만 해 둔 세션을 나중에 번역하기. 이미 전사가 있는 파일 다시 전사하기. 파일 끌어다 놓기. 헤드셋 미디어 버튼.
- 큰 글자(두 배 크기 줄, 그림). 모바일·프롬프터.

## 2. 구조

### 2.1 crate
| crate | 소유 | 내용 | 의존 |
|---|---|---|---|
| `rtt-session-core` (신규) | W7(S0) | 3장의 계약 타입·trait만. 로직 없음 | serde, rtt-core |
| `rtt-session` (신규) | W7(S1) | 세션 저장소, 설정, SessionController(SessionBackend 구현), 전사 탭 | rtt-session-core, rtt-core, serde_json, time |
| `rtt-audio` (신규) | W8 | Recorder(WASAPI 루프백/마이크 → 파일), Player, 레벨 계산 | rtt-session-core, cpal, rodio 등 |
| `rtt-pipeline`, `rtt-runtime` (수정) | W9 | 번역 on/off 스위치, 자막 게이트, `start_gated` | 기존 + rtt-session-core |
| `rtt-tui` (수정) | W6 | 화면 구조, 세션·재생 화면, 탐색기, 조립 | 위 전부 |

`rtt-ui`, `rtt-app`, `rtt-core`, `rtt-captions`, `rtt-llm`, `rtt-store`, `rtt-uicommon`은 수정 금지(W9가 rtt-captions를 **읽는 것**은 허용). `rtt-tui`의 의존 트리에 slint/winit이 들어오면 안 된다.

### 2.2 실행 모델
- SessionController는 **TUI 루프 스레드 하나**가 소유한다(단일 스레드, 잠금 없음). 루프가 (a) 키 → SessionCommand, (b) 엔진에서 온 UiUpdate → `on_ui_update`, (c) 주기 tick 을 호출하고, 돌려받은 SessionUpdate를 화면 상태에 적용한다.
- 오디오 입출력 스레드는 `rtt-audio` 안에만 있다. Recorder/Player는 **폴링 방식**(콜백 없음)으로 상태를 읽게 한다.
- 다시 그리기: 지금처럼 상태가 바뀔 때만 그린다. 예외는 녹음 중·재생 중(초 표시와 레벨, 최대 4Hz)과 답변 생성 중 스피너(기존)뿐이다. 아무것도 안 하는 대기 상태의 주기적 다시 그리기는 0회.

## 3. 계약 (`rtt-session-core`) — W7이 S0에서 이 내용 그대로 만든다

모든 타입은 `#[derive(Debug, Clone, PartialEq)]` 이상, 직렬화가 필요한 것은 `Serialize, Deserialize`. `#![forbid(unsafe_code)]`. 공개 항목마다 문서 주석. 아래 시그니처·이름·변형(variant)을 바꾸지 않는다. 바꿔야 하면 question 보고.

```rust
pub const SESSION_CONTRACT_VERSION: u32 = 1;

// ---- 모드
#[serde(rename_all = "kebab-case")]
pub enum WorkMode { RecordOnly, Transcribe, Translate }      // Default = Translate
impl WorkMode {
    pub const fn captions(self) -> bool;      // RecordOnly=false, 나머지 true
    pub const fn translation(self) -> bool;   // Translate만 true
    pub const fn next(self) -> Self;          // Translate -> Transcribe -> RecordOnly -> Translate
    pub const fn as_str(self) -> &'static str; // "record-only" | "transcribe" | "translate"
    pub fn parse(raw: &str) -> Option<Self>;
}

// ---- 오디오 공통
pub struct AudioPos { pub part: u32, pub offset_ms: u64 }     // part는 1부터
#[serde(rename_all = "kebab-case")]
pub enum CaptureSource { SystemOutput, Microphone }            // Default = SystemOutput
#[serde(rename_all = "lowercase")]
pub enum AudioCodec { Flac, Wav }
pub struct RecorderConfig { pub source: CaptureSource, pub channels: u16, pub codec: AudioCodec } // channels: 1 또는 2
pub struct PartInfo { pub codec: AudioCodec, pub sample_rate: u32, pub channels: u16, pub duration_ms: u64, pub bytes: u64 }
pub struct MediaInfo { pub duration_ms: Option<u64>, pub sample_rate: u32, pub channels: u16 }
pub struct Level { pub peak: f32, pub rms: f32 }               // 0.0..=1.0 선형, Default = 0
pub enum AudioErrorKind { NoDevice, Unsupported, Io, Backend, Busy, NotLoaded }
pub struct AudioError { pub kind: AudioErrorKind, pub message: String } // Display + std::error::Error

pub trait Recorder: Send {
    /// out_path 에 새 파일을 만들고 캡처를 시작한다. 부모 폴더는 호출자가 만든다. 블로킹하지 않는다.
    fn start(&mut self, out_path: &std::path::Path, cfg: &RecorderConfig) -> Result<(), AudioError>;
    fn is_recording(&self) -> bool;
    /// 현재 part에 지금까지 기록된 오디오 길이(ms). 벽시계와 맞는다(4장 A-3).
    fn elapsed_ms(&self) -> u64;
    /// 최근 레벨. UI tick에서 불러도 될 만큼 싸다(잠금 없음).
    fn level(&self) -> Level;
    /// 파일을 마무리하고 정보를 돌려준다. 녹음 중이 아니면 Err(kind=NotLoaded).
    fn stop(&mut self) -> Result<PartInfo, AudioError>;
    /// 캡처가 스스로 죽었으면(장치 제거 등) 한 번만 Some. 그때도 파일은 마무리되어 있어야 한다.
    fn take_failure(&mut self) -> Option<AudioError>;
}

pub trait Player: Send {
    /// 파일을 연다(일시정지 상태). 이전에 열린 것은 닫는다.
    fn load(&mut self, path: &std::path::Path) -> Result<MediaInfo, AudioError>;
    fn play(&mut self);
    fn pause(&mut self);
    fn is_playing(&self) -> bool;
    fn seek_to(&mut self, ms: u64) -> Result<(), AudioError>;   // 길이를 넘으면 끝으로 맞춘다
    fn position_ms(&self) -> u64;
    fn is_finished(&self) -> bool;                              // 끝까지 재생됨
    fn unload(&mut self);
    fn take_failure(&mut self) -> Option<AudioError>;
}

// ---- 엔진 게이트 (W9가 구현, W7이 사용)
pub trait EngineGate: Send + Sync {
    fn set_captions(&self, on: bool);
    fn set_translation(&self, on: bool);
    fn captions(&self) -> bool;
    fn translation(&self) -> bool;
}

// ---- 세션
pub struct SessionId(pub String);                               // 세션 폴더 이름과 같다
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PartOrigin { Recorded, External { path: std::path::PathBuf } }
pub struct SessionSummary {
    pub id: SessionId, pub name: String, pub created_at: rtt_core::Timestamp,
    pub total_duration_ms: u64, pub parts: u32, pub lines: u32,
    pub has_translation: bool, pub external: bool, pub missing_media: bool,
}
pub struct TranscriptLine {
    pub sentence: u64,                    // rtt_core::SentenceId.0
    pub pos: AudioPos, pub end_ms: Option<u64>, pub at: rtt_core::Timestamp,
    pub source: String, pub translation: Option<String>,
}

pub enum SessionCommand {
    SetMode(WorkMode), CycleMode,
    ToggleRecording, NewSession, ContinueSession(SessionId),
    RefreshList, Rename { id: SessionId, name: String }, Trash(SessionId),
    OpenSession(SessionId), OpenFile(std::path::PathBuf), ClosePlayer,
    PlayPause, SeekBy(i64), SeekTo(u64), SeekToLine(usize),
}
pub enum RecordingStatus {
    Idle,
    Active { session: SessionId, name: String, part: u32, elapsed_ms: u64, level: Level },
}
pub enum PlayerStatus {
    Closed,
    Open { session: SessionId, title: String, duration_ms: Option<u64>, position_ms: u64,
           playing: bool, finished: bool, current_line: Option<usize>, live_transcribing: bool },
}
pub enum SessionUpdate {
    Mode(WorkMode),
    Recording(RecordingStatus),
    List(Vec<SessionSummary>),                // 최신이 앞
    Player(PlayerStatus),
    Transcript(Vec<TranscriptLine>),          // 재생기에 열린 세션의 전체 줄(시작 위치 순)
    TranscriptUpsert(TranscriptLine),         // 같은 sentence 가 있으면 교체, 없으면 순서에 맞게 삽입
    Notice(String),
    Error(String),
}

pub trait SessionBackend {
    fn handle(&mut self, cmd: SessionCommand) -> Vec<SessionUpdate>;
    fn on_ui_update(&mut self, update: &rtt_core::UiUpdate) -> Vec<SessionUpdate>;
    fn tick(&mut self) -> Vec<SessionUpdate>;
    fn wants_tick(&self) -> bool;             // 녹음 중이거나 재생기가 열려 재생 중일 때만 true
    fn snapshot(&self) -> Vec<SessionUpdate>; // 현재 Mode, Recording, List, Player (화면 초기화용)
    fn shutdown(&mut self) -> Vec<SessionUpdate>;
}
```

## 4. 규칙

### 4.1 세션 저장 (W7)
- S-1 위치: `sessions_dir`(기본 `%USERPROFILE%\Documents\RTT`, 그 폴더의 부모가 없으면 `<data_dir>\sessions`). 세션 하나 = 폴더 하나, 이름 = SessionId = 지역 시각 `YYYYMMDD-HHMMSS`(겹치면 `-2`, `-3`…).
- S-2 파일: `session.json`(매니페스트), `part-001.flac`(또는 `.wav`), `part-002…`, `transcript.jsonl`(기계용, 추가만), `transcript.txt`(사람용, 다시 만들 수 있는 산출물).
- S-3 매니페스트: `{version:1, id, name, created_at, updated_at, parts:[{index, file, origin, codec, sample_rate, channels, duration_ms, started_at, complete}]}`. 쓰기는 임시 파일 + rename(원자적). part 시작 시 `complete:false`로 먼저 기록하고 stop 때 갱신한다.
- S-4 `transcript.jsonl`: 한 줄 = TranscriptLine. 줄마다 flush. 같은 sentence가 다시 오면 **다시 추가**하고, 읽을 때 마지막 것이 이긴다. 정렬은 (part, offset_ms, sentence).
- S-5 `transcript.txt`: 녹음 정지·재생기 닫기·종료 때 통째로 다시 쓴다. 형식: `[HH:MM:SS] 영어 원문` 다음 줄에 번역이 있으면 들여쓰기 없이 번역, 항목 사이 빈 줄. part가 2개 이상이면 part 경계에 `--- part 2 ---`. 시각은 세션 내 누적 위치(앞선 part 길이 합 + offset).
- S-6 휴지통: Trash는 폴더를 `<sessions_dir>\.trash\<id>-<유닉스초>`로 **옮긴다**. 삭제 API를 쓰지 않는다. 녹음 중이거나 재생기에 열린 세션은 거부(Notice).
- S-7 외부 파일: OpenFile(path)는 절대경로가 같은 External 세션을 찾아 재사용하고, 없으면 만든다(오디오는 복사하지 않는다). 원본이 없으면 `missing_media=true`, 열 때 Error.
- S-8 복구: 시작 때 `complete:false`인 part는 파일이 있으면 그대로 두고 길이를 알 수 있으면 채운다. 어떤 경우에도 사용자 파일을 지우지 않는다. 깨진 `session.json`/jsonl 줄은 건너뛰고 Notice 1회.
- S-9 설정: `<data_dir>\tui.json` `{sessions_dir, record_source, record_channels, caption_latency_ms, default_mode, last_open_dir}`. 없거나 깨지면 기본값(SystemOutput, 1, 1500, translate). 모르는 키는 무시.
- S-10 비밀·사생활: 자막·전사 글, 파일 경로의 사용자 이름을 로그에 남기지 않는다(기존 C-SEC-4). 로그에는 건수·길이·id만.

### 4.2 제어 (W7, SessionController)
- C-1 게이트: 상태가 바뀔 때마다 `gate.set_captions(mode.captions() && !following)`, `gate.set_translation(mode.translation())`. `following` = 재생기가 전사가 이미 있는 세션을 연 상태.
- C-2 배타: 재생기가 열려 있으면 ToggleRecording 거부(Notice `재생 중에는 녹음할 수 없습니다`). 녹음 중이면 OpenSession/OpenFile 거부(Notice `녹음 중에는 재생할 수 없습니다`).
- C-3 ToggleRecording: 녹음 중이면 stop → PartInfo로 매니페스트 갱신 → transcript.txt 다시 쓰기. 아니면 활성 세션이 없을 때 새 세션을 만들고 다음 part 번호로 start.
- C-4 NewSession: 녹음 중이면 stop·마무리 후 새 세션을 만들고 **곧바로 녹음을 이어서 시작**한다. 녹음 중이 아니면 활성 세션만 비운다.
- C-5 ContinueSession(id): External 세션이면 거부. 녹음 중이면 먼저 stop. 그 세션을 활성으로 하고 새 part로 녹음 시작.
- C-6 전사 탭(`on_ui_update`): 타임라인이 있을 때만 동작한다. 타임라인 = 녹음 중(part, recorder.elapsed_ms) 또는 재생기 live_transcribing(part 1, player.position_ms).
  - EntryUpsert에서 처음 보는 id → 시작 위치 = 타임라인 현재값 − `caption_latency_ms`(0 아래로 내려가지 않게).
  - state가 Done 또는 Failed가 되면 줄을 확정해 jsonl에 추가하고 TranscriptUpsert를 낸다(Failed는 translation=None). end_ms = 그 시점 타임라인 값.
  - 같은 id가 다시 Done이 되면 다시 추가(S-4).
  - 타임라인이 끝날 때(녹음 정지, 재생기 닫기) 아직 확정 안 된 id는 그때까지의 글로 확정한다.
  - HistoryLoaded, Reply, Stats, Source, Notice는 무시한다.
- C-7 재생: OpenSession/OpenFile → player.load(일시정지) → Transcript(전체 줄) + Player(Open). 전사가 없고 `mode.captions()`면 live_transcribing=true. PlayPause, SeekBy(±ms), SeekTo, SeekToLine(n: 그 줄의 offset으로, part가 다르면 그 part 파일을 load). 여러 part 세션은 part가 끝나면 다음 part를 이어서 재생한다. 마지막 part 끝에서 finished=true, 위치는 끝에 둔다.
- C-8 current_line: 누적 위치가 줄의 시작 이상인 마지막 줄. 줄이 없으면 None.
- C-9 tick: recorder/player의 take_failure를 확인해 Error로 알리고 상태를 정리한다. Recording/Player 상태가 바뀌었을 때만 update를 낸다(초 단위 표시가 바뀌거나 레벨 표시 단계가 바뀔 때. 최대 4Hz).
- C-10 shutdown: 녹음 중이면 stop·마무리, 재생기 unload, transcript.txt 갱신. 패닉 금지.

### 4.3 오디오 (W8)
- A-1 캡처: SystemOutput = 기본 출력 장치의 WASAPI 루프백, Microphone = 기본 입력 장치. 장치가 없으면 Err(NoDevice). 실행 중 장치가 사라지면 파일을 마무리하고 take_failure로 알린다.
- A-2 형식: 16비트 정수. 채널은 cfg.channels(1이면 평균으로 다운믹스), 샘플레이트는 장치 값 그대로(리샘플링 안 함). codec=Flac이 기본. 순수 Rust 스트리밍 FLAC 인코더를 search-first로 확인해서(후보 `flacenc`: 이름·버전·스트리밍 가능 여부·라이선스·의존성은 오케스트레이터가 확인하지 않았다) 조건(긴 녹음에서 메모리가 늘지 않음, C 라이브러리 없음)에 맞으면 쓰고, 안 맞으면 FLAC은 Err(Unsupported)로 두고 Wav(`hound`)만 구현한 뒤 question 보고.
- A-3 시간 정합: WASAPI 루프백은 무음일 때 데이터를 주지 않을 수 있다. 기록된 길이가 벽시계에서 벗어나지 않게 **빈 구간을 0 샘플로 채운다**. 10분 녹음에서 |파일 길이 − 벽시계| ≤ 200ms. 가짜 시계·가짜 입력으로 단위 테스트한다.
- A-4 실시간 안전: 오디오 콜백 안에서 할당·잠금·파일 쓰기 금지. 콜백 → 고정 크기 링버퍼 → 쓰기 스레드. 버퍼가 넘치면 버린 샘플 수를 세고 0으로 채워 길이를 유지한다(경고 로그 1회).
- A-5 레벨: 약 50ms 창의 peak·rms, 원자값으로 공개.
- A-6 재생: `rodio`(디코더 `symphonia`)로 기본 출력 장치에 재생. 지원 확장자 상수 `SUPPORTED_EXTENSIONS`를 공개한다(wav, flac, mp3, m4a, ogg 중 실제로 디코드·seek가 확인된 것만). load 후 일시정지, seek, position, 끝 감지.
- A-7 의존성: cpal/rodio 버전 조합(rodio가 쓰는 cpal과 직접 쓰는 cpal이 다르면 중복)은 W8이 확인해 하나로 맞추는 쪽을 우선하고 결과를 보고서에 적는다. 무거운 의존성(tokio 등) 금지.
- A-8 자원 목표: 녹음 중 이 crate가 더하는 메모리 ≤ 20MB, 평균 CPU ≤ 2%(이 PC, release). 1시간 녹음 파일 크기 추정치를 측정으로 보고한다.
- A-9 실기기 시험 제한: 사용자가 방송을 듣고 있을 수 있다. 소리를 내는 시험은 **합계 3회 이하, 한 번에 2초 이하, 진폭 0.02 이하**로 한다. 그 외 검증은 파일·가짜 장치로 한다.

### 4.4 엔진 게이트 (W9)
- G-1 `rtt-pipeline`: `PipelineDeps`에 번역 스위치(공유 원자값, 기본 켜짐)를 더한다. 꺼져 있으면 중간 번역·확정 번역 요청을 만들지 않고, 문장이 닫히면 `EntryState::Done`, `translation=None`으로 내보낸다. 기록(history) 저장은 번역 없이 그대로 한다. 답변 추천(RequestReply)은 스위치와 무관하게 기존대로. 스위치가 켜져 있을 때의 동작은 바이트 단위로 기존과 같아야 한다(기존 테스트 무수정 통과).
- G-2 실행 중 전환: 꺼지는 순간 진행 중이던 번역 요청은 취소하거나 결과를 버린다(늦게 도착한 번역이 Done 항목을 덮어쓰지 않는다). 다시 켜면 그 뒤에 닫히는 문장부터 번역한다.
- G-3 `rtt-runtime`: `SharedEngineGate`(EngineGate 구현)와 `AssembledRuntime::start_gated(cfg, make_source, ui_sink, gate)`를 더한다. `make_source: Box<dyn Fn() -> Box<dyn CaptionSource> + Send>`. 기존 `start`는 그대로 둔다(창 버전이 쓴다).
- G-4 자막 게이트: captions가 꺼져 있으면 자막 소스를 **실행하지 않는다**(LiveCaptions를 새로 띄우지 않는다). 켜지면 소스를 만들어 실행하고, 꺼지면 그 소스에 정지를 알려 끝낸다. 꺼질 때 RTT가 띄운 LiveCaptions 창을 어떻게 하는지는 rtt-captions의 현재 종료 동작을 읽고 그대로 따른 뒤 보고서에 적는다(rtt-captions 수정 금지. 수정이 필요해 보이면 question).
- G-5 꺼진 동안 화면에는 `SourceStatus`를 새로 만들지 않는다(rtt-core 수정 금지). 대신 게이트가 꺼져 소스를 멈춘 것은 오류가 아니므로 Lost/Unavailable을 내보내지 않는다.
- G-6 전환 폭주 방지: 200ms 안의 연속 전환은 마지막 값만 적용한다.

### 4.5 화면 (W6)
- U-1 배치(위→아래): 틀 윗선(탭) / 내용 / 틀 아랫선(키 안내) / 상태 줄. 틀은 둥근 모서리 한 겹(`╭ ╮ ╰ ╯ ─ │`), rule 색. 배경색 없음.
  ```
  ╭ 실시간 · 세션 · 재생 ──────────────────────────────╮
  │ (내용: 좌우 안쪽 여백 1칸)                          │
  ╰───────────────── Enter 답변 · F2 녹음 · Tab 화면 ─╯
   ● 00:12:34 ▃▅▂  회의-1125        번역 · 오늘 $0.03
  ```
- U-2 탭: 활성 탭은 primary 굵게, 나머지 muted, 구분점은 rule. 재생 탭은 재생기가 닫혀 있으면 표시하지 않는다.
- U-3 상태 줄(틀 밖, 좌우 1칸): 왼쪽에 녹음 표시(`●` danger 색 + 경과 시각 + 레벨 3칸 `▁▂▃▄▅▆▇█` muted + 세션 이름 muted), 녹음 중이 아니면 비운다. 오른쪽에 모드(`번역`/`전사`/`녹음만`, body) · 비용(muted). 폭이 모자라면 세션 이름 → 레벨 → 비용 순으로 줄인다. 모드와 녹음 표시는 끝까지 남긴다.
- U-4 좁은 창: 폭 < 40 또는 높이 < 10 이면 틀·탭을 그리지 않고 지금(R3b) 배치로 내려간다. 패닉·폭 초과 0건.
- U-5 테마: 역할에 `selected`(선택된 줄 배경: dark `#37373d`, light `#e4e4e4`, plain REVERSED)와 `recording`(= danger)를 더한다. 배경색을 쓰는 곳은 selected 하나뿐이다.
- U-6 키(IME와 무관하게 동작하는 키를 기본으로, 영문 글쇠는 보조):
  | 키 | 어디서 | 동작 |
  |---|---|---|
  | Tab / Shift+Tab | 전체 | 화면 전환 |
  | F2 | 전체 | 녹음 시작/정지 (ToggleRecording) |
  | F3 | 전체 | 모드 전환 (CycleMode) |
  | F4 | 전체 | 새 세션 (NewSession) |
  | q, Ctrl+C | 전체 | 종료(녹음 중이면 마무리 후) |
  | Enter·Space·r, 1-3, Esc, ↑↓PgUp PgDn End | 실시간 | 기존과 같음 |
  | ↑↓ PgUp PgDn Home End | 세션 | 선택 이동 |
  | Enter | 세션 | 재생기로 열기 |
  | F5 | 세션 | 선택 세션에 이어서 녹음 |
  | F6 | 세션 | 이름 바꾸기(한 줄 입력, Enter 확정, Esc 취소) |
  | Delete | 세션 | 휴지통으로(같은 줄에서 한 번 더 눌러야 실행, 3초 지나면 취소) |
  | F7 | 세션 | 파일 탐색기로 외부 파일 열기 |
  | Space | 재생 | 재생/일시정지 |
  | ← → / Shift+← → | 재생 | 5초 / 30초 이동 |
  | ↑↓ | 재생 | 문장 선택(따라가기 해제) |
  | Enter | 재생 | 선택 문장 시점으로 이동 |
  | End | 재생 | 따라가기 다시 켬 |
  | Esc | 재생 | 재생기 닫기(세션 화면으로) |
- U-7 세션 화면: 맨 위 한 줄에 저장 폴더 경로(muted, 길면 가운데 생략). 줄 형식 `MM-DD HH:MM  이름  길이  전사 n줄`, 외부 파일은 이름 뒤에 `(외부)`, 원본 없음은 muted + `원본 없음`. 녹음 중인 세션 줄 앞에 `●`. 비어 있으면 `세션이 없습니다 · F2 녹음 · F7 파일 열기`.
- U-8 재생 화면: 위에 제목 한 줄, 가운데 전사 목록(한국어 위·영어 아래, 지금 문장은 primary 굵게, 선택 문장은 selected 배경, 나머지 body/muted), 아래에 위치 막대 한 줄(`━` 지난 부분 body, `─` 남은 부분 rule, 오른쪽에 `12:34 / 45:10`). 전사가 없으면 `전사 없음`, live_transcribing이면 들어오는 대로 추가.
- U-9 탐색기: `ratatui-explorer` 0.3.0을 search-first로 확인해 쓴다(ratatui 0.30 대응·MIT는 crates.io에서 확인됨. 한글 경로·드라이브 이동은 미확인). 확장자는 `rtt_audio::SUPPORTED_EXTENSIONS`만, 시작 폴더는 last_open_dir, 드라이브 전환 수단을 넣는다. 조건에 안 맞으면 question.
- U-10 실행 인자: `--mode record-only|transcribe|translate`(기본은 tui.json의 default_mode), `play <파일>`(시작하자마자 그 파일을 재생기로 연다), 기존 `--theme`.
- U-11 표시 문구는 한국어, 기존 문구·동작(실시간 화면)은 바꾸지 않는다.

## 5. 단계와 병합 순서
1. **S0** W7: `rtt-session-core` → 오케스트레이터 검증·main 병합.
2. **병렬** (S0 병합 뒤 main에서 각자 브랜치): W7-S1 `rtt-session` / W8 `rtt-audio` / W9 게이트 / W6-S3 화면 구조와 세 화면(가짜 SessionBackend로 demo).
3. **S4** W6: W7·W8·W9가 main에 병합된 뒤 rebase하고 실제 조립(`start_gated` + SessionController + rtt-audio), `--mode`, `play`.
4. 오케스트레이터: 실기기 확인(녹음→파일·전사 확인, 재생·따라가기, 모드별 API 호출 0 확인), 설치.

## 6. 인수 기준(공통)
- `scripts\check.ps1` 통과(fmt, clippy -D warnings, 전체 테스트). 비-테스트 코드에 unwrap/expect/panic!/unsafe 0건.
- 4장의 규칙마다 이름으로 찾을 수 있는 테스트가 있다(보고서에 규칙 번호 ↔ 테스트 이름 표).
- 실제 OpenAI 호출 0회. 사용자가 실행 중인 `rtt.exe`, `rtt-tui.exe`, `LiveCaptions.exe`를 건드리지 않는다(W9의 LiveCaptions 실기기 확인은 하지 않는다. 오케스트레이터가 한다).
- 보고서 `reports/<번호>-<단계>.md`: 변경 요약, 규칙↔테스트 표, check.ps1 결과, 추가한 의존성과 근거(버전·라이선스·딸려 오는 crate), 미검증 항목.

## 7. 정해 둔 것과 이유
- 창 버전과 rtt-core를 건드리지 않는 이유: 계약 버전을 올리면 검증된 창 버전을 다시 검증해야 한다. 새 기능은 별도 계약 crate로 옆에 붙인다.
- 탭을 틀 윗선 안에 넣는 이유: 상자형 탭은 3줄을 쓴다. 자막 앱은 세로 공간이 중요하다.
- 모노·FLAC 기본: 말소리 위주, 무손실, 순수 Rust. 손실 압축은 C 라이브러리가 필요해 이번엔 뺀다.
- 재생 중 전사가 있는 세션에서 자막을 끄는 이유: LiveCaptions가 재생 소리를 다시 받아 적어 중복 전사와 API 비용이 생긴다.

## 8. COMMON.md와 달라지는 점
- 작업 폴더·브랜치: W7 `.worktrees\w7` `rtt/w7-session`, W8 `.worktrees\w8` `rtt/w8-audio`, W9 `.worktrees\w9` `rtt/w9-gate`, W6 `.worktrees\w6` `rtt/w6-tui`.
- 자기 crate 밖을 고쳐야 하면 멈추고 question. 루트 Cargo.toml의 workspace members/dependencies 추가는 허용(충돌은 오케스트레이터가 병합 때 푼다. 줄을 알파벳 순으로 한 줄씩 추가).
- 새 의존성은 search-first: crates.io와 소스에서 버전·라이선스·의존성 수·Windows 동작을 직접 확인하고 보고서에 근거를 적는다.
- 보고: `stackbite-room report --state <progress|question|completed|error> --message-file <파일>`. 단계가 끝날 때마다 completed. 애매하면 추측하지 말고 question을 보내고, 그 답이 필요 없는 부분부터 계속한다.
- main에 커밋하지 않고 push하지 않는다. 커밋 메시지 형식 `w7: <요약> (S0)`.
- 계약 crate(S0)가 main에 들어가기 전에도 각자 지시서의 "바로 시작" 부분을 먼저 한다. S0가 들어가면 오케스트레이터가 알리고, 그때 `git merge main`으로 받는다.
- W8만: 4.3의 A-9 한도 안에서 소리를 내는 시험이 허용된다(COMMON.md의 "소리를 재생하지 않는다"보다 우선).
- 녹음 시험으로 만든 오디오와 자막 글은 사용자의 사적인 내용일 수 있다. 임시 폴더에만 두고 끝나면 지운다. 커밋·보고서 인용 금지.

## 9. 개정 R1 (독립 검토 결과 반영. 이 장이 앞 장들보다 우선한다)

W7(`rtt-session`)
- R1-1 (S-4·C-6 변경) `TranscriptLine.sentence`는 엔진 문장 id가 아니라 **세션 안에서 유일한 줄 번호**다. 엔진 id는 앱을 다시 켜면 1부터 다시 시작하므로 파일의 키로 쓰면 이어 녹음한 세션에서 앞 줄이 가려진다. 컨트롤러가 처음 보는 엔진 id마다 (그 세션의 기존 최대 줄 번호 + 1)을 배정하고, 엔진 id → 줄 번호 표는 컨트롤러 인스턴스 안에만 둔다. 타임라인이 끝나면(녹음 정지, 재생기 닫기, 자막 꺼짐) 그 표를 비운다. 읽을 때의 "마지막 것이 이긴다"와 정렬 규칙은 줄 번호 기준으로 그대로다.
- R1-3 (C-9 변경) `wants_tick()`은 **마지막으로 알린 상태**로 판단한다: 녹음 중 || (재생기 열림 && playing && !finished). 플레이어에게 직접 묻지 않는다. 그래야 part가 끝난 것을 tick이 보고 다음 part로 넘기거나 finished·실패를 알릴 수 있다. 테스트는 "wants_tick이 true인 동안만 tick을 부르는 루프"로 다음 part 전환·finished·player 실패를 확인한다.
- R1-4 (C-6) 모드 전환·재생기 닫기로 타임라인이 사라지기 **전에** 미확정 문장을 먼저 확정한다.
- R1-5 (C-7) 다른 세션이 열린 상태에서 새 열기가 실패하면, 이전 것이 닫혔다는 것을 `Player(Closed)`와 `Transcript(vec![])`로 알리고 게이트를 다시 계산한다.
- R1-6 (S-5) `transcript.txt`는 녹음 정지·재생기 닫기·종료 때 jsonl에 줄이 있으면 항상 다시 쓴다. 시작 복구 때 txt가 없고 jsonl에 줄이 있으면 만든다.
- R1-7 (C-7·C-8) part 길이: `load`가 돌려준 `MediaInfo.duration_ms`가 Some이고 매니페스트 값이 0이면 **어느 part든** 채워서 저장한다. 길이를 끝내 모르는 part는 재생이 끝난 시점의 위치를 길이로 기록한다. 길이 0인 part가 있어도 뒤 part의 누적 위치가 뒤로 가지 않게 한다. 테스트에 "헤더의 total_samples가 0인 FLAC part 뒤에 part 2" 경우를 넣는다.
- R1-8 (S-8) jsonl은 바이트 줄 단위로 읽고 UTF-8이 깨진 줄만 건너뛴다.
- R1-9 (S-1·S-6) 세션 id는 **폴더 이름**이다. `session.json` 안의 id가 달라도 폴더 이름을 쓴다. 모든 파일 작업은 스캔한 그 폴더 안에서만 한다. 폴더 이름에 경로 구분자나 `..`가 들어갈 수 없게 검사한다.
- R1-10 (S-9) `tui.json`의 한 키를 고칠 때 모르는 키를 보존한다(값 트리에서 그 키만 바꾼다). 파일이 깨져 있으면 덮어쓰지 않는다.
- R1-11 (S-3) 녹음 시작 순서: 매니페스트에 `complete:false`를 먼저 저장 → `recorder.start`. 다음 part 번호 = max(매니페스트의 최대 index, 폴더에 실제로 있는 `part-NNN.*`의 최대 번호) + 1. 이미 있는 파일 위에 쓰지 않는다. 시작이 실패했고 오디오 파일이 생기지 않았으면 그 매니페스트 항목은 뺀다.
- R1-13 (C-3) 녹음 시작 실패로 part가 0개인 세션이 생겼으면 그 세션을 활성으로 남겨 다음 시도가 재사용한다(빈 세션이 쌓이지 않게).
- R1-14 알림: 스스로 죽은 녹음기를 멈출 때 Error는 1회만. 깨진 파일 Notice는 앱 실행당 1회(`snapshot`·RefreshList에서 반복하지 않는다). seek 실패 시에도 `Player` 상태를 다시 내보낸다. Flac→Wav 대체가 일어나면 Notice 1회.
- R1-15 테스트: 위 항목마다 이름으로 찾을 수 있는 테스트. S-10은 로그를 실제로 캡처해 자막 글·경로가 없는지 확인한다. 컨트롤러 수준에서 같은 id의 반복 Done, 재생기가 열린 채 shutdown도 넣는다.

W9(`rtt-runtime`)
- R1-2 (G 추가) 자막 소스는 실행할 때마다 문장 id가 1부터 다시 시작한다. 게이트로 껐다 켜면 엔진 안에 남아 있는 앞 문장과 id가 겹친다. `start_gated`의 자막 싱크에서 **이전 실행들이 내보낸 최대 id를 기억해 새 실행의 id에 더해** 앱 실행 안에서 id가 겹치지 않게 한다. 기존 `start`는 그대로 둔다. 테스트: 소스 실행 1에서 id 1..3, 껐다 켠 실행 2에서 소스가 다시 1..2를 내보내면 엔진에는 4..5로 들어간다.
- 자막을 끄는 순간 열려 있던 문장이 엔진에서 닫히는지 확인하고(닫히지 않으면 화면에 "번역 중"으로 남는다) 결과를 보고서에 적는다. 닫히지 않으면 닫아 준다.

W8(`rtt-audio`)
- R1-12 (A 추가) `Recorder::start`는 `out_path`가 이미 있으면 덮어쓰지 않고 `Err(kind=Io)`로 거부한다.
- 보고서에 답을 적는다: (1) 녹음 중 프로세스가 죽으면 FLAC 파일이 어떤 상태로 남는지(헤더 total_samples, symphonia로 열리는지, 길이를 아는지), (2) 재생이 끝나면 `is_playing()`이 false가 되는지, (3) 끝난 뒤 `seek_to(0)` 후 `play()`로 다시 재생되는지, (4) 캡처가 스스로 죽은 뒤 `stop()` 없이 `start()`를 다시 불러도 되는지. (1)에서 죽은 파일을 symphonia가 못 열면 열 수 있게 고칠 방법(예: 주기적으로 헤더를 갱신)을 제안만 한다.
