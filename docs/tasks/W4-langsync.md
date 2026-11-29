# W4 추가 과제 — F10 언어 칸과 Settings 언어 어긋남 (langsync, annot M1과 같은 브랜치)

원인(오케스트레이터 확인): `open_settings()`가 열린 F10 언어 칸(`live.lang_panel`)을 닫지 않는다. 칸은 열릴 때 값을 들고 있어서, Settings에서 바꾼 언어가 F10 칸 Enter로 옛 값으로 되돌아갈 수 있다. 칸이 열린 동안 `apply_languages_update`도 칸 값을 고치지 않는다.

- LS-1 `open_settings()`는 `live.lang_panel`을 `None`으로 만든다(적용하지 않고 닫음).
- LS-2 `apply_languages_update`: 칸이 열려 있으면 `original_caption`/`original_target`을 새 값으로 바꾼다. 사용자가 칸 안에서 고르지 않은 값(`selected == 이전 original`)은 `selected`도 새 값으로 바꾼다. 고른 값은 그대로 둔다.
- LS-3 테스트(새 파일 `langsync_tests.rs`):
  1. F10 칸 열기 → F1 → Settings에서 target 변경(Languages 갱신) → 팝업 닫기 → 칸이 닫혀 있고, 이어서 F10 Enter를 해도 SetTarget(옛 값)이 나가지 않는다.
  2. 칸이 열린 채 Languages 갱신이 오면 칸 표시가 새 값이 되고 Enter가 명령을 보내지 않는다.
  3. 칸에서 직접 고른 값은 Languages 갱신 뒤에도 유지되고 Enter로 그 값이 나간다.
- 소유: `screens/live/keys.rs`(lang panel), `screens/live/mod.rs`(`apply_languages_update`), `state/mod.rs`의 `open_settings` 한 줄. 기존 테스트·캡처 diff 0.
- 보고: annot M1 보고에 함께 적는다(`langsync` 절).
