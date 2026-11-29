# W2 지시서 — 죽은 함수 지우기, rtt-tui 밖 crate (deadcode)

- worktree는 `C:\Users\user\source\RTT\.worktrees\dc2`이다. 브랜치 `rtt/w2-deadcode`를 지금 main에서 만든다.
- 읽을 것: `docs/deadcode-plan.md` 전체, `docs/tasks/COMMON.md`. COMMON.md에서는 작업 위치, 이 PC 규칙, 커밋, 보고 부분을 따른다. 소유표는 계획서 4장을 따른다.
- 보고 첫 줄: `[W2] DEADCODE <결과> commit=<hash>`

## 할 일

1. 시작 보고를 보낸다.
2. 계획서 부록 A.2의 53개를 C-1대로 지운다. 대상 crate는 rtt-audio, rtt-captions, rtt-notes, rtt-pipeline, rtt-runtime, rtt-session, rtt-store다.
3. C-2 재수출 정리. 아래 이름만 목록에서 뺀다.
   - `crates/rtt-captions/src/source.rs:16`: `current_caption_locale`. `installed_caption_locales`는 남긴다.
   - `crates/rtt-captions/src/lib.rs:32`: `current_caption_locale`. `current_caption_locale_with`는 남긴다.
   - `crates/rtt-session/src/lib.rs:19`: `resolve_default_sessions_dir`. `default_sessions_dir`는 남긴다.
4. C-3 연쇄 정리는 부록 B.2에 있는 두 가지뿐이다.
   - `crates/rtt-store/src/lib.rs:13`의 `std::collections::BTreeMap` import를 지운다.
   - `crates/rtt-audio/src/encoder.rs`에서 `StreamingFlacWriter`의 `sample_rate` 필드(:59)와 초기화(:162)를 지운다. `new`의 시그니처는 바꾸지 않는다. 같은 파일 :342 이후에 있는 다른 구조체의 `sample_rate` 필드는 건드리지 않는다.
5. C-5 완료 조건을 확인한다. `reports/W2-deadcode.md`(C-6)를 쓰고 커밋한 뒤 완료 보고를 보낸다.

## 지킬 것

- 계획서 C-4를 지킨다. 4장의 소유 경로 밖은 고치지 않는다. 자기 보고서는 예외다.
- `rtt-session/src/testing.rs`의 9개는 테스트 보조 코드지만 지울 대상이다. `tests/` 폴더는 고치지 않는다.
- 이름이 흔한 getter가 많다(`name`, `path`, `settings`, `history`, `data_dir` 등). 지울 함수는 부록 A.2의 `타입::이름`으로 찾는다. 같은 이름의 필드나 다른 타입의 메서드는 남긴다.
- 부록 B.2에 없는 경고나 오류가 나오면 고치지 않는다. 원문을 붙여 질문 보고한다.
