#[cfg(test)]
use std::time::Instant;

use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use rtt_core::{
    CaptionLocale, Destination, Lang, ModelInfo, ModelKind, ModelPurpose, NotesExport, Price,
    Provider, ReviewDatabase,
};
use rtt_session_core::{
    CaptionLocaleState, KeyHint, KeyOrigin, LanguageStatus, SettingsCommand, SettingsStatus,
};
use time::UtcOffset;

use crate::chrome::hints::expand_hint_items;
use crate::hit::HitTarget;
use crate::keymap::{self, HintItem, KeyContext, KeyMatch, ModMatch};
use crate::screens::settings::{
    DestinationPickerState, KeyInputState, ModelPickerState, ReviewDbPickerState, ReviewMenuState,
    SettingsDropdownState, SettingsRow, SettingsSubView, KEY_REMOVE_CONFIRM_TEXT,
    REVIEW_DB_INVALID_REASON,
};
use crate::state::tests::{buffer_to_text, press, render_to_buffer};
use crate::state::{AlertLine, TuiAction, TuiState};
use crate::theme::Theme;
use crate::wrap::display_width;

fn make_settings_state() -> TuiState {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.set_theme(Theme::Dark);
    st.open_settings();
    st.set_exe_path_display(r"C:\Users\demo\bin\rtt.exe".to_string());
    st.set_settings_status(SettingsStatus {
        provider: Provider::OpenAi,
        base_url: String::new(),
        key: Some(KeyHint {
            provider: Provider::OpenAi,
            last4: "a1b2".to_string(),
            origin: KeyOrigin::Stored,
        }),
        translate_model: "gpt-4.1-mini".to_string(),
        reply_backend: rtt_core::ReplyBackend::Api,
        reply_model: "gpt-4.1-nano".to_string(),
        notes_enabled: true,
        notes_model: String::new(),
        notes_export: NotesExport::Obsidian {
            vault: "v-work".to_string(),
            vault_name: "Work".to_string(),
            folder: "Meetings".to_string(),
        },
        notes_review: true,
        soniox_key: None,
        soniox_native_translate: true,
    });
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs, CaptionLocale::JaJp],
        target: Lang::Ko,
    });
    st
}

fn row_text(buf: &ratatui::buffer::Buffer, y: u16) -> String {
    let mut row = String::new();
    let mut x = 0u16;
    while x < buf.area.width {
        let sym = buf[(x, y)].symbol();
        let w = display_width(sym).max(1) as u16;
        row.push_str(sym);
        x = x.saturating_add(w);
    }
    row.trim_end().to_string()
}

fn find_substr_x(buf: &ratatui::buffer::Buffer, y: u16, needle: &str) -> Option<u16> {
    let mut line = String::new();
    let mut cell_xs = Vec::new();
    let mut x = 0u16;
    while x < buf.area.width {
        let sym = buf[(x, y)].symbol();
        let w = display_width(sym).max(1) as u16;
        for _ in sym.chars() {
            cell_xs.push(x);
        }
        line.push_str(sym);
        x = x.saturating_add(w);
    }
    let byte_idx = line.find(needle)?;
    let char_idx = line[..byte_idx].chars().count();
    cell_xs.get(char_idx).copied()
}

fn find_row_containing(buf: &ratatui::buffer::Buffer, needle: &str) -> Option<u16> {
    (0..buf.area.height).find(|&y| row_text(buf, y).contains(needle))
}

#[test]
fn settings_overview_bottom_hints_pin_all_width_tiers_and_hits() {
    let mut st = make_settings_state();

    // Wide (80x24): full hint candidate on popup bottom border (popup y=2..21 -> bottom y=20)
    let buf_wide = render_to_buffer(&mut st, 80, 24);
    let border_y = find_row_containing(
        &buf_wide,
        "↑↓ Move · Enter Change · Del Delete key · Esc Close ─╯",
    )
    .expect("wide popup bottom border hints");
    let wide_line = row_text(&buf_wide, border_y);
    assert!(
        wide_line.contains(" ↑↓ Move · Enter Change · Del Delete key · Esc Close ─╯"),
        "unexpected wide settings border hints: {wide_line}"
    );
    let hit_up = find_substr_x(&buf_wide, border_y, "↑").expect("up hint");
    let hit_down = find_substr_x(&buf_wide, border_y, "↓").expect("down hint");
    let hit_enter = find_substr_x(&buf_wide, border_y, "Enter").expect("enter hint");
    let hit_del = find_substr_x(&buf_wide, border_y, "Del").expect("del hint");
    let hit_esc = find_substr_x(&buf_wide, border_y, "Esc").expect("esc hint");
    assert_eq!(
        st.hit_map().hit(hit_up, border_y),
        Some(HitTarget::Key(KeyCode::Up))
    );
    assert_eq!(
        st.hit_map().hit(hit_down, border_y),
        Some(HitTarget::Key(KeyCode::Down))
    );
    assert_eq!(
        st.hit_map().hit(hit_enter, border_y),
        Some(HitTarget::Key(KeyCode::Enter))
    );
    assert_eq!(
        st.hit_map().hit(hit_del, border_y),
        Some(HitTarget::Key(KeyCode::Delete))
    );
    assert_eq!(
        st.hit_map().hit(hit_esc, border_y),
        Some(HitTarget::Key(KeyCode::Esc))
    );

    // Medium (52x16): popup width 48 drops Del Delete key
    let buf_med = render_to_buffer(&mut st, 52, 16);
    let med_y = find_row_containing(&buf_med, "↑↓ Move · Enter Change · Esc Close ─╯")
        .expect("medium popup bottom border hints");
    let med_line = row_text(&buf_med, med_y);
    assert!(
        med_line.contains(" ↑↓ Move · Enter Change · Esc Close ─╯"),
        "unexpected medium settings border hints: {med_line}"
    );

    // Narrow (40x12): popup width 36 drops labels to "Enter · Esc"
    let buf_narrow = render_to_buffer(&mut st, 40, 12);
    let narrow_y = find_row_containing(&buf_narrow, " Enter · Esc ─╯")
        .expect("narrow popup bottom border hints");
    let narrow_line = row_text(&buf_narrow, narrow_y);
    assert!(
        narrow_line.contains(" Enter · Esc ─╯"),
        "unexpected narrow settings border hints: {narrow_line}"
    );
    let n_enter = find_substr_x(&buf_narrow, narrow_y, "Enter").expect("narrow enter");
    let n_esc = find_substr_x(&buf_narrow, narrow_y, "Esc").expect("narrow esc");
    assert_eq!(
        st.hit_map().hit(n_enter, narrow_y),
        Some(HitTarget::Key(KeyCode::Enter))
    );
    assert_eq!(
        st.hit_map().hit(n_esc, narrow_y),
        Some(HitTarget::Key(KeyCode::Esc))
    );
}

#[test]
fn settings_key_input_subview_pins_in_pane_hints_and_hits() {
    let mut st = make_settings_state();
    st.settings_tab_mut().sub_view = SettingsSubView::KeyInput(KeyInputState::new());

    let buf = render_to_buffer(&mut st, 80, 24);
    let popup_bottom_line = row_text(&buf, 21);
    assert!(
        popup_bottom_line.contains(&format!("╰{}╯", "─".repeat(74))),
        "KeyInput must leave popup bottom border empty: {popup_bottom_line}"
    );

    let hint_y = find_row_containing(&buf, "Enter OK").expect("in-pane key input hint row");
    let hint_line = row_text(&buf, hint_y);
    assert!(
        hint_line.contains("Enter OK   ←→ Provider   Esc Cancel"),
        "unexpected key input hints: {hint_line}"
    );
    let x_enter = find_substr_x(&buf, hint_y, "Enter").expect("Enter");
    let x_ok = find_substr_x(&buf, hint_y, "OK").expect("OK");
    let x_left = find_substr_x(&buf, hint_y, "←").expect("Left");
    let x_right = find_substr_x(&buf, hint_y, "→").expect("Right");
    let x_esc = find_substr_x(&buf, hint_y, "Esc").expect("Esc");
    let x_cancel = find_substr_x(&buf, hint_y, "Cancel").expect("Cancel");

    assert_eq!(
        st.hit_map().hit(x_enter, hint_y),
        Some(HitTarget::Key(KeyCode::Enter))
    );
    assert_eq!(
        st.hit_map().hit(x_ok, hint_y),
        Some(HitTarget::Key(KeyCode::Enter))
    );
    assert_eq!(
        st.hit_map().hit(x_left, hint_y),
        Some(HitTarget::Key(KeyCode::Left))
    );
    assert_eq!(
        st.hit_map().hit(x_right, hint_y),
        Some(HitTarget::Key(KeyCode::Right))
    );
    assert_eq!(
        st.hit_map().hit(x_esc, hint_y),
        Some(HitTarget::Key(KeyCode::Esc))
    );
    assert_eq!(
        st.hit_map().hit(x_cancel, hint_y),
        Some(HitTarget::Key(KeyCode::Esc))
    );

    // Styles: key cells use body(), label/separator cells use muted().
    let theme = Theme::Dark;
    assert_eq!(buf[(x_enter, hint_y)].fg, theme.body().fg.unwrap());
    assert_eq!(buf[(x_ok, hint_y)].fg, theme.muted().fg.unwrap());
    assert_eq!(buf[(x_left, hint_y)].fg, theme.body().fg.unwrap());
    assert_eq!(buf[(x_esc, hint_y)].fg, theme.body().fg.unwrap());
}

#[test]
fn settings_model_picker_subview_pins_inline_and_notes_hints_and_hits() {
    let models = vec![
        ModelInfo {
            id: "gpt-4.1-mini".to_string(),
            kind: ModelKind::Chat,
            suggested: true,
            price: Some(Price {
                input: 0.40,
                cached_input: 0.10,
                output: 1.60,
            }),
        },
        ModelInfo {
            id: "gpt-4.1-nano".to_string(),
            kind: ModelKind::Chat,
            suggested: false,
            price: None,
        },
    ];

    // 1. Inline under TranslateModel
    let mut st = make_settings_state();
    st.settings_tab_mut().selected_row = SettingsRow::TranslateModel;
    st.settings_tab_mut().sub_view = SettingsSubView::ModelPicker(ModelPickerState::new(
        ModelPurpose::Translate,
        false,
        models.clone(),
        2,
        Some("gpt-4.1-mini"),
    ));
    let buf = render_to_buffer(&mut st, 80, 24);
    let text = buffer_to_text(&buf);
    assert!(text.contains("Translation model  _"));
    assert!(text.contains("Type to filter"));
    assert!(text.contains("2 chat models · 2 speech-to-text models (for future use)"));

    let hint_y = find_row_containing(&buf, "Test and select").expect("model picker hint row");
    let hint_line = row_text(&buf, hint_y);
    assert!(
        hint_line.contains("↑↓ Select   Enter Test and select   Esc Close"),
        "unexpected model picker hints: {hint_line}"
    );
    let x_up = find_substr_x(&buf, hint_y, "↑").expect("Up");
    let x_down = find_substr_x(&buf, hint_y, "↓").expect("Down");
    let x_enter = find_substr_x(&buf, hint_y, "Enter").expect("Enter");
    let x_esc = find_substr_x(&buf, hint_y, "Esc").expect("Esc");
    assert_eq!(
        st.hit_map().hit(x_up, hint_y),
        Some(HitTarget::Key(KeyCode::Up))
    );
    assert_eq!(
        st.hit_map().hit(x_down, hint_y),
        Some(HitTarget::Key(KeyCode::Down))
    );
    assert_eq!(
        st.hit_map().hit(x_enter, hint_y),
        Some(HitTarget::Key(KeyCode::Enter))
    );
    assert_eq!(
        st.hit_map().hit(x_esc, hint_y),
        Some(HitTarget::Key(KeyCode::Esc))
    );

    // 2. Notes model dropdown
    let mut st_notes = make_settings_state();
    st_notes.settings_tab_mut().selected_row = SettingsRow::NotesModel;
    st_notes.settings_tab_mut().sub_view = SettingsSubView::ModelPicker(ModelPickerState::new(
        ModelPurpose::Notes,
        false,
        models,
        0,
        None,
    ));
    let buf_notes = render_to_buffer(&mut st_notes, 80, 24);
    let text_notes = buffer_to_text(&buf_notes);
    assert!(text_notes.contains("Notes model  _"));
    assert!(text_notes.contains("Same as translation"));
    assert!(text_notes.contains("↑↓ Select   Enter Test and select   Esc Close"));
}

#[test]
fn settings_destination_picker_subview_pins_buffer_hints_and_hits() {
    let mut st = make_settings_state();
    st.settings_tab_mut().selected_row = SettingsRow::NotesExport;
    let picker = DestinationPickerState::new(
        vec![Destination {
            export: NotesExport::Obsidian {
                vault: "v-work".to_string(),
                vault_name: "Work".to_string(),
                folder: "Meetings".to_string(),
            },
            label: "Obsidian · Work/Meetings".to_string(),
        }],
        vec!["Notion CLI not found".to_string()],
        &NotesExport::Off,
    );
    st.settings_tab_mut().sub_view = SettingsSubView::DestinationPicker(picker);

    let buf = render_to_buffer(&mut st, 80, 24);
    let text = buffer_to_text(&buf);
    assert!(text.contains("Export to"));
    assert!(text.contains("Obsidian · Work/Meetings"));
    assert!(text.contains("Notion CLI not found"));

    let hint_y = find_row_containing(&buf, "Enter OK").expect("dest picker hint row");
    let hint_line = row_text(&buf, hint_y);
    assert!(
        hint_line.contains("↑↓ Select   Enter OK   Esc Close"),
        "unexpected destination picker hints: {hint_line}"
    );
    let x_up = find_substr_x(&buf, hint_y, "↑").expect("Up");
    let x_down = find_substr_x(&buf, hint_y, "↓").expect("Down");
    let x_enter = find_substr_x(&buf, hint_y, "Enter").expect("Enter");
    let x_esc = find_substr_x(&buf, hint_y, "Esc").expect("Esc");
    assert_eq!(
        st.hit_map().hit(x_up, hint_y),
        Some(HitTarget::Key(KeyCode::Up))
    );
    assert_eq!(
        st.hit_map().hit(x_down, hint_y),
        Some(HitTarget::Key(KeyCode::Down))
    );
    assert_eq!(
        st.hit_map().hit(x_enter, hint_y),
        Some(HitTarget::Key(KeyCode::Enter))
    );
    assert_eq!(
        st.hit_map().hit(x_esc, hint_y),
        Some(HitTarget::Key(KeyCode::Esc))
    );
}

#[test]
fn settings_review_menu_subview_pins_buffer_hints_and_hits() {
    let mut st = make_settings_state();
    st.settings_tab_mut().selected_row = SettingsRow::NotesReview;
    let menu = ReviewMenuState::for_export(&NotesExport::Notion {
        parent: "p1".to_string(),
        parent_title: "Notes".to_string(),
        review_db: Some("db-1".to_string()),
        review_db_title: Some("Reviews".to_string()),
    });
    st.settings_tab_mut().sub_view = SettingsSubView::ReviewMenu(menu);

    let buf = render_to_buffer(&mut st, 80, 24);
    let text = buffer_to_text(&buf);
    assert!(text.contains("Review"));
    assert!(text.contains("Check now"));
    assert!(text.contains("Change database"));
    assert!(text.contains("Off"));

    let hint_y = find_row_containing(&buf, "Enter OK").expect("review menu hint row");
    let hint_line = row_text(&buf, hint_y);
    assert!(
        hint_line.contains("↑↓ Select   Enter OK   Esc Close"),
        "unexpected review menu hints: {hint_line}"
    );
    let x_up = find_substr_x(&buf, hint_y, "↑").expect("Up");
    let x_down = find_substr_x(&buf, hint_y, "↓").expect("Down");
    let x_enter = find_substr_x(&buf, hint_y, "Enter").expect("Enter");
    let x_esc = find_substr_x(&buf, hint_y, "Esc").expect("Esc");
    assert_eq!(
        st.hit_map().hit(x_up, hint_y),
        Some(HitTarget::Key(KeyCode::Up))
    );
    assert_eq!(
        st.hit_map().hit(x_down, hint_y),
        Some(HitTarget::Key(KeyCode::Down))
    );
    assert_eq!(
        st.hit_map().hit(x_enter, hint_y),
        Some(HitTarget::Key(KeyCode::Enter))
    );
    assert_eq!(
        st.hit_map().hit(x_esc, hint_y),
        Some(HitTarget::Key(KeyCode::Esc))
    );
}

#[test]
fn settings_review_db_picker_subview_pins_buffer_hints_and_hits() {
    let mut st = make_settings_state();
    st.settings_tab_mut().selected_row = SettingsRow::NotesReview;
    let picker = ReviewDbPickerState::new(
        vec![
            ReviewDatabase {
                id: "bad-1".to_string(),
                title: "Tasks".to_string(),
                valid: false,
            },
            ReviewDatabase {
                id: "ok-1".to_string(),
                title: "Meeting Reviews".to_string(),
                valid: true,
            },
        ],
        vec!["Some databases skipped".to_string()],
        None,
        true,
    );
    st.settings_tab_mut().sub_view = SettingsSubView::ReviewDbPicker(picker);

    let buf = render_to_buffer(&mut st, 80, 24);
    let text = buffer_to_text(&buf);
    assert!(text.contains("Review"));
    assert!(text.contains("Tasks"));
    assert!(text.contains("Meeting Reviews"));
    assert!(text.contains(REVIEW_DB_INVALID_REASON));
    assert!(text.contains("Some databases skipped"));

    let hint_y = find_row_containing(&buf, "Enter OK").expect("review db picker hint row");
    let hint_line = row_text(&buf, hint_y);
    assert!(
        hint_line.contains("↑↓ Select   Enter OK   Esc Close"),
        "unexpected review db picker hints: {hint_line}"
    );
    let x_up = find_substr_x(&buf, hint_y, "↑").expect("Up");
    let x_down = find_substr_x(&buf, hint_y, "↓").expect("Down");
    let x_enter = find_substr_x(&buf, hint_y, "Enter").expect("Enter");
    let x_esc = find_substr_x(&buf, hint_y, "Esc").expect("Esc");
    assert_eq!(
        st.hit_map().hit(x_up, hint_y),
        Some(HitTarget::Key(KeyCode::Up))
    );
    assert_eq!(
        st.hit_map().hit(x_down, hint_y),
        Some(HitTarget::Key(KeyCode::Down))
    );
    assert_eq!(
        st.hit_map().hit(x_enter, hint_y),
        Some(HitTarget::Key(KeyCode::Enter))
    );
    assert_eq!(
        st.hit_map().hit(x_esc, hint_y),
        Some(HitTarget::Key(KeyCode::Esc))
    );
}

#[test]
fn settings_lang_edit_subview_pins_inline_arrows_and_empty_border() {
    let mut st = make_settings_state();
    st.set_language_status(LanguageStatus {
        caption: CaptionLocaleState::Set(CaptionLocale::EnUs),
        installed: vec![CaptionLocale::EnUs],
        target: Lang::Ko,
    });
    st.settings_tab_mut().selected_row = SettingsRow::CaptionLocale;
    let languages = st.language_status().clone();
    st.settings_tab_mut().sub_view = SettingsSubView::Dropdown(
        SettingsDropdownState::caption_locale(&languages, Some(CaptionLocale::EnUs)),
    );

    let buf = render_to_buffer(&mut st, 80, 24);
    let text = buffer_to_text(&buf);
    assert!(text.contains("English (US)"));
    assert!(text.contains("Other languages appear after you install"));

    let hint_y = find_row_containing(&buf, "Enter OK").expect("dropdown hint row");
    let x_esc = find_substr_x(&buf, hint_y, "Esc").expect("Esc");
    assert_eq!(
        st.hit_map().hit(x_esc, hint_y),
        Some(HitTarget::Key(KeyCode::Esc))
    );
}

#[test]
fn settings_loading_subviews_pin_spinner_and_esc_cancel() {
    let now = Instant::now();
    let cases = [
        (
            SettingsRow::TranslateModel,
            SettingsSubView::LoadingModels {
                purpose: ModelPurpose::Translate,
            },
            "Loading models…",
        ),
        (
            SettingsRow::ReplyModel,
            SettingsSubView::LoadingModels {
                purpose: ModelPurpose::Reply,
            },
            "Loading models…",
        ),
        (
            SettingsRow::NotesModel,
            SettingsSubView::LoadingModels {
                purpose: ModelPurpose::Notes,
            },
            "Loading models…",
        ),
        (
            SettingsRow::NotesExport,
            SettingsSubView::LoadingDestinations,
            "Loading destinations…",
        ),
        (
            SettingsRow::NotesReview,
            SettingsSubView::LoadingReviewDatabases {
                enable_after_select: true,
            },
            "Loading databases…",
        ),
    ];

    for (row, sub_view, expected_text) in cases {
        let mut st = make_settings_state();
        st.settings_tab_mut().selected_row = row;
        st.settings_tab_mut().sub_view = sub_view;

        let buf = render_to_buffer(&mut st, 80, 24);
        let text = buffer_to_text(&buf);
        assert!(
            text.contains(expected_text),
            "expected '{expected_text}' in loading subview:\n{text}"
        );

        // Esc cancels with SettingsCommand::Cancel.
        let (changed, action) = st.handle_key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE), now);
        assert!(changed);
        assert_eq!(action, TuiAction::Settings(SettingsCommand::Cancel));
        assert_eq!(st.settings_tab().sub_view, SettingsSubView::Overview);
    }
}

#[test]
fn settings_overview_renders_notices_and_tight_viewport_scroll() {
    let now = Instant::now();
    let mut st = make_settings_state();
    st.settings_tab_mut().selected_row = SettingsRow::Key;
    let _ = st.handle_key(press(KeyCode::Delete), now);

    let buf_del = render_to_buffer(&mut st, 80, 24);
    assert!(buffer_to_text(&buf_del).contains(KEY_REMOVE_CONFIRM_TEXT));

    st.settings_tab_mut().pending_key_remove = None;
    st.settings_tab_mut().alert = Some(AlertLine {
        text: "Set an API key first.".to_string(),
        is_error: false,
        is_raw: false,
    });
    let buf_alert = render_to_buffer(&mut st, 80, 24);
    assert!(buffer_to_text(&buf_alert).contains("Set an API key first."));

    // Tight viewport (52x16) scrolled to bottom row pins version line and renders scrollbar.
    st.settings_tab_mut().alert = None;
    st.settings_tab_mut().selected_row = SettingsRow::NotesReview;
    let buf_tight = render_to_buffer(&mut st, 52, 16);
    let tight_text = buffer_to_text(&buf_tight);
    assert!(tight_text.contains("Review"));
    assert!(tight_text.contains("On · Meetings/Review"));
    assert!(tight_text.contains("rtt "));
}

#[test]
fn settings_keymap_invariants_i1_i2_i3() {
    let contexts = [
        KeyContext::SettingsOverview,
        KeyContext::SettingsKeyInput,
        KeyContext::SettingsModelPicker,
        KeyContext::SettingsDestinationPicker,
        KeyContext::SettingsReviewMenu,
        KeyContext::SettingsReviewDbPicker,
        KeyContext::SettingsDropdown,
    ];

    let sample_key_event = |km: KeyMatch| -> KeyEvent {
        let mods = match km.mods {
            ModMatch::CtrlNoAlt => KeyModifiers::CONTROL,
            ModMatch::ShiftNoCtrlAlt => KeyModifiers::SHIFT,
            ModMatch::NoCtrlAlt | ModMatch::NoCtrlAltNoShift | ModMatch::Any => KeyModifiers::NONE,
        };
        KeyEvent::new(km.code, mods)
    };

    for ctx in contexts {
        let table = keymap::bindings(ctx);
        assert!(
            !table.is_empty(),
            "settings context {ctx:?} must define bindings"
        );

        // I-2: no duplicate KeyMatch within one context.
        let mut seen: Vec<KeyMatch> = Vec::new();
        for b in table {
            for &km in b.keys {
                assert!(
                    !seen.contains(&km),
                    "duplicate KeyMatch {km:?} in context {ctx:?}"
                );
                seen.push(km);
            }
        }

        // I-1 & I-3: every HintItem binding resolves and clickable hint keys round-trip through lookup.
        for width in [40usize, 80, 120] {
            for &candidate in keymap::hint_candidates(ctx, width) {
                for &item in candidate {
                    if let HintItem::Full(id) | HintItem::KeyOnly(id) = item {
                        let binding = keymap::find_binding(ctx, id).unwrap_or_else(|| {
                            panic!("I-1 violation: missing binding {id:?} in {ctx:?}")
                        });
                        if binding.clickable {
                            let km = binding.keys[0];
                            let ev = sample_key_event(km);
                            let resolved = keymap::lookup(ctx, &ev);
                            assert_eq!(
                                resolved.map(|b| b.id),
                                Some(binding.id),
                                "I-3 violation: key {ev:?} did not resolve back to {id:?} in {ctx:?}"
                            );
                        }
                    }
                }
                let segments = expand_hint_items(ctx, candidate);
                assert!(!segments.is_empty());
            }
        }
    }
}

#[test]
fn dropdown_width_combines_independent_unicode_maxima_and_respects_the_header() {
    use crate::screens::settings::{render_dropdown, DropdownHeader, DropdownItem, DropdownView};
    use ratatui::{buffer::Buffer, layout::Rect};
    let mut items = [
        DropdownItem::with_detail("x", "界".repeat(10), true),
        DropdownItem::enabled("L".repeat(24)),
    ];
    let width = |items: &[DropdownItem], header: &str, cap: u16| {
        let bounds = Rect::new(0, 0, cap, 12);
        let view = DropdownView {
            anchor_row_y: 0,
            items,
            selected: None,
            scroll_top: 0,
            header: Some(DropdownHeader {
                prefix: header,
                query: "",
                right_hint: "",
            }),
            footer_lines: &[],
            empty_text: None,
        };
        render_dropdown(
            bounds,
            0,
            &view,
            Theme::Dark,
            &mut crate::hit::HitMap::new(),
            &mut Buffer::empty(bounds),
        )
        .rect
        .width
    };
    assert_eq!(width(&items, "", 100), 24 + 3 + 20 + 4);
    items.reverse();
    assert_eq!(width(&items, "", 100), 24 + 3 + 20 + 4);
    assert_eq!(width(&items, "", 40), 40);
    assert_eq!(width(&items[..1], "", 100), 24 + 4);
    assert_eq!(
        width(&items[..1], "Seats  Claude  Codex  Pi  OpenCode  Agy", 100),
        39 + 4
    );
}

#[test]
fn coach_shortcuts_leave_other_dropdowns_unchanged() {
    let mut st = make_settings_state();
    st.settings.sub_view = SettingsSubView::Dropdown(SettingsDropdownState::target_lang(Lang::Ko));
    let before = st.settings.sub_view.clone();
    for key in [
        KeyCode::Tab,
        KeyCode::BackTab,
        KeyCode::Left,
        KeyCode::Right,
        KeyCode::Char('r'),
        KeyCode::Char('t'),
        KeyCode::Char('/'),
    ] {
        assert_eq!(
            st.handle_key(press(key), Instant::now()),
            (false, TuiAction::None)
        );
        assert_eq!(st.settings.sub_view, before);
    }
}

mod coach {
    use super::*;
    use crate::test_support::{click, find_text, wheel};
    use crate::FakeSettingsBackend;
    use rtt_core::{CliAgentKind, CliSessionCandidate, CliToolMode, CoachTab, ReplyBackend};
    use rtt_session_core::{SettingsBackend, SettingsUpdate};

    fn request(tab: CoachTab, offset: usize, refresh: bool) -> TuiAction {
        TuiAction::Settings(SettingsCommand::ListCliSessions {
            tab,
            offset,
            limit: 25,
            refresh,
        })
    }

    fn setup() -> (TuiState, FakeSettingsBackend) {
        let mut st = make_settings_state();
        let mut fake = FakeSettingsBackend::without_key();
        st.set_settings_status(fake.status());
        fake.set_cli_sessions(
            (1..=35)
                .map(|i| CliSessionCandidate {
                    agent: CliAgentKind::Claude,
                    session_id: format!("session-{i}"),
                    session_path: None,
                    cwd: Some(r"C:\demo".into()),
                    safe_label: format!("demo-{i}"),
                    title: "private".into(),
                    updated_ms: 0,
                    stackbite_seat: (i == 1).then(|| "demo-1".into()),
                })
                .collect(),
        );
        st.settings.selected_row = SettingsRow::ReplyModel;
        st.handle_key(press(KeyCode::Down), Instant::now());
        assert_eq!(st.settings.selected_row, SettingsRow::ReplyCoach);
        let txt = buffer_to_text(&render_to_buffer(&mut st, 100, 30));
        assert!(
            txt.contains(&format!(
                "Reply coach         API ({})",
                fake.status().reply_model
            )),
            "{txt}"
        );
        (st, fake)
    }

    fn dispatch(st: &mut TuiState, fake: &mut FakeSettingsBackend, action: TuiAction) {
        let TuiAction::Settings(cmd) = action else {
            panic!("expected Settings command");
        };
        fake.send(cmd);
        for update in fake.poll() {
            assert_eq!(st.apply_settings_update(update).1, None);
        }
    }

    fn key(st: &mut TuiState, code: KeyCode) -> TuiAction {
        st.handle_key(press(code), Instant::now()).1
    }

    fn claude() -> (TuiState, FakeSettingsBackend) {
        let (mut st, mut fake) = setup();
        for code in [KeyCode::Enter, KeyCode::Right] {
            let action = key(&mut st, code);
            dispatch(&mut st, &mut fake, action);
        }
        (st, fake)
    }

    #[test]
    fn wheel_and_filter_can_fetch_sessions_beyond_page_one() {
        let (mut st, mut fake) = claude();
        let buf = render_to_buffer(&mut st, 80, 24);
        let (x, y) = find_text(&buf, "[SB]").unwrap();
        let next = (0..26)
            .map(|_| wheel(&mut st, x, y, true, Instant::now()).1)
            .find(|a| *a != TuiAction::None)
            .unwrap();
        assert_eq!(next, request(CoachTab::Claude, 25, false));
        dispatch(&mut st, &mut fake, next);
        assert_eq!(key(&mut st, KeyCode::End), TuiAction::None);
        assert!(buffer_to_text(&render_to_buffer(&mut st, 80, 24)).contains("demo-35"));

        for code in [KeyCode::Down, KeyCode::PageDown] {
            let (mut st, mut fake) = claude();
            for c in "/demo-35".chars() {
                key(&mut st, KeyCode::Char(c));
            }
            assert!(buffer_to_text(&render_to_buffer(&mut st, 80, 24)).contains("No matches"));
            assert_eq!(
                st.handle_key(press(KeyCode::Enter), Instant::now()),
                (false, TuiAction::None)
            );
            let next = key(&mut st, code);
            assert_eq!(next, request(CoachTab::Claude, 25, false));
            dispatch(&mut st, &mut fake, next);
            let buf = render_to_buffer(&mut st, 80, 24);
            let (x, y) = find_text(&buf, "demo-35").unwrap();
            assert_eq!(st.hit_map.hit(x, y), Some(HitTarget::PickerRow(0)));
            let (_, save) = click(&mut st, x, y, Instant::now());
            dispatch(&mut st, &mut fake, save);
            assert!(
                matches!(&st.settings_status.reply_backend,ReplyBackend::CliSession{session_id,..} if session_id=="session-35")
            );
        }
    }

    #[test]
    fn filter_captures_shortcuts_until_esc_tab_or_f1() {
        let (mut st, mut fake) = claude();
        for c in "/rtq//".chars() {
            assert_eq!(key(&mut st, KeyCode::Char(c)), TuiAction::None);
        }
        key(&mut st, KeyCode::Backspace);
        let text = buffer_to_text(&render_to_buffer(&mut st, 80, 24));
        assert!(
            text.contains("/rtq/_") && st.settings.is_text_input(),
            "{text}"
        );
        key(&mut st, KeyCode::Esc);
        assert!(!st.settings.is_text_input() && st.settings.is_dropdown_open());
        key(&mut st, KeyCode::Esc);
        assert_eq!(st.settings.sub_view, SettingsSubView::Overview);
        assert_eq!(key(&mut st, KeyCode::Enter), TuiAction::None);
        for c in "/xx".chars() {
            key(&mut st, KeyCode::Char(c));
        }
        let list = key(&mut st, KeyCode::Left);
        assert!(!st.settings.is_text_input());
        dispatch(&mut st, &mut fake, list);
        assert!(buffer_to_text(&render_to_buffer(&mut st, 80, 24)).contains("demo-1"));
        key(&mut st, KeyCode::Right);
        key(&mut st, KeyCode::Char('r'));
        key(&mut st, KeyCode::Char('/'));
        assert_eq!(
            key(&mut st, KeyCode::F(1)),
            TuiAction::Settings(SettingsCommand::Cancel)
        );
        assert!(!st.is_settings_open());
        assert!(!st.coach_cache.contains_key(&CoachTab::Claude));
    }

    #[test]
    fn narrow_dropdown_fits_tabs_badge_progress_and_single_row_drag() {
        use ratatui::style::Modifier;
        let (mut st, _) = claude();
        key(&mut st, KeyCode::Down);
        let buf = render_to_buffer(&mut st, 52, 16);
        let text = buffer_to_text(&buf);
        let (mut x, y) = find_text(&buf, "Seats  Claude  Codex  Pi  OpenCode  Agy").expect(&text);
        for tab in CoachTab::ALL {
            let end = x + tab.label().len() as u16;
            for col in x..end {
                assert_eq!(st.hit_map.hit(col, y), Some(HitTarget::CoachPickerTab(tab)));
                assert_eq!(
                    buf[(col, y)].modifier.contains(Modifier::BOLD),
                    tab == CoachTab::Claude
                );
            }
            assert_ne!(st.hit_map.hit(end, y), Some(HitTarget::CoachPickerTab(tab)));
            x = end + 2;
        }
        let (badge, row) = find_text(&buf, "[SB]").expect(&text);
        assert_eq!(row, y + 1);
        assert!(buf[(badge, row)].modifier.contains(Modifier::BOLD));
        assert!(text.contains("No tools · 25/35"), "{text}");
        let sb = st.settings.list_scrollbar.rect;
        assert_eq!(sb.height, 1, "{text}");
        assert_eq!(
            click(&mut st, sb.x, sb.y, Instant::now()).1,
            request(CoachTab::Claude, 25, false)
        );
        assert!(
            matches!(&st.settings.sub_view,SettingsSubView::CoachPicker(p) if p.scroll_top==25 && p.selected==25)
        );
    }

    #[test]
    fn full_seat_tags_cover_later_pages_and_accent_only_the_badge() {
        use ratatui::style::Modifier;
        let (mut st, mut fake) = setup();
        fake.set_cli_sessions(
            (1..=26)
                .map(|i| CliSessionCandidate {
                    agent: CliAgentKind::Pi,
                    session_id: i.to_string(),
                    session_path: None,
                    cwd: None,
                    safe_label: format!("folder-{i}"),
                    title: String::new(),
                    updated_ms: 0,
                    stackbite_seat: Some(format!("seat-{i}")),
                })
                .collect(),
        );
        let list = key(&mut st, KeyCode::Enter);
        dispatch(&mut st, &mut fake, list);
        assert_eq!(st.known_seat_tags.len(), 26);
        let (_, list) = st.switch_coach_tab(CoachTab::Pi, Instant::now());
        dispatch(&mut st, &mut fake, list);
        let next = key(&mut st, KeyCode::End);
        assert_eq!(next, request(CoachTab::Pi, 25, false));
        dispatch(&mut st, &mut fake, next);
        let buf = render_to_buffer(&mut st, 100, 30);
        let (x, y) = find_text(&buf, "[SB] pi · folder-26").unwrap();
        assert!(buf[(x, y)].modifier.contains(Modifier::BOLD));
        assert!(!buf[(x + 5, y)].modifier.contains(Modifier::BOLD));
        assert_eq!(st.hit_map.hit(x, y), Some(HitTarget::PickerRow(26)));
    }

    #[test]
    fn narrow_agy_shows_fixed_mode_and_count() {
        let (mut st, mut fake) = setup();
        fake.set_cli_sessions(
            (0..1601)
                .map(|i| CliSessionCandidate {
                    agent: CliAgentKind::Agy,
                    session_id: i.to_string(),
                    session_path: None,
                    cwd: None,
                    safe_label: "short-id".into(),
                    title: String::new(),
                    updated_ms: 0,
                    stackbite_seat: None,
                })
                .collect(),
        );
        key(&mut st, KeyCode::Enter);
        let list = key(&mut st, KeyCode::Left);
        dispatch(&mut st, &mut fake, list);
        key(&mut st, KeyCode::Down);
        assert_eq!(
            st.handle_key(press(KeyCode::Char('t')), Instant::now()),
            (false, TuiAction::None)
        );
        let text = buffer_to_text(&render_to_buffer(&mut st, 52, 16));
        assert!(text.contains("Read-only (Antigravity) · 25/1601"), "{text}");
        assert!(matches!(
            key(&mut st, KeyCode::Enter),
            TuiAction::Settings(SettingsCommand::SetReplyBackend(ReplyBackend::CliSession {
                agent: CliAgentKind::Agy,
                tool_mode: CliToolMode::ReadOnly,
                ..
            }))
        ));
    }

    #[test]
    fn settings_coach_works_without_a_key_and_applies_the_safe_label() {
        let (mut st, mut fake) = setup();
        let now = Instant::now();
        assert!(st.settings_status.key.is_none());
        let (_, list) = st.handle_key(press(KeyCode::Enter), now);
        assert_eq!(list, request(CoachTab::Seats, 0, true));
        assert!(matches!(
            st.settings.sub_view,
            SettingsSubView::CoachPicker(_)
        ));
        let txt = buffer_to_text(&render_to_buffer(&mut st, 100, 30));
        assert!(txt.contains("Loading…") && txt.contains("✓ API ·"), "{txt}");
        dispatch(&mut st, &mut fake, list);
        st.handle_key(press(KeyCode::Down), now);
        st.handle_key(press(KeyCode::Char('t')), now);
        let (_, refresh) = st.handle_key(press(KeyCode::Char('r')), now);
        assert_eq!(refresh, request(CoachTab::Seats, 0, true));
        dispatch(&mut st, &mut fake, refresh);
        let txt = buffer_to_text(&render_to_buffer(&mut st, 100, 30));
        assert!(
            txt.contains("Tools: Read-only") && txt.contains("[SB] claude · demo-1"),
            "{txt}"
        );
        let (_, save) = st.handle_key(press(KeyCode::Enter), now);
        assert_eq!(
            save,
            TuiAction::Settings(SettingsCommand::SetReplyBackend(ReplyBackend::CliSession {
                agent: CliAgentKind::Claude,
                session_id: "session-1".into(),
                session_path: None,
                cwd: Some(r"C:\demo".into()),
                label: "demo-1".into(),
                tool_mode: CliToolMode::ReadOnly,
            }))
        );
        assert_eq!(st.settings.sub_view, SettingsSubView::Overview);
        assert_eq!(st.settings_status.reply_backend, ReplyBackend::Api);
        dispatch(&mut st, &mut fake, save);
        let txt = buffer_to_text(&render_to_buffer(&mut st, 100, 30));
        assert!(
            txt.contains("Claude · demo-1 (Read-only)") && !txt.contains("private"),
            "{txt}"
        );
        let (_, list) = st.handle_key(press(KeyCode::Enter), now);
        dispatch(&mut st, &mut fake, list);
        assert_eq!(
            st.handle_key(press(KeyCode::Enter), now).1,
            TuiAction::Settings(SettingsCommand::SetReplyBackend(ReplyBackend::Api))
        );
    }

    #[test]
    fn dropdown_scrollbar_wheel_and_click_can_reach_last_session() {
        use ratatui::crossterm::event::{MouseButton, MouseEventKind};
        let (mut st, mut fake) = setup();
        let now = Instant::now();
        let (_, list) = st.handle_key(press(KeyCode::Enter), now);
        dispatch(&mut st, &mut fake, list);
        let buf = render_to_buffer(&mut st, 80, 24);
        let (x, y) = find_text(&buf, "Claude  Codex").unwrap();
        assert_eq!(
            st.hit_map.hit(x, y),
            Some(HitTarget::CoachPickerTab(CoachTab::Claude))
        );
        let (_, list) = click(&mut st, x, y, now);
        assert_eq!(list, request(CoachTab::Claude, 0, false));
        dispatch(&mut st, &mut fake, list);
        let buf = render_to_buffer(&mut st, 80, 24);
        let (x, y) = find_text(&buf, "[SB]").unwrap();
        assert_eq!(st.hit_map.hit(x, y), Some(HitTarget::PickerRow(1)));
        assert!(wheel(&mut st, x, y, true, now).0);
        assert!(
            matches!(&st.settings.sub_view,SettingsSubView::CoachPicker(p) if p.selected==crate::WHEEL_STEP)
        );
        let sb = st.settings.list_scrollbar.rect;
        assert!(sb.height > 0);
        let (changed, next) = click(&mut st, sb.x, sb.bottom() - 1, now);
        assert!(changed);
        assert_eq!(next, request(CoachTab::Claude, 25, false));
        dispatch(&mut st, &mut fake, next);
        render_to_buffer(&mut st, 80, 24);
        let mut drag = crate::test_support::left_click_event(sb.x, sb.bottom() - 1);
        drag.kind = MouseEventKind::Drag(MouseButton::Left);
        assert!(st.handle_mouse(drag, now).0);
        let mut up = crate::test_support::left_click_event(sb.x, sb.bottom() - 1);
        up.kind = MouseEventKind::Up(MouseButton::Left);
        st.handle_mouse(up, now);
        let buf = render_to_buffer(&mut st, 80, 24);
        let (x, y) = find_text(&buf, "demo-35").unwrap();
        assert_eq!(st.hit_map.hit(x, y), Some(HitTarget::PickerRow(35)));
        let (_, save) = click(&mut st, x, y, now);
        dispatch(&mut st, &mut fake, save);
        assert!(
            matches!(&st.settings_status.reply_backend,ReplyBackend::CliSession{session_id,..} if session_id=="session-35")
        );
    }

    #[test]
    fn esc_cancels_pending_discovery_and_late_updates_stay_closed() {
        let (mut st, _) = setup();
        let now = Instant::now();
        st.handle_key(press(KeyCode::Enter), now);
        assert_eq!(
            st.handle_key(press(KeyCode::Esc), now).1,
            TuiAction::Settings(SettingsCommand::Cancel)
        );
        assert!(
            !st.apply_settings_update(SettingsUpdate::CliSessions(rtt_core::CliSessionPage {
                tab: CoachTab::Seats,
                offset: 0,
                next_offset: 0,
                items: vec![],
                total: 0,
                has_more: false,
                problems: vec![],
                seat_tags: Some(vec![])
            }))
            .0
        );
        assert_eq!(st.settings.sub_view, SettingsSubView::Overview);
        assert!(st.settings_open);
        st.handle_key(press(KeyCode::Enter), now);
        assert_eq!(st.close_settings(), Some(SettingsCommand::Cancel));
    }

    #[test]
    fn narrow_52x16_filter_and_error_keep_progress_and_paste_updates_filter() {
        let (mut st, mut fake) = setup();
        let now = Instant::now();
        let (_, list) = st.handle_key(press(KeyCode::Enter), now);
        dispatch(&mut st, &mut fake, list);
        // Switch to Agy tab and feed 25 of 1601 rows.
        let (_, agy_req) = st.handle_key(press(KeyCode::Left), now);
        assert_eq!(agy_req, request(CoachTab::Agy, 0, false));
        let mut agy_items = Vec::new();
        for i in 1..=25 {
            agy_items.push(CliSessionCandidate {
                agent: CliAgentKind::Agy,
                session_id: format!("agy-{i:04}"),
                session_path: None,
                cwd: None,
                safe_label: format!("agy-{i:04}"),
                title: format!("Antigravity task {i}"),
                updated_ms: 10_000 - i as u64,
                stackbite_seat: None,
            });
        }
        st.apply_settings_update(SettingsUpdate::CliSessions(rtt_core::CliSessionPage {
            tab: CoachTab::Agy,
            offset: 0,
            next_offset: 25,
            items: agy_items,
            total: 1601,
            has_more: true,
            problems: vec![],
            seat_tags: None,
        }));
        st.handle_key(press(KeyCode::Down), now);
        // Start filtering and paste "antigravity" into the filter.
        st.handle_key(press(KeyCode::Char('/')), now);
        assert!(st.handle_paste("antigravity\n"));
        let buf = render_to_buffer(&mut st, 52, 16);
        assert!(find_text(&buf, "25/1601").is_some());
        assert!(find_text(&buf, "Read-only").is_some());
        assert!(find_text(&buf, "/").is_some());
        // Narrow error with 0 items surfaces the failure message on the single footer line.
        let (_, _) = st.handle_key(press(KeyCode::Esc), now);
        let (_, _) = st.handle_key(press(KeyCode::Left), now);
        let (_, pi_req) = st.handle_key(press(KeyCode::Left), now);
        assert_eq!(pi_req, request(CoachTab::Pi, 0, false));
        st.apply_settings_update(SettingsUpdate::CliSessions(rtt_core::CliSessionPage {
            tab: CoachTab::Pi,
            offset: 0,
            next_offset: 0,
            items: vec![],
            total: 0,
            has_more: false,
            problems: vec!["Pi offline".into()],
            seat_tags: None,
        }));
        let buf = render_to_buffer(&mut st, 52, 16);
        assert!(find_text(&buf, "Pi offline").is_some());
    }
}
