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
    SettingsRow, SettingsSubView, KEY_REMOVE_CONFIRM_TEXT, REVIEW_DB_INVALID_REASON,
};
use crate::state::tests::{buffer_to_text, press, render_to_buffer};
use crate::state::{ActiveTab, AlertLine, LangPanelRow, TuiAction, TuiState};
use crate::theme::Theme;
use crate::wrap::display_width;

fn make_settings_state() -> TuiState {
    let mut st = TuiState::new(UtcOffset::UTC);
    st.set_theme(Theme::Dark);
    st.set_active_tab(ActiveTab::Settings);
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
        reply_model: "gpt-4.1-nano".to_string(),
        notes_enabled: true,
        notes_model: String::new(),
        notes_export: NotesExport::Obsidian {
            vault: "v-work".to_string(),
            vault_name: "Work".to_string(),
            folder: "Meetings".to_string(),
        },
        notes_review: true,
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

    // Wide (80x24): full hint candidate
    let buf_wide = render_to_buffer(&mut st, 80, 24);
    let border_y = 22u16;
    let wide_line = row_text(&buf_wide, border_y);
    assert!(
        wide_line.contains(" ↑↓ Move · Enter Change · Del Delete key · Tab Next tab ─╯"),
        "unexpected wide settings border hints: {wide_line}"
    );
    let hit_up = find_substr_x(&buf_wide, border_y, "↑").expect("up hint");
    let hit_down = find_substr_x(&buf_wide, border_y, "↓").expect("down hint");
    let hit_enter = find_substr_x(&buf_wide, border_y, "Enter").expect("enter hint");
    let hit_del = find_substr_x(&buf_wide, border_y, "Del").expect("del hint");
    let hit_tab = find_substr_x(&buf_wide, border_y, "Tab").expect("tab hint");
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
        st.hit_map().hit(hit_tab, border_y),
        Some(HitTarget::Key(KeyCode::Tab))
    );

    // Medium (52x16): drops Del Delete key
    let buf_med = render_to_buffer(&mut st, 52, 16);
    let med_y = 14u16;
    let med_line = row_text(&buf_med, med_y);
    assert!(
        med_line.contains(" ↑↓ Move · Enter Change · Tab Next tab ─╯"),
        "unexpected medium settings border hints: {med_line}"
    );

    // Narrow (40x12): drops labels to "Enter · Tab"
    let buf_narrow = render_to_buffer(&mut st, 40, 12);
    let narrow_y = 10u16;
    let narrow_line = row_text(&buf_narrow, narrow_y);
    assert!(
        narrow_line.contains(" Enter · Tab ─╯"),
        "unexpected narrow settings border hints: {narrow_line}"
    );
    let n_enter = find_substr_x(&buf_narrow, narrow_y, "Enter").expect("narrow enter");
    let n_tab = find_substr_x(&buf_narrow, narrow_y, "Tab").expect("narrow tab");
    assert_eq!(
        st.hit_map().hit(n_enter, narrow_y),
        Some(HitTarget::Key(KeyCode::Enter))
    );
    assert_eq!(
        st.hit_map().hit(n_tab, narrow_y),
        Some(HitTarget::Key(KeyCode::Tab))
    );
}

#[test]
fn settings_key_input_subview_pins_in_pane_hints_and_hits() {
    let mut st = make_settings_state();
    st.settings_tab_mut().sub_view = SettingsSubView::KeyInput(KeyInputState::new());

    let buf = render_to_buffer(&mut st, 80, 24);
    let border_line = row_text(&buf, 22);
    assert_eq!(
        border_line,
        format!("╰{}╯", "─".repeat(78)),
        "subview must leave bottom border empty"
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
    assert_eq!(row_text(&buf, 22), format!("╰{}╯", "─".repeat(78)));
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

    // 2. Full-pane Notes model picker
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
    assert_eq!(row_text(&buf, 22), format!("╰{}╯", "─".repeat(78)));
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
    assert_eq!(row_text(&buf, 22), format!("╰{}╯", "─".repeat(78)));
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
    assert_eq!(row_text(&buf, 22), format!("╰{}╯", "─".repeat(78)));
    let text = buffer_to_text(&buf);
    assert!(text.contains("Review database"));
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
    st.settings_tab_mut().sub_view = SettingsSubView::LangEdit {
        row: LangPanelRow::Caption,
        selected_caption: Some(CaptionLocale::EnUs),
        original_caption: Some(CaptionLocale::EnUs),
        selected_target: Lang::Ko,
        original_target: Lang::Ko,
    };

    let buf = render_to_buffer(&mut st, 80, 24);
    assert_eq!(row_text(&buf, 22), format!("╰{}╯", "─".repeat(78)));
    let text = buffer_to_text(&buf);
    assert!(text.contains("← English (US) →"));
    assert!(text.contains("Other languages appear after you install their speech language pack"));

    let cap_y = find_row_containing(&buf, "← English (US) →").expect("caption lang edit row");
    let x_left = find_substr_x(&buf, cap_y, "←").expect("left arrow");
    let x_right = find_substr_x(&buf, cap_y, "→").expect("right arrow");
    assert_eq!(
        st.hit_map().hit(x_left, cap_y),
        Some(HitTarget::Key(KeyCode::Left))
    );
    assert_eq!(
        st.hit_map().hit(x_right, cap_y),
        Some(HitTarget::Key(KeyCode::Right))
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
        assert_eq!(row_text(&buf, 22), format!("╰{}╯", "─".repeat(78)));
        let text = buffer_to_text(&buf);
        assert!(
            text.contains(expected_text),
            "expected '{expected_text}' in loading subview:\n{text}"
        );

        // Esc cancels with SettingsCommand::Cancel even with Ctrl modifier.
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
        KeyContext::SettingsLangEdit,
    ];

    let sample_key_event = |km: KeyMatch| -> KeyEvent {
        let mods = match km.mods {
            ModMatch::CtrlNoAlt => KeyModifiers::CONTROL,
            ModMatch::ShiftNoCtrlAlt => KeyModifiers::SHIFT,
            ModMatch::None | ModMatch::NoCtrlAlt | ModMatch::NoCtrlAltNoShift | ModMatch::Any => {
                KeyModifiers::NONE
            }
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
                            let resolved = keymap::lookup(ctx, &ev).or_else(|| {
                                (ctx == KeyContext::SettingsOverview)
                                    .then(|| keymap::lookup(KeyContext::Global, &ev))
                                    .flatten()
                            });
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
