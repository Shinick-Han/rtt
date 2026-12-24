//! Mobile remote bridge for `rtt dictate --remote` (`docs/dictate-remote-tailcat-plan.md` v4, section 4.2).
//!
//! A loopback TCP server speaks a small framed protocol with one authenticated phone, and a
//! `tailcat` child process carries that connection over an end-to-end encrypted tunnel.
//!
//! Frames are `[kind: u8][len: u32 BE][payload]`: kind 1 is UTF-8 JSON, kind 2 is 16 kHz mono `i16` LE
//! PCM (client to PC only).

use std::collections::VecDeque;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::{mpsc, Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use rtt_core::{SecretText, StopToken, Timestamp};
use rtt_session_core::SttAudioFrame;
use serde_json::{json, Value};

const PROTOCOL_VERSION: u32 = 1;
const KIND_JSON: u8 = 0x01;
const KIND_PCM: u8 = 0x02;
const MAX_JSON_BYTES: usize = 4096;
const MAX_PCM_BYTES: usize = 6400;
const MAX_QUEUED_MSGS: usize = 64;
const AUTH_TIMEOUT: Duration = Duration::from_secs(5);
const TAILCAT_START_TIMEOUT: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_millis(50);
const INSTALL_TAILCAT: &str = "Install tailcat (>= 0.8.0) first: scoop install tailcat (or https://github.com/tailscale/tailcat/releases)";

type StopCheck = Arc<dyn Fn() -> bool + Send + Sync>;

/// Control message sent by the phone. `uid` numbers the utterances of one connection.
///
/// Has no `Debug` because `Hello` carries the session token.
#[derive(Clone, PartialEq, Eq)]
pub enum RemoteClientMsg {
    /// First frame of every connection; handled by the bridge and never emitted as an event.
    Hello {
        /// Protocol version.
        v: u32,
        /// Session token from the pairing URL.
        token: String,
    },
    /// Begins an utterance; its PCM frames follow.
    Start {
        /// Utterance number.
        uid: u64,
    },
    /// Ends an utterance normally.
    Stop {
        /// Utterance number.
        uid: u64,
    },
    /// Discards an utterance.
    Cancel {
        /// Utterance number.
        uid: u64,
    },
    /// Asks the PC to press Enter for a completed utterance.
    SendEnter {
        /// Utterance number.
        uid: u64,
    },
}

impl RemoteClientMsg {
    fn parse(payload: &[u8]) -> Option<Self> {
        let msg: Value = serde_json::from_slice(payload).ok()?;
        let kind = msg["t"].as_str()?;
        if kind == "hello" {
            return Some(Self::Hello {
                v: msg["v"].as_u64()?.try_into().ok()?,
                token: msg["token"].as_str()?.to_owned(),
            });
        }
        let uid = msg["uid"].as_u64()?;
        match kind {
            "start" => Some(Self::Start { uid }),
            "stop" => Some(Self::Stop { uid }),
            "cancel" => Some(Self::Cancel { uid }),
            "send_enter" => Some(Self::SendEnter { uid }),
            _ => None,
        }
    }
}

/// Message sent to the phone.
#[derive(Debug, Clone, PartialEq)]
pub enum RemoteServerMsg {
    /// Authentication succeeded; sent by the bridge itself.
    Ready {
        /// Dictation mode label.
        mode: String,
    },
    /// Recording state changed.
    State {
        /// `idle`, `listening` or `finalizing`.
        state: String,
        /// Utterance number.
        uid: u64,
    },
    /// Transcript preview of text already typed on the PC.
    Draft {
        /// Utterance number.
        uid: u64,
        /// Finalized text.
        final_text: String,
        /// Text that may still change.
        interim: String,
    },
    /// Utterance completed.
    Done {
        /// Utterance number.
        uid: u64,
        /// Characters typed.
        chars: usize,
        /// Seconds of audio.
        secs: f64,
        /// Whether `SendEnter` is available for this utterance.
        can_send: bool,
    },
    /// Enter was pressed on the PC.
    SentEnter {
        /// Utterance number.
        uid: u64,
    },
    /// Text to show the user.
    Notice {
        /// Utterance number.
        uid: u64,
        /// `info` or `error`.
        level: String,
        /// Displayed text.
        msg: String,
    },
}

impl RemoteServerMsg {
    fn to_json(&self) -> Vec<u8> {
        match self {
            Self::Ready { mode } => json!({"t": "ready", "mode": mode}),
            Self::State { state, uid } => json!({"t": "state", "state": state, "uid": uid}),
            Self::Draft {
                uid,
                final_text,
                interim,
            } => json!({"t": "draft", "uid": uid, "final_text": final_text, "interim": interim}),
            Self::Done {
                uid,
                chars,
                secs,
                can_send,
            } => {
                json!({"t": "done", "uid": uid, "chars": chars, "secs": secs, "can_send": can_send})
            }
            Self::SentEnter { uid } => json!({"t": "sent_enter", "uid": uid}),
            Self::Notice { uid, level, msg } => {
                json!({"t": "notice", "uid": uid, "level": level, "msg": msg})
            }
        }
        .to_string()
        .into_bytes()
    }

    /// Encodes one frame, shortening display text so the JSON fits [`MAX_JSON_BYTES`].
    fn into_frame(mut self) -> Vec<u8> {
        let mut body = self.to_json();
        // Each removed text byte shortens the JSON by at least one byte, so a single cut per field
        // is enough. Drafts keep their newest text.
        for field in 0..2 {
            let excess = body.len().saturating_sub(MAX_JSON_BYTES);
            if excess == 0 {
                break;
            }
            match (&mut self, field) {
                (Self::Draft { final_text, .. }, 0) => cut_start(final_text, excess),
                (Self::Draft { interim, .. }, _) => cut_start(interim, excess),
                (Self::Notice { msg, .. }, 0) => cut_end(msg, excess),
                _ => break,
            }
            body = self.to_json();
        }
        let mut frame = Vec::with_capacity(5 + body.len());
        frame.push(KIND_JSON);
        frame.extend_from_slice(&(body.len() as u32).to_be_bytes());
        frame.extend_from_slice(&body);
        frame
    }
}

/// Removes at least `bytes` from the start of `text` (all of it if shorter).
fn cut_start(text: &mut String, bytes: usize) {
    let mut cut = bytes.min(text.len());
    while !text.is_char_boundary(cut) {
        cut += 1;
    }
    text.drain(..cut);
}

/// Removes at least `bytes` from the end of `text` (all of it if shorter).
fn cut_end(text: &mut String, bytes: usize) {
    let mut keep = text.len().saturating_sub(bytes);
    while !text.is_char_boundary(keep) {
        keep -= 1;
    }
    text.truncate(keep);
}

/// What happened on the remote connection. Compare `conn_gen` with the latest
/// [`RemoteEvent::Connected`]: events of a replaced connection can still arrive after it.
pub enum RemoteEvent {
    /// A phone authenticated and replaced any earlier connection.
    Connected {
        /// Connection number, increasing by one per authenticated connection.
        conn_gen: u64,
        /// Stopped as soon as this connection ends, is replaced, or the bridge shuts down.
        conn_stop: StopToken,
        /// Sends messages to this phone.
        sender: RemoteSender,
    },
    /// Control message from the phone.
    Message {
        /// Connection number.
        conn_gen: u64,
        /// Any message except `Hello`.
        msg: RemoteClientMsg,
    },
    /// 16 kHz mono `i16` LE audio, a whole number of samples; see [`PcmFramePacker`].
    Pcm {
        /// Connection number.
        conn_gen: u64,
        /// Raw sample bytes.
        pcm: Vec<u8>,
    },
    /// The connection ended for any reason. Sent once per connection.
    Disconnected {
        /// Connection number.
        conn_gen: u64,
    },
}

/// Converts PCM payloads of any size into 20 ms STT frames. Use one per utterance.
#[derive(Default)]
pub struct PcmFramePacker {
    pending: Vec<f32>,
}

impl PcmFramePacker {
    /// Creates an empty packer.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `i16` LE samples and returns every frame they complete.
    pub fn push(&mut self, pcm: &[u8]) -> Vec<SttAudioFrame> {
        let mut frames = Vec::new();
        for sample in pcm.as_chunks::<2>().0 {
            self.pending
                .push(f32::from(i16::from_le_bytes(*sample)) / 32768.0);
            if self.pending.len() == 320 {
                frames.extend(self.flush_tail());
            }
        }
        frames
    }

    /// Returns the remaining samples zero-padded to one frame, or `None` if there are none.
    pub fn flush_tail(&mut self) -> Option<SttAudioFrame> {
        if self.pending.is_empty() {
            return None;
        }
        let mut samples_16k = [0.0; 320];
        samples_16k[..self.pending.len()].copy_from_slice(&self.pending);
        self.pending.clear();
        Some(SttAudioFrame {
            at: Timestamp::now_utc(),
            samples_16k,
            voiced: true,
        })
    }
}

enum Frame {
    Json(Vec<u8>),
    Pcm(Vec<u8>),
}

/// Reads one frame. Any violation, including EOF, is an error that ends the connection.
fn read_frame(reader: &mut impl Read) -> io::Result<Frame> {
    let mut header = [0; 5];
    reader.read_exact(&mut header)?;
    let len = u32::from_be_bytes([header[1], header[2], header[3], header[4]]) as usize;
    let valid = match header[0] {
        KIND_JSON => len <= MAX_JSON_BYTES,
        KIND_PCM => (1..=MAX_PCM_BYTES).contains(&len) && len.is_multiple_of(2),
        _ => false,
    };
    if !valid {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut payload = vec![0; len];
    reader.read_exact(&mut payload)?;
    Ok(if header[0] == KIND_JSON {
        Frame::Json(payload)
    } else {
        Frame::Pcm(payload)
    })
}

/// Socket reader whose reads all share one deadline, so a trickling client cannot extend it.
struct DeadlineReader<'a> {
    stream: &'a TcpStream,
    deadline: Instant,
}

impl Read for DeadlineReader<'_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let left = self.deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(io::ErrorKind::TimedOut.into());
        }
        self.stream.set_read_timeout(Some(left))?;
        self.stream.read(buf)
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |diff, (x, y)| diff | (x ^ y)) == 0
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One authenticated socket with its outgoing queue.
struct Connection {
    stream: TcpStream,
    stop: StopToken,
    queue: Mutex<VecDeque<RemoteServerMsg>>,
    queued: Condvar,
}

impl Connection {
    fn new(stream: TcpStream) -> Self {
        Self {
            stream,
            stop: StopToken::new(),
            queue: Mutex::default(),
            queued: Condvar::new(),
        }
    }

    /// Stops everything tied to this connection, drops unsent messages and hangs up.
    fn close(&self) {
        self.stop.stop();
        lock(&self.queue).clear();
        self.queued.notify_all();
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    fn write_loop(&self) {
        while let Some(msg) = self.next_msg() {
            if (&self.stream).write_all(&msg.into_frame()).is_err() {
                self.close();
            }
        }
    }

    /// Waits for the next message; `None` once the connection stopped.
    fn next_msg(&self) -> Option<RemoteServerMsg> {
        let mut queue = lock(&self.queue);
        while !self.stop.is_stopped() {
            if let Some(msg) = queue.pop_front() {
                return Some(msg);
            }
            queue = self
                .queued
                .wait(queue)
                .unwrap_or_else(PoisonError::into_inner);
        }
        None
    }
}

/// Reads until data, EOF or [`Connection::stop`]. On Windows `shutdown` does not wake a blocked
/// `recv`, so the socket has a [`POLL`] read timeout and the token is checked in between.
impl Read for &Connection {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            match (&self.stream).read(buf) {
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    ) && !self.stop.is_stopped() => {}
                result => return result,
            }
        }
    }
}

/// Queues messages for one phone without ever waiting for the network.
#[derive(Clone)]
pub struct RemoteSender(Arc<Connection>);

impl RemoteSender {
    /// Queues `msg`. A `Draft` replaces an unsent draft of the same utterance. Messages for an ended
    /// connection are discarded, and a phone that stops reading until the queue fills is
    /// disconnected.
    pub fn send(&self, msg: RemoteServerMsg) {
        let conn = &self.0;
        let mut queue = lock(&conn.queue);
        if conn.stop.is_stopped() {
            return;
        }
        if let RemoteServerMsg::Draft { uid: new, .. } = &msg {
            queue.retain(|old| !matches!(old, RemoteServerMsg::Draft { uid, .. } if uid == new));
        }
        if queue.len() == MAX_QUEUED_MSGS {
            drop(queue);
            conn.close();
            return;
        }
        queue.push_back(msg);
        conn.queued.notify_one();
    }
}

struct BridgeState {
    active: Option<Arc<Connection>>,
    conn_gen: u64,
    closed: bool,
}

/// State shared by the accept thread and the connection threads.
struct Shared {
    mode_label: String,
    token: SecretText,
    events: mpsc::Sender<RemoteEvent>,
    state: Mutex<BridgeState>,
}

impl Shared {
    /// Replaces the active connection; `None` if the bridge already shut down.
    fn activate(&self, conn: &Arc<Connection>) -> Option<u64> {
        let mut state = lock(&self.state);
        if state.closed {
            return None;
        }
        if let Some(old) = state.active.replace(Arc::clone(conn)) {
            old.close();
        }
        state.conn_gen += 1;
        let sender = RemoteSender(Arc::clone(conn));
        sender.send(RemoteServerMsg::Ready {
            mode: self.mode_label.clone(),
        });
        // Sent under the lock so `Connected` events arrive in `conn_gen` order.
        let _ = self.events.send(RemoteEvent::Connected {
            conn_gen: state.conn_gen,
            conn_stop: conn.stop.clone(),
            sender,
        });
        Some(state.conn_gen)
    }

    fn close_active(&self) {
        if let Some(conn) = lock(&self.state).active.take() {
            conn.close();
        }
    }

    fn close(&self) {
        lock(&self.state).closed = true;
        self.close_active();
    }

    fn authenticate(&self, stream: &TcpStream) -> bool {
        let mut reader = DeadlineReader {
            stream,
            deadline: Instant::now() + AUTH_TIMEOUT,
        };
        let Ok(Frame::Json(payload)) = read_frame(&mut reader) else {
            return false;
        };
        matches!(
            RemoteClientMsg::parse(&payload),
            Some(RemoteClientMsg::Hello { v: PROTOCOL_VERSION, token })
                if constant_time_eq(token.as_bytes(), self.token.expose().as_bytes())
        )
    }

    /// Runs one connection from its first byte to its end.
    fn serve(&self, stream: TcpStream) {
        if !self.authenticate(&stream) || stream.set_read_timeout(Some(POLL)).is_err() {
            return;
        }
        let _ = stream.set_nodelay(true);
        let conn = Arc::new(Connection::new(stream));
        let writer = Arc::clone(&conn);
        if spawn("rtt-remote-write", move || writer.write_loop()).is_err() {
            return;
        }
        if let Some(conn_gen) = self.activate(&conn) {
            self.read_events(conn_gen, &conn);
            conn.close();
            let mut state = lock(&self.state);
            if state.active.as_ref().is_some_and(|a| Arc::ptr_eq(a, &conn)) {
                state.active = None;
            }
            drop(state);
            let _ = self.events.send(RemoteEvent::Disconnected { conn_gen });
        } else {
            conn.close();
        }
    }

    fn read_events(&self, conn_gen: u64, mut conn: &Connection) {
        while let Ok(frame) = read_frame(&mut conn) {
            let event = match frame {
                Frame::Pcm(pcm) => RemoteEvent::Pcm { conn_gen, pcm },
                Frame::Json(payload) => match RemoteClientMsg::parse(&payload) {
                    Some(RemoteClientMsg::Hello { .. }) | None => return,
                    Some(msg) => RemoteEvent::Message { conn_gen, msg },
                },
            };
            if conn.stop.is_stopped() || self.events.send(event).is_err() {
                return;
            }
        }
    }
}

fn spawn(name: &str, run: impl FnOnce() + Send + 'static) -> io::Result<JoinHandle<()>> {
    thread::Builder::new().name(name.to_owned()).spawn(run)
}

fn accept_loop(listener: &TcpListener, shared: &Arc<Shared>, is_stopped: &StopCheck) {
    while !is_stopped() && !lock(&shared.state).closed {
        match listener.accept() {
            // Accepted sockets inherit non-blocking mode on Windows.
            Ok((stream, _)) if stream.set_nonblocking(false).is_ok() => {
                let shared = Arc::clone(shared);
                let _ = spawn("rtt-remote-conn", move || shared.serve(stream));
            }
            _ => thread::sleep(POLL),
        }
    }
    shared.close();
}

/// Remote dictation server: loopback listener, one active phone, and the `tailcat` tunnel.
///
/// Dropping it disconnects the phone and terminates `tailcat`.
pub struct RemoteBridge {
    shared: Arc<Shared>,
    events_rx: mpsc::Receiver<RemoteEvent>,
    local_addr: SocketAddr,
    accept_thread: Option<JoinHandle<()>>,
    sidecar: Option<TailcatSidecar>,
}

impl RemoteBridge {
    /// Starts the loopback server and the `tailcat` tunnel to it, waiting until the tunnel has an
    /// address.
    ///
    /// `mode_label` is shown on the phone. Once `app_stop` or `is_stopped` (for example
    /// `ctrl_c_requested`) reports a stop, startup is abandoned or the active connection is closed.
    pub fn start(
        mode_label: &str,
        app_stop: StopToken,
        is_stopped: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let is_stopped: StopCheck = Arc::new(move || app_stop.is_stopped() || is_stopped());
        let mut bridge = Self::listen(mode_label, Arc::clone(&is_stopped))?;
        let command = tailcat_command(bridge.local_addr.port());
        bridge.sidecar = Some(TailcatSidecar::launch(command, &is_stopped)?);
        Ok(bridge)
    }

    /// Same as [`RemoteBridge::start`] without `tailcat`, for tests: the pairing URL carries the
    /// loopback `ip:port` as its address.
    #[cfg(test)]
    fn start_loopback_only(
        mode_label: &str,
        app_stop: StopToken,
        is_stopped: impl Fn() -> bool + Send + Sync + 'static,
    ) -> Result<Self, String> {
        Self::listen(
            mode_label,
            Arc::new(move || app_stop.is_stopped() || is_stopped()),
        )
    }

    fn listen(mode_label: &str, is_stopped: StopCheck) -> Result<Self, String> {
        let mut raw = [0; 16];
        getrandom::fill(&mut raw)
            .map_err(|err| format!("Could not create a session token: {err}"))?;
        let token = SecretText::new(URL_SAFE_NO_PAD.encode(raw))
            .ok_or_else(|| "Could not create a session token".to_owned())?;

        let bind_error = |err| format!("Could not open the local remote port: {err}");
        let listener = TcpListener::bind("127.0.0.1:0").map_err(bind_error)?;
        listener.set_nonblocking(true).map_err(bind_error)?;
        let local_addr = listener.local_addr().map_err(bind_error)?;

        let (events, events_rx) = mpsc::channel();
        let shared = Arc::new(Shared {
            mode_label: mode_label.to_owned(),
            token,
            events,
            state: Mutex::new(BridgeState {
                active: None,
                conn_gen: 0,
                closed: false,
            }),
        });
        let accept_shared = Arc::clone(&shared);
        let accept_thread = spawn("rtt-remote-accept", move || {
            accept_loop(&listener, &accept_shared, &is_stopped);
        })
        .map_err(|err| format!("Could not start the remote server: {err}"))?;
        Ok(Self {
            shared,
            events_rx,
            local_addr,
            accept_thread: Some(accept_thread),
            sidecar: None,
        })
    }

    /// Returns `<base_url>#c=<address>&t=<token>`. The result is a secret: show it only to the user.
    #[must_use]
    pub fn pairing_url(&self, base_url: &str) -> String {
        let addr = match &self.sidecar {
            Some(sidecar) => sidecar.addr.expose().to_owned(),
            None => self.local_addr.to_string(),
        };
        format!("{base_url}#c={addr}&t={}", self.shared.token.expose())
    }

    /// Connection events, in order.
    #[must_use]
    pub fn events_rx(&self) -> &mpsc::Receiver<RemoteEvent> {
        &self.events_rx
    }

    /// Disconnects the current phone, if any. It can pair again with the same URL.
    pub fn stop_active_connection(&self) {
        self.shared.close_active();
    }

    /// Disconnects the phone, stops listening and terminates `tailcat`.
    pub fn shutdown(self) {}
}

impl Drop for RemoteBridge {
    fn drop(&mut self) {
        self.shared.close();
        if let Some(thread) = self.accept_thread.take() {
            let _ = thread.join();
        }
    }
}

/// Kills and reaps the child on every exit path.
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Running `tailcat` tunnel to the loopback port.
struct TailcatSidecar {
    addr: SecretText,
    _child: ChildGuard,
}

fn tailcat_command(local_port: u16) -> Command {
    let mut command = Command::new("tailcat");
    command
        .args(["--key=new", "--json", "serve"])
        .arg(format!("1:127.0.0.1:{local_port}"))
        .env_remove("SONIOX_API_KEY")
        .env_remove("OPENAI_API_KEY")
        .env_remove("TAILCAT_ADDR_FILE")
        .env_remove("TAILCAT_DERPMAP_URL");
    command
}

impl TailcatSidecar {
    /// Spawns `command` and waits for its address line.
    fn launch(mut command: Command, is_stopped: &StopCheck) -> Result<Self, String> {
        let spawned = command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn();
        let mut child = ChildGuard(spawned.map_err(|err| match err.kind() {
            io::ErrorKind::NotFound => INSTALL_TAILCAT.to_owned(),
            _ => format!("Could not start tailcat: {err}"),
        })?);
        let stdout = child
            .0
            .stdout
            .take()
            .ok_or_else(|| "Could not capture tailcat stdout".to_owned())?;
        let stderr = child
            .0
            .stderr
            .take()
            .ok_or_else(|| "Could not capture tailcat stderr".to_owned())?;

        // Both pipes are read until the child exits, so it never blocks on a full pipe.
        let last_error = thread::spawn(move || last_safe_line(BufReader::new(stderr)));
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(addr) = parse_listen_addr(&line) {
                    let _ = tx.send(addr);
                }
            }
        });

        let deadline = Instant::now() + TAILCAT_START_TIMEOUT;
        loop {
            match rx.recv_timeout(POLL) {
                Ok(addr) => {
                    return Ok(Self {
                        addr,
                        _child: child,
                    })
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    drop(child);
                    let reason = last_error.join().ok().flatten();
                    return Err(format!(
                        "tailcat exited before it was ready: {}",
                        reason.as_deref().unwrap_or("no error message")
                    ));
                }
                Err(mpsc::RecvTimeoutError::Timeout) if is_stopped() => {
                    return Err("Cancelled while starting tailcat".to_owned());
                }
                Err(mpsc::RecvTimeoutError::Timeout) if Instant::now() >= deadline => {
                    return Err(format!(
                        "tailcat was not ready within {} seconds; check the network connection",
                        TAILCAT_START_TIMEOUT.as_secs()
                    ));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

fn parse_listen_addr(line: &str) -> Option<SecretText> {
    let value: Value = serde_json::from_str(line).ok()?;
    let addr = value["listenAddr"].as_str()?;
    addr.starts_with("tc").then(|| SecretText::new(addr))?
}

/// Reads to EOF and returns the last non-empty line that carries no tailcat address.
fn last_safe_line(reader: impl BufRead) -> Option<String> {
    let mut last = None;
    for line in reader.split(b'\n').map_while(Result::ok) {
        let line = String::from_utf8_lossy(&line).trim().to_owned();
        if !line.is_empty() && !has_tailcat_addr(&line) {
            last = Some(line);
        }
    }
    last
}

/// Addresses are `tc` followed by a long base64url string; the length keeps `tcp` errors readable.
fn has_tailcat_addr(line: &str) -> bool {
    line.split(|c: char| !(c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .any(|word| word.starts_with("tc") && word.len() >= 12)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WAIT: Duration = Duration::from_secs(10);
    const FAKE_TAILCAT_ENV: &str = "RTT_TEST_FAKE_TAILCAT";

    fn frame(kind: u8, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![kind];
        out.extend_from_slice(&(payload.len() as u32).to_be_bytes());
        out.extend_from_slice(payload);
        out
    }

    fn json_of(frame: &[u8]) -> Value {
        assert_eq!(frame[0], KIND_JSON);
        assert_eq!(frame[1..5], ((frame.len() - 5) as u32).to_be_bytes());
        assert!(frame.len() - 5 <= MAX_JSON_BYTES);
        serde_json::from_slice(&frame[5..]).unwrap()
    }

    fn socket_pair() -> (TcpStream, TcpStream) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let client = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        (client, listener.accept().unwrap().0)
    }

    fn draft(uid: u64, text: &str) -> RemoteServerMsg {
        RemoteServerMsg::Draft {
            uid,
            final_text: text.to_owned(),
            interim: String::new(),
        }
    }

    fn bridge() -> RemoteBridge {
        RemoteBridge::start_loopback_only("live", StopToken::new(), || false).unwrap()
    }

    fn connect(bridge: &RemoteBridge) -> TcpStream {
        let client = TcpStream::connect(bridge.local_addr).unwrap();
        client.set_read_timeout(Some(WAIT)).unwrap();
        client
    }

    fn hello(token: &str) -> Vec<u8> {
        let msg = json!({"t": "hello", "v": 1, "token": token});
        frame(KIND_JSON, msg.to_string().as_bytes())
    }

    /// Pairs through the URL as the phone does and returns the socket with its connection event.
    fn pair(bridge: &RemoteBridge) -> (TcpStream, u64, StopToken, RemoteSender) {
        let url = bridge.pairing_url("https://example.test/");
        let (_, token) = url.split_once("&t=").unwrap();
        let mut client = connect(bridge);
        client.write_all(&hello(token)).unwrap();
        loop {
            // A replaced connection's `Disconnected` may still be queued.
            if let RemoteEvent::Connected {
                conn_gen,
                conn_stop,
                sender,
            } = bridge.events_rx().recv_timeout(WAIT).unwrap()
            {
                return (client, conn_gen, conn_stop, sender);
            }
        }
    }

    fn read_json(client: &mut TcpStream) -> Value {
        match read_frame(client).unwrap() {
            Frame::Json(payload) => serde_json::from_slice(&payload).unwrap(),
            Frame::Pcm(_) => panic!("server sent PCM"),
        }
    }

    fn is_closed(client: &mut TcpStream) -> bool {
        let mut buf = [0; 256];
        loop {
            match client.read(&mut buf) {
                Ok(0) => return true,
                Ok(_) => {}
                Err(err) => {
                    return !matches!(
                        err.kind(),
                        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                    )
                }
            }
        }
    }

    #[test]
    fn read_frame_accepts_limits_and_rejects_violations_and_truncation() {
        for ok in [
            frame(KIND_JSON, &[b' '; MAX_JSON_BYTES]),
            frame(KIND_PCM, &[0; 2]),
            frame(KIND_PCM, &[0; MAX_PCM_BYTES]),
        ] {
            assert!(read_frame(&mut ok.as_slice()).is_ok());
        }
        let json = frame(KIND_JSON, b"{}");
        for bad in [
            frame(KIND_JSON, &[b' '; MAX_JSON_BYTES + 1]),
            frame(KIND_PCM, &[]),
            frame(KIND_PCM, &[0; 3]),
            frame(KIND_PCM, &[0; MAX_PCM_BYTES + 2]),
            frame(0x03, &[0; 2]),
            json[..3].to_vec(),
            json[..6].to_vec(),
        ] {
            assert!(read_frame(&mut bad.as_slice()).is_err());
        }
    }

    #[test]
    fn client_messages_parse_by_tag_and_reject_missing_fields() {
        let parse = |text: &str| RemoteClientMsg::parse(text.as_bytes());
        assert!(parse(r#"{"t":"start","uid":7}"#) == Some(RemoteClientMsg::Start { uid: 7 }));
        assert!(parse(r#"{"t":"stop","uid":7}"#) == Some(RemoteClientMsg::Stop { uid: 7 }));
        assert!(parse(r#"{"t":"cancel","uid":7}"#) == Some(RemoteClientMsg::Cancel { uid: 7 }));
        assert!(
            parse(r#"{"t":"send_enter","uid":7}"#) == Some(RemoteClientMsg::SendEnter { uid: 7 })
        );
        for bad in [r#"{"t":"start"}"#, r#"{"t":"ping","uid":1}"#, "{}", "x"] {
            assert!(parse(bad).is_none());
        }
    }

    #[test]
    fn server_messages_use_the_v1_wire_format() {
        let wire = |msg: RemoteServerMsg| json_of(&msg.into_frame());
        assert_eq!(
            wire(RemoteServerMsg::State {
                state: "idle".into(),
                uid: 1
            }),
            json!({"t": "state", "state": "idle", "uid": 1})
        );
        assert_eq!(
            wire(draft(2, "hi")),
            json!({"t": "draft", "uid": 2, "final_text": "hi", "interim": ""})
        );
        assert_eq!(
            wire(RemoteServerMsg::Done {
                uid: 3,
                chars: 4,
                secs: 1.5,
                can_send: true
            }),
            json!({"t": "done", "uid": 3, "chars": 4, "secs": 1.5, "can_send": true})
        );
        assert_eq!(
            wire(RemoteServerMsg::SentEnter { uid: 5 }),
            json!({"t": "sent_enter", "uid": 5})
        );
        assert_eq!(
            wire(RemoteServerMsg::Notice {
                uid: 6,
                level: "info".into(),
                msg: "m".into()
            }),
            json!({"t": "notice", "uid": 6, "level": "info", "msg": "m"})
        );
    }

    #[test]
    fn oversized_text_is_cut_on_char_boundaries_keeping_the_newest_draft() {
        // Three-byte characters and escaped quotes, plus an interim that is itself too long.
        let long = format!("{}\"\"END", "\u{20ac}\"".repeat(3000));
        let value = json_of(
            &RemoteServerMsg::Draft {
                uid: 1,
                final_text: long.clone(),
                interim: "tail".into(),
            }
            .into_frame(),
        );
        assert!(value["final_text"].as_str().unwrap().ends_with("END"));
        assert_eq!(value["interim"], "tail");

        let value = json_of(
            &RemoteServerMsg::Draft {
                uid: 1,
                final_text: "short".into(),
                interim: long.clone(),
            }
            .into_frame(),
        );
        assert!(value["interim"].as_str().unwrap().ends_with("END"));

        let value = json_of(
            &RemoteServerMsg::Notice {
                uid: 1,
                level: "error".into(),
                msg: format!("START{long}"),
            }
            .into_frame(),
        );
        assert!(value["msg"].as_str().unwrap().starts_with("START"));
    }

    #[test]
    fn packer_joins_payloads_into_frames_and_pads_the_tail() {
        let mut packer = PcmFramePacker::new();
        assert!(packer.flush_tail().is_none());
        assert!(packer.push(&i16::MIN.to_le_bytes().repeat(200)).is_empty());
        let frames = packer.push(&16384_i16.to_le_bytes().repeat(200));
        assert_eq!(frames.len(), 1);
        assert!(frames[0].voiced);
        assert_eq!(frames[0].samples_16k[199], -1.0);
        assert_eq!(frames[0].samples_16k[200], 0.5);

        let tail = packer.flush_tail().unwrap();
        assert_eq!(tail.samples_16k[79], 0.5);
        assert_eq!(tail.samples_16k[80], 0.0);
        assert!(packer.flush_tail().is_none());
    }

    #[test]
    fn trickled_bytes_do_not_extend_the_read_deadline() {
        let (mut client, server) = socket_pair();
        let feeder = thread::spawn(move || {
            while client.write_all(&[KIND_JSON]).is_ok() {
                thread::sleep(Duration::from_millis(20));
            }
        });
        let started = Instant::now();
        // The trickled header asks for more than it can deliver before the deadline.
        let mut reader = DeadlineReader {
            stream: &server,
            deadline: started + Duration::from_millis(300),
        };
        assert!(reader.read_exact(&mut [0; 4096]).is_err());
        assert!(started.elapsed() < Duration::from_secs(3));
        drop(server);
        feeder.join().unwrap();
    }

    #[test]
    fn unsent_drafts_coalesce_per_utterance_and_a_full_queue_disconnects() {
        let (_client, server) = socket_pair();
        // No writer thread, so everything stays queued.
        let sender = RemoteSender(Arc::new(Connection::new(server)));
        let done = RemoteServerMsg::SentEnter { uid: 1 };
        for msg in [
            draft(1, "a"),
            draft(1, "ab"),
            done.clone(),
            draft(2, "c"),
            draft(2, "cd"),
        ] {
            sender.send(msg);
        }
        assert_eq!(
            *lock(&sender.0.queue),
            [draft(1, "ab"), done.clone(), draft(2, "cd")]
        );

        for _ in 0..MAX_QUEUED_MSGS {
            sender.send(done.clone());
        }
        assert!(sender.0.stop.is_stopped());
        assert!(lock(&sender.0.queue).is_empty());
    }

    #[test]
    fn unauthenticated_clients_are_closed_without_disturbing_the_active_phone() {
        let bridge = bridge();
        let _silent = connect(&bridge);
        let (mut phone, conn_gen, conn_stop, sender) = pair(&bridge);
        assert_eq!(conn_gen, 1);
        assert_eq!(read_json(&mut phone), json!({"t": "ready", "mode": "live"}));

        let url = bridge.pairing_url("");
        let token = url.split_once("&t=").unwrap().1.to_owned();
        let wrong_version = json!({"t": "hello", "v": 2, "token": token}).to_string();
        for first in [
            hello("wrong"),
            hello(&"A".repeat(token.len())),
            frame(KIND_JSON, wrong_version.as_bytes()),
            frame(KIND_JSON, br#"{"t":"start","uid":1}"#),
            frame(KIND_PCM, &[0; 2]),
        ] {
            let mut intruder = connect(&bridge);
            intruder.write_all(&first).unwrap();
            assert!(is_closed(&mut intruder));
        }

        assert!(!conn_stop.is_stopped());
        sender.send(RemoteServerMsg::SentEnter { uid: 9 });
        assert_eq!(read_json(&mut phone)["uid"], 9);
        phone
            .write_all(&frame(KIND_JSON, br#"{"t":"start","uid":1}"#))
            .unwrap();
        phone.write_all(&frame(KIND_PCM, &[1, 0])).unwrap();
        assert!(matches!(
            bridge.events_rx().recv_timeout(WAIT),
            Ok(RemoteEvent::Message {
                conn_gen: 1,
                msg: RemoteClientMsg::Start { uid: 1 }
            })
        ));
        assert!(matches!(
            bridge.events_rx().recv_timeout(WAIT),
            Ok(RemoteEvent::Pcm { conn_gen: 1, pcm }) if pcm == [1, 0]
        ));
    }

    #[test]
    fn reconnecting_stops_and_closes_the_old_connection() {
        let bridge = bridge();
        let (mut old, _, old_stop, old_sender) = pair(&bridge);
        let (mut new, conn_gen, new_stop, new_sender) = pair(&bridge);
        assert_eq!(conn_gen, 2);
        assert!(old_stop.is_stopped());
        assert!(!new_stop.is_stopped());
        assert!(is_closed(&mut old));
        assert!(matches!(
            bridge.events_rx().recv_timeout(WAIT),
            Ok(RemoteEvent::Disconnected { conn_gen: 1 })
        ));

        old_sender.send(RemoteServerMsg::SentEnter { uid: 1 });
        new_sender.send(RemoteServerMsg::SentEnter { uid: 2 });
        assert_eq!(read_json(&mut new)["t"], "ready");
        assert_eq!(read_json(&mut new)["uid"], 2);
        assert!(!new_stop.is_stopped());
    }

    #[test]
    fn eof_inside_a_frame_is_a_disconnect_not_a_message() {
        let bridge = bridge();
        let (mut phone, _, conn_stop, _) = pair(&bridge);
        let stop = frame(KIND_JSON, br#"{"t":"stop","uid":1}"#);
        phone.write_all(&stop[..stop.len() - 1]).unwrap();
        phone.shutdown(Shutdown::Write).unwrap();
        assert!(matches!(
            bridge.events_rx().recv_timeout(WAIT),
            Ok(RemoteEvent::Disconnected { conn_gen: 1 })
        ));
        assert!(conn_stop.is_stopped());
    }

    #[test]
    fn a_phone_that_does_not_read_never_blocks_the_sender_or_a_reconnect() {
        let bridge = bridge();
        let (_stalled, _, stalled_stop, sender) = pair(&bridge);
        let text = "x".repeat(MAX_JSON_BYTES);
        let started = Instant::now();
        for _ in 0..5_000 {
            sender.send(draft(1, &text));
        }
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(!stalled_stop.is_stopped());
        let (mut phone, ..) = pair(&bridge);
        assert!(stalled_stop.is_stopped());
        assert_eq!(read_json(&mut phone)["t"], "ready");
    }

    #[test]
    fn app_stop_stop_active_and_shutdown_all_disconnect_the_phone() {
        let app_stop = StopToken::new();
        let bridge =
            RemoteBridge::start_loopback_only("batch", app_stop.clone(), || false).unwrap();
        let (mut phone, _, conn_stop, _) = pair(&bridge);
        bridge.stop_active_connection();
        assert!(conn_stop.is_stopped());
        assert!(is_closed(&mut phone));

        let (mut phone, conn_gen, conn_stop, _) = pair(&bridge);
        assert_eq!(conn_gen, 2);
        app_stop.stop();
        assert!(is_closed(&mut phone));
        assert!(conn_stop.is_stopped());

        let bridge = self::bridge();
        let (mut phone, _, conn_stop, _) = pair(&bridge);
        bridge.shutdown();
        assert!(conn_stop.is_stopped());
        assert!(is_closed(&mut phone));
    }

    #[test]
    fn tokens_are_random_url_safe_and_in_the_fragment() {
        let (a, b) = (bridge(), bridge());
        let url = a.pairing_url("https://example.test/rtt/");
        let (head, token) = url.split_once("&t=").unwrap();
        assert_eq!(
            head,
            format!("https://example.test/rtt/#c={}", a.local_addr)
        );
        assert_eq!(URL_SAFE_NO_PAD.decode(token).unwrap().len(), 16);
        assert_ne!(a.shared.token.expose(), b.shared.token.expose());
    }

    #[test]
    fn tailcat_command_serves_the_port_without_inherited_secrets() {
        let command = tailcat_command(4321);
        assert_eq!(command.get_program(), "tailcat");
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            ["--key=new", "--json", "serve", "1:127.0.0.1:4321"]
        );
        for name in [
            "SONIOX_API_KEY",
            "OPENAI_API_KEY",
            "TAILCAT_ADDR_FILE",
            "TAILCAT_DERPMAP_URL",
        ] {
            assert!(command.get_envs().any(|(k, v)| k == name && v.is_none()));
        }
    }

    /// Not a check by itself: the sidecar tests run this binary with the variable set, which turns
    /// this test into the child process.
    #[test]
    fn fake_tailcat_child() {
        let Ok(mode) = std::env::var(FAKE_TAILCAT_ENV) else {
            return;
        };
        if mode == "fail" {
            eprintln!("dial tcp 192.0.2.1:443: refused");
            eprintln!("serving on tcAAAABBBBCCCCDDDD-_");
            std::process::exit(1);
        }
        if mode == "ready" {
            println!("\n{}", json!({"listenAddr": "tcAAAABBBBCCCCDDDD-_"}));
        }
        thread::sleep(Duration::from_secs(60));
    }

    fn fake_tailcat(mode: &str) -> Command {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command
            .args([
                "--exact",
                "remote::tests::fake_tailcat_child",
                "--nocapture",
            ])
            .env(FAKE_TAILCAT_ENV, mode);
        command
    }

    #[test]
    fn sidecar_reads_the_address_and_hides_it_from_errors() {
        let running: StopCheck = Arc::new(|| false);
        let sidecar = TailcatSidecar::launch(fake_tailcat("ready"), &running)
            .ok()
            .unwrap();
        assert_eq!(sidecar.addr.expose(), "tcAAAABBBBCCCCDDDD-_");

        let err = TailcatSidecar::launch(fake_tailcat("fail"), &running)
            .err()
            .unwrap();
        assert!(err.ends_with("dial tcp 192.0.2.1:443: refused"), "{err}");

        let missing = Command::new("rtt-test-no-such-program");
        let err = TailcatSidecar::launch(missing, &running).err().unwrap();
        assert_eq!(err, INSTALL_TAILCAT);
    }

    #[test]
    fn sidecar_start_is_cancellable_and_the_guard_ends_the_child() {
        let started = Instant::now();
        let stopped: StopCheck = Arc::new(|| true);
        assert!(TailcatSidecar::launch(fake_tailcat("hang"), &stopped).is_err());

        let mut child = fake_tailcat("hang").stdout(Stdio::piped()).spawn().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        drop(ChildGuard(child));
        // The pipe reaches EOF only because the child is gone.
        stdout.read_to_end(&mut Vec::new()).unwrap();
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    #[test]
    fn eof_stops_old_connection_before_next_connected_event() {
        let bridge = bridge();
        let (mut prev_client, _, mut prev_stop, _) = pair(&bridge);
        for _ in 0..20 {
            drop(prev_client);
            let (next_client, _, next_stop, _) = pair(&bridge);
            assert!(
                prev_stop.is_stopped(),
                "old connection token must stop before the replacement connects"
            );
            prev_client = next_client;
            prev_stop = next_stop;
        }
        drop(prev_client);
        bridge.shutdown();
    }
}
