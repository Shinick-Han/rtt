# W9 Report — ONBOARD-M1 (자격 증명·라이브 캡션 첫 설정·엔진)

## 1. 구현 요약

- **기준 커밋**: `7494049` (`main` 병합: M0 `bb5426d` + C-CCR `ApiKey::expose` `7494049`)
- **소유 경로 변경**:
  - `crates/rtt-runtime`:
    - `src/credential.rs`: Windows 자격 증명 관리자(`CRED_TYPE_GENERIC`, target `"RTT/api-key"`, `UserName` = `Provider::code()`, `CredentialBlob` = 키 UTF-8 바이트, `CRED_PERSIST_LOCAL_MACHINE`) 구현 (`I-1`, `I-3`). `CredFree` RAII 가드 적용, `CredWriteW` 직후 로컬 키 버퍼 0 채움, 오류 문구에 키 값 미포함.
    - `src/startup.rs`, `src/assembly.rs`: `OPENAI_API_KEY` 고정 문구·로그를 공급자 중립 문구(`"API 키가 없습니다. 설정 탭에서 키를 넣으면 번역과 답변 추천을 씁니다. 지금은 받아 적기만 합니다."`)로 통일 (`I-2`, `E-2`). M0 배선(3.4) 유지.
    - `tests/assembly_tests.rs`: 기존 누락 키 notice 검증 문자열을 공급자 중립 문구로 갱신 (`E-2`).
  - `crates/rtt-captions`:
    - `src/first_run.rs`, `src/locale_reg.rs`, `src/uia.rs`, `src/lib.rs`:
      - `live_captions_availability()` (`L-1`): `%SystemRoot%\System32\LiveCaptions.exe` 존재 여부, `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\CurrentBuildNumber` (`>= 22621`), `HKCU\Software\Microsoft\LiveCaptions\UI\HasUserConsented` (`REG_DWORD == 1`) 순으로 `Missing` / `NeedsConsent` / `Ready` 판별.
      - `ConsentHelper` (`L-2`~`L-4`): 라이브 캡션 미실행 시에만 숨김·오프스크린 없이 가시 실행, 이미 실행 중이면 띄우지 않고 관찰만 수행. `poll()`에서 프로세스/창 종료(`Closed`) → 동의 미완료(`WaitingForUser`) → 동의 완료 후 UIA 자막/준비 요소 탐색(`UiaCaptionReader::has_caption_or_ready_element` 재사용, `Preparing` / `Ready`) 전이. 버튼 클릭·마이크·언어 등록부 미접촉(`L-3`). `finish()`(및 조기 drop 안전 가드)는 직접 띄운 경우에만 종료(`L-4`).
      - `LIVE_CAPTIONS_MISSING_NOTICE` 상수 제공(`L-5`, 실제 녹음만 모드 전환·`tui.json` 미저장은 W6 `rtt-tui` 첫 실행 단계에서 처리).
  - `crates/rtt-pipeline`:
    - `src/engine.rs`, `src/runtime.rs`, `src/lib.rs`:
      - `PipelineEngine`이 `Arc<dyn LlmAvailability>`를 보유하고 번역(닫힌/중간)·답변 요청 생성 직전마다 `llm_available.available()`을 동적 조회(`E-1`).
      - `false`일 때 요청을 보내지 않고 notice를 한 번만 출력하며, `false -> true` 전환 시 지난 문장을 재번역하지 않고 다음 문장부터 번역·답변 재개(`E-1`).
      - 누락 키 notice(`MISSING_KEY_NOTICE`)와 답변 실패 문구(`MISSING_KEY_REPLY_MESSAGE = "API 키가 없습니다."`)를 공급자 중립으로 변경(`I-2`, `E-2`).
    - `tests/llm_availability_tests.rs`: `E-T1`, `E-T2` 통합 테스트 추가.
- **계약 변경(C-CCR)**: `CredentialKeyStore::save`가 `StoredKey.key: ApiKey`의 UTF-8 바이트를 Windows 자격 증명 관리자에 기록할 수 있도록 `question` 보고 후 오케스트레이터 승인으로 `main`(`7494049`)에 `ApiKey::expose(&self) -> &str`가 추가되었고 `git merge main`으로 반영함(`crates/rtt-llm` 직접 수정 없음).

---

## 2. 규칙 ↔ 테스트 표

| 규칙 | 구현 위치 | 테스트 | 결과 |
|---|---|---|---|
| I-1 | `crates/rtt-runtime/src/credential.rs` (`CredentialKeyStore`, `CRED_TYPE_GENERIC`, `"RTT/api-key"`, `CRED_PERSIST_LOCAL_MACHINE`) | `rtt_runtime::credential::tests::i_t1_credential_roundtrip_save_load_delete` (`#[ignore]`, I-T1) | 통과 (단독 1회 실행, 0.04s, `RTT/test-<pid>-<nanos>` 저장→읽기→덮어쓰기→삭제→부재 확인 및 정리 완료) |
| I-2 | `crates/rtt-runtime/src/assembly.rs`, `src/startup.rs`, `crates/rtt-pipeline/src/engine.rs` | `rtt_runtime::assembly::tests::prepare_assembly_loads_config_and_reports_key_presence`, `rtt_runtime` `full_assembly_missing_key_emits_notice_and_keeps_recording_captions`, `e_t2_missing_key_notices_and_reply_failures_are_provider_neutral` | 통과 |
| I-3 | `crates/rtt-runtime/src/credential.rs` (`#[ignore]`, `RTT/test-<nonce>`, `DeleteOnDrop`) | `i_t1_credential_roundtrip_save_load_delete` (`cargo test --workspace`에서는 ignored, 단독 실행 통과) | 통과 |
| L-1 | `crates/rtt-captions/src/first_run.rs` (`live_captions_availability`, `Win32AvailabilityProbe`) | `rtt_captions::first_run::tests::l_t1_live_captions_availability_covers_missing_needs_consent_and_ready` (L-T1), `l_1_current_machine_registry_read_only_check_returns_ready` | 통과 (가짜 조합 3값 전부 + 이 PC 읽기 전용 확인 `Ready`) |
| L-2, L-3, L-4 | `crates/rtt-captions/src/first_run.rs` (`ConsentHelper`), `src/uia.rs` (`has_caption_or_ready_element`) | `rtt_captions::first_run::tests::l_t2_consent_helper_launches_transitions_and_closes_only_when_launched_by_us`, `l_t2_consent_helper_reports_closed_when_process_or_window_disappears` (L-T2) | 통과 (가짜 백엔드); 실제 창 실행은 미검증(P-O1) |
| L-5 | `crates/rtt-captions/src/first_run.rs` (`LIVE_CAPTIONS_MISSING_NOTICE`) | 문구 상수 재수출 및 컴파일 확인 (TUI 녹음만 분기는 W6 T-1 소관) | 상수 정의 완료 / TUI 분기는 W6 범위 |
| E-1 | `crates/rtt-pipeline/src/engine.rs`, `src/runtime.rs` (`with_llm_available`, `sync_llm_availability`) | `rtt_pipeline::llm_availability_tests::e_t1_starts_without_key_then_translates_only_subsequent_sentences_when_available` (E-T1), 기존 `p11_missing_key_skips_llm_calls_and_continues_caption_recording` | 통과 |
| E-2 | `crates/rtt-pipeline/src/engine.rs`, `crates/rtt-runtime/src/startup.rs`, `src/assembly.rs` | `rtt_pipeline::llm_availability_tests::e_t2_missing_key_notices_and_reply_failures_are_provider_neutral` (E-T2), `rtt_runtime` `full_assembly_missing_key_emits_notice_and_keeps_recording_captions` | 통과 |

### 문자열 변경으로 수정한 기존 테스트
- `crates/rtt-runtime/tests/assembly_tests.rs` (`full_assembly_missing_key_emits_notice_and_keeps_recording_captions`):
  - 변경 전: `ui.notices().iter().any(|n| n.contains("OPENAI_API_KEY"))`
  - 변경 후: `ui.notices().iter().any(|n| n == rtt_runtime::startup::MISSING_KEY_NOTICE)` 및 모든 notice에 `"OPENAI_API_KEY"` 미포함 검증 (`I-2`, `E-2`).

---

## 3. 새로 추가한 `unsafe` 블록 목록과 SAFETY 근거

`crates/rtt-pipeline`은 `#![forbid(unsafe_code)]`를 유지한다(0건).

### `crates/rtt-runtime/src/credential.rs` (I-1: 자격 증명 모듈에만 배치, 7건)
1. **L48 (`CredGuard::drop` → `CredFree`)**: 성공한 `CredReadW`가 할당한 비널 포인터 `self.0`를 `Drop`에서 단 한 번 해제하고 널로 초기화한다.
2. **L65 (`load_target` → `CredReadW`)**: 널 종료 UTF-16 버퍼 `target_w`와 유효한 스택 출력 포인터 `&mut cred_ptr`를 전달한다.
3. **L90 (`load_target` → `&*guard.0`)**: `CredReadW` 성공 및 비널 확인 직후이며 `guard`가 함수 스코프 동안 버퍼 수명을 보장한다.
4. **L99 (`load_target` → `cred.UserName.to_string()`)**: `cred.UserName` 비널 확인 후 `guard`가 소유한 `CREDENTIALW` 내부의 널 종료 UTF-16 문자열을 읽는다.
5. **L113 (`load_target` → `slice::from_raw_parts`)**: `cred.CredentialBlob` 비널 및 `CredentialBlobSize > 0` 확인 후 `CredReadW`가 할당한 정확한 바이트 길이만큼 불변 슬라이스로 읽는다.
6. **L143 (`save_target` → `CredWriteW`)**: `CredWriteW` 호출 동안 널 종료 UTF-16 버퍼(`target_w`, `user_w`)와 길이 `blob_len`의 바이트 버퍼(`blob`)가 모두 살아 있으며, 호출 직후 `blob.fill(0)`으로 메모리를 지운다.
7. **L153 (`delete_target` → `CredDeleteW`)**: 유효한 널 종료 UTF-16 버퍼 `target_w`를 전달한다.

### `crates/rtt-captions/src/first_run.rs` (L-1~L-4, 6건)
1. **L112 (`read_current_build_number` → `RegOpenKeyExW`)**: 정적 널 종료 UTF-16 경로(`SOFTWARE\Microsoft\Windows NT\CurrentVersion`)를 `HKEY_LOCAL_MACHINE`에서 `KEY_READ`로 읽기 전용 열기한다.
2. **L127 (`read_current_build_number` → `RegCloseKey`)**: 직전 `RegOpenKeyExW`로 연 핸들 `hkey`를 단 한 번 닫는다.
3. **L143 (`read_has_user_consented` → `RegOpenKeyExW`)**: 정적 널 종료 UTF-16 경로(`Software\Microsoft\LiveCaptions\UI`)를 `HKEY_CURRENT_USER`에서 `KEY_READ`로 읽기 전용 열기한다.
4. **L161 (`read_has_user_consented` → `RegCloseKey`)**: 직전 `RegOpenKeyExW`로 연 핸들 `hkey`를 단 한 번 닫는다.
5. **L252 (`Win32ConsentBackend::close_launched` → `PostMessageW`)**: 이 helper가 직접 실행한 `LiveCaptionsDesktopWindow` 최상위 핸들 `hwnd`에 `WM_CLOSE`를 게시한다.
6. **L258 (`Win32ConsentBackend::close_launched` → `IsWindow`)**: `IsWindow`는 부작용 없이 `HWND` 유효성만 검사한다.

### `crates/rtt-captions/src/locale_reg.rs` (L-1 보조, 1건)
1. **L300 (`query_reg_dword` → `RegQueryValueExW`)**: 열린 레지스트리 핸들 `hkey`에서 4바이트 스택 변수 `value: u32`와 초기화된 길이 `data_len = 4`로 `REG_DWORD`를 읽는다.

---

## 4. 실제로 돌린 검증과 결과

- **빌드 출력 경로**: `C:\Users\user\source\RTT\.worktrees\w9\target`
- **Rust 테스트 수 변화**: M0(`418 passed, 0 failed, 10 ignored`, 총 428) → M1(**`424 passed, 0 failed, 11 ignored`**, 총 435, 순증 +7: 일반 +6, `#[ignore]` +1).
- 실행한 명령:
  1. `cargo fmt` → exit 0
  2. `.\scripts\check.ps1`:
     - `cargo fmt --check` → **통과**
     - `cargo clippy --workspace --all-targets -- -D warnings` → **통과** (경고 0)
     - `cargo test --workspace` → **통과** (`424 passed, 0 failed, 11 ignored`)
     - `node scripts/sync-version.mjs --check` → 실패(exit 1): 본 worktree의 Git 체크아웃에서 `package.json` 및 `npm\rtt-win32-x64\package.json`이 CRLF(`\r\n`)로 체크아웃되었으나 `scripts/sync-version.mjs`가 `\n`과 바이트 완전 일치를 비교하기 때문. 두 파일과 스크립트 모두 W7 소유 경로이므로 수정하지 않고 보고함.
  3. `cargo test -p rtt-runtime --lib i_t1_credential_roundtrip_save_load_delete -- --ignored --nocapture` → **통과** (`1 passed, 0 failed`, `0.04s`, 임시 자격 증명 `RTT/test-<pid>-<nanos>` 저장/읽기/덮어쓰기/삭제 후 부재 확인 및 정리 완료).
- 금지 사항 준수 확인: 실제 API 키 출력·기록·커밋 0건, 실제 `RTT/api-key` 미접촉, 라이브 캡션/창/소리 실행 0건, 사용자 PATH/`%APPDATA%\npm`/`%LOCALAPPDATA%\RTT` 쓰기 0건, 레지스트리 쓰기 0건(읽기 전용 확인만 수행), `push` 0건.

---

## 5. 미검증 항목

- **미검증(P-O1)**: `ConsentHelper`의 실제 `LiveCaptions.exe` 가시 실행, 최초 동의 대기(`WaitingForUser` → `Preparing` → `Ready`), 및 `finish()` 실제 창 닫기 동작 (규칙상 실제 창을 띄우지 않고 가짜 백엔드 단위 테스트 L-T2로만 검증함; 신규 Windows 계정/다른 PC에서 P-O1로 검증 예정).
- **미검증**: Windows 11 22H2 미만(`CurrentBuildNumber < 22621`) 또는 `LiveCaptions.exe` 부재 환경에서의 실제 `live_captions_availability() == Missing` 반환 (가짜 프로브 단위 테스트 L-T1로만 검증).
- **미검증**: W6(`rtt-tui`)의 첫 실행 화면(`Missing` 녹음만 모드 분기, `ConsentHelper` 연동) 및 W7(`rtt-session::SettingsController`)의 실제 `CredentialKeyStore`·`LlmSwitch` 결합 동작 (M2 병합 후 통합 검증 대상).
