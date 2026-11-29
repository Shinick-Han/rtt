# W1 보고서 — 작은 정리 (REFACTOR-M1)

- Worktree: `C:\Users\user\source\RTT\.worktrees\w1`
- Branch: `rtt/w1-refactor`
- Base: `main` (`4f363fc`)
- Code commits: `3ae738e` (C-1), `a1c013c` (C-2), `db45cd0` (T-1..T-5), `8f7ad14` (C-3)
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w1\target`

---

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료
- **C-1 (미사용 함수 삭제 — 12개 중 9개 삭제, 3개 유지)**
  - 저장소 전체(`crates/`, `scripts/`, `probes/`, `README*`)를 `git grep -n -w`로 재확인.
  - **삭제 완료 (9개, 저장소 전체 참조 0건 확인)**:
    1. `ActivityTimeline::latest_at` (`crates/rtt-audio/src/activity.rs`)
    2. `Segmenter::with_guidance_filter` (`crates/rtt-captions/src/segmenter.rs`)
    3. `PriceTable::from_map` (`crates/rtt-core/src/cost.rs`)
    4. `exporter::flush_pending_export` (`crates/rtt-notes/src/exporter.rs`)
    5. `NoteRecord::has_exported_any` (`crates/rtt-notes/src/format.rs`)
    6. `PipelineHandle::send_notice` (`crates/rtt-pipeline/src/runtime.rs`) + `crates/rtt-pipeline/README.md`의 `send_notice()` 언급 제거
    7. `SessionManifest::next_part_index` (`crates/rtt-session/src/storage.rs`)
    8. `OnboardingState::step_mut` (`crates/rtt-tui/src/onboarding.rs`, 해당 함수 1개만 삭제)
    9. `TuiState::set_supported_extensions` (`crates/rtt-tui/src/state.rs`)
  - **유지 (3개, `probes/`에서 직접 호출 — 오케스트레이터 확인 완료)**:
    1. `WasapiActivityMeter::with_frame_observer` (`crates/rtt-audio/src/meter.rs:138`) — `probes/mic-drill/src/main.rs:653`에서 호출
    2. `WasapiActivityMeter::device_format` (`crates/rtt-audio/src/meter.rs:151`) — `probes/mic-drill/src/main.rs:697, 700, 704, 705`에서 호출
    3. `UiaCaptionReader::read_ready_guidance` (`crates/rtt-captions/src/uia.rs:243`) — `probes/lc-lang/src/win32.rs:158`에서 호출
  - 삭제 후 추가 `dead_code` 경고 없음(`cargo clippy --workspace --all-targets -- -D warnings` 0 warnings).

- **C-2 (중복 함수 3쌍 통합)**
  - 세 쌍 모두 본문(및 `STOP_POLL_SLICE = 50ms`)이 글자 단위로 동일함을 확인 후 통합:
    1. `render_span_line_clipped` (`rtt-tui/src/render.rs`, `rtt-tui/src/settings_ui.rs`) → `crates/rtt-tui/src/wrap.rs`에 `pub(crate)`로 이동하고 두 파일에서 import.
    2. `is_hwnd_alive` (`rtt-captions/src/mic_menu.rs`, `rtt-captions/src/uia.rs`) → `crates/rtt-captions/src/uia.rs`를 `pub(crate)`로 공개하고 `mic_menu.rs`의 중복 정의 및 미사용 `IsWindow` import 제거.
    3. `sleep_with_stop` (`rtt-captions/src/source.rs`, `rtt-captions/src/uia.rs`) → `crates/rtt-captions/src/uia.rs`를 `pub(crate)`로 공개하고 `source.rs`의 중복 정의 제거(`use std::thread;`는 `#[cfg(test)] mod tests` 안으로 이동).
  - `ComGuard::init_mta`는 명세대로 건드리지 않음.

- **T-1 ~ T-5 (`testing` feature 분리)**
  - `crates/rtt-session/Cargo.toml`, `crates/rtt-tui/Cargo.toml`에 `[features] testing = []` 추가(기본 feature 미포함).
  - `rtt_session::testing`, `rtt_tui::fake_backend`, `rtt_tui::test_support` 및 `rtt-tui/src/lib.rs`의 `fake_backend` `pub use`를 `#[cfg(any(test, feature = "testing"))]`로 가드.
  - `[dev-dependencies]`에서만 활성화:
    - `rtt-session/Cargo.toml`: `rtt-session = { path = ".", features = ["testing"] }`
    - `rtt-tui/Cargo.toml`: `rtt-session = { path = "../rtt-session", features = ["testing"] }`, `rtt-tui = { path = ".", features = ["testing"] }` (`[dependencies]` 미수정)
  - `scripts/check.ps1` 수정 없이 기존 `cargo test --workspace` 전부 통과.

- **C-3 (화면 캡처 버전 분리)**
  - `crates/rtt-tui/src/test_support.rs`에 `normalize_capture_version` / `normalize_capture_version_for` 추가(단위 테스트 1건 포함): `rtt <APP_VERSION>`을 `rtt <version>`으로 치환하면서 우측 박스 테두리(`│`) 정렬 폭을 유지.
  - `review_ui_tests.rs`, `notes_ui_tests.rs`, `en_ui_tests.rs`의 캡처 생성 경로에 `normalize_capture_version` 적용(`liveui_m1_tests.rs`는 Live 탭 전용이라 버전 문자열 미포함).
  - `reports/W3-review-captures.md`를 `RTT_UPDATE_CAPTURES=1`로 재생성(버전 표기 2줄만 변경 확인), `reports/W3-notes-captures.md`(2줄) 및 `reports/W1-en-captures.md`(4줄)도 같은 규칙으로 갱신.
  - 임시 검증: 루트 `Cargo.toml` 버전을 `0.7.9`로 변경 후 캡처 테스트 4개(`review_ui_tests`, `notes_ui_tests`, `en_ui_tests`, `liveui_m1_tests`) 전부 통과 확인, 즉시 `Cargo.toml`/`Cargo.lock` 원복(`0.7.0` 유지).

### 미완료 / 미검증 항목
- 미완료 항목 없음.
- 실제 장치·라이브 캡션·LLM·노트 CLI 호출 및 오케스트레이터 확인 항목(V-2, V-3 `check-imports.ps1`/`npm-smoke.ps1`, V-4): **미검증** (지시서 범위 밖 / 오케스트레이터 몫).

---

## 2. `check.ps1` 실행 결과

실행 명령: `cargo fmt` 후 `.\scripts\check.ps1` (`C:\Users\user\source\RTT\.worktrees\w1`)

```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 5.34s
==> cargo test --workspace
    Total: 566 passed, 0 failed, 17 ignored
==> node scripts/sync-version.mjs --check
[sync-version] package.json version is 0.7.0
==> node scripts/check-hangul.mjs
[check-hangul] no Hangul in 119 files
ALL CHECKS PASSED
```

---

## 3. 인수 기준별 통과 여부와 측정값

| 기준 | 결과 | 측정값 / 근거 |
|---|---|---|
| 8.1 `scripts\check.ps1` 통과 | **통과** | fmt 0 diff, clippy `-D warnings` 0 warnings, `cargo test --workspace` **566 passed, 0 failed, 17 ignored** (기존 565 + 신규 단위 테스트 1건), `sync-version` `0.7.0`, `check-hangul` 119 files clean |
| 8.2 `cargo build --release -p rtt-tui` 통과 | **통과** | exit 0 (`Finished release profile [optimized] target(s) in 1m 26s`) |
| T-4 / V-3 일반 빌드에 `testing` 미포함 | **통과** | `cargo tree -p rtt-tui -e features --edges normal \| Select-String -Pattern "testing"` 출력 0건 |
| C-3 임시 `0.7.9` 캡처 테스트 통과 | **통과** | `Cargo.toml` 임시 `0.7.9`에서 `rt7_captures_80x24_and_52x16_match_report`, `nt9_and_nu7_notes_and_settings_captures_at_80x24_and_52x16`, `en_u6_captures_all_screens_at_80x24_and_52x16`, `ut4_live_screen_captures_at_120x30_80x24_and_52x16` 4건 모두 `ok` 후 `0.7.0` 원복 |
| 8.3 캡처 파일 변경 범위 | **통과** | 버전 표기 줄 외 변경 0줄 (`reports/W1-en-captures.md` 8줄(4쌍), `reports/W3-notes-captures.md` 4줄(2쌍), `reports/W3-review-captures.md` 4줄(2쌍) — 총 3 files, +8/-8) |
| 8.4 `git diff main --stat` 소유 범위 준수 | **통과** | 계획서 5장 W1 소유 범위 안 (`Cargo.lock`은 `rtt-session`/`rtt-tui`의 self `[dev-dependencies]` 추가로 Cargo가 자동 갱신한 2줄만 포함) |

`git diff main --stat -- reports/*-captures.md`:
```text
 reports/W1-en-captures.md     | 8 ++++----
 reports/W3-notes-captures.md  | 4 ++--
 reports/W3-review-captures.md | 4 ++--
 3 files changed, 8 insertions(+), 8 deletions(-)
```

---

## 4. 계약에서 벗어난 점, 임시 우회

- **계약 이탈 / 임시 우회 없음.**
- 참고 사항 2건:
  1. C-1 후보 12개 중 `probes/`에서 참조하는 3개(`with_frame_observer`, `device_format`, `read_ready_guidance`)는 오케스트레이터 답변에 따라 유지하고 나머지 9개만 삭제함.
  2. `Cargo.lock`에 `rtt-session`·`rtt-tui` 자기 자신 `[dev-dependencies]` 2줄이 자동 반영됨(T-3 방식 적용의 결과).

---

## 5. 열린 질문

- 없음. 병합 및 다음 지시를 대기한다.
