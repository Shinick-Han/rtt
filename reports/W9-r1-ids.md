# W9 Report — 개정 R1 (`rtt-runtime` 문장 ID 오프셋 및 게이트 종료 시 열림 문장 닫기)

## 1. 변경 요약

### 1.1 R1-2: `start_gated` 실행 간 `SentenceId` 오프셋 누적
- `crates/rtt-runtime/src/assembly.rs`의 `run_caption_gate_loop`에 실행 전체 수명 동안 유지되는 `max_emitted_id: Arc<AtomicU64>`를 도입했다.
- 새 `CaptionSource`를 시작할 때 `run_id_offset = max_emitted_id.load(Ordering::Acquire)`를 캡처해 `filtered_sink`에서 들어오는 `CaptionEvent::Sentence(update)`의 `update.id`를 `SentenceId(run_id_offset.saturating_add(update.id.0))`로 변환하고 `max_emitted_id.fetch_max(remapped_raw, Ordering::AcqRel)`로 갱신한다.
  - 같은 실행 내 동일 원시 id의 `Open → Closed`(또는 reopen) 이벤트는 같은 `run_id_offset`을 쓰므로 일관된 id로 매핑된다.
  - 문장을 0건 내보내고 종료한 실행을 거쳐도 이전 최대 id가 보존되므로 다음 실행에서 겹치지 않는다.
  - 기존 `AssembledRuntime::start`는 수정하지 않았다.

### 1.2 확인 항목: 자막을 끄는 순간 열려 있던 문장이 엔진에서 닫히는지 확인 및 수정
- **원인 확인 결과 (기존에는 닫히지 않음)**:
  1. `crates/rtt-captions/src/source.rs` (`LiveCaptionsSource::run`)는 `stop.is_stopped()`가 true가 되면 루프를 빠져나가 `backend.disconnect()`만 호출하며, 진행 중이던 `Phase::Open` 문장에 대해 `Phase::Closed`를 방출하지 않는다.
  2. `crates/rtt-pipeline/src/engine.rs` (`PipelineEngine`)는 `Phase::Closed`가 오지 않으면 해당 문장을 `Phase::Open` 상태로 유지한다. 특히 `WorkMode::Translate`에서 전사가 있는 세션을 재생(`following = true`, C-1)해 `captions=false`, `translation=true`가 된 경우, 열려 있던 문장이 `EntryState::Open` 또는 `EntryState::Translating`("번역 중", 중간 번역 진행 중/실패 시) 상태로 남고 기록(`history`)에도 저장되지 않으며 메모리 축출(`is_sentence_evictable`)도 되지 않았다. `RecordOnly`(`captions=false`, `translation=false`)로 전환한 경우에도 `enforce_translation_disabled`가 `EntryState::Open`으로만 되돌릴 뿐 닫지 않아 기록 저장·`Done` 확정이 이뤄지지 않았다.
- **적용한 수정 (`crates/rtt-runtime/src/assembly.rs`)**:
  - `ActiveCaptionSource`에 `open_sentences: Arc<Mutex<BTreeMap<SentenceId, SentenceUpdate>>>`를 두고, `filtered_sink`에서 `Phase::Open`은 삽입·갱신, `Phase::Closed`는 제거해 현재 열려 있는 문장 목록을 추적한다.
  - `GateAction::Stop`(런타임 게이트 꺼짐, 전체 종료 `global_stop`이 아닐 때)으로 소스 스레드가 join된 직후, `close_remaining_open_sentences`가 남아 있는 비공백 열림 문장들을 오름차순 `SentenceId` 순으로 `Phase::Closed`로 합성해 파이프라인 자막 싱크에 전달한다.
  - 결과:
    - `translation=true`인 채 자막만 꺼진 경우: 파이프라인이 해당 문장을 확정 번역해 `EntryState::Done`으로 마무리하고 `history`에 저장한다("번역 중" 고착 0건).
    - `translation=false`와 함께 자막이 꺼진 경우(`RecordOnly`): 파이프라인이 번역 요청 0건으로 `EntryState::Done`, `translation=None`으로 확정하고 `history`에 저장한다.
    - 전체 종료(`GateAction::Shutdown`) 시에는 새 LLM 요청을 띄우지 않도록 합성 닫기를 수행하지 않는다.

### 1.3 기존 테스트 파일 관련 기록
- 기존 워크스페이스 테스트(`rtt-pipeline/tests/{pipeline_tests,memory_and_late_partial_tests,reopen_tests,translation_switch_tests}.rs`, `rtt-runtime/tests/assembly_tests.rs` 등)는 **0줄 수정**으로 모두 통과한다.
- W9가 앞선 단계(`ac48c04`)에서 작성한 `crates/rtt-runtime/tests/gate_tests.rs`의 `g3_g4_g5_toggle_captions_recreates_source_stops_within_500ms_and_suppresses_errors`에서는 R1-2 이전 임시 우회로 2번째 실행의 가짜 소스가 raw ID `2`를 내보내고 `SentenceId(2)`를 기대하고 있었는데, R1-2 오프셋(`1 + 2 = 3`) 적용과 충돌하므로 가짜 소스가 실제 `LiveCaptionsSource`처럼 매 실행 raw ID `1`부터 내보내도록 1줄(`id as u64` → `1`)만 맞췄다(`SentenceId(1)`/`SentenceId(2)` 단언 무변경). R1 신규 테스트는 별도 파일 `crates/rtt-runtime/tests/r1_gate_ids_tests.rs`에 작성했다.

## 2. 규칙 ↔ 테스트 표

| 규칙 / 확인 항목 | 테스트 이름 | 위치 | 결과 |
|---|---|---|---|
| R1-2 (실행 1 id 1..3 → 껐다 켠 실행 2 id 1..2가 엔진에 4..5로 진입, 빈 실행 후 실행 4는 6) | `r1_2_gated_source_restarts_offset_sentence_ids_monotonically` | `crates/rtt-runtime/tests/r1_gate_ids_tests.rs` | 통과 |
| R1 확인 항목 (자막 꺼짐 + 번역 켜짐: 열려 있던 문장이 닫혀 `Done` 확정·`history` 저장, "번역 중" 미잔류) | `r1_2_open_sentence_closes_and_completes_when_captions_turn_off_with_translation_on` | `crates/rtt-runtime/tests/r1_gate_ids_tests.rs` | 통과 |
| R1 확인 항목 (자막 꺼짐 + 번역 꺼짐 `RecordOnly`: 열려 있던 문장이 요청 0건으로 `Done`/`None` 확정·`history` 저장) | `r1_2_open_sentence_closes_as_done_none_when_captions_and_translation_both_turn_off` | `crates/rtt-runtime/tests/r1_gate_ids_tests.rs` | 통과 |
| 기존 G-3 ~ G-6 회귀 | `gate_tests` (4), `gate::tests` (1), `assembly_tests` (3) | `crates/rtt-runtime/` | 통과 (8/8) |

## 3. `scripts/check.ps1` 실행 결과

- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w9\target`
- 실행 명령: `pwsh -NoProfile -File scripts\check.ps1`
  - `cargo fmt --check`: 통과
  - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0건)
  - `cargo test --workspace`: **ALL CHECKS PASSED** (종료 코드 0)
    - `rtt-runtime`: 25 passed / 0 failed (단위 15 + `assembly_tests` 3 + `gate_tests` 4 + `r1_gate_ids_tests` 3)
    - `rtt-pipeline`: 42 passed / 0 failed (기존 36 무수정 + `translation_switch_tests` 6)
    - 워크스페이스 전체: **245 passed / 0 failed / 5 ignored** (기존 live/device/network 테스트)
- 비-테스트 코드 감사: `crates/rtt-runtime/src/assembly.rs`, `crates/rtt-runtime/src/gate.rs` 비-테스트 코드에 `unwrap`/`expect`/`panic!`/`unsafe` **0건**.
- 실제 OpenAI API 호출: **0회**. 실행 중인 `rtt.exe`, `rtt-tui.exe`, `LiveCaptions.exe` 미접촉.

## 4. 추가한 의존성과 근거

- 신규 외부·내부 의존성 추가: **없음** (`Cargo.toml`, `Cargo.lock` 무변경).

## 5. 미검증 항목

- **미검증**: 실제 Windows `LiveCaptions.exe`를 띄워 자막 게이트 on/off 시나리오를 실기기에서 확인하는 항목 (계획서 6장에 따라 오케스트레이터 실기기 검증 단계에 위임).
