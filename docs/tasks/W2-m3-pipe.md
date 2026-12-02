# W2-m3-pipe: `rtt-pipeline` 온라인 화자 추적 · 영구 프로필 Re-ID · `Reply`/Obsidian/Notes 연동

```text
Goal: Implement deterministic `SpeakerTracker` (online cosine clustering + multi-prototype Re-ID + rename/confirm/merge), dedicated `rtt-diarize` worker lane, and `PipelineEngine` integration (live `speaker_label` upserts, `UiUpdate::Speakers`, `UiCommand::RenameSpeaker`, speaker-labeled `Reply` context, confirmed-speaker M2 Obsidian priority query + profile `note` injection).
Size: core about 250 lines; stop and report if production code passes 750 lines
Don't: touch any crate outside `crates/rtt-pipeline`; add `polyvoice` or any ML crate to `rtt-pipeline`; change existing behavior when diarizer is `None` (byte-identical legacy path); invent extra settings/sliders or auto-retry download loops
Done when: `cargo fmt --check`, `cargo clippy -p rtt-pipeline --all-targets -- -D warnings`, `cargo test -p rtt-pipeline` pass cleanly on `feat/m3-pipe`
Objections: one section in `reports/W2-m3-pipe.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w4`, Branch: `feat/m3-pipe`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조: `docs/m3-diarization-plan.md`, `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-pipeline/src/runtime.rs`, `crates/rtt-pipeline/src/vault.rs`, `crates/rtt-pipeline/src/speaker.rs`, `docs/tasks/COMMON.md`.
- 커밋 author email: `61560116+Shinick-Han@users.noreply.github.com`. `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`, 한글 금지(`scripts/check-hangul.mjs`).

## 1. 소유 경로
- `crates/rtt-pipeline/**`
- `reports/W2-m3-pipe.md`

## 2. 구현 사양

### 2.1 `crates/rtt-pipeline/src/diarize.rs` (`SpeakerTracker`)
M3-P 실측 상수:
- `pub const PROFILE_CONFIRM_THRESHOLD: f32 = 0.50;`
- `pub const PROFILE_TENTATIVE_THRESHOLD: f32 = 0.42;`
- `pub const CLUSTER_MERGE_THRESHOLD: f32 = 0.48;`
- `pub const MAX_PROTOTYPES_PER_PROFILE: usize = 5;`
- `pub const MAX_EMBED_AUDIO_MS: u64 = 8_000;`

핵심 동작:
1. 영구 `profiles: Vec<SpeakerProfile>`과 세션 `clusters: Vec<SessionCluster>` 관리.
   - `SessionCluster`: `id: u32` (1부터 증가), `centroid: Vec<f32>` (L2 정규화 누적합), `count: usize`, `prototypes: Vec<Vec<f32>>` (최대 5개, 기존 프로토타입과 가장 덜 유사한 벡터를 우선 보존해 다양성 유지), `profile_id: Option<String>`, `label: String`, `tentative: bool`, `sentences: Vec<SentenceId>`, `last_text: String`, `last_at: Timestamp`.
2. `assign(&mut self, sentence_id: SentenceId, embedding: Vec<f32>, text: String, at: Timestamp) -> AssignOutcome`:
   - `embedding` L2 정규화(유효하지 않으면 무시).
   - 1단계: 기존 세션 클러스터 중 `cosine(&emb, &cluster.centroid)` 최댓값이 `>= CLUSTER_MERGE_THRESHOLD`이면 할당·갱신.
     - 익명(`profile_id.is_none()`) 또는 임시(`tentative`) 클러스터가 `count == 2 || count == 3`에 도달하면 `centroid`를 영구 `profiles`와 1회 재대조해 `>= PROFILE_CONFIRM_THRESHOLD`이면 확정 승격(`Alice`, `tentative = false`)하고 해당 클러스터의 이전 세션 문장도 함께 `updated_sentences`로 반환.
   - 2단계: 신규 클러스터 생성 시 영구 `profiles`와 max cosine(각 프로필의 모든 `prototypes` 중 최대값) 비교:
     - `>= PROFILE_CONFIRM_THRESHOLD` → `label = profile.name`, `tentative = false`, `profile_id = Some(profile.id)`
     - `>= PROFILE_TENTATIVE_THRESHOLD` → `label = format!("{}?", profile.name)`, `tentative = true`, `profile_id = Some(profile.id)`
     - `< PROFILE_TENTATIVE_THRESHOLD` → `label = format!("Speaker {next_anon}")`, `tentative = false`, `profile_id = None`
3. `rename_cluster(&mut self, cluster_id: u32, raw_name: &str, now: Timestamp) -> Option<RenameOutcome>`:
   - `name = raw_name.trim()`; 비었거나 `cluster_id`가 없으면 `None`.
   - `profiles` 중 `p.name.eq_ignore_ascii_case(name)`이 있으면 그 프로필에 클러스터 프로토타입을 병합(최대 5개 다양성 유지)하고 `updated_at = now` 갱신. 세션 내 같은 `profile_id`를 가진 다른 클러스터가 있으면 하나로 통합.
   - 없으면 새 `SpeakerProfile` 생성(`id = format!("spk-{}", now.as_millis())` 등 유일 문자열).
   - 영향받은 모든 `SentenceId`와 최신 `label`, 저장할 `profiles: Vec<SpeakerProfile>` 스냅샷 반환.
4. `summaries(&self) -> Vec<SpeakerSummary>`: `last_at` 최신순 정렬.
5. `active_confirmed_speaker(&self) -> Option<(&str, Option<&str>)>`: 가장 최근 발화한 클러스터가 **확정된 이름 화자**(`profile_id.is_some() && !tentative`)이면 `(name, profile.note.as_deref())` 반환.
6. `clear_session(&mut self)`: 세션 클러스터만 초기화(로드된 영구 `profiles` 유지).

### 2.2 `runtime.rs` — 전용 `rtt-diarize` 스레드 및 `PipelineDeps`
- `WorkerSpawner`: `fn spawn_diarize(&self, task: Box<dyn FnOnce() + Send + 'static>) { self.spawn_io(task); }` 기본 메서드 추가.
- `ThreadSpawner`: `"rtt-diarize"` 전용 워커 스레드 1개 추가(번역·Reply·Notes·Obsidian I/O와 완전 독립).
- `PipelineDeps`:
  - `pub speaker_embedder: Option<Arc<dyn SpeakerEmbedder>>`
  - `pub speaker_profiles: Option<Arc<dyn SpeakerProfileStore>>`
  - 빌더 `.with_diarizer(embedder, store)` 추가(기존 생성자는 `None` 기본값 유지).

### 2.3 `engine.rs` & `vault.rs` 통합
1. **시작 워밍업**: `diarizer`가 연결돼 있으면 시작 시:
   - `speaker_profiles.load()` 결과(프로필 + notice)를 반영.
   - `!embedder.is_model_cached()`이면 `UiUpdate::Notice("Downloading speaker model (6.5 MB)...".into())` 1회 발송.
   - `PipelineAction::WarmUpDiarizer`를 `spawn_diarize`에서 실행 → 완료 시 `PipelineInput::DiarizerReady(Result<(), String>)`:
     - 모델 다운로드가 있었고 성공이면 `UiUpdate::Notice("Speaker separation ready.".into())`.
     - 실패 시 `UiUpdate::Notice(format!("Speaker separation unavailable: {err}"))` 1회 발송 후 비활성(재시도 루프 없음).
2. **문장 종료 시 비동기 임베딩**:
   - `Phase::Closed`이고 `speaker != Some(Speaker::Me)`이며 `diarizer_ready && meter.is_some()`일 때:
     - `attribution_window(first_at, last_growth_at, params)`로 `[from, to)` 계산(단, `speaker_attribution`이 `Mic Off`로 비활성이어도 기본 `SpeakerParams`와 연결된 `meter`로 `[from, to)`를 계산해 `meter.system_pcm_16k(from, to, MAX_EMBED_AUDIO_MS)` 호출!).
     - 반환된 PCM이 비어있지 않으면 `PipelineAction::EmbedSentence { id, generation, pcm }`을 `spawn_diarize`에 디스패치.
   - `PipelineInput::SentenceEmbedded { id, generation, embedding }`:
     - `generation != diarize_generation`이면 폐기(`ClearLive` 방어).
     - `tracker.assign(...)` 실행 → 영향받은 문장(들)의 `SentenceState.speaker_label` 갱신 → `UiUpdate::EntryUpsert`, `UiUpdate::Speakers`, `notes` 라인의 `speaker_label` 갱신, `history`에 `speaker_label` 포함 재기록(`append_history_with_speaker_label`로 같은 `(session, id)` 인플레이스 중복제거).
     - 확정된 이름 화자(`active_confirmed_speaker`)가 새로 바뀌었으면 `vault.dirty = true` 마킹.
3. **`UiCommand::RenameSpeaker { cluster_id, name }`**:
   - `tracker.rename_cluster(cluster_id, &name, now)` 호출 → 영향받은 모든 세션 문장의 `speaker_label` 갱신 + `EntryUpsert` + `UiUpdate::Speakers` + `notes` 라인 갱신 + `history` 재기록 + `PipelineAction::SaveSpeakerProfiles(profiles)`를 `spawn_io`에 디스패치 + `vault.dirty = true`.
4. **화자별 `Reply` 문맥**:
   - `build_reply_lines`: `is_speaker_attribution_active()`가 꺼져 있더라도 선택된 문장 중 하나라도 `speaker_label.is_some()`이면 `"Alice: {text}"` / `"Speaker 1: {text}"` 형식으로 prefix를 붙인다(켜져 있을 때는 `Me: ` 유지, 상대 문장은 `speaker_label` 우선 → 없으면 `"Them: "`). 아무 `speaker_label`도 없고 `mic`도 꺼져 있으면 기존 바이트 동일.
5. **M2 Obsidian & 프로필 `note` 부스트 (`vault.rs` & `engine.rs`)**:
   - `extract_query_terms`에 선택 인자(또는 앞단 삽입 헬퍼)로 `active_speaker: Option<&str>`를 0번 최우선 검색어로 넣는다(`Some("Alice")`일 때만, `"Speaker N"`이나 `"Alice?"` 제외).
   - `build_prompt_context`: `active_confirmed_speaker`가 `(name, Some(note))`를 반환하면 해당 화자 `GlossaryEntry { term: name, aliases: vec![], note: Some(note) }`를 프롬프트 용어집 앞쪽에 주입한다(수동 `glossary.json`에 동일 이름이 없을 때).

### 2.4 테스트 (`crates/rtt-pipeline/tests/diarize_tests.rs`)
가짜 `SpeakerEmbedder` + 가짜 `SpeakerProfileStore` + 가짜 `ActivityMeter` + `ManualClock` + `ManualSpawner`로 결정론적 테스트 작성:
1. 2인 원격 발화(`Mic Off` 상태!) → `Speaker 1` / `Speaker 2` 분리, `EntryUpsert` + `UiUpdate::Speakers` + `Reply`에 `"Speaker 1: ..."` / `"Speaker 2: ..."` 반영.
2. `UiCommand::RenameSpeaker` → 세션 내 과거 문장 소급 `Alice` 갱신 + `SpeakerProfileStore::save` 호출 + 중복 클러스터 자동 병합.
3. 재방문 화자 Re-ID: `>= 0.50` → `Alice`, `0.42..0.50` → `Alice?`, `< 0.42` → `Speaker 1` (미등록 화자 오인식 0).
4. 확정 화자 `"Alice"` 활성화 시 M2 `VaultContextSource::search_background`의 0번 검색어로 `"Alice"` 전달 + `profile.note`가 `PromptContext`에 주입됨.
5. `ClearLive` 시 이전 세대 `SentenceEmbedded` 폐기 + 영구 프로필 유지.
6. 모델 `warm_up` 실패 시 1회 notice 후 비활성, 번역/Reply 정상 유지.
7. `diarizer == None`일 때 기존 동작 100% 회귀 없음.

## 3. 완료 보고 (`reports/W2-m3-pipe.md`)
`anti-defensive-build` §5 형식 + `cargo fmt --check`, `cargo clippy -p rtt-pipeline --all-targets -- -D warnings`, `cargo test -p rtt-pipeline` 결과 커밋 후 `stackbite-room report --state completed --message-file <요약파일>` 전송.
