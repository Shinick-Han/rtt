# Ctrl+L로 이전 노트 표시도 치우기 (clearprev, 0.11.0에 포함)

사용자 보고 (2026-11-29): `Ctrl+L`을 누르면 Live만 비워지고, 노트 칸의 키 포인트와 요약은 남는다.

## 1. 원인 (확인한 사실)

- 엔진의 `NotesManager::on_clear_live`(`crates/rtt-pipeline/src/notes.rs`)는 지금 노트를 끝낸 뒤 빈 `NotesView`를 보낸다.
- 화면의 `is_showing_previous_note()`(`crates/rtt-tui/src/screens/live/mod.rs`)는 이렇게 동작한다.
  - `previous_note`가 있고 지금 노트가 비어 있으면 이전 노트를 대신 보여 준다.
  - 다시 켠 뒤 `Previous note`가 보이는 상태에서 `Ctrl+L`을 누르면 지금 노트가 여전히 비어 있다. 그래서 이전 노트가 그대로 남는다.
- 엔진의 `resume_candidate`도 `Ctrl+L` 뒤에 남는다. 그래서 `Ctrl+L` 뒤에 F8을 누르면 이전 노트 이어 쓰기가 시작된다.
- resume-plan은 "새 노트에 내용이 생기면 이전 노트가 사라진다"만 정했다. `Ctrl+L`에서 이전 노트를 어떻게 할지는 정하지 않았다(계획 누락).

## 2. 바뀌는 동작

- CP-1 화면: `Ctrl+L`(`clear_live`)은 `previous_note`를 `None`으로 만든다.
  - 노트 칸의 스크롤, 초점, 선택은 이전 노트가 사라질 때와 같은 규칙으로 정리한다.
  - 같은 실행 안에서 이전 노트는 다시 나타나지 않는다. 나중에 `UiUpdate::PreviousNote`가 와도 무시한다.
- CP-2 엔진: `NotesManager::on_clear_live`는 `resume_candidate`를 `None`으로 만든다. 그래서 `Ctrl+L` 뒤 F8은 새 노트 요약으로 동작한다.
- CP-3: 노트 파일, Obsidian·Notion 내보내기, 회의 브리프 검토는 그대로 둔다. 이전 노트 파일은 지우지 않는다.
- CP-4: `Ctrl+L`의 나머지 동작은 지금과 같다. 지금 노트를 끝내는 것, 자동 요약, 답장 재료에서 옛 기록을 빼는 것이 여기에 들어간다.

## 3. 소유와 테스트

| 작업자 | 파일 |
|---|---|
| W2 | `crates/rtt-pipeline/src/notes.rs`(`on_clear_live` 한 줄), `crates/rtt-tui/src/screens/live/mod.rs`(`clear_live`와 `PreviousNote` 무시), 새 테스트 `crates/rtt-tui/tests/clearprev_tests.rs`, `crates/rtt-pipeline/tests/`의 새 테스트 1개 |

테스트 항목:
1. 이전 노트가 보이는 상태에서 `Ctrl+L`을 누르면 노트 칸이 빈다. 그 뒤 `PreviousNote`가 다시 와도 빈 채로 있다.
2. 엔진에 이전 노트 후보가 있을 때 `ClearLive` 뒤 `RequestSummary`를 보내면 `NoteEvent::Resumed`가 나가지 않는다.
3. 이전 노트가 없을 때 `Ctrl+L` 동작이 지금과 같다. 기존 테스트가 통과하는 것으로 확인한다.

기존 테스트와 캡처는 바꾸지 않는다. 바꿔야 하면 **고치기 전에** 목록을 보고한다.
