# W3-m3-wire-ui: `rtt-runtime` · `rtt-tui` 화자 UI/`p` 팝업 · `README.md` 최종 연결

```text
Goal: Wire `PolyVoiceEmbedder` + `FileSpeakerStore` + system-only loopback metering into `rtt-runtime`, render turn-change speaker headers and the `p` inline Speaker Rename/Confirm popup + `F1 Settings` toggle + `--no-diarize` CLI flag in `rtt-tui`, and document Speaker voices + model license attribution in `README.md`.
Size: core about 260 lines; stop and report if production code passes 780 lines
Don't: touch crates outside `rtt-runtime`, `rtt-tui`, and `README.md`; violate `scripts/check-deps.mjs` (`rtt-tui` must NOT depend on `rtt-diarize` or `rtt-audio`); open Microphone when `Mic: Off`; put Hangul in UI/CLI/`README.md`; add a separate Speakers tab or threshold sliders
Done when: `scripts/check.ps1` passes completely, `cargo build --release -p rtt-tui` passes, and `scripts/check-imports.ps1 target/release/rtt.exe` exits 0
Objections: one section in `reports/W3-m3-wire-ui.md`, with file:line evidence
```

## 0. 작업 환경 확인
- Worktree: `C:\Users\user\source\RTT\.worktrees\w5`, Branch: `feat/m3-wire-ui`.
- 시작 시 `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다.
- 참조: `docs/m3-diarization-plan.md`, `crates/rtt-runtime/src/{assembly.rs,gate.rs,app.rs}`, `crates/rtt-tui/src/{cli.rs,screens/live/,screens/settings/,state/,keymap.rs}`, `docs/tasks/COMMON.md`.
- 커밋 author email: `61560116+Shinick-Han@users.noreply.github.com`. `#![forbid(unsafe_code)]`, `#![warn(missing_docs)]`, English/ASCII only in UI/CLI/`README.md` (`scripts/check-hangul.mjs`).

## 1. 소유 경로
- `crates/rtt-runtime/**`
- `crates/rtt-tui/**`
- `README.md`
- `reports/W3-m3-wire-ui.md`

## 2. 구현 사양

### 2.1 `crates/rtt-runtime`
- `Cargo.toml`: `rtt-diarize = { workspace = true }` 추가 (`rtt-tui`에는 추가 금지 — `check-deps.mjs` 준수!).
- `assembly.rs`:
  - `AssemblyConfig`: `pub speaker_embedder: Option<Arc<dyn SpeakerEmbedder>>`, `pub speaker_profiles: Option<Arc<dyn SpeakerProfileStore>>`.
  - 헬퍼 `build_diarizer(data_dir: &Path, enabled: bool) -> (Option<Arc<dyn SpeakerEmbedder>>, Option<Arc<dyn SpeakerProfileStore>>)`: `enabled == true`면 `PolyVoiceEmbedder::new(data_dir.join("models"))` + `FileSpeakerStore::new(data_dir)` 반환, 아니면 `(None, None)`.
  - `prepare_assembly` 및 `start_gated_inner`: `PipelineDeps`에 `.with_diarizer(...)` 연결.
- `gate.rs` (`SharedEngineGate`):
  - `diarization_enabled: AtomicBool` 추가 (생성/설정 시 반영).
  - `reconcile_mic_effect`:
    - `captions && mic_captions` → `meter.start()` + `mic_switch.set_desired(true)` (기존 동작 유지).
    - `captions && !mic_captions && diarization_enabled` → `mic_switch.set_desired(false)` + `meter.start_system_only()` (마이크 장치 절대 열지 않음!).
    - 그 외 (`!captions`, 또는 `!mic_captions && !diarization_enabled`) → `mic_switch.set_desired(false)` + `meter.stop()`.
  - `speaker_attribution()`에서 `meter`는 `diarization_enabled`일 때도 파이프라인이 `system_pcm_16k`를 읽을 수 있게 전달한다(단 `is_speaker_attribution_active()`의 `Me/Them` 판정은 기존대로 `mic_captions`가 켜졌을 때만 참).
- `app.rs` / `TuiLaunchConfig`: `no_diarize: bool` (CLI `--no-diarize` 1회성 비활성, `config.json` 미저장) 반영.

### 2.2 `crates/rtt-tui`
1. **CLI (`cli.rs`)**:
   - `--no-diarize` 플래그 추가(`USAGE` / `help_text()` 업데이트, `TuiLaunchConfig.no_diarize`).
2. **State (`state/`)**:
   - `speakers: Vec<SpeakerSummary>` 보유(`UiUpdate::Speakers` 수신 시 갱신).
   - `SpeakerPopupState` (인라인 팝업 상태 — `Memo` 입력 팝업 패턴 재사용):
     - `selected: usize` (0 = 가장 최근 상대 화자)
     - `input: String`, `cursor: usize`
     - 팝업 열기 또는 `Up`/`Down` 이동 시, 선택 화자가 `tentative == true`이면 `label.trim_end_matches('?')`로 입력창을 미리 채운다(`p` → `Enter` 2타 확정!), 아니면 빈 입력창.
3. **Live 렌더링 (`screens/live/render.rs`)**:
   - `FormattedRow.speaker_label`이 `Some(label)`이고 `row.speaker != Some(Speaker::Me)`이며 직전 표시 행의 `speaker_label`과 다를 때, 문장 바로 위에 1줄 화자 헤더(`label`)를 렌더링한다.
   - 색상은 `label.trim_end_matches('?')` 해시로 5~6개 읽기 좋은 뮤트 액센트 색을 결정론적으로 배정(다크/라이트 테마 모두 가독성 유지).
   - `speaker_label == None`이면 기존과 100% 동일한 줄 수·레이아웃 유지(기존 스냅샷/선택 테스트 깨짐 방지).
   - `SpeakerPopupState`가 열려 있으면 하단/중앙 컴팩트 팝업 렌더링: 제목 `"Name speaker"`, 화자 목록(`> Speaker 1`, `Alice?` 등), 선택 화자의 최근 발화 1줄(`"..."`), 입력창, 힌트 `Up/Down select · Enter save · Esc cancel`.
4. **Live 키맵 (`keymap.rs`, `screens/live/keys.rs`)**:
   - `p` / `P` (한글 IME 별칭 `ㅔ`, `hangul-ok` 마커 사용) → `Action::OpenSpeakerPopup`.
   - 현재 세션에 `speakers`가 비어 있으면 1줄 notice `"No remote speakers detected yet."` 표시(빈 팝업 열지 않음).
   - 힌트 바는 기존 힌트 공간을 해치지 않게 적절히 노출(또는 화자가 감지됐을 때 `p People` 표시).
   - 팝업 내 `Up`/`Down` 선택 이동, 문자 입력/Backspace/Delete/Left/Right/Home/End/Ctrl+U, `Enter` → 입력이 비어있지 않으면 `UiCommand::RenameSpeaker { cluster_id, name }` 전송 후 닫기(비어있으면 취소), `Esc` → 닫기.
5. **Settings (`screens/settings/`)**:
   - `Speaker voices: On / Off` 항목 추가 (`config.json`의 `speaker_diarization` 토글, 변경 시 다음 실행부터 반영 안내 또는 기존 설정 패턴 준수).
6. **테스트 (`rtt-runtime` & `rtt-tui`)**:
   - `rtt-runtime`: `SharedEngineGate`가 `Mic: Off + diarization_enabled`에서 `start_system_only()`만 호출하고 `start()`(마이크)는 호출하지 않음을 검증 + `diarization_enabled = false` 시 미호출 검증 + 가짜 `SpeakerEmbedder` end-to-end 연결 테스트.
   - `rtt-tui`: `--no-diarize` 파싱 테스트, 턴 전환 시 화자 헤더 1회 출력 & 연속 동일 화자 미반복 테스트, `p` 팝업 열기 → `Alice?` 자동 채움 → `Enter`로 `UiCommand::RenameSpeaker` 전송 테스트.

### 2.3 `README.md`
- `## Context & Glossary` 인근에 `### Speaker voices` 섹션 추가(English/ASCII only):
  - 자동 다중화자 분리(`Mic: Off` 포함), `p` 키로 이름 지정·확정·병합, `%LOCALAPPDATA%\RTT\speakers.json`(100% 로컬, 선택적 `note` 필드), `--no-diarize` 및 `F1 Settings` 토글.
  - 모델 안내 및 라이선스 출처: on-demand `resnet34_int8.onnx` (6.5 MB, cached in `%LOCALAPPDATA%\RTT\models\`), powered by `polyvoice` (MIT) and WeSpeaker VoxCeleb ResNet34 weights (**CC-BY-4.0**).

## 3. 검증 & 완료 보고 (`reports/W3-m3-wire-ui.md`)
1. `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check.ps1` 전체 통과
2. `cargo build --release -p rtt-tui` 성공 및 `target/release/rtt.exe` 크기 기록
3. `pwsh -NoProfile -ExecutionPolicy Bypass -File scripts/check-imports.ps1 target/release/rtt.exe` exit 0 확인 (전체 DLL 목록 첨부)
4. `anti-defensive-build` §5 형식으로 `reports/W3-m3-wire-ui.md` 작성·커밋 후 `stackbite-room report --state completed --message-file <요약파일>` 전송.
