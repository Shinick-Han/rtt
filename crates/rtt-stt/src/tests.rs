use super::*;
use crate::{
    audio::*,
    openai::OpenAiProtocolState as OpenAi,
    soniox::SonioxProtocolState as Soniox,
    stream::{Connection, Provider, SessionEnd, Source},
    ws::WsConnectError,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use rtt_core::{SecretText, SystemClock};
use rtt_session_core::{MicCaptionMode, SttAudioFrame};
use serde_json::{json, Value};
use std::{
    collections::VecDeque,
    io::{self, Read, Write},
    sync::{
        atomic::{AtomicU8, AtomicUsize, Ordering},
        mpsc, Arc, Mutex,
    },
    time::Instant,
};
use tungstenite::{protocol::Role, Message, WebSocket};

fn frame(n: usize, voiced: bool) -> SttAudioFrame {
    SttAudioFrame {
        at: Timestamp(n as i64 * 20),
        samples_16k: [n as f32 / 100.; 320],
        voiced,
    }
}

#[test]
fn gate_keeps_latest_300_ms_and_restarts_silence_count_on_voice() {
    let mut gate = AudioGate::default();
    assert!(gate.idle());
    for n in 0..25 {
        assert!(gate.push(frame(n, false)).is_empty());
    }
    let roll = gate.push(frame(25, true));
    assert_eq!(roll.len(), 3);
    let samples = roll.concat();
    for (n, chunk) in samples.chunks(320).enumerate() {
        assert_eq!(chunk, f32_to_i16(&frame(n + 10, false).samples_16k));
    }
    for _ in 0..149 {
        gate.push(frame(0, false));
    }
    assert!(!gate.idle());
    gate.push(frame(1, true));
    for _ in 0..149 {
        gate.push(frame(0, false));
    }
    assert!(!gate.idle());
    gate.push(frame(0, false));
    assert!(gate.idle());
    for _ in 0..30 {
        assert!(gate.push(frame(0, false)).is_empty());
    }
    assert_eq!(gate.push(frame(1, true)), vec![vec![0; 1600]; 3]);
}

#[test]
fn converts_pcm_and_interpolates_two_to_three() {
    assert_eq!(upsample_16k_to_24k(&vec![0.; 1600]).len(), 2400);
    assert_eq!(
        upsample_16k_to_24k(&[-0.75, 0., 0.75, 0.]),
        [-24576, -8192, 8192, 24576, 8192, 0]
    );
    assert!(upsample_16k_to_24k(&[]).is_empty());
    assert_eq!(
        f32_to_i16(&[-2., -1., 0., 1., 2.]),
        [-32768, -32768, 0, 32767, 32767]
    );
}

#[test]
fn prices_round_once_per_interval() {
    assert_eq!(usd_micros_for_audio(DEFAULT_OPENAI_STT_MODEL, 60_000), 3000);
    assert_eq!(usd_micros_for_audio("gpt-4o-transcribe", 60_000), 6000);
    assert_eq!(usd_micros_for_audio(DEFAULT_SONIOX_STT_MODEL, 1000), 33);
    assert_eq!(usd_micros_for_audio(DEFAULT_SONIOX_STT_MODEL, 2000), 67);
    assert_eq!(usd_micros_for_audio("custom", 60_000), 0);
    for (model, plain, translated) in [
        (DEFAULT_SONIOX_STT_MODEL, 2000, 3000),
        (DEFAULT_OPENAI_STT_MODEL, 3000, 3000),
    ] {
        assert_eq!(usd_micros_for_audio_mode(model, 60_000, false), plain);
        assert_eq!(usd_micros_for_audio_mode(model, 60_000, true), translated);
    }
}

#[test]
fn tls_and_handshake_failures_never_reflect_request_values() {
    assert!(ws::build_tls_config().unwrap().enable_sni);
    assert_eq!(
        ws::connect_wss("ws://localhost/", &[]).unwrap_err(),
        "expected a wss:// URL".into()
    );
    let error =
        ws::connect_wss("wss://localhost/", &[("Authorization", "fake\nprivate")]).unwrap_err();
    assert_eq!(error, "invalid header value".into());
    for code in [401, 403] {
        assert_eq!(
            WsConnectError::status(code),
            WsConnectError::AuthRejected(code)
        );
    }
    assert!(matches!(
        WsConnectError::status(503),
        WsConnectError::Transient(_)
    ));
}

#[test]
fn provider_config_and_wire_audio_match_probes() {
    let terms: Vec<_> = (0..51).map(|n| n.to_string()).collect();
    let init = OpenAi::init(OpenAi::MODEL, &terms, SonioxLiveOptions::default());
    assert_eq!(init["type"], "session.update");
    let input = &init["session"]["audio"]["input"];
    assert_eq!(input["format"], json!({"type":"audio/pcm","rate":24000}));
    assert_eq!(input["turn_detection"], json!({"type":"server_vad"}));
    assert_eq!(
        input["transcription"],
        json!({"model":"gpt-4o-mini-transcribe","prompt":format!("Domain terms: {}",terms[..50].join(", "))})
    );
    assert!(
        OpenAi::init("custom", &[], SonioxLiveOptions::default())["session"]["audio"]["input"]
            ["transcription"]
            .get("prompt")
            .is_none()
    );
    let init = Soniox::init(Soniox::MODEL, &terms, SonioxLiveOptions::default());
    assert_eq!(
        init,
        json!({"model":"stt-rt-v6","context":{"terms":terms[..50]},"audio_format":"pcm_s16le","sample_rate":16000,"num_channels":1,"language_hints":["ko","en"],"enable_language_identification":true,"enable_endpoint_detection":true})
    );
    assert!(Soniox::init("custom", &[], SonioxLiveOptions::default())
        .get("context")
        .is_none());
    let samples = [0.5; 1600];
    let Message::Text(text) = OpenAi::audio(&samples) else {
        panic!("expected JSON");
    };
    let append: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(append["type"], "input_audio_buffer.append");
    assert_eq!(
        STANDARD.decode(append["audio"].as_str().unwrap()).unwrap(),
        [0, 64].repeat(2400)
    );
    assert_eq!(
        Soniox::audio(&samples),
        Message::binary([0, 64].repeat(1600))
    );
}

fn events() -> (CaptionSink, mpsc::Receiver<CaptionEvent>) {
    let (tx, rx) = mpsc::channel();
    (Box::new(move |event| tx.send(event).unwrap()), rx)
}

fn transitions<P: Provider>(
    steps: Vec<(i64, Value)>,
) -> Result<Vec<SentenceUpdate>, WsConnectError> {
    transitions_on::<P>(&Connection::default(), &StreamMeta::default(), steps)
}

fn transitions_on<P: Provider>(
    conn: &Connection,
    meta: &StreamMeta,
    steps: Vec<(i64, Value)>,
) -> Result<Vec<SentenceUpdate>, WsConnectError> {
    let (sink, rx) = events();
    let mut provider = P::default();
    let mut next = SentenceId(1);
    for (at, msg) in steps {
        provider.receive(
            msg,
            &mut Output {
                next: &mut next,
                now: Timestamp(at),
                sink: &sink,
                meta,
                conn,
            },
        )?;
    }
    Ok(rx
        .try_iter()
        .map(|event| match event {
            CaptionEvent::Sentence(sentence) => sentence,
            _ => panic!("expected sentence"),
        })
        .collect())
}

fn openai_event(kind: &str, id: &str, text: &str) -> Value {
    json!({"type":format!("conversation.item.input_audio_transcription.{kind}"),"item_id":id,"transcript":text,"delta":text})
}

#[test]
fn openai_matches_speech_windows_to_items_and_uses_fallback() {
    let s = transitions::<OpenAi>(vec![
        (1000, json!({"type":"input_audio_buffer.speech_started"})),
        (1900, json!({"type":"input_audio_buffer.speech_stopped"})),
        (
            2000,
            json!({"type":"input_audio_buffer.committed","item_id":"a"}),
        ),
        (
            3000,
            json!({"type":"input_audio_buffer.committed","item_id":"b"}),
        ),
        (3020, openai_event("delta", "a", " hi")),
        (3030, openai_event("delta", "a", "    there  ")),
        (3040, openai_event("completed", "a", "Hi there. ")),
        (3100, openai_event("completed", "b", " Next")),
        (3200, openai_event("completed", "c", "   ")),
    ])
    .unwrap();
    assert_eq!(s.len(), 4);
    assert_eq!(
        (s[0].text.as_str(), s[1].text.as_str(), s[2].text.as_str()),
        ("hi", "hi there", "Hi there.")
    );
    for u in &s[..3] {
        assert_eq!(u.id, SentenceId(1));
        assert_eq!(u.speech_window, Some((Timestamp(700), Timestamp(1900))));
        assert_eq!(u.detected_lang, None);
    }
    assert_eq!(
        (s[0].phase, s[1].phase, s[2].phase),
        (Phase::Open, Phase::Open, Phase::Closed)
    );
    assert_eq!(s[3].id, SentenceId(2));
    assert_eq!(s[3].speech_window, Some((Timestamp(2000), Timestamp(3000))));
}

#[test]
fn long_unicode_turn_closes_full_segments_and_preserves_tail_id() {
    let text = "é".repeat(401);
    let s = transitions::<OpenAi>(vec![
        (1, openai_event("delta", "a", &text)),
        (2, openai_event("completed", "a", &text)),
    ])
    .unwrap();
    assert_eq!(s.len(), 3);
    assert_eq!(
        (s[0].text.chars().count(), s[0].phase),
        (400, Phase::Closed)
    );
    assert_eq!(s[1].id, s[2].id);
    assert_eq!((&s[2].text, s[2].phase), (&"é".to_owned(), Phase::Closed));
}

fn token(text: &str, stable: bool, lang: &str) -> Value {
    json!({"text":text,"is_final":stable,"language":lang})
}

#[test]
fn soniox_replaces_interim_and_closes_multiple_turns_in_one_response() {
    let s = transitions::<Soniox>(vec![
        (200,json!({"tokens":[token("two",true,"en"),token(" guesses",false,"fr")]})),
        (300,json!({"tokens":[token(" sieben",true,"de"),token("  ",true,"fr"),token("<end>",true,""),
            token("fresh",true,"en"),token("<fin>",true,"")]})),
        (500,json!({"tokens":[token("last",true,"fr")],"finished":true})),
    ]).unwrap();
    assert_eq!(s.len(), 6);
    assert_eq!(
        (s[0].text.as_str(), s[1].text.as_str()),
        ("two guesses", "two sieben")
    );
    assert_eq!(s[1].id, s[0].id);
    assert_eq!(s[1].detected_lang.as_deref(), Some("de"));
    assert_eq!(s[1].speech_window, Some((Timestamp(200), Timestamp(300))));
    for (index, pair) in s.chunks(2).enumerate() {
        assert_eq!(pair[0].phase, Phase::Open);
        assert_eq!(pair[1].phase, Phase::Closed);
        assert_eq!(pair[1].id, SentenceId(index as u64 + 1));
    }
}

#[test]
fn provider_auth_errors_are_terminal_and_ignore_server_messages() {
    for code in [401, 403] {
        assert_eq!(
            transitions::<Soniox>(vec![(
                1,
                json!({"error_code":code.to_string(),"error_message":"private"})
            )]),
            Err(WsConnectError::AuthRejected(code))
        );
    }
    let auth = json!({"type":"error","error":{"code":"invalid_api_key","message":"private"}});
    assert_eq!(
        transitions::<OpenAi>(vec![(1, auth)]),
        Err(WsConnectError::AuthRejected(401))
    );
    let error = json!({"type":"conversation.item.input_audio_transcription.failed","error":{"message":"private"}});
    assert_eq!(
        transitions::<OpenAi>(vec![(1, error)]),
        Err("OpenAI transcription failed".into())
    );
}

#[test]
fn unavailable_emits_once_then_returns_on_stop() {
    let (sink, rx) = events();
    let stop = StopToken::new();
    let token = stop.clone();
    let worker = thread::spawn(move || {
        Box::new(UnavailableCaptionSource::new("missing key")).run(sink, token)
    });
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        CaptionEvent::Status(SourceStatus::Unavailable {
            reason: "missing key".into()
        })
    );
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(70)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    let start = Instant::now();
    stop.stop();
    worker.join().unwrap();
    assert!(start.elapsed() < Duration::from_millis(500));
}

// An in-memory WebSocket peer. Captured client bytes can be decoded again as server input.
#[derive(Default)]
struct Peer {
    bytes: Vec<u8>,
    stall_binary_once: bool,
    disconnect_after: Option<usize>,
    binaries: usize,
    /// Server messages, each readable once this many audio messages have arrived.
    replies: VecDeque<(usize, Value)>,
}

impl Read for Peer {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some((_, reply)) = self.replies.pop_front_if(|r| r.0 <= self.binaries) {
            let text = reply.to_string();
            let mut wire = vec![0x81, 126];
            wire.extend((text.len() as u16).to_be_bytes());
            wire.extend(text.as_bytes());
            buf[..wire.len()].copy_from_slice(&wire);
            return Ok(wire.len());
        }
        if self.disconnect_after == Some(self.binaries) {
            return Ok(0);
        }
        Err(io::ErrorKind::WouldBlock.into())
    }
}

impl Write for Peer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if buf.first() == Some(&0x82) {
            if std::mem::take(&mut self.stall_binary_once) {
                return Err(io::ErrorKind::WouldBlock.into());
            }
            self.binaries += 1;
        }
        self.bytes.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

fn run_peer(peer: Peer, n: usize) -> (Result<SessionEnd, WsConnectError>, Vec<CaptionEvent>, Peer) {
    let (tx, rx) = mpsc::channel();
    for _ in 0..n {
        tx.send(frame(1, true)).unwrap();
    }
    drop(tx);
    let config = SttConfig {
        model: Soniox::MODEL.into(),
        terms: Vec::new(),
    };
    let mut src = Source::new(
        SecretText::new("fixture").unwrap(),
        config,
        rx,
        Arc::new(SystemClock),
    );
    let mut ws = WebSocket::from_raw_socket(peer, Role::Client, None);
    let (sink, events) = events();
    let result = src.session::<Soniox, _>(
        &mut ws,
        &mut AudioGate::default(),
        &mut SentenceId(1),
        &sink,
        &StopToken::new(),
    );
    (
        result,
        events.try_iter().collect(),
        std::mem::take(ws.get_mut()),
    )
}

#[test]
fn blocked_audio_flushes_once_and_bills_only_sent_chunks() {
    let (result, events, peer) = run_peer(
        Peer {
            stall_binary_once: true,
            ..Peer::default()
        },
        1514,
    );
    assert_eq!(result, Ok(SessionEnd::Stopped));
    assert_eq!(
        events,
        vec![
            CaptionEvent::Status(SourceStatus::Ready),
            CaptionEvent::AudioBilled {
                audio_ms: 30_000,
                usd_micros: 1000
            },
            CaptionEvent::AudioBilled {
                audio_ms: 200,
                usd_micros: 7
            },
        ]
    );
    let mut server = WebSocket::from_raw_socket(io::Cursor::new(peer.bytes), Role::Server, None);
    assert!(matches!(server.read(), Ok(Message::Text(_))));
    for _ in 0..302 {
        assert_eq!(server.read().unwrap(), Soniox::audio(&vec![0.01; 1600]));
    }
    assert!(server.read().is_err());
    assert!(!peer.stall_binary_once);
}

#[test]
fn disconnect_while_idle_waits_for_voice_and_active_disconnect_flushes_usage() {
    let (result, events, _) = run_peer(
        Peer {
            disconnect_after: Some(0),
            ..Peer::default()
        },
        0,
    );
    assert_eq!(result, Ok(SessionEnd::Idle));
    assert_eq!(events, vec![CaptionEvent::Status(SourceStatus::Ready)]);
    let (result, events, _) = run_peer(
        Peer {
            disconnect_after: Some(1),
            ..Peer::default()
        },
        20,
    );
    assert!(matches!(result, Err(WsConnectError::Transient(_))));
    assert_eq!(
        events.last(),
        Some(&CaptionEvent::AudioBilled {
            audio_ms: 100,
            usd_micros: 3
        })
    );
}

#[test]
fn backoff_exits_on_channel_close_without_network_io() {
    // The malformed fixture header fails local validation before DNS or TCP.
    let key = SecretText::new("fixture\nkey").unwrap();
    let (tx, audio) = mpsc::channel();
    let (sink, rx) = events();
    let source = OpenAiSttSource::new(key, SttConfig::default(), audio, Arc::new(SystemClock));
    let worker = thread::spawn(move || Box::new(source).run(sink, StopToken::new()));
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap(),
        CaptionEvent::Status(SourceStatus::Starting)
    );
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(1)).unwrap(),
        CaptionEvent::Status(SourceStatus::Lost {
            reason: "invalid header value".into()
        })
    );
    drop(tx);
    let start = Instant::now();
    worker.join().unwrap();
    assert!(start.elapsed() < Duration::from_millis(500));
}

#[test]
fn idle_disconnect_reconnects_only_on_voice_and_sends_retained_preroll() {
    for wake in [false, true] {
        let (tx, audio) = mpsc::channel();
        for n in 0..35 {
            tx.send(frame(n, false)).unwrap();
        }
        if wake {
            for n in 0..5 {
                tx.send(frame(n, true)).unwrap();
            }
        }
        drop(tx);
        let source = Source::new(
            SecretText::new("fixture").unwrap(),
            SttConfig::default(),
            audio,
            Arc::new(SystemClock),
        );
        let (sink, rx) = events();
        let mut attempts = 0;
        source.run_with::<Soniox, _>(sink, StopToken::new(), |_, _, _| {
            attempts += 1;
            assert!(attempts <= 2);
            let peer = Peer {
                disconnect_after: (attempts == 1).then_some(0),
                ..Peer::default()
            };
            Ok(Some(WebSocket::from_raw_socket(peer, Role::Client, None)))
        });
        let mut expected = vec![
            CaptionEvent::Status(SourceStatus::Starting),
            CaptionEvent::Status(SourceStatus::Ready),
        ];
        if wake {
            expected.push(CaptionEvent::Status(SourceStatus::Ready));
            expected.push(CaptionEvent::AudioBilled {
                audio_ms: 400,
                usd_micros: 13,
            });
        }
        assert_eq!(attempts, if wake { 2 } else { 1 });
        assert_eq!(rx.try_iter().collect::<Vec<_>>(), expected);
    }
}

#[test]
fn handshake_auth_rejection_waits_for_stop_without_retry() {
    let (_tx, audio) = mpsc::channel();
    let source = Source::new(
        SecretText::new("fixture").unwrap(),
        SttConfig::default(),
        audio,
        Arc::new(SystemClock),
    );
    let (sink, rx) = events();
    let stop = StopToken::new();
    let token = stop.clone();
    let worker = thread::spawn(move || {
        let mut tries = 0;
        source.run_with::<OpenAi, Peer>(sink, token, |_, _, _| {
            tries += 1;
            Err(WsConnectError::AuthRejected(403))
        });
        tries
    });
    assert_eq!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        CaptionEvent::Status(SourceStatus::Starting)
    );
    assert!(matches!(
        rx.recv_timeout(Duration::from_secs(2)).unwrap(),
        CaptionEvent::Status(SourceStatus::Unavailable { .. })
    ));
    assert!(matches!(
        rx.recv_timeout(Duration::from_millis(75)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ));
    stop.stop();
    assert_eq!(worker.join().unwrap(), 1);
}

#[test]
fn trace_enabled_custom_logger_rejects_upgrade_before_tcp() {
    struct HandshakeTrace;
    impl log::Log for HandshakeTrace {
        fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
            metadata.target() == "tungstenite::handshake::client"
        }
        fn log(&self, _: &log::Record<'_>) {}
        fn flush(&self) {}
    }
    if log::STATIC_MAX_LEVEL < log::LevelFilter::Trace {
        return;
    }
    log::set_logger(&HandshakeTrace).unwrap();
    log::set_max_level(log::LevelFilter::Trace);
    let result = ws::connect_wss("wss://127.0.0.1:1/", &[("Authorization", "Bearer fixture")]);
    assert_eq!(
        result.unwrap_err(),
        "disable tungstenite handshake tracing to connect securely".into()
    );
}

const ONE_WAY: SonioxLiveOptions = SonioxLiveOptions {
    translation: SonioxTranslation::OneWay { target: "es" },
    diarize: true,
};

#[test]
fn soniox_init_requests_translation_and_diarization() {
    let plain = Soniox::init(Soniox::MODEL, &[], SonioxLiveOptions::default());
    assert!(plain.get("translation").is_none());
    assert!(plain.get("enable_speaker_diarization").is_none());
    let one_way = Soniox::init(Soniox::MODEL, &[], ONE_WAY);
    assert_eq!(one_way["enable_speaker_diarization"], true);
    assert_eq!(
        one_way["translation"],
        json!({"type":"one_way","target_language":"es"})
    );
    let two_way = SonioxLiveOptions {
        translation: SonioxTranslation::TwoWay {
            lang_a: "ko",
            lang_b: "en",
        },
        diarize: false,
    };
    let two_way = Soniox::init(Soniox::MODEL, &[], two_way);
    assert!(two_way.get("enable_speaker_diarization").is_none());
    assert_eq!(
        two_way["translation"],
        json!({"type":"two_way","language_a":"ko","language_b":"en"})
    );
}

fn spoken(text: &str, stable: bool, speaker: &str) -> Value {
    json!({"text":text,"is_final":stable,"language":"en","speaker":speaker,
        "translation_status":"original"})
}

fn translated(text: &str, stable: bool, speaker: &str) -> Value {
    json!({"text":text,"is_final":stable,"language":"es","source_language":"en","speaker":speaker,
        "translation_status":"translation"})
}

/// Runs Soniox messages 100 ms apart on connection 7 of the system stream.
fn soniox(messages: Vec<Vec<Value>>) -> Vec<SentenceUpdate> {
    let conn = Connection {
        id: 7,
        options: ONE_WAY,
        ..Connection::default()
    };
    let meta = StreamMeta {
        audio_origin: Some(AudioOrigin::System),
        speaker: Some(Speaker::Them),
        speaker_prefix: "sys",
        ..StreamMeta::default()
    };
    let steps = (1..)
        .zip(messages)
        .map(|(n, tokens)| (n * 100, json!({ "tokens": tokens })))
        .collect();
    transitions_on::<Soniox>(&conn, &meta, steps).unwrap()
}

fn end() -> Value {
    token("<end>", true, "")
}

type Row<'a> = (u64, &'a str, Phase, Option<&'a str>, Option<&'a str>);

fn rows(updates: &[SentenceUpdate]) -> Vec<Row<'_>> {
    updates
        .iter()
        .map(|u| {
            (
                u.id.0,
                u.text.as_str(),
                u.phase,
                u.translation.as_deref(),
                u.source_speaker.as_deref(),
            )
        })
        .collect()
}

#[test]
fn translation_only_message_keeps_interim_text_and_is_emitted() {
    use Phase::{Closed, Open};
    let s = soniox(vec![
        vec![spoken("Hello", false, "1")],
        vec![translated("Ho", false, "1")],
        vec![spoken("Hello", true, "1")],
        vec![translated("Hola, buenos dias", true, "1")],
        vec![end()],
    ]);
    let one = Some("sys:7:1");
    assert_eq!(
        rows(&s),
        [
            (1, "Hello", Open, None, one),
            (1, "Hello", Open, Some("Ho"), one),
            // The first finalized token also settles the language.
            (1, "Hello", Open, Some("Ho"), one),
            (1, "Hello", Open, Some("Hola, buenos dias"), one),
            (1, "Hello", Closed, Some("Hola, buenos dias"), one),
        ]
    );
    // The longer translation never outvotes the spoken language.
    assert_eq!(s[1].detected_lang, None);
    assert!(s[2..]
        .iter()
        .all(|u| u.detected_lang.as_deref() == Some("en")));
    assert!(s.iter().all(|u| u.native_translation
        && u.speaker == Some(Speaker::Them)
        && u.audio_origin == Some(AudioOrigin::System)));
}

#[test]
fn finalized_speaker_change_splits_and_late_translation_joins_the_closed_turn() {
    use Phase::{Closed, Open};
    let s = soniox(vec![
        vec![spoken("Hi there.", true, "1"), spoken(" Yo", false, "2")],
        vec![spoken(" Yes", false, "1")],
        vec![spoken("Good day", true, "2")],
        vec![
            translated("Ho", true, "1"),
            translated("la.", true, "1"),
            translated("Buenos", false, "2"),
        ],
        vec![translated("Buenos dias", true, "2"), end()],
    ]);
    let (one, two) = (Some("sys:7:1"), Some("sys:7:2"));
    assert_eq!(
        rows(&s),
        [
            (1, "Hi there. Yo", Open, None, one),
            (1, "Hi there. Yes", Open, None, one),
            (1, "Hi there.", Closed, None, one),
            (2, "Good day", Open, None, two),
            (1, "Hi there.", Closed, Some("Hola."), one),
            (2, "Good day", Open, Some("Buenos"), two),
            (2, "Good day", Closed, Some("Buenos dias"), two),
        ]
    );
    assert_eq!(s[4].speech_window, s[2].speech_window);
    assert_eq!(s[4].detected_lang.as_deref(), Some("en"));
}

#[test]
fn late_translation_finds_its_speaker_after_another_turn_closed() {
    use Phase::Closed;
    let s = soniox(vec![
        vec![
            spoken("One", true, "1"),
            spoken("Two", true, "2"),
            end(),
            translated("Uno", true, "1"),
        ],
        // The next turn has only interim text, so this still belongs to the previous one.
        vec![spoken("Three", false, "2"), translated("Dos", true, "2")],
    ]);
    let closed: Vec<_> = rows(&s).into_iter().filter(|r| r.2 == Closed).collect();
    assert_eq!(
        closed,
        [
            (1, "One", Closed, None, Some("sys:7:1")),
            (2, "Two", Closed, None, Some("sys:7:2")),
            (1, "One", Closed, Some("Uno"), Some("sys:7:1")),
            (2, "Two", Closed, Some("Dos"), Some("sys:7:2")),
        ]
    );
    assert_eq!(s.last().unwrap().translation, None);
}

#[test]
fn split_turn_moves_translation_to_last_piece_and_closes_orphaned_tail() {
    let long = |n: usize| "a".repeat(n);
    let latest = |s: &[SentenceUpdate], id: u64| {
        let update = s.iter().rev().find(|u| u.id.0 == id).unwrap();
        (
            update.text.len(),
            update.phase,
            update.translation.is_some(),
        )
    };
    let mut messages = vec![
        vec![spoken(&long(400), false, "1"), translated("x", false, "1")],
        vec![spoken(&long(401), false, "1")],
        vec![spoken(&long(399), false, "1")],
        vec![end()],
    ];
    let closed = soniox(messages.clone());
    messages.pop();
    let shrunk = soniox(messages.clone());
    messages.pop();
    let split = soniox(messages);
    assert_eq!(latest(&split[..1], 1), (400, Phase::Open, true));
    assert_eq!(latest(&split, 1), (400, Phase::Closed, false));
    assert_eq!(latest(&split, 2), (1, Phase::Open, true));
    assert_eq!(latest(&shrunk, 1), (399, Phase::Open, true));
    assert_eq!(latest(&shrunk, 2), (1, Phase::Open, false));
    assert_eq!(latest(&closed, 1), (399, Phase::Closed, true));
    assert_eq!(latest(&closed, 2), (1, Phase::Closed, false));
}

type LiveOptions = Arc<Mutex<SonioxLiveOptions>>;

fn live_source(
    key: KeyProvider,
    audio: mpsc::Receiver<SttAudioFrame>,
    options: &LiveOptions,
    lazy_connect: bool,
) -> Source {
    let options = Arc::clone(options);
    let config = SttConfig {
        model: Soniox::MODEL.into(),
        terms: Vec::new(),
    };
    let mut source = Source::new_with_key_provider(key, config, audio, Arc::new(SystemClock));
    source.options = Arc::new(move || *options.lock().unwrap());
    source.meta.lazy_connect = lazy_connect;
    source
}

fn fixture_key() -> KeyProvider {
    Arc::new(|| (0, SecretText::new("fixture")))
}

fn socket(peer: Peer) -> Result<Option<WebSocket<Peer>>, WsConnectError> {
    Ok(Some(WebSocket::from_raw_socket(peer, Role::Client, None)))
}

fn next_event(rx: &mpsc::Receiver<CaptionEvent>) -> CaptionEvent {
    rx.recv_timeout(Duration::from_secs(2)).unwrap()
}

#[test]
fn speech_window_follows_sent_audio_across_gated_silence() {
    let (tx, audio) = mpsc::channel();
    // 3,100 ms are sent before the gate closes; 300 ms of pre-roll then resume at 20,100 ms.
    for n in 0..155 {
        tx.send(frame(n, n < 5)).unwrap();
    }
    for n in 1000..1040 {
        tx.send(frame(n, n >= 1020)).unwrap();
    }
    drop(tx);
    let timed = |text: &str, speaker: &str, start: u64, end: u64| {
        let mut token = spoken(text, true, speaker);
        token["start_ms"] = json!(start);
        token["end_ms"] = json!(end);
        token
    };
    let reply = json!({"tokens":[
        timed("One", "1", 100, 200), timed(" more", "1", 3000, 3100),
        timed("Two", "2", 3100, 3300), timed(" more", "2", 3400, 3500),
    ]});
    let peer = Peer {
        replies: [(36, reply)].into(),
        ..Peer::default()
    };
    let options = Arc::new(Mutex::new(ONE_WAY));
    let mut source = live_source(fixture_key(), audio, &options, false);
    let (sink, rx) = events();
    let result = source.session::<Soniox, _>(
        &mut socket(peer).unwrap().unwrap(),
        &mut AudioGate::default(),
        &mut SentenceId(1),
        &sink,
        &StopToken::new(),
    );
    assert_eq!(result, Ok(SessionEnd::Stopped));
    let events: Vec<_> = rx.try_iter().collect();
    let windows: Vec<_> = events
        .iter()
        .filter_map(|event| match event {
            CaptionEvent::Sentence(u) if u.phase == Phase::Closed => {
                let (from, to) = u.speech_window.unwrap();
                Some((u.text.as_str(), from.0, to.0))
            }
            _ => None,
        })
        .collect();
    assert_eq!(
        windows,
        [("One more", 100, 3100), ("Two more", 20_100, 20_500)]
    );
    // 3,800 ms at the translation price.
    assert_eq!(
        events.last(),
        Some(&CaptionEvent::AudioBilled {
            audio_ms: 3800,
            usd_micros: 190
        })
    );
}

#[test]
fn lazy_source_connects_only_after_voice() {
    let (tx, audio) = mpsc::channel();
    let source = live_source(fixture_key(), audio, &LiveOptions::default(), true);
    let (sink, rx) = events();
    let connects = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&connects);
    let worker = thread::spawn(move || {
        source.run_with::<Soniox, _>(sink, StopToken::new(), |_, _, _| {
            count.fetch_add(1, Ordering::SeqCst);
            socket(Peer::default())
        });
    });
    for n in 0..20 {
        tx.send(frame(n, false)).unwrap();
    }
    assert_eq!(
        next_event(&rx),
        CaptionEvent::Status(SourceStatus::Starting)
    );
    assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
    assert_eq!(connects.load(Ordering::SeqCst), 0);
    for n in 20..25 {
        tx.send(frame(n, true)).unwrap();
    }
    assert_eq!(next_event(&rx), CaptionEvent::Status(SourceStatus::Ready));
    drop(tx);
    worker.join().unwrap();
    assert_eq!(connects.load(Ordering::SeqCst), 1);
    // 300 ms of pre-roll and the 100 ms of speech.
    assert!(matches!(
        next_event(&rx),
        CaptionEvent::AudioBilled { audio_ms: 400, .. }
    ));
}

#[test]
fn replaced_key_ends_the_missing_and_rejected_waits() {
    let (_tx, audio) = mpsc::channel();
    let shared = Arc::new(Mutex::new((0, None)));
    let current = Arc::clone(&shared);
    let key: KeyProvider = Arc::new(move || current.lock().unwrap().clone());
    let source = live_source(key, audio, &LiveOptions::default(), false);
    let (sink, rx) = events();
    let stop = StopToken::new();
    let token = stop.clone();
    let worker = thread::spawn(move || {
        source.run_with::<Soniox, _>(sink, token, |_, key, _| match key.expose() {
            "good" => socket(Peer::default()),
            _ => Err(WsConnectError::AuthRejected(401)),
        });
    });
    let starting = CaptionEvent::Status(SourceStatus::Starting);
    let unavailable = |reason: &str| {
        CaptionEvent::Status(SourceStatus::Unavailable {
            reason: reason.into(),
        })
    };
    assert_eq!(next_event(&rx), starting);
    assert_eq!(
        next_event(&rx),
        unavailable(
            "STT API key is not set (add one in F1 Settings or set SONIOX_API_KEY / OPENAI_API_KEY)."
        )
    );
    assert!(rx.recv_timeout(Duration::from_millis(120)).is_err());
    *shared.lock().unwrap() = (1, SecretText::new("bad"));
    assert_eq!(next_event(&rx), starting);
    assert_eq!(
        next_event(&rx),
        unavailable("STT authorization rejected (HTTP 401)")
    );
    *shared.lock().unwrap() = (2, SecretText::new("good"));
    assert_eq!(next_event(&rx), starting);
    assert_eq!(next_event(&rx), CaptionEvent::Status(SourceStatus::Ready));
    stop.stop();
    worker.join().unwrap();
}

#[test]
fn option_change_closes_the_open_turn_and_reconnects_at_the_new_price() {
    let (tx, audio) = mpsc::channel();
    let options = LiveOptions::default();
    let source = live_source(fixture_key(), audio, &options, false);
    let conn_ids = Arc::clone(&source.meta.conn_ids);
    let (sink, rx) = events();
    let worker = thread::spawn(move || {
        source.run_with::<Soniox, _>(sink, StopToken::new(), |_, _, _| {
            socket(Peer {
                replies: [(1, json!({"tokens":[spoken("Hel", false, "1")]}))].into(),
                ..Peer::default()
            })
        });
    });
    let speak = || (0..5).for_each(|n| tx.send(frame(n, true)).unwrap());
    let sentence = |event| match event {
        CaptionEvent::Sentence(u) => (u.id.0, u.phase, u.source_speaker.unwrap()),
        other => panic!("expected sentence, got {other:?}"),
    };
    let ready = CaptionEvent::Status(SourceStatus::Ready);
    speak();
    assert_eq!(
        next_event(&rx),
        CaptionEvent::Status(SourceStatus::Starting)
    );
    assert_eq!(next_event(&rx), ready);
    assert_eq!(
        sentence(next_event(&rx)),
        (1, Phase::Open, "stt:1:1".into())
    );
    let changed = Instant::now();
    *options.lock().unwrap() = ONE_WAY;
    assert_eq!(
        sentence(next_event(&rx)),
        (1, Phase::Closed, "stt:1:1".into())
    );
    assert_eq!(
        next_event(&rx),
        CaptionEvent::AudioBilled {
            audio_ms: 100,
            usd_micros: 3
        }
    );
    assert_eq!(next_event(&rx), ready);
    assert!(changed.elapsed() < Duration::from_millis(900));
    speak();
    assert_eq!(
        sentence(next_event(&rx)),
        (2, Phase::Open, "stt:2:1".into())
    );
    drop(tx);
    worker.join().unwrap();
    assert_eq!(
        sentence(next_event(&rx)),
        (2, Phase::Closed, "stt:2:1".into())
    );
    assert_eq!(
        next_event(&rx),
        CaptionEvent::AudioBilled {
            audio_ms: 100,
            usd_micros: 5
        }
    );
    assert_eq!(conn_ids.load(Ordering::Relaxed), 2);
}

/// Relays scripted events and bills once more when stopped.
struct Scripted(mpsc::Receiver<CaptionEvent>, u64);

impl CaptionSource for Scripted {
    fn run(self: Box<Self>, sink: CaptionSink, stop: StopToken) {
        while !stop.is_stopped() {
            if let Ok(event) = self.0.recv_timeout(Duration::from_millis(5)) {
                sink(event);
            }
        }
        sink(billed(self.1));
    }
}

fn billed(audio_ms: u64) -> CaptionEvent {
    CaptionEvent::AudioBilled {
        audio_ms,
        usd_micros: 1,
    }
}

fn sentence(id: u64, text: &str, phase: Phase) -> CaptionEvent {
    CaptionEvent::Sentence(SentenceUpdate {
        id: SentenceId(id),
        text: text.into(),
        phase,
        at: Timestamp(1),
        speech_window: None,
        detected_lang: None,
        translation: None,
        native_translation: false,
        speaker: None,
        source_speaker: None,
        audio_origin: None,
    })
}

#[test]
fn dual_source_serializes_ids_and_restarts_the_mic_with_its_mode() {
    use Phase::{Closed, Open};
    let (system, system_rx) = mpsc::channel();
    let (mics_tx, mics) = mpsc::channel();
    let mode = Arc::new(AtomicU8::new(MicCaptionMode::Off as u8));
    let make_mic: MicSourceFactory = Box::new(move |mode| {
        let (tx, rx) = mpsc::channel();
        mics_tx.send((mode, tx)).unwrap();
        Box::new(Scripted(rx, 10 + mode as u64))
    });
    let source = DualCaptionSource::new(
        Box::new(Scripted(system_rx, 20)),
        Arc::clone(&mode),
        make_mic,
    );
    let (sink, rx) = events();
    let stop = StopToken::new();
    let token = stop.clone();
    let worker = thread::spawn(move || Box::new(source).run(sink, token));
    let set = |to: MicCaptionMode| mode.store(to as u8, Ordering::Release);
    let started = || mics.recv_timeout(Duration::from_secs(2)).unwrap();
    let ready = CaptionEvent::Status(SourceStatus::Ready);
    let unavailable = CaptionEvent::Status(SourceStatus::Unavailable {
        reason: "key".into(),
    });

    system.send(ready.clone()).unwrap();
    assert_eq!(next_event(&rx), ready);
    system.send(sentence(1, "sys", Open)).unwrap();
    assert_eq!(next_event(&rx), sentence(1, "sys", Open));

    set(MicCaptionMode::Solo);
    let (kind, solo) = started();
    assert_eq!(kind, MicCaptionMode::Solo);
    for status in [
        SourceStatus::Starting,
        SourceStatus::Ready,
        SourceStatus::Lost {
            reason: "net".into(),
        },
    ] {
        solo.send(CaptionEvent::Status(status)).unwrap();
    }
    solo.send(sentence(1, "me", Open)).unwrap();
    assert_eq!(next_event(&rx), sentence(2, "me", Open));
    system.send(sentence(1, "sys", Closed)).unwrap();
    assert_eq!(next_event(&rx), sentence(1, "sys", Closed));
    for tx in [&solo, &system] {
        tx.send(billed(5)).unwrap();
        assert_eq!(next_event(&rx), billed(5));
    }

    set(MicCaptionMode::Room);
    assert_eq!(next_event(&rx), billed(11));
    assert_eq!(next_event(&rx), sentence(2, "me", Closed));
    let (kind, room) = started();
    assert_eq!(kind, MicCaptionMode::Room);
    room.send(sentence(1, "room", Open)).unwrap();
    assert_eq!(next_event(&rx), sentence(3, "room", Open));
    room.send(unavailable.clone()).unwrap();
    assert_eq!(next_event(&rx), unavailable);

    set(MicCaptionMode::Off);
    assert_eq!(next_event(&rx), billed(12));
    assert_eq!(next_event(&rx), sentence(3, "room", Closed));
    system.send(sentence(2, "again", Open)).unwrap();
    assert_eq!(next_event(&rx), sentence(4, "again", Open));

    stop.stop();
    worker.join().unwrap();
    assert_eq!(rx.try_iter().collect::<Vec<_>>(), [billed(20)]);
    assert!(mics.try_recv().is_err());
}
