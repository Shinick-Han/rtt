# W3 보고서 — 단계 2: `crates/rtt-ui` 구현 (`ui-done`)

- 작업자: W3 (`rtt/w3-ui`)
- 기반 `main` 커밋: `0fff2a8` (`git merge main` -> `23e186c`)
- worktree: `C:\Users\user\source\RTT\.worktrees\w3`
- 빌드 출력 경로: `C:\Users\user\source\RTT\.worktrees\w3\target\` (WorkBite Task ID 없음, 계획서 12장 D3 적용)
- 스크린샷 증거 (`C:\Users\user\source\evidence\rtt\`):
  - `ui-demo-idle.png` (`EntryState::Done/Failed/Translating/Open`, `ReplyState::Idle`, `SourceStatus::Ready`)
  - `ui-demo-streaming.png` (`SourceStatus::Starting`, `ReplyState::Generating`)
  - `ui-demo-done.png` (`ReplyState::Done(Some(ReplySet))` — `▶` 노란 줄 + 영·한 3쌍)
  - `ui-demo-raw-lost.png` (`SourceStatus::Lost`, `Notice`, `ReplyState::Done(None)` raw, `unpriced_model_seen`, `errors`, `partial_translation_on: false`)
  - `ui-demo-failed-unavail.png` (`SourceStatus::Unavailable`, `ReplyState::Failed`, `단축키 등록 실패`)
  - `ui-demo-splitter-dragged.png` (실제 Win32 마우스 드래그 후 분할 비율 변경 결과)

---

## 1. 완료한 작업 항목 번호와 미완료 항목

### 완료 (T3.1~T3.8 전체)
- **T3.1**: 창 구성(`crates/rtt-ui/ui/main.slint`, `src/lib.rs`) — 제목 `RTT`, 기본 520×620, `always-on-top` 설정 반영, 어두운 배경 `#1e1f22`, `Malgun Gothic`, Slint 1.19.1 software renderer 최소 기능 조합(`std`, `backend-winit`, `renderer-software`, `compat-1-18`).
- **T3.2**: 상단 기록 패널(`ui/main.slint`, `src/format.rs`, `src/history.rs`) — 가상화 `ListView`, 항목당 로컬 시각 `HH:MM:SS` / 원문 `#c9ccd1` / 번역 `#a5d8ff`, 상태 표시(`Open`/`Translating` 흐린 `…` 또는 중간 번역+`…`, `Failed` `(번역 실패)`), 동일 `SentenceId` 제자리 교체(`EntryUpsert`), 메모리 상한 2,000개 초과 시 오래된 500개 제거, 맨 아래일 때만 자동 스크롤 추종, `SourceStatus` 비-`Ready` 상단 배너 3종 및 `Notice` 배너.
- **T3.3**: 하단 답변 패널(`ui/main.slint`, `src/format.rs`) — `답변 추천 (Ctrl+Alt+R)` 버튼, 초록 비용 줄(`세션 $0.000 · 오늘 $0.000 · 시간당 ~$0.00` + `단가 없는 모델 제외`), 회색 상태 줄(`번역 N회 · 토큰 입력/출력` 천 단위 쉼표 + `오류 N` + `중간 번역 꺼짐` + `단축키 등록 실패`), 답변 4상태(`Idle`/`Generating`/`Done(Some|None)`/`Failed`) 문구·색상 일치.
- **T3.4**: 상·하단 경계 끌기(`ui/main.slint`) — `TouchArea(row-resize)` 증분 `dy`로 `top-height` clamp 및 `split-ratio` 갱신. `demo`에서 Win32 `WM_LBUTTONDOWN`/`WM_MOUSEMOVE`/`WM_LBUTTONUP` 드래그 실측 완료(`0.56` → `0.7228664` 정확 반영 및 `window.json` 저장 확인).
- **T3.5**: `SlintUiSink`(`src/bridge.rs`) — `rtt_core::UiSink + Clone + Send + Sync` 구현. 어느 스레드에서 호출해도 비차단 큐 적재 + `AtomicBool` 웨이크업 병합 + `slint::invoke_from_event_loop` 전달. `run()` 전 선행 이벤트 버퍼링, 전역/thread-local 가변 상태 없음(C-RT-5 준수).
- **T3.6**: 전역 단축키(`src/hotkey.rs`) — 전용 스레드(`rtt-hotkey`)에서 `PeekMessageW`(큐 선생성) + `RegisterHotKey(MOD_NOREPEAT)` + `GetMessageW` 루프. 등록 실패 시 상태 줄에 `단축키 등록 실패` 표시. 종료 시 `StopToken` + `PostThreadMessageW(WM_QUIT)`로 500ms 이내 종료(실측 `< 5ms`). `unsafe` 블록마다 `// SAFETY:` 주석.
- **T3.7**: 창 위치·크기·패널 비율 저장/복원(`src/window_state.rs`) — 시작 시 `window.json` 로드 및 Win32 `EnumDisplayMonitors`/`GetMonitorInfoW`로 화면 밖 좌표 검증(화면 밖이면 기본 위치 사용), 종료 시 1회 임시 파일→이름 변경 방식으로 저장(최소화 상태 종료 시 `-32000` 좌표 오염 방지).
- **T3.8**: `crates/rtt-ui/examples/demo.rs` 및 공개 API 문서 `crates/rtt-ui/README.md` 작성.

### 미완료 / 제한 사항
- **A3.4의 물리 키보드 전역 단축키 입력(타 창 포커스 유지)**: 실행 시점 Windows 세션이 잠금/비전경 상태(`GetForegroundWindow() == 0`)여서 OS가 `keybd_event` 하드웨어 키 주입을 무시함. 대신 `RegisterHotKey` 실등록, `WM_HOTKEY` 메시지 루프→콜백 전달(`hotkey_thread_dispatches_wm_hotkey_and_shuts_down_under_500ms`), 포커스를 건드리지 않는 비창(`HWND(0)`) 전용 스레드 구조를 자동 테스트로 검증했고, 잠금 해제 상태에서의 실제 물리 키 입력 확인은 **미검증**으로 표기함.

---

## 2. `check.ps1` 실행 결과(마지막 출력)

실행 명령:
```powershell
Set-Location -LiteralPath 'C:\Users\user\source\RTT\.worktrees\w3'
.\scripts\check.ps1
```

마지막 출력:
```text
==> cargo fmt --check
==> cargo clippy --workspace --all-targets -- -D warnings
   Compiling rtt-ui v0.1.0 (C:\Users\user\source\RTT\.worktrees\w3\crates\rtt-ui)
    Finished `dev` profile [unoptimized + debuginfo] target(s) in 1.19s
==> cargo test --workspace
...
     Running unittests src\lib.rs (target\debug\deps\rtt_core-41b1792e110b30ff.exe)
test result: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
...
     Running unittests src\lib.rs (target\debug\deps\rtt_testkit-cdab7dcf92987a3e.exe)
test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.10s

     Running unittests src\lib.rs (target\debug\deps\rtt_ui-4eb197010a266855.exe)
running 17 tests
test result: ok. 17 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s
...
ALL CHECKS PASSED
```
- `rtt-ui` 단위 테스트 17개 전부 통과(화면/네트워크 없이 실행).

---

## 3. 인수 기준별 통과 여부와 측정값

| # | 기준 | 판정 | 근거 / 실측값 |
|---|---|---|---|
| A3.1 | `demo`로 6.5 모든 `UiUpdate`/상태 규칙대로 표시 + 스크린샷 첨부 | **PASS** | `ui-demo-idle.png`, `ui-demo-streaming.png`, `ui-demo-done.png`, `ui-demo-raw-lost.png`, `ui-demo-failed-unavail.png` 5장(`802×986`, 150% DPI) 육안 확인 완료. `SourceStatus` 4종, `EntryState` 4종, `ReplyState` 5경로, `StatsSnapshot` 전체 플래그, `Notice`, `단축키 등록 실패` 모두 규칙대로 표시 |
| A3.2 | 항목 2,000개 + 초당 20회 `EntryUpsert`에서 끊김 없고 WS 60MB 이하 | **PASS** | Release `demo --scene stress` + `scripts\measure.ps1`(12s, 13샘플): Working Set **min 36.707 / avg 36.710 / max 36.711 MiB**, Private **10.516 MiB**, CPU 1코어 평균 **1.30%** (δCPU 0.1563s) |
| A3.3 | 가려지거나 최소화된 상태에서 CPU 코어 1개 0.5% 이하 | **PASS** | Release `demo --scene done` 최소화(`SW_MINIMIZE`) 후 `scripts\measure.ps1`(10s, 11샘플): CPU 1코어 평균 **0.00%** (최대 구간 0.00%, δCPU **0.0000s**), Working Set **35.80 MiB** |
| A3.4 | 타 창 포커스 시 단축키 동작, 포커스 미탈취 | **부분 검증** | `RegisterHotKey` 실등록 + `WM_HOTKEY` 수신→콜백 실행 + 500ms 이내 종료는 `hotkey_thread_dispatches_wm_hotkey_and_shuts_down_under_500ms`로 검증. 물리 키보드 주입은 세션 잠금(`GetForegroundWindow() == 0`)으로 **미검증**(코드상 창 활성화 API를 호출하지 않아 포커스를 빼앗지 않음) |
| A3.5 | 한글·영어·이모지(`▶` 포함) 깨지지 않음 | **PASS** | `ui-demo-*.png`에서 Malgun Gothic 한글·영어·`▶`·`★`·`—`·`·` 및 긴 문장 줄바꿈 정상 렌더링 육안 확인 |
| A3.6 | 재실행 시 창 위치·크기·패널 비율 복원, 화면 밖 위치 시 기본 위치 | **PASS** | ① `(120, 100, 520×620, 0.56)` 저장→복원 실창 `GetWindowRect=(120, 100, 922, 1086)` 일치 ② Win32 `WM_LBUTTONDOWN`→15×`WM_MOUSEMOVE`(+150 물리px)→`WM_LBUTTONUP` 드래그 후 `split_ratio` `0.56`→**`0.7228664`** 정확 변경 및 `ui-demo-splitter-dragged.png` 확인 ③ 재실행 복원 `(120, 100, 922, 1086)` 일치 ④ `(-32000, -32000)` 저장 시 화면 안 기본 위치 `(38, 38, 840, 1024)`로 안전 폴백 확인 |

---

## 4. 계약에서 벗어난 점, 임시 우회

1. **`slint-build` 직접 선언 (오케스트레이터 승인 임시 우회)**: 루트 `[workspace.dependencies]`에 `slint-build`가 아직 없어 `crates/rtt-ui/Cargo.toml`의 `[build-dependencies]`에 `slint-build = { version = "1.19.1", default-features = false, features = ["compat-1-18"] }`를 직접 선언함. W0가 `[workspace.dependencies]`에 `slint-build`를 추가하면 `slint-build.workspace = true`로 교체 가능.
2. **루트 `Cargo.lock` 미커밋**: 소유권 규칙(C-OWN)에 따라 W0 소유의 루트 `Cargo.lock`은 커밋하지 않고 `git checkout -- Cargo.lock`으로 복원해 둠(통합 시 W0가 정리).

---

## 5. 열린 질문

- 없음. `crates/rtt-ui/README.md`에 W0(`rtt-app`) 조립용 공개 API(`create_ui`, `UiOptions`, `SlintUiSink`, `UiApp`, `request_quit`, `UiError`)를 문서화했으며, 통합(M2) 시 바로 연결할 수 있음. 다음 지시 대기.
