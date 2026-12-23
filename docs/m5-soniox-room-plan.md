# M5 (`v0.14.0`): Soniox 실시간 번역 · 듀얼 스트림 분리 · 로컬 마이크 다중 화자 · Settings 키 저장 계획서 (Rev 3)

- 작성일: 2026-12-23 (Rev 3 — Codex 독립 검수 Round 1 + 델타 검수 전 항목 해소)
- 기준 커밋: `main` (`398f1ea`, `v0.13.1`)
- 목표 릴리스: `v0.14.0` (버전 범프는 Wave 3 검증 완료 후 오케스트레이터가 수행)
- 원칙: `anti-defensive-build` + `search-first` (기존 `rtt-diarize`, `rtt-stt`, `CredentialKeyStore`, `WasapiActivityMeter` 최대 재사용, 신규 크레이트/외부 의존성 0개)

---

## 0. Size Budget (`anti-defensive-build`)

- `Core: Soniox native one_way/two_way streaming translation + dual system/mic STT streams + local mic multi-speaker diarization (MicMode::Room) + Windows Credential Manager Soniox key & Settings UX, about 850 lines (code stop line <= 2,550 lines; 각 Wave 보고서에 실측 변경량 집계).`
- 외부 crate 추가: **0개**. 기존 `tungstenite 0.26` + `rustls` + `polyvoice 1` + `windows 0.62` 재사용 (`+crt-static`, 동적 VC++ CRT DLL 0개 유지).
- UI 문자열: `scripts/check-hangul.mjs` 통과를 위해 모든 신규 UI 라벨·안내·오류 문구는 영어(R4-B 규칙)로 작성.

---

## 1. 실측 검증 근거 (2026-12-23 라이브 Soniox `stt-rt-v6` 프로브)

실제 `wss://stt-rt.soniox.com/transcribe-websocket` (`Authorization: Bearer <key>` 헤더, `stt-rt-v6`)에 `en-US`(Zira) + `ko-KR`(Heami) 합성 16 kHz PCM을 송신해 확인:

1. **`one_way` (`target_language: "ko"`) + `enable_speaker_diarization: true`**:
   - 영어 발화: `is_final:false` (`translation_status:"original"`, `speaker:"1"`, `language:"en"`) → `is_final:true` (`original`, `start_ms`/`end_ms` 포함) → 동일 `final_audio_proc_ms`에서 즉시 `is_final:true` (`translation_status:"translation"`, `speaker:"1"`, `language:"ko"`, `source_language:"en"`, `start_ms` 없음) → `<end>` (`translation_status:"none"`).
   - 한국어 발화: `translation_status:"none"`, `speaker:"2"`, `language:"ko"`만 수신(번역 토큰 없음).
2. **`two_way` (`language_a: "ko"`, `language_b: "en"`) + `enable_speaker_diarization: true`**:
   - 영어→한국어, 한국어→영어 양쪽 모두 `<end>` 직전에 번역 토큰 도착.
3. **150ms 간격 교차 발화 (`en → ko → en`)**:
   - `speaker: "1" → "2" → "1"`로 분리·재인식하고 `<end>`로 턴 구분.
4. **프로토콜 불변식 (실측 + 공식 문서 반영)**:
   - 번역 토큰의 `language`는 목표 언어이므로 `detected_lang` 집계에서 `translation_status == "translation"` 제외.
   - `original`/`none` interim 리셋과 `translation` interim 리셋을 분리(번역 전용 프레임이 원문 interim을 지우지 않음).
   - 번역 토큰에는 `start_ms`/`end_ms`가 없으며, 화자 전환 직후 이전 화자의 번역이 지연 도착할 수 있다 → 지연 번역은 버리지 않고 직전 종료 턴(`last_closed_turn`)에 귀속해 `Phase::Closed` 갱신을 재방출한다.
   - 화자 경계 분할은 `is_final == true`인 `original`/`none` 토큰에서만 수행(interim 화자 흔들림으로 오분할 방지).
   - 발화 구간(`speech_window`)은 수신 시각이 아니라 **전송한 PCM 스트림 오프셋과 wall-clock 앵커 테이블 + 원문 토큰의 `start_ms`/`end_ms`**로 복원한다(무음 게이팅·프리롤 오프셋 반영; 타임스탬프 없는 테스트 픽스처만 `out.now` 폴백).
   - 전역 가변 상태 금지(`docs/implementation-plan.md:146`)를 지키기 위해 `AssembledRuntime`이 소유한 `conn_ids: Arc<AtomicU64>`를 `DualCaptionSource`/`Source` 생성자에 주입해 연결 세대(`conn_id`)를 부여한다(`"sys:<conn>:<spk>"` / `"mic:<conn>:<spk>"`가 마이크 재기동·옵션 재연결·전체 게이트 재시작을 넘어 유일).

---

## 2. 확정된 UX 및 동작 사양

### 2.1 Soniox 네이티브 실시간 번역 (기본 `Native`, Settings에서 `LLM` 전환 가능)
- `config.json`: `soniox_native_translate: bool` (기본 `true`). `F1 Settings` → `Soniox translate` (`Native` / `LLM`, `Arc<AtomicBool>`로 즉시 반영).
- **번역 모드 매핑** (`stt_backend == Soniox && soniox_native_translate`):
  - `WorkMode::Transcribe` (번역 꺼짐) → `SonioxTranslation::Off` (추정 `$0.12/hr`, `2000` micros/min).
  - `WorkMode::Translate` (번역 켜짐):
    - **시스템 스트림** 및 **로컬 마이크 `Room` 스트림**:
      - `Translate my speech: Off` → `OneWay { target: target.soniox_code() }` (추정 `$0.18/hr`, `3000` micros/min).
      - `Translate my speech: On` → `TwoWay { lang_a: target.soniox_code(), lang_b: peer_soniox_code(target) }` (추정 `$0.18/hr`). `peer_soniox_code(Lang::En) = "ko"`, 그 외 모든 언어는 `"en"` (스트리밍에서는 `heard`가 설정되지 않으므로 결정적 매핑만 사용; `ZhHans`/`ZhHant` → `"zh"`).
    - **로컬 마이크 1인(`Transcribe`) 스트림**:
      - `Translate my speech: Off` → `SonioxTranslation::Off` (`$0.12/hr`, 본인 발화 번역 비용 절약).
      - `Translate my speech: On` → `TwoWay { lang_a: target.soniox_code(), lang_b: peer_soniox_code(target) }` (`$0.18/hr`).
  - `SonioxLiveOptions { translation, diarize }`는 별도 해시 없이 `PartialEq` 직접 비교한다. 연결 중 옵션이 바뀌면 현재 열린 턴을 마감(`finish`)한 뒤 소켓을 정상 종료하고 **백오프 0초**로 즉시 재연결한다. 비용 계산(`AudioBilled`)은 **해당 연결을 시작할 때의 `SonioxLiveOptions`**를 고정 사용해 산정한다.
- **S2 개정 및 중복 제거 (B1 해결)**:
  - `SentenceUpdate`의 S2 중복 제거 조건을 `(text, phase)` 단독 비교에서 `(text, phase, translation, native_translation, detected_lang, source_speaker, speaker)` 비교로 확장한다.
  - 400자 분할(`Turn::emit`): `translation`은 현재 마지막(활성) 조각에만 부착한다. 턴이 400자를 넘어 새 조각으로 분기되면 이전 조각은 `Phase::Closed`, `translation: None`으로 갱신해 중복 표시를 없앤다. 만약 interim이 401자에서 399자로 축소되어 이전에 방출했던 꼬리 조각 인덱스가 비게 되면, `phase == Phase::Closed`(`finish()`) 시점에 `self.0[index..]`에 남아 있는 미종료 꼬리 조각들도 마지막 유효 텍스트 그대로 `Phase::Closed`로 닫아 미종료 Open ID가 화면·파이프라인에 남지 않도록 한다.
  - `PipelineEngine::SentenceUpsertInfo`는 `has_translation: bool` 대신 `translation_changed: bool` (및 `speaker_label` / `entry_state` 변경)으로 `EntryUpsert` 방출 여부를 결정해, 번역문 텍스트만 갱신된 네이티브 업데이트가 누락되지 않게 한다.
- **네이티브 번역 파이프라인 경로 분리 (B2 해결)**:
  - `PipelineEngine`에 `native_stt_translation: bool` (`config.stt_backend == SttBackend::Soniox && soniox_native_translate` 실시간 플래그 공유)을 전달한다.
  - **LLM 키 없는 실행**: `native_stt_translation`이 활성이고 Soniox 키가 있으면:
    - `PipelineEngine` 시작 시 및 문장 수신 시 `MISSING_KEY_NOTICE`를 띄우지 않는다(단, `Reply` / `Say` / `Notes` 요약 요청 시 LLM 키 검사와 `MISSING_KEY_REPLY_MESSAGE`는 그대로 유지).
    - `rtt-tui/src/runner.rs` `run_first_run_phase`: Soniox 키가 있고 `soniox_native_translate`가 켜져 있으면 최초 실행 LLM 키 입력 온보딩을 강제하지 않는다.
    - `rtt-tui/src/state/mod.rs`: `today_usd > 0.0 || session_usd > 0.0`이거나 Soniox 네이티브 번역이 활성 상태면 상태바에 `"No key"` 대신 실제 비용(`Today $...`)을 표시한다.
  - **문장 단위 네이티브 처리 (`on_sentence_update`)**:
    - `update.native_translation == true`이면 `should_skip_same_language_sentence` / `should_skip_translation_for_speaker` / `translation_off` / LLM 번역 큐 분기를 **모두 우회**한다:
      - `upsert_sentence_state`에서 `state.native_translation = true`, `state.translation = update.translation`을 기록.
      - `record_sentence_phase(id, phase, actions)`는 그대로 실행(화자·노트·볼트·임베딩).
      - `Phase::Open`: `state.entry_state = EntryState::Open`, 변경 시 `EntryUpsert` 방출.
      - `Phase::Closed`: `state.entry_state = EntryState::Done`, `state.translated_seq = seq`, `state.translated_source = Some(source)`, `state.last_closed_translated_seq = seq`, `state.last_closed_translated_source = Some(source)`, `state.completed_without_translation = state.translation.is_none()`. 변경 시 `EntryUpsert` 방출 + `if let Some(ref tr) = state.translation { self.notes.record_closed_translation(id, tr); }` (`engine.rs:2992-2995`와 동일) + `persist_closed_sentence(id, seq, &source, trans_or_empty, if has_trans { "soniox-rt" } else { "" })` + `evict_old_sentences()`.
      - **지연 번역으로 이미 `Closed`인 문장이 다시 도착할 때**: `state.translation` 갱신 → `EntryUpsert` 재방출 → `if let Some(ref tr) = state.translation { self.notes.record_closed_translation(id, tr); }` → `persist_closed_sentence`로 최신 레코드 추가(히스토리 로드 시 `(session, id)` 최신 레코드가 승리).
    - `maybe_dispatch_partial` 및 `on_tick`의 partial 재시도 후보는 `state.native_translation == true`인 문장을 무조건 제외한다.

### 2.2 시스템 + 마이크 듀얼 스트림 분리 & `DualCaptionSource` 계약 (B4, B5 해결)
- **단일 원자 마이크 캡션 모드 (`MicCaptionMode`)**:
  - `rtt_session_core::MicCaptionMode` (`#[repr(u8)]`): `Off = 0`, `Solo = 1` (`MicMode::Transcribe`), `Room = 2` (`MicMode::Room`).
  - `SharedEngineGate`가 단일 `AtomicU8`로 소유한다(중복 `mic_enabled`/`mic_room` 플래그 제거).
  - `SessionController`는 기존 재생 중 마이크 차단 조건(`mode.captions() && self.player_state.is_none()`, `controller.rs:425-435`)을 정확히 그대로 유지해 플레이어 일시정지 중에도 마이크가 열리지 않도록 하며, 유효 `MicCaptionMode`를 게이트에 한 번에 기록한다.
  - `MicMode::Record`에서는 기존 녹음 계약대로 `WasapiRecorder`가 녹음용 마이크를 열되, `WasapiActivityMeter`는 `SystemOnly`를 유지하고 `DualCaptionSource`의 마이크 STT 스트림은 Off(송신·과금 0)로 둔다.
- **`WasapiActivityMeter` 독립 채널 & 수명 (`crates/rtt-audio/src/meter.rs`)**:
  - `SharedMeter`에 `mic_pcm: Mutex<SystemPcmRing>`, `sys_stt_tx: Mutex<Option<SyncSender<SttAudioFrame>>>`, `mic_stt_tx: Mutex<Option<SyncSender<SttAudioFrame>>>`를 둔다(레거시 `stt_tx`는 구독자가 있을 때만 믹싱 송신해 기존 테스트 호환 유지).
  - `sys_stt_tx`는 `SharedMeter`에 보관되므로 `SystemOnly ↔ Full` 재오픈 시에도 시스템 구독이 끊기지 않고 유지된다.
  - `Full → SystemOnly` 전환(마이크 Off/Record) 시 `mic_pcm`을 비우고 `mic_batch.stt`를 폐기한다.
  - `ActivityMeter::pcm_16k(source, from, to, max_ms)` 기본 구현은 `SystemOutput => self.system_pcm_16k(from, to, max_ms)`, `Microphone => Vec::new()`.
- **`DualCaptionSource` (`crates/rtt-stt/src/dual.rs`)**:
  - `CaptionSink`는 `Send`만 구현하므로, `DualCaptionSource::run(self: Box<Self>, sink: CaptionSink, stop: StopToken)`의 호출 스레드가 `sink`를 단독 소유하는 **단일 직렬화 디스패치 루프**(`mpsc::channel<StreamMsg>`)를 돈다.
  - **ID 직렬화 및 S3 개정**: 매핑 키를 `(StreamKind, stream_gen: u64, local_id: SentenceId)`로 두고(`stream_gen`은 마이크 스레드 재기동마다 단조 증가), 최초 전달 시점에 전역 `SentenceId`를 단조 증가 발급한다(마이크 재기동 시 ID 1 충돌 방지, 이전 세대 이벤트 소진 후 해당 매핑 정리). 기존 S3의 최근 2개 닫힌 문장 개정 범위(`docs/implementation-plan.md:235`)는 스트림별(`System`, `Mic`)로 적용한다.
  - **Open 문장 마감 & 잔여 과금**:
    - `mic_mode`가 `Solo ↔ Room`으로 바뀌거나 `Off`로 내려가면 마이크 스레드를 중지·조인하고, `open_mic_sentences`에 남아 있는 미종료 문장을 `Phase::Closed`로 즉시 마감해 전달한 뒤(새 모드가 `Solo`/`Room`이면) 새 `stream_gen`으로 마이크 스레드를 기동한다.
    - `assembly.rs:483-488,640-647`: 의도적 게이트 종료 시 `Lost`/`Unavailable`만 억제하고 최종 `CaptionEvent::AudioBilled`는 통과시킨다. 또한 `UiCommand::Quit` 시 `AssembledRuntime::shutdown`이 `captions_thread.join()`을 완료해 최종 `AudioBilled`가 파이프라인에 전달된 뒤 `pipeline_stop` / `pipeline.join()`을 실행하도록 종료 순서를 보장한다(단, 기존 `command_sink(Quit)`만으로 종료하는 헤드리스 테스트 호환은 유지).
  - **상태 합산**: 시스템 스트림의 `Starting`/`Ready`/`Lost`/`Unavailable`을 주 상태로 전달한다. 마이크 스트림은 `Unavailable`(인증 거부 등)만 상위로 전달하고, 정상 대기/재연결 상태는 시스템의 `Ready`를 덮어쓰지 않는다.
  - **마이크 지연 연결(`lazy_connect = true`)**: 마이크 스트림은 첫 `voiced == true`까지 WebSocket을 열지 않고 프리롤만 버퍼링하며, 3초 무음 종료 후에도 다음 발화까지 재연결하지 않는다.
  - **스트림별 태깅**:
    - 시스템 스트림: `audio_origin = Some(AudioOrigin::System)`, `speaker = Some(Speaker::Them)`.
    - 마이크 `Solo` 스트림: `audio_origin = Some(AudioOrigin::Mic)`, `speaker = Some(Speaker::Me)`.
    - 마이크 `Room` 스트림: `audio_origin = Some(AudioOrigin::Mic)`, `speaker = None`.

### 2.3 로컬 마이크 다중 화자 분리 (`MicMode::Room`) & 녹음 무결성 (B5, B6, B7 해결)
- **전환 경로**:
  - `F9`: `Off → Record → Transcribe → Room → Off`.
  - CLI: `--mic off|record|transcribe|room`.
  - 상태바: `MicMode::Room` → `"Mic room"`.
  - `F1 Settings` → `Mic mode`: `Off` / `Record` / `Me (1 speaker)` / `Room (multi)` (`Enter`/`←`/`→` 즉시 `SessionCommand::SetMic`).
- **RMS 재판정 분리 (B5 해결)**:
  - `PipelineEngine::evaluate_speaker_for_sentence`: **`state.audio_origin.is_some()`이면 RMS `judge()`를 실행하지 않고 즉시 반환**한다(Soniox·OpenAI 듀얼 스트림의 `Them` / `Me` / Room `None`을 절대 덮어쓰지 않음).
  - `state.audio_origin.is_none()`(Windows Live Captions)에서만 `judge()`를 실행하되, `mic_room`이 켜져 있고 `judged == Speaker::Me`이면 `state.audio_origin = Some(AudioOrigin::Mic)`, `state.speaker = None`으로 설정해 Live Captions에서도 `mic_pcm` 임베딩으로 다중 화자를 분리한다.
- **`SpeakerTracker` 힌트·성문·이름 일관성 (B6 해결)**:
  - `SessionCluster`에 `hints: BTreeSet<String>`만 추가(`has_embedding` 중복 필드 없이 기존 `count > 0`으로 성문 유무 판별).
  - 문장 소속 불변식: `sentences`에 중복 추가를 금지(`if !cluster.sentences.contains(&id)`), 병합/재할당 시 한 `SentenceId`는 정확히 하나의 클러스터에만 속한다.
  - 안전한 centroid 합산 헬퍼(`merge_centroid`): `dst.count == 0`이면 `src.centroid`를 대입하고, `src.count == 0`이면 스킵하며, 둘 다 `> 0`일 때만 `add_into` 수행(`rename_cluster` 및 `assign` 병합 공용 → 빈 centroid `zip` 소실 버그 차단).
  - `assign_hint(sentence_id, hint, text, at)`:
    - `PipelineEngine`에서 **`id >= self.reply_floor && state.speaker != Some(Speaker::Me)`**일 때만 호출(`ClearLive` 이전 ID 및 1인 `Me` 스트림 차단).
    - 이미 해당 `sentence_id`가 소속된 클러스터가 있으면 `last_text`/`last_at`만 갱신; 없으면 `hints.contains(hint)`인 클러스터에 합류하거나 새 익명 클러스터(`count = 0`, `centroid = Vec::new()`) 생성.
  - `assign(sentence_id, embedding, text, at)` (임베딩 완료 시):
    - `AssignOutcome`에 `profiles_to_save: Option<Vec<SpeakerProfile>>` 추가.
    - `sentence_id`가 `count == 0` 힌트 클러스터에 있으면:
      1. 이미 `profile_id`가 지정(임베딩 전 사용자가 `p`로 이름 지정)돼 있으면: 현재 클러스터에 성문을 부여하고 해당 `SpeakerProfile.prototypes`에 벡터를 보강해 `profiles_to_save = Some(self.profiles.clone())` 반환 → `PipelineEngine`이 즉시 `SaveSpeakerProfiles` 실행.
      2. 아니면 기존 성문 클러스터(`count > 0`) 중 `cosine >= CLUSTER_MERGE_THRESHOLD` 최대 클러스터로 힌트 클러스터를 **병합**(힌트 클러스터의 모든 `sentences` + `hints`를 이전하고 `updated_sentences`에 전부 포함).
      3. 없으면 현재 클러스터에 첫 성문을 부여하고 영구 `profiles` 매칭(`>= 0.50` 확정 / `>= 0.42` 임시)을 수행하며 클러스터의 전체 `sentences`를 `updated_sentences`로 반환.
  - `p` 팝업 (`crates/rtt-tui/src/screens/live/speakers.rs`):
    - `NO_SPEAKERS_NOTICE = "No speakers detected yet."`.
    - `apply_speakers`: 선택 중이던 `cluster_id`가 병합으로 사라지면 기존처럼 팝업을 닫는다(무관한 최신 화자에게 입력 중인 이름을 잘못 덮어쓰는 사고 방지).
- **녹음 `TranscriptTap` 무결성 보호 (B7 해결)**:
  - `crates/rtt-session/src/controller.rs`의 `TranscriptTap`이 녹음 유무와 무관하게 관측한 최대 문장 ID(`highest_seen_id: SentenceId`)를 유지하고, 녹음 시작(리셋) 시 `min_new_id = highest_seen_id`를 스냅샷한다(`entry.at`은 갱신 시각이므로 사용하지 않음).
  - `EntryUpsert(entry)`가 `tap.id_map`에 없고 `entry.id <= min_new_id`이면(녹음 시작 전 문장의 소급 화자 라벨·지연 번역 갱신) **무시**한다.
  - 이미 `tap.id_map`에 있는 문장은 기존 `pos`/`end_ms`를 보존한 채 `source`/`translation`/`speaker`/`speaker_label`만 제자리 갱신한다.

### 2.4 `F1` Settings `SONIOX_API_KEY` 저장 & 실시간 재연결 (B8 해결)
- **`crates/rtt-runtime/src/credential.rs`**:
  - 저수준 Win32 헬퍼 `read_generic_credential(target) -> Result<Option<(String, Vec<u8>)>, KeyStoreError>`, `write_generic_credential(target, user_name, raw_bytes)`(쓰기 직후 임시 `blob` 버퍼 `fill(0)`), `delete_generic_credential(target)`로 분리.
  - `CredentialKeyStore` (`"RTT/api-key"`)는 기존대로 `Provider::from_code` 검증 유지.
  - `SonioxCredentialStore` (`SONIOX_CREDENTIAL_TARGET = "RTT/soniox-api-key"`, `UserName = "soniox"`)는 `SonioxKeyStore` trait을 구현하며 `Provider::from_code`를 거치지 않는다.
  - `resolve_soniox_key(store)`: ① `"RTT/soniox-api-key"` (`KeyOrigin::Stored`) → ② `SONIOX_API_KEY` 환경변수 (`KeyOrigin::EnvVar`).
- **실시간 키 교체 & 실패 복구 (`SharedSonioxKey`)**:
  - `SharedSonioxKey` (`struct { inner: Mutex<(u64, Option<SecretText>)> }`): `get() -> (u64, Option<SecretText>)`, `set(Option<SecretText>)` (버전 `gen += 1`).
  - `rtt-stt/src/stream.rs`의 `Source`는 고정 `SecretText` 대신 `KeySourceFn = Arc<dyn Fn() -> (u64, Option<SecretText>) + Send + Sync>`를 받아 **매 연결 시도마다 최신 키를 조회**한다.
  - 키 누락 또는 `AuthRejected(401/403)` 시 즉시 `SourceStatus::Unavailable`을 방출하고 대기하되, 250ms마다 `KeySourceFn`의 버전(`gen`)을 확인해 새 키가 저장되면 자동으로 대기를 풀고 즉시 재연결(`Starting` → `Ready`)한다.
  - `SettingsCommand::RemoveSonioxKey`: `"RTT/soniox-api-key"` 삭제 후 `SONIOX_API_KEY` env 폴백으로 재해석해 `SharedSonioxKey`와 `SettingsStatus.soniox_key`를 즉시 갱신한다.
- **`F1 Settings` UI (`crates/rtt-tui/src/screens/settings/`)**:
  - `SettingsRow`: `Language` 섹션에 3행 추가 (13행 → 16행, `OVERVIEW_CONTENT_LINES` `19` → `22`):
    - `Mic mode`: `Off` / `Record` / `Me (1 speaker)` / `Room (multi)` (`Enter`/`←`/`→` → `SessionCommand::SetMic`).
    - `Soniox key`: `Saved (…xxxx)` / `Env (…xxxx)` / `Not set` (`Enter` → `SettingsSubView::SonioxKeyInput` 마스킹 입력 + 붙여넣기 + `Enter` 저장 + `Esc` 취소, `Delete` 2회 → `RemoveSonioxKey`; `Debug`는 `[REDACTED]`).
    - `Soniox translate`: `Native` / `LLM` (`Enter`/`←`/`→` → `SettingsCommand::SetSonioxNativeTranslate`).
  - `SettingsRow::ALL`, `index`/`step`, overview 스크롤·마우스 히트·`is_text_input`·붙여넣기(`Event::Paste`)·`Delete` 확인 대상을 모두 새 3행과 `SonioxKeyInput`에 맞게 갱신한다.

---

## 3. 크레이트별 계약 및 3-Wave 병렬 실행 계획 (B9 반영)

### Wave 1 — `W1-m5-contracts` (공통 계약 · 저장소 · 컴파일 맞춤)
- **소유**: `crates/rtt-core/`, `crates/rtt-session-core/`, `crates/rtt-store/`, `crates/rtt-uicommon/` + 워크스페이스 전체 기계적 컴파일 맞춤(`SentenceUpdate` 신규 5필드 기본값, `MicMode::Room` match 암, `SettingsStatus`/`SettingsCommand`/`SettingsTask` match 암 및 계약 버전 테스트).
- **구체 변경**:
  1. `rtt-core` (`CONTRACT_VERSION`: `11` → `12`, `crates/rtt-core/src/lib.rs:211` 테스트 갱신):
     - `config.rs`: `Config.soniox_native_translate: bool` (기본 `true`).
     - `lang.rs`: `Lang::soniox_code(self) -> &'static str` (`ZhHans | ZhHant => "zh"`, 나머지 `self.code()`).
     - `captions.rs`: `pub enum AudioOrigin { System, Mic }` 추가. `SentenceUpdate`에 5개 선택/기본 필드 추가(`#[serde(default, skip_serializing_if = ...)]`, 레거시 JSON 라운드트립 100% 보존):
       - `pub translation: Option<String>`
       - `pub native_translation: bool`
       - `pub speaker: Option<Speaker>`
       - `pub source_speaker: Option<String>`
       - `pub audio_origin: Option<AudioOrigin>`
  2. `rtt-session-core` (`SESSION_CONTRACT_VERSION`: `9` → `10`, `crates/rtt-session-core/src/lib.rs:1156,1405,1452` 테스트 갱신):
     - `MicMode::Room` 추가 (`as_str = "room"`, `parse("room") = Some(Room)`, `next()` 4단계 순환, `records() = true`, `captions() = true`, `is_room() = true`).
     - `MicCaptionMode` (`#[repr(u8)] Off = 0, Solo = 1, Room = 2`) 추가 (`from_u8`, `from_mic(mode, allowed)`).
     - `EngineGate`: 기본 메서드 `set_mic_caption_mode(&self, mode: MicCaptionMode) { self.set_mic_captions(mode != MicCaptionMode::Off); }`, `mic_caption_mode(&self) -> MicCaptionMode { if self.mic_captions() { MicCaptionMode::Solo } else { MicCaptionMode::Off } }` (기존 `FakeEngineGate` 테스트 100% 호환).
     - `ActivityMeter`: 기본 메서드 `subscribe_stt_audio_for(&self, source: CaptureSource) -> Option<mpsc::Receiver<SttAudioFrame>>`, `pcm_16k(&self, source: CaptureSource, from: Timestamp, to: Timestamp, max_ms: u64) -> Vec<f32>`(기본 `SystemOutput => self.system_pcm_16k(...)`, `Microphone => Vec::new()`).
     - `SonioxKeyHint { pub last4: String, pub origin: KeyOrigin }` (`#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]`).
     - `SharedSonioxKey`: `Arc<Mutex<(u64, Option<SecretText>)>>` 래퍼(`get() -> (u64, Option<SecretText>)`, `set(Option<SecretText>)`, `Debug` `[REDACTED]`) — **Wave 1 `rtt-session-core`에 배치**해 `rtt-session`(Wave 2)과 `rtt-runtime`/`rtt-tui`(Wave 3) 간 역방향·순환 의존성 원천 차단!
     - `SonioxKeyStore: Send + Sync` trait (`load/save/delete -> Result<Option<SecretText>, String>`).
     - `SettingsStatus`: `soniox_key: Option<SonioxKeyHint>`, `soniox_native_translate: bool` (default `true`).
     - `SettingsCommand`: `SetSonioxKey(SecretText)` (`Debug`는 `[REDACTED]`), `RemoveSonioxKey`, `SetSonioxNativeTranslate(bool)`.
     - `SettingsTask::SavingSoniox`.
  3. `rtt-store`: `config.rs`에 `soniox_native_translate` 파싱 추가.
  4. 워크스페이스 컴파일 및 CycleMic 테스트 맞춤(`rtt-pipeline`, `rtt-session`, `rtt-stt`, `rtt-runtime`, `rtt-tui`의 struct 리터럴·exhaustive match 기본값/`Room` 패스스루, `crates/rtt-session/tests/mic_tests.rs:658-666` 및 `crates/rtt-tui/src/fake_backend.rs:1621-1625`의 4단계 `CycleMic` 갱신).
- **검증**: `scripts/check.ps1` 통과 후 `main`에 머지.

### Wave 2 — 3개 병렬 워커 (파일 겹침 0, Wave 1 머지 커밋 기준 worktree 3개 분기)

#### `W2-m5-audio` (`crates/rtt-audio/` 단독 소유)
- `meter.rs`: `mic_pcm: Mutex<SystemPcmRing>`, `sys_stt_tx`, `mic_stt_tx` 추가. `subscribe_stt_audio_for` 및 `pcm_16k` 구현. `SystemOnly ↔ Full` 전환 시 `sys_stt_tx` 유지 + 마이크 비활성화 시 `mic_pcm`/`mic_batch.stt` 초기화. 레거시 `stt_tx`는 구독자가 `Some`일 때만 믹싱 송신.
- 검증: `cargo test -p rtt-audio` + `cargo clippy -p rtt-audio --all-targets -- -D warnings`.

#### `W2-m5-stt` (`crates/rtt-stt/` 단독 소유)
- `SttConfig`는 `#[derive(Clone, Debug, Default)]` 유지(`dyn Fn` 넣지 않음!). 동적 키·옵션은 `SonioxSttSource::new_live(...)` / `Source::new_with_key_provider(...)` 생성자 인자로 전달해 기존 `OpenAiSttSource::new`·`SonioxSttSource::new`·기존 테스트 호환을 유지한다.
- `lib.rs`: `SonioxTranslation`, `SonioxLiveOptions { pub translation: SonioxTranslation, pub diarize: bool }` (`diarize` 단일 원천), `Turn::emit` 확장(B1 중복 제거 + 400자 분할 마지막 조각 번역 + interim 축소 처리).
- `audio.rs`: `usd_micros_for_audio_mode(model, audio_ms, native_translation)` (`3000` vs `2000` micros/min), 기존 `usd_micros_for_audio` 보존.
- `soniox.rs`: `init`에 `enable_speaker_diarization` + `translation` 반영; `receive`에 `translation_status`/`speaker`/`is_final` 분리 파싱 + 지연 번역 `last_closed_turn` 귀속 + PCM 스트림 오프셋↔wall-clock 앵커 기반 `speech_window` 계산 + 주입받은 `conn_ids: Arc<AtomicU64>` 기반 연결 세대 힌트.
- `stream.rs`: `KeyProvider` (매 연결마다 최신 키 조회, `AuthRejected`/누락 시 `gen` 변경 감지로 자동 복구), `lazy_connect`, 세션 중 `SonioxLiveOptions` 변경 시 현재 턴 마감 후 0초 재연결, 연결 시점 옵션 기준 과금.
- `dual.rs`: `DualCaptionSource` (단일 디스패치 루프 + `(StreamKind, stream_gen, local_id)` 전달 시점 ID 직렬화 + `AtomicU8` `MicCaptionMode` 감시 + `Solo ↔ Room ↔ Off` 마이크 스레드 수명·Open 문장 마감 + 상태 합산).
- 검증: `cargo test -p rtt-stt` + `cargo clippy -p rtt-stt --all-targets -- -D warnings`.

#### `W2-m5-pipeline` (`crates/rtt-pipeline/`, `crates/rtt-session/` 단독 소유)
- `crates/rtt-pipeline/src/diarize.rs`: `SessionCluster.hints: BTreeSet<String>`, `merge_centroid` 헬퍼, 중복 `SentenceId` 방지, `assign_hint`, `assign`의 힌트→성문 병합 및 사용자 선지정 프로필 벡터 보강(`AssignOutcome.profiles_to_save`).
- `crates/rtt-pipeline/src/runtime.rs` (`PipelineDeps` 실제 위치): `mic_caption_mode: Arc<AtomicU8>`, `soniox_native_flag: Arc<AtomicBool>`, `has_soniox_key: Arc<AtomicBool>` 추가(`PipelineDeps` 기본값 유지로 기존 테스트 호환 + 필요한 테스트 갱신).
- `crates/rtt-pipeline/src/engine.rs`:
  - `SentenceUpsertInfo`의 `translation_changed` 비교(B1).
  - `on_sentence_update` 네이티브 번역 경로 분리 + `MISSING_KEY_NOTICE` 억제 + `maybe_dispatch_partial`/`on_tick` 제외 + `evict_old_sentences` 정상 퇴출 + 지연 번역 `Closed` 재방출 처리(B2).
  - `evaluate_speaker_for_sentence`: `audio_origin.is_some()`이면 RMS 재판정 스킵; Live Captions + Room에서 `Speaker::Me` → `audio_origin = Some(AudioOrigin::Mic)`, `speaker = None`(B5).
  - `assign_hint` 호출 시 `id >= self.reply_floor && speaker != Some(Speaker::Me)` 가드 + `assign` 결과 `profiles_to_save` 시 `SaveSpeakerProfiles` 방출(B6).
  - `maybe_dispatch_embedding`: `audio_origin == Some(AudioOrigin::Mic)`이면 `pcm_16k(Microphone, ...)`, 아니면 `pcm_16k(SystemOutput, ...)`.
- `crates/rtt-session/src/controller.rs`: `MicMode::Room`을 기존 `self.player_state.is_none()` 차단 조건과 함께 `MicCaptionMode`로 게이트에 전달(B5) + `TranscriptTap`의 `highest_seen_id`/`min_new_id` 경계로 녹음 전 문장 소급 라벨·지연 번역 혼입 차단(B7).
- `crates/rtt-session/src/settings.rs`: `rtt_session_core::SharedSonioxKey`, `SonioxKeyStore`, `soniox_native_flag` 부착 및 `SetSonioxKey` / `RemoveSonioxKey` / `SetSonioxNativeTranslate` 처리(env 폴백 포함).
- 검증: `cargo test -p rtt-pipeline -p rtt-session` + `cargo clippy -p rtt-pipeline -p rtt-session --all-targets -- -D warnings`.

### Wave 3 — `W3-m5-runtime-tui` (`crates/rtt-runtime/`, `crates/rtt-tui/` 단독 소유, Wave 2 머지 후)
- `crates/rtt-runtime/src/credential.rs`: 저수준 generic credential FFI 분리 + `SONIOX_CREDENTIAL_TARGET = "RTT/soniox-api-key"` + `SonioxCredentialStore` + `resolve_soniox_key` (`KeyOrigin::Stored` / `KeyOrigin::EnvVar`; `SharedSonioxKey`는 `rtt_session_core` 재사용).
- `crates/rtt-runtime/src/gate.rs` & `assembly.rs`:
  - `SharedEngineGate`: 단일 `mic_caption_mode: Arc<AtomicU8>`, `soniox_native_flag: Arc<AtomicBool>`, `subscribe_stt_audio_for`.
  - `assembly.rs`: `build_streaming_caption_source`가 `DualCaptionSource` + `SharedSonioxKey` + `SonioxLiveOptions` 클로저 조립; 의도적 게이트 종료 시 `AudioBilled` 통과(B4); `PreparedAssembly`에 Soniox 키/플래그 포함; `rtt-tui`용 공개 재수출 유지(`scripts/check-deps.mjs` 준수).
- `crates/rtt-tui/`:
  - `cli.rs`: `--mic room` 파싱 및 help 갱신.
  - `chrome/status_bar.rs`: `MicMode::Room` → `"Mic room"`.
  - `screens/live/speakers.rs`: `NO_SPEAKERS_NOTICE = "No speakers detected yet."` (기존 `apply_speakers` 팝업 닫기 동작 유지).
  - `screens/settings/`: `SettingsRow` 3행 추가(`MicMode`, `SonioxKey`, `SonioxTranslate`, 13→16행, `OVERVIEW_CONTENT_LINES` 19→22), `SettingsSubView::SonioxKeyInput` (마스킹, `Event::Paste`, `Debug` `[REDACTED]`), `Delete` 2회 삭제, 키/마우스/스크롤 전체 연동.
  - `runner.rs` & `state/mod.rs`: Soniox 키·네이티브 번역 시 최초 온보딩 스킵 및 상태바 비용 표시(B2), `SonioxCredentialStore`/`SharedSonioxKey`/`soniox_native_flag` 배선.
  - 기존 고정 기대값 테스트 갱신: `langfix_ui_tests.rs`, `liveui_m1_w3_tests.rs`, `m3_speaker_ui_tests.rs`, `fake_backend.rs`.
- 검증: `pwsh -NoProfile -File scripts/check.ps1` + `cargo build --release -p rtt-tui` + `pwsh -NoProfile -File scripts/check-imports.ps1 -ExePath target\release\rtt.exe`.

---

## 4. Added Guards (`anti-defensive-build` §5)

| Guard | What the user does, in ordinary use, that reaches it | User sees |
|---|---|---|
| Injected `conn_ids: Arc<AtomicU64>` in Soniox `source_speaker` hint | User pauses >3s so Soniox closes idle socket and reconnects on next utterance | Post-reconnect speakers match by voiceprint instead of inheriting stale `1`/`2` labels |
| `AudioGate` lazy connect on mic stream | User leaves `Mic: Transcribe` or `Mic: Room` on while listening silently | No mic WebSocket opened or billed until speech occurs on mic |
| `last_closed_turn` attribution for late translation tokens | Two speakers alternate rapidly and previous speaker's translation arrives right after speaker switch | Previous speaker's translation attaches to their closed sentence instead of being dropped or misattributed |
| Finalized-only speaker split (`is_final == true`) | Normal streaming where interim token speaker label fluctuates | Sentences do not split prematurely on interim speaker noise |
| PCM anchor-table `speech_window` mapping | Multiple speakers within one message or after silence-gated gaps | Diarizer extracts the exact voiced PCM span for each speaker |
| Separate `original`/`none` vs `translation` interim reset | Normal Soniox streaming with translation enabled | Original interim text stays visible when a translation-only frame arrives |
| `TranscriptTap` `min_new_id` (`SentenceId` boundary) filter | User starts a new recording and renames an earlier speaker via `p` or receives late translation | Pre-recording sentences do not leak into the new recording's transcript |
| Single `AtomicU8` `MicCaptionMode` + `audio_origin.is_some()` RMS skip | User cycles `F9` `Transcribe ↔ Room` or speaks simultaneously on dual streams | No race between mic mode and speaker attribution |
| `SonioxCredentialStore` blob zeroing & `[REDACTED]` `Debug` | Saving/removing Soniox key in `F1 Settings` | Security baseline (§3): key never leaks into logs or debug output |
| `KeySourceFn` generation check on `AuthRejected`/missing key | User enters/fixes Soniox key in `F1 Settings` while RTT is running | Captions recover and connect without restarting RTT |

---

## 5. Left Out, and the Result (`anti-defensive-build` §5)

- **Software acoustic echo cancellation (AEC) between speakers and mic**: If the user uses open speakers instead of headphones in `MicMode::Transcribe`/`Room`, remote audio leaking into the mic may be transcribed on both streams; headphones or Windows communications-device AEC remain the intended setup.
- **Custom arbitrary `two_way` language pair picker**: `two_way` deterministically pairs `Translate to` with English (or Korean when `Translate to` is English); non-English non-Korean bidirectional pairs default to `Translate to ↔ English`.
- **Online Soniox key validation probe in Settings**: Saving a Soniox key writes it directly to Windows Credential Manager without opening a test WebSocket; an invalid key surfaces `STT authorization rejected (HTTP 401)` when captions connect, and recovers automatically once replaced.
- **Per-speaker right-alignment for `"Me"` inside `MicMode::Room`**: In `MicMode::Room`, all speakers render left-aligned with colored speaker headers; solo right-aligned `Me` layout stays in `MicMode::Transcribe`.
- **Automatic migration of `SONIOX_API_KEY` env var into Credential Manager**: Existing `SONIOX_API_KEY` continues to work automatically as `Env (…xxxx)` without copying it.
