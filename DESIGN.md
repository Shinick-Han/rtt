# Design System — RTT (R4-B, Type-Led)

- 상태: **현재 구현·배포 기준** (`crates/rtt-ui/ui/main.slint`, `crates/rtt-ui/src/chrome.rs`, `crates/rtt-ui/src/format.rs`, `crates/rtt-ui/src/window_state.rs`)
- 기준 시안: [docs/reference/ui-r4/ui-mock-r4.html](file:///C:/Users/user/source/RTT/.worktrees/w5/docs/reference/ui-r4/ui-mock-r4.html) (`?dir=b`), [docs/reference/ui-r4/r4-b-type.png](file:///C:/Users/user/source/RTT/.worktrees/w5/docs/reference/ui-r4/r4-b-type.png)
- 플랫폼: Windows 11 네이티브 데스크톱 (150% DPI, Rust + Slint 1.19.1 software renderer, `fluent` 스타일)

---

## 1. 결정 이력 (기각된 안과 사용자 피드백)

1차(A·B·C), 2차(`R2-1 Cue Sheet` 앰버/시트·`R2-2 Whisper Ribbon`·`R2-3 Live Stage`), 3차(Lovable 웹 시안 3종)는 **모두 기각**되었다. 아래 사용자 피드백 원문을 거쳐 4차 시안 B(R4-B)가 최종 확정·구현되었다.

- 2차 검토 후: `"이거 AI티가 너무 많이나서 도저히 쓰기가 어려워."`
- 3차 검토 후: `"별로 안이쁜디.. 더 깔끔하고 slop같지 않은 디자인 없나"`
- 4차 검토 후: `"B로 가자"`

이후 UI를 수정할 때도 기각된 R1·R2·R3 요소(앰버 강조색, 상승 시트, 카드 상자, 드래그 경계선, 다중 지표 푸터 등)로 되돌리지 않는다.

---

## 2. 창과 네이티브 크롬

- **제목**: `"RTT"` 고정 (`FindWindowW` 단일 실행 호환).
- **크기**: 기본 `440×660` 논리 px, 최소 `360×300` 논리 px (`always-on-top`은 `config.json` 설정 따름).
- **타이틀바**: Windows 기본 프레임 유지(프레임리스 금지).
  - Win11 DWM: `DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_CAPTION_COLOR = bg`, `DWMWA_TEXT_COLOR = t3` (`chrome.rs`).
  - 타이틀바 좌측 기본 창 아이콘은 `SetWindowThemeAttribute(WTA_NONCLIENT, WTNCA_NODRAWICON | WTNCA_NOSYSMENU)`로 숨겨 `"RTT"` 글자만 표시(작업 표시줄 아이콘 및 크기 조절·최소화·최대화·Snap·항상 위 유지).
- **테마**: Windows 앱 테마(`Palette.color-scheme`)를 자동 추종하며, 앱 내 테마 전환 버튼은 두지 않는다.

---

## 3. 색 토큰 (`crates/rtt-ui/ui/main.slint`)

아래 토큰 외의 색을 임의로 추가하지 않는다.

| 토큰 | 밝은 테마 | 어두운 테마 | 용도 |
|---|---|---|---|
| `c-bg` | `#ffffff` | `#17171c` | 창 배경, 자막·하단 도크 배경, DWM 타이틀바 캡션색 |
| `c-t1` | `#191f28` | `#f2f3f5` | 현재 문장 확정 한국어, 답변 영어 문장, `"다시 추천"` 버튼 글자 |
| `c-t2` | `#4e5968` | `#aeb2ba` | 지난 문장 한국어, 현재 문장 영어, 답변 한국어, 안내/경고/`Done(None)` 원문 글자 |
| `c-t3` | `#8b95a1` | `#74777f` | 지난 문장 영어, 말하는 중 현재 한국어, `"번역 실패"`, `"오늘 $0.05"`, `"닫기"`, `"복사"`/`"복사됨"`, `"추천 중…"` 글자, DWM 타이틀바 제목색 |
| `c-line` | `#eceef1` | `#25262c` | 답변 목록 상단 `1px` 구분선 |
| `c-fill` | `#f2f4f6` | `#23242a` | 호버된 답변 행 배경, `"다시 추천"`·`"추천 중…"` 버튼 배경 |
| `c-accent` | `#3182f6` | `#3d8bfd` | 듣는 중 `"답변 추천"` 버튼 배경 전용 (글자 `#ffffff`) |
| `c-err` | `#d92d20` | `#f97066` | 오류 경고 줄 글자색 전용 (배경·테두리에 사용 금지) |

---

## 4. 글꼴·크기·굵기

- **글꼴**: 시스템 설치 `"Noto Sans KR"` (`default-font-family: "Noto Sans KR"`, 바이너리 내장 금지). 굵기 `400 / 500 / 600 / 700`을 사용한다.

| 요소 | 크기 | 굵기 | 자간 | 색 |
|---|---:|---:|---:|---|
| 지난 문장 한국어 | `15px` | `400` | `0px` | `c-t2` (미확정 시 `c-t3`) |
| 지난 문장 영어 | `12.5px` | `400` | `0px` | `c-t3` |
| 현재 문장(마지막 1건) 한국어 | `21px` | `700` | `-0.42px` (`-0.02em`) | 확정 `c-t1` / 말하는 중 `c-t3` |
| 현재 문장 영어 | `14px` | `400` | `0px` | `c-t2` |
| 번역 실패 행 한국어 (`"번역 실패"`) | `12.5px` | `400` | `0px` | `c-t3` |
| 답변 영어 문장 | `16px` | `500` | `-0.16px` (`-0.01em`) | `c-t1` |
| 답변 한국어 뜻 | `13px` | `400` | `0px` | `c-t2` |
| 답변 `"복사"` / `"복사됨"` | `12px` | `400` | `0px` | `c-t3` |
| 경고 줄 / `Done(None)` 원문 | `13px` | `400` | `0px` | 오류 `c-err` / 안내·원문 `c-t2` |
| 하단 비용 (`"오늘 $0.05"`) | `13px` | `400` | `0px` | `c-t3` |
| `"닫기"` 텍스트 액션 | `14px` | `400` | `0px` | `c-t3` |
| 하단 버튼 라벨 (`"답변 추천"` / `"다시 추천"` / `"추천 중…"`) | `15px` | `600` | `-0.15px` (`-0.01em`) | `#ffffff` / `c-t1` / `c-t3` |

---

## 5. 레이아웃과 간격

- **자막 영역 (`.log`, `vertical-stretch: 1`)**:
  - 좌우 패딩 `24px`, 항목 간격 `17px` (첫 행 상단 `12px`, 현재 마지막 행 상단 `25px` = `17 + 8px`, 마지막 행 하단 `22px`).
  - 한국어–영어 간격: 지난 문장·번역 실패 `1px`, 현재 문장 `7px`.
  - 상단 `22px` 구간 `@linear-gradient(180deg, c-bg 0%, transparent 100%)` 페이드로 잘린 줄을 부드럽게 가린다.
  - 항목이 적으면 하단 정렬(`y: max(0px, parent.height - self.content-height)`). 답변·경고·창 크기 변화로 높이가 바뀌어도 `at-bottom`이 참이면 최하단을 유지하고, 사용자가 위로 스크롤한 상태에서는 따라 내려가지 않는다.
  - 스크롤바는 마우스가 자막 영역 위에 있을 때만(`log-hover.has-hover ? as-needed : always-off`) 표시하고 가로 스크롤바는 끈다.
- **하단 도크 (`.dock`, `vertical-stretch: 0`)**: 하단 패딩 `18px`.
  - **답변 목록 (`.rep`)**: 상단 `1px` `c-line` (좌우 `20px` 인셋), 내부 패딩 위 `12px` / 아래 `10px` / 좌우 `12px`.
  - **답변 각 행**: 모서리 `10px`, 내부 패딩 상하 `9px` / 좌우 `12px` (글자는 창 가장자리에서 `24px` 정렬, 호버 배경은 좌우 `12px` 확장), 텍스트–`"복사"` 간격 `12px`, 영어–한국어 간격 `2px`. 우측 `"복사"`/`"복사됨"`은 `min-width: 34px`, `padding-top: 2px` 고정 슬롯에 두어 호버 시 줄바꿈이 흔들리지 않게 한다.
  - **경고 / 원문 줄**: `.bar` 바로 위, 패딩 위 `4px` / 오른쪽 `20px` / 아래 `10px` / 왼쪽 `24px`.
  - **하단 줄 (`.bar`)**: 높이 `42px`, 패딩 왼쪽 `24px` / 오른쪽 `20px`. 좌측 `"오늘 $0.05"`, 우측 액션 간격 `16px` (`"닫기"` + 버튼).
  - **버튼**: 높이 `42px`, 좌우 패딩 `20px`, 모서리 `12px`.

---

## 6. 상태별 표현

- **듣는 중 (`ReplyState::Idle`)**: 답변 목록 숨김, 버튼 `"답변 추천"` (`c-accent` / `#ffffff`).
- **답변 생성 중 (`ReplyState::Generating`)**: 답변 목록 숨김, 버튼 `"추천 중…"` (`c-fill` / `c-t3`, 클릭 비활성).
- **답변 표시 (`ReplyState::Done(Some)`)**: 3행 표시, 버튼 `"다시 추천"` (`c-fill` / `c-t1`), 좌측 `16px`에 `"닫기"` (`14px / c-t3`). 마우스를 올린 행만 배경 `c-fill` + 우측 `"복사"`. 클릭 시 영어를 클립보드에 복사하고 1초간 `"복사됨"` 표시. 창 포커스 상태에서 `Esc`로 닫기 가능.
- **파싱 실패 원문 (`ReplyState::Done(None)`)**: 답변 목록 없이 `.bar` 위 경고 자리에 `c-t2`로 최대 3줄(`max-height: 58px`, `word-wrap`, `overflow: elide`) 표시.
- **단일 경고 줄**: `.bar` 바로 위에 상자·배경·테두리·아이콘 없이 1줄(`overflow: elide`) 표시. 우선순위: `SourceStatus::Unavailable`(`c-err`) → `ReplyState::Failed`(`c-err`) → `SourceStatus::Starting`/`Lost`(`c-t2`) → `UiUpdate::Notice`(`c-t2`) → `Done(None)` 원문(`c-t2`) → `단축키 등록 실패`/`중간 번역 꺼짐`(`c-t2`).
- **번역 전 문장 (`Open`/`Translating` 번역 비어 있음)**: 한국어 줄 생략, 영어만 표시.
- **번역 실패 (`EntryState::Failed`)**: 한국어 자리에 `"번역 실패"` (`12.5px / c-t3`).

---

## 7. 하지 않는 것

- 카드 상자, 테두리(답변 상단 `1px c-line` 제외)를 두지 않는다.
- 상태 배지·알약(pill)·ALL-CAPS 라벨을 두지 않는다.
- 좌측 컬러 강조 막대(accent stripe)를 두지 않는다.
- 답변 목록 위에 섹션 제목·대상 문장 인용·번호(`1/2/3`)를 넣지 않는다.
- 그림자(`drop-shadow`)를 넣지 않는다.
- 애니메이션·전환 효과를 넣지 않는다.
- 듣는 중 `"답변 추천"` 버튼 외에 강조색(`c-accent`)을 쓰지 않는다.
- 기록과 답변 사이 드래그 경계선, 세션·시간당·토큰 상세 푸터, 앱 내 테마 전환 버튼, 프레임리스 창, 글꼴 파일 내장을 하지 않는다.
