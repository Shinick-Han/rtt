# RTT 실시간 화면 비우기 구현 계획서 (live-clear-plan)

대상: `rtt-tui`. 창 버전 `rtt`의 동작은 바꾸지 않는다.
작업자: W6 한 명. 이번에는 계약(`rtt-core`), 엔진(`rtt-pipeline`), 조립(`rtt-runtime`)도 W6가 고친다. 다른 작업자는 쉬는 중이라 겹치지 않는다. 오케스트레이터는 검증과 병합을 맡는다.
문서끼리 다르면 이 문서의 3장(계약)과 4장(규칙)이 우선한다. 여기 없는 것은 `docs/mic-plan.md`, `docs/session-plan.md`, `docs/tasks/COMMON.md`를 따른다.

## 1. 목표와 범위

배경(2026-11-26 사용자 요청): `rtt-tui`를 켜면 실시간 화면에 지난 실행의 문장(최근 기록 최대 300개)이 먼저 깔리고, 새 문장과 섞여 헷갈린다. 실행 중에 화면을 비울 방법도 없다.

### 1.1 넣는 것
1. **빈 화면으로 시작**: `rtt-tui`는 지난 기록을 실시간 화면에 불러오지 않는다. 오래된 기록 파일 정리는 지금처럼 한다.
2. **Ctrl+L로 비우기**: 실시간 탭에서 Ctrl+L을 누르면 그때까지의 문장이 화면에서 사라진다. 아직 끝나지 않은(말하는 중인) 문장은 남는다.
3. **F4(새 세션)도 비운다**: 지금의 새 세션 처리에 2와 같은 비우기를 더한다.
4. **답변·번역 문맥도 함께 비운다**: 비운 뒤의 답변 추천(Enter)은 비운 뒤 문장만 보고 답한다. 번역에 붙는 앞 문장 문맥도 비우기 전 것은 쓰지 않는다. 생성 중이던 답변은 취소하고 답변 칸을 닫는다.
5. **키 안내**: 실시간 탭 하단 안내 끝에 `Ctrl+L 비우기`를 붙인다.

### 1.2 넣지 않는 것
- 저장된 것은 지우지 않는다. 기록 파일(`%LOCALAPPDATA%\RTT\`), 세션 폴더의 녹음과 `transcript.jsonl`·`transcript.txt`, 비용 기록은 비우기와 무관하다.
- 녹음, 재생, 세션 상태, 모드(F3), 마이크(F9), 화자 판정은 비우기와 상관없이 그대로 이어진다.
- 창 버전 `rtt`: 지금처럼 최근 기록 300개를 불러오고, 비우기 기능도 넣지 않는다.
- 되돌리기, 확인 질문, "비웠습니다" 같은 알림 문구.

## 2. 바뀌는 곳

| 경로 | 바뀌는 것 |
|---|---|
| `crates/rtt-core` | `UiCommand::ClearLive` 추가, `CONTRACT_VERSION` 2 → 3 (3.1) |
| `crates/rtt-pipeline` | 엔진의 `ClearLive` 처리 (3.2) |
| `crates/rtt-runtime` | `AssembledRuntime::start_gated`(TUI 경로)에서만 `history_load_limit = 0` (4.1) |
| `crates/rtt-uicommon` | 필요하면 `HistoryIndex`에 메서드 추가만. 창 버전 동작 불변 |
| `crates/rtt-tui` | 키, 화면 상태, 안내, demo (3.3, 4.2~4.5) |
| `crates/rtt-ui`, `crates/rtt-app` | 고치지 않는다. 빌드·테스트가 그대로 통과해야 한다 |

## 3. 계약

### 3.1 `rtt-core`

```rust
pub enum UiCommand {
    RequestReply,
    Quit,
    /// Clears the live view. Sentences with `id < keep_from` leave the reply and
    /// translation context; nothing stored is deleted.
    ClearLive { keep_from: SentenceId },
}
```

- derive는 지금 그대로 둔다(`Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize`).
- `UiUpdate`에는 새 값을 넣지 않는다. 그래서 창 버전의 `UiUpdate` match는 고칠 필요가 없다.
- `keep_from`의 뜻: id가 이 값 이상인 문장만 "비운 뒤 문장"이다. `SentenceId`가 한 실행 안에서 1부터 늘어나고 다시 쓰이지 않는다는 기존 성질에 기댄다.

### 3.2 엔진 (`rtt-pipeline`)

`ClearLive { keep_from }`를 받으면 다음만 한다.

- **C-1** 답변 바닥값 `reply_floor = max(reply_floor, keep_from)`. 바닥값은 내려가지 않는다.
- **C-2** `collect_reply_lines`는 `id >= reply_floor`인 문장만 본다(`all`과 `fresh` 둘 다). 남는 문장이 없으면 지금의 `NO_CAPTIONS_MESSAGE` 실패 경로를 그대로 탄다.
- **C-3** 번역 문맥(`completed_closed_context`)에서 `id < keep_from`인 쌍을 뺀다. 이후 새 쌍은 지금처럼 쌓인다.
- **C-4** 생성 중인 답변이 있으면 취소하고 `UiUpdate::Reply(ReplyState::Idle)`을 보낸다. 취소된 작업의 늦은 델타·결과는 지금의 job_id 비교로 버려진다.
- **C-5** 그 밖의 상태는 건드리지 않는다.
  - 자막 비교 기준(LiveCaptions 창에 아직 남아 있는 줄)을 초기화하지 않는다. 이미 본 줄이 새 문장으로 다시 나오면 안 된다.
  - `SentenceId` 카운터를 되돌리지 않는다.
  - 비우기 전 문장의 번역 대기·진행을 취소하지 않는다. 결과는 지금처럼 `EntryUpsert`로 보내고 기록 파일에 쓴다. 세션 transcript가 이 흐름을 받으므로 끊으면 안 된다.
  - 화자 판정, 비용, 중간 번역, 예산 가드.

### 3.3 `rtt-tui` 화면 상태 (외부 계약은 아니고 테스트로 고정)

- **keep_from 계산**: 화면 줄을 시간 순으로 볼 때, 맨 끝에서부터 이어지는 `EntryState::Open` 줄들 가운데 가장 앞 줄의 id. 맨 끝 줄이 `Open`이 아니면 지금까지 받은 가장 큰 id + 1. 받은 줄이 하나도 없으면 `SentenceId(0)`.
- **화면 바닥값 `live_floor`**: 비울 때 `keep_from`으로 정하고 내려가지 않는다. `EntryUpsert`의 id가 `live_floor`보다 작으면 화면 상태를 바꾸지 않고 버린다. 늦게 도착한 번역이 지운 줄을 되살리면 안 된다.

## 4. 규칙

### 4.1 빈 화면으로 시작 (L-1)
- `AssembledRuntime::start_gated`에서만 `PipelineDeps.history_load_limit = 0`으로 둔다. 창 버전이 쓰는 `AssembledRuntime::start`는 300 그대로.
- 엔진은 지금처럼 오래된 기록을 정리(prune)한 뒤 `HistoryLoaded(빈 목록)`을 보낸다. `load_recent_history(0)`이 알림 없이 빈 목록을 돌려주는지 테스트로 확인한다.

### 4.2 Ctrl+L (L-2)
- 실시간 탭에서만 동작한다. 세션·재생 탭, 이름 바꾸기 입력, 탐색기에서는 아무 일도 하지 않는다.
- 키: Ctrl과 `l`·`L`·`ㅣ`(한글 입력 상태). Alt가 함께 눌리면 무시한다.
- 누르면 바로: 3.3대로 줄을 정리하고, 스크롤은 맨 아래 따라가기로 돌리고, 답변 칸을 닫고(선택도 초기화), `UiCommand::ClearLive { keep_from }`를 보낸다.
- 줄이 하나도 없어도 명령은 보낸다(답변 문맥 정리).

### 4.3 F4 (L-3)
- 지금의 `SessionCommand::NewSession`에 더해 4.2와 같은 비우기를 한다. 어느 탭에서 눌러도 그렇다.
- 순서는 화면 비우기 → `ClearLive` → `NewSession`. 세션 쪽 동작(녹음 중이면 끊고 새로 시작, 아니면 활성 세션 해제)은 바꾸지 않는다.

### 4.4 안내와 빈 화면 (L-4)
- 실시간 탭 하단 안내 끝에 ` · Ctrl+L 비우기`를 붙인다. 세 모드 모두. 지금 문구(`Enter 답변 · F2 녹음 · F9 마이크 · Tab 화면`, 녹음 전용의 `F2 녹음 · F9 마이크 · Tab 화면`)는 그대로 둔다.
- 폭이 좁을 때는 새 안내가 기존 안내보다 먼저 빠진다. 그 외 잘림 규칙은 지금 것을 따른다.
- 비운 뒤에는 지금의 빈 상태 표시를 그대로 쓴다. 새 문구나 알림을 만들지 않는다.

### 4.5 세션 기록 보존 (L-5)
- 러너가 `UiUpdate::EntryUpsert`를 세션 컨트롤러(`rtt-session` controller)로 넘기는 흐름은 화면 바닥값과 무관하다. id가 `live_floor`보다 작은 업데이트도 세션 쪽에는 그대로 간다.

## 5. 필수 테스트

엔진 (`crates/rtt-pipeline/tests`)
- **E-1** `ClearLive` 뒤 `RequestReply`: 답변 줄에 keep_from 이전 문장이 없다. 이후 문장이 없으면 `NO_CAPTIONS_MESSAGE`로 실패한다.
- **E-2** `ClearLive` 뒤 번역 요청의 `context`에 keep_from 이전 쌍이 없다.
- **E-3** 번역 중이던 이전 문장: `ClearLive` 뒤에도 번역이 끝나 `EntryUpsert(Done)`이 나가고 기록 파일에 저장된다.
- **E-4** `ClearLive` 뒤 같은 자막 스냅샷을 다시 넣어도 새 문장이 생기지 않는다. 이후 새 문장의 id는 이전 최대값보다 크다.
- **E-5** 생성 중 답변: `ClearLive` → `Reply(Idle)`. 늦게 온 델타·결과는 화면 업데이트를 만들지 않는다.
- **E-6** `history_load_limit = 0`: `HistoryLoaded(빈 목록)`, 기록 정리는 그대로 실행된다.
- **E-7** 바닥값 단조: 더 작은 keep_from이 와도 `reply_floor`가 내려가지 않는다.

화면 (`crates/rtt-tui`)
- **T-1** 줄이 [Done, Done, Open]일 때 Ctrl+L → Open 줄만 남고 `ClearLive { keep_from = Open 줄 id }`.
- **T-2** 모든 줄이 끝난 상태 → 빈 화면, keep_from = 최대 id + 1. 줄이 없을 때도 명령을 보낸다.
- **T-3** 비운 뒤 id < floor인 `EntryUpsert`(번역 완료) → 화면 불변. id ≥ floor → 추가.
- **T-4** Ctrl+ㅣ도 동작. 세션·재생 탭, 이름 입력, 탐색기에서는 무반응. Ctrl+Alt+L도 무반응.
- **T-5** F4 → 비우기 + `ClearLive` + `NewSession` (세 탭 각각).
- **T-6** 답변 칸이 열려 있을 때 Ctrl+L → 닫힌다.
- **T-7** 안내: 세 모드 모두 `Ctrl+L 비우기`가 있고 기존 안내 문자열도 그대로 있다. 좁은 폭에서 새 안내가 먼저 빠진다.
- **T-8** 가짜 백엔드로, 비운 뒤 id < floor인 업데이트가 세션 쪽에 전달된다.

조립
- **A-1** TUI 경로는 `history_load_limit = 0`, 창 경로는 300. 테스트로 고정하기 어려우면 보고서에 코드 위치를 적는다.
- 기존 테스트 전부 통과(`scripts\check.ps1`).

## 6. 검증 (오케스트레이터)
- diff를 읽고, `scripts\check.ps1`을 다시 돌리고, 5장 목록과 테스트를 대조한다.
- 화면 확인은 창을 띄우지 않고 TestBackend 출력으로 한다. 실제 화면 확인은 사용자 테스트 때 한다.
- 병합 후, 사용자가 진행 중인 테스트가 끝나면 설치본을 교체한다.
