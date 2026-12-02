//! Unit pin tests for `OpenAiClient` request body builders (`docs/llm-plan.md` 4.1 U-1, U-2).

use std::collections::BTreeMap;

use rtt_core::{
    BriefRequest, ComposeRequest, Config, ContextPair, Keynote, KeynoteKind, KeynoteRequest, Lang,
    NoteLine, Provider, ReplyRequest, SentenceId, Speaker, SummaryRequest, Timestamp,
    TranslateRequest,
};
use serde_json::{json, Value};

use super::*;

fn full_extra_with_reserved_and_response_format() -> BTreeMap<String, Value> {
    let mut extra = BTreeMap::new();
    extra.insert("model".to_string(), json!("override-model"));
    extra.insert(
        "messages".to_string(),
        json!([{"role": "user", "content": "override-messages"}]),
    );
    extra.insert("stream".to_string(), json!(false));
    extra.insert(
        "stream_options".to_string(),
        json!({"include_usage": false}),
    );
    extra.insert("temperature".to_string(), json!(0.25));
    extra.insert("response_format".to_string(), json!({"type": "text"}));
    extra
}

fn client_for_provider(provider: Provider, extra: BTreeMap<String, Value>) -> OpenAiClient {
    let cfg = Config {
        provider,
        api_base: "http://127.0.0.1:1/v1".to_string(),
        translate_model: "pin-translate-model".to_string(),
        translate_extra: extra.clone(),
        reply_model: "pin-reply-model".to_string(),
        reply_extra: extra.clone(),
        notes_model: "pin-notes-model".to_string(),
        notes_extra: extra,
        ..Config::default()
    };
    OpenAiClient::new(&cfg, KeySource::Missing)
}

fn assert_body_matches(bytes: &[u8], expected: &Value) {
    let parsed: Value = serde_json::from_slice(bytes).expect("body must be valid JSON");
    assert_eq!(&parsed, expected);
    let expected_bytes = serde_json::to_vec(expected).expect("serialize expected JSON");
    assert_eq!(bytes, expected_bytes.as_slice());
}

#[test]
fn u1_build_translate_body_custom_and_openai() {
    let req = TranslateRequest {
        id: SentenceId(7),
        text: "See you tomorrow.".to_string(),
        context: vec![ContextPair {
            source: "Good work today.".to_string(),
            translation: "Nice job today.".to_string(),
        }],
        source: Some(Lang::En),
        target: Lang::Ja,
        prompt_context: None,
    };
    let expected = json!({
        "messages": [
            {
                "content": translate_system_prompt(Some(Lang::En), Lang::Ja),
                "role": "system",
            },
            {
                "content": "\u{1f524} Good work today. \u{1f524}",
                "role": "user",
            },
            {
                "content": "Nice job today.",
                "role": "assistant",
            },
            {
                "content": "\u{1f524} See you tomorrow. \u{1f524}",
                "role": "user",
            },
        ],
        "model": "pin-translate-model",
        "response_format": { "type": "text" },
        "stream": false,
        "stream_options": { "include_usage": false },
        "temperature": 0.25,
    });

    for provider in [Provider::Custom, Provider::OpenAi] {
        let client = client_for_provider(provider, full_extra_with_reserved_and_response_format());
        let bytes = client
            .build_translate_body(&req)
            .expect("build_translate_body should succeed");
        assert_body_matches(&bytes, &expected);
    }
}

#[test]
fn u1_build_compose_body_custom_and_openai() {
    let req = ComposeRequest {
        text: "Can we move this to Friday?".to_string(),
        context: vec!["Are we ready for launch?".to_string()],
        source: Lang::Ko,
        target: Lang::En,
        prompt_context: None,
    };
    let expected = json!({
        "messages": [
            {
                "content": compose_system_prompt(Lang::Ko, Lang::En),
                "role": "system",
            },
            {
                "content": "Recent conversation (for reference only, do not translate):\n- Are we ready for launch?\n\nSentence to translate:\nCan we move this to Friday?",
                "role": "user",
            },
        ],
        "model": "pin-translate-model",
        "response_format": { "type": "text" },
        "stream": false,
        "stream_options": { "include_usage": false },
        "temperature": 0.25,
    });

    for provider in [Provider::Custom, Provider::OpenAi] {
        let client = client_for_provider(provider, full_extra_with_reserved_and_response_format());
        let bytes = client
            .build_compose_body(&req)
            .expect("build_compose_body should succeed");
        assert_body_matches(&bytes, &expected);
    }
}

#[test]
fn u1_build_reply_body_custom_and_openai() {
    let req = ReplyRequest {
        lines: vec![
            "That match was close.".to_string(),
            "Ready for another round?".to_string(),
        ],
        conversation: Some(Lang::En),
        gloss: Lang::Ko,
        prompt_context: None,
    };
    let expected = json!({
        "messages": [
            {
                "content": reply_system_prompt(Some(Lang::En), Lang::Ko),
                "role": "system",
            },
            {
                "content": "Transcript (oldest first):\n- That match was close.\n- Ready for another round?",
                "role": "user",
            },
        ],
        "model": "pin-reply-model",
        "response_format": { "type": "text" },
        "stream": true,
        "stream_options": { "include_usage": true },
        "temperature": 0.25,
    });

    for provider in [Provider::Custom, Provider::OpenAi] {
        let client = client_for_provider(provider, full_extra_with_reserved_and_response_format());
        let bytes = client
            .build_reply_body(&req)
            .expect("build_reply_body should succeed");
        assert_body_matches(&bytes, &expected);
    }
}

#[test]
fn u1_build_keynotes_body_custom_and_openai() {
    let req = KeynoteRequest {
        target: Lang::En,
        existing: vec!["API freeze is Tuesday.".to_string()],
        lines: vec![
            NoteLine {
                at: Timestamp::from_millis(1_000),
                speaker: Some(Speaker::Me),
                text: "Let us cut beta tomorrow.".to_string(),
            },
            NoteLine {
                at: Timestamp::from_millis(2_000),
                speaker: Some(Speaker::Them),
                text: "Sounds good.".to_string(),
            },
            NoteLine {
                at: Timestamp::from_millis(3_000),
                speaker: None,
                text: "Agenda moved on.".to_string(),
            },
        ],
    };
    let expected = json!({
        "messages": [
            {
                "content": keynotes_system_prompt(Lang::En),
                "role": "system",
            },
            {
                "content": "Existing key points (do not repeat):\n- API freeze is Tuesday.\n\nNew transcript lines (oldest first):\n- Me: Let us cut beta tomorrow.\n- Them: Sounds good.\n- Agenda moved on.",
                "role": "user",
            },
        ],
        "model": "pin-notes-model",
        "response_format": { "type": "text" },
        "temperature": 0.25,
    });

    for provider in [Provider::Custom, Provider::OpenAi] {
        let client = client_for_provider(provider, full_extra_with_reserved_and_response_format());
        let bytes = client
            .build_keynotes_body(&req)
            .expect("build_keynotes_body should succeed");
        assert_body_matches(&bytes, &expected);
    }
}

#[test]
fn u1_build_summary_body_custom_and_openai() {
    let req = SummaryRequest {
        title: "Weekly Sync".to_string(),
        target: Lang::En,
        keynotes: vec!["Beta cuts tomorrow.".to_string()],
        lines: vec![NoteLine {
            at: Timestamp::from_millis(1_000),
            speaker: Some(Speaker::Unknown),
            text: "Release notes are ready.".to_string(),
        }],
        truncated: true,
    };
    let expected = json!({
        "messages": [
            {
                "content": summary_system_prompt(Lang::En),
                "role": "system",
            },
            {
                "content": "Title: Weekly Sync\nNote: The transcript was truncated to fit the length limit; earlier lines were omitted and are covered only by the key points below.\n\nKey points so far:\n- Beta cuts tomorrow.\n\nTranscript (oldest first):\n- Them: Release notes are ready.",
                "role": "user",
            },
        ],
        "model": "pin-notes-model",
        "response_format": { "type": "text" },
        "stream": true,
        "stream_options": { "include_usage": true },
        "temperature": 0.25,
    });

    for provider in [Provider::Custom, Provider::OpenAi] {
        let client = client_for_provider(provider, full_extra_with_reserved_and_response_format());
        let bytes = client
            .build_summary_body(&req)
            .expect("build_summary_body should succeed");
        assert_body_matches(&bytes, &expected);
    }
}

#[test]
fn u1_build_brief_body_custom_and_openai() {
    let req = BriefRequest {
        title: "Release Review".to_string(),
        target: Lang::En,
        summary_markdown: "## Overview\nShip on Monday.".to_string(),
        keynotes: vec![Keynote {
            at: Timestamp::from_millis(1_000),
            text: "Ship on Monday.".to_string(),
            kind: KeynoteKind::Auto,
        }],
        lines: vec![NoteLine {
            at: Timestamp::from_millis(2_000),
            speaker: Some(Speaker::Me),
            text: "I will tag v0.9.".to_string(),
        }],
    };
    // Both Custom and OpenAi must have extra's response_format win over default json_object.
    let expected = json!({
        "messages": [
            {
                "content": brief_system_prompt(Lang::En),
                "role": "system",
            },
            {
                "content": "Title: Release Review\n\nSummary:\n## Overview\nShip on Monday.\n\nKey points:\n- Ship on Monday.\n\nTranscript (oldest first):\n- Me: I will tag v0.9.",
                "role": "user",
            },
        ],
        "model": "pin-notes-model",
        "response_format": { "type": "text" },
        "temperature": 0.25,
    });

    for provider in [Provider::Custom, Provider::OpenAi] {
        let client = client_for_provider(provider, full_extra_with_reserved_and_response_format());
        let bytes = client
            .build_brief_body(&req, false)
            .expect("build_brief_body should succeed");
        assert_body_matches(&bytes, &expected);
    }
}

#[test]
fn u2_build_brief_body_retry_hint_false_and_true() {
    let req = BriefRequest {
        title: "Release Review".to_string(),
        target: Lang::En,
        summary_markdown: "## Overview\nShip on Monday.".to_string(),
        keynotes: vec![Keynote {
            at: Timestamp::from_millis(1_000),
            text: "Ship on Monday.".to_string(),
            kind: KeynoteKind::Auto,
        }],
        lines: vec![NoteLine {
            at: Timestamp::from_millis(2_000),
            speaker: Some(Speaker::Them),
            text: "Confirmed.".to_string(),
        }],
    };

    let mut extra = BTreeMap::new();
    extra.insert("temperature".to_string(), json!(0.1));

    let user_msg = "Title: Release Review\n\nSummary:\n## Overview\nShip on Monday.\n\nKey points:\n- Ship on Monday.\n\nTranscript (oldest first):\n- Them: Confirmed.";
    let retry_msg = "Your previous response was not valid JSON matching the required schema. Return ONLY the single valid JSON object with keys decisions, actions, and questions.";

    let openai_client = client_for_provider(Provider::OpenAi, extra.clone());
    let expected_openai_first = json!({
        "messages": [
            { "content": brief_system_prompt(Lang::En), "role": "system" },
            { "content": user_msg, "role": "user" },
        ],
        "model": "pin-notes-model",
        "response_format": { "type": "json_object" },
        "temperature": 0.1,
    });
    let expected_openai_retry = json!({
        "messages": [
            { "content": brief_system_prompt(Lang::En), "role": "system" },
            { "content": user_msg, "role": "user" },
            { "content": retry_msg, "role": "user" },
        ],
        "model": "pin-notes-model",
        "response_format": { "type": "json_object" },
        "temperature": 0.1,
    });
    assert_body_matches(
        &openai_client.build_brief_body(&req, false).unwrap(),
        &expected_openai_first,
    );
    assert_body_matches(
        &openai_client.build_brief_body(&req, true).unwrap(),
        &expected_openai_retry,
    );

    let custom_client = client_for_provider(Provider::Custom, extra);
    let expected_custom_first = json!({
        "messages": [
            { "content": brief_system_prompt(Lang::En), "role": "system" },
            { "content": user_msg, "role": "user" },
        ],
        "model": "pin-notes-model",
        "temperature": 0.1,
    });
    let expected_custom_retry = json!({
        "messages": [
            { "content": brief_system_prompt(Lang::En), "role": "system" },
            { "content": user_msg, "role": "user" },
            { "content": retry_msg, "role": "user" },
        ],
        "model": "pin-notes-model",
        "temperature": 0.1,
    });
    assert_body_matches(
        &custom_client.build_brief_body(&req, false).unwrap(),
        &expected_custom_first,
    );
    assert_body_matches(
        &custom_client.build_brief_body(&req, true).unwrap(),
        &expected_custom_retry,
    );
}
