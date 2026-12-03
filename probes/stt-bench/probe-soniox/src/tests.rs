use super::*;

#[test]
fn init_config_matches_pcm_and_only_includes_requested_terms() {
    let terms = vec!["Stackbite".into()];
    let expected = json!({
        "model": "custom-model", "audio_format": "pcm_s16le", "sample_rate": 16000,
        "num_channels": 1, "language_hints": ["ko", "en"], "enable_endpoint_detection": true,
        "enable_language_identification": true
    });
    assert_eq!(build_init_config("custom-model", &terms, false), expected);
    assert_eq!(build_init_config("custom-model", &[], true), expected);
    let config = build_init_config("custom-model", &terms, true);
    assert_eq!(config["context"], json!({"terms": ["Stackbite"]}));
}

#[test]
fn partial_replaces_previous_hypothesis_and_suppresses_repeats() {
    let mut a = TokenAssembler::default();
    let first = r#"{"tokens":[{"text":"안녕 ","is_final":true},{"text":"word","is_final":false}]}"#;
    let revised = r#"{"tokens":[{"text":"world","is_final":false}]}"#;
    assert!(!a.receive(first, 30).unwrap());
    a.receive(revised, 60).unwrap();
    a.receive(revised, 90).unwrap();
    assert!(matches!(&a.events[..], [
        SttEvent::Partial {text: first, at_ms: 30},
        SttEvent::Partial {text: second, at_ms: 60},
    ] if first == "안녕 word" && second == "안녕 world"));
}

#[test]
fn final_language_counts_non_space_characters_and_resets_at_each_endpoint() {
    let mut a = TokenAssembler::default();
    a.receive(
        r#"{"tokens":[{"text":"오늘","is_final":true,"language":"ko"}]}"#,
        10,
    )
    .unwrap();
    a.receive(
        r#"{"tokens":[
        {"text":" 회의     ","is_final":true,"language":"ko"},
        {"text":"hello","is_final":true,"language":"en"},
        {"text":"<end>","is_final":true},
        {"text":"오늘","is_final":true,"language":"ko"},
        {"text":"<fin>","is_final":true}
    ]}"#,
        20,
    )
    .unwrap();
    assert!(matches!(&a.events[..], [
        SttEvent::Partial {..},
        SttEvent::Final {text: mixed, at_ms: 20, detected_lang: Some(en)},
        SttEvent::Final {text: korean, at_ms: 20, detected_lang: Some(ko)},
    ] if mixed == "오늘 회의     hello" && en == "en" && korean == "오늘" && ko == "ko"));
}

#[test]
fn finished_flushes_only_committed_text_once() {
    let mut a = TokenAssembler::default();
    a.receive(
        r#"{"tokens":[{"text":" okay","is_final":true},{"text":" maybe","is_final":false}]}"#,
        12,
    )
    .unwrap();
    assert!(a.receive(r#"{"finished":true}"#, 34).unwrap());
    a.finish_turn(40);
    assert!(
        matches!(a.events.last(), Some(SttEvent::Final {text, at_ms: 34, detected_lang: None}) if text == "okay")
    );
    assert_eq!(
        a.events
            .iter()
            .filter(|e| matches!(e, SttEvent::Final { .. }))
            .count(),
        1
    );
}

#[test]
fn error_frames_fail_without_echoing_response_text() {
    let mut a = TokenAssembler::default();
    for frame in [
        r#"{"error_message":"private server message"}"#,
        r#"{"error_code":"private server code"}"#,
        r#"{"error_code":401,"finished":true}"#,
    ] {
        let error = a.receive(frame, 42).unwrap_err().to_string();
        assert!(!error.contains("private"));
    }
    assert!(a.events.is_empty());
    assert!(
        !a.receive(r#"{"error_code":"","error_message":""}"#, 43)
            .unwrap()
    );
}
