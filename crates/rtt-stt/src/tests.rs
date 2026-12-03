use super::*;
use crate::{
    audio::*,
    openai::OpenAiProtocolState as OpenAi,
    soniox::SonioxProtocolState as Soniox,
    stream::{Provider, Source},
    ws::WsConnectError,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use rtt_core::{SecretText, SystemClock};
use rtt_session_core::SttAudioFrame;
use serde_json::{json, Value};
use std::{
    io::{self, Read, Write},
    sync::{mpsc, Arc},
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
    let init = OpenAi::init(OpenAi::MODEL, &terms);
    assert_eq!(init["type"], "session.update");
    let input = &init["session"]["audio"]["input"];
    assert_eq!(input["format"], json!({"type":"audio/pcm","rate":24000}));
    assert_eq!(input["turn_detection"], json!({"type":"server_vad"}));
    assert_eq!(
        input["transcription"],
        json!({"model":"gpt-4o-mini-transcribe","prompt":format!("Domain terms: {}",terms[..50].join(", "))})
    );
    assert!(
        OpenAi::init("custom", &[])["session"]["audio"]["input"]["transcription"]
            .get("prompt")
            .is_none()
    );
    let init = Soniox::init(Soniox::MODEL, &terms);
    assert_eq!(
        init,
        json!({"model":"stt-rt-v6","context":{"terms":terms[..50]},"audio_format":"pcm_s16le","sample_rate":16000,"num_channels":1,"language_hints":["ko","en"],"enable_language_identification":true,"enable_endpoint_detection":true})
    );
    assert!(Soniox::init("custom", &[]).get("context").is_none());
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
}

impl Read for Peer {
    fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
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

fn run_peer(peer: Peer, n: usize) -> (Result<bool, WsConnectError>, Vec<CaptionEvent>, Peer) {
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
    assert_eq!(result, Ok(false));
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
    assert_eq!(result, Ok(true));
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
        source.run_with::<Soniox, _>(sink, StopToken::new(), |_, _| {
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
        source.run_with::<OpenAi, Peer>(sink, token, |_, _| {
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
