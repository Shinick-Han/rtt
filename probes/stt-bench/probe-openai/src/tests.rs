use super::*;

#[test]
fn session_update_configures_transcription_and_vad() {
    let terms = ["WASAPI".into(), "한국어".into()];
    let session = build_session_update("model-a", "server_vad", &terms, true);
    assert_eq!(
        session,
        json!({"type": "session.update", "session": {
            "type": "transcription", "audio": {"input": {
                "format": {"type": "audio/pcm", "rate": 24000},
                "turn_detection": {"type": "server_vad"},
                "transcription": {"model": "model-a", "prompt": "Domain terms: WASAPI, 한국어"}
            }}
        }})
    );

    for (terms, use_terms) in [(&terms[..], false), (&[][..], true)] {
        let session = build_session_update("model-b", "semantic_vad", terms, use_terms);
        let input = &session["session"]["audio"]["input"];
        assert_eq!(input["turn_detection"], json!({"type": "semantic_vad"}));
        assert_eq!(input["transcription"], json!({"model": "model-b"}));
    }
}

#[test]
fn audio_append_preserves_little_endian_pcm() {
    let frame = encode_audio_append(&[0x1234, -2, i16::MIN]);
    assert_eq!(frame["type"], "input_audio_buffer.append");
    let bytes = STANDARD.decode(frame["audio"].as_str().unwrap()).unwrap();
    assert_eq!(bytes, [0x34, 0x12, 0xfe, 0xff, 0, 0x80]);
}

#[test]
fn deltas_accumulate_per_item_until_completion() {
    let mut partials = HashMap::new();
    let mut events = Vec::new();
    let mut deliver = |kind: &str, id: &str, mut fields: Value, at_ms| {
        fields["type"] = json!(format!(
            "conversation.item.input_audio_transcription.{kind}"
        ));
        fields["item_id"] = json!(id);
        handle_server_message(&fields.to_string(), at_ms, &mut partials, &mut events).unwrap();
    };
    deliver("delta", "a", json!({"delta":"안"}), 10);
    deliver("delta", "b", json!({"delta":"wait"}), 20);
    deliver("delta", "a", json!({"delta":"녕"}), 30);
    deliver(
        "completed",
        "a",
        json!({"transcript":" 안녕하세요 ", "language":"ko"}),
        40,
    );
    deliver("completed", "c", json!({"transcript":"hello"}), 50);
    deliver("completed", "d", json!({"transcript":"  "}), 60);

    assert_eq!(partials, HashMap::from([("b".into(), "wait".into())]));
    assert!(matches!(&events[..], [
        SttEvent::Partial { text: a, at_ms: 10 },
        SttEvent::Partial { text: b, at_ms: 20 },
        SttEvent::Partial { text: ab, at_ms: 30 },
        SttEvent::Final { text: ko, at_ms: 40, detected_lang: Some(lang) },
        SttEvent::Final { text: en, at_ms: 50, detected_lang: None },
    ] if a == "안" && b == "wait" && ab == "안녕" && ko == "안녕하세요" && lang == "ko" && en == "hello"));
}

#[test]
fn reports_server_errors() {
    for kind in [
        "error",
        "conversation.item.input_audio_transcription.failed",
    ] {
        let msg = json!({"type":kind, "error":{"message":"invalid model"}});
        let err = handle_server_message(&msg.to_string(), 5, &mut HashMap::new(), &mut vec![]);
        assert_eq!(err, Err("invalid model".into()));
    }
}
