# W9 작업 보고서 — 언어 선택 (LANG) M1: 자막·게이트·엔진·P-L1

- 작업자: W9 (`rtt/w9-lang`)
- 작업 폴더: `C:\Users\user\source\RTT\.worktrees\w9`
- 이어받은 WIP 커밋: `5ac8ee8` (이후 `main` W7 M1 병합 커밋 `3a35344` 위에서 마무리)
- 계약 버전 확인: `CONTRACT_VERSION = 4`, `SESSION_CONTRACT_VERSION = 3`
- 빌드 출력 경로:
  - 워크스페이스: `C:\Users\user\source\RTT\.worktrees\w9\target`
  - 독립 프로브: `C:\Users\user\source\RTT\.worktrees\w9\probes\lc-lang\target`

## 1. 변경 요약

소유 범위(`crates/rtt-captions`, `crates/rtt-pipeline`, `crates/rtt-runtime`, `crates/rtt-store`, `probes/lc-lang/`, `reports/W9-lang.md`) 안에서 `docs/lang-plan.md` 4.4(C-L1~C-L8), 4.5(G-L1, E-L1~E-L6), 4.6(P-L1 도구), 5장 필수 테스트(C-T1~C-T7, G-T1, E-T1~E-T7, P-T1) 및 추가 과제(`c_rt_2` flaky 테스트 수정)를 완료했습니다. 3장 계약과 M0 배선(3.4)은 변경하지 않았습니다.

### 변경 파일
- `crates/rtt-captions/Cargo.toml`: `windows` 크레이트 기능에 `Win32_System_Registry`, `Win32_Security` 추가(독립 빌드 시 `RegCreateKeyExW` 컴파일 보장).
- `crates/rtt-captions/src/locale_reg.rs` (신규):
  - **C-L1**: `current_caption_locale()` / `current_caption_locale_with()` — `HKCU\Software\Microsoft\LiveCaptions\UI\CaptionLanguage` (`REG_SZ`) 읽기, 누락·미지 값은 로그 후 `None`.
  - **C-L2**: `installed_caption_locales()` / `installed_caption_locales_with()` — `AppModel\Repository\Packages` 하위 `MicrosoftWindows.Speech.<tag>.1_` 열거, `CaptionLocale::ALL` 순서 정렬, 현재 값 보완 및 실패 시 폴백.
  - **C-L3**: `CaptionRegistry` trait과 `Win32CaptionRegistry` 구현 분리; 단위 테스트 C-T1·C-T2는 가짜 레지스트리만 사용.
- `crates/rtt-captions/src/source.rs`:
  - **C-L4~C-L7**: `LocaleSwitchSync` 구현 및 `LiveCaptionsSource` 연동. 연결 시 `Set(현재 등록부 값)` 보고, RTT가 띄운 인스턴스는 `Applying{to}` → 닫기(`disconnect`) → 등록부 쓰기 → 기존 재연결/숨김(Offscreen + P1b) 경로로 재시작 → 등록부 확인 후 `Set(to)` (쓰기 실패·10초 초과 시 `Failed`). 사용자가 띄운 인스턴스는 닫지 않고 등록부만 쓰고 `NeedsRestart{to}`. 재시작 후 `MicOptionSync::on_connected`로 마이크 옵션 재적용(C-L6), `Segmenter::reset_for_reconnect`로 이전 줄 재발행 억제(C-L7). 단위 테스트 C-T3~C-T6 추가.
- `crates/rtt-captions/src/segmenter.rs`: 재연결/언어 전환 직후 `awaiting_first_after_connect` 플래그를 초기화해 `baseline_settle_timeout` 이후에 도착한 대기 안내 문구도 시작 기준(baseline)에 흡수되도록 보강(C-L7).
- `crates/rtt-captions/src/uia.rs`: `UiaCaptionReader::read_ready_guidance(hwnd)` 추가(`ReadyToCaptionTextBlock` 안내 문구만 안전하게 읽기, P-L1용).
- `crates/rtt-captions/src/lib.rs`: `locale_reg` 모듈 및 공개 심볼 re-export.
- `crates/rtt-runtime/Cargo.toml`: `windows` 크레이트 기능에 `Win32_System_Registry` 추가.
- `crates/rtt-runtime/src/gate.rs` & `crates/rtt-runtime/src/assembly.rs`:
  - **G-L1**: `GateLanguageView` 구현 — 자막 상태가 `CaptionLocaleState::Set(loc)`일 때만 `heard = Some(loc.lang())`, 그 외에는 `None`; `target = target_language()`. 단위 테스트 G-T1 추가.
  - **C-L8 / C-L3**: `CaptionLocaleStore` trait 뒤에 오프라인 등록부 쓰기 구현. 자막이 꺼져 있고 소스 스레드가 없을 때 `request_caption_locale`이 즉시 등록부에 쓰고 `Set(to)` 반영; 정지 대기 중 요청은 `pending_offline_locale`에 보관해 `GateAction::Stop` 직후 적용하며 기존 `NeedsRestart`/`Failed` 상태는 덮어쓰지 않음. 단위 테스트 C-T7 추가.
- `crates/rtt-pipeline/src/engine.rs`:
  - **E-L1**: 문장 끝/중간 번역 요청(`source`, `target`)과 답변 요청(`conversation`, `gloss`) 생성 시점에 `languages.current()` 조회; 기존 번역은 재번역하지 않음.
  - **E-L2**: `same_language()`이면 중간·종결 번역 요청을 생성하지 않고 번역 꺼짐 경로처럼 `EntryState::Done`, `translation: None`으로 완료 및 기록 저장.
  - **E-L3**: `CompletedContext`에 `(source_lang, target_lang)`을 저장해 동일 언어 쌍만 번역 문맥으로 첨부.
  - **E-L4**: `SentenceState.lang`을 문장 최초 등장 시 `langs.heard`로 고정(이후 변경 불가).
  - **E-L5**: `langs.heard.is_some_and(Lang::dense)`이면 중간 번역 최소 글자 수를 `partial_min_chars.div_ceil(2)`로 적용.
  - **E-L6**: `persist_closed_sentence`에서 `store.append_history_with_meta(..., lang)` 호출.
- `crates/rtt-pipeline/tests/language_tests.rs` (신규): 통합 테스트 E-T1~E-T7 추가.
- `crates/rtt-pipeline/tests/pipeline_tests.rs`: flaky 테스트 `c_rt_2_spawn_pipeline_stops_within_500ms_on_stop_token` 수정(아래 4절 참조).
- `crates/rtt-store/src/history.rs`, `crates/rtt-store/src/lib.rs`, `crates/rtt-store/tests/speaker_history_tests.rs`:
  - **E-L6**: `HistoryRecord.lang: Option<Lang>` (`#[serde(default, skip_serializing_if = "Option::is_none")]`), `DataStore::append_history_with_meta`, `load_recent_history`의 `lang` 복원 및 구형 JSONL 호환 단위 테스트 E-T7 추가.
- `probes/lc-lang/` (신규): P-L1 사전 시험 도구(`Cargo.toml`, `Cargo.lock`, `src/main.rs`, `src/probe.rs`, `src/win32.rs`) 및 `P-T1` 단위 테스트 구현.

## 2. 규칙 ↔ 테스트 표

| 규칙 | 구현 위치 | 테스트 ID | 테스트 함수 | 결과 |
| --- | --- | --- | --- | --- |
| C-L1 현재 등록부 읽기 | `crates/rtt-captions/src/locale_reg.rs` (`current_caption_locale_with`) | C-T1 | `rtt_captions::locale_reg::tests::c_t1_reads_caption_locale_and_returns_none_for_unknown_or_missing` | 통과 |
| C-L2 설치 언어팩 목록 | `crates/rtt-captions/src/locale_reg.rs` (`installed_caption_locales_with`) | C-T2 | `rtt_captions::locale_reg::tests::c_t2_discovers_installed_speech_packages_in_all_order_and_includes_current` | 통과 |
| C-L3 등록부 trait 분리 | `locale_reg::CaptionRegistry`, `gate::CaptionLocaleStore` | C-T1~C-T7 | 전 단위 테스트 가짜 구현만 사용(실제 등록부 미기록) | 통과 |
| C-L4 RTT 실행 중 언어 전환 순서 + C-L5 기존 숨김 + C-L6 마이크 재적용 | `crates/rtt-captions/src/source.rs` (`LocaleSwitchSync`, `LiveCaptionsSource::run`) | C-T3 | `rtt_captions::source::tests::c_t3_rtt_launched_switch_follows_applying_close_write_relaunch_set_and_reapplies_mic` | 통과 |
| C-L4 사용자 실행 중 전환 (`NeedsRestart`, 미종료) | `crates/rtt-captions/src/source.rs` (`LocaleSwitchSync::on_poll`) | C-T4 | `rtt_captions::source::tests::c_t4_user_launched_switch_writes_registry_and_sets_needs_restart_without_closing` | 통과 |
| C-L4 쓰기 실패·10초 초과 → `Failed` | `crates/rtt-captions/src/source.rs` (`LocaleSwitchSync`) | C-T5 | `rtt_captions::source::tests::c_t5_write_failure_and_timeout_transition_to_failed` | 통과 |
| C-L7 재시작 후 이전 줄 재발행 억제 | `crates/rtt-captions/src/source.rs`, `segmenter.rs` (`reset_for_reconnect`) | C-T6 | `rtt_captions::source::tests::c_t6_restart_baseline_suppresses_leftover_line_after_locale_switch` | 통과 |
| C-L8 자막 꺼짐 시 등록부 쓰기·즉시 `Set` | `crates/rtt-runtime/src/gate.rs`, `assembly.rs` | C-T7 | `rtt_runtime::gate::tests::c_t7_offline_caption_locale_request_writes_registry_and_sets_state` | 통과 |
| G-L1 `language_view()` | `crates/rtt-runtime/src/gate.rs` (`GateLanguageView`) | G-T1 | `rtt_runtime::gate::tests::g_t1_language_view_returns_heard_only_when_set_and_tracks_target` | 통과 |
| E-L1 요청 시점 언어 조회·비재번역 | `crates/rtt-pipeline/src/engine.rs` | E-T1 | `language_tests::e_t1_language_change_between_sentences_applies_only_to_second_request` | 통과 |
| E-L2 같은 언어 번역 생략 | `crates/rtt-pipeline/src/engine.rs` | E-T2 | `language_tests::e_t2_same_language_skips_partial_and_closed_translation_and_completes_with_none` | 통과 |
| E-L3 문맥 쌍 언어 필터 | `crates/rtt-pipeline/src/engine.rs` (`build_closed_context`) | E-T3 | `language_tests::e_t3_closed_context_filters_to_matching_source_and_target_pairs` | 통과 |
| E-L1 답변 요청 `conversation`·`gloss` | `crates/rtt-pipeline/src/engine.rs` (`on_request_reply`) | E-T4 | `language_tests::e_t4_reply_request_uses_current_heard_and_target_languages` | 통과 |
| E-L4 `LogEntry.lang` 초기값 고정 | `crates/rtt-pipeline/src/engine.rs` (`SentenceState.lang`) | E-T5 | `language_tests::e_t5_log_entry_lang_stays_at_initial_heard_value` | 통과 |
| E-L5 dense 중간 번역 최소 글자 수 | `crates/rtt-pipeline/src/engine.rs` (`maybe_dispatch_partial`) | E-T6 | `language_tests::e_t6_dense_heard_language_uses_ceil_half_partial_min_chars` | 통과 |
| E-L6 일일 JSONL `lang` 저장·구형 읽기 | `crates/rtt-store/src/history.rs`, `lib.rs`, `engine.rs` | E-T7 | `language_tests::e_t7_history_persists_lang_and_reads_legacy_lines_without_lang`, `speaker_history_tests::e_t7_store_roundtrips_lang_and_reads_legacy_lines_without_lang` | 통과 |
| P-L1 사전 시험 도구 (`--dry`) | `probes/lc-lang/src/probe.rs`, `win32.rs`, `main.rs` | P-T1 | `lc_lang::probe::tests::p_t1_dry_run_completes_all_checks_writes_valid_jsonl_and_restores_registry` + CLI `--dry` 실행 | 통과 |

## 3. P-L1 사전 시험 도구 (`probes/lc-lang`) 안내

- **실제 PC 실행 명령 한 줄 (사용자 허락 후 오케스트레이터 실행용, 사전에 실행 중인 `LiveCaptions.exe`가 없을 때 실행)**:
  ```powershell
  cargo run --release --manifest-path probes/lc-lang/Cargo.toml
  ```
- **가짜 모드(`--dry`) 실행 명령 (W9 검증용)**:
  ```powershell
  cargo run --manifest-path probes/lc-lang/Cargo.toml -- --dry
  ```
- **원래 등록부 값 복구 방식 (실패·중단 포함)**:
  1. 시작 직후 `HKCU\Software\Microsoft\LiveCaptions\UI\CaptionLanguage`의 원래 값(`Some(tag)` 또는 `None`)을 읽고, 실모드에서는 첫 쓰기 전에 OS 임시 폴더 `%TEMP%\rtt-lc-lang-backup.txt`에 백업(`reg_sz:<tag>` 또는 `absent`)을 남깁니다.
  2. `RestoreGuard`의 `Drop`이 정상 완료·오류 반환·패닉 해제 시 프로브가 띄운 `LiveCaptions.exe`를 먼저 닫아(`WM_CLOSE` + 종료 대기) 종료 시 등록부 덮어쓰기를 방지한 뒤, 원래 값으로 복구(원래 없었으면 `RegDeleteValueW`로 삭제)하고 확인 후 백업 파일을 지웁니다.
  3. 실모드에서 Win32 `SetConsoleCtrlHandler`를 등록해 `CTRL_C_EVENT`, `CTRL_BREAK_EVENT`, `CTRL_CLOSE_EVENT`, `CTRL_LOGOFF_EVENT`, `CTRL_SHUTDOWN_EVENT` 수신 시 `StopToken`으로 즉시 중단시키고, 콘솔 강제 닫기/종료 또는 두 번째 Ctrl+C에서는 핸들러 안에서 동기적으로 프로브 창 닫기 + 원래 등록부 복구까지 바로 수행합니다.
  4. 강제 프로세스 종료 등으로 백업 파일이 남은 경우 `cargo run --manifest-path probes/lc-lang/Cargo.toml -- --restore-backup`으로 복구할 수 있습니다.
  5. 실행 전 `LiveCaptionsDesktopWindow`가 이미 떠 있으면 사용자가 실행 중인 인스턴스로 간주하고 아무 것도 수정하지 않은 채 즉시 종료합니다.
- **기록 파일 위치와 형식**:
  - 기본 위치: OS 임시 폴더 `%TEMP%\rtt-p-l1-<dry|live>-<epoch_ms>-<pid>.jsonl` (`--out <경로>`로 변경 가능).
  - 형식: UTF-8 JSONL, 각 줄이 `type`과 `ts_ms`를 가진 JSON 객체:
    - `meta`: 실행 모드, 대상(`["en-US","ko-KR"]`), 초기 등록부 값, 라운드 수
    - `check1_cold_start`: `ko-KR` 기록 후 냉기동 안내 문구·일치 여부·소요 시간(ms)·통과 여부
    - `check2_live_edit`: 실행 중 `en-US` 기록 후 5초 대기 결과(`changed_while_running`), 종료 후 등록부 값(`persisted_after_close`)
    - `check3_round` (5회): 닫기→쓰기→띄우기→안내 문구 소요 시간(ms), 일치 여부, 등록부 재확인 값
    - `window_sample`: 각 구간(숨김 후, 대기 중, 재시작, 마이크 토글 중 25ms 병렬 샘플링)의 창 좌표(`left,top,right,bottom`), `visible`, `iconic`, `onscreen`
    - `check5_mic_reapply`: 전환 전 마이크 켜짐, 전환 직후 상태, 재적용 후 상태, 통과 여부
    - `restore`: 원래 값, 복구 후 재확인 값, 복구 성공 여부
    - `summary`: 1·3(중앙값 ≤ 5000ms)·4(`onscreen == 0`)·5 항목별 및 종합 `overall_passed`
  - 개인정보 보호: `ReadyToCaptionTextBlock` 또는 알려진 대기 안내 문구(`is_idle_guidance_text`)만 기록하며, 그 외 자막 글자는 기록하지 않습니다. 소리를 재생하지 않습니다.

## 4. 추가 작업: `c_rt_2` flaky 테스트 수정

- 대상: `crates/rtt-pipeline/tests/pipeline_tests.rs`의 `c_rt_2_spawn_pipeline_stops_within_500ms_on_stop_token`
- 원인: 문장을 보낸 뒤 고정 `30ms` sleep 후 `join()`을 호출해, 전체 테스트 부하 시 번역 완료 전에 종료되어 비용이 기록되지 않고 `usage.json`이 생성되지 않는 간헐적 실패 발생.
- 수정: 고정 `30ms` sleep 대신 `RecordingUiSink`에서 `SentenceId(1)`이 `EntryState::Done` 및 `translation.is_some()`에 도달할 때까지 5ms 간격으로 최대 2초까지 대기한 뒤 `handle.join()`을 호출하도록 테스트만 수정. 500ms 이내 정지 검사와 `usage.json` 존재/내용 검사는 그대로 유지.

## 5. 실행한 명령과 결과

1. `cargo fmt && cargo fmt --manifest-path probes/lc-lang/Cargo.toml` — 통과
2. `.\scripts\check.ps1`
   - `cargo fmt --check`: 통과
   - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
   - `cargo test --workspace`: **398 passed, 0 failed, 10 ignored** (`ALL CHECKS PASSED`)
3. `cargo fmt --manifest-path probes/lc-lang/Cargo.toml --check` — 통과
4. `cargo clippy --manifest-path probes/lc-lang/Cargo.toml --all-targets -- -D warnings` — 통과 (경고 0)
5. `cargo test --manifest-path probes/lc-lang/Cargo.toml` — **5 passed, 0 failed, 0 ignored** (P-T1 포함)
6. `cargo run --manifest-path probes/lc-lang/Cargo.toml -- --dry --out %TEMP%\rtt-p-l1-verify-dry.jsonl` (확인 후 임시 파일 삭제)
   - 출력: `mode=dry overall=PASS check1=true check2_live_changed=false check2_persisted_after_close=false check3_median_ms=1740 (limit<=5000) check3=true check4_onscreen=0 check4=true check5=true restored=true`
   - JSONL 24줄 직렬화·역직렬화 형식 확인 완료.
7. 실제 OpenAI 호출: **0회**. 실제 등록부 쓰기: **0회**.

## 6. 의존성 변화

- 워크스페이스 루트 `Cargo.toml`·`Cargo.lock`: 변경 없음.
- `crates/rtt-captions/Cargo.toml`: 기존 `windows` 의존성에 `Win32_System_Registry`, `Win32_Security` feature 추가.
- `crates/rtt-runtime/Cargo.toml`: 기존 `windows` 의존성에 `Win32_System_Registry` feature 추가.
- `probes/lc-lang/Cargo.toml`, `probes/lc-lang/Cargo.lock`: 독립 프로브 패키지 추가(외부 크레이트는 워크스페이스와 동일한 `serde`, `serde_json`, `windows 0.62.2`만 사용).

## 7. 미검증 항목

- **실제 Live Captions 창 및 실제 등록부 쓰기 (`P-L1` 실모드)**: 지시서상 W9는 `--dry`만 실행하고 실제 등록부 쓰기 및 Live Captions 창 실행을 금지하므로 미검증(M2에서 오케스트레이터가 사용자 허락 후 실모드 실행 예정).
- **실제 Windows 11 환경에서의 `CaptionLanguage` 재시작 반영 및 화면 밖 숨김 유지(Check 1~5 실측값)**: 미검증(가짜 백엔드로만 논리·순서·형식 검증).
- **W6(TUI F10 언어 패널·상태 줄·CLI)와의 통합 실행**: W6 병렬 브랜치 소관으로 M2 병합 후 통합 확인 대상.
- **실제 OpenAI API 연동**: 지시서상 W9는 0회 제한이므로 미검증(W7 M1 및 `FakeTranslator`/`FakeReplySuggester`로 계약 검증).
