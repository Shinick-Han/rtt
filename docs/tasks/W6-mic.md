# W6 지시서 — 대화형 화면, F9, 상태 줄, 조립

너는 RTT 저장소의 작업자 W6다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\${dir}`, 브랜치 `rtt/w6-tui`.

읽는 순서:
1. `docs/mic-plan.md` 전체. 이 작업의 구속력 있는 명세다. 3장(계약)과 4장(규칙)이 우선한다. 특히 2.3, 3.2, 4.5.
2. 여기 없는 규칙은 `docs/session-plan.md`(U-1~U-10, 9장 R1)와 `docs/tasks/COMMON.md`를 따른다. 달라지는 점은 mic-plan 8장에 있다.
3. 이 파일.

시작할 때 `git merge main`으로 계획서를 받고, `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다(다르면 작업하지 말고 보고). 이해한 범위를 세 줄로 `progress` 보고한다.
보고 첫 줄 형식: `[W6] <단계> <한 줄 결과> commit=<해시>`. 돌려 보지 않은 것은 "미검증"이라고 쓴다. 커밋 메시지 끝에 단계를 붙인다: `(M4a)`, `(M4)`, `(M5)`.

## 소유
`crates/rtt-tui`, `crates/rtt-uicommon`(필드 추가만, 창 버전 동작 불변), `reports/W6-mic-*.md`

## M4a — M0을 기다리지 않고 바로
- 대화형 배치의 바탕 함수: 오른쪽 정렬 줄바꿈. 한글 폭 2칸, 항목 폭은 내용 폭의 80%(내림, 최소 30칸, 내용 폭보다 크면 내용 폭), 내용 폭 40 미만이면 100%. 단위 테스트까지 한다.
- 따로 보고하지 않고 M4 보고에 함께 넣는다.

## M4 — M0이 main에 들어간 뒤 (오케스트레이터가 알린다. `git merge main`)
- MU-1~MU-6, MU-8, MU-9(가짜 백엔드 demo).
- 디자인 규칙은 지금 화면 그대로다: 배경색 없음, 회색 단계로 위계, 선은 흐린 색 하나, 색은 의미 있을 때만. 말풍선·테두리·배경·이름표로 화자를 표시하지 않는다.
- MU-4의 시간 순서를 지금의 "현재 문장 칸" 구조로 지키기 어려우면, 구조를 바꾸기 전에 `question`을 보낸다.
- demo에 대화형 장면을 넣는다: 상대·나·미확인이 섞인 대화, 내 문장이 가장 최신인 경우, 마이크 녹음 중 상태 줄, 좁은 창.
- `reports/W6-mic-m4.md`(demo 실행 방법, 규칙 ↔ 테스트 표 포함) 커밋 후 `progress` 보고. 오케스트레이터가 Windows Terminal에서 화면을 확인한다.

## M5 — 다른 작업자의 결과가 main에 들어간 뒤 (오케스트레이터가 알린다)
- MU-7 조립. 마이크를 끈 상태에서 기존 통합 테스트가 전부 그대로 통과해야 한다.
- `reports/W6-mic-m5.md` 커밋 후 `completed` 보고.

## 공통
- 계약(3장)의 이름·시그니처를 바꾸지 않는다. 바꿔야 하면 `question`.
- 실제 장치(LiveCaptions, 마이크, 스피커)를 쓰는 실행은 하지 않는다. demo는 가짜 백엔드만 쓴다.
- 사용자가 실행 중인 `rtt.exe`, `rtt-tui.exe`, `LiveCaptions.exe`를 건드리지 않는다. 실제 OpenAI 호출 0회.
- push 금지. 단계가 끝나면 `scripts\check.ps1` 통과 후 보고서를 커밋하고 보고한다.
