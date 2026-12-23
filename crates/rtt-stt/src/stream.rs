use crate::{
    audio::{usd_micros_for_audio_mode, AudioGate, Chunk},
    ws::{self, WsConnectError},
    KeyProvider, Output, SonioxLiveOptions, SonioxOptionsProvider, StreamMeta, SttConfig, Window,
};
use rtt_core::{
    CaptionEvent, CaptionSink, Clock, SecretText, SentenceId, SourceStatus, StopToken, Timestamp,
};
use rtt_session_core::SttAudioFrame;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{atomic::Ordering, Arc};
use std::thread;
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

const POLL: Duration = Duration::from_millis(20);
const MAX_ANCHORS: usize = 64;

pub(super) trait Provider: Default {
    const MODEL: &'static str;
    const URL: &'static str;
    fn init(model: &str, terms: &[String], options: SonioxLiveOptions) -> Value;
    fn audio(samples: &[f32]) -> Message;
    fn receive(&mut self, msg: Value, out: &mut Output<'_>) -> Result<(), WsConnectError>;
    /// Closes any open turn before its connection goes away.
    fn flush_open(&mut self, _: &mut Output<'_>) {}
}

/// Wall-clock times of stream offsets where sending resumed after gated silence.
#[derive(Default)]
pub(super) struct StreamAnchors(VecDeque<(u64, Timestamp)>);

impl StreamAnchors {
    pub(super) fn record(&mut self, sent_ms: u64, at: Timestamp) {
        if self.0.len() == MAX_ANCHORS {
            self.0.pop_front();
        }
        self.0.push_back((sent_ms, at));
    }

    fn wall(&self, ms: u64) -> Option<Timestamp> {
        let (sent, at) = self.0.iter().rev().find(|(sent, _)| *sent <= ms)?;
        Some(at.add_ms((ms - sent) as i64))
    }

    pub(super) fn window(&self, (start, end): (u64, u64)) -> Option<Window> {
        // An end on an anchor belongs to the audio before the gap.
        let end = self.wall(end.saturating_sub(1))?.add_ms(1);
        Some((self.wall(start)?, end))
    }
}

/// Facts fixed when a WebSocket opens, plus its audio timeline.
#[derive(Default)]
pub(super) struct Connection {
    pub(super) id: u64,
    pub(super) options: SonioxLiveOptions,
    pub(super) anchors: StreamAnchors,
}

/// Why an established session ended without an error.
#[derive(Debug, PartialEq)]
pub(super) enum SessionEnd {
    Stopped,
    /// The server closed the socket during gated silence.
    Idle,
    OptionsChanged,
}

pub(super) fn le_bytes(pcm: Vec<i16>) -> Vec<u8> {
    pcm.into_iter().flat_map(i16::to_le_bytes).collect()
}

pub(super) fn status_code(value: &Value) -> Option<u16> {
    value
        .as_u64()
        .and_then(|n| n.try_into().ok())
        .or_else(|| value.as_str()?.parse().ok())
}

pub(super) struct Source {
    key: KeyProvider,
    config: SttConfig,
    audio: Receiver<SttAudioFrame>,
    buffered: VecDeque<SttAudioFrame>,
    clock: Arc<dyn Clock>,
    pub(super) options: SonioxOptionsProvider,
    pub(super) meta: StreamMeta,
}

impl Source {
    pub(super) fn new(
        key: SecretText,
        config: SttConfig,
        audio: Receiver<SttAudioFrame>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        let key: KeyProvider = Arc::new(move || (0, Some(key.clone())));
        Self::new_with_key_provider(key, config, audio, clock)
    }

    pub(super) fn new_with_key_provider(
        key: KeyProvider,
        config: SttConfig,
        audio: Receiver<SttAudioFrame>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            key,
            config,
            audio,
            buffered: VecDeque::new(),
            clock,
            options: Arc::new(SonioxLiveOptions::default),
            meta: StreamMeta::default(),
        }
    }

    // Keep at most a handshake timeout of capture during connection or write backpressure.
    fn buffer_input(&mut self) -> bool {
        match self.audio.recv_timeout(POLL) {
            Ok(frame) => {
                if self.buffered.len() == 750 {
                    self.buffered.pop_front();
                }
                self.buffered.push_back(frame);
                true
            }
            Err(e) => e == RecvTimeoutError::Timeout,
        }
    }

    fn frame(&mut self) -> Result<SttAudioFrame, RecvTimeoutError> {
        self.buffered
            .pop_front()
            .map_or_else(|| self.audio.recv_timeout(POLL), Ok)
    }

    // Collects pre-roll until speech. Returns false on stop or when capture ends.
    fn wait_for_voice(&mut self, gate: &mut AudioGate, stop: &StopToken) -> bool {
        while !stop.is_stopped() {
            match self.frame() {
                Ok(frame) if frame.voiced => {
                    self.buffered.push_front(frame);
                    return true;
                }
                Ok(frame) => {
                    gate.push(frame);
                }
                Err(RecvTimeoutError::Disconnected) => return false,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        false
    }

    fn connect<P: Provider>(
        &mut self,
        key: SecretText,
        stop: &StopToken,
    ) -> Result<Option<ws::WssSocket>, WsConnectError> {
        match self.audio.try_recv() {
            Ok(frame) => self.buffered.push_back(frame),
            Err(mpsc::TryRecvError::Disconnected) => return Ok(None),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        let (tx, rx) = mpsc::sync_channel(0);
        thread::Builder::new()
            .name("stt-connect".into())
            .spawn(move || {
                let bearer = format!("Bearer {}", key.expose());
                let socket = ws::connect_wss(P::URL, &[("Authorization", &bearer)]);
                if let Err(mpsc::SendError(Ok(mut ws))) = tx.send(socket) {
                    let _ = ws.close(None);
                }
            })
            .map_err(|_| "could not start STT connection")?;
        while !stop.is_stopped() {
            match rx.try_recv() {
                Ok(result) => return result.map(Some),
                Err(mpsc::TryRecvError::Disconnected) => {
                    return Err("STT connection interrupted".into())
                }
                Err(mpsc::TryRecvError::Empty) if !self.buffer_input() => break,
                _ => {}
            }
        }
        Ok(None)
    }

    pub(super) fn run<P: Provider>(self, sink: CaptionSink, stop: StopToken) {
        self.run_with::<P, _>(sink, stop, Self::connect::<P>);
    }

    pub(super) fn run_with<P: Provider, S: Read + Write>(
        mut self,
        sink: CaptionSink,
        stop: StopToken,
        mut connect: impl FnMut(
            &mut Self,
            SecretText,
            &StopToken,
        ) -> Result<Option<WebSocket<S>>, WsConnectError>,
    ) {
        if self.config.model.is_empty() {
            self.config.model = P::MODEL.into();
        }
        let status = |s| sink(CaptionEvent::Status(s));
        status(SourceStatus::Starting);
        let mut next = SentenceId(1);
        let mut delay = 1;
        let disconnected = Err(RecvTimeoutError::Disconnected);
        let slice = Duration::from_millis(50);
        let mut gate = AudioGate::default();
        let mut needs_voice = self.meta.lazy_connect;
        while !stop.is_stopped() {
            if needs_voice && gate.idle() && !self.wait_for_voice(&mut gate, &stop) {
                return;
            }
            needs_voice = self.meta.lazy_connect;
            let (key_gen, key) = (self.key)();
            let socket = key
                .ok_or(WsConnectError::MissingKey)
                .and_then(|key| connect(&mut self, key, &stop));
            let result = socket.and_then(|socket| {
                let Some(mut ws) = socket else {
                    return Ok(SessionEnd::Stopped);
                };
                let since = Instant::now();
                let result = self.session::<P, _>(&mut ws, &mut gate, &mut next, &sink, &stop);
                if since.elapsed() >= Duration::from_secs(15) {
                    delay = 1;
                }
                let _ = ws.close(None);
                result
            });
            let unavailable = match result {
                Ok(SessionEnd::Stopped) => break,
                // Keep Ready and collect pre-roll until the next utterance.
                Ok(SessionEnd::Idle) => {
                    needs_voice = true;
                    continue;
                }
                Ok(SessionEnd::OptionsChanged) => continue,
                Err(WsConnectError::MissingKey) => {
                    "STT API key is not set (add one in F1 Settings or set SONIOX_API_KEY / OPENAI_API_KEY)."
                        .to_owned()
                }
                Err(WsConnectError::AuthRejected(code)) => {
                    format!("STT authorization rejected (HTTP {code})")
                }
                Err(WsConnectError::Transient(reason)) => {
                    status(SourceStatus::Lost { reason });
                    let until = Instant::now() + Duration::from_secs(delay);
                    while !stop.is_stopped() && Instant::now() < until {
                        if self.audio.recv_timeout(slice) == disconnected {
                            return;
                        }
                    }
                    delay = (2 * delay).min(15);
                    self.buffered.clear();
                    gate = AudioGate::default();
                    continue;
                }
            };
            status(SourceStatus::Unavailable {
                reason: unavailable,
            });
            while (self.key)().0 == key_gen {
                if stop.is_stopped() || self.audio.recv_timeout(slice) == disconnected {
                    return;
                }
            }
            status(SourceStatus::Starting);
            delay = 1;
            self.buffered.clear();
            gate = AudioGate::default();
        }
    }

    fn output<'a>(
        &'a self,
        next: &'a mut SentenceId,
        sink: &'a CaptionSink,
        conn: &'a Connection,
    ) -> Output<'a> {
        Output {
            next,
            now: self.clock.now(),
            sink,
            meta: &self.meta,
            conn,
        }
    }

    pub(super) fn session<P: Provider, S: Read + Write>(
        &mut self,
        ws: &mut WebSocket<S>,
        gate: &mut AudioGate,
        next: &mut SentenceId,
        sink: &CaptionSink,
        stop: &StopToken,
    ) -> Result<SessionEnd, WsConnectError> {
        let mut conn = Connection {
            id: self.meta.conn_ids.fetch_add(1, Ordering::Relaxed) + 1,
            options: (self.options)(),
            anchors: StreamAnchors::default(),
        };
        let init = P::init(&self.config.model, &self.config.terms, conn.options);
        writable(ws.send(Message::text(init.to_string())))?;
        sink(CaptionEvent::Status(SourceStatus::Ready));
        let mut provider = P::default();
        let mut chunks: VecDeque<Chunk<Message>> = VecDeque::new();
        let mut pending_audio = false;
        let mut billed = 0;
        let mut sent_ms = 0;
        let result = (|| {
            while !stop.is_stopped() {
                for _ in 0..32 {
                    match ws.read() {
                        Ok(Message::Text(text)) => {
                            let msg =
                                serde_json::from_str(&text).map_err(|_| "invalid STT response")?;
                            provider.receive(msg, &mut self.output(next, sink, &conn))?;
                        }
                        Err(e) if ws::is_would_block(&e) => break,
                        Ok(Message::Close(_)) | Err(_)
                            if gate.idle() && chunks.is_empty() && !pending_audio =>
                        {
                            return Ok(SessionEnd::Idle)
                        }
                        Ok(Message::Close(_)) | Err(_) => {
                            return Err("STT socket disconnected".into())
                        }
                        Ok(_) => {}
                    }
                }
                if !writable(ws.flush())? {
                    if !self.buffer_input() {
                        break;
                    }
                    continue;
                }
                if !std::mem::take(&mut pending_audio) {
                    if let Some(chunk) = chunks.pop_front() {
                        if chunk.resumed || sent_ms == 0 {
                            conn.anchors.record(sent_ms, chunk.at);
                        }
                        pending_audio = !writable(ws.send(chunk.data))?;
                        if pending_audio {
                            continue;
                        }
                    } else {
                        if (self.options)() != conn.options {
                            return Ok(SessionEnd::OptionsChanged);
                        }
                        match self.frame() {
                            Ok(frame) => chunks.extend(gate.push_with(frame, P::audio)),
                            Err(RecvTimeoutError::Disconnected) => break,
                            Err(RecvTimeoutError::Timeout) => {}
                        }
                        continue;
                    }
                }
                sent_ms += 100;
                billed += 100;
                if billed == 30_000 {
                    self.bill(sink, &mut billed, conn.options);
                }
            }
            Ok(SessionEnd::Stopped)
        })();
        provider.flush_open(&mut self.output(next, sink, &conn));
        self.bill(sink, &mut billed, conn.options);
        result
    }

    fn bill(&self, sink: &CaptionSink, ms: &mut u64, options: SonioxLiveOptions) {
        if *ms != 0 {
            let audio_ms = std::mem::take(ms);
            sink(CaptionEvent::AudioBilled {
                audio_ms,
                usd_micros: usd_micros_for_audio_mode(
                    &self.config.model,
                    audio_ms,
                    options.translation.is_active(),
                ),
            });
        }
    }
}

pub(super) fn writable(result: tungstenite::Result<()>) -> Result<bool, WsConnectError> {
    match result {
        Ok(()) => Ok(true),
        Err(e) if ws::is_would_block(&e) => Ok(false),
        Err(_) => Err("STT socket write failed".into()),
    }
}
