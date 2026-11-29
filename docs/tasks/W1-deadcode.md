# W1 지시서 — 죽은 함수 지우기, rtt-tui (deadcode)

- worktree는 `C:\Users\user\source\RTT\.worktrees\dc1`이다. 브랜치 `rtt/w1-deadcode`를 지금 main에서 만든다.
- 읽을 것: `docs/deadcode-plan.md` 전체, `docs/tasks/COMMON.md`. COMMON.md에서는 작업 위치, 이 PC 규칙, 커밋, 보고 부분을 따른다. 소유표는 계획서 4장을 따른다.
- 보고 첫 줄: `[W1] DEADCODE <결과> commit=<hash>`

## 할 일

1. 시작 보고를 보낸다.
2. 계획서 부록 A.1의 34개를 C-1대로 지운다.
3. C-2 재수출 정리. 아래 이름만 목록에서 뺀다.
   - `crates/rtt-tui/src/lib.rs`: `run_tui_loop`(:70), `render_destination_picker`(:92), `render_model_picker`, `render_review_db_picker`, `render_review_menu`, `render_settings_tab_content`(:93)
   - `crates/rtt-tui/src/screens/settings/mod.rs`: `render_destination_picker`(:25), `render_model_picker`(:34), `render_settings_tab_content`(:37), `render_review_db_picker`(:38), `render_review_menu`(:39)
4. C-3: 부록 B.1의 사용하지 않게 된 import를 지운다. 대상 파일은 다음 다섯 개다.
   - `screens/sessions/mod.rs`
   - `screens/settings/destination_picker.rs`
   - `screens/settings/model_picker.rs`
   - `screens/settings/review_db_picker.rs`
   - `screens/settings/review_menu.rs`
5. C-5 완료 조건을 확인한다. `reports/W1-deadcode.md`(C-6)를 쓰고 커밋한 뒤 완료 보고를 보낸다.

## 지킬 것

- 계획서 C-4를 지킨다. `crates/rtt-tui/src` 밖은 고치지 않는다. 자기 보고서는 예외다.
- `fake_backend.rs`의 9개는 테스트 보조 코드지만 지울 대상이다. `crates/rtt-tui/tests/`와 `examples/`는 고치지 않는다.
- 이름이 흔한 메서드가 많다(`theme`, `kind`, `drives`, `empty`, `problems`, `purpose` 등). `TuiState`는 impl이 여러 파일에 나뉘어 있다. 지울 함수는 부록 A.1의 파일과 `타입::이름`으로 찾는다. 같은 이름의 필드나 다른 타입의 메서드는 남긴다.
- 부록 B.1에 없는 경고나 오류가 나오면 고치지 않는다. 원문을 붙여 질문 보고한다.
