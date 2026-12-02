# W1-m3-base: M3 공통 계약 · `FileSpeakerStore` · 기계적 컴파일 맞춤

```text
Goal: Add the M3 diarization contracts in `rtt-core` and `rtt-session-core`, add `FileSpeakerStore` + `speaker_label` persistence/rendering in `rtt-store`/`rtt-uicommon`/`rtt-llm` (plus the 1-line `update_config_keys` UTF-8 BOM fix), and update workspace callers mechanically so `scripts/check.ps1` passes cleanly.
Size: core about 170 lines; stop and report if production code passes 510 lines (excluding mechanical struct-literal updates across existing tests)
Don't: implement WASAPI ring buffer (`rtt-audio`), `polyvoice` (`rtt-diarize`), clustering logic (`rtt-pipeline`), or TUI rendering/popups (`rtt-tui`); add external dependencies; put Hangul in non-test source
Done when: `scripts/check.ps1` passes completely on `feat/m3-base`
Objections: one section in `reports/W1-m3-base.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`, Branch: `feat/m3-base`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조: `docs/m3-diarization-plan.md`, `docs/tasks/COMMON.md`.
- 커밋 author email: `61560116+Shinick-Han@users.noreply.github.com`.
- 사용자 노출 문자열과 비-테스트 소스에는 한글을 쓰지 않는다(`scripts/check-hangul.mjs`).

## 1. 소유 경로
- `crates/rtt-core/**`
- `crates/rtt-session-core/**`
- `crates/rtt-store/**`
- `crates/rtt-uicommon/**`
- `crates/rtt-llm/src/client.rs` (`format_note_line` 1함수만)
- 워크스페이스 내 타 크레이트의 기계적 컴파일 맞춤(`speaker_label: None`, `UiUpdate::Speakers(_)` / `UiCommand::RenameSpeaker { .. }` no-op match arm 등)
- `reports/W1-m3-base.md`

## 2. 구현 사양

### 2.1 `crates/rtt-core` (`CONTRACT_VERSION = 10`)
1. `lib.rs`: `CONTRACT_VERSION`을 `9` → `10`으로 올리고 새 `speaker` 모듈의 공개 타입을 re-export한다.
2. `ui.rs`:
   - `LogEntry`: `#[serde(default, skip_serializing_if = "Option::is_none")] pub speaker_label: Option<String>` 추가(`None`일 때 직렬화 바이트 동일).
   - `SpeakerSummary`:
     ```rust
     #[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
     pub struct SpeakerSummary {
         pub cluster_id: u32,
         pub label: String,
         pub tentative: bool,
         pub sample_text: String,
     }
     ```
   - `UiUpdate::Speakers(Vec<SpeakerSummary>)` 추가.
   - `UiCommand::RenameSpeaker { cluster_id: u32, name: String }` 추가.
3. `notes.rs`: `NoteLine`에 `#[serde(default, skip_serializing_if = "Option::is_none")] pub speaker_label: Option<String>` 추가.
4. `config.rs`: `Config`에 `pub speaker_diarization: bool` 추가 (기본값 `true`).
5. 새 파일 `crates/rtt-core/src/speaker.rs`:
   ```rust
   #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
   pub struct SpeakerProfile {
       pub id: String,
       pub name: String,
       pub prototypes: Vec<Vec<f32>>,
       #[serde(default, skip_serializing_if = "Option::is_none")]
       pub note: Option<String>,
       pub updated_at: Timestamp,
   }

   pub trait SpeakerEmbedder: Send + Sync {
       /// Ensures model weights are ready (may download on first run). Blocking; call off UI thread.
       fn warm_up(&self) -> Result<(), String> { Ok(()) }
       /// Returns whether model weights already exist locally without downloading.
       fn is_model_cached(&self) -> bool { true }
       /// Computes an L2-normalized speaker embedding from 16 kHz mono f32 PCM in [-1.0, 1.0].
       fn embed(&self, pcm_16k_mono: &[f32]) -> Result<Vec<f32>, String>;
   }

   pub trait SpeakerProfileStore: Send + Sync {
       /// Loads saved profiles and any non-fatal notices (e.g. skipped malformed items).
       fn load(&self) -> (Vec<SpeakerProfile>, Vec<String>);
       /// Persists profiles to local storage.
       fn save(&self, profiles: &[SpeakerProfile]) -> Result<(), String>;
   }
   ```

### 2.2 `crates/rtt-session-core` (`SESSION_CONTRACT_VERSION = 8`)
1. `SESSION_CONTRACT_VERSION`을 `7` → `8`으로 올린다.
2. `TranscriptLine`: `#[serde(default, skip_serializing_if = "Option::is_none")] pub speaker_label: Option<String>` 추가.
3. `ActivityMeter` trait에 기본 구현 메서드 2개 추가(기존 구현체/fake 깨짐 0):
   - `fn start_system_only(&self) -> Result<(), AudioError> { self.start() }`
   - `fn system_pcm_16k(&self, _from: rtt_core::Timestamp, _to: rtt_core::Timestamp, _max_ms: u64) -> Vec<f32> { Vec::new() }`

### 2.3 `crates/rtt-store`
1. `config.rs`:
   - `speaker_diarization` 파싱(`parse_config_str`, 기본값 `true`, 잘못된 타입은 기존 패턴대로 경고 notice + 기본값 유지).
   - `update_config_keys` (`config.rs:213`): `raw.strip_prefix('\u{feff}').unwrap_or(&raw)`로 UTF-8 BOM 허용(1줄 보완 + 단위 테스트).
2. 새 파일 `crates/rtt-store/src/speakers.rs` (`lib.rs`에서 공개 re-export):
   - `SPEAKERS_FILE_NAME = "speakers.json"`
   - `FileSpeakerStore { data_dir: PathBuf }` (`SpeakerProfileStore` 구현):
     - 파일 없으면 빈 목록 + notice 0개 반환(파일 자동 생성 안 함).
     - UTF-8 BOM 제거 후 JSON 배열 파싱; 잘못된 항목만 1-based 인덱스로 notice 후 스킵(유효 항목 유지, `glossary.rs`와 동일 패턴). 각 `prototype`이 비었거나 finite가 아닌 숫자가 있으면 해당 벡터 제외.
     - `save`: `data_dir` 생성 후 pretty JSON을 `write_file_atomic`으로 저장.
3. `history.rs` & `lib.rs`:
   - `HistoryRecord`에 `#[serde(default, skip_serializing_if = "Option::is_none")] pub speaker_label: Option<String>` 추가.
   - 기존 `DataStore::append_history_with_meta` 시그니처는 깨지 않게 유지하고, `append_history_with_speaker_label` (또는 `append_history_full`)을 추가해 `speaker_label`을 기록한다. 로드 시 `LogEntry.speaker_label`로 복원한다.
4. `saved.rs`:
   - `render_live_markdown`: `Speaker::Me`는 기존 `"(Me) "`, 그 외에는 `entry.speaker_label`이 비어있지 않으면 `"({label}) "`, 없으면 `""`.

### 2.4 `crates/rtt-uicommon` & `crates/rtt-llm`
- `rtt-uicommon/src/format.rs`: `FormattedRow`에 `pub speaker_label: Option<String>` 추가하고 `LogEntry`에서 복사.
- `rtt-llm/src/client.rs`: `format_note_line`에서 `Some(Speaker::Me)` → `"Me: ..."`, 그 외 `line.speaker_label`이 비어있지 않으면 `"{label}: ..."`, 없으면 기존 `Them:` / 원문 유지.

### 2.5 테스트 & 검증
- `rtt-core`: `CONTRACT_VERSION == 10`, `LogEntry`/`NoteLine` `speaker_label` roundtrip 및 `None` 생략, `SpeakerProfile`/`SpeakerSummary`/`UiUpdate::Speakers`/`UiCommand::RenameSpeaker` roundtrip.
- `rtt-store`: `FileSpeakerStore` missing/roundtrip/BOM/corrupt-item-skip 테스트, `update_config_keys` BOM + `speaker_diarization` 테스트, `HistoryRecord`/`render_live_markdown` `speaker_label` 테스트.
- `rtt-llm`: `format_note_line` `speaker_label` 테스트(`Me` 우선, `Alice`, `None` 기존 호환).
- 루트에서 `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1` 전체 통과 확인.

## 3. 완료 보고 (`reports/W1-m3-base.md`)
`anti-defensive-build` §5 형식(완료 여부 + 커밋 해시, Core 추정/실제 줄수, Added guards 표, Left out, Objections, `scripts/check.ps1` 결과)으로 작성·커밋 후 `stackbite-room report --state completed --message-file <요약파일>` 전송.
