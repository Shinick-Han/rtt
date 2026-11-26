# W2 작업 보고서 — EN: 영어 UI 전환 (엔진)

- 작업자: W2 (`rtt/w2-en`)
- 작업 폴더: `C:\Users\user\source\RTT\.worktrees\w2`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w2\target`
- 기준 커밋: `7271801` 시작, W2 구현 커밋 `fcb931b`, 이후 `main` (`a05c67f`, W3 `scripts/check-hangul.mjs`) 병합

## 1. 변경 요약

`docs/en-plan.md` 2장(W2 소유), 3장(T-1~T-10), 4장(용어표·고정 문장), 5.2(E-1~E-4)에 따라 엔진 계층 5개 크레이트의 모든 사용자 노출 알림·오류·설정 값 설명·전사 화자 머리말·주석 및 대응 테스트를 미국 영어로 전환했습니다.

- **E-1**: 5개 소유 크레이트의 알림·오류 문장을 T-1~T-8 및 4.1 용어표·4.2 고정 문장(바이트 단위 일치)으로 전환.
- **E-2**: `crates/rtt-runtime/src/startup.rs`의 `MISSING_KEY_NOTICE`가 `rtt_pipeline::MISSING_KEY_NOTICE`를 직접 참조하도록 통합(공개 상수 이름·타입 유지, O-4 준수).
- **E-3**: `crates/rtt-store/src/config.rs`의 9개 값 종류 설명을 명세 그대로 적용(`a string`, `a non-empty string`, `a boolean`, `an integer ≥ 0`, `a 32-bit integer ≥ 0`, `a number ≥ 0 or null`, `a JSON object`, `an object of per-model prices`, `a supported provider code`).
- **E-4 / B-2**: `config.json`, `tui.json`, `usage.json`, `history/*.jsonl`, 세션 `session.json`·`transcript.jsonl` 저장 형식 무변경. `transcript.txt` 내보내기 화자 머리말만 `Them: ` / `Me: ` / `Unknown: `로 전환(4.2).

### 바꾼 파일 목록 (20개, 모두 W2 소유 경로)

**소스 (13개)**
- `crates/rtt-session/src/config.rs`: `tui.json` 읽기·파싱·필드 오류 알림 4건 영문화
- `crates/rtt-session/src/controller.rs`: 녹음·재생·마이크·언어팩·세션 관리 알림/오류 44건 영문화(4.2 고정 문장 포함)
- `crates/rtt-session/src/settings.rs`: 공급자·API 키·모델 시험·설정 저장 오류 6건 영문화
- `crates/rtt-session/src/storage.rs`: 세션 폴더/손상 알림 2건 영문화 및 `format_transcript_txt` 화자 머리말(`Them: ` / `Me: ` / `Unknown: `) 전환
- `crates/rtt-session-core/src/lib.rs`: `#[cfg(test)]` 내 가짜 오류 문자열 `"권한 없음"` → `"permission denied"` (O-3)
- `crates/rtt-pipeline/src/engine.rs`: `NO_CAPTIONS_MESSAGE`, `MISSING_KEY_NOTICE`, `MISSING_KEY_REPLY_MESSAGE` (4.2) 및 기록·비용·화자 구분·시간당 상한 알림 5건 영문화
- `crates/rtt-store/src/config.rs`: `config.json` 읽기/파싱/루트/단가 알림 및 E-3 값 종류 설명 9종 영문화
- `crates/rtt-store/src/history.rs`: 기록 폴더/파일 읽기 및 손상 줄 건너뛰기 알림 3건 영문화
- `crates/rtt-store/src/usage.rs`: `usage.json` 읽기/손상/형식/잘못된 항목 알림 4건 영문화
- `crates/rtt-runtime/src/credential.rs`: Windows 자격 증명 읽기·저장·삭제·검증 오류 10건 영문화
- `crates/rtt-runtime/src/gate.rs`: `METER_UNAVAILABLE_REASON`·doc 주석 영문화, 오프라인 등록부 쓰기 실패 문장 4.2 고정 문장 적용, 단위 테스트 가짜 실패 사유 영문화
- `crates/rtt-runtime/src/panic_guard.rs`: 내부 오류 스레드 패닉 알림 영문화
- `crates/rtt-runtime/src/startup.rs`: `MISSING_KEY_NOTICE`를 `rtt_pipeline::MISSING_KEY_NOTICE`로 재사용(E-2)

**테스트 (7개)**
- `crates/rtt-session/tests/lang_tests.rs`: 미설치 음성 언어팩 오류 단언 영문화(`CaptionLocale::JaJp.label()` 유지, O-2)
- `crates/rtt-session/tests/mic_tests.rs`: 마이크 녹음/전사/재생 폴백/파트 분할 알림·오류 및 `transcript.txt` 화자 머리말(`Them: `, `Me: `, `Unknown: `) 단언 영문화(EN-T3, EN-T6)
- `crates/rtt-session/tests/session_tests.rs`: 녹음·재생 상호 배제 알림 단언 영문화 및 세션 이름 변경 테스트 데이터 영문화
- `crates/rtt-session/tests/settings_tests.rs`: 가짜 카탈로그/키 저장소 오류 및 `"Pass the model test first."` 단언 영문화
- `crates/rtt-pipeline/tests/llm_availability_tests.rs`: `MISSING_KEY_NOTICE` 문자열 단언 영문화
- `crates/rtt-pipeline/tests/speaker_attribution_tests.rs`: 가짜 장치 분리 오류 및 `"Speaker detection stopped:"` 단언 영문화
- `crates/rtt-runtime/tests/speaker_gate_tests.rs`: 가짜 장치 분리 오류 및 `"Speaker detection stopped: device disconnected"` 단언 영문화

## 2. 남긴 한글과 그 이유 (T-10 표시 목록)

- **코드 영역(비테스트 `src/**`) 남긴 한글**: **0건** (`T-10` 주석 `// hangul-ok` 필요 없음).
- **테스트 영역(`#[cfg(test)]` 및 `tests/**`) 남긴 한글**: B-6에 해당하는 한국어 번역 결과 예시, 한국어 자막 원문 예시, 구형 JSONL(`translation`) 호환 테스트 데이터만 유지(예: `crates/rtt-session/tests/mic_tests.rs`의 `"주말 어땠어?"`, `crates/rtt-session-core/src/lib.rs`의 구형 JSON `"translation":"안녕"`, `crates/rtt-store/tests/speaker_history_tests.rs`, `crates/rtt-pipeline/tests/*.rs`, `crates/rtt-runtime/src/runtime.rs`·`tests/*.rs`).

## 3. 지운 테스트와 이유

- **지운 테스트**: **0건**. 기존 테스트 447개 전부 유지(삭제·`#[ignore]` 전환 없음, EN-T3).

## 4. 용어표와 다르게 쓴 말

- `crates/rtt-session/src/controller.rs`: `"마이크 트랙을 열 수 없어 상대 소리만 재생합니다"` → `"Could not open mic track; playing system audio only."`
  - 이유: 4.1 용어표에서 `상대 → Them`은 "화자 표시와 미터" 용도로 지정되어 있으며, 재생 폴백 문맥에서는 실제 재생 대상(`CaptureSource::SystemOutput`, 주 트랙)을 자연스럽게 가리키기 위해 `system audio`를 사용.
- `crates/rtt-pipeline/src/engine.rs`: `"비용 파일 저장 실패: {err}"` → `"Could not save usage file: {err}"`
  - 이유: 실제 대상 파일명이 `usage.json`이므로 파일 성격에 맞춰 `usage file`로 표기.

## 5. 실행한 명령과 결과 (EN-T1, EN-T2, EN-T3, EN-T6)

1. **EN-T2** (`main` `a05c67f` 병합 후 실행):
   ```powershell
   node scripts/check-hangul.mjs crates/rtt-session crates/rtt-session-core crates/rtt-pipeline crates/rtt-store crates/rtt-runtime
   ```
   - 결과: `[check-hangul] no Hangul in 28 files` (종료 코드 `0`).
2. **EN-T1 / EN-T3 / EN-T6**:
   ```powershell
   pwsh -NoProfile -File scripts/check.ps1
   ```
   - `cargo fmt --check`: 통과
   - `cargo clippy --workspace --all-targets -- -D warnings`: 통과 (경고 0)
   - `cargo test --workspace`: **447 passed, 0 failed, 12 ignored**
     - EN-T6 구형 파일 호환 테스트(`k3_legacy_config_with_non_default_api_base_loads_as_custom_provider`, `e_t7_store_roundtrips_lang_and_reads_legacy_lines_without_lang`, `k2_transcript_line_reads_legacy_json_without_lang_and_roundtrips_with_lang`, `tui.json`·세션·전사 로드 테스트) 및 전사 화자 머리말 테스트(`ms11_scen09_transcript_txt_speaker_prefixes_and_byte_identical_without_speaker`) 모두 통과.
   - `node scripts/sync-version.mjs --check`: 통과 (`0.3.1`, 버전 상향은 3단계 W3 L-6 소관).
   - 최종 출력: `ALL CHECKS PASSED`.
3. 의존성 변경: 없음 (`Cargo.toml`·`Cargo.lock` 무변경). 실제 LLM 호출 0회, 창·소리 실행 0회, 자격 증명 관리자 쓰기 0회.

## 6. 미검증 항목

- **실제 Windows Credential Manager 읽기/쓰기 오류 경로** (`credential.rs`의 `i_t1_credential_roundtrip_save_load_delete`는 `#[ignore]`이며 지시서상 `RTT/api-key` 및 자격 증명 관리자 쓰기 금지이므로 미검증).
- **W1(화면)·W3(LLM·캡션·CLI·문서) 변경과의 병합 후 통합 화면 표시 및 전체 저장소 `node scripts/check-hangul.mjs`**: 각 작업자 병합 이후 오케스트레이터·3단계(E2/E3)에서 검증 대상이므로 현 브랜치에서는 미검증.
- **실제 Live Captions·실제 WASAPI 오디오·실제 OpenAI API 호출**: 지시서 제한(창/소리/실제 LLM 호출 금지)에 따라 미검증.
