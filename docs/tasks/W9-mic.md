# W9 지시서 — LiveCaptions 마이크 옵션, 화자 판정, 런타임

너는 RTT 저장소의 작업자 W9다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\${dir}`, 브랜치 `rtt/w9-gate`.

읽는 순서:
1. `docs/mic-plan.md` 전체. 이 작업의 구속력 있는 명세다. 3장(계약)과 4장(규칙)이 우선한다. 특히 2.1, 3.2, 3.4, 4.1, 4.4.
2. 여기 없는 규칙은 `docs/session-plan.md`(G-1~G-6, 9장 R1)와 `docs/tasks/COMMON.md`를 따른다. 달라지는 점은 mic-plan 8장에 있다.
3. 이 파일.

시작할 때 `git merge main`으로 계획서를 받고, `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다(다르면 작업하지 말고 보고). 이해한 범위를 세 줄로 `progress` 보고한다.
보고 첫 줄 형식: `[W9] <단계> <한 줄 결과> commit=<해시>`. 돌려 보지 않은 것은 "미검증"이라고 쓴다. 커밋 메시지 끝에 단계를 붙인다: `(P1a)`, `(P1b)`, `(M3)`.

## 소유
`crates/rtt-captions`, `crates/rtt-pipeline`, `crates/rtt-store`, `crates/rtt-runtime`, `probes/lc-mic`, `probes/mic-drill-analyze`, `reports/W9-mic-*.md`
(`rtt-pipeline`·`rtt-captions`에 `rtt-session-core` 의존 추가 허용)

## P1a — 바로 (M0 불필요)
- search-first: LiveCaptions 설정 메뉴(`Include microphone audio`)를 UI Automation으로 다루는 기존 코드를 찾는다(LiveCaptions-Translator 등). 쓸 수 있는 부분과 라이선스를 보고서에 적는다.
- `probes/lc-mic`의 `dump` 명령(4.1 P-1의 첫 단계, `--invoke` 포함). 자막 글은 출력하지 않는다.
  - `probes/`는 워크스페이스 밖이다. `probes/g-uia`처럼 독립 cargo 프로젝트로 만든다.
  - 빌드와 가짜 트리 단위 시험까지만 한다. **실행은 하지 않는다.** 오케스트레이터가 실행해 결과를 보내 준다.
- `reports/W9-mic-p1a.md`(실행 방법 포함) 커밋 후 `progress` 보고.
- 결과를 기다리는 동안 M3을 시작한다(M0이 아직이면 M0이 필요 없는 부분부터).

## P1b — dump 결과를 받은 뒤
- `lc-mic get`, `set on|off`, `reg get`, `reg set <0-3>`, `reg restore`. 모든 명령에 `--hide`.
- CAP-1(`LiveCaptionsController`의 두 메서드) 구현.
- 빌드와 단위 시험까지만 한다. 실행은 오케스트레이터가 한다.
- `reports/W9-mic-p1b.md` 커밋 후 `progress` 보고.

## M3 — M0이 main에 들어간 뒤 (오케스트레이터가 알린다. `git merge main`)
- CAP-2~CAP-5, SP-1~SP-9, RT-1~RT-3, 일일 기록의 speaker(3.3).
- `speaker::judge` 순수 함수를 공개한다.
- RT-4: `probes/mic-drill-analyze`. 3.4 형식을 읽고 4.1 P-2의 보고 항목과 격자 탐색 결과를 낸다. 합성 기록으로 시험한다.
- 꼭 있어야 하는 테스트:
  1. SP-1 조건별 speaker(None 또는 판정)
  2. SP-3 창 계산, SP-4 판정 표(covered 50% 미만, dominance, min_voiced 경계)
  3. SP-5: speaker가 바뀔 때만 EntryUpsert
  4. SP-6: Me면 번역 요청 0건, 이미 나간 결과 버림, Me가 아니게 바뀌면 일반 규칙
  5. SP-7: 화자 접두, 마지막 Them 뒤의 Me 제외, Them이 없으면 기존 실패 문구, 판정 조건이 안 되면 바이트 동일
  6. SP-8: 기록 저장과 HistoryLoaded 복원
  7. RT-1: mic_captions_state 결정 순서, G-6 디바운스, 계측기 start/stop
  8. RT-3: take_failure → Notice 1회, 판정 중단
  9. CAP-2·3·5: 가짜 컨트롤러로 적용 시점, 같은 값 반복 적용 없음, 되돌리기, 한 번도 켜지 않으면 설정 접근 0회
  10. 마이크 끔: 기존 테스트 전부 그대로 통과, 번역 요청 수 동일
- `reports/W9-mic-m3.md`(규칙 ↔ 테스트 표 포함) 커밋 후 `completed` 보고.

## 공통
- 계약(3장)의 이름·시그니처를 바꾸지 않는다. 바꿔야 하면 `question`.
- LiveCaptions에 붙는 실행, LiveCaptions 설정을 바꾸는 실행, 마이크·스피커를 쓰는 실행은 하지 않는다. 그런 실행은 오케스트레이터가 한다.
- 사용자가 실행 중인 `rtt.exe`, `rtt-tui.exe`, `LiveCaptions.exe`를 건드리지 않는다. 실제 OpenAI 호출 0회.
- push 금지. 단계가 끝나면 `scripts\check.ps1` 통과 후 보고서를 커밋하고 보고한다.
