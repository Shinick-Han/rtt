# `rtt dictate` 수정 계획서 (v5)

- 작성: 2026-12-23
- 기준 브랜치: `rtt/dictate` (베이스 `main` = `3c4c7f4`, `v0.14.0`)
- 작성 배경: `codex-dictate-review` 1차 코드 검수(`t1.md`, B1–B10), 2차 v1 검수(`t2.md`, P1–P13), 3차 v2 검수(`t3.md`, D1–D11), 4차 v3 검수(`t4.md`, R1–R5), 5차 v4 검수(`t5.md`, V1–V3) 결과를 반영해 v5로 확정함.
- 공통 계약: `docs/implementation-plan.md` 5장(C-OWN, C-CCR, C-RT, C-SEC, C-QA)을 따르며, 확정 경로에 해당하는 C-RT 2·5·6 예외는 Wave 1 착수 전 2.5절 C-CCR 절차에 따라 W0(저장소 소유자) 승인을 받는다.

---

## 0. 작업 요약 (`anti-defensive-build` §6)

- **Goal**: Phase 0 선행 실증으로 Windows Terminal·한글 IME·편집기에서 검증된 텍스트 입력 경로를 확정한 뒤, B1–B10·P1–P13·D1–D11·R1–R5 결함을 해소하고 확정 스펙(A1–A4)에 맞는 독립 음성 타이핑(`rtt dictate`)을 완성한다.
- **Size (Phase 0 결과에 따른 분기 산정)**:
  - **경로 A (`SendInput(KEYEVENTF_UNICODE)` 실증 통과 시)**: 핵심 약 480줄, 전체 순 제품 코드 목표 700–850줄(3× 중단선 1,440줄), 회귀 테스트 약 450줄.
  - **경로 B (클립보드 붙여넣기 채택 시)**: 핵심 약 820줄(2단계 클립보드 스냅샷/복원 + 전용 `clipboard_pump` 스레드 + 단일 `PendingBackup` 복원 상태 머신 포함), 전체 순 제품 코드 목표 1,150–1,400줄 내외(사용자 데이터 보호를 위해 1,400줄을 이유로 §3 보존 로직을 축소하지 않으며, 3× 중단선 2,460줄 적용), 회귀 테스트 약 600줄.
- **Don't**:
  - Phase 0 실증 결과를 보기 전에 경로 A 또는 B를 선제 확정·구현하지 않는다.
  - 스펙 외 CLI 플래그/별칭(`--toggle`, `--ptt`, `--topic`, `ctrlv`, `shiftinsert`, `shift+ins`), 비용 계산·표시, 미사용 미리보기(`interim_out`/콜백), 원문 콘솔 출력, 미확정/원문 폴백 승격, 발화 ID별 중복 백업 테이블, `Option<PendingBackup>`과 중복되는 `Idle/Active` 열거형, 일반 편집기에 대한 5,120 UTF-16 제한, 콘솔 핸들러 중복 설치용 전역 활성 상태를 넣지 않는다.
  - 수정키 500ms 초과로 정상 연속 발화를 취소하거나, 최초 `WM_RENDERFORMAT`만으로 대상 입력 완료·복원 적기를 단정하지 않는다.
  - 기존 `rtt` 회의 TUI·파이프라인·세션 동작, `Full`/`SystemOnly` 미터의 채널 수명, `rtt-tui`의 4개 워크스페이스 의존 경계(`scripts/check-deps.mjs`)를 변경하지 않는다.
- **Done when**: Phase 0 실증표 기록 및 경로 확정, 확정 경로 C-CCR 승인, 구현 및 P0/P1 자동·수동 회귀 검증 통과, `scripts/check.ps1` `ALL CHECKS PASSED`, 최종 코드 독립 검수 `APPROVED`.
- **Objections**: 축소·제거 시 문제 소지가 있는 항목은 구현 보고서의 별도 섹션에 `file:line` 근거로만 제기한다(임의 재추가 금지).

---

## 1. 확정 사용자 스펙 (A1–A4)

1. **A1 (독립 모드)**: `rtt dictate` 전용 경량 실행만 구현한다. 기존 `rtt` 회의 TUI와 분리된 단일 인스턴스 뮤텍스(`Local\RTT_Dictate_SingleInstance_v1`)로 동시 실행을 허용한다.
2. **A2 (트리거)**: 토글(기본: 눌러 시작 → 다시 눌러 종료)과 Push-to-Talk(`--hold`: 누르고 있는 동안 말하기 → 떼면 종료)을 모두 지원한다.
3. **A3 (전사/번역)**: Soniox 실시간 스트리밍으로 한·영 혼용 원문을 전사(기본)하고, `--to <code>` 지정 시 Soniox `one_way` 번역 결과를 입력한다.
4. **A4 (전송 안전)**: 기본은 텍스트만 입력하며(Enter 수동), `--submit` 지정 시 안전한 전달 순서가 검증된 조건에서만 `Enter`를 전송한다.

---

## 2. 핵심 설계 (B1–B10, P1–P13, D1–D11, R1–R5 대응)

### 2.1 Phase 0 — Win32 입력 경로 & Soniox 혼용 응답 선행 실증 게이트 (`R1`, `R2`, `R3`, `D1`–`D5`, `S1`)

Windows Terminal 공개 구현(`TerminalPage.cpp:2887-2995`)은 클립보드 붙여넣기 시 백그라운드 스레드에서 `clipboard::open(nullptr)`로 클립보드를 읽고 닫은 뒤(2902–2909행), 다중 행·5 KiB(UTF-16 `> 5120`) 경고를 거쳐(2947–2948행) 비동기로 `WriteInputString`을 호출한다(2995행). 구현 착수 전, 실제 업무 프롬프트가 실행되지 않는 **격리된 테스트 환경**(Windows 11 26H2)에서 일회성 실증 프로브(배포 바이너리 미포함)로 아래 표를 먼저 실측한다.

#### Phase 0 실증 결과표 형식 (`R2`, `S1`)

| 대상 | IME | A 혼용·이모지 | A 6k UTF-16 | A Enter 순서 | A/B 개행 안전 | B 붙여넣기·보존 | B Enter 순서 | B 모니터 선점·미소비 | 대상 전환 감지(`focus_hwnd`) |
|---|---|---|---|---|---|---|---|---|---|
| Terminal PowerShell | 한 / A | | | | | | | | |
| Terminal Claude Code | 한 / A | | | | | | | | |
| Terminal Codex | 한 / A | | | | | | | | |
| 메모장 | 한 / A | | | | | | | | |
| VS Code | 한 / A | | | | | | | | |

- **후보 A (`SendInput(KEYEVENTF_UNICODE)`) 필수 통과 기준**: 위 5개 대상 × IME(`한`/`A`) 양쪽에서 한·영 혼용(`"안녕하세요 rtt-uicommon 테스트!"`), 서로게이트 쌍 이모지, 6,000 UTF-16 장문에서 깨짐·자모 분리·누락 0건, 그리고 `--submit` 시 모든 문자 뒤에만 Enter 도착.
- **후보 B (클립보드 붙여넣기) 필수 통과 기준 (`R3`)**:
  1. 위 5개 대상에서 한·영 혼용 정상 붙여넣기.
  2. 텍스트·스크린샷(DIB/PNG)·로컬 파일(`CF_HDROP`)·HTML/RTF·VS Code 다중 커서 복사(`vscode-editor-data`)의 원본 보존 확인.
  3. **경쟁 모니터 선점 + 의도적 지연 읽기 시험 (`R3`)**: 경쟁 클립보드 모니터가 먼저 데이터를 읽고 실제 대상 앱의 읽기가 지연되는 상황에서, 복원 직후 지연된 대상이 이전 클립보드 내용을 얻으면 **실패**로 판정한다(고정 대기 시간 조정만으로 통과 판정 금지).
  4. `Ctrl+V`를 소비하지 않는 비편집 창에서 FIFO·클립보드 점유가 영구 막히지 않고 원본 복원·오류 반환으로 종료되는지 확인.
  5. `B Enter 순서`: 각 대상별로 붙여넣기 후 Enter 역전이 없는지 기록(동기 확인이 안 되는 대상은 B의 `--submit` 허용 목록에서 제외).
- **대상 전환 실측 (`D3`)**: 동일 제목 Windows Terminal 탭 2개 전환 시 `focus_hwnd` 변화 여부와 셸/에이전트의 정상 창 제목 변경 시 오차단 0건을 확인한다.
- **Soniox 혼용 실응답 확인**: `--to en` 한·영 혼용 발화의 실제 Soniox JSON 토큰(`"original"`, `"translation"`, `"none"`) 공백·순서를 기록해 2.3절 테스트 기대값으로 고정한다.

#### 상호 배타적 우선순위 경로 선택 규칙 (`R1`)

| 우선순위 | 조건 | 결정 |
|---|---|---|
| **1** | 후보 A가 필수 대상 5종 전체 통과 | **경로 A 채택**. 클립보드 스냅샷/복원, `HWND_MESSAGE`, `clipboard_pump`, `--paste` 플래그를 구현 범위에서 완전히 제외한다. |
| **2** | 후보 A가 터미널 3종(PowerShell·Claude Code·Codex) 통과, 일부 편집기(메모장/VS Code)에서만 실패 | A의 편집기 제한 범위를 소유자에게 보고한다. **후보 B가 위 B 필수 기준(1~4)을 모두 통과한 경우에만** B를 대안 선택지에 포함한다(사용자 데이터 보존·모니터 선점에 실패한 B는 어떤 분기에서도 선택 불가). |
| **3** | 후보 A가 터미널 대상에서 실패, 후보 B가 B 필수 기준(1~4) 전체 통과 | Windows Terminal 등 미검증 대상에서의 `--submit` 생략(A4 부분 제공)에 대해 소유자 승인 후 **경로 B 채택**. |
| **4** | 위 1~3으로 승인 가능한 경로 없음 | 해당 결함을 해결할 때까지 제품 경로 확정을 보류한다. |

---

### 2.2 텍스트 주입, 대상 식별 및 클립보드 보존 (`D2`–`D6`, `P1`–`P8`, `R2`–`R5`, `S2`)

#### 공통 규칙 (경로 A·B 공통)

1. **대상 창 식별 (`D3`, `P3`)**:
   - `TargetIdentity`는 유효한 비영(non-zero) 핸들만 담는다:
     ```rust
     pub struct TargetIdentity {
         pub top_hwnd: NonZeroIsize,
         pub pid: NonZeroU32,
         pub focus_hwnd: NonZeroIsize,
     }
     ```
   - 캡처 절차: `GetForegroundWindow()`(NULL이면 실패) → `GetWindowThreadProcessId(top_hwnd, &mut pid)`(`tid == 0 || pid == 0`이면 실패; `tid`는 조회 전용) → `GUITHREADINFO { cbSize: size_of::<GUITHREADINFO>() as u32, .. }`로 `GetGUIThreadInfo(tid, &mut info)` 호출(실패하거나 `info.hwndFocus`가 NULL이면 실패).
   - **조회 실패는 절대 `0`으로 정규화하지 않는다.** 캡처 또는 재검증 실패 시 주입과 `--submit` Enter를 모두 중단한다.
   - **창 제목(`GetWindowTextW`)은 비교 조건에서 제외**한다.
   - **동일 HWND 내부 전환 정책**: `TargetIdentity`의 감지 범위는 최상위 창·프로세스·자식 HWND 포커스 전환이다. Phase 0에서 Windows Terminal 탭/분할 창이 동일 `(top_hwnd, pid, focus_hwnd)`를 공유하는 것으로 확인되면, `--submit`은 기본 비활성(수동 Enter)을 유지하고 도움말에 동일 터미널 창 내부 탭 전환은 구분되지 않음을 한 문장으로 안내한다.
2. **수정키 해제 대기 및 이중 재검사 (`P8`)**:
   - 수정키 해제 대기에는 취소 타임아웃(500ms)을 두지 않는다. 연속 PTT에서 두 번째 발화의 단축키를 누르고 있는 사이 첫 번째 결과가 도착해도 폐기하지 않고, 수정키가 해제될 때까지 10ms 간격으로 대기한 뒤 FIFO 순서대로 주입한다.
   - 대기 중 매 틱마다 `is_shutdown_requested(&app_stop)`와 `TargetIdentity::capture().ok() == Some(target)`을 확인한다.
   - **텍스트 주입 직전**과 **`--submit` Enter 직전** 각각에서 `!any_modifier_held()`, `TargetIdentity`, `!is_shutdown_requested(&app_stop)`을 모두 재확인한다.
3. **개행 안전 정책 — `--submit` 유무와 무관 (`D2`, `P2`)**:
   - Soniox 응답 원문을 변형하기 전에 `has_newline = text.contains('\r') || text.contains('\n')`를 먼저 검사한다. 텍스트를 임의로 자르거나 개행을 공백으로 치환하지 않는다.
   - `--submit` 유무와 무관하게, 안전한 다중 행 전달(줄별 실행 및 확인 팝업 미발생)이 Phase 0에서 검증되지 않은 대상에는 raw CR/LF가 포함된 입력을 전송하지 않고 `[error]`로 중단한다.

#### 경로 A: `SendInput(KEYEVENTF_UNICODE)` (우선순위 1 또는 2에서 A 확정 시)

- `text.encode_utf16()`의 각 UTF-16 코드 단위에 대해 `KEYEVENTF_UNICODE` key-down / key-up 이벤트 쌍을 생성한다(서로게이트 쌍은 high → low 순).
- **부분 전송 실패 처리 (`S2`)**: `SendInput` 반환값이 기대 이벤트 수보다 적으면 즉시 오류를 반환하며, 이미 삽입된 앞부분을 중복 입력하는 재전송을 하지 않고 `--submit` Enter도 보내지 않는다.
- **5,120 UTF-16 제한 미적용 (`D2`)**: 클립보드 붙여넣기 경고가 없으므로, `--submit`은 `!has_newline` + 전체 문자 `SendInput` 성공 + `TargetIdentity`·`!any_modifier_held()`·`!is_shutdown_requested()` 재확인 후 동일 입력 큐에 `VK_RETURN` down/up을 전송한다.
- **우선순위 2(일부 보조 편집기 실패)에서 A 채택 시 처리 (`V1`)**:
  - Phase 0에서 문자 입력 자체가 실패한 편집기는 지원 범위에서 제외한다.
  - 문자 입력은 정상이고 Enter 순서만 실패한 대상은 수동 Enter로 제한하며, 런타임에 해당 대상을 식별할 수 없으면 해당 범위의 `--submit`을 활성화하지 않는다(별도 CLI 플래그·UIA 계층 추가 없음).
- 클립보드를 전혀 사용하지 않으므로 아래 경로 B의 모든 Win32 클립보드/메시지 창 코드를 구현에서 제외한다.

#### 경로 B: 클립보드 붙여넣기 (우선순위 2/3에서 B 필수 기준 통과 및 승인 시에만 구현)

1. **`--submit` 허용 범위 및 성공/오류 결과 구분 (`R2`, `V2`, §3.3 `CUT`)**:
   - `WM_RENDERFORMAT`은 `clipboard_data_requested`로만 해석하며 실제 입력 완료 증거로 사용하지 않는다.
   - 경로 B에서 `--submit`은 **Phase 0의 `B Enter 순서`에서 역전 없음이 검증되었고 런타임에 대상 창 클래스/프로세스로 식별 가능한 동기 대상**에서만 허용한다(런타임에 동기 대상을 안전하게 구분할 수 없으면 경로 B 전체에서 `--submit`을 생략하고 소유자에게 A4 부분 제공 범위를 보고한다).
   - 일반 편집기에 대한 일괄 5,120 UTF-16 제한은 두지 않는다(`CUT`).
   - 결과 분기(`Ok` / `Err` 두 상태만 사용, 실패를 성공으로 표시하지 않음 — `V2`):

   | 발생 조건 | 반환 / 출력 | 후속 동작 |
   |---|---|---|
   | 부분 `SendInput` 실패 | `Err` → `[error]` | Enter·재전송 금지, 백업 복원 |
   | 붙여넣기 미소비 | `Err` → `[error]` | 원본 복원 후 실패 반환, Enter 금지 |
   | 정상 전달 후 정책상 Enter 생략 (Windows Terminal·미검증 대상 + `--submit`) | `Ok` → `[sent N chars \| enter skipped]` | 텍스트만 전달, Enter 수동 |
   | 정상 전달 (`--submit` 꺼짐 또는 검증된 동기 대상에서 Enter 완료) | `Ok` → `[sent N chars \| {secs:.1}s]` | 완료 |
2. **전용 `clipboard_pump` 스레드 & `windows 0.62.2` 바인딩 (`P6`)**:
   - `rtt-uicommon/Cargo.toml`에 `"Win32_Graphics_Gdi"` 피처를 추가한다.
   - `delivery_worker`와 분리된 전용 `clipboard_pump` 스레드가 `HWND_MESSAGE` 소유 창과 Win32 메시지 루프를 유지해 `pending.wait()`가 `WndProc`를 막지 않게 한다.
   - 지연 렌더링 등록 `SetClipboardData(CF_UNICODETEXT, None)`는 `SetLastError(NO_ERROR)` 후 호출해 `GetLastError() == ERROR_SUCCESS` 및 `IsClipboardFormatAvailable(CF_UNICODETEXT)`로 성공을 판정한다.
   - `WM_RENDERALLFORMATS`에서는 `OpenClipboard(Some(hwnd))` → `GetClipboardOwner() == hwnd` 확인 → 렌더링 → `CloseClipboard()`를 수행한다.
3. **2단계 클립보드 스냅샷 분류 (`D4`, `P4`)**:
   - 단일 `OpenClipboard(Some(owner_hwnd))` 안에서 먼저 `EnumClipboardFormats(0)` 전체를 끝까지 열거(`GetLastError() == ERROR_SUCCESS`)해 `formats: Vec<u32>`를 모은 뒤 전체를 분류한다.
   - **명시적 보존 허용 목록**:
     - 표준 `HGLOBAL`: `CF_UNICODETEXT (13)`, `CF_TEXT (1)`, `CF_OEMTEXT (7)`, `CF_LOCALE (16)`, `CF_DIB (8)`, `CF_DIBV5 (17)`, `CF_HDROP (15)`.
     - 검증된 등록 포맷(`GetClipboardFormatNameW` 대소문자 무시): `"HTML Format"`, `"Rich Text Format"`, `"PNG"`, `"GIF"`, `"JFIF"`, `"Preferred DropEffect"`, `"FileName"`, `"FileNameW"`, `"UniformResourceLocator"`, `"UniformResourceLocatorW"`, `"text/html"`, `"text/plain"`, `"text/uri-list"`.
     - **VS Code / Chromium 사용자 데이터 (`D4`)**: `"vscode-editor-data"`와 `"Chromium Web Custom MIME Data Format"`은 Phase 0에서 바이트 복제로 원본 동작 복원이 실증되면 위 보존 허용 목록에 포함하고, 실증되지 않으면 `NonRestorable`로 분류한다(무해한 래퍼로 건너뛰지 않음).
     - 원본 보호 메타 포맷(`"ExcludeClipboardContentFromMonitorProcessing"`, `"CanIncludeInClipboardHistory"`, `"CanUploadToCloudClipboard"`): 존재하면 원본 바이트를 그대로 백업·복원한다(원본에 없던 마커를 복원 시 덧씌우지 않는다).
   - **Windows 자동 합성 이미지 (`P4`)**: `CF_BITMAP (2)`와 `CF_PALETTE (9)`는 `CF_DIB (8)` 또는 `CF_DIBV5 (17)`가 함께 열거되면 건너뛴다. `CF_BITMAP` 단독 시 `GetClipboardData(CF_DIB)` 합성 백업을 시도하고 실패 시 `NonRestorable`. `CF_PALETTE` 단독 시 `NonRestorable`.
   - **최소 일시 OLE 래퍼**: `"DataObject"`, `"Ole Private Data"`, `"Chromium internal source RFH token"`만 다른 모든 포맷이 보존 허용 목록·자동 합성 이미지에 속하고 **실제 백업 데이터 포맷이 1개 이상일 때만** 건너뛴다. 래퍼만 있거나 가상 파일·임베디드 객체(`"FileContents"`, `"FileGroupDescriptorW"`, `"Object Descriptor"`, `"Embed Source"`, `"Link Source"`, `"Native"` 등) 또는 허용 목록 밖 포맷이 하나라도 있으면 `NonRestorable`로 판정하고 클립보드를 비우지 않고 중단한다.
   - `formats.is_empty()`이면 `ClipboardBackup::Empty`로 분류해 복원 시 실제 빈 클립보드로 되돌린다.
4. **단일 `Option<PendingBackup>` 소유권·시퀀스·복원 상태 머신 (`R3`, `R4`, `R5`, `V3`, `D6`, §3.3 `CUT`)**:
   - `clipboard_pump`에 **단일 `Option<PendingBackup>`** 만 둔다(중복 `Idle/Active` 열거형 및 발화 ID 테이블 모두 제거).
   - `PendingBackup` 필드: `backup: ClipboardBackup`, `expected_seq: Option<NonZeroU32>`, `external_lost: bool`.
   - **단일 `expected_seq: Option<NonZeroU32>` 추적 (`R4`, `V3`)**: RTT가 실제로 클립보드를 변경한 시점(**임시 게시 직후, `WM_RENDERFORMAT` 렌더링 직후, 보호 마커 실패 롤백 직후, 부분 복원 직후**)에만 `expected_seq = NonZeroU32::new(GetClipboardSequenceNumber())`로 갱신한다(`OpenClipboard` 획득 자체가 실패해 자체 변경이 없었으면 기존 `expected_seq`를 유지한다). 자체 `EmptyClipboard()` 동안 `self_emptying = true`로 자체 `WM_DESTROYCLIPBOARD`와 외부 `external_lost = true`를 구분한다.
   - **붙여넣기 전송 직전 소유권 검증 (`R4`, `V3`)**: `SendInput(paste)` 직전에 `GetClipboardOwner() == owner_hwnd && !external_lost` **AND** `matches!((expected_seq, NonZeroU32::new(GetClipboardSequenceNumber())), (Some(e), Some(cur)) if e == cur)`를 모두 충족해야만 붙여넣기를 전송한다(조회 실패 `0 == 0` 통과 금지).
   - **사전 자원 확보 및 롤백 (`D6`)**: `EmptyClipboard()` 호출 전 임시 게시용 `ExcludeClipboardContentFromMonitorProcessing` 메모리 블록과 UTF-16 페이로드를 먼저 준비한다. `EmptyClipboard()` 이후 보호 마커 또는 지연 등록 실패 시 같은 `OpenClipboard` 안에서 `PendingBackup` 롤백 복원을 시도한다.
   - **복원·부분 복원 실패 보호 (`R4`, `V3`)**:
     - 복원 시 모든 포맷의 `HGLOBAL`을 `EmptyClipboard()` 호출 전에 사전 할당한다.
     - `OpenClipboard(Some(owner_hwnd))` 획득 후 확인된 외부 소유권 상실 조건은 `GetClipboardOwner() != owner_hwnd || external_lost || matches!((expected_seq, NonZeroU32::new(GetClipboardSequenceNumber())), (Some(e), Some(cur)) if e != cur)`로 한정한다. **시퀀스 조회가 `0`(`None`)이거나 비교 불능인 것만으로는 `PendingBackup`을 폐기하지 않는다.** 확인된 외부 소유권 상실일 때만 사용자의 새 복사를 유지하고 `PendingBackup`을 해제한다.
     - `OpenClipboard` 실패 시 기존 `expected_seq`와 `PendingBackup`을 그대로 유지하고, 개별 `SetClipboardData` 부분 복원 실패 시에는 마지막 자체 변경 시퀀스(`NonZeroU32::new(...)`)로 `expected_seq`를 갱신하며 `PendingBackup`을 유지한다. 어느 경우든 복원 성공 또는 확인된 외부 소유권 상실까지 다음 발화의 클립보드 교체를 차단하고 복원을 재시도한다.
   - **모니터 선점·미소비 정책 (`R3`)**: 최초 `WM_RENDERFORMAT` 직후 복원하지 않으며, Phase 0의 경쟁 모니터+지연 읽기 시험에서 안전성이 확인된 경우에만 경로 B를 채택한다. 미소비(비편집 창) 시 유한 대기 후 소유권이 남아 있으면 `PendingBackup`을 복원하고 `Err("Target window did not consume paste")`를 반환한다.

---

### 2.3 STT 완료 계약, 무진행 정체 감지 및 `MicOnly` 오디오 무손실 (`B1`, `B2`, `B7`, `B9`, `D8`, `D9`, `P9`–`P11`, `S2`, `S3`)

대상 파일: `crates/rtt-stt/src/dictate.rs`, `crates/rtt-stt/src/stream.rs`, `crates/rtt-stt/src/lib.rs`, `crates/rtt-audio/src/meter.rs`, `crates/rtt-audio/src/activity.rs`, `crates/rtt-runtime/src/dictate.rs`

1. **미리보기 코드 전면 제거 (`B9`, `S2`)**:
   - `DictationAccumulator`의 `interim_out`, `preview()`, `on_interim` 콜백, `truncate_preview()`를 모두 삭제한다. `is_final: false` 토큰은 무시한다.
2. **버퍼 우선 소비 & 부분 PCM 전송 (`B1`)**:
   - `run_utterance_session`은 `audio_closed` 여부와 무관하게 `buffered.pop_front()`를 항상 먼저 소비한다.
   - `buffered`와 `pcm_buf`가 모두 비고 `audio_closed == true`일 때만 EOF로 진입하며(20/40/60/80ms 잔여 PCM 포함), `audio_ms == 0`이면 서버 EOF 없이 빈 `Ok`를 반환한다.
3. **명시적 완료·번역 계약 (`B2`, `P11`, `S2`, `S3`)**:
   - `DictationResult { text: String, audio_ms: u64 }` (`usd_micros` 제거), `DictationError { Cancelled, Failed(String) }`.
   - **성공(`Ok`) 조건 (`S2`)**: 비어 있지 않은 발화(`audio_ms > 0`)는 **모든 PCM 무손실 전송 + EOF flush 완료 + 서버 `"finished": true` 수신 + 캡처 실패/손실 없음 + 미취소**를 모두 충족할 때만 `Ok`를 반환한다. (`audio_ms == 0`이면서 캡처 실패/손실이 없으면 빈 `Ok`, `audio_ms > 0`이면서 위 조건을 모두 충족했으나 확정 토큰이 0개면 순수 무음 발화로 빈 `Ok`.)
   - `"finished": true` 이전의 `Close`, 소켓 오류, 무진행 정체, `is_final: false`만 도착 후 끊김은 모두 `Err(DictationError::Failed(...))`.
   - **번역 누락 검사 (`P11`, `S3`)**: `--to <code>` 모드에서 **비공백(non-whitespace) 확정 토큰** 기준으로 `saw_original_final: bool`(`translation_status == "original"`)과 `saw_translation_final: bool`(`translation_status == "translation"`)을 분리 추적한다. `"finished": true` 시점에 `saw_original_final && !saw_translation_final`이면 `"none"` 토큰 유무와 무관하게 `Err(DictationError::Failed("Soniox returned no translation"))`을 반환한다(발화 단위 존재 검사만 유지하고 별도 토큰 개수 정렬 추정기는 추가하지 않는다). `fallback_orig_*` 완전 삭제.
   - `MissingKey` 제거는 `rtt-stt/src/dictate.rs`의 오류 변환에만 적용하며, `rtt-stt/src/stream.rs`의 기존 `MissingKey` 분기는 유지한다(`D9`). `stream.rs`에서는 실제 공유가 필요한 `writable`만 `pub(super)`로 열어 사용한다.
4. **실제 진행 기반 무진행 정체 감지 (`D8`, `P9`)**:
   - **녹음 중 메모리 상한**: `MAX_BUFFERED_FRAMES = 750` (약 15초). 초과 시 오래된 프레임을 버리지 않고 `Err(DictationError::Failed("Network backlog exceeded"))`.
   - **녹음 종료 후 무진행 타이머 (`last_io_progress`)**:
     - `audio_closed`가 `false -> true`로 전환되는 순간 `last_io_progress = Instant::now()`로 기준 시각을 초기화한다.
     - `last_io_progress`는 **실제 진행 이벤트에서만** 갱신한다:
       1. 연결·초기화 프레임 flush 완료
       2. 대기 중이던 비빈 PCM 또는 EOF 프레임의 실제 flush 완료(`pending_write`가 `true -> false`로 전환될 때만; 빈 `ws.flush()`의 `Ok(())`는 갱신하지 않음)
       3. 서버 응답 JSON에서 신규 최종 토큰 추가, 처리 오디오 진행(`final_audio_proc_ms` / `total_audio_proc_ms` 증가), 또는 `"finished": true` 수신(Ping/Pong·변화 없는 반복 메시지는 갱신하지 않음)
     - 녹음 종료 후 위 실제 진행 없이 15초(연결 단계 `ws.rs:50`과 맞춘 운영 정체 한도; 스트리밍 기본 제한이 아님)가 경과하면 `Err(DictationError::Failed("Soniox stream stalled"))`로 탈출해 FIFO 정체를 방지한다.
   - `eof_flushed`는 `ws.send(Message::text(""))` 뒤 `ws.flush()`가 `Ok(())`를 반환한 시점에만 `true`로 설정한다. `WouldBlock` 중에는 동일 PCM을 재전송하지 않고 `audio_rx.try_recv()`로 `buffered`에 계속 드레인한다.
5. **`MicOnly` 전용 오디오 무손실 & 기존 미터 회귀 차단 (`D9`, `P10`)**:
   - `crates/rtt-audio/src/meter.rs`의 기존 `Full`·`SystemOnly` 종료 순서와 STT 채널 수명(`meter.rs:1059-1093, 1165-1199`)은 그대로 보존한다.
   - `SourceSlot`에 단일 `capture_lost: AtomicBool`만 추가하고 `start_sources` 시작 시 `false`로 초기화한다.
   - `process_source_tick`에서 `consumer.take_dropped_frames() > 0` (`AudioRing` 오버플로) 또는 `send_source_stt_frame`의 `TrySendError::Full(_)` 발생 시 `capture_lost.store(true, Ordering::Release)`를 기록한다.
   - **`MeterMode::MicOnly` 전용 종료 경로**: `_mic_stream`을 먼저 drop해 CPAL 생산 중단 → `run_meter_loop`가 마지막 1회 `AudioRing` 잔여 프레임 드레인 및 `SourceMeterCore::flush_tail`(20ms 미만 잔여 샘플 0-padding 방출, `activity.rs`) 수행 후 종료 → `worker.join()` **완료 직후** 최종 `capture_lost`와 `pending_failure`를 확정 조회(`has_mic_capture_loss()`) → 그 다음 `meter` drop으로 `mic_stt_tx`를 닫아 Soniox EOF를 트리거한다.
   - `PendingUtterance::wait(self)`에서는 최종 `capture_failed` / `capture_lost`를 **`audio_ms == 0` 판정보다 우선**해 오류로 반환한다.
   - 녹음 중 메인 루프가 50ms마다 `ActiveUtterance::poll_early_failure()`로 장치 분리·STT 조기 실패를 감지해 즉시 알린다.

---

### 2.4 전역 단축키, FIFO 전달, 즉시 취소 및 CLI 정리 (`B3`, `B6`, `B8`, `D7`, `D10`, `D11`, `R5`, `P7`, `P12`)

대상 파일: `crates/rtt-uicommon/src/hotkey.rs`, `crates/rtt-tui/src/cli.rs`, `crates/rtt-tui/src/dictate.rs`, `crates/rtt-runtime/src/dictate.rs`

1. **전역 단축키 & 충돌 검사 (`D10`, `P12`)**:
   - `parse_hotkey`: 주 키 `vk`가 이미 지정된 상태에서 추가 주 키 토큰이 나오면 `None` 반환(`ctrl+a+b` 거부).
   - `start_hold`: `while !thread_stop.is_stopped() && is_chord_held(parsed)` 종료 후 `!thread_stop.is_stopped()`일 때만 `on_release()` 호출. `PeekMessageW(..., WM_HOTKEY, PM_REMOVE)` 드레인 삭제.
   - `start_checked` / `start_hold_checked -> Result<Self, String>`로 실패 경로 단일화(기존 `HotkeyHandle::start`는 `rtt` TUI 호환 유지).
   - **정규화 충돌 검사 (`D10`)**:
     ```rust
     let chord_modifiers = parsed.modifiers & !MOD_NOREPEAT.0;
     ```
     위 `chord_modifiers`와 `parsed.vk`로 아래 조합을 시작 전에 거부하고, 실제 `RegisterHotKey`에는 원래 `parsed.modifiers`를 유지한다:
     - 단독 `enter`: `(0, VK_RETURN)` (`--submit` 여부와 무관하게 항상 거부)
     - `ctrl+c`: `(MOD_CONTROL.0, b'C')`
     - *(경로 B 채택 시)* 활성 `--paste` 조합: `(MOD_CONTROL.0, b'V')` 또는 `(MOD_SHIFT.0, VK_INSERT)`
2. **CLI 옵션 축소 (`§3.2`)**:
   - 유지: `--hotkey <chord>` (기본 `ctrl+alt+space`), `--hold`, `--to <code>`, `--submit`, *(경로 B일 때만 `--paste ctrl+v|shift+insert`, 비표준 별칭 전부 제거)*, `-h`/`--help`.
   - 제거: `--toggle`, `--ptt`, `--topic`. (`glossary.json` 용어는 `load_dictate_options`에서 전달하고 50개 상한은 `SonioxProtocolState::init` 한 곳에서만 적용.)
3. **FIFO 비블로킹 전달 & 콘솔 출력 (`B6`, `S3`, `S5`)**:
   - `rx.try_recv()` 드레인 삭제. `[listening]`은 `ActiveUtterance::start` 성공 **직후** 출력.
   - 종료 시 즉시 `TargetIdentity::capture()` → `utterance.stop_capture()` → `(pending, target)`을 단일 `delivery_worker` 채널로 전달.
   - 콘솔에는 전사 원문·비용 없이 `[sent {chars} chars | {secs:.1}s]`(또는 `[empty]`, `[error] {reason}`)만 출력.
4. **즉시 취소 확인 & 종료 순서 (`D7`, `R5`, `P7`, `D11`)**:
   - 공통 종료 판정 `is_shutdown_requested(stop: &StopToken) -> bool { stop.is_stopped() || ctrl_c_requested() }`을 두어 메인 루프 20ms 폴링 지연과 무관하게 **모든 `SendInput`(텍스트·Enter) 직전과 대기 루프에서 콘솔 종료 요청을 즉시 반영**한다.
   - 종료 순서:
     1. `CTRL_C_REQUESTED` 감지 즉시 `app_stop.stop()` 호출(미처리 입력·새 녹음·Enter 즉시 취소).
     2. 활성 녹음이 있으면 `active.cancel()`(마이크 중지 + `app_stop`으로 STT 워커 중단).
     3. `delivery_tx`를 drop해 `delivery_worker`를 깨우고 대기 중 미주입 발화를 즉시 폐기.
     4. `delivery_worker` join *(경로 B에서 이미 교체된 클립보드가 있으면 **원본 복원 성공 또는 확인된 외부 소유권 상실 이후** `clipboard_pump`에 `WM_QUIT` 전송 후 join — 미복원 백업을 버리지 않음, `R5`)*.
     5. `hotkey_handle.stop_and_join()` → `ConsoleCtrlGuard` drop(`SetConsoleCtrlHandler(..., false)`).
   - `connect_wss` 스레드는 취소 시 join하지 않고 분리(지연 완료 시 소켓 즉시 close)한다.

---

### 2.5 계약 변경 요청 (C-CCR: `C-RT 2`, `C-RT 5`, `C-RT 6`) (`B10`, `D7`, `D11`, `R5`, `S1`, `S4`)

`docs/implementation-plan.md` 5장(C-CCR, C-RT 2·5·6) 및 `docs/tui-plan.md` 2.2(7)에 따라, **Phase 0 실증과 경로 확정 이후 Wave 1 착수 전** W0(저장소 소유자)에게 확정 경로에 해당하는 아래 예외 승인을 요청한다:

1. **`C-RT 6` (`unsafe` 범위 확장)**: `rtt-uicommon::inject`(`SendInput`, `GetForegroundWindow`, `GetWindowThreadProcessId`, `GetGUIThreadInfo`, `SetConsoleCtrlHandler`, 및 경로 B 확정 시 `HWND_MESSAGE`·`OpenClipboard`/`EnumClipboardFormats`/`SetClipboardData`/`GetClipboardSequenceNumber`)와 `hotkey`/`clipboard` 확장을 허용한다. 모든 `unsafe` 블록에 `// SAFETY:` 주석을 필수로 두며 `rtt-tui`는 `#![forbid(unsafe_code)]`를 유지한다.
2. **`C-RT 5` (전역 `AtomicBool` 1개)**: `SetConsoleCtrlHandler`의 `PHANDLER_ROUTINE`에 컨텍스트 인자가 없으므로 CLI 전용 `static CTRL_C_REQUESTED: AtomicBool = AtomicBool::new(false);` **1개만** 허용한다.
   - `ConsoleCtrlGuard::install() -> Result<Self, String>`은 CLI 진입점에서 1회 호출해 플래그를 `false`로 초기화하고 `SetConsoleCtrlHandler(Some(handler), true)` 실패를 오류로 전파하며, `Drop`에서 `SetConsoleCtrlHandler(Some(handler), false)`로 해제한다.
3. **`C-RT 2` (500ms 종료 계약의 외부 OS/드라이버 및 백업 복원 예외 — `D7`, `R5`)**: RTT가 소유한 모든 루프(STT 워커, 핫키 스레드, 전달 루프, 취소 대기)는 `StopToken` 요청 후 500ms 내 종료하며 자동 테스트로 측정한다. 다만 CPAL 0.18.2 WASAPI 스트림 동기 teardown과 *(경로 B 확정 시)* 외부 앱의 지연 렌더링 `GetClipboardData` 대기 및 **이미 교체된 사용자 클립보드의 원본 복원 성공(또는 외부 소유권 상실 확인)까지의 `clipboard_pump` 정리**는 OS/드라이버 동기 호출 및 §3 사용자 데이터 보호를 우선한다(별도 백업 파일·복구 저널은 추가하지 않는다).

---

## 3. 추가 가드 목록 (`anti-defensive-build` §5·§6)

| 가드 / 검증 | 일반 사용 중 도달 조건 | 사용자에게 보이는 결과 | 근거 |
|---|---|---|---|
| 단축키 충돌(단독 `enter`, `ctrl+c`, 경로 B 활성 `--paste`, `MOD_NOREPEAT` 제거 후 비교) 및 다중 주 키 차단 | 잘못된 `--hotkey` 입력 | 시작 전 CLI 오류 안내 | B8, P12, D10 |
| 별도 단일 인스턴스 뮤텍스 | `rtt dictate` 중복 실행 / `rtt` 동시 실행 | 중복만 차단, 회의 `rtt`와 공존 | §3 |
| `MicOnly` 전 구간 손실·장치 실패 감지(`AudioRing` + `sync_channel` + `pending_failure`, join 후 확정) | 마이크 분리·오버플로·역압 | `[error]` 표시, 불완전 발화 미제출 | B7, P10, D9 |
| `MAX_BUFFERED_FRAMES`(750) 메모리 상한 + 녹음 종료 후 실제 진행(연결/비빈 flush 완료/신규 토큰·진행도/`finished`) 기준 15초 무진행 정체 감지 | 장시간 연결/flush/서버 무응답 | 메모리 폭주·FIFO 영구 정체 방지 후 다음 발화 진행 | B7, P9, D8 |
| Soniox `"finished": true` 필수 + `--to` 번역 누락(비공백 `saw_original_final && !saw_translation_final`) 검사 | 연결 끊김·번역 미도착 | 잘리거나 미번역된 문장 미제출, `[error]` | B2, P11, S3 |
| 단일 `StopToken` + `ConsoleCtrlGuard`(`AtomicBool` 1개 + `Drop` 해제) + 모든 `SendInput` 직전 `is_shutdown_requested` 확인 | 녹음/최종화/대기 중 `Ctrl+C` | 새 입력·Enter 즉시 중단, 자원 정리 후 종료 | B3, P7, D7, D11 |
| `TargetIdentity(NonZero top_hwnd, pid, focus_hwnd)` 사전·사후 검증(조회 실패 시 거부) | 최상위 창·프로세스·자식 HWND 포커스 변경 또는 조회 실패 | 다른 창·미식별 대상으로 입력·Enter 방지 | B5, P3, D3 |
| 수정키 해제 대기(취소 없음) + 주입·Enter 각각 직전 재검사 | 연속 PTT 중 앞 발화 도착 | 앞 발화 유실 없이 키 해제 직후 순서대로 입력 | B5, P8 |
| 원본 개행 사전 검사(`--submit` 무관) | 다중 행 전사 도착 | 미검증 대상에서 줄별 실행·경고 팝업 방지 | P2, D2 |
| *(경로 A 전용)* `SendInput` 부분 삽입 검사 | 권한 상승(UIPI) 등 입력 차단 | 자동 Enter·중복 재전송 생략, `[error]` 안내 | S2 |
| 빈 전사 결과 no-op | 무음 또는 즉시 키 해제 | `[empty]` 표시, 입력·Enter 없음 | §3 |
| *(경로 B 전용)* 2단계 허용 목록 백업 + 합성 `CF_BITMAP`/`CF_PALETTE` 처리 + `NonRestorable` 중단 | 이미지/파일/서식/OLE 복사 상태 | 검증된 형식만 복원, 복구 불가 형식은 덮어쓰지 않고 중단 | B4, P4, D4 |
| *(경로 B 전용)* 단일 `Option<PendingBackup>` + 단일 `expected_seq`·`GetClipboardOwner`·`self_emptying` 검증 + 붙여넣기 직전 소유권 재확인 + 부분 복원 실패 시 재시도 및 2차 교체 차단 | 복원 실패·부분 복원·외부 새 복사 | 새 복사 덮어쓰기·오붙여넣기 및 2차 발화 원본 유실 방지 | B4, P5, D6, R4, R5 |
| *(경로 B 전용)* `ExcludeClipboardContentFromMonitorProcessing` 1개(실패 시 롤백·중단, 원본 복원 시 미덧씌움) | 임시 전사문 게시 | `Win+V` 기록 제외, 원본 메타데이터 보존 | B4, P5, D6 |
| *(경로 B 전용)* 동기 검증·식별 대상 외 `--submit` 차단 + 미소비 시 유한 대기 후 복원·오류 | Windows Terminal·비동기/미검증 앱·비편집 창 | Enter 역전·영구 클립보드 점유 방지 | P1, R2, R3 |

---

## 4. 일부러 뺀 것 (`Left out, and the result`) 및 테스트 정리

### 4.1 일부러 뺀 것

- **기존 `rtt` 회의 TUI 통합**: 독립 `rtt dictate`만 제공한다(A1).
- **LLM 다듬기 / 콘솔 원문 출력 / 실시간 원문 미리보기 / 발화당 비용 표시**: 최저 지연·프라이버시·단순성 우선(A3, §7 `CUT`).
- **`--toggle`, `--ptt`, `--topic`, 비표준 붙여넣기 별칭(`ctrlv`, `shiftinsert`, `shift+ins`)**: 기본 토글 + `--hold`, 용어는 기존 `glossary.json` 사용(§7 `CUT`).
- **경로 A 채택 시 `--paste` 플래그 및 Win32 클립보드/메시지 창 인프라 전체**: 클립보드를 건드리지 않으므로 불필요한 복잡성 제거.
- **경로 B 채택 시 Windows Terminal 및 미검증 비동기 앱에서의 `--submit` 자동 Enter**: 붙여넣기 전 Enter 역전을 막기 위해 텍스트만 붙여넣고 Enter는 사용자가 직접 누른다(A4 부분 제공, Phase 0 후 소유자 승인).
- **단일 HWND 내부 전환 탐지(동일 Windows Terminal 창 탭·분할 창, 브라우저 DOM 입력창)**: Win32 `HWND`+`GetGUIThreadInfo` 경계 밖이므로 별도 UIA 탐색을 넣지 않는다.
- **발화별 번역 토큰 개수 정렬 추정기**: 발화 단위 `saw_original_final && !saw_translation_final` 및 `finished` 확인만 유지한다.
- **OLE `IDataObject` 가상 파일·임베디드 객체·GDI 메타파일 복제(경로 B)**: 덮어쓰지 않고 중단한다.
- **클립보드 백업 파일·복구 저널(경로 B)**: 종료 시 복원 성공 또는 외부 소유권 상실 확인으로 처리한다.
- **오디오 비프음·플로팅 오버레이·시스템 트레이**: 콘솔 데몬으로 단순 유지.

### 4.2 기존 `main` 테스트 보존 vs 초안 전용 테스트 교체 (§3.5, `S4`)

- `main` (`3c4c7f4`)에 존재하던 테스트는 **검증 의미와 단언 강도를 그대로 유지**한다. 내부 타입 변경에 따른 기계적 시그니처 조정(`crates/rtt-audio/src/meter.rs:1027-1144`의 `MeterMode` 인자, `crates/rtt-tui/src/cli.rs:495, 517`의 `dictate: None` 필드)만 허용한다.
- 아래는 이번 미병합 `rtt/dictate` 초안에 새로 추가했던 초안 전용 테스트이며, `CUT`으로 제거·변경된 기능에 종속되므로 새 계약 테스트로 교체한다:
  1. `crates/rtt-tui/src/cli.rs` `parses_dictate_subcommand_flags_and_help` (`--topic` 제거 → 제거 옵션 거부 + 단축키 충돌 거부 검증).
  2. `crates/rtt-runtime/src/dictate.rs` `collect_dictate_terms_*` / `load_dictate_options_*` (`topic_override` 제거 → `glossary.json` 연동 유지).
  3. `crates/rtt-uicommon/src/inject.rs` `paste_shortcut_parses_*` 및 `build_paste_inputs_sets_expected_vks_and_flags` (`Shift+Ins` 비표준 별칭 거부; 경로 A 채택 시 `PasteShortcut`·붙여넣기 이벤트 테스트를 `KEYEVENTF_UNICODE` 이벤트 검증으로 교체 — `S4`).
  4. `crates/rtt-tui/src/dictate.rs` `truncate_preview_*` / `format_cost_usd_*` (미리보기·비용 함수 제거 → FIFO 순서·상태 출력 테스트로 교체).
  5. `crates/rtt-stt/src/dictate.rs` `accumulator_joins_*` (481행 `acc.preview()`), `accumulator_one_way_translation_*` (508–521행 공백 추정), `run_utterance_session_*` (614–630행 미리보기 콜백) → 미리보기 제거 + Phase 0 실응답 기준 토큰 결합 + `original && !translation` 오류 테스트로 교체.

---

## 5. 회귀 테스트 및 실기기 인수 계획

### 5.1 자동 회귀 테스트 (P0/P1)

| 대상 크레이트 | 테스트 시나리오 | 대응 |
|---|---|---|
| `rtt-stt` (`dictate.rs`) | `audio_closed=true` + 비어 있지 않은 `buffered` 정상 전사; 20/40/60/80ms 잔여 부분 PCM 길이 검증 | B1 |
| `rtt-stt` (`dictate.rs`) | EOF 전 Close, EOF 후 오류, `finished` 미수신 정체, interim-only 끊김 → 모두 `Err`; 0ms·무음 정상 `finished` → 빈 `Ok` | B2, P11, S2 |
| `rtt-stt` (`dictate.rs`) | `--to en`에서 비공백 `original + none`(번역 누락) → `Err`; `none` 단독 → `Ok`; Phase 0 실응답 형식 혼용 결합 | P11, S3 |
| `rtt-stt` (`dictate.rs`) | 지속 `WouldBlock` 중 프레임 드레인·중복 전송 0건; 빈 `ws.flush()`·Ping/Pong이 무진행 타이머를 갱신하지 않음; `audio_closed` 진입 시 기준 시각 초기화; 15초 무진행 탈출 | B7, P9, D8 |
| `rtt-stt` (`dictate.rs`) | 연결·스트리밍·EOF 대기 중 `StopToken` → 500ms 내 `Cancelled` | B3, P7 |
| `rtt-audio` (`meter.rs`, `activity.rs`) | `MicOnly` 정상 스트림, `AudioRing` 오버플로 감지, `sync_channel` `Full` 감지, `MicOnly` 종료 직전 잔여 링 드레인 및 `<20ms` `flush_tail` 방출, 기존 `Full`/`SystemOnly` 채널 수명 회귀 0건 | B7, P10, D9 |
| `rtt-runtime` (`dictate.rs`) | 조기 실패 감지, `stop_capture` join 후 `capture_lost`/`pending_failure`가 `audio_ms == 0`보다 우선, 공유 `StopToken` 500ms 내 취소 | B3, B7, D9 |
| `rtt-uicommon` (`hotkey.rs`) | 다중 주 키 거부(`ctrl+a+b`), `start_hold`에서 `stop` 시 `on_release` 미호출, 연속 `WM_HOTKEY` 미드레인 | B3, B6, B8 |
| `rtt-uicommon` (`inject.rs`, 필요 시 `clipboard.rs`) | `TargetIdentity` 조회 실패(`0 == 0` 불가)·불일치 시 거부; 수정키 유지 중 취소 대신 해제 대기 후 주입 + Enter 직전 수정키 재검사; 원본 개행 거부(`--submit` 무관); `is_shutdown_requested` 즉시 반영; 별도 서브프로세스 `ConsoleCtrlGuard` 설치·`Ctrl+C`·해제 검증. *(경로 A)* `KEYEVENTF_UNICODE` 서로게이트 쌍 포함 이벤트 검증, `SendInput` 부분 삽입 시 Enter·재전송 없음, 6,000 UTF-16 장문 정상 허용. *(경로 B)* 2단계 포맷 분류(DIB·DIBV5·합성 `CF_BITMAP`/`CF_PALETTE`·HTML·RTF·`CF_HDROP` vs `FileContents`/메타파일 `NonRestorable`), 단일 `expected_seq` 정상 복원 vs 외부 시퀀스 변경 시 복원 생략, 붙여넣기 직전 소유권 상실 시 미붙여넣기, 부분 복원 실패 → `expected_seq` 갱신 → 재시도 성공 → 다음 발화 정상 전달, 연속 2회 자체 `WM_DESTROYCLIPBOARD` 구분, Windows Terminal 및 미검증 대상 `--submit` 차단, 미소비 시 유한 대기 후 복원·오류, 종료 시 복원 성공 또는 외부 소유권 상실 후 `clipboard_pump` 종료 | P1–P8, D2–D7, D11, R2–R5, S2, S4 |
| `rtt-tui` (`cli.rs`, `dictate.rs`) | `MOD_NOREPEAT` 제거 후 단독 `enter`·`ctrl+c`·(경로 B) 활성 `--paste` 충돌 거부; `--toggle`/`--ptt`/`--topic` 거부; 두 번째 PTT 500ms 이상 유지 중 첫 번째 결과 FIFO 정상 전달; 합성 미터/WS 기반 전체 CLI 루프 `StopToken` 500ms 내 종료 측정 | B3, B6, B8, D7, D10, P8, P12 |

### 5.2 수동 실기기 인수 항목 (Phase 0 + 구현 완료 후)

1. 격리된 테스트 환경에서 Windows Terminal(PowerShell·Claude Code·Codex) 및 메모장·VS Code에 한·영 혼용 발화 입력(한글 IME `한`/`A` 양쪽).
2. `--submit` 시 텍스트 완료 후 Enter 순서 확인(경로 B 채택 시 Windows Terminal 및 미검증 대상에서 Enter 스킵 확인).
3. 동일 제목 Windows Terminal 탭 전환 및 셸/에이전트의 정상 창 제목 변경 중 발화 입력 확인.
4. 연속 토글 및 연속 Push-to-Talk(두 번째 키 1초 이상 유지 중 첫 번째 발화 도착).
5. 다중 행·6,000 UTF-16 장문 경계 동작 확인.
6. *(경로 B 채택 시)* 스크린샷(`Win+Shift+S`), Explorer 파일 복사, 브라우저 HTML 복사, VS Code 다중 커서 복사 상태에서 발화 전후 클립보드 원본 보존 + 경쟁 클립보드 모니터 지연 읽기 및 미소비 비편집 창 동작 확인.

---

## 6. 실행 순서 (`S1`)

1. **Phase 0 (선행 독립 실증 — C-CCR 승인 전 진행 가능)**: 2.1절 실증표 작성 + Soniox `--to` 혼용 실응답 확인 → 2.1절 우선순위 규칙(`R1`)에 따라 경로 확정.
2. **소유자 확인 & C-CCR 승인**: 확정 경로에 해당하는 2.5절 C-CCR(`C-RT 2·5·6`, 경로 B 시 A4 부분 제공 범위 포함)에 대해 W0 승인 획득.
3. **Wave 1 (오디오·STT·Win32 주입 코어)**: `rtt-audio/src/meter.rs`·`activity.rs`, `rtt-stt/src/dictate.rs`·`stream.rs`, `rtt-uicommon/src/hotkey.rs`·`inject.rs`(경로 B 확정 시 `clipboard.rs`) 구현 + 단위 테스트.
4. **Wave 2 (런타임·CLI·통합 검증)**: `rtt-runtime/src/dictate.rs`, `rtt-tui/src/cli.rs`·`dictate.rs`·`main.rs` 구현 → `scripts/check.ps1` `ALL CHECKS PASSED` → `codex-dictate-review` 최종 코드 델타 검수 → 실기기 인수 확인.

---

## 7. Phase 0 실증 결과 기록 (2026-12-23, Windows 11 26H2)

1. **Soniox `--to en` 한·영 혼용 실응답 (`stt-rt-v6`)**:
   - 한국어·영어·한국어 혼용 발화에서 `[translation]` 및 `[none]` 토큰 모두 Soniox가 선행 공백을 자체 포함해 반환함.
   - 별도 공백 추정 없이 단순 연결만으로 `"Please refactor that code. Please check hot.rs and inject.rs. Please run it through testing."` 생성 확인.
2. **후보 A (`SendInput(KEYEVENTF_UNICODE)`) — Windows Terminal (`CASCADIA_HOSTING_WINDOW_CLASS`) 실측**:
   - 최초 12,002-이벤트 단일 `SendInput` 호출 시 Win32 입력 큐 상한 초과로 장문 잘림·섞임 발생, 서로게이트 쌍 `[hi_down, hi_up, lo_down, lo_up]` 순서에서 이모지 누락 확인.
   - **32 UTF-16 단위 청크 + 10ms 페이싱** 및 **서로게이트 쌍 `[hi_down, lo_down, hi_up, lo_up]`** 으로 수정 후 재실측 결과 **4/4 `exact_match=True` (`PASS`)**:
     - 영문 IME `A` (`imeMode=0`): `50/50` UTF-16 일치 + 후행 Enter 정상
     - 한글 IME `한` (`imeMode=1`): `49/49` UTF-16 일치 + 후행 Enter 정상 (자모 분리 0건)
     - 서로게이트 쌍 이모지(`🚀`): `17/17` UTF-16 일치 + 후행 Enter 정상
     - 6,000 UTF-16 장문: `6000/6000` UTF-16 일치 + 후행 Enter 정상 (붙여넣기 경고 팝업 없음, 클립보드 무접촉)
     - 실시간 대화형 PowerShell (`imeMode=1`): `98/98` 한글·영문 혼용 원문 일치
     - `TargetIdentity`: `gti_ok=True`, 비영 `focus_hwnd` 정상 조회
3. **채택 결정**: 핵심 터미널 대상에서 클립보드 무접촉·Enter 순서 일치가 실증된 **경로 A (청크 `KEYEVENTF_UNICODE`)** 를 채택하고, 경로 B(클립보드 스냅샷/복원·`HWND_MESSAGE`·`clipboard_pump`·`--paste`)는 구현 범위에서 제외한다. *(Claude Code/Codex TUI·메모장·VS Code는 최종 `rtt dictate` 바이너리에서 실기기 확인 예정.)*
