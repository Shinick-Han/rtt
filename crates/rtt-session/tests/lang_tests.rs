//! Tests for `lang-plan` section 4.3 (S-L1 ~ S-L5) and section 5 (S-T1 ~ S-T6).
//! All tests run in isolated temp directories with fake recorders/players/gates.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use rtt_core::{CaptionLocale, EntryState, Lang, LogEntry, SentenceId, Timestamp, UiUpdate};
use rtt_session::testing::{FakeEngineGate, FakePlayer, FakeRecorder};
use rtt_session::{
    load_tui_config, parse_tui_config_str, SessionController, SessionControllerConfig, UtcOffset,
};
use rtt_session_core::{
    CaptionLocaleState, EngineGate, LanguageStatus, SessionBackend, SessionCommand, SessionUpdate,
};
use rtt_testkit::ManualClock;

static LANG_TEMP_SEQ: AtomicU64 = AtomicU64::new(0);
const BASE_TS_MS: i64 = 1_795_608_000_000;

fn kst() -> UtcOffset {
    UtcOffset::from_hms(9, 0, 0).unwrap()
}

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(label: &str) -> Self {
        let seq = LANG_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "rtt-session-lang-{label}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct LangHarness {
    _dir: TempDir,
    data_dir: PathBuf,
    gate: FakeEngineGate,
    ctrl: SessionController,
}

impl LangHarness {
    fn new(label: &str, customize: impl FnOnce(&mut SessionControllerConfig)) -> Self {
        let dir = TempDir::new(label);
        let sessions_dir = dir.path().join("sessions");
        let data_dir = dir.path().join("data");
        let mut cfg = SessionControllerConfig::new(&sessions_dir);
        cfg.data_dir = Some(data_dir.clone());
        cfg.utc_offset = kst();
        cfg.installed_caption_locales = vec![CaptionLocale::EnUs, CaptionLocale::KoKr];
        customize(&mut cfg);

        let recorder = FakeRecorder::new();
        let player = FakePlayer::new();
        let gate = FakeEngineGate::new();
        let clock = ManualClock::from_millis(BASE_TS_MS);

        let ctrl = SessionController::new(
            cfg,
            Box::new(recorder),
            Box::new(player),
            Arc::new(gate.clone()),
            Arc::new(clock),
        );

        Self {
            _dir: dir,
            data_dir,
            gate,
            ctrl,
        }
    }
}

#[test]
fn s_t1_set_target_updates_gate_persists_tui_json_preserving_unknown_keys_and_emits_languages() {
    let mut h = LangHarness::new("s-t1", |_| {});

    // Pre-populate tui.json with an unknown key to confirm update_tui_config_key preserves it.
    fs::create_dir_all(&h.data_dir).unwrap();
    fs::write(
        h.data_dir.join("tui.json"),
        "{\n  \"custom_future_key\": 42,\n  \"record_channels\": 2\n}\n",
    )
    .unwrap();

    let updates = h.ctrl.handle(SessionCommand::SetTarget(Lang::Ja));

    // Gate value updated
    assert_eq!(h.gate.target_language(), Lang::Ja);

    // Languages update emitted with new target
    let lang_updates: Vec<&LanguageStatus> = updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::Languages(status) => Some(status),
            _ => None,
        })
        .collect();
    assert_eq!(lang_updates.len(), 1);
    assert_eq!(lang_updates[0].target, Lang::Ja);
    assert_eq!(
        lang_updates[0].installed,
        vec![CaptionLocale::EnUs, CaptionLocale::KoKr]
    );
    assert_eq!(
        lang_updates[0].caption,
        CaptionLocaleState::Set(CaptionLocale::EnUs)
    );

    // tui.json persisted target_language while preserving existing & unknown keys
    let raw = fs::read_to_string(h.data_dir.join("tui.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(json["target_language"], "ja");
    assert_eq!(json["custom_future_key"], 42);
    assert_eq!(json["record_channels"], 2);

    // Reload via load_tui_config
    let loaded = load_tui_config(&h.data_dir);
    assert!(loaded.notices.is_empty());
    assert_eq!(loaded.config.target_language, Lang::Ja);
    assert_eq!(loaded.config.record_channels, 2);
}

#[test]
fn s_t2_set_caption_locale_requests_installed_and_rejects_uninstalled_with_error_only() {
    let mut h = LangHarness::new("s-t2", |cfg| {
        cfg.installed_caption_locales = vec![CaptionLocale::EnUs, CaptionLocale::KoKr];
    });

    // Uninstalled locale -> Error ONLY, gate untouched
    let err_updates = h
        .ctrl
        .handle(SessionCommand::SetCaptionLocale(CaptionLocale::JaJp));
    assert_eq!(
        err_updates,
        vec![SessionUpdate::Error(format!(
            "{} speech language pack is not installed on this PC",
            CaptionLocale::JaJp.label()
        ))]
    );
    assert!(
        h.gate.requested_caption_locales().is_empty(),
        "gate must not be touched for uninstalled locale"
    );

    // Installed locale -> gate requested + Languages emitted
    let ok_updates = h
        .ctrl
        .handle(SessionCommand::SetCaptionLocale(CaptionLocale::KoKr));
    assert_eq!(
        h.gate.requested_caption_locales(),
        vec![CaptionLocale::KoKr]
    );
    let lang_updates: Vec<&LanguageStatus> = ok_updates
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::Languages(status) => Some(status),
            _ => None,
        })
        .collect();
    assert_eq!(lang_updates.len(), 1);
    assert_eq!(
        lang_updates[0].installed,
        vec![CaptionLocale::EnUs, CaptionLocale::KoKr]
    );
}

#[test]
fn s_t3_caption_locale_state_polling_emits_languages_only_on_change_and_ticks_while_applying() {
    let mut h = LangHarness::new("s-t3", |_| {});

    // No change since startup -> tick emits 0 Languages updates
    let u0 = h.ctrl.tick();
    assert!(
        !u0.iter().any(|u| matches!(u, SessionUpdate::Languages(_))),
        "unchanged state must not emit Languages: {u0:?}"
    );
    assert!(!h.ctrl.wants_tick());

    // Gate transitions to Applying -> emitted exactly once, wants_tick becomes true
    h.gate
        .set_caption_locale_state(CaptionLocaleState::Applying {
            to: CaptionLocale::KoKr,
        });
    let u1 = h.ctrl.tick();
    let langs1: Vec<&LanguageStatus> = u1
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::Languages(s) => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(langs1.len(), 1);
    assert_eq!(
        langs1[0].caption,
        CaptionLocaleState::Applying {
            to: CaptionLocale::KoKr
        }
    );
    assert!(
        h.ctrl.wants_tick(),
        "wants_tick should be true while caption locale is Applying"
    );

    // Second tick with same Applying state -> 0 Languages updates
    let u2 = h.ctrl.tick();
    assert!(
        !u2.iter().any(|u| matches!(u, SessionUpdate::Languages(_))),
        "repeated Applying state must not re-emit Languages"
    );

    // Gate settles to Set(KoKr) -> emitted exactly once, wants_tick returns to false
    h.gate
        .set_caption_locale_state(CaptionLocaleState::Set(CaptionLocale::KoKr));
    let u3 = h.ctrl.tick();
    let langs3: Vec<&LanguageStatus> = u3
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::Languages(s) => Some(s),
            _ => None,
        })
        .collect();
    assert_eq!(langs3.len(), 1);
    assert_eq!(
        langs3[0].caption,
        CaptionLocaleState::Set(CaptionLocale::KoKr)
    );
    assert!(!h.ctrl.wants_tick());

    // Next tick with unchanged Set(KoKr) -> 0 Languages updates
    let u4 = h.ctrl.tick();
    assert!(!u4.iter().any(|u| matches!(u, SessionUpdate::Languages(_))));
}

#[test]
fn s_t4_transcript_line_copies_log_entry_lang_and_startup_applies_target_language() {
    // Also checks S-L5: startup applies cfg.target_language to gate.
    let mut h = LangHarness::new("s-t4", |cfg| {
        cfg.target_language = Lang::En;
    });
    assert_eq!(h.gate.target_language(), Lang::En);

    // Start recording so on_ui_update writes transcript lines.
    let _ = h.ctrl.handle(SessionCommand::ToggleRecording);
    let sid = h
        .ctrl
        .active_session()
        .expect("recording session created")
        .clone();

    // Finalized sentence with lang = Some(Lang::Ja)
    let _ = h.ctrl.on_ui_update(&UiUpdate::EntryUpsert(LogEntry {
        id: SentenceId(1),
        at: Timestamp::from_millis(BASE_TS_MS + 2_000),
        source: "こんにちは".to_string(),
        translation: Some("Hello".to_string()),
        state: EntryState::Done,
        speaker: None,
        lang: Some(Lang::Ja),
        speaker_label: None,
    }));

    // Pending sentence with lang = Some(Lang::Ko), flushed on ToggleRecording (stop)
    let _ = h.ctrl.on_ui_update(&UiUpdate::EntryUpsert(LogEntry {
        id: SentenceId(2),
        at: Timestamp::from_millis(BASE_TS_MS + 4_000),
        source: "안녕하세요".to_string(),
        translation: None,
        state: EntryState::Open,
        speaker: None,
        lang: Some(Lang::Ko),
        speaker_label: None,
    }));

    let _ = h.ctrl.handle(SessionCommand::ToggleRecording);

    let loaded = h.ctrl.store().load_transcript(&sid).unwrap();
    assert_eq!(loaded.lines.len(), 2);
    assert_eq!(loaded.lines[0].source, "こんにちは");
    assert_eq!(loaded.lines[0].lang, Some(Lang::Ja));
    assert_eq!(loaded.lines[1].source, "안녕하세요");
    assert_eq!(loaded.lines[1].lang, Some(Lang::Ko));
}

#[test]
fn s_t5_tui_config_target_language_missing_invalid_and_valid() {
    // Missing target_language -> defaults to Lang::Ko with 0 notices
    let missing = parse_tui_config_str(r#"{"record_channels": 2}"#);
    assert_eq!(missing.config.target_language, Lang::Ko);
    assert!(missing.notices.is_empty());

    // Invalid string -> defaults to Lang::Ko with notice
    let invalid_str = parse_tui_config_str(r#"{"target_language": "klingon"}"#);
    assert_eq!(invalid_str.config.target_language, Lang::Ko);
    assert_eq!(invalid_str.notices.len(), 1);
    assert!(invalid_str.notices[0].contains("target_language"));

    // Invalid JSON type -> defaults to Lang::Ko with notice
    let invalid_type = parse_tui_config_str(r#"{"target_language": 123}"#);
    assert_eq!(invalid_type.config.target_language, Lang::Ko);
    assert_eq!(invalid_type.notices.len(), 1);
    assert!(invalid_type.notices[0].contains("target_language"));

    // Valid canonical and case/separator-insensitive codes
    let valid_ja = parse_tui_config_str(r#"{"target_language": "ja"}"#);
    assert_eq!(valid_ja.config.target_language, Lang::Ja);
    assert!(valid_ja.notices.is_empty());

    let valid_zh = parse_tui_config_str(r#"{"target_language": "ZH_hans"}"#);
    assert_eq!(valid_zh.config.target_language, Lang::ZhHans);
    assert!(valid_zh.notices.is_empty());
}

#[test]
fn s_t6_snapshot_includes_languages_update() {
    let h = LangHarness::new("s-t6", |cfg| {
        cfg.installed_caption_locales = vec![
            CaptionLocale::EnUs,
            CaptionLocale::JaJp,
            CaptionLocale::KoKr,
        ];
        cfg.target_language = Lang::De;
    });
    h.gate
        .set_caption_locale_state(CaptionLocaleState::NeedsRestart {
            to: CaptionLocale::JaJp,
        });

    let snap = h.ctrl.snapshot();
    let lang_updates: Vec<&LanguageStatus> = snap
        .iter()
        .filter_map(|u| match u {
            SessionUpdate::Languages(status) => Some(status),
            _ => None,
        })
        .collect();
    assert_eq!(
        lang_updates.len(),
        1,
        "snapshot() must contain exactly one SessionUpdate::Languages"
    );
    assert_eq!(
        lang_updates[0],
        &LanguageStatus {
            caption: CaptionLocaleState::NeedsRestart {
                to: CaptionLocale::JaJp,
            },
            installed: vec![
                CaptionLocale::EnUs,
                CaptionLocale::JaJp,
                CaptionLocale::KoKr,
            ],
            target: Lang::De,
        }
    );
}

#[test]
fn lf_t6_set_translate_me_updates_gate_persists_speaker_key_and_includes_snapshot() {
    use rtt_session::update_tui_speaker_translate_me;
    use std::sync::atomic::AtomicBool;

    struct TranslateMeGate {
        inner: FakeEngineGate,
        translate_me: Arc<AtomicBool>,
    }

    impl EngineGate for TranslateMeGate {
        fn set_captions(&self, on: bool) {
            self.inner.set_captions(on);
        }
        fn set_translation(&self, on: bool) {
            self.inner.set_translation(on);
        }
        fn captions(&self) -> bool {
            self.inner.captions()
        }
        fn translation(&self) -> bool {
            self.inner.translation()
        }
        fn set_mic_captions(&self, on: bool) {
            self.inner.set_mic_captions(on);
        }
        fn mic_captions(&self) -> bool {
            self.inner.mic_captions()
        }
        fn mic_captions_state(&self) -> rtt_session_core::MicCaptionsState {
            self.inner.mic_captions_state()
        }
        fn request_caption_locale(&self, locale: CaptionLocale) {
            self.inner.request_caption_locale(locale);
        }
        fn caption_locale_state(&self) -> CaptionLocaleState {
            self.inner.caption_locale_state()
        }
        fn set_target_language(&self, lang: Lang) {
            self.inner.set_target_language(lang);
        }
        fn target_language(&self) -> Lang {
            self.inner.target_language()
        }
        fn set_translate_me(&self, on: bool) {
            self.translate_me.store(on, Ordering::SeqCst);
        }
        fn translate_me(&self) -> bool {
            self.translate_me.load(Ordering::SeqCst)
        }
    }

    let dir = TempDir::new("lf-t6");
    let data_dir = dir.path().join("data");
    let sessions_dir = dir.path().join("sessions");
    fs::create_dir_all(&data_dir).unwrap();
    fs::write(
        data_dir.join("tui.json"),
        "{\n  \"custom_top\": \"keep\",\n  \"speaker\": {\n    \"lag_max_ms\": 2100,\n    \"dominance\": 2.5,\n    \"translate_me\": false\n  }\n}\n",
    )
    .unwrap();

    let loaded = load_tui_config(&data_dir);
    let cfg =
        SessionControllerConfig::from_tui_config(&loaded.config, None, data_dir.clone(), kst());
    assert!(!cfg.translate_me);

    let flag = Arc::new(AtomicBool::new(true));
    let gate = Arc::new(TranslateMeGate {
        inner: FakeEngineGate::new(),
        translate_me: Arc::clone(&flag),
    });
    let mut ctrl = SessionController::new(
        SessionControllerConfig {
            sessions_dir,
            ..cfg
        },
        Box::new(FakeRecorder::new()),
        Box::new(FakePlayer::new()),
        gate,
        Arc::new(ManualClock::from_millis(BASE_TS_MS)),
    );

    // new() synced cfg.translate_me (false) to gate and snapshot includes TranslateMe(false).
    assert!(!flag.load(Ordering::SeqCst));
    assert!(ctrl.snapshot().contains(&SessionUpdate::TranslateMe(false)));

    // Enable live: updates gate, persists speaker.translate_me while preserving sibling & top keys.
    let u_on = ctrl.handle(SessionCommand::SetTranslateMe(true));
    assert_eq!(u_on, vec![SessionUpdate::TranslateMe(true)]);
    assert!(flag.load(Ordering::SeqCst));
    assert!(ctrl.snapshot().contains(&SessionUpdate::TranslateMe(true)));

    let raw = fs::read_to_string(data_dir.join("tui.json")).unwrap();
    let json: serde_json::Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(json["custom_top"], "keep");
    assert_eq!(json["speaker"]["lag_max_ms"], 2100);
    assert_eq!(json["speaker"]["dominance"], 2.5);
    assert_eq!(json["speaker"]["translate_me"], true);

    // Disable live: updates gate and persists false while keeping siblings.
    let u_off = ctrl.handle(SessionCommand::SetTranslateMe(false));
    assert_eq!(u_off, vec![SessionUpdate::TranslateMe(false)]);
    assert!(!flag.load(Ordering::SeqCst));
    let reloaded = load_tui_config(&data_dir);
    assert!(!reloaded.config.speaker.translate_me);
    assert_eq!(reloaded.config.speaker.lag_max_ms, 2100);

    // Corrupt tui.json is not overwritten.
    let corrupt_dir = TempDir::new("lf-t6-corrupt");
    fs::write(corrupt_dir.path().join("tui.json"), "{broken json").unwrap();
    assert!(!update_tui_speaker_translate_me(corrupt_dir.path(), true).unwrap());
    assert_eq!(
        fs::read_to_string(corrupt_dir.path().join("tui.json")).unwrap(),
        "{broken json"
    );
}
