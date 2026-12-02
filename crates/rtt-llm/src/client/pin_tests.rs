//! Unit pin tests for `OpenAiClient` request body builders (`docs/llm-plan.md` 4.1 U-1, U-2).

use std::collections::BTreeMap;

use rtt_core::{
    BriefRequest, ComposeRequest, Config, ContextPair, GlossaryEntry, Keynote, KeynoteKind,
    KeynoteRequest, Lang, NoteLine, PromptContext, Provider, ReplyRequest, SentenceId, Speaker,
    SummaryRequest, Timestamp, TranslateRequest,
};
use serde_json::{json, Value};

use super::*;

#[test]
fn m3_format_note_line_prefers_me_then_speaker_label_then_legacy() {
    let line = |speaker: Option<Speaker>, label: Option<&str>| NoteLine {
        at: Timestamp::from_millis(0),
        speaker,
        text: "Ship it.".to_string(),
        speaker_label: label.map(str::to_string),
    };
    assert_eq!(
        format_note_line(&line(Some(Speaker::Me), Some("Alice"))),
        "Me: Ship it."
    );
    assert_eq!(
        format_note_line(&line(Some(Speaker::Them), Some("Alice"))),
        "Alice: Ship it."
    );
    assert_eq!(
        format_note_line(&line(None, Some("Speaker 2"))),
        "Speaker 2: Ship it."
    );
    assert_eq!(
        format_note_line(&line(Some(Speaker::Them), Some(""))),
        "Them: Ship it."
    );
    assert_eq!(
        format_note_line(&line(Some(Speaker::Unknown), None)),
        "Them: Ship it."
    );
    assert_eq!(format_note_line(&line(None, None)), "Ship it.");
}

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
                speaker_label: None,
            },
            NoteLine {
                at: Timestamp::from_millis(2_000),
                speaker: Some(Speaker::Them),
                text: "Sounds good.".to_string(),
                speaker_label: None,
            },
            NoteLine {
                at: Timestamp::from_millis(3_000),
                speaker: None,
                text: "Agenda moved on.".to_string(),
                speaker_label: None,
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
            speaker_label: None,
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
            speaker_label: None,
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
            speaker_label: None,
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

fn m1_t3_prompt_context() -> PromptContext {
    let entry = |term: &str, aliases: &[&str], note: Option<&str>| GlossaryEntry {
        term: term.to_string(),
        aliases: aliases.iter().map(|alias| (*alias).to_string()).collect(),
        note: note.map(str::to_string),
    };
    PromptContext {
        topic: Some("RTT release planning".to_string()),
        notes: vec!["API freeze is Tuesday.".to_string()],
        glossary: vec![
            entry("RTT", &[], None),
            entry("Stackbite", &["stack byte"], None),
            entry("Live Captions", &[], Some("Windows speech-to-text")),
            entry("Conduit", &["con do it"], Some("agent delegation runtime")),
        ],
        background: Vec::new(),
    }
}

/// Builds translate, compose and reply bodies that differ only in `prompt_context`.
fn m1_t3_bodies(client: &OpenAiClient, prompt_context: Option<PromptContext>) -> [Vec<u8>; 3] {
    let translate = TranslateRequest {
        id: SentenceId(3),
        text: "stack byte ships today".to_string(),
        context: vec![ContextPair {
            source: "Is the build green?".to_string(),
            translation: "Build is green?".to_string(),
        }],
        source: Some(Lang::En),
        target: Lang::Ja,
        prompt_context: prompt_context.clone(),
    };
    let compose = ComposeRequest {
        text: "Can we ship Stackbite on Friday?".to_string(),
        context: vec!["Release is close.".to_string()],
        source: Lang::Ja,
        target: Lang::En,
        prompt_context: prompt_context.clone(),
    };
    let reply = ReplyRequest {
        lines: vec!["Did stack byte ship?".to_string()],
        conversation: Some(Lang::En),
        gloss: Lang::Ja,
        prompt_context,
    };
    [
        client
            .build_translate_body(&translate)
            .expect("translate body"),
        client.build_compose_body(&compose).expect("compose body"),
        client.build_reply_body(&reply).expect("reply body"),
    ]
}

fn m1_t3_base_system_prompts() -> [String; 3] {
    [
        translate_system_prompt(Some(Lang::En), Lang::Ja),
        compose_system_prompt(Lang::Ja, Lang::En),
        reply_system_prompt(Some(Lang::En), Lang::Ja),
    ]
}

#[test]
fn m1_t3_none_and_empty_prompt_context_keep_bodies_byte_identical() {
    let client = client_for_provider(
        Provider::OpenAi,
        full_extra_with_reserved_and_response_format(),
    );
    let plain = m1_t3_bodies(&client, None);

    assert_eq!(m1_t3_bodies(&client, Some(PromptContext::default())), plain);
    let blank_topic = PromptContext {
        topic: Some(" \n ".to_string()),
        ..PromptContext::default()
    };
    assert_eq!(m1_t3_bodies(&client, Some(blank_topic)), plain);

    for (body, base) in plain.iter().zip(m1_t3_base_system_prompts()) {
        let parsed: Value = serde_json::from_slice(body).expect("body must be valid JSON");
        assert_eq!(parsed["messages"][0]["content"], Value::String(base));
    }
}

#[test]
fn m1_t3_prompt_context_is_appended_to_translate_compose_reply_system_message() {
    let client = client_for_provider(
        Provider::OpenAi,
        full_extra_with_reserved_and_response_format(),
    );
    let ctx = m1_t3_prompt_context();
    let block = format_prompt_context(&ctx).expect("non-empty context renders");
    let plain = m1_t3_bodies(&client, None);
    let with_ctx = m1_t3_bodies(&client, Some(ctx));

    for ((plain, with_ctx), base) in plain.iter().zip(&with_ctx).zip(m1_t3_base_system_prompts()) {
        let mut parsed: Value = serde_json::from_slice(with_ctx).expect("body must be valid JSON");
        let system = parsed["messages"][0]["content"]
            .as_str()
            .expect("system content")
            .to_string();
        assert_eq!(system, format!("{base}\n\n{block}"));
        assert!(system.contains("\n\nSession context (use to disambiguate speech-to-text"));
        assert!(system.contains("\nTopic: RTT release planning\nGlossary:\n- RTT\n"));
        assert!(system.contains("\n- Stackbite (often misheard as: stack byte)\n"));
        assert!(system.contains("\n- Live Captions \u{2014} Windows speech-to-text\n"));
        assert!(system.contains(
            "\n- Conduit (often misheard as: con do it) \u{2014} agent delegation runtime\n"
        ));
        assert!(system.ends_with("\nRecent session notes:\n- API freeze is Tuesday."));

        // Only the system message changes; every other field and message stays as before.
        parsed["messages"][0]["content"] = Value::String(base);
        let plain: Value = serde_json::from_slice(plain).expect("body must be valid JSON");
        assert_eq!(parsed, plain);
    }
}

#[test]
fn m2_t3_vault_background_is_appended_after_notes_in_translate_compose_reply_system_message() {
    let client = client_for_provider(
        Provider::OpenAi,
        full_extra_with_reserved_and_response_format(),
    );
    let ctx = PromptContext {
        background: vec![
            "[RTT Roadmap] M2 connects the Obsidian vault.".to_string(),
            "[Decisions] Keep the TUI only.".to_string(),
        ],
        ..m1_t3_prompt_context()
    };
    let block = format_prompt_context(&ctx).expect("non-empty context renders");
    let plain = m1_t3_bodies(&client, None);
    let with_ctx = m1_t3_bodies(&client, Some(ctx));

    for ((plain, with_ctx), base) in plain.iter().zip(&with_ctx).zip(m1_t3_base_system_prompts()) {
        let mut parsed: Value = serde_json::from_slice(with_ctx).expect("body must be valid JSON");
        let system = parsed["messages"][0]["content"]
            .as_str()
            .expect("system content")
            .to_string();
        assert_eq!(system, format!("{base}\n\n{block}"));
        assert!(system.ends_with(
            "\nRecent session notes:\n- API freeze is Tuesday.\nVault background:\n- [RTT Roadmap] M2 connects the Obsidian vault.\n- [Decisions] Keep the TUI only."
        ));

        parsed["messages"][0]["content"] = Value::String(base);
        let plain: Value = serde_json::from_slice(plain).expect("body must be valid JSON");
        assert_eq!(parsed, plain);
    }

    // Blank excerpts render nothing, so bodies stay byte-identical to the M1 context.
    let blank_background = PromptContext {
        background: vec![" ".to_string(), "\n\t".to_string()],
        ..m1_t3_prompt_context()
    };
    assert_eq!(
        m1_t3_bodies(&client, Some(blank_background)),
        m1_t3_bodies(&client, Some(m1_t3_prompt_context()))
    );
}
