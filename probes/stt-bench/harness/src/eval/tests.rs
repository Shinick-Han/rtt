use super::*;

#[test]
fn normalized_character_and_word_distances() {
    assert_eq!(cer("한 글, ABC!", "한글abc"), 0.0);
    assert_eq!(cer("abcd", "aXcd?"), 0.25);
    assert_eq!(wer("Don't LOSE this.", "dont this!"), 1.0 / 3.0);
    assert_eq!(wer("one", "one two three"), 2.0);
    assert_eq!(cer("가나", ""), 1.0);
    assert!(has_hangul_ko("이번 PR에서 WASAPI loopback fix 했어요"));
    assert!(!has_hangul_ko("We need to deploy the fix"));
    assert!(!has_hangul_ko("PR 가"));
}

fn partial(at_ms: u64, text: &str) -> SttEvent {
    SttEvent::Partial {
        at_ms,
        text: text.into(),
    }
}

fn final_text(at_ms: u64, text: &str, lang: Option<&str>) -> SttEvent {
    SttEvent::Final {
        at_ms,
        text: text.into(),
        detected_lang: lang.map(String::from),
    }
}

#[test]
fn aligns_finals_and_partials_then_scores_matching_turns() {
    let turn = |id: &str, lang: &str, reference: &str, start_ms, end_ms| TurnSpan {
        id: id.into(),
        lang: lang.into(),
        reference: Some(reference.into()),
        start_ms,
        end_ms,
    };
    let stream = PreparedStream {
        name: "fixture".into(),
        pcm: vec![],
        sample_rate_hz: 16000,
        terms: ["PR", "RTT", "absent"].map(String::from).into(),
        turns: vec![
            turn("1", "ko-en", "이번 PR", 0, 100),
            turn("2", "en", "fix RTT", 200, 300),
        ],
    };
    let events = [
        partial(200, "fixed"),
        partial(15, "이번"),
        partial(10, "  "),
        partial(20, "이거"),
        final_text(190, "pr", None),
        final_text(95, "이번", Some("ko")),
        final_text(290, "오류 | fix", Some("ko")),
    ];
    let md = report("backend", "model", &stream, &events);
    assert!(md.contains("| 1 | ko-en | 이번 PR | 이번 pr | ko | true / true / true | 15 | 90 |"));
    assert!(
        md.contains(r"| 2 | en | fix RTT | 오류 \| fix | ko | false / true / true | 0 | -10 |")
    );
    assert!(md.contains("| Partial rewrites | 2/4 (50.0%) |"));
    assert!(md.contains("| TTFP p50 / p95 (ms) | 0 / 15 |"));
    assert!(md.contains("| Final p50 / p95 (ms) | -10 / 90 |"));
    assert!(md.contains("| Mean CER (ko, ko-en) | 0.0% |"));
    assert!(md.contains("| Mean WER (en) | 100.0% |"));
    assert!(md.contains("| Term recall | 1/2 (50.0%) |"));
    assert!(md.contains("| English false skips (detected / Hangul) | 1 / 1 |"));
}

#[test]
fn final_only_and_missing_reference() {
    let turn = TurnSpan {
        id: "solo".into(),
        lang: "ko".into(),
        reference: None,
        start_ms: 10,
        end_ms: 30,
    };
    let stream = PreparedStream {
        name: "test".into(),
        turns: vec![turn],
        pcm: vec![],
        sample_rate_hz: 16000,
        terms: vec![],
    };
    let md = report(
        "backend",
        "model",
        &stream,
        &[partial(5, "before"), final_text(40, "완료", None)],
    );
    assert!(md.contains("| solo | ko | - | 완료 | - | true / false / true | 30 | 10 |"));
    assert!(md.contains("| Mean CER (ko, ko-en) | - |"));
    assert!(md.contains("| Term recall | 0/0 (-) |"));
}
