# W7 지시서 — 마이크 계약(M0)과 세션(M2)

너는 RTT 저장소의 작업자 W7다. 작업 폴더 `C:\Users\user\source\RTT\.worktrees\${dir}`, 브랜치 `rtt/w7-session`.

읽는 순서:
1. `docs/mic-plan.md` 전체. 이 작업의 구속력 있는 명세다. 3장(계약)과 4장(규칙)이 우선한다. 특히 2.1, 3장 전체, 4.3.
2. 여기 없는 규칙은 `docs/session-plan.md`(S-1~S-10, C-1~C-10, 9장 R1)와 `docs/tasks/COMMON.md`를 따른다. 달라지는 점은 mic-plan 8장에 있다.
3. 이 파일.

시작할 때 `git merge main`으로 계획서를 받고, `git rev-parse --show-toplevel`과 `git branch --show-current`를 확인한다(다르면 작업하지 말고 보고). 이해한 범위를 세 줄로 `progress` 보고한다.
보고 첫 줄 형식: `[W7] <단계> <한 줄 결과> commit=<해시>`. 돌려 보지 않은 것은 "미검증"이라고 쓴다. 커밋 메시지 끝에 단계를 붙인다: `(M0)`, `(M2)`.

## 소유
- `crates/rtt-session-core`, `crates/rtt-session`, `reports/W7-mic-*.md`
- `crates/rtt-core`는 M0의 3.1만.
- M0에서만 3.5 범위(생성 코드·match 보충, 임시 구현) 안에서 모든 crate를 고친다. `rtt-ui`·`rtt-app` 포함.

## M0 — 계약 (먼저, 빨리. 다른 작업자 셋이 이것을 기다린다)
- 3.1, 3.2, 3.5를 끝낸다. 3.2의 `MicCaptionsSwitch`는 실제로 동작하게 만든다(잠금 오염에도 패닉 금지).
- 동작 변경 금지. 기존 테스트는 3.5의 보충 말고는 고치지 않는다.
- 테스트:
  - `Speaker`·`MicMode` 직렬화(kebab-case) 왕복, `MicMode`의 next·parse·as_str·records·captions 표
  - `SpeakerParams` 기본값, 빠진 키가 있는 JSON 역직렬화
  - `LogEntry`·`TranscriptLine`: speaker가 None이면 직렬화 결과에 키가 없다
  - `MicCaptionsSwitch`: desired·state 왕복, 여러 스레드에서 동시에 읽고 쓰기
  - 새 trait의 object-safety: `Arc<dyn ActivityMeter>`
- `scripts\check.ps1` 통과(창 버전 crate 포함). `reports/W7-mic-m0.md` 커밋 후 `progress` 보고.
- 보고한 뒤 **기다리지 말고 M2로 간다.** 오케스트레이터가 검증해서 main에 합치고 다른 작업자에게 알린다.

## M2 — 세션
- 4.3(MS-1~MS-14)과 3.3의 파일 형식을 구현한다. 공개 API는 깨지 않게 바꾼다(2.1). `SessionController::new`는 그대로 두고 `with_mic_recorder` 빌더를 더한다.
- 꼭 있어야 하는 시나리오 테스트(가짜 Recorder 둘, 임시 폴더):
  1. 마이크 녹음을 켜고 녹음 → 정지: `part-001.flac`·`part-001.mic.flac`, session.json의 mic 항목(offset_ms, complete)
  2. 마이크 시작 실패, 마이크 녹음기 없음: 시스템 녹음은 계속, mic 항목 없음, Error 1회
  3. 녹음 중 마이크 녹음기만 죽음: 마이크 트랙만 마무리, 시스템 녹음 계속, Error 1회
  4. 녹음 중 마이크 모드 변경: records()가 바뀌면 part 분할과 Notice, 녹음↔녹음·전사는 분할 없음
  5. `record_source = microphone`: 마이크 트랙 없음, Notice 1회
  6. 게이트 표: 작업 모드 × 마이크 모드 × 재생기 열림/닫힘
  7. `Mic` 업데이트: 모드 변경, MicCaptionsState 변화, Failed일 때 Error 1회, Pending 동안 wants_tick
  8. transcript.jsonl의 speaker: 확정 뒤 speaker만 바뀌어도 다시 추가, 읽을 때 마지막 값
  9. transcript.txt 화자 접두: speaker가 있는 세션과 없는 세션(없으면 기존과 바이트 동일)
  10. 재생: 두 트랙 load_tracks와 offset, 마이크 파일이 없을 때 대체 + Notice 1회, part 전환과 SeekToLine에서도 같음
  11. 복구: `part-NNN.mic.*` 번호 계산, complete:false 마이크 트랙
  12. tui.json의 default_mic·speaker: 정상 값, 깨진 값(lag_max_ms <= lag_min_ms 포함)은 그 키만 기본값 + Notice
  13. 마이크 끔: session.json에 mic 키 없음, transcript.jsonl에 speaker 키 없음. 기존 테스트 전부 그대로 통과
- `reports/W7-mic-m2.md`(규칙 ↔ 테스트 표 포함) 커밋 후 `completed` 보고.

## 공통
- 계약(3장)의 이름·시그니처를 바꾸지 않는다. 바꿔야 하면 `question`.
- P-3 결과로 SpeakerParams 기본값을 바꾸라는 지시가 오면 그때 고친다.
- 마이크·스피커·LiveCaptions를 쓰는 실행은 하지 않는다.
- 사용자가 실행 중인 `rtt.exe`, `rtt-tui.exe`, `LiveCaptions.exe`를 건드리지 않는다. 실제 OpenAI 호출 0회.
- push 금지. 단계가 끝나면 `scripts\check.ps1` 통과 후 보고서를 커밋하고 보고한다.
