# W1 지시서 — tui.json BOM 허용 (bom, 0.11.0에 포함)

- worktree: `C:\Users\user\source\RTT\.worktrees\w1`, 브랜치 `rtt/w1-bom`을 지금 main에서 만든다.
- 금지·커밋·check 규칙은 `docs/tasks/COMMON.md`와 같다. 보고 첫 줄: `[W1] BOM-M1 <결과> commit=<hash>`

## 문제 (오케스트레이터 확인)
`%LOCALAPPDATA%\RTT\tui.json`이 UTF-8 BOM(EF BB BF)으로 시작하면 `rtt --keys`가 `tui.json is corrupted; using defaults.`를 내고 설정 전체를 무시한다.

## 할 일
- B-1 tui.json을 읽는 모든 곳(`rtt-session/src/config.rs`의 load·parse, `update_tui_config_key` 등 키 하나를 고쳐 쓰는 경로, layout 저장 경로 — `rg -n "tui.json|TUI_CONFIG" crates`로 전부 찾는다)에서 맨 앞 BOM 한 개를 건너뛰고 파싱한다.
- B-2 고쳐 쓸 때는 BOM 없이 쓴다. 나머지 키 보존·원자적 쓰기·손상 파일 덮어쓰지 않기 규칙은 그대로다.
- B-3 새 테스트 `crates/rtt-session/tests/bom_tests.rs`: BOM 파일 읽기(keys·layout·target_language 적용), BOM 파일에 키 하나 고쳐 쓰기(다른 키 보존, 결과에 BOM 없음), BOM 뒤 내용이 진짜 손상이면 지금처럼 손상 처리.
- 기존 테스트·캡처 diff 0. 완료 보고.
