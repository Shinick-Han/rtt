# Settings 팝업 · 드롭다운 계획서 (setpop)

- 날짜: 2026-11-29, 기준 main. `docs/notesplit-plan.md`와 **같은 라운드**(0.11.0), 작업자 W3 1명이 맡는다.
- 사용자 요청: Settings를 탭으로 둘 이유가 별로 없다 → 팝업으로. 세부 항목은 드롭다운이면 더 편하겠다.

## 1. 목표

1. 탭 줄에서 `Settings`를 뺀다: `Live · Sessions`(재생 중이면 `Live · Sessions · Player`). `Tab`/`Shift+Tab`은 남은 탭만 돈다.
2. 어느 탭에서든 `F1`(바꿀 수 있는 동작 `settings`)이나 위 테두리 오른쪽 끝의 `Settings` 글자를 누르면 **가운데 팝업**으로 지금 Settings 내용(API·Language·Notes·버전 줄)이 열린다. `Esc` 또는 팝업 밖 클릭으로 닫는다. 다시 `F1`을 눌러도 닫힌다.
3. 고르는 항목은 **드롭다운**: 항목에서 `Enter`(또는 클릭) → 그 줄 바로 아래(공간이 없으면 위)에 목록이 펼쳐지고 `↑↓`·휠로 고르고 `Enter`·클릭으로 정한다. `Esc`는 드롭다운만 닫는다.
4. 버전 0.11.0(notesplit과 함께).

범위 밖: 설정 항목 추가·삭제, 첫 실행 화면(onboarding), Live의 F10 언어 패널, 설정 값 저장 방식.

## 2. 지금 모습 (확인한 사실)

- `ActiveTab::{Live, Sessions, Player, Settings}`, `visible_tabs()`, `select_tab`, `cycle_tab`(`state/mod.rs`). 탭 줄은 `chrome/mod.rs`.
- Settings 화면: `screens/settings/` (`mod.rs` `SettingsRow` 10개, `SettingsSubView`, `render.rs`, `keys.rs`, `mouse.rs`, `key_input.rs`, `model_picker.rs`, `destination_picker.rs`, `review_menu.rs`, `review_db_picker.rs`).
  - Provider/Key: `Enter` → `KeyInput`. Del: 키 지우기 확인.
  - 모델 3줄: `Enter` → `LoadingModels` → `ModelPicker`(줄 아래로 펼침).
  - Caption language / Translate to: `← →`로 바로 돌리거나 `LangEdit`.
  - Live notes: 켜기/끄기. Export to: `LoadingDestinations` → `DestinationPicker`. Review: `ReviewMenu`, `LoadingReviewDatabases` → `ReviewDbPicker`.
- 글자 입력 중 판단 `settings.captures_all_keys()`, 붙여넣기는 Settings 탭의 키 입력에서만, 마우스는 `active_tab == Settings`일 때 `settings/mouse.rs`.
- 빈 F키: F1, F11(터미널 전체 화면이라 피함), F12. F5·F6은 Sessions.

## 3. 계약

### 3.1 상태와 열고 닫기

- `TuiState::open_settings()`, `close_settings()`, `is_settings_open() -> bool`. 열 때 `selected_row`는 지난번 위치 유지, `sub_view = Overview`. 닫을 때 열려 있던 하위 화면(키 입력·드롭다운·불러오는 중)은 지금 `Cancel`과 같은 정리를 한다(입력 중인 키는 버린다).
- `ActiveTab::Settings`는 없앤다(또는 `visible_tabs`에서 빼고 어디서도 선택되지 않게). 코드에서 `active_tab == Settings`로 판단하던 곳은 모두 `is_settings_open()`으로 바꾼다: 키 처리 순서, `captures_all_keys`, 붙여넣기, 마우스, 안내 줄, `Ctrl+C` 규칙(글자 입력 중일 때만 종료, keep-plan 3.5 그대로).
- 팝업이 열려 있으면 **키·마우스는 모두 팝업이 먼저 받는다**. 팝업이 안 쓰는 키는 버린다(뒤 탭으로 새지 않는다). 예외: `q`는 팝업이 글자 입력 중이 아니면 지금처럼 종료.
- 뒤 화면(Live 등)은 계속 갱신되고 그려진다(자막이 멈추지 않는다). 팝업은 그 위에 덮어 그린다.
- 새 바꿀 수 있는 동작 `settings` 기본 `F1`(12번째). `key_config.rs` 표·충돌 검사·`rtt --keys`·키맵 불변식 I-1~I-3에 넣는다.
- 위 테두리: 탭 이름들 오른쪽, 테두리 끝 쪽에 `Settings` 글자(흐린 색, 클릭 대상). 좁아서 자리가 없으면 뺀다(`F1`은 그대로).

### 3.2 팝업 모양

- 가운데. 폭 = min(78, 화면 폭 − 4), 높이 = min(내용 줄 + 2, 화면 높이 − 4). 테두리 위에 ` Settings `, 아래 테두리에 지금 Settings 안내 줄(`↑↓ Move · Enter Change · Del Delete key · Esc Close`). 내용은 지금 Overview 줄과 같은 글·같은 열(22칸 정렬), 넘치면 지금처럼 스크롤.
- 팝업 안쪽은 지운 뒤 그린다(뒤 글자가 비치지 않게). 꾸밈 없음(그림자·색 배경 없음, 지금 테마 색만).
- 화면이 너무 작으면(폭 < 40 또는 높이 < 10) 팝업이 화면 전체를 쓴다.

### 3.3 드롭다운

- 새 `screens/settings/dropdown.rs`: 그리기와 위치 계산만 하는 공용 부품.
  `DropdownView { anchor_row_y, items: &[DropdownItem { label, detail, enabled }], selected, scroll_top }` → 펼칠 사각형 계산(줄 아래 공간 우선, 모자라면 위), 최대 10줄 보이고 넘치면 스크롤바. 선택 줄 반전, `enabled == false`는 흐리게(고를 수 없음). 매 프레임 할당 새로 만들지 않기(항목 목록은 상태가 들고 있는다).
- 드롭다운으로 바꾸는 항목과 목록:
  - **Caption language**, **Translate to**: 지금 고를 수 있는 값 목록. 줄에서 `← →`로 바로 돌리는 것은 그대로 둔다. `LangEdit`은 드롭다운으로 바뀐다.
  - **Live notes**: `On` / `Off`.
  - **Provider**: 공급자 목록. 고른 뒤 동작은 지금 Provider에서 `Enter` 한 뒤의 흐름과 **같다**(그 공급자로 키 입력 화면이 열리는 등). 지금 흐름을 먼저 읽고 보고서에 적는다.
  - **모델 3줄, Export to, Review, Review DB**: 지금 picker/menu의 **상태·논리·내용 줄은 그대로**, 그리는 것만 드롭다운 부품으로(줄 아래 펼침, 같은 테두리·강조·스크롤바). 불러오는 중(`Loading…`)은 드롭다운 자리에 한 줄로.
  - **Key**: 드롭다운 아님. 지금 키 입력 그대로(팝업 안에서).
- 키: `↑↓` 이동, `PgUp PgDn Home End`, `Enter` 정함, `Esc` 드롭다운만 닫기. 마우스: 항목 클릭 = 정함, 휠 = 스크롤, 드롭다운 밖 클릭 = 드롭다운만 닫기(팝업은 그대로).

## 4. 소유 (W3)

| 단계 | 내용 | 소유 파일 |
|---|---|---|
| M1 | 3.1~3.3, README(Settings 설명·Keys 표 `settings`·탭 설명), 기존 Settings 캡처를 팝업으로 다시 찍어 보고서에 | `screens/settings/`(새 `dropdown.rs`), `state/mod.rs`의 탭·설정 열기 부분, `chrome/`(탭 줄·안내 줄), `keymap.rs`, `key_config.rs`, `runner.rs`(붙여넣기 갈래), `hit.rs`의 설정 갈래, README의 Settings·Keys 부분 |

- notesplit의 W1·W2와 겹칠 수 있는 파일: `keymap.rs`, `hit.rs`, `state/mod.rs`, README. W3는 **설정·탭 갈래만** 더하고 다른 줄은 고치지 않는다. 충돌은 오케스트레이터가 둘 다 살린다. 버전 올리기는 notesplit W1이 한다(W3는 손대지 않음).

## 5. 규칙

- Settings 화면 캡처와 Settings를 탭으로 여는 기존 테스트는 바뀔 수밖에 없다. **고치기 전에** 바뀌는 테스트 파일·이름 목록과 바꾸는 방식(예: `set_active_tab(ActiveTab::Settings)` → `open_settings()`)을 보고하고, 단언은 지우지 말고 같은 뜻으로 옮긴다. Live·Sessions·Player 캡처는 위 테두리 `Settings` 글자 말고는 바뀌면 안 된다(탭 줄에서 `· Settings`가 빠지고 오른쪽에 `Settings`가 생기는 것은 예상된 변경, 보고서에 전후 한 줄씩).
- 설정 값의 저장·검증·적용 코드(`rtt-session` apply 경로)는 바꾸지 않는다. 화면과 입력만.
- 제품 함수 150줄 이하, `too_many_arguments` 새로 추가 금지.
- 창 띄우기, 실제 장치·LLM·노트 CLI 호출 금지. 사용자 데이터 폴더 금지. `npm publish`·`npm login`·push 금지.

## 6. 테스트 (최소)

- F1·테두리 클릭으로 열기, Esc·밖 클릭·F1로 닫기, `settings` 키 바꾸기·충돌. 열려 있을 때 뒤 탭으로 키가 새지 않음(예: F2·n·Enter), `q` 종료 규칙, 글자 입력 중 `Ctrl+C`.
- 탭 순환에 Settings 없음, Player 열림/닫힘.
- 드롭다운: 위치(아래/위), 10줄 넘는 목록 스크롤, 흐린 항목 못 고름, Enter·클릭으로 정함, Esc는 드롭다운만, 밖 클릭.
- 항목별: 언어 두 줄(← → 바로 돌리기 유지), Live notes, Provider 뒤 흐름이 지금과 같음, 모델·Export·Review 목록이 드롭다운으로 같은 값을 냄(같은 `SettingsApply`/명령).
- 팝업 열린 채로 자막 갱신이 뒤 화면에 그려짐. 작은 화면 전체 쓰기.
- 80×24·52×16·120×30 캡처: 팝업 Overview, 언어 드롭다운, 모델 드롭다운, 키 입력.

## 7. 정할 것 (기본안)

- S-1: 여는 키 `F1`(바꿀 수 있음) + 위 테두리 `Settings` 클릭.
- S-2: 팝업이 열려 있어도 자막·번역은 뒤에서 계속 돈다.
- S-3: 언어 줄의 `← →` 바로 돌리기는 남긴다.
