use crate::{
    audio::{usd_micros_for_audio, AudioGate},
    ws::{self, WsConnectError},
    Output, SttConfig,
};
use rtt_core::{CaptionEvent, CaptionSink, Clock, SecretText, SentenceId, SourceStatus, StopToken};
use rtt_session_core::SttAudioFrame;
use serde_json::Value;
use std::collections::VecDeque;
use std::io::{Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};
use tungstenite::{Message, WebSocket};

const POLL: Duration = Duration::from_millis(20);

pub(super) trait Provider: Default {
    const MODEL: &'static str;
    const URL: &'static str;
    fn init(model: &str, terms: &[String]) -> Value;
    fn audio(samples: &[f32]) -> Message;
    fn receive(&mut self, msg: Value, out: &mut Output<'_>) -> Result<(), WsConnectError>;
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
    key: SecretText,
    config: SttConfig,
    audio: Receiver<SttAudioFrame>,
    buffered: VecDeque<SttAudioFrame>,
    clock: Arc<dyn Clock>,
}

impl Source {
    pub(super) fn new(
        key: SecretText,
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

    fn connect<P: Provider>(
        &mut self,
        stop: &StopToken,
    ) -> Result<Option<ws::WssSocket>, WsConnectError> {
        match self.audio.try_recv() {
            Ok(frame) => self.buffered.push_back(frame),
            Err(mpsc::TryRecvError::Disconnected) => return Ok(None),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        let (tx, rx) = mpsc::sync_channel(0);
        let key = self.key.clone();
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
        mut connect: impl FnMut(&mut Self, &StopToken) -> Result<Option<WebSocket<S>>, WsConnectError>,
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
        while !stop.is_stopped() {
            let result = connect(&mut self, &stop).and_then(|socket| {
                let Some(mut ws) = socket else {
                    return Ok(false);
                };
                let since = Instant::now();
                let result = self.session::<P, _>(&mut ws, &mut gate, &mut next, &sink, &stop);
                if since.elapsed() >= Duration::from_secs(15) {
                    delay = 1;
                }
                let _ = ws.close(None);
                result
            });
            match result {
                Ok(false) => break,
                // Established socket closed during gated silence. Keep Ready and collect pre-roll.
                Ok(true) => loop {
                    if stop.is_stopped() {
                        return;
                    }
                    match self.frame() {
                        Ok(frame) if frame.voiced => {
                            self.buffered.push_front(frame);
                            break;
                        }
                        Ok(frame) => {
                            gate.push(frame);
                        }
                        Err(RecvTimeoutError::Disconnected) => return,
                        Err(RecvTimeoutError::Timeout) => {}
                    }
                },
                Err(WsConnectError::AuthRejected(code)) => {
                    status(SourceStatus::Unavailable {
                        reason: format!("STT authorization rejected (HTTP {code})"),
                    });
                    while !stop.is_stopped() && self.audio.recv_timeout(slice) != disconnected {}
                    break;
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
                }
            }
        }
    }

    pub(super) fn session<P: Provider, S: Read + Write>(
        &mut self,
        ws: &mut WebSocket<S>,
        gate: &mut AudioGate,
        next: &mut SentenceId,
        sink: &CaptionSink,
        stop: &StopToken,
    ) -> Result<bool, WsConnectError> {
        let init = P::init(&self.config.model, &self.config.terms);
        writable(ws.send(Message::text(init.to_string())))?;
        sink(CaptionEvent::Status(SourceStatus::Ready));
        let mut provider = P::default();
        let mut chunks = VecDeque::new();
        let mut pending_audio = false;
        let mut billed = 0;
        let result = (|| {
            while !stop.is_stopped() {
                for _ in 0..32 {
                    match ws.read() {
                        Ok(Message::Text(text)) => {
                            let msg =
                                serde_json::from_str(&text).map_err(|_| "invalid STT response")?;
                            provider.receive(
                                msg,
                                &mut Output {
                                    next,
                                    now: self.clock.now(),
                                    sink,
                                },
                            )?;
                        }
                        Err(e) if ws::is_would_block(&e) => break,
                        Ok(Message::Close(_)) | Err(_)
                            if gate.idle() && chunks.is_empty() && !pending_audio =>
                        {
                            return Ok(true)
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
                        pending_audio = !writable(ws.send(chunk))?;
                        if pending_audio {
                            continue;
                        }
                    } else {
                        match self.frame() {
                            Ok(frame) => chunks.extend(gate.push_with(frame, P::audio)),
                            Err(RecvTimeoutError::Disconnected) => break,
                            Err(RecvTimeoutError::Timeout) => {}
                        }
                        continue;
                    }
                }
                billed += 100;
                if billed == 30_000 {
                    self.bill(sink, &mut billed);
                }
            }
            Ok(false)
        })();
        self.bill(sink, &mut billed);
        result
    }

    fn bill(&self, sink: &CaptionSink, ms: &mut u64) {
        if *ms != 0 {
            let audio_ms = std::mem::take(ms);
            sink(CaptionEvent::AudioBilled {
                audio_ms,
                usd_micros: usd_micros_for_audio(&self.config.model, audio_ms),
            });
        }
    }
}

fn writable(result: tungstenite::Result<()>) -> Result<bool, WsConnectError> {
    match result {
        Ok(()) => Ok(true),
        Err(e) if ws::is_would_block(&e) => Ok(false),
        Err(_) => Err("STT socket write failed".into()),
    }
}
