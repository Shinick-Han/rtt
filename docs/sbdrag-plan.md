# 스크롤바 끌기 (sbdrag, 0.11.0에 포함)

사용자 요청(2026-11-29): 스크롤바를 눌러 위아래로 끌어 스크롤하고 싶다. 지금은 스크롤바를 눌러도 아무것도 하지 않는다.

## 1. 지금 상태 (확인한 사실)

- 스크롤바는 `chrome::render_scrollbar`와 ratatui `Scrollbar`로 그린다. 쓰는 곳:
  - Live: 번역(`screens/live/render.rs` 두 곳), 키 포인트와 요약(`notes.rs` 세 곳), Say 목록(`say.rs`)
  - 그 밖: Sessions 목록, Player, Settings 팝업 본문, Settings 드롭다운과 목록(`dropdown.rs`, `model_picker.rs`, `destination_picker.rs`, `review_db_picker.rs`)
- 스크롤바 칸에는 따로 등록된 `HitTarget`이 없다. 그래서 누르면 칸 전체 대상(`LivePane` 등)으로 들어가 클릭이나 끌어서 선택으로 처리된다.
- 번역 칸은 맨 아래를 따라가는 중이면 스크롤바를 그리지 않는다(`!state.is_following()` 조건).

## 2. 바뀌는 동작

- SB-1: 위 모든 칸의 스크롤바 열을, 내용이 칸보다 길 때 `HitTarget::Scrollbar(ScrollTarget)`로 등록한다. 번역 칸은 맨 아래를 따라가는 중이라 막대가 안 보일 때도 그 열을 등록한다. 그 열을 눌러 위로 끌면 따라가기를 멈추고 올라간다. 칸 대상과 겹치면 스크롤바가 이긴다. 경계선(`Splitter`)과 겹치면 경계선이 이긴다.
- SB-2: 스크롤바 열을 누르면 그 자리로 바로 이동한다. 누른 채 끌면 포인터를 따라 계속 움직인다. 위치 계산은 공용 함수 하나로 한다.
  - `p = clamp(y - sb.y, 0, h-1)`
  - `scroll_top = round(p * max_scroll / (h-1))`
  - `h == 1`이면 `scroll_top = 0`
  - 맨 위 칸은 맨 위, 맨 아래 칸은 맨 끝이다.
- SB-3: 끄는 동안 포인터가 스크롤바 열이나 칸 밖으로 나가도 `y`만 써서 계속 따라간다. 버튼을 떼면 끝난다. 저장할 것은 없다.
- SB-4: 스크롤은 그 칸에 이미 있는 스크롤 함수를 써서 차이만큼 움직인다(예: `scroll_up(n)`, `scroll_down(n)`). 그래서 다음 부수 효과가 휠·키와 똑같이 일어난다.
  - 번역 칸 맨 끝에 닿으면 따라가기로 돌아간다.
  - 번역 칸 맨 위에 닿으면 옛 기록을 불러오는 기존 경로를 탄다. 중복 요청을 막는 장치도 그대로다.
  - 요약 칸의 맨 위 시작 규칙이 지켜진다.
  - 선택 유지와 하이라이트가 그대로다.
- SB-5: 스크롤바를 누르거나 끌어도 선택을 만들거나 지우지 않는다. 초점도 바꾸지 않는다. 이미 있는 선택은 그대로 남는다. 더블클릭도 특별한 동작이 없다.
- SB-6: 스크롤바 위에서 굴린 휠은 그 칸의 휠과 같다.
- SB-7: Settings 드롭다운이나 목록 안의 스크롤바를 끌어도 드롭다운이 닫히지 않는다. 고른 줄은 지금 휠과 같은 규칙을 따른다. 팝업 바깥 클릭으로 취급하지 않는다.
- SB-8: 그리는 모양은 바꾸지 않는다. 막대 글자, 색, 언제 보이는지가 지금과 같다. 그래서 기존 캡처가 같아야 한다.

## 3. 계약 (C0, W2가 먼저 넣고 오케스트레이터가 바로 main에 합친다)

- C0-1: `hit.rs`에 `pub enum ScrollTarget { Translation, Keynotes, Summary, SayList, Sessions, Player, SettingsPopup, SettingsList }`와 `HitTarget::Scrollbar(ScrollTarget)`를 넣는다.
- C0-2: `MouseInput`에 `ScrollbarDragStart { target: ScrollTarget, y: u16 }`, `ScrollbarDragMove { y: u16 }`, `ScrollbarDragEnd`를 넣는다. `MouseTracker`가 스크롤바를 누르면 Start, 끌면 Move, 떼면 End를 낸다. 이 동안 다른 클릭이나 선택은 만들지 않는다. 끄는 중 들어온 휠은 버린다. 경계선 끌기와 같은 방식이다.
- C0-3: `chrome`에 공용 함수 `pub(crate) fn scrollbar_scroll_top(sb_area: Rect, total_lines: usize, viewport_h: usize, y: u16) -> usize`를 SB-2 공식대로 만들고 단위 테스트를 붙인다.
- C0-4: 화면마다 끌기 상태를 처리하는 갈래는 비워 둔다. 기존 동작은 바꾸지 않는다.
- 공통 규칙:
  - 프레임마다 새로 할당하지 않는다.
  - 제품 함수는 150줄 이하로 한다.
  - `too_many_arguments`를 새로 만들지 않는다.
  - 기존 테스트와 캡처는 바뀌면 안 된다. 바뀌어야 하면 **고치기 전에** 목록을 보고한다.

## 4. 소유

| 작업자 | 단계 | 파일 |
|---|---|---|
| W2 | C0 | `hit.rs`, `chrome/mod.rs`(공용 함수만), 빈 갈래 |
| W2 | M1 | `screens/live/`(`render.rs`, `notes.rs`, `say.rs`, `mouse.rs`, `mod.rs`), `chrome/mod.rs`의 프레임 없는 Live 그리기 경로, 새 테스트 `crates/rtt-tui/tests/sbdrag_live_tests.rs` |
| W3 | M1 | `screens/sessions/`, `screens/player/`, `screens/settings/`(팝업 본문, `dropdown.rs`, 목록 세 개), 새 테스트 `crates/rtt-tui/tests/sbdrag_other_tests.rs` |

- `state/mod.rs`에서 마우스 입력을 나눠 보내는 한 곳만 두 작업자가 함께 쓸 수 있다. 각자 자기 화면 갈래만 넣는다. 충돌은 오케스트레이터가 푼다.
- 버전은 0.11.0 그대로다. README의 마우스 설명에 "스크롤바를 눌러 끌기" 한 줄을 더한다. W2가 맡는다.

## 5. 테스트 (가상 화면·합성 마우스 이벤트만)

W2:
1. 번역 칸에서 따라가는 중에 스크롤바 열 맨 아래를 누르고 위로 끈다. 따라가기가 풀리고 `scroll_top`이 공식과 맞으며, 다시 그린 막대가 포인터 행 ±1에 있다.
2. 맨 끝까지 내리면 따라가기로 돌아간다.
3. 맨 위에 닿으면 옛 기록 요청이 한 번 나간다.
4. 키 포인트, 요약, Say 목록 칸도 같다. 요약 막대를 끌어도 키 포인트 칸은 움직이지 않는다.
5. 끄는 중 포인터가 칸 밖으로 나가도 `y`를 따른다.
6. 이미 있는 선택은 그대로 남는다. 초점도 그대로다.
7. 끄는 중 들어온 휠은 버린다.
8. 경계선 열은 여전히 경계선 끌기로 동작한다.

W3:
1. Sessions, Player, Settings 팝업 본문, 드롭다운, 모델 목록 각각에서 누르면 그 자리로 이동하고, 끌면 따라가며, 떼면 끝난다.
2. 드롭다운을 끌어도 닫히지 않는다. 팝업도 닫히지 않는다.
3. 기존 클릭과 휠 동작은 그대로다.

## 6. 진행

1. W2가 C0을 하고 보고한다. 오케스트레이터가 **바로** main에 합치고 W2와 W3에게 알린다.
2. W2와 W3가 M1을 병렬로 한다.
3. 오케스트레이터가 합친 뒤 다음을 한다.
   - check
   - 배포 빌드, check-imports, npm-smoke
   - 이 PC에 설치하고 사용자에게 확인받기
