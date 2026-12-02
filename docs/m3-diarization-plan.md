# M3 (`v0.14.0`): 음문 기반 다중화자 분리 · 영구 화자 프로필 · 화자 맞춤 컨텍스트 스펙

- 대상: `rtt-tui` (단일 정적 Windows x64 바이너리 `rtt.exe`, `+crt-static`, 동적 VC++ CRT / `onnxruntime.dll` 0개 유지)
- 선행 실측 근거: [M3-diarize-probe-report.md](file:///C:/Users/user/source/RTT/reports/M3-diarize-probe-report.md) (`polyvoice 1.0`, `embedder-native` 순수 Rust INT8 WeSpeaker ResNet34 채택 — 바이너리 `+1.71 MiB`, 외부 모델 `6.45 MiB`, 로드 `39 ms`, 한국어 4화자 EER `0.0%`, 미등록 화자 오인식 `0.0%`, 1.8~3.5초 발화 p95 `65 ms` VNNI / `136 ms` 비-VNNI FP32)
- 원칙: `anti-defensive-build` + UX 최우선. **마이크를 켜지 않고 듣기만 하는 회의에서도** 상대방 여러 명(`Speaker 1`, `Speaker 2`, `Alice`)이 자동으로 구분되며, Windows 마이크 사용 표시등은 마이크 전사를 켠 경우에만 켜진다.

---

## 1. 사용자 경험 (UX) 흐름

### 1.1 첫 실행 — 막힘 없는 백그라운드 준비
- 기본 설정: `config.json`의 `speaker_diarization: true` (`F1 Settings`에서 `Speaker voices: On / Off` 전환 가능, 1회성 `--no-diarize` 플래그 지원).
- `%LOCALAPPDATA%\RTT\models\resnet34_int8.onnx` (`6.45 MiB`)가 이미 있으면 백그라운드에서 `39 ms` 만에 오프라인 로드한다.
- 처음 1회 모델이 없으면 TUI 시작과 번역을 막지 않고 백그라운드 `rtt-diarize` 스레드에서 RTT의 `ureq + rustls-platform-verifier`(사내 VPN 호환)로 내려받아 SHA-256 검증 후 로드한다:
  - 시작 안내 1줄: `"Downloading speaker model (6.5 MB)..."` → 완료 시 `"Speaker separation ready."`
  - 오프라인·실패 시 1회 안내(`"Speaker separation unavailable: <원인>"`) 후 기존 `Them/Me` 모드로 조용히 계속 동작한다(재시도 루프 없음).

### 1.2 Live 화면 표시 — 턴 전환 시점에만 깔끔한 화자 태그
- 기존 `Me`(우측 정렬) / `Them`(좌측 정렬) 배치는 그대로 유지한다.
- 상대방(`!Me`) 문장에 `speaker_label`(`"Speaker 1"`, `"Alice"`, `"Alice?"`)이 붙고 **직전 표시 행과 화자가 바뀐 경우에만**, 문장 바로 위에 1줄짜리 화자 헤더를 화자별 고유 뮤트 액센트 색으로 표시한다(Discord/Slack/카카오톡 방식 — 같은 사람이 연속 4문장 말하면 1번만 표시).
- `speaker_label == None`인 기존 기록·화자 분리 꺼짐 상태에서는 현재 화면과 바이트 단위로 동일하다.
- `Speaker` 구분은 `F9 Mic`가 `Off`여도 동작한다(이때는 **시스템 루프백만** 열어 Windows 트레이의 마이크 사용 점등이 켜지지 않는다).

### 1.3 2키 이름 지정 · 확인 · 병합 (`p` 키, 한글 IME `ㅔ`)
실시간 회의 중 화면을 벗어나지 않고 `m`(메모)과 같은 초경량 인라인 팝업으로 화자를 관리한다:
1. Live 화면에서 **`p`** 입력(현재 세션에 감지된 상대 화자가 1명 이상일 때):
   - 가장 최근에 말한 상대 화자가 기본 선택되며, `Up`/`Down`으로 세션 내 화자(`Speaker 1`, `Speaker 2`, `Alice?`, `Bob`)를 오간다.
   - 선택된 화자의 **최근 발화 1줄**을 같이 보여주어 누가 `Speaker 1`인지 즉시 알 수 있다.
2. **확정 / 이름 지정 / 병합을 입력창 하나로 통합**:
   - 선택된 화자가 임시 추측(`Alice?`)이면 입력창에 `Alice`가 미리 채워져 있어 **`p` → `Enter` 2타**로 즉시 확정(`Alice?` → `Alice`)하고 이번 세션 음문을 `Alice` 프로필에 보강한다.
   - `Speaker 1`에 `Alice`를 입력하고 `Enter`를 누르면:
     - 현재 Live 세션의 `Speaker 1` 문장들이 **즉시 `Alice`로 소급 갱신**된다(`EntryUpsert`).
     - `%LOCALAPPDATA%\RTT\speakers.json`(100% 로컬 전용)에 `Alice` 프로필(대표 음문 벡터 최대 5개)을 저장한다.
     - 이미 `Alice` 프로필이 있으면 **자동 병합**한다(오분할을 별도 병합 화면 없이 한 번에 해결).
     - M2 Obsidian 컨텍스트 소스에 `"Alice"`를 즉시 반영해 백그라운드 검색을 트리거한다.
   - 빈 문자열 `Enter` 또는 `Esc`는 취소.

### 1.4 화자별 메모리 × 맞춤 `Reply` · 요약 · Obsidian `[[Alice]]` 연동
1. **`Reply` 문맥 화자 표기**: Reply 문맥 중 하나라도 `speaker_label`이 있으면(`Mic Off` 포함!) `"Alice: Can we push the release?"`, `"Bob: ..."`, `"Me: ..."` 형식으로 전달해 누가 무엇을 물었는지 반영한 답변을 제안한다.
2. **M2 Obsidian 자동 부스트**: **확정된 이름 화자**(`"Alice"`, 익명 `"Speaker 1"`이나 미확정 `"Alice?"` 제외)가 가장 최근 상대 화자가 되면 `vault::extract_query_terms`의 최우선 0번 검색어로 `"Alice"`를 넣어 `[[Alice]]` 인물 노트와 과거 RTT Brief에 기록된 Alice의 미완료 Action Item을 백그라운드 `PromptContext::background`로 자동 주입한다(추가 DB·CLI 호출 0개).
3. **프로필 메모 주입**: 사용자가 `%LOCALAPPDATA%\RTT\speakers.json`의 해당 화자 `note` 필드에 한 줄 메모(예: `"VP Eng, prefers concise bullets"`)를 적어두면, 그 화자가 활성인 동안 `PromptContext::glossary`에 자동 주입한다.
4. **키노트 · 요약 · Brief · 저장**: `NoteLine`([client.rs](file:///C:/Users/user/source/RTT/crates/rtt-llm/src/client.rs#L888)), `HistoryRecord`, `SaveLive` Markdown에 `speaker_label`을 반영해 회의록의 Action Item이 `"Alice: ..."`처럼 실제 화자 이름으로 정리된다.

---

## 2. 아키텍처 & 실측 기반 알고리즘

```text
WASAPI SystemOutput ─→ WasapiActivityMeter (rtt-audio)
                         ├─ 20ms RMS/VAD 타임라인 (기존)
                         └─ 30초 16kHz mono PCM 링 버퍼 (신규, ~1.9 MB RAM, 추가 스레드 0)
                                 │
Closed !Me 문장 [from, to) ──────┴→ system_pcm_16k(from, to, 8_000 ms) [유성음 트림 + 8초 중앙 캡]
                                         │ (voiced >= 800 ms)
                                         ▼
                                   rtt-diarize 스레드 (1개 전용, 번역/Reply/Obsidian 미차단)
                                   PolyVoiceEmbedder (polyvoice 1.0 ResNet34Native, 256-d)
                                         │
                                         ▼
                                   SpeakerTracker (rtt-pipeline, 순수 결정론적)
                                   ├─ 세션 클러스터 매칭 (thr 0.48)
                                   ├─ 영구 프로필 매칭 (확정 >= 0.50, 임시 0.42..0.50)
                                   ├─ %LOCALAPPDATA%\RTT\speakers.json (최대 5 프로토타입/화자)
                                   └─ EntryUpsert + UiUpdate::Speakers + Reply/Vault/Notes 반영
```

### 2.1 실측 기반 상수 (M3-P 한국어/영어 4화자 실측값)
| 상수 | 값 | 근거 (`M3-diarize-probe-report.md`) |
|---|---:|---|
| `PROFILE_CONFIRM_THRESHOLD` | `0.50` | 한/영 모두 Top-1 `95–100%` + 미등록 화자 FAR `0.0%` |
| `PROFILE_TENTATIVE_THRESHOLD` | `0.42` | 동성 타화자 최대값(`0.348–0.378`) 위, 경계 화자만 `Alice?` 표시 |
| `CLUSTER_MERGE_THRESHOLD` | `0.48` | 온라인 클러스터링 한국어 `100%` / 영어 `95–97.5%` |
| `MIN_EMBED_AUDIO_MS` | `800` | `< 0.8s` 추임새로 엉뚱한 클러스터 생성 방지 (`1.3–1.8s`는 EER `0.0%`) |
| `MAX_EMBED_AUDIO_MS` | `8_000` | 30초 독백도 비-VNNI 노트북에서 `< 370 ms` 상한 유지 |
| `MAX_PROTOTYPES_PER_PROFILE` | `5` | 다중 대표 벡터(farthest-first 다양성 유지)로 톤/컨디션 변화 흡수 |
| `PCM_RING_SECONDS` | `30` | Live Captions 최대 지연 + 긴 문장 커버 (~1.9 MB 고정 버퍼) |

### 2.2 클러스터링 & 프로필 매칭 규칙 (`SpeakerTracker`)
1. **세션 클러스터 우선 매칭**: 활성 세션 클러스터 중 centroid 코사인 최대값이 `>= 0.48`이면 해당 클러스터에 할당하고 centroid(정규화 누적합)와 최대 5개 다양성 프로토타입을 갱신한다.
   - 익명(`Speaker N`) 또는 임시(`Alice?`) 클러스터가 2~3번째 발화를 받아 centroid가 안정화되면 영구 프로필과 1회 재대조해 확정(`Alice`) 승격을 허용한다(첫 발화가 노이즈였던 경우 구제).
2. **신규 클러스터 영구 프로필 조회**: 세션 클러스터에 안 맞으면 로드된 `SpeakerProfile` 전체와 프로토타입 max cosine 비교:
   - `>= 0.50` → 해당 프로필에 바인딩(`Alice`, `tentative = false`)
   - `0.42..0.50` → 임시 바인딩(`Alice?`, `tentative = true`)
   - `< 0.42` → 새 익명 클러스터(`Speaker 1`, `Speaker 2`, ...)
3. **사용자 이름 지정 (`RenameSpeaker { cluster_id, name }`)**:
   - 트림 후 빈 이름이면 무시.
   - `name`과 대소문자 무시 일치하는 기존 프로필이 있으면 해당 프로필에 클러스터 프로토타입을 병합(최대 5개 유지)하고, 세션 내 같은 프로필을 가리키는 중복 클러스터도 통합한다.
   - 없으면 새 `SpeakerProfile` 생성.
   - 해당 클러스터의 이번 세션 `SentenceId` 목록을 반환해 `PipelineEngine`이 모든 행의 `speaker_label`을 즉시 갱신하고 `EntryUpsert` + `UiUpdate::Speakers` + `speakers.json` 저장을 실행한다.
4. **`ClearLive` 처리**: `diarize_generation` 증가(이전 진행 중 임베딩 폐기), 세션 클러스터 초기화. 단, 로드된 영구 프로필과 `PolyVoiceEmbedder`는 유지한다.

---

## 3. 크레이트별 계약 및 소유 (3-Wave 병렬 계획)

### Wave 1 — `W1-m3-base` (공통 계약 · 로컬 저장소 · 기계적 컴파일 맞춤)
- **소유**: `crates/rtt-core/`, `crates/rtt-session-core/`, `crates/rtt-store/`, `crates/rtt-uicommon/`, `crates/rtt-llm/src/client.rs` (3줄 `format_note_line`), + 워크스페이스 전체 기계적 컴파일 맞춤 (`speaker_label: None` 등).
- **핵심 변경**:
  - `rtt-core` (`CONTRACT_VERSION = 10`):
    - `LogEntry.speaker_label: Option<String>`, `NoteLine.speaker_label: Option<String>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`)
    - `Config.speaker_diarization: bool` (default `true`)
    - `SpeakerSummary { cluster_id, label, tentative, sample_text }`, `UiUpdate::Speakers(Vec<SpeakerSummary>)`, `UiCommand::RenameSpeaker { cluster_id, name }`
    - `speaker.rs`: `SpeakerProfile`, `SpeakerEmbedder` trait (`warm_up`, `embed`), `SpeakerProfileStore` trait (`load`, `save`)
  - `rtt-session-core` (`SESSION_CONTRACT_VERSION = 8`):
    - `TranscriptLine.speaker_label: Option<String>`
    - `ActivityMeter`: 기본 구현이 있는 `start_system_only(&self) -> Result<(), AudioError>` 및 `system_pcm_16k(&self, from, to, max_ms) -> Vec<f32>` 추가(기존 테스트 fake 깨짐 0건)
  - `rtt-store`:
    - `speakers.rs`: `FileSpeakerStore` (`%LOCALAPPDATA%\RTT\speakers.json`, UTF-8 BOM 허용, 깨진 항목만 안내 후 스킵, UTF-8 pretty JSON 저장)
    - `config.rs`: `speaker_diarization` 파싱 + `update_config_keys`(`config.rs:213`) 1줄 UTF-8 BOM 제거 보완(M2 후속)
    - `history.rs` / `saved.rs`: `HistoryRecord.speaker_label` 저장·로드, `SaveLive` Markdown에 `[Alice]` 표기
  - `rtt-uicommon`: `FormattedRow.speaker_label: Option<String>` 전달
  - `rtt-llm`: `format_note_line`에서 `speaker_label` 우선 출력 (`speaker == Some(Speaker::Me)`는 `"Me: "` 유지)

### Wave 2 (3개 병렬, 파일 겹침 0)
1. **`W2-m3-audio`** (`crates/rtt-audio/`):
   - `WasapiActivityMeter`에 `start_system_only()` 구현: `SystemOutput` 루프백만 열고 `Microphone` 장치는 절대 열지 않음. `start()` 호출 시 기존 시스템 스트림이 돌고 있으면 마이크 스트림까지 함께 활성화되도록 상태 전이 처리.
   - `SystemPcmRing` (30초 고정 16 kHz mono 20ms 청크 링, `rtt-audio-meter` 스레드 내 선형 다운샘플·저장, 추가 스레드 0).
   - `system_pcm_16k(from, to, max_ms)`: `[from, to)` 추출 → `voiced` 플래그 기반 앞뒤 무음 트림(40ms 여유) → 유성음 `< 800 ms`이면 빈 Vec → `> max_ms`이면 유성음 중앙 `max_ms` 슬라이스.
2. **`W2-m3-diarize`** (`crates/rtt-diarize/` + 루트 `Cargo.toml`·`Cargo.lock`):
   - 루트 `Cargo.toml` `[workspace.dependencies]`에 `polyvoice = { version = "1", default-features = false, features = ["embedder-native"] }`, `sha2 = "0.10"`, `rtt-diarize = { path = "crates/rtt-diarize" }` 추가.
   - `crates/rtt-diarize/src/lib.rs` (`#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`):
     - `PolyVoiceEmbedder::new(models_dir)` + `MODEL_URL` + `MODEL_SHA256` (`24b58559...36b3`).
     - `warm_up()`: 로컬 파일 있으면 즉시 로드(`OnceLock`), 없으면 `ureq`로 `.part` 임시 파일 다운로드 → SHA-256 일치 검증(불일치 시 `.part` 삭제 후 에러) → 이름 변경 → `ResNet34Native::from_onnx_path`.
     - `embed(&self, pcm)`: L2 정규화 256-d 반환, NaN/영벡터 실패 반환.
     - 오프라인 단위 테스트(SHA-256 검증/불일치 거부, 이미 존재하는 잘못된 파일 에러, `+crt-static` + `scripts/check-imports.ps1` 통과 확인).
3. **`W2-m3-pipe`** (`crates/rtt-pipeline/`):
   - `diarize.rs`: 순수 `SpeakerTracker` (온라인 클러스터링, 다중 프로토타입 Re-ID, 2~3번째 발화 재대조, 이름 지정/확정/병합, `SpeakerSummary` 목록 생성).
   - `runtime.rs`: `WorkerSpawner::spawn_diarize` (기본값 `spawn_io`) + `ThreadSpawner`에 전용 `"rtt-diarize"` 스레드 1개 + `PipelineDeps::with_diarizer(embedder, store)`.
   - `engine.rs` & `vault.rs`:
     - 시작 시 백그라운드 `WarmUpDiarizer` (모델 없으면 다운로드 안내 1회 → 완료 안내 또는 실패 안내 1회).
     - `!Me` 문장 `Closed` 시 `system_pcm_16k(from, to, 8_000)` → 비동기 `EmbedSentence` → `SentenceEmbedded` 수신 시 `speaker_label` 갱신, `EntryUpsert`, `UiUpdate::Speakers`, `history` 보강 저장, `notes` 라인 갱신.
     - `UiCommand::RenameSpeaker` 처리 → 세션 내 소급 `EntryUpsert` + `speakers.json` 비동기 저장 + M2 vault dirty 마킹.
     - `Reply` 문맥 화자 라벨 반영(`Mic Off` 포함), 확정 이름 화자(`Alice`)를 `vault::extract_query_terms` 0번 우선 검색어로 전달 + `profile.note`를 `PromptContext::glossary`에 주입.
     - 결정론적 가짜 `SpeakerEmbedder`/`SpeakerProfileStore`/`ActivityMeter` 통합 테스트.

### Wave 3 — `W3-m3-wire-ui` (`crates/rtt-runtime/` + `crates/rtt-tui/` + `README.md`)
- `rtt-runtime`:
  - `AssemblyConfig`에 `diarizer` 연결 (`speaker_diarization && !cli_no_diarize` 시 `PolyVoiceEmbedder` + `FileSpeakerStore`).
  - `SharedEngineGate::reconcile_mic_effect`:
    - `captions && mic_captions` → `meter.start()` + `mic_switch.set_desired(true)`
    - `captions && !mic_captions && diarization_enabled` → `meter.start_system_only()` (`mic_switch` 건드리지 않음)
    - `!captions` → `meter.stop()`
- `rtt-tui`:
  - `screens/live/render.rs`: 턴 전환 시 화자 헤더 1줄 렌더링(화자별 뮤트 액센트 색, `speaker_label == None`이면 기존과 100% 동일).
  - `screens/live/keys.rs` & `state/`: **`p`** (한글 IME `ㅔ`) 인라인 **Speaker Rename 팝업** (`Up/Down` 화자 선택 + 최근 발화 미리보기 + `Alice?` 자동 채움 + `Enter` 확정/저장 + `Esc` 취소).
  - `screens/settings/`: `Speaker voices: On / Off` 토글(`config.speaker_diarization`).
  - `cli.rs`: `--no-diarize` 1회성 플래그(`config.json` 미저장).
  - `README.md`: `Speaker voices` 섹션 + `speakers.json` 로컬 전용 안내 + `polyvoice` (MIT) / WeSpeaker VoxCeleb pretrained weights (**CC-BY-4.0**) 출처 표기 (English/ASCII 유지).

---

## 4. Anti-Defensive-Build 검토

### 4.1 크기 예산
| 워커 | Core 추정 | 3x Stop Line | 비고 |
|---|---:|---:|---|
| `W1-m3-base` | ~170줄 | 510줄 | 계약 + `FileSpeakerStore` + `history`/`saved`/`format_note_line` + 기계적 컴파일 맞춤 |
| `W2-m3-audio` | ~140줄 | 420줄 | `start_system_only` + 30초 16 kHz 링 + `system_pcm_16k` 트림/캡 |
| `W2-m3-diarize` | ~130줄 | 390줄 | `PolyVoiceEmbedder` + `ureq` 다운로드 + SHA-256 검증 |
| `W2-m3-pipe` | ~250줄 | 750줄 | `SpeakerTracker` + `rtt-diarize` 레인 + `Reply`/`Vault`/`Notes` 연결 |
| `W3-m3-wire-ui` | ~260줄 | 780줄 | `SharedEngineGate` + Live 화자 헤더 + `p` 팝업 + Settings + `--no-diarize` + `README` |

### 4.2 Added guards (코어 밖 경계 검사)
| Guard | 일반 사용에서 도달하는 경우 | 사용자가 보는 결과 |
|---|---|---|
| 다운로드 모델 SHA-256 검증 (`anti-defensive-build` K2) | 네트워크 끊김·프록시 HTML 오류 페이지 등 깨진 다운로드 | `.part` 삭제 + `"Speaker separation unavailable: ..."` 1회 안내, 앱은 정상 계속 |
| `speakers.json` BOM 제거 & 항목별 스킵 (`glossary.json` 동일) | 사용자가 `speakers.json`을 메모장으로 편집하다 오타·BOM 삽입 | 깨진 항목만 안내 1줄, 나머지 프로필 정상 로드 |
| `voiced < 800 ms` 스킵 & `8_000 ms` 중앙 캡 (M3-P 실측) | `"Yeah."` 같은 짧은 추임새 또는 30초 연속 독백 | 짧은 추임새로 엉뚱한 화자 미생성, 긴 독백도 `< 370 ms` 이내 유지 |
| `ClearLive` 세대 번호(`diarize_generation`) | `Ctrl+L` 직전 닫힌 문장의 임베딩이 뒤늦게 도착 | 삭제된 이전 세션 화자가 새 세션에 섞이지 않음 |
| `start_system_only` 마이크 미개방 | `Mic: Off` 상태에서 듣기만 할 때 | Windows 트레이에 "마이크 사용 중" 점등이 절대 켜지지 않음 |

### 4.3 Left out, and the result (의도적으로 뺀 것)
- **별도 "화자 관리" 탭 / 프로필 삭제 UI 없음**: 회의 중 `p`로 이름 지정·확정·병합만 제공하고, 프로필 삭제나 `note` 편집은 `%LOCALAPPDATA%\RTT\speakers.json` 직접 편집(`glossary.json`과 동일).
- **임계값 수동 슬라이더 없음**: M3-P 실측 스윗스팟(`0.50 / 0.42 / 0.48`)을 고정 사용해 설정 화면을 단순하게 유지.
- **동시 발화(overlap) 음원 분리 없음**: 두 상대방이 정확히 같은 2초에 겹쳐 말하면 우세 화자로 분류됨(`README.md`에 1문장 명시).
- **자동 음성 등록 마법사 없음**: 별도 녹음 절차 없이 실제 회의 발화에서 대표 벡터 5개를 자동 수집.
- **모델 자동 업데이트/버전 매니저 없음**: 단일 고정 URL + SHA-256만 사용, 실패 시 다음 실행에서 재시도.
- **재생 화면(`Player`) 화자 이름 편집 없음**: Live 세션에서 이름 지정; 저장된 `speaker_label`은 기록·요약·Markdown에 그대로 보존.
