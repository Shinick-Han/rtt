//! Standalone voice-typing CLI runner (`rtt dictate`, Path A `KEYEVENTF_UNICODE`,
//! `docs/dictate-plan.md` v5).
//!
//! Records the PC microphone on a global Windows hotkey or a paired phone
//! (`docs/dictate-control-tui-plan.md` v4), streams it to Soniox real-time STT, and delivers text
//! from both in FIFO order via one delivery worker without touching the Windows clipboard.
//!
//! With live dictation (`docs/dictate-live-interim-plan.md` v3), speech is typed at the cursor before
//! it is confirmed and revised in place with `Backspace`.

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc, Mutex, MutexGuard, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use qrcode::render::unicode::Dense1x2;
use qrcode::QrCode;
use rtt_core::{Lang, SecretText, StopToken};
use rtt_runtime::dictate::{
    current_local_date, load_dictate_options, resolve_dictate_key, ActiveUtterance,
    DictateCostRecorder, DictatePrefs, DictationError, DictationOptions, DictationResult,
    DictationUpdate, PendingUtterance, TodayCost, DICTATE_MUTEX_NAME,
};
use rtt_runtime::remote::{PcmFramePacker, RemoteClientMsg, RemoteEvent, RemoteServerMsg};
use rtt_runtime::single_instance::{InstanceAcquire, SingleInstanceGuard};
use rtt_session_core::SttAudioFrame;
use rtt_uicommon::hotkey::HoldEvent;
use rtt_uicommon::inject::{
    inject_enter_guarded, inject_live_revision, inject_text_guarded_detailed,
    is_shutdown_requested, InjectDeliveryError, InjectOptions, TargetIdentity,
};
use unicode_width::UnicodeWidthChar;

use crate::cli::{DictateCliArgs, DictateMode};
use crate::dictate_tui::{run_control_tui, SelfWindowTracker};
use crate::terminal::is_stdout_terminal;

const EVENT_POLL: Duration = Duration::from_millis(20);
/// Time from the start of shutdown until unsaved usage is given up.
pub(crate) const USAGE_SAVE_BUDGET: Duration = Duration::from_millis(400);
/// Longest wait for today's cost before a `[sent ...]` line is shown without it.
const TODAY_COST_WAIT: Duration = Duration::from_millis(100);

/// What the delivery worker and the recording controls show on the PC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WorkerUiEvent {
    /// Unconfirmed speech; empty text clears it.
    Preview(String),
    Sent(String),
    Notice(String),
    UsageWarn(String),
}

/// Formats the line for a delivered utterance, with today's cost if it is known in time.
fn format_sent_line(
    chars: usize,
    secs: f64,
    cost: Option<&DictateCostRecorder>,
    stop: &StopToken,
) -> String {
    let today =
        cost.map(|cost| cost.resolve_today_cost(&current_local_date(), stop, TODAY_COST_WAIT));
    match today {
        Some(TodayCost::Amount(usd)) => {
            format!("[sent {chars} chars | {secs:.1}s | today ${usd:.4}]")
        }
        _ => format!("[sent {chars} chars | {secs:.1}s]"),
    }
}

pub(crate) fn usage_warning(err: &str) -> String {
    format!("[warn] Could not save usage.json: {err}")
}

/// Shows a usage save error that was not shown yet.
fn show_usage_warning(cost: Option<&DictateCostRecorder>, show: &mut impl FnMut(WorkerUiEvent)) {
    if let Some(err) = cost.and_then(DictateCostRecorder::take_unreported_error) {
        show(WorkerUiEvent::UsageWarn(usage_warning(&err)));
    }
}

/// Saves the remaining usage until `deadline` and warns if some of it could not be saved.
pub(crate) fn finish_usage(cost_recorder: &DictateCostRecorder, deadline: Instant) {
    if let Some(err) = cost_recorder.finish_by(deadline) {
        eprintln!("{}", usage_warning(&err));
    }
}

/// Shared single-instance lock, API key, STT options, and cost recorder initialized for all
/// `rtt dictate` modes.
pub(crate) struct DictateSessionInit {
    pub(crate) _instance_guard: SingleInstanceGuard,
    pub(crate) api_key: SecretText,
    pub(crate) stt_options: DictationOptions,
    pub(crate) cost_recorder: Arc<DictateCostRecorder>,
}

pub(crate) fn init_dictate_session(
    data_dir: &Path,
    to: Option<Lang>,
) -> Result<DictateSessionInit, String> {
    let instance_guard = match SingleInstanceGuard::acquire(DICTATE_MUTEX_NAME) {
        Ok(InstanceAcquire::Acquired(guard)) => guard,
        Ok(InstanceAcquire::AlreadyRunning) => {
            return Err("rtt dictate is already running.".to_string());
        }
        Err(err) => {
            return Err(format!("Could not initialize single-instance lock: {err}"));
        }
    };
    let api_key = resolve_dictate_key()?;
    let stt_options = load_dictate_options(data_dir, to);
    Ok(DictateSessionInit {
        _instance_guard: instance_guard,
        api_key,
        stt_options,
        cost_recorder: DictateCostRecorder::new(data_dir.to_path_buf()),
    })
}

/// Runs the `rtt dictate` Control TUI, or the draft editor with `--edit`, until the user quits.
pub fn run_dictate_cli(data_dir: &Path, args: &DictateCliArgs) -> Result<(), String> {
    if args.mode == DictateMode::Edit {
        return crate::dictate_edit::run_dictate_edit_cli(data_dir, args);
    }
    if !is_stdout_terminal() {
        // The pairing URL is a secret, so it is never written to a file or pipe.
        let flag = if args.remote { " --remote" } else { "" };
        return Err(format!(
            "rtt dictate{flag} requires an interactive terminal"
        ));
    }
    // Each utterance picks its own translation language when it starts.
    let session = init_dictate_session(data_dir, None)?;
    run_control_tui(data_dir, args, session)
}

/// Dictation mode shown on the phone.
pub(crate) fn mode_label(to: Option<Lang>) -> String {
    match to {
        Some(lang) => format!("translate -> {}", lang.code()),
        None => "transcribe (ko+en)".to_string(),
    }
}

/// How a live utterance ended, sent by the control loop to the delivery worker, which alone
/// reports the outcome.
enum LiveUtteranceEnd<P = PendingUtterance> {
    Finished(P),
    EarlyFailed(Option<String>),
    Cancelled,
}

struct LiveDeliveryJob<P = PendingUtterance> {
    target: TargetIdentity,
    updates_rx: mpsc::Receiver<DictationUpdate>,
    utterance_stop: StopToken,
    end_rx: mpsc::Receiver<LiveUtteranceEnd<P>>,
}

/// Keeps the end of `text` that fits in `max_width` columns, dropping control characters.
pub(crate) fn preview_tail(text: &str, max_width: usize) -> String {
    let mut width = 0;
    let mut tail: Vec<char> = text
        .chars()
        .rev()
        .filter(|ch| !ch.is_control())
        .take_while(|ch| {
            width += ch.width().unwrap_or(0);
            width <= max_width
        })
        .collect();
    tail.reverse();
    tail.into_iter().collect()
}

/// Keyboard input the delivery worker sends to the target.
pub(crate) enum LiveOp<'a> {
    Revise {
        backspaces: usize,
        text: &'a str,
    },
    /// A whole local batch result, typed once the hotkey is released.
    Batch(&'a str),
    Enter,
}

/// Sends `op` to Windows. The hotkey may be held during live revisions, but a batch result and every
/// `Enter`, from the PC or the phone, wait until `trigger_held` clears.
pub(crate) fn inject_op(
    op: LiveOp<'_>,
    target: TargetIdentity,
    primary_stop: &StopToken,
    secondary_stop: &StopToken,
    trigger_held: &AtomicBool,
) -> Result<(), InjectDeliveryError> {
    match op {
        LiveOp::Revise { backspaces, text } => {
            inject_live_revision(backspaces, text, target, primary_stop, secondary_stop)
        }
        LiveOp::Batch(text) => {
            let opts = InjectOptions { submit: false };
            inject_text_guarded_detailed(text, target, opts, primary_stop, trigger_held)
        }
        LiveOp::Enter => inject_enter_guarded(target, primary_stop, secondary_stop, trigger_held),
    }
}

/// Characters that may be typed before they are confirmed: each is one UTF-16 unit and never joins
/// a neighbor into one grapheme (UAX #29), so one `Backspace` removes exactly one of them.
fn is_safe_interim_char(ch: char) -> bool {
    matches!(
        ch,
        ' '..='~'
            | '\u{AC00}'..='\u{D7A3}'
            | '\u{3041}'..='\u{3096}'
            | '\u{30A1}'..='\u{30FA}'
            | '\u{4E00}'..='\u{9FFF}'
    )
}

fn safe_interim_prefix(s: &str) -> &str {
    let end = s.find(|ch| !is_safe_interim_char(ch)).unwrap_or(s.len());
    &s[..end]
}

/// Leading consonants that merge with a following Hangul syllable (UAX #29 GB6).
fn is_hangul_leading_jamo(ch: char) -> bool {
    matches!(ch, '\u{1100}'..='\u{115F}' | '\u{A960}'..='\u{A97C}')
}

/// What one live utterance has typed so far. Only `typed_tail` may ever be deleted.
#[derive(Default)]
struct LiveDraftTracker {
    locked_final_chars: usize,
    typed_tail: String,
    /// The last [`FINAL_TAIL_CHARS`] confirmed characters, for the phone's preview.
    final_tail: String,
    final_ends_with_combinable_jamo: bool,
}

const FINAL_TAIL_CHARS: usize = 200;

/// Edit that turns `typed_tail` into newly confirmed text plus the new unconfirmed tail.
struct PlannedRevision {
    backspaces: usize,
    append: String,
    new_final: String,
    next_tail: String,
    next_ends_with_jamo: bool,
}

impl LiveDraftTracker {
    fn plan_revision(
        &self,
        final_delta: &str,
        interim: &str,
        is_source_fallback: bool,
    ) -> PlannedRevision {
        let nothing_locked = self.locked_final_chars == 0;
        let new_final = if nothing_locked {
            final_delta.trim_start()
        } else {
            final_delta
        };
        let next_ends_with_jamo = new_final
            .chars()
            .last()
            .map_or(self.final_ends_with_combinable_jamo, is_hangul_leading_jamo);
        let raw_interim = if is_source_fallback || next_ends_with_jamo {
            ""
        } else {
            safe_interim_prefix(interim)
        };
        let new_interim = if nothing_locked && new_final.is_empty() {
            raw_interim.trim_start()
        } else {
            raw_interim
        };

        let desired = format!("{new_final}{new_interim}");
        let common_bytes: usize = self
            .typed_tail
            .chars()
            .zip(desired.chars())
            .take_while(|(typed, wanted)| typed == wanted)
            .map(|(ch, _)| ch.len_utf8())
            .sum();
        PlannedRevision {
            backspaces: self.typed_tail[common_bytes..].chars().count(),
            append: desired[common_bytes..].to_string(),
            new_final: new_final.to_string(),
            next_tail: new_interim.to_string(),
            next_ends_with_jamo,
        }
    }

    fn commit_revision(&mut self, plan: PlannedRevision) {
        self.locked_final_chars += plan.new_final.chars().count();
        self.final_tail.push_str(&plan.new_final);
        let mut from_end = self.final_tail.char_indices().rev();
        if let Some((start, _)) = from_end.nth(FINAL_TAIL_CHARS - 1) {
            self.final_tail.drain(..start);
        }
        self.typed_tail = plan.next_tail;
        self.final_ends_with_combinable_jamo = plan.next_ends_with_jamo;
    }

    /// Sends `plan` if it changes the target, and commits it unless sending failed. `ever_typed`
    /// becomes `true` once any input may have reached the target.
    fn apply(
        &mut self,
        plan: PlannedRevision,
        ever_typed: &mut bool,
        send: impl FnOnce(LiveOp<'_>) -> Result<(), InjectDeliveryError>,
    ) -> Result<(), InjectDeliveryError> {
        // Words confirmed exactly as typed need no input but must still be locked.
        if plan.backspaces > 0 || !plan.append.is_empty() {
            let sent = send(LiveOp::Revise {
                backspaces: plan.backspaces,
                text: &plan.append,
            });
            *ever_typed |= match &sent {
                Ok(()) => true,
                Err(
                    InjectDeliveryError::Cancelled { partial }
                    | InjectDeliveryError::Failed { partial, .. },
                ) => *partial,
            };
            sent?;
        }
        self.commit_revision(plan);
        Ok(())
    }
}

/// Types one utterance: revisions while it is spoken and, once `wait_fn` confirms the result, the
/// closing revision. With `is_batch` it has no updates and types its whole result at the end.
/// `on_commit` runs after each revision that reached the target.
///
/// Returns the seconds of audio, or the notice for an utterance that did not complete normally
/// (`None` if it was abandoned because `stop` was requested).
#[allow(clippy::too_many_arguments)]
fn type_utterance<P>(
    job: &LiveDeliveryJob<P>,
    is_batch: bool,
    stop: &StopToken,
    tracker: &mut LiveDraftTracker,
    ever_typed: &mut bool,
    wait_fn: impl FnOnce(P) -> Result<DictationResult, DictationError>,
    mut inject_fn: impl FnMut(LiveOp<'_>) -> Result<(), InjectDeliveryError>,
    mut show_preview: impl FnMut(&str),
    mut on_commit: impl FnMut(&LiveDraftTracker),
) -> Result<f64, Option<String>> {
    let stopped = || is_shutdown_requested(stop) || job.utterance_stop.is_stopped();
    let cancelled = || (!is_shutdown_requested(stop)).then(|| "[cancelled]".to_string());
    let mut closing_text = String::new();

    while !stopped() {
        let mut batch = match job.updates_rx.recv_timeout(EVENT_POLL) {
            Ok(update) => update,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let mut disconnected = false;
        while !batch.is_final_packet && !disconnected {
            match job.updates_rx.try_recv() {
                Ok(next) => {
                    batch.final_delta.push_str(&next.final_delta);
                    batch = DictationUpdate {
                        final_delta: batch.final_delta,
                        ..next
                    };
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => disconnected = true,
            }
        }
        // The stream is over: change nothing more until the result is known to be good.
        if batch.is_final_packet || disconnected || stopped() {
            closing_text = batch.final_delta;
            break;
        }

        show_preview(&batch.interim);
        let plan = tracker.plan_revision(
            &batch.final_delta,
            &batch.interim,
            batch.interim_is_source_fallback,
        );
        match tracker.apply(plan, ever_typed, &mut inject_fn) {
            Ok(()) => on_commit(tracker),
            Err(InjectDeliveryError::Cancelled { .. }) => break,
            Err(InjectDeliveryError::Failed { reason, .. }) => {
                // The control loop sees an early failure and closes the microphone.
                job.utterance_stop.stop();
                return Err(Some(format!("[error] {reason}")));
            }
        }
    }
    show_preview("");

    let end = loop {
        if is_shutdown_requested(stop) {
            return Err(None);
        }
        match job.end_rx.recv_timeout(EVENT_POLL) {
            Ok(end) => break end,
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            // The control loop drops the sender unused only while shutting down.
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(None),
        }
    };
    let pending = match end {
        LiveUtteranceEnd::Finished(pending) => pending,
        LiveUtteranceEnd::Cancelled => return Err(cancelled()),
        LiveUtteranceEnd::EarlyFailed(err) => {
            let reason = err.as_deref();
            let reason = reason.unwrap_or(STREAM_ENDED);
            return Err(Some(format!("[error] {reason}")));
        }
    };
    let secs = match wait_fn(pending) {
        Ok(res) => {
            if is_batch {
                closing_text = res.text;
            }
            (res.audio_ms as f64) / 1000.0
        }
        Err(DictationError::Cancelled) => return Err(cancelled()),
        Err(DictationError::Failed(err)) => return Err(Some(format!("[error] {err}"))),
    };
    if stopped() {
        return Err(cancelled());
    }

    // Type the last confirmed words and delete whatever was never confirmed.
    let plan = tracker.plan_revision(&closing_text, "", false);
    match tracker.apply(plan, ever_typed, &mut inject_fn) {
        Ok(()) => on_commit(tracker),
        Err(InjectDeliveryError::Cancelled { .. }) => return Err(cancelled()),
        Err(InjectDeliveryError::Failed { reason, .. }) => {
            return Err(Some(format!("[error] {reason}")));
        }
    }
    Ok(secs)
}

/// Page the phone opens; the pairing address and token follow in the URL fragment.
pub(crate) const REMOTE_WEB_URL: &str = "https://shinick-han.github.io/rtt/";
/// 20 ms frames buffered for the STT worker (5 s).
const REMOTE_AUDIO_FRAMES: usize = 250;

/// Decides whether `Enter` may follow the latest remote utterance. The control loop updates it the
/// moment a message arrives, even while the delivery worker is still busy with an older utterance.
#[derive(Default)]
struct RemoteSendState {
    /// `(conn_gen, uid)` of the newest accepted utterance.
    latest_started: Option<(u64, u64)>,
    recording: bool,
    /// Utterances that ended normally but are not completely delivered yet.
    finalizing_count: usize,
    enter_pending: bool,
    /// The completed utterance that one `SendEnter` may submit.
    sendable: Option<((u64, u64), TargetIdentity)>,
}

impl RemoteSendState {
    fn is_idle(&self) -> bool {
        !self.recording && self.finalizing_count == 0 && !self.enter_pending
    }
}

type SharedSendState = Arc<Mutex<RemoteSendState>>;

fn lock_state(state: &SharedSendState) -> MutexGuard<'_, RemoteSendState> {
    state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Undoes one `finalizing_count` or `enter_pending` mark when dropped, wherever the work it belongs
/// to ends. Never drop it while holding the state lock.
struct SendStateMark {
    state: SharedSendState,
    clear: fn(&mut RemoteSendState),
}

impl Drop for SendStateMark {
    fn drop(&mut self) {
        (self.clear)(&mut lock_state(&self.state));
    }
}

/// One authenticated phone.
#[derive(Clone)]
pub(crate) struct RemoteConn {
    conn_gen: u64,
    stop: StopToken,
    send: Arc<dyn Fn(RemoteServerMsg) + Send + Sync>,
}

impl RemoteConn {
    fn state(&self, uid: u64, state: &str) {
        let state = state.to_string();
        (self.send)(RemoteServerMsg::State { state, uid });
    }

    fn notice(&self, uid: u64, level: &str, msg: &str) {
        (self.send)(RemoteServerMsg::Notice {
            uid,
            level: level.to_string(),
            msg: msg.to_string(),
        });
    }
}

/// Finalizing utterance plus, for a phone, the mark that keeps `finalizing_count` raised for it.
type DictatePending<P> = (P, Option<SendStateMark>);

enum UtteranceOrigin {
    Local,
    Remote { conn: RemoteConn, uid: u64 },
}

/// Work for the single delivery worker, the only thread that sends keyboard input.
enum DictateWork<P> {
    Utterance {
        origin: UtteranceOrigin,
        job: LiveDeliveryJob<DictatePending<P>>,
        /// Batch dictation types only the final result.
        is_batch: bool,
        submit: bool,
    },
    SendEnter {
        conn: RemoteConn,
        uid: u64,
        target: TargetIdentity,
        mark: SendStateMark,
    },
}

/// Recording side of an utterance; tests replace the network-backed [`ActiveUtterance`].
pub(crate) trait RemoteCapture: Sized {
    type Pending: Send + 'static;
    fn cancel_token(&self) -> StopToken;
    fn has_early_failure(&self) -> bool;
    fn finish(self) -> Self::Pending;
    fn abort(self) -> Option<String>;
    /// Discards the recording at shutdown, once its worker has exited.
    fn cancel(self) {
        let _ = self.abort();
    }
}

impl RemoteCapture for ActiveUtterance {
    type Pending = PendingUtterance;

    fn cancel_token(&self) -> StopToken {
        self.cancel_token()
    }

    fn has_early_failure(&self) -> bool {
        self.has_early_failure()
    }

    fn finish(self) -> PendingUtterance {
        self.stop_capture_with_error(None)
    }

    fn abort(self) -> Option<String> {
        self.abort()
    }

    fn cancel(self) {
        self.cancel();
    }
}

/// A started phone recording.
struct RemoteStart<C> {
    target: TargetIdentity,
    capture: C,
    /// Transcript updates of live dictation; `None` for batch.
    updates_rx: Option<mpsc::Receiver<DictationUpdate>>,
    submit: bool,
}

struct ActiveRemote<C: RemoteCapture> {
    uid: u64,
    capture: C,
    /// The only sender: dropping it ends the audio.
    audio_tx: mpsc::SyncSender<SttAudioFrame>,
    packer: PcmFramePacker,
    end_tx: mpsc::Sender<LiveUtteranceEnd<DictatePending<C::Pending>>>,
}

/// Turns phone events into utterances and delivery commands.
struct RemoteControl<C: RemoteCapture, F> {
    state: SharedSendState,
    cmd_tx: mpsc::Sender<DictateWork<C::Pending>>,
    ui_tx: mpsc::Sender<WorkerUiEvent>,
    start_fn: F,
    conn: Option<RemoteConn>,
    active: Option<ActiveRemote<C>>,
    /// Lets `Cancel` still reach the utterance that is finalizing.
    last_stopped: Option<(u64, StopToken)>,
}

impl<C, F> RemoteControl<C, F>
where
    C: RemoteCapture,
    F: FnMut(mpsc::Receiver<SttAudioFrame>, StopToken) -> Result<RemoteStart<C>, String>,
{
    fn is_recording(&self) -> bool {
        self.active.is_some()
    }

    fn conn_gen(&self) -> Option<u64> {
        self.conn.as_ref().map(|conn| conn.conn_gen)
    }

    fn handle(&mut self, event: RemoteEvent) {
        let conn = self.conn.clone();
        // A replaced connection's events can still arrive after the new `Connected`.
        let current = |conn_gen| conn.filter(|conn| conn.conn_gen == conn_gen);
        match event {
            RemoteEvent::Connected {
                conn_gen,
                conn_stop,
                sender,
            } => self.set_connection(Some(RemoteConn {
                conn_gen,
                stop: conn_stop,
                send: Arc::new(move |msg| sender.send(msg)),
            })),
            RemoteEvent::Disconnected { conn_gen } => {
                if current(conn_gen).is_some() {
                    self.set_connection(None);
                }
            }
            RemoteEvent::Pcm { conn_gen, pcm } => {
                if let (Some(_), Some(active)) = (current(conn_gen), &mut self.active) {
                    let frames = active.packer.push(&pcm);
                    self.send_audio(frames);
                }
            }
            RemoteEvent::Message { conn_gen, msg } => match (current(conn_gen), msg) {
                (Some(conn), RemoteClientMsg::Start { uid }) => self.start(conn, uid),
                (Some(conn), RemoteClientMsg::Stop { uid }) => self.stop(&conn, uid),
                (Some(_), RemoteClientMsg::Cancel { uid }) => self.cancel(uid),
                (Some(conn), RemoteClientMsg::SendEnter { uid }) => self.send_enter(conn, uid),
                _ => {}
            },
        }
    }

    fn set_connection(&mut self, conn: Option<RemoteConn>) {
        self.abort_active(|_| LiveUtteranceEnd::Cancelled);
        self.last_stopped = None;
        lock_state(&self.state).sendable = None;
        self.conn = conn;
    }

    fn start(&mut self, conn: RemoteConn, uid: u64) {
        let refusal = match &*lock_state(&self.state) {
            state if state.recording => Some("Already recording"),
            state if state.enter_pending => Some("Sending Enter; wait a moment"),
            _ => None,
        };
        if let Some(refusal) = refusal {
            conn.notice(uid, "error", refusal);
            return;
        }

        let (audio_tx, audio_rx) = mpsc::sync_channel(REMOTE_AUDIO_FRAMES);
        let started = (self.start_fn)(audio_rx, conn.stop.clone());
        let RemoteStart {
            target,
            capture,
            updates_rx,
            submit,
        } = match started {
            Ok(started) => started,
            Err(err) => {
                conn.notice(uid, "error", &err);
                notify(&self.ui_tx, format!("[error] {err}"));
                return;
            }
        };
        let mut state = lock_state(&self.state);
        state.latest_started = Some((conn.conn_gen, uid));
        state.recording = true;
        state.sendable = None;
        drop(state);
        let (end_tx, end_rx) = mpsc::channel();
        let is_batch = updates_rx.is_none();
        let job = LiveDeliveryJob {
            target,
            // Batch: a closed channel, so the worker goes straight to waiting for the end.
            updates_rx: updates_rx.unwrap_or_else(|| mpsc::channel().1),
            utterance_stop: capture.cancel_token(),
            end_rx,
        };
        self.active = Some(ActiveRemote {
            uid,
            capture,
            audio_tx,
            packer: PcmFramePacker::new(),
            end_tx,
        });
        notify(&self.ui_tx, LISTENING);
        conn.state(uid, "listening");
        let _ = self.cmd_tx.send(DictateWork::Utterance {
            origin: UtteranceOrigin::Remote { conn, uid },
            job,
            is_batch,
            submit,
        });
    }

    /// Passes frames to the STT worker without waiting. Audio it cannot take would leave a gap, so
    /// the utterance fails instead.
    fn send_audio(&mut self, frames: impl IntoIterator<Item = SttAudioFrame>) {
        let Some(active) = &self.active else {
            return;
        };
        let mut frames = frames.into_iter();
        if frames.any(|frame| active.audio_tx.try_send(frame).is_err()) {
            self.abort_active(|err| {
                // The STT worker's own error, if it ended, is the better explanation.
                let err = err.unwrap_or_else(|| "Remote audio backlog exceeded".to_string());
                LiveUtteranceEnd::EarlyFailed(Some(err))
            });
        }
    }

    fn stop(&mut self, conn: &RemoteConn, uid: u64) {
        let Some(active) = self.active.as_mut().filter(|active| active.uid == uid) else {
            return;
        };
        let tail = active.packer.flush_tail();
        self.send_audio(tail);
        let Some(active) = self.active.take() else {
            return;
        };
        self.last_stopped = Some((uid, active.capture.cancel_token()));
        drop(active.audio_tx);
        let pending = active.capture.finish();
        let mark = SendStateMark {
            state: self.state.clone(),
            clear: |state| state.finalizing_count -= 1,
        };

        let mut state = lock_state(&self.state);
        state.recording = false;
        state.finalizing_count += 1;
        // The worker needs this lock to release the mark, which it does before reporting the
        // utterance, so the phone never sees `finalizing` after `idle`.
        let sent = active
            .end_tx
            .send(LiveUtteranceEnd::Finished((pending, Some(mark))));
        if sent.is_ok() {
            conn.state(uid, "finalizing");
        }
        // A failed send means the worker already reported this utterance. The error still holds
        // the mark, so unlock before dropping it.
        drop(state);
        drop(sent);
    }

    fn cancel(&mut self, uid: u64) {
        if self.active.as_ref().is_some_and(|active| active.uid == uid) {
            self.abort_active(|_| LiveUtteranceEnd::Cancelled);
        } else if let Some((_, stop)) = self.last_stopped.take_if(|(last, _)| *last == uid) {
            stop.stop();
        }
        if let Some(conn) = &self.conn {
            let id = (conn.conn_gen, uid);
            lock_state(&self.state)
                .sendable
                .take_if(|(send_id, _)| *send_id == id);
        }
    }

    fn send_enter(&mut self, conn: RemoteConn, uid: u64) {
        let mut state = lock_state(&self.state);
        let idle = state.is_idle();
        let requested = (conn.conn_gen, uid);
        let ready = state.sendable.take_if(|(id, _)| idle && *id == requested);
        let Some((_, target)) = ready else {
            drop(state);
            conn.notice(uid, "error", "Nothing ready to send; press Enter on the PC");
            return;
        };
        state.enter_pending = true;
        drop(state);
        let mark = SendStateMark {
            state: self.state.clone(),
            clear: |state| state.enter_pending = false,
        };
        let _ = self.cmd_tx.send(DictateWork::SendEnter {
            conn,
            uid,
            target,
            mark,
        });
    }

    /// Fails the active utterance if its STT worker ended or the delivery worker gave up on it.
    fn check_early_failure(&mut self) {
        if (self.active.as_ref()).is_some_and(|active| active.capture.has_early_failure()) {
            self.abort_active(LiveUtteranceEnd::EarlyFailed);
        }
    }

    /// Discards the active utterance; `end` receives the capture error, if any.
    fn abort_active(
        &mut self,
        end: impl FnOnce(Option<String>) -> LiveUtteranceEnd<DictatePending<C::Pending>>,
    ) {
        let Some(active) = self.active.take() else {
            return;
        };
        drop(active.audio_tx);
        let err = active.capture.abort();
        lock_state(&self.state).recording = false;
        // A failed send means the worker already reported this utterance.
        let _ = active.end_tx.send(end(err));
    }
}

const LISTENING: &str = "[listening]";
const STREAM_ENDED: &str = "Dictation stream ended unexpectedly";

fn notify(ui_tx: &mpsc::Sender<WorkerUiEvent>, line: impl Into<String>) {
    let _ = ui_tx.send(WorkerUiEvent::Notice(line.into()));
}

/// Where an utterance's audio comes from.
pub(crate) enum UtteranceAudio {
    Microphone,
    /// Audio of one phone utterance, and the token that stops when its connection ends.
    Phone(mpsc::Receiver<SttAudioFrame>, StopToken),
}

/// A started recording and, for live dictation, its transcript updates.
pub(crate) type StartedCapture<C> = Result<(C, Option<mpsc::Receiver<DictationUpdate>>), String>;

/// What dictation needs from Windows and Soniox; tests supply a fake.
pub(crate) trait DictateHost: 'static {
    type Capture: RemoteCapture;
    fn capture_target(&self) -> Result<TargetIdentity, String>;
    fn start(
        &self,
        audio: UtteranceAudio,
        options: DictationOptions,
        live: bool,
    ) -> StartedCapture<Self::Capture>;
}

/// Recording of `H` that waits for its final result.
pub(crate) type PendingOf<H> = <<H as DictateHost>::Capture as RemoteCapture>::Pending;

pub(crate) struct SonioxHost {
    pub(crate) api_key: SecretText,
    pub(crate) cost_recorder: Arc<DictateCostRecorder>,
    pub(crate) app_stop: StopToken,
}

impl DictateHost for SonioxHost {
    type Capture = ActiveUtterance;

    fn capture_target(&self) -> Result<TargetIdentity, String> {
        TargetIdentity::capture()
    }

    fn start(
        &self,
        audio: UtteranceAudio,
        options: DictationOptions,
        live: bool,
    ) -> StartedCapture<ActiveUtterance> {
        let (cost, key) = (&self.cost_recorder, self.api_key.clone());
        match (audio, live) {
            (UtteranceAudio::Microphone, true) => cost
                .start_streaming_utterance(key, options, self.app_stop.clone())
                .map(|(utterance, updates_rx)| (utterance, Some(updates_rx))),
            (UtteranceAudio::Microphone, false) => cost
                .start_utterance(key, options, self.app_stop.clone())
                .map(|utterance| (utterance, None)),
            (UtteranceAudio::Phone(audio_rx, conn_stop), true) => cost
                .start_external_streaming_utterance(key, options, audio_rx, conn_stop)
                .map(|(utterance, updates_rx)| (utterance, Some(updates_rx))),
            (UtteranceAudio::Phone(audio_rx, conn_stop), false) => cost
                .start_external_utterance(key, options, audio_rx, conn_stop)
                .map(|utterance| (utterance, None)),
        }
    }
}

/// Starts utterances from both sources with the settings active at that moment. Changing a setting
/// never affects an utterance that already started.
pub(crate) struct UtteranceStarter<H> {
    host: H,
    base_stt_options: DictationOptions,
    pub(crate) active: RefCell<DictatePrefs>,
    pub(crate) self_window: RefCell<SelfWindowTracker>,
}

impl<H: DictateHost> UtteranceStarter<H> {
    /// Captures the focused window, or fails with `refusal` if it is the Control TUI's own.
    fn external_target(&self, refusal: &str) -> Result<TargetIdentity, String> {
        let target = self.host.capture_target()?;
        if self.self_window.borrow().is_self_window(target.top_hwnd) {
            return Err(refusal.to_string());
        }
        Ok(target)
    }

    fn start(&self, audio: UtteranceAudio) -> StartedCapture<H::Capture> {
        let active = self.active.borrow();
        let mut stt_options = self.base_stt_options.clone();
        stt_options.translate_to = active.to.map(Lang::soniox_code);
        self.host.start(audio, stt_options, active.live)
    }
}

const LOCAL_SELF_WINDOW: &str =
    "Focus another window before speaking (cannot type into the rtt dictate window)";
const REMOTE_SELF_WINDOW: &str = "Focus another window on the PC before speaking";

/// Utterance being recorded from the PC microphone.
struct ActiveLocal<C: RemoteCapture> {
    utterance: C,
    started_as_hold: bool,
    is_batch: bool,
    submit: bool,
    /// Set for live dictation, whose job is queued when recording starts.
    live_end_tx: Option<mpsc::Sender<LiveUtteranceEnd<DictatePending<C::Pending>>>>,
}

type RemoteStartFn<C> =
    Box<dyn FnMut(mpsc::Receiver<SttAudioFrame>, StopToken) -> Result<RemoteStart<C>, String>>;

/// Records from the PC hotkey or the phone, one at a time, and queues both for one worker.
pub(crate) struct DictateControl<H: DictateHost> {
    pub(crate) starter: Rc<UtteranceStarter<H>>,
    active_local: Option<ActiveLocal<H::Capture>>,
    remote: RemoteControl<H::Capture, RemoteStartFn<H::Capture>>,
}

/// Delivery thread, which ends once its [`DictateControl`] is dropped, and what it reports.
pub(crate) struct DeliveryWorker {
    pub(crate) thread: JoinHandle<()>,
    pub(crate) ui_rx: mpsc::Receiver<WorkerUiEvent>,
}

impl<H: DictateHost> DictateControl<H> {
    /// Starts the delivery worker, which runs `wait_fn` and `inject_fn`.
    pub(crate) fn spawn(
        host: H,
        base_stt_options: DictationOptions,
        active: DictatePrefs,
        app_stop: &StopToken,
        cost: Option<Arc<DictateCostRecorder>>,
        wait_fn: impl FnMut(PendingOf<H>) -> Result<DictationResult, DictationError> + Send + 'static,
        inject_fn: impl FnMut(
                LiveOp<'_>,
                TargetIdentity,
                &StopToken,
                &StopToken,
            ) -> Result<(), InjectDeliveryError>
            + Send
            + 'static,
    ) -> Result<(Self, DeliveryWorker), String> {
        let state = SharedSendState::default();
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ui_tx, ui_rx) = mpsc::channel();
        let (worker_stop, worker_state) = (app_stop.clone(), state.clone());
        let worker_ui = ui_tx.clone();
        let thread = thread::Builder::new()
            .name("rtt-dictate-deliver".to_string())
            .spawn(move || {
                run_unified_delivery_loop(
                    cmd_rx,
                    &worker_stop,
                    &worker_state,
                    cost.as_deref(),
                    wait_fn,
                    inject_fn,
                    |event| {
                        let _ = worker_ui.send(event);
                    },
                );
            })
            .map_err(|err| format!("Could not spawn delivery worker: {err}"))?;

        let starter = Rc::new(UtteranceStarter {
            host,
            base_stt_options,
            active: RefCell::new(active),
            self_window: RefCell::default(),
        });
        let remote_starter = Rc::clone(&starter);
        let start_fn: RemoteStartFn<H::Capture> = Box::new(move |audio_rx, conn_stop| {
            let target = remote_starter.external_target(REMOTE_SELF_WINDOW)?;
            let audio = UtteranceAudio::Phone(audio_rx, conn_stop);
            let (capture, updates_rx) = remote_starter.start(audio)?;
            let submit = remote_starter.active.borrow().submit;
            Ok(RemoteStart {
                target,
                capture,
                updates_rx,
                submit,
            })
        });
        let control = Self {
            starter,
            active_local: None,
            remote: RemoteControl {
                state,
                cmd_tx,
                ui_tx,
                start_fn,
                conn: None,
                active: None,
                last_stopped: None,
            },
        };
        Ok((control, DeliveryWorker { thread, ui_rx }))
    }

    /// Applies a hotkey event; an utterance ends the way it was started, even if `hold` changed.
    pub(crate) fn on_hold_event(&mut self, event: HoldEvent) {
        let started_as_hold = self
            .active_local
            .as_ref()
            .map(|local| local.started_as_hold);
        match (event, started_as_hold) {
            (HoldEvent::Press, None) => {
                if let Err(notice) = self.start_local() {
                    notify(&self.remote.ui_tx, notice);
                }
            }
            (HoldEvent::Press, Some(false)) | (HoldEvent::Release, Some(true)) => self.stop_local(),
            (HoldEvent::Cancel, Some(true)) => {
                self.abort_local("[cancelled]", |_| LiveUtteranceEnd::Cancelled);
            }
            _ => {}
        }
    }

    fn start_local(&mut self) -> Result<(), String> {
        let (live, hold, submit) = {
            let active = self.starter.active.borrow();
            (active.live, active.hold, active.submit)
        };
        let live_target = {
            let mut state = lock_state(&self.remote.state);
            if self.remote.is_recording() {
                return Err("[busy] The phone is recording".to_string());
            }
            if state.enter_pending {
                return Err("[busy] Sending Enter; wait a moment".to_string());
            }
            let target = live.then(|| self.starter.external_target(LOCAL_SELF_WINDOW));
            let target = target.transpose().map_err(|err| format!("[error] {err}"))?;
            // The phone's Send must never submit what is dictated on the PC from here on.
            state.latest_started = None;
            state.sendable = None;
            target
        };
        let (utterance, updates_rx) = (self.starter.start(UtteranceAudio::Microphone))
            .map_err(|err| format!("[error] {err}"))?;
        let live_end_tx = live_target.zip(updates_rx).map(|(target, updates_rx)| {
            let (end_tx, end_rx) = mpsc::channel();
            let job = LiveDeliveryJob {
                target,
                updates_rx,
                utterance_stop: utterance.cancel_token(),
                end_rx,
            };
            self.send_local(job, false, submit);
            end_tx
        });
        self.active_local = Some(ActiveLocal {
            utterance,
            started_as_hold: hold,
            is_batch: !live,
            submit,
            live_end_tx,
        });
        notify(&self.remote.ui_tx, LISTENING);
        Ok(())
    }

    fn send_local(
        &self,
        job: LiveDeliveryJob<DictatePending<PendingOf<H>>>,
        is_batch: bool,
        submit: bool,
    ) {
        let _ = self.remote.cmd_tx.send(DictateWork::Utterance {
            origin: UtteranceOrigin::Local,
            job,
            is_batch,
            submit,
        });
    }

    fn stop_local(&mut self) {
        let Some(local) = self.active_local.take() else {
            return;
        };
        if let Some(end_tx) = local.live_end_tx {
            // A failed send means the worker already reported this utterance.
            let _ = end_tx.send(LiveUtteranceEnd::Finished((local.utterance.finish(), None)));
            return;
        }
        match self.starter.external_target(LOCAL_SELF_WINDOW) {
            Ok(target) => {
                let utterance_stop = local.utterance.cancel_token();
                let (end_tx, end_rx) = mpsc::channel();
                let _ = end_tx.send(LiveUtteranceEnd::Finished((local.utterance.finish(), None)));
                let job = LiveDeliveryJob {
                    target,
                    // A closed channel, so the worker goes straight to waiting for the result.
                    updates_rx: mpsc::channel().1,
                    utterance_stop,
                    end_rx,
                };
                self.send_local(job, local.is_batch, local.submit);
            }
            Err(err) => {
                let _ = local.utterance.abort();
                notify(&self.remote.ui_tx, format!("[error] {err}"));
            }
        }
    }

    /// Discards the local recording. The worker reports a live one; `batch_notice` is shown for a
    /// batch one, unless the capture has its own error.
    fn abort_local(
        &mut self,
        batch_notice: &str,
        end: impl FnOnce(Option<String>) -> LiveUtteranceEnd<DictatePending<PendingOf<H>>>,
    ) {
        let Some(local) = self.active_local.take() else {
            return;
        };
        let end = end(local.utterance.abort());
        if let Some(end_tx) = local.live_end_tx {
            let _ = end_tx.send(end);
        } else if let LiveUtteranceEnd::EarlyFailed(Some(err)) = end {
            notify(&self.remote.ui_tx, format!("[error] {err}"));
        } else {
            notify(&self.remote.ui_tx, batch_notice);
        }
    }

    /// Fails a recording whose microphone or STT stream ended early.
    pub(crate) fn check_early_failure(&mut self) {
        let local = self.active_local.as_ref();
        if local.is_some_and(|local| local.utterance.has_early_failure()) {
            let notice = format!("[error] {STREAM_ENDED}");
            self.abort_local(&notice, LiveUtteranceEnd::EarlyFailed);
        }
        self.remote.check_early_failure();
    }

    pub(crate) fn on_remote_event(&mut self, event: RemoteEvent) {
        if let RemoteEvent::Message {
            conn_gen,
            msg: RemoteClientMsg::Start { uid },
        } = &event
        {
            if self.active_local.is_some() {
                let conn = self.remote.conn.as_ref();
                if let Some(conn) = conn.filter(|conn| conn.conn_gen == *conn_gen) {
                    conn.notice(*uid, "error", "PC microphone is active");
                }
                return;
            }
        }
        self.remote.handle(event);
    }

    /// Number of the phone connection in use, if any.
    pub(crate) fn remote_conn_gen(&self) -> Option<u64> {
        self.remote.conn_gen()
    }

    /// Forgets the phone, discarding its recording and its right to press `Enter`.
    pub(crate) fn disconnect_remote(&mut self) {
        self.remote.set_connection(None);
    }

    /// Discards the local recording at shutdown.
    pub(crate) fn cancel_local(&mut self) {
        if let Some(local) = self.active_local.take() {
            local.utterance.cancel();
        }
    }

    /// Which microphone is recording now.
    pub(crate) fn recording_source(&self) -> Option<&'static str> {
        if self.active_local.is_some() {
            Some("PC microphone")
        } else {
            self.remote.is_recording().then_some("phone")
        }
    }

    #[cfg(test)]
    pub(crate) fn connect_phone(&mut self, conn: RemoteConn) {
        self.remote.set_connection(Some(conn));
    }
}

/// Draws `url` as a half-block QR code with a 4-module quiet zone, or returns `None` if a terminal
/// of `cols` x `rows` cannot show all of it.
pub(crate) fn render_qr(url: &str, (cols, rows): (u16, u16)) -> Option<String> {
    let qr = QrCode::new(url.as_bytes()).ok()?;
    let side = qr.width() + 8;
    let fits = side <= usize::from(cols) && side.div_ceil(2) <= usize::from(rows);
    fits.then(|| qr.render::<Dense1x2>().build())
}

/// Notice for an `Enter` that failed, or `None` if it was cancelled before being pressed.
fn enter_failure(err: InjectDeliveryError) -> Option<String> {
    match err {
        InjectDeliveryError::Cancelled { .. } => None,
        InjectDeliveryError::Failed { reason, partial } => {
            let maybe = [" (Enter may already have been sent)", ""][usize::from(!partial)];
            Some(format!("[error] {reason}{maybe}"))
        }
    }
}

/// Types utterances from the PC and the phone and presses `Enter` strictly in order. Live words are
/// revised in place while they are spoken, and each final result is checked before the closing
/// revision and any `Enter`. A failed or cancelled utterance is left as typed: its target may have
/// changed, so nothing is deleted.
///
/// A target left holding text from a failed or cancelled utterance gets neither an automatic nor a
/// phone-requested `Enter` for the rest of the run, so the leftover is never submitted together with
/// a later utterance.
fn run_unified_delivery_loop<P>(
    rx: mpsc::Receiver<DictateWork<P>>,
    app_stop: &StopToken,
    state: &SharedSendState,
    cost: Option<&DictateCostRecorder>,
    mut wait_fn: impl FnMut(P) -> Result<DictationResult, DictationError>,
    mut inject_fn: impl FnMut(
        LiveOp<'_>,
        TargetIdentity,
        &StopToken,
        &StopToken,
    ) -> Result<(), InjectDeliveryError>,
    mut show: impl FnMut(WorkerUiEvent),
) {
    let mut dirty_submit_targets: HashSet<TargetIdentity> = HashSet::new();

    while !is_shutdown_requested(app_stop) {
        let work = match rx.recv_timeout(EVENT_POLL) {
            Ok(work) => work,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                show_usage_warning(cost, &mut show);
                continue;
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let (origin, job, is_batch, submit) = match work {
            DictateWork::Utterance {
                origin,
                job,
                is_batch,
                submit,
            } => (origin, job, is_batch, submit),
            DictateWork::SendEnter {
                conn,
                uid,
                target,
                mark,
            } => {
                let sent = if is_shutdown_requested(app_stop) || conn.stop.is_stopped() {
                    Err(None)
                } else if dirty_submit_targets.contains(&target) {
                    let paused = "[error] Partial text remains in target; press Enter on the PC";
                    Err(Some(paused.to_string()))
                } else {
                    // A manual Enter has no utterance of its own; watch app shutdown and conn_stop.
                    inject_fn(LiveOp::Enter, target, app_stop, &conn.stop).map_err(enter_failure)
                };
                if let Err(Some(_)) = &sent {
                    dirty_submit_targets.insert(target);
                }
                // The phone may start speaking as soon as it hears back.
                drop(mark);
                match sent {
                    Ok(()) => {
                        show(WorkerUiEvent::Sent("[sent Enter]".to_string()));
                        (conn.send)(RemoteServerMsg::SentEnter { uid });
                    }
                    Err(notice) => report_remote_failure(&conn, uid, notice, &mut show),
                }
                continue;
            }
        };

        let target = job.target;
        // Stops everything from this source; the utterance's own token stops only this one.
        let stop = match &origin {
            UtteranceOrigin::Local => app_stop,
            UtteranceOrigin::Remote { conn, .. } => &conn.stop,
        };
        let local_batch = is_batch && matches!(origin, UtteranceOrigin::Local);
        let mut tracker = LiveDraftTracker::default();
        let mut ever_typed = false;
        let mut finalizing = None;
        let typed = type_utterance(
            &job,
            is_batch,
            stop,
            &mut tracker,
            &mut ever_typed,
            |(pending, mark)| {
                finalizing = mark;
                match wait_fn(pending) {
                    Ok(_) if is_shutdown_requested(app_stop) || stop.is_stopped() => {
                        Err(DictationError::Cancelled)
                    }
                    outcome => outcome,
                }
            },
            |op| {
                let op = match op {
                    LiveOp::Revise { text, .. } if local_batch => LiveOp::Batch(text),
                    op => op,
                };
                inject_fn(op, target, stop, &job.utterance_stop)
            },
            |text| show(WorkerUiEvent::Preview(text.to_string())),
            |tracker| {
                if let (UtteranceOrigin::Remote { conn, uid }, false) = (&origin, is_batch) {
                    (conn.send)(RemoteServerMsg::Draft {
                        uid: *uid,
                        final_text: tracker.final_tail.clone(),
                        interim: tracker.typed_tail.clone(),
                    });
                }
            },
        );
        show_usage_warning(cost, &mut show);
        let body_complete = typed.is_ok();
        let chars = tracker.locked_final_chars;
        let paused = dirty_submit_targets.contains(&target);
        let outcome = typed.and_then(|secs| {
            if submit && chars > 0 && !paused {
                inject_fn(LiveOp::Enter, target, stop, &job.utterance_stop)
                    .map_err(enter_failure)?;
            }
            Ok(secs)
        });
        let utterance_stop = job.utterance_stop.clone();
        // Releases the finalizing mark, which may still be queued in `job`.
        drop(job);
        drop(finalizing);

        let (conn, uid) = match origin {
            UtteranceOrigin::Remote { conn, uid } => (conn, uid),
            UtteranceOrigin::Local => {
                match outcome {
                    Ok(_) if chars == 0 => show(WorkerUiEvent::Notice("[empty]".to_string())),
                    Ok(secs) => {
                        // After `Enter`, which must not wait for the cost.
                        let mut sent = format_sent_line(chars, secs, cost, app_stop);
                        if submit && paused {
                            sent.push_str(" (auto-Enter paused for this target after prior partial failure; press Enter manually or restart rtt dictate)");
                        }
                        show(WorkerUiEvent::Sent(sent));
                        show_usage_warning(cost, &mut show);
                    }
                    Err(None) if is_shutdown_requested(app_stop) => {}
                    Err(notice) => {
                        let mut notice = notice.unwrap_or_else(|| "[cancelled]".to_string());
                        if ever_typed {
                            dirty_submit_targets.insert(target);
                            let left = if body_complete {
                                "text"
                            } else {
                                "partial text"
                            };
                            notice.push_str(&format!(" ({left} remains in target"));
                            if submit {
                                notice.push_str("; auto-Enter paused for this target");
                            }
                            notice.push(')');
                        }
                        show(WorkerUiEvent::Preview(String::new()));
                        show(WorkerUiEvent::Notice(notice));
                    }
                }
                continue;
            }
        };

        let finalized = outcome.and_then(|secs| {
            let id = (conn.conn_gen, uid);
            let mut state = lock_state(state);
            if utterance_stop.is_stopped() {
                return Err(Some("[cancelled]".to_string()));
            }
            let can_send = state.is_idle()
                && state.latest_started == Some(id)
                && !submit
                && chars > 0
                && !paused
                && !conn.stop.is_stopped();
            if can_send {
                state.sendable = Some((id, target));
            }
            Ok((secs, can_send))
        });

        match finalized {
            Ok((secs, can_send)) => {
                if chars == 0 {
                    show(WorkerUiEvent::Notice("[empty]".to_string()));
                    conn.notice(uid, "info", "[empty]");
                } else {
                    let mut sent = format_sent_line(chars, secs, cost, app_stop);
                    if paused {
                        sent.push_str(
                            " (Enter paused for this target after prior partial failure)",
                        );
                    }
                    show(WorkerUiEvent::Sent(sent));
                    show_usage_warning(cost, &mut show);
                }
                (conn.send)(RemoteServerMsg::Done {
                    uid,
                    chars,
                    secs,
                    can_send,
                });
            }
            Err(notice) => {
                let mut notice = notice.unwrap_or_else(|| "[cancelled]".to_string());
                if ever_typed {
                    dirty_submit_targets.insert(target);
                    notice.push_str(" (text remains in target; Enter paused for this target)");
                }
                report_remote_failure(&conn, uid, Some(notice), &mut show);
            }
        }
        conn.state(uid, "idle");
    }
}

/// Shows why a remote request did not complete on the PC and on the phone.
fn report_remote_failure(
    conn: &RemoteConn,
    uid: u64,
    notice: Option<String>,
    show: &mut impl FnMut(WorkerUiEvent),
) {
    let notice = notice.unwrap_or_else(|| "[cancelled]".to_string());
    match notice.strip_prefix("[error] ") {
        Some(reason) => conn.notice(uid, "error", reason),
        None => conn.notice(uid, "info", &notice),
    }
    show(WorkerUiEvent::Preview(String::new()));
    show(WorkerUiEvent::Notice(notice));
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::Cell;
    use std::collections::VecDeque;
    use std::num::{NonZeroIsize, NonZeroU32};
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    use rtt_uicommon::inject::InjectError;

    fn target(id: isize) -> TargetIdentity {
        TargetIdentity {
            top_hwnd: NonZeroIsize::new(id).unwrap(),
            pid: NonZeroU32::new(id as u32).unwrap(),
            focus_hwnd: NonZeroIsize::new(id + 100).unwrap(),
        }
    }

    /// Turns jobs into work for `deliver` until `rx` closes or `stop` is signalled.
    fn feed_worker<J: Send, P: Send>(
        rx: mpsc::Receiver<J>,
        stop: &StopToken,
        to_work: impl Fn(J) -> DictateWork<P> + Send,
        deliver: impl FnOnce(mpsc::Receiver<DictateWork<P>>),
    ) {
        let (work_tx, work_rx) = mpsc::channel();
        thread::scope(|scope| {
            scope.spawn(move || {
                while !stop.is_stopped() {
                    match rx.recv_timeout(Duration::from_millis(1)) {
                        Ok(job) => {
                            if work_tx.send(to_work(job)).is_err() {
                                break;
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
            });
            deliver(work_rx);
        });
    }

    /// Delivers local batch utterances with the unified worker. `wait_fn` also names the target.
    fn run_delivery_loop_with<J: Send>(
        rx: mpsc::Receiver<J>,
        stop: StopToken,
        cost: Option<&DictateCostRecorder>,
        mut wait_fn: impl FnMut(J) -> (TargetIdentity, FakePending),
        mut inject_fn: impl FnMut(&str, TargetIdentity, &StopToken) -> Result<(), InjectError>,
    ) {
        let waited = Cell::new(target(1));
        let to_work = |pending| {
            let (end_tx, end_rx) = mpsc::channel();
            end_tx
                .send(LiveUtteranceEnd::Finished((pending, None)))
                .unwrap();
            DictateWork::Utterance {
                origin: UtteranceOrigin::Local,
                job: LiveDeliveryJob {
                    target: target(1),
                    updates_rx: mpsc::channel().1,
                    utterance_stop: StopToken::new(),
                    end_rx,
                },
                is_batch: true,
                submit: false,
            }
        };
        feed_worker(rx, &stop, to_work, |work_rx| {
            run_unified_delivery_loop(
                work_rx,
                &stop,
                &SharedSendState::default(),
                cost,
                |pending| {
                    let (target, outcome) = wait_fn(pending);
                    waited.set(target);
                    outcome
                },
                |op, _, _, _| {
                    let LiveOp::Batch(text) = op else {
                        panic!("local batch only types its final text");
                    };
                    inject_fn(text, waited.get(), &stop).map_err(|err| match err {
                        InjectError::Cancelled => InjectDeliveryError::Cancelled { partial: false },
                        InjectError::Failed(reason) => InjectDeliveryError::Failed {
                            reason,
                            partial: false,
                        },
                    })
                },
                |_| {},
            );
        });
    }

    #[test]
    fn fifo_delivery_loop_preserves_order_when_second_finishes_first() {
        let stop = StopToken::new();
        let delivered = Arc::new(Mutex::new(Vec::<String>::new()));
        let delivered_out = delivered.clone();
        let (tx, rx) = mpsc::channel::<(
            thread::JoinHandle<Result<DictationResult, DictationError>>,
            TargetIdentity,
        )>();

        let worker = thread::spawn(move || {
            run_delivery_loop_with(
                rx,
                stop,
                None,
                |(handle, tgt)| (tgt, handle.join().unwrap()),
                |text, tgt, _| {
                    delivered_out
                        .lock()
                        .unwrap()
                        .push(format!("{}:{text}", tgt.top_hwnd.get()));
                    Ok(())
                },
            );
        });

        let h1 = thread::spawn(|| {
            thread::sleep(Duration::from_millis(80));
            Ok(DictationResult {
                text: "first".to_string(),
                audio_ms: 200,
            })
        });
        let h2 = thread::spawn(|| {
            thread::sleep(Duration::from_millis(10));
            Ok(DictationResult {
                text: "second".to_string(),
                audio_ms: 100,
            })
        });
        tx.send((h1, target(1))).unwrap();
        tx.send((h2, target(2))).unwrap();
        drop(tx);
        worker.join().unwrap();

        assert_eq!(
            *delivered.lock().unwrap(),
            vec!["1:first".to_string(), "2:second".to_string()]
        );
    }

    #[test]
    fn fifo_delivery_loop_skips_injector_on_failure_and_empty_text() {
        let stop = StopToken::new();
        let delivered = Arc::new(Mutex::new(Vec::<String>::new()));
        let delivered_out = delivered.clone();
        let (tx, rx) = mpsc::channel::<Result<DictationResult, DictationError>>();

        tx.send(Err(DictationError::Failed("mic lost".to_string())))
            .unwrap();
        tx.send(Ok(DictationResult {
            text: String::new(),
            audio_ms: 0,
        }))
        .unwrap();
        tx.send(Ok(DictationResult {
            text: "valid".to_string(),
            audio_ms: 100,
        }))
        .unwrap();
        drop(tx);

        run_delivery_loop_with(
            rx,
            stop,
            None,
            |res| (target(1), res),
            |text, _, _| {
                delivered_out.lock().unwrap().push(text.to_string());
                Ok(())
            },
        );
        assert_eq!(*delivered.lock().unwrap(), vec!["valid".to_string()]);
    }

    #[test]
    fn fifo_delivery_loop_cancels_mid_wait_within_500ms_and_drops_queued_jobs() {
        let stop = StopToken::new();
        let worker_stop = stop.clone();
        let wait_stop = stop.clone();
        let delivered = Arc::new(Mutex::new(Vec::<String>::new()));
        let delivered_out = delivered.clone();
        let (tx, rx) = mpsc::channel::<&'static str>();

        tx.send("in-flight").unwrap();
        tx.send("queued-next").unwrap();

        let worker = thread::spawn(move || {
            run_delivery_loop_with(
                rx,
                worker_stop,
                None,
                |label| {
                    while !wait_stop.is_stopped() {
                        thread::sleep(Duration::from_millis(10));
                    }
                    let _ = label;
                    (target(1), Err(DictationError::Cancelled))
                },
                |text, _, _| {
                    delivered_out.lock().unwrap().push(text.to_string());
                    Ok(())
                },
            );
        });

        thread::sleep(Duration::from_millis(30));
        let started = Instant::now();
        stop.stop();
        drop(tx);
        worker.join().expect("delivery worker joins cleanly");
        assert!(
            started.elapsed() < Duration::from_millis(500),
            "delivery worker exceeded 500ms shutdown budget"
        );
        assert!(delivered.lock().unwrap().is_empty());
    }

    /// Updates of one utterance after its first burst. The worker previews each burst it applies,
    /// and that preview releases the next one, so bursts never merge and the stream stays open
    /// until the last burst was applied.
    struct Feed {
        bursts: VecDeque<Vec<DictationUpdate>>,
        updates_tx: Option<mpsc::Sender<DictationUpdate>>,
        /// Closes the stream together with the last burst instead of after it was applied.
        close_with_last: bool,
    }

    impl Feed {
        fn advance(&mut self) {
            if let (Some(tx), Some(burst)) = (&self.updates_tx, self.bursts.pop_front()) {
                for update in burst {
                    // The worker may already have given up on this utterance.
                    let _ = tx.send(update);
                }
                if !(self.close_with_last && self.bursts.is_empty()) {
                    return;
                }
            }
            self.updates_tx = None;
        }
    }

    struct LiveScript {
        job: LiveDeliveryJob<DictatePending<FakePending>>,
        feed: Feed,
    }

    /// Fake typing target. Scripted results are used in order; once empty, calls succeed.
    #[derive(Default)]
    struct FakeDelivery {
        /// One per job; the front one belongs to the utterance being delivered.
        feeds: VecDeque<Feed>,
        log: Arc<Mutex<Vec<String>>>,
        previews: Arc<Mutex<Vec<String>>>,
        chunk_results: VecDeque<Result<(), InjectDeliveryError>>,
        enter_results: VecDeque<Result<(), InjectDeliveryError>>,
        trigger_held: Arc<AtomicBool>,
        cost: Option<Arc<DictateCostRecorder>>,
    }

    pub(crate) type FakePending = Result<DictationResult, DictationError>;

    impl FakeDelivery {
        fn run(
            mut self,
            rx: mpsc::Receiver<LiveDeliveryJob<DictatePending<FakePending>>>,
            submit: bool,
            app_stop: StopToken,
        ) {
            let push = |line: String| self.log.lock().unwrap().push(line);
            let to_work = |job| DictateWork::Utterance {
                origin: UtteranceOrigin::Local,
                job,
                is_batch: false,
                submit,
            };
            let deliver = |work_rx| {
                run_unified_delivery_loop(
                    work_rx,
                    &app_stop,
                    &SharedSendState::default(),
                    self.cost.as_deref(),
                    |pending| pending,
                    |op, target, _, utterance_stop| {
                        let id = target.top_hwnd.get();
                        let results = match op {
                            LiveOp::Revise { backspaces, text } => {
                                let back = match backspaces {
                                    0 => String::new(),
                                    n => format!("back {n} "),
                                };
                                push(format!("{id}:{back}type {text:?}"));
                                &mut self.chunk_results
                            }
                            LiveOp::Batch(_) => unreachable!("live dictation only revises"),
                            LiveOp::Enter => {
                                while self.trigger_held.load(Ordering::Acquire) {
                                    thread::sleep(Duration::from_millis(1));
                                }
                                push(format!("{id}:enter"));
                                &mut self.enter_results
                            }
                        };
                        let res = results.pop_front().unwrap_or(Ok(()));
                        if matches!(res, Err(InjectDeliveryError::Cancelled { .. })) {
                            utterance_stop.stop();
                        }
                        res
                    },
                    |event| match event {
                        WorkerUiEvent::Preview(text) => {
                            if !text.is_empty() {
                                self.previews.lock().unwrap().push(text);
                            }
                            if let Some(feed) = self.feeds.front_mut() {
                                feed.advance();
                            }
                        }
                        WorkerUiEvent::UsageWarn(line) => push(line),
                        // Every utterance ends with exactly one of these.
                        WorkerUiEvent::Sent(line) | WorkerUiEvent::Notice(line) => {
                            push(line);
                            self.feeds.pop_front();
                        }
                    },
                )
            };
            feed_worker(rx, &app_stop, to_work, deliver);
        }
    }

    fn done() -> LiveUtteranceEnd<FakePending> {
        LiveUtteranceEnd::Finished(Ok(DictationResult {
            text: "ignored".to_string(),
            audio_ms: 1500,
        }))
    }

    fn failed(reason: &str, partial: bool) -> Result<(), InjectDeliveryError> {
        Err(InjectDeliveryError::Failed {
            reason: reason.to_string(),
            partial,
        })
    }

    fn update(final_delta: &str, interim: &str) -> DictationUpdate {
        DictationUpdate {
            final_delta: final_delta.to_string(),
            interim: interim.to_string(),
            interim_is_source_fallback: false,
            is_final_packet: false,
        }
    }

    fn final_packet(final_delta: &str) -> DictationUpdate {
        DictationUpdate {
            is_final_packet: true,
            ..update(final_delta, "")
        }
    }

    /// An utterance that delivers `bursts` one at a time; its ending is already queued.
    fn live_script(
        id: isize,
        bursts: Vec<Vec<DictationUpdate>>,
        close_with_last: bool,
        end: LiveUtteranceEnd<FakePending>,
    ) -> LiveScript {
        let (updates_tx, updates_rx) = mpsc::channel();
        let mut feed = Feed {
            bursts: bursts.into(),
            updates_tx: Some(updates_tx),
            close_with_last,
        };
        feed.advance();
        let (end_tx, end_rx) = mpsc::channel();
        let end = match end {
            LiveUtteranceEnd::Finished(pending) => LiveUtteranceEnd::Finished((pending, None)),
            LiveUtteranceEnd::EarlyFailed(err) => LiveUtteranceEnd::EarlyFailed(err),
            LiveUtteranceEnd::Cancelled => LiveUtteranceEnd::Cancelled,
        };
        end_tx.send(end).unwrap();
        LiveScript {
            job: LiveDeliveryJob {
                target: target(id),
                updates_rx,
                utterance_stop: StopToken::new(),
                end_rx,
            },
            feed,
        }
    }

    /// An utterance whose words are confirmed one delta at a time.
    fn live_job(id: isize, deltas: &[&str], end: LiveUtteranceEnd<FakePending>) -> LiveScript {
        let bursts = deltas.iter().map(|delta| vec![update(delta, "")]);
        live_script(id, bursts.collect(), false, end)
    }

    fn wait_failed(reason: &str) -> LiveUtteranceEnd<FakePending> {
        LiveUtteranceEnd::Finished(Err(DictationError::Failed(reason.to_string())))
    }

    fn run_live(submit: bool, mut delivery: FakeDelivery, jobs: Vec<LiveScript>) -> Vec<String> {
        let log = delivery.log.clone();
        let (tx, rx) = mpsc::channel();
        for LiveScript { job, feed } in jobs {
            tx.send(job).unwrap();
            delivery.feeds.push_back(feed);
        }
        drop(tx);
        delivery.run(rx, submit, StopToken::new());
        let lines = log.lock().unwrap().clone();
        lines
    }

    const PAUSED_SENT: &str = "[sent 1 chars | 1.5s] (auto-Enter paused for this target after prior partial failure; press Enter manually or restart rtt dictate)";

    #[test]
    fn live_without_submit_types_deltas_in_order_and_never_presses_enter() {
        let log = run_live(
            false,
            FakeDelivery::default(),
            vec![
                live_job(1, &["  ", " Hello", " big ", " world"], done()),
                live_job(1, &[" "], done()),
            ],
        );
        assert_eq!(
            log,
            [
                "1:type \"Hello\"",
                "1:type \" big \"",
                "1:type \" world\"",
                "[sent 16 chars | 1.5s]",
                "[empty]",
            ]
        );
    }

    #[test]
    fn live_b1_second_utterance_waits_behind_first_enter_until_trigger_released() {
        let delivery = FakeDelivery::default();
        let (log, held) = (delivery.log.clone(), delivery.trigger_held.clone());
        held.store(true, Ordering::Release);
        let worker = thread::spawn(move || {
            run_live(
                true,
                delivery,
                vec![live_job(1, &["a"], done()), live_job(1, &["b"], done())],
            )
        });

        thread::sleep(Duration::from_millis(100));
        assert_eq!(*log.lock().unwrap(), ["1:type \"a\""]);
        held.store(false, Ordering::Release);
        assert_eq!(
            worker.join().unwrap(),
            [
                "1:type \"a\"",
                "1:enter",
                "[sent 1 chars | 1.5s]",
                "1:type \"b\"",
                "1:enter",
                "[sent 1 chars | 1.5s]",
            ]
        );
    }

    #[test]
    fn live_b2_chunk_failure_stops_utterance_reports_once_and_continues() {
        let delivery = FakeDelivery {
            chunk_results: VecDeque::from([Ok(()), failed("focus changed", false)]),
            ..FakeDelivery::default()
        };
        let first = live_job(
            1,
            &["a", "b", "never typed"],
            LiveUtteranceEnd::EarlyFailed(None),
        );
        let first_stop = first.job.utterance_stop.clone();
        let log = run_live(false, delivery, vec![first, live_job(2, &["c"], done())]);
        assert!(first_stop.is_stopped());
        assert_eq!(
            log,
            [
                "1:type \"a\"",
                "1:type \"b\"",
                "[error] focus changed (partial text remains in target)",
                "2:type \"c\"",
                "[sent 1 chars | 1.5s]",
            ]
        );
    }

    #[test]
    fn live_b2_leftover_text_pauses_enter_for_that_target_only() {
        let partial_cancel = || FakeDelivery {
            chunk_results: VecDeque::from([Err(InjectDeliveryError::Cancelled { partial: true })]),
            ..FakeDelivery::default()
        };
        let enter_failure = |partial| FakeDelivery {
            enter_results: VecDeque::from([failed("SendInput failed", partial)]),
            ..FakeDelivery::default()
        };
        let no_translation = "Soniox returned no translation for spoken text";
        let cases = [
            (
                partial_cancel(),
                LiveUtteranceEnd::EarlyFailed(None),
                "[error] Dictation stream ended unexpectedly (partial text",
            ),
            (
                partial_cancel(),
                LiveUtteranceEnd::Cancelled,
                "[cancelled] (partial text",
            ),
            (
                enter_failure(false),
                done(),
                "[error] SendInput failed (text",
            ),
            (
                enter_failure(true),
                done(),
                "[error] SendInput failed (Enter may already have been sent) (text",
            ),
            (
                FakeDelivery::default(),
                wait_failed(no_translation),
                "[error] Soniox returned no translation for spoken text (partial text",
            ),
        ];
        for (delivery, end, report) in cases {
            let log = run_live(
                true,
                delivery,
                vec![
                    live_job(1, &["a"], end),
                    live_job(1, &["b"], done()),
                    live_job(1, &["c"], done()),
                    live_job(2, &["d"], done()),
                    live_job(1, &["e"], done()),
                ],
            );
            let report = format!("{report} remains in target; auto-Enter paused for this target)");
            let after_first = log.iter().position(|line| *line == report);
            let after_first = after_first.unwrap_or_else(|| panic!("no {report:?} in {log:?}"));
            assert_eq!(
                log[after_first + 1..],
                [
                    "1:type \"b\"",
                    PAUSED_SENT,
                    "1:type \"c\"",
                    PAUSED_SENT,
                    "2:type \"d\"",
                    "2:enter",
                    "[sent 1 chars | 1.5s]",
                    "1:type \"e\"",
                    PAUSED_SENT,
                ]
            );
        }
    }

    /// Applies one revision the way the worker does and returns what it would send.
    fn revise(tracker: &mut LiveDraftTracker, final_delta: &str, interim: &str) -> (usize, String) {
        let plan = tracker.plan_revision(final_delta, interim, false);
        assert!(plan.backspaces <= tracker.typed_tail.chars().count());
        let sent = (plan.backspaces, plan.append.clone());
        tracker.commit_revision(plan);
        sent
    }

    #[test]
    fn tracker_revises_only_the_changed_unconfirmed_tail() {
        // Each step: (final_delta, interim), (backspaces, typed text), confirmed chars so far.
        type Step<'a> = ((&'a str, &'a str), (usize, &'a str), usize);
        let cases: [&[Step]; 3] = [
            &[
                (("", "안녕"), (0, "안녕"), 0),
                (("", "안녕하세요"), (0, "하세요"), 0),
                // Confirmed exactly as typed: nothing to send, but the words are locked.
                (("안녕하세요", ""), (0, ""), 5),
                (("", " 코드"), (0, " 코드"), 5),
                (("", " 코드를"), (0, "를"), 5),
                (("", " 고드름"), (3, "고드름"), 5),
                (("", ""), (4, ""), 5),
            ],
            &[
                (("", "I red"), (0, "I red"), 0),
                (("I ", "read a"), (1, "ad a"), 2),
                (("read", " the"), (1, "the"), 6),
                (("", ""), (4, ""), 6),
            ],
            // Leading whitespace is dropped only until something is confirmed.
            &[
                (("", "  Hi"), (0, "Hi"), 0),
                ((" ", " Hi"), (0, ""), 0),
                ((" Hi", " there"), (0, " there"), 2),
                ((" there ", ""), (0, " "), 9),
                (("  you", ""), (0, "  you"), 14),
            ],
        ];
        for steps in cases {
            let mut tracker = LiveDraftTracker::default();
            for &((final_delta, interim), (backspaces, text), locked) in steps {
                let sent = revise(&mut tracker, final_delta, interim);
                assert_eq!(
                    sent,
                    (backspaces, text.to_string()),
                    "{final_delta:?} {interim:?}"
                );
                assert_eq!(tracker.locked_final_chars, locked);
            }
        }
    }

    #[test]
    fn tracker_withholds_combining_and_control_characters_until_confirmed() {
        assert_eq!(safe_interim_prefix("aZ~ 가힣あア漢"), "aZ~ 가힣あア漢");
        for unsafe_text in [
            "\u{ff76}\u{ff9e}", // Halfwidth katakana with a voiced sound mark
            "\u{301}",
            "\u{1100}\u{1161}",
            "\u{1f600}",
            "\u{200d}",
            "\t",
            "\u{a0}",
            "\r",
            "\n",
        ] {
            let text = format!("a{unsafe_text}b");
            let mut tracker = LiveDraftTracker::default();
            assert_eq!(revise(&mut tracker, "", &text), (0, "a".to_string()));
            let rest = text[1..].to_string();
            assert_eq!(revise(&mut tracker, &text, ""), (0, rest), "{text:?}");
        }
    }

    #[test]
    fn tracker_withholds_syllables_that_would_join_a_confirmed_leading_jamo() {
        for jamo in ["\u{1100}", "\u{a960}"] {
            let mut tracker = LiveDraftTracker::default();
            assert_eq!(revise(&mut tracker, jamo, "가"), (0, jamo.to_string()));
            assert_eq!(revise(&mut tracker, "", "가나"), (0, String::new()));
            assert_eq!(revise(&mut tracker, "가", "나"), (0, "가나".to_string()));
        }
    }

    #[test]
    fn live_merges_queued_updates_into_one_revision() {
        let bursts = vec![
            vec![update("", "I red")],
            vec![
                update("I ", "read"),
                update("read", " a"),
                update("", " the"),
            ],
        ];
        let job = live_script(1, bursts, false, done());
        assert_eq!(
            run_live(false, FakeDelivery::default(), vec![job]),
            [
                "1:type \"I red\"",
                "1:back 1 type \"ad the\"",
                "1:back 4 type \"\"",
                "[sent 6 chars | 1.5s]",
            ]
        );
    }

    #[test]
    fn live_applies_the_closing_updates_only_after_a_good_result() {
        let closings = [
            (vec![update("one", " t"), update(" two", "")], true),
            (vec![update("one", " t"), final_packet(" two")], false),
        ];
        for (closing, close_with_last) in closings {
            let job = |end| {
                let bursts = vec![vec![update("", "on it")], closing.clone()];
                live_script(1, bursts, close_with_last, end)
            };
            assert_eq!(
                run_live(false, FakeDelivery::default(), vec![job(done())]),
                [
                    "1:type \"on it\"",
                    "1:back 3 type \"e two\"",
                    "[sent 7 chars | 1.5s]",
                ]
            );
            for (end, report) in [
                (wait_failed("mic lost"), "[error] mic lost"),
                (
                    LiveUtteranceEnd::EarlyFailed(Some("closed".into())),
                    "[error] closed",
                ),
                (LiveUtteranceEnd::Cancelled, "[cancelled]"),
            ] {
                let log = run_live(false, FakeDelivery::default(), vec![job(end)]);
                let report = format!("{report} (partial text remains in target)");
                assert_eq!(log, ["1:type \"on it\"", report.as_str()]);
            }
        }
    }

    /// An utterance whose unconfirmed text turned out to be noise.
    fn noise_job(end: LiveUtteranceEnd<FakePending>) -> LiveScript {
        let bursts = vec![vec![update("", "음")], vec![final_packet("")]];
        live_script(1, bursts, false, end)
    }

    #[test]
    fn live_unconfirmed_text_left_by_a_failed_result_pauses_enter() {
        let jobs = vec![
            noise_job(wait_failed("Microphone frames were dropped during capture")),
            // A clean empty utterance must not lift the pause.
            noise_job(done()),
            live_job(1, &["a"], done()),
        ];
        assert_eq!(
            run_live(true, FakeDelivery::default(), jobs),
            [
                "1:type \"음\"",
                "[error] Microphone frames were dropped during capture (partial text remains in target; auto-Enter paused for this target)",
                "1:type \"음\"",
                "1:back 1 type \"\"",
                "[empty]",
                "1:type \"a\"",
                PAUSED_SENT,
            ]
        );
    }

    #[test]
    fn live_clean_empty_utterance_erases_its_text_and_keeps_enter_active() {
        let jobs = vec![noise_job(done()), live_job(1, &["a"], done())];
        assert_eq!(
            run_live(true, FakeDelivery::default(), jobs),
            [
                "1:type \"음\"",
                "1:back 1 type \"\"",
                "[empty]",
                "1:type \"a\"",
                "1:enter",
                "[sent 1 chars | 1.5s]",
            ]
        );
    }

    #[test]
    fn live_failed_closing_revision_pauses_enter_only_if_something_was_typed() {
        let cancelled = || Err(InjectDeliveryError::Cancelled { partial: false });
        for (error, report) in [
            (failed("focus changed", false), "[error] focus changed"),
            (cancelled(), "[cancelled]"),
        ] {
            let nothing_typed = FakeDelivery {
                chunk_results: VecDeque::from([error.clone()]),
                ..FakeDelivery::default()
            };
            let jobs = vec![
                live_script(1, vec![vec![final_packet("hi")]], false, done()),
                live_job(1, &["a"], done()),
            ];
            assert_eq!(
                run_live(true, nothing_typed, jobs),
                [
                    "1:type \"hi\"",
                    report,
                    "1:type \"a\"",
                    "1:enter",
                    "[sent 1 chars | 1.5s]",
                ]
            );

            let interim_typed = FakeDelivery {
                chunk_results: VecDeque::from([Ok(()), error]),
                ..FakeDelivery::default()
            };
            let bursts = vec![vec![update("", "ho")], vec![final_packet("hi")]];
            let jobs = vec![
                live_script(1, bursts, false, done()),
                live_job(1, &["a"], done()),
            ];
            let report = format!(
                "{report} (partial text remains in target; auto-Enter paused for this target)"
            );
            assert_eq!(
                run_live(true, interim_typed, jobs),
                [
                    "1:type \"ho\"",
                    "1:back 1 type \"i\"",
                    report.as_str(),
                    "1:type \"a\"",
                    PAUSED_SENT,
                ]
            );
        }
    }

    #[test]
    fn live_source_language_fallback_is_previewed_but_never_typed() {
        let source = DictationUpdate {
            interim_is_source_fallback: true,
            ..update("", "안녕")
        };
        let bursts = vec![
            vec![source],
            vec![update("", "Hel")],
            vec![final_packet("Hello")],
        ];
        let delivery = FakeDelivery::default();
        let previews = delivery.previews.clone();
        assert_eq!(
            run_live(false, delivery, vec![live_script(1, bursts, false, done())]),
            ["1:type \"Hel\"", "1:type \"lo\"", "[sent 5 chars | 1.5s]",]
        );
        assert_eq!(*previews.lock().unwrap(), ["안녕", "Hel"]);
    }

    #[test]
    fn live_app_stop_exits_within_500ms_while_speaking_or_awaiting_the_end() {
        for still_speaking in [true, false] {
            let delivery = FakeDelivery::default();
            let log = delivery.log.clone();
            let app_stop = StopToken::new();
            let (tx, rx) = mpsc::channel();
            let (updates_tx, updates_rx) = mpsc::channel();
            let (_end_tx, end_rx) = mpsc::channel();
            tx.send(LiveDeliveryJob {
                target: target(1),
                updates_rx,
                utterance_stop: StopToken::new(),
                end_rx,
            })
            .unwrap();
            tx.send(live_job(1, &["queued"], done()).job).unwrap();
            let _open_updates = still_speaking.then_some(updates_tx);

            let worker_stop = app_stop.clone();
            let worker = thread::spawn(move || delivery.run(rx, true, worker_stop));
            thread::sleep(Duration::from_millis(50));
            assert!(!worker.is_finished());
            let started = Instant::now();
            app_stop.stop();
            worker.join().unwrap();
            assert!(started.elapsed() < Duration::from_millis(500));
            assert!(log.lock().unwrap().is_empty());
        }
    }

    #[test]
    fn preview_tail_keeps_the_end_within_width_on_char_boundaries() {
        assert_eq!(preview_tail("short\n", 10), "short");
        assert_eq!(preview_tail("one two three", 5), "three");
        // Each of these characters is two columns wide.
        assert_eq!(
            preview_tail("\u{d55c}\u{ae00}\u{c790}", 5),
            "\u{ae00}\u{c790}"
        );
        assert_eq!(preview_tail("abc", 0), "");
    }

    /// Offline stand-in for a recording whose transcript the test supplies.
    pub(crate) struct FakeCapture {
        conn_stop: StopToken,
        utterance_stop: StopToken,
        result_rx: mpsc::Receiver<FakePending>,
    }

    impl RemoteCapture for FakeCapture {
        type Pending = Self;

        fn cancel_token(&self) -> StopToken {
            self.utterance_stop.clone()
        }

        fn has_early_failure(&self) -> bool {
            self.utterance_stop.is_stopped()
        }

        fn finish(self) -> Self {
            self
        }

        fn abort(self) -> Option<String> {
            self.utterance_stop.stop();
            None
        }
    }

    /// Like the STT worker, returns `Cancelled` as soon as either token stops.
    fn wait_fake(pending: FakeCapture) -> FakePending {
        loop {
            if pending.conn_stop.is_stopped() || pending.utterance_stop.is_stopped() {
                return Err(DictationError::Cancelled);
            }
            if let Ok(result) = pending.result_rx.recv_timeout(Duration::from_millis(1)) {
                return result;
            }
        }
    }

    /// The test's end of one utterance.
    pub(crate) struct Speech {
        audio_rx: mpsc::Receiver<SttAudioFrame>,
        updates_tx: mpsc::Sender<DictationUpdate>,
        result_tx: mpsc::Sender<FakePending>,
    }

    impl Speech {
        /// A recording and the test's end of it. `stop` ends the recording's whole source.
        fn start(
            audio_rx: mpsc::Receiver<SttAudioFrame>,
            stop: StopToken,
        ) -> (Self, FakeCapture, mpsc::Receiver<DictationUpdate>) {
            let (updates_tx, updates_rx) = mpsc::channel();
            let (result_tx, result_rx) = mpsc::channel();
            let speech = Self {
                audio_rx,
                updates_tx,
                result_tx,
            };
            let capture = FakeCapture {
                conn_stop: stop,
                utterance_stop: StopToken::new(),
                result_rx,
            };
            (speech, capture, updates_rx)
        }

        pub(crate) fn finish(&self, text: &str) {
            let text = text.to_string();
            let result = DictationResult {
                text,
                audio_ms: 1500,
            };
            self.result_tx.send(Ok(result)).unwrap();
        }
    }

    type StartFake = Box<
        dyn FnMut(
            mpsc::Receiver<SttAudioFrame>,
            StopToken,
        ) -> Result<RemoteStart<FakeCapture>, String>,
    >;

    /// Phone controls and delivery worker joined as in `DictateControl`, with a fake phone, STT and
    /// typing target. `log` holds phone messages as `<conn_gen>> ...` and typed input.
    struct Remote {
        control: Option<RemoteControl<FakeCapture, StartFake>>,
        speech_rx: mpsc::Receiver<Speech>,
        worker: Option<thread::JoinHandle<()>>,
        log: Arc<Mutex<Vec<String>>>,
        /// `[...]` lines shown on the PC.
        pc_lines: Arc<Mutex<Vec<String>>>,
        modifiers_held: Arc<AtomicBool>,
    }

    fn phone_line(msg: RemoteServerMsg) -> String {
        match msg {
            RemoteServerMsg::Ready { .. } => unreachable!("sent by the bridge"),
            RemoteServerMsg::State { state, uid } => format!("{state} {uid}"),
            RemoteServerMsg::Draft {
                uid,
                final_text,
                interim,
            } => format!("draft {uid} {final_text:?} {interim:?}"),
            RemoteServerMsg::Done {
                uid,
                chars,
                can_send,
                ..
            } => format!("done {uid} chars={chars} can_send={can_send}"),
            RemoteServerMsg::SentEnter { uid } => format!("sent_enter {uid}"),
            RemoteServerMsg::Notice { uid, level, msg } => format!("{level} {uid} {msg}"),
        }
    }

    impl Remote {
        /// Results are used in order; once empty, input succeeds.
        fn new(
            live: bool,
            submit: bool,
            text_results: Vec<Result<(), InjectDeliveryError>>,
            enter_results: Vec<Result<(), InjectDeliveryError>>,
        ) -> Self {
            Self::with_cost(live, submit, text_results, enter_results, None)
        }

        fn with_cost(
            live: bool,
            submit: bool,
            text_results: Vec<Result<(), InjectDeliveryError>>,
            enter_results: Vec<Result<(), InjectDeliveryError>>,
            cost: Option<Arc<DictateCostRecorder>>,
        ) -> Self {
            let (cmd_tx, cmd_rx) = mpsc::channel();
            let (speech_tx, speech_rx) = mpsc::channel();
            let start_fn: StartFake = Box::new(move |audio_rx, conn_stop| {
                let (speech, capture, updates_rx) = Speech::start(audio_rx, conn_stop);
                speech_tx.send(speech).unwrap();
                Ok(RemoteStart {
                    target: target(1),
                    capture,
                    updates_rx: live.then_some(updates_rx),
                    submit,
                })
            });
            let state = SharedSendState::default();
            let log = Arc::<Mutex<Vec<String>>>::default();
            let pc_lines = Arc::<Mutex<Vec<String>>>::default();
            let modifiers_held = Arc::<AtomicBool>::default();

            let shown = pc_lines.clone();
            let (worker_state, input_log) = (state.clone(), log.clone());
            let held = modifiers_held.clone();
            let (mut texts, mut enters) =
                (VecDeque::from(text_results), VecDeque::from(enter_results));
            let inject_fn = move |op: LiveOp<'_>,
                                  _: TargetIdentity,
                                  conn_stop: &StopToken,
                                  utterance_stop: &StopToken| {
                let (line, results) = match op {
                    LiveOp::Revise { backspaces, text } => {
                        (format!("back {backspaces} type {text:?}"), &mut texts)
                    }
                    LiveOp::Batch(_) => unreachable!("only local batch uses this"),
                    LiveOp::Enter => ("ENTER".to_string(), &mut enters),
                };
                loop {
                    if conn_stop.is_stopped() || utterance_stop.is_stopped() {
                        return Err(InjectDeliveryError::Cancelled { partial: false });
                    }
                    if !held.load(Ordering::Acquire) {
                        break;
                    }
                    thread::sleep(Duration::from_millis(1));
                }
                input_log.lock().unwrap().push(line);
                results.pop_front().unwrap_or(Ok(()))
            };
            let worker = thread::spawn(move || {
                run_unified_delivery_loop(
                    cmd_rx,
                    &StopToken::new(),
                    &worker_state,
                    cost.as_deref(),
                    wait_fake,
                    inject_fn,
                    |event| match event {
                        WorkerUiEvent::Preview(_) => {}
                        WorkerUiEvent::Sent(line)
                        | WorkerUiEvent::Notice(line)
                        | WorkerUiEvent::UsageWarn(line) => shown.lock().unwrap().push(line),
                    },
                );
            });
            let control = RemoteControl {
                state,
                cmd_tx,
                // Start notices are not checked here, so nothing receives them.
                ui_tx: mpsc::channel().0,
                start_fn,
                conn: None,
                active: None,
                last_stopped: None,
            };
            Self {
                control: Some(control),
                speech_rx,
                worker: Some(worker),
                log,
                pc_lines,
                modifiers_held,
            }
        }

        /// Replaces the phone the way the bridge does: the old connection stops first.
        fn connect(&mut self, conn_gen: u64) {
            let control = self.control.as_mut().unwrap();
            if let Some(old) = &control.conn {
                old.stop.stop();
            }
            let stop = StopToken::new();
            let (log, send_stop) = (self.log.clone(), stop.clone());
            control.set_connection(Some(RemoteConn {
                conn_gen,
                stop,
                send: Arc::new(move |msg| {
                    // Like `RemoteSender`, drops messages for an ended connection.
                    if !send_stop.is_stopped() {
                        let line = format!("{conn_gen}> {}", phone_line(msg));
                        log.lock().unwrap().push(line);
                    }
                }),
            }));
        }

        fn msg(&mut self, conn_gen: u64, msg: RemoteClientMsg) {
            let control = self.control.as_mut().unwrap();
            control.check_early_failure();
            control.handle(RemoteEvent::Message { conn_gen, msg });
        }

        fn start(&mut self, conn_gen: u64, uid: u64) -> Speech {
            self.msg(conn_gen, RemoteClientMsg::Start { uid });
            self.expect(&format!("{conn_gen}> listening {uid}"));
            self.speech_rx.try_recv().expect("utterance started")
        }

        /// Speaks one complete utterance and returns its `done` line without the `uid`.
        fn speak(&mut self, conn_gen: u64, uid: u64, text: &str) -> String {
            let speech = self.start(conn_gen, uid);
            // Batch dictation has no receiver for updates.
            let _ = speech.updates_tx.send(final_packet(text));
            self.msg(conn_gen, RemoteClientMsg::Stop { uid });
            speech.finish(text);
            let done = self.expect(&format!("{conn_gen}> done {uid} "));
            self.expect(&format!("{conn_gen}> idle {uid}"));
            done
        }

        /// Waits for a log line starting with `prefix` and returns the rest of it.
        fn expect(&self, prefix: &str) -> String {
            let deadline = Instant::now() + Duration::from_secs(5);
            loop {
                let log = self.log.lock().unwrap().clone();
                if let Some(rest) = log.iter().find_map(|line| line.strip_prefix(prefix)) {
                    return rest.to_string();
                }
                assert!(Instant::now() < deadline, "no {prefix:?} in {log:#?}");
                thread::sleep(Duration::from_millis(1));
            }
        }

        fn enters(&self) -> usize {
            let log = self.log.lock().unwrap();
            log.iter().filter(|line| *line == "ENTER").count()
        }

        /// Shuts down cleanly and returns the whole log.
        fn close(mut self) -> Vec<String> {
            drop(self.control.take());
            self.worker.take().unwrap().join().unwrap();
            let log = self.log.lock().unwrap().clone();
            log
        }
    }

    const NOTHING_TO_SEND: &str = "Nothing ready to send; press Enter on the PC";

    #[test]
    fn remote_late_done_never_revives_enter_for_an_older_utterance() {
        let mut remote = Remote::new(false, false, vec![], vec![]);
        remote.connect(1);
        let first = remote.start(1, 1);
        remote.msg(1, RemoteClientMsg::Stop { uid: 1 });
        // Refused at once, although the worker is still waiting for the first result.
        remote.msg(1, RemoteClientMsg::SendEnter { uid: 1 });
        remote.expect(&format!("1> error 1 {NOTHING_TO_SEND}"));

        let _second = remote.start(1, 2);
        remote.msg(1, RemoteClientMsg::Start { uid: 3 });
        remote.expect("1> error 3 Already recording");
        first.finish("one");
        assert_eq!(remote.expect("1> done 1 "), "chars=3 can_send=false");
        remote.msg(1, RemoteClientMsg::Cancel { uid: 2 });
        remote.expect("1> info 2 [cancelled]");
        remote.expect("1> idle 2");
        remote.log.lock().unwrap().clear();
        remote.msg(1, RemoteClientMsg::SendEnter { uid: 1 });
        remote.expect(&format!("1> error 1 {NOTHING_TO_SEND}"));

        // The next complete utterance can be sent exactly once.
        assert_eq!(remote.speak(1, 4, "four"), "chars=4 can_send=true");
        remote.msg(1, RemoteClientMsg::SendEnter { uid: 4 });
        remote.msg(1, RemoteClientMsg::SendEnter { uid: 4 });
        remote.expect("1> sent_enter 4");
        remote.expect(&format!("1> error 4 {NOTHING_TO_SEND}"));
        let log = remote.close();
        assert_eq!(log.iter().filter(|line| *line == "ENTER").count(), 1);
    }

    #[test]
    fn remote_live_partial_text_blocks_manual_enter_for_that_target() {
        // Cancelled while speaking, or with the phone's Cancel button while finalizing.
        for finalizing in [false, true] {
            let mut remote = Remote::new(true, false, vec![], vec![]);
            remote.connect(1);
            let first = remote.start(1, 1);
            first.updates_tx.send(update("", "half")).unwrap();
            remote.expect("1> draft 1 \"\" \"half\"");
            if finalizing {
                remote.msg(1, RemoteClientMsg::Stop { uid: 1 });
                remote.expect("1> finalizing 1");
            }
            remote.msg(1, RemoteClientMsg::Cancel { uid: 1 });
            remote.expect("1> info 1 [cancelled] (text remains in target");

            assert_eq!(remote.speak(1, 2, "clean"), "chars=5 can_send=false");
            remote.msg(1, RemoteClientMsg::SendEnter { uid: 2 });
            remote.expect(&format!("1> error 2 {NOTHING_TO_SEND}"));
            assert!(!remote.close().contains(&"ENTER".to_string()));
        }
    }

    #[test]
    fn remote_batch_partial_failure_blocks_automatic_and_manual_enter() {
        for submit in [false, true] {
            let results = vec![failed("focus changed", true)];
            let mut remote = Remote::new(false, submit, results, vec![]);
            remote.connect(1);
            let first = remote.start(1, 1);
            remote.msg(1, RemoteClientMsg::Stop { uid: 1 });
            first.finish("long text");
            remote.expect("1> error 1 focus changed (text remains in target");

            assert_eq!(remote.speak(1, 2, "clean"), "chars=5 can_send=false");
            remote.msg(1, RemoteClientMsg::SendEnter { uid: 2 });
            remote.expect(&format!("1> error 2 {NOTHING_TO_SEND}"));
            assert_eq!(
                remote
                    .close()
                    .iter()
                    .filter(|line| *line == "ENTER")
                    .count(),
                0
            );
        }
    }

    #[test]
    fn remote_submit_presses_enter_itself_and_skips_empty_utterances() {
        let mut remote = Remote::new(false, true, vec![], vec![]);
        remote.connect(1);
        assert_eq!(remote.speak(1, 1, ""), "chars=0 can_send=false");
        remote.expect("1> info 1 [empty]");
        assert_eq!(remote.enters(), 0);
        assert_eq!(remote.speak(1, 2, "go"), "chars=2 can_send=false");
        assert_eq!(remote.enters(), 1);
        remote.close();
    }

    #[test]
    fn remote_pending_enter_refuses_a_new_start_and_dies_with_its_connection() {
        let mut remote = Remote::new(false, false, vec![], vec![failed("SendInput failed", true)]);
        remote.connect(1);
        assert_eq!(remote.speak(1, 1, "one"), "chars=3 can_send=true");
        remote.modifiers_held.store(true, Ordering::Release);
        remote.msg(1, RemoteClientMsg::SendEnter { uid: 1 });
        remote.msg(1, RemoteClientMsg::Start { uid: 2 });
        remote.expect("1> error 2 Sending Enter; wait a moment");

        remote.connect(2);
        let state = remote.control.as_ref().unwrap().state.clone();
        while lock_state(&state).enter_pending {
            thread::sleep(Duration::from_millis(1));
        }
        remote.modifiers_held.store(false, Ordering::Release);
        assert_eq!(remote.enters(), 0);

        // An Enter that may have been pressed is never repeated.
        assert_eq!(remote.speak(2, 1, "two"), "chars=3 can_send=true");
        remote.msg(2, RemoteClientMsg::SendEnter { uid: 1 });
        remote.expect("2> error 1 SendInput failed (Enter may already have been sent)");
        remote.log.lock().unwrap().clear();
        remote.msg(2, RemoteClientMsg::SendEnter { uid: 1 });
        remote.expect(&format!("2> error 1 {NOTHING_TO_SEND}"));
        assert_eq!(remote.speak(2, 2, "three"), "chars=5 can_send=false");
        assert_eq!(remote.enters(), 0);
        remote.close();
    }

    #[test]
    fn remote_reconnect_while_finalizing_invalidates_the_old_connection() {
        let mut remote = Remote::new(true, false, vec![], vec![]);
        remote.connect(1);
        let old = remote.start(1, 1);
        old.updates_tx.send(final_packet("old")).unwrap();
        remote.msg(1, RemoteClientMsg::Stop { uid: 1 });
        remote.connect(2);
        // The worker may already have abandoned this utterance and dropped the receiver.
        let _ = old.result_tx.send(Ok(DictationResult {
            text: "old".to_string(),
            audio_ms: 1500,
        }));

        let new = remote.start(2, 1);
        // Late events of the replaced connection name the same `uid`.
        remote.msg(1, RemoteClientMsg::Stop { uid: 1 });
        remote.msg(1, RemoteClientMsg::SendEnter { uid: 1 });
        let control = remote.control.as_mut().unwrap();
        control.handle(RemoteEvent::Disconnected { conn_gen: 1 });
        assert!(control.active.is_some());
        new.updates_tx.send(final_packet("new")).unwrap();
        remote.msg(2, RemoteClientMsg::Stop { uid: 1 });
        new.finish("new");
        assert_eq!(remote.expect("2> done 1 "), "chars=3 can_send=true");
        remote.expect("2> idle 1");
        assert_eq!(
            remote.close(),
            [
                "1> listening 1",
                "1> finalizing 1",
                "2> listening 1",
                "2> finalizing 1",
                "back 0 type \"new\"",
                "2> draft 1 \"new\" \"\"",
                "2> done 1 chars=3 can_send=true",
                "2> idle 1",
            ]
        );
    }

    #[test]
    fn remote_stop_after_the_worker_gave_up_does_not_block_later_enters() {
        let results = vec![failed("focus changed", false)];
        let mut remote = Remote::new(true, false, results, vec![]);
        remote.connect(1);
        let speech = remote.start(1, 1);
        speech.updates_tx.send(update("", "hi")).unwrap();
        remote.expect("1> error 1 focus changed");
        remote.expect("1> idle 1");
        // Arrives before the control loop noticed the failure.
        let control = remote.control.as_mut().unwrap();
        let msg = RemoteClientMsg::Stop { uid: 1 };
        control.handle(RemoteEvent::Message { conn_gen: 1, msg });
        assert_eq!(remote.speak(1, 2, "ok"), "chars=2 can_send=true");
        assert!(!remote.close().contains(&"1> finalizing 1".to_string()));
    }

    #[test]
    fn remote_draft_shows_only_what_was_typed_on_the_pc() {
        for succeeds in [true, false] {
            let mut remote = Remote::new(true, false, vec![], vec![]);
            remote.connect(1);
            let speech = remote.start(1, 1);
            let source = DictationUpdate {
                interim_is_source_fallback: true,
                ..update("", "source words")
            };
            speech.updates_tx.send(source).unwrap();
            remote.expect("1> draft 1 \"\" \"\"");
            speech.updates_tx.send(update("", "Hel")).unwrap();
            remote.expect("1> draft 1 \"\" \"Hel\"");
            speech.updates_tx.send(final_packet("Hello")).unwrap();
            remote.msg(1, RemoteClientMsg::Stop { uid: 1 });
            remote.expect("1> finalizing 1");
            if succeeds {
                speech.finish("Hello");
            } else {
                let error = DictationError::Failed("connection lost".to_string());
                speech.result_tx.send(Err(error)).unwrap();
            }
            remote.expect("1> idle 1");
            let log = remote.close();
            let tail: Vec<&str> = log[4..].iter().map(String::as_str).collect();
            if succeeds {
                assert_eq!(
                    tail,
                    [
                        "1> finalizing 1",
                        "back 0 type \"lo\"",
                        "1> draft 1 \"Hello\" \"\"",
                        "1> done 1 chars=5 can_send=true",
                        "1> idle 1",
                    ]
                );
            } else {
                assert_eq!(
                    tail,
                    [
                        "1> finalizing 1",
                        "1> error 1 connection lost (text remains in target; Enter paused for this target)",
                        "1> idle 1",
                    ]
                );
            }
        }
    }

    #[test]
    fn remote_audio_ends_with_a_padded_tail_and_fails_when_backlogged() {
        let mut remote = Remote::new(false, false, vec![], vec![]);
        remote.connect(1);
        let pcm = |samples: usize| RemoteEvent::Pcm {
            conn_gen: 1,
            pcm: [0x00, 0x40].repeat(samples),
        };
        let speech = remote.start(1, 1);
        remote.control.as_mut().unwrap().handle(pcm(321));
        remote.msg(1, RemoteClientMsg::Stop { uid: 1 });
        let frames: Vec<SttAudioFrame> = speech.audio_rx.iter().collect();
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[1].samples_16k[..2], [0.5, 0.0]);
        speech.finish("ok");
        assert_eq!(remote.expect("1> done 1 "), "chars=2 can_send=true");

        let speech = remote.start(1, 2);
        remote
            .control
            .as_mut()
            .unwrap()
            .handle(pcm(320 * (REMOTE_AUDIO_FRAMES + 1)));
        remote.expect("1> error 2 Remote audio backlog exceeded");
        remote.expect("1> idle 2");
        drop(speech);
        // A stop that was already on its way changes nothing.
        remote.msg(1, RemoteClientMsg::Stop { uid: 2 });
        assert_eq!(remote.speak(1, 3, "ok"), "chars=2 can_send=true");
        remote.close();
    }

    #[test]
    fn final_tail_keeps_the_newest_confirmed_characters() {
        let mut tracker = LiveDraftTracker::default();
        revise(&mut tracker, &"\u{ac00}".repeat(150), "");
        revise(&mut tracker, &"b".repeat(150), "");
        let expected = format!("{}{}", "\u{ac00}".repeat(50), "b".repeat(150));
        assert_eq!(tracker.final_tail, expected);
        assert_eq!(tracker.locked_final_chars, 300);
    }

    #[test]
    fn qr_is_drawn_only_when_the_terminal_shows_all_of_it() {
        let url = format!(
            "{REMOTE_WEB_URL}#c=tc{}&t={}",
            "a".repeat(80),
            "b".repeat(22)
        );
        let side = QrCode::new(&url).unwrap().width() + 8;
        let (cols, rows) = (side as u16, side.div_ceil(2) as u16);
        let qr = render_qr(&url, (cols, rows)).expect("fits exactly");
        let lines: Vec<&str> = qr.lines().collect();
        assert_eq!(lines.len(), usize::from(rows));
        assert!(lines.iter().all(|line| line.chars().count() == side));
        // Quiet zone: two blank rows and four blank columns around the finder pattern.
        assert!(lines[..2].iter().all(|line| line.trim().is_empty()));
        assert!(lines[2].starts_with("    \u{2588}\u{2580}"));
        assert_eq!(render_qr(&url, (cols - 1, rows)), None);
        assert_eq!(render_qr(&url, (cols, rows - 1)), None);
    }

    #[test]
    fn remote_cancel_during_auto_enter_and_zero_edit_finalizing_blocks_submit() {
        // B1: Cancel while auto-Enter waits for modifiers cancels Enter and marks target dirty.
        let mut submit_remote = Remote::new(true, true, vec![], vec![]);
        submit_remote.connect(1);
        let speech = submit_remote.start(1, 1);
        speech
            .updates_tx
            .send(DictationUpdate {
                final_delta: String::new(),
                interim: "deploy".to_string(),
                interim_is_source_fallback: false,
                is_final_packet: false,
            })
            .unwrap();
        submit_remote.expect("back 0 type \"deploy\"");
        submit_remote.modifiers_held.store(true, Ordering::Release);
        speech
            .updates_tx
            .send(DictationUpdate {
                final_delta: "deploy".to_string(),
                interim: String::new(),
                interim_is_source_fallback: false,
                is_final_packet: true,
            })
            .unwrap();
        submit_remote.msg(1, RemoteClientMsg::Stop { uid: 1 });
        submit_remote.expect("1> finalizing 1");
        speech.finish("deploy");
        // Closing revision needs 0 keys and emits the final draft right before entering auto-Enter.
        submit_remote.expect("1> draft 1 \"deploy\" \"\"");
        submit_remote.msg(1, RemoteClientMsg::Cancel { uid: 1 });
        submit_remote
            .expect("1> info 1 [cancelled] (text remains in target; Enter paused for this target)");
        submit_remote.expect("1> idle 1");
        submit_remote.modifiers_held.store(false, Ordering::Release);
        assert_eq!(submit_remote.speak(1, 2, "ok"), "chars=2 can_send=false");
        let log = submit_remote.close();
        assert!(!log.iter().any(|entry| entry == "ENTER"));

        // B2: Cancel during finalizing when closing revision needs 0 keys must still cancel and
        // mark target dirty; Cancel after Done must also revoke sendable so SendEnter is rejected.
        let mut remote = Remote::new(true, false, vec![], vec![]);
        remote.connect(1);
        let speech = remote.start(1, 1);
        speech
            .updates_tx
            .send(DictationUpdate {
                final_delta: String::new(),
                interim: "hi".to_string(),
                interim_is_source_fallback: false,
                is_final_packet: false,
            })
            .unwrap();
        remote.expect("back 0 type \"hi\"");
        speech
            .updates_tx
            .send(DictationUpdate {
                final_delta: "hi".to_string(),
                interim: String::new(),
                interim_is_source_fallback: false,
                is_final_packet: true,
            })
            .unwrap();
        remote.msg(1, RemoteClientMsg::Stop { uid: 1 });
        remote.expect("1> finalizing 1");
        remote.msg(1, RemoteClientMsg::Cancel { uid: 1 });
        // The worker may already have noticed Cancel and dropped the receiver; either path cancels.
        let _ = speech.result_tx.send(Ok(DictationResult {
            text: "hi".to_string(),
            audio_ms: 1500,
        }));
        remote
            .expect("1> info 1 [cancelled] (text remains in target; Enter paused for this target)");
        remote.expect("1> idle 1");
        remote.msg(1, RemoteClientMsg::SendEnter { uid: 1 });
        remote.expect("1> error 1 Nothing ready to send");
        let log = remote.close();
        assert!(!log.iter().any(|entry| entry.starts_with("1> done 1")));
        assert!(!log.iter().any(|entry| entry == "ENTER"));

        // Cancel arriving right after Done revokes sendable on PC too.
        let mut late = Remote::new(false, false, vec![], vec![]);
        late.connect(1);
        assert_eq!(late.speak(1, 1, "ok"), "chars=2 can_send=true");
        late.msg(1, RemoteClientMsg::Cancel { uid: 1 });
        late.msg(1, RemoteClientMsg::SendEnter { uid: 1 });
        late.expect("1> error 1 Nothing ready to send");
        let log = late.close();
        assert!(!log.iter().any(|entry| entry == "ENTER"));
    }

    // Local and remote together

    /// Fake microphone, phone audio, focused window and keyboard of a [`DictateControl`].
    pub(crate) struct World {
        /// Window that has the focus.
        pub(crate) foreground: Cell<isize>,
        /// `<source> live=<bool> to=<code>` of every started utterance.
        pub(crate) started: RefCell<Vec<String>>,
        speeches: RefCell<VecDeque<Speech>>,
        /// Input that reached a window, as `<window>:...`.
        pub(crate) input: Arc<Mutex<Vec<String>>>,
        /// Results of the next inputs; once empty, input succeeds.
        input_results: Arc<Mutex<VecDeque<Result<(), InjectDeliveryError>>>>,
        pub(crate) trigger_held: Arc<AtomicBool>,
        app_stop: StopToken,
    }

    impl World {
        /// The oldest started utterance that no test took yet.
        pub(crate) fn speech(&self) -> Speech {
            let speech = self.speeches.borrow_mut().pop_front();
            speech.expect("utterance started")
        }
    }

    impl DictateHost for Rc<World> {
        type Capture = FakeCapture;

        fn capture_target(&self) -> Result<TargetIdentity, String> {
            Ok(target(self.foreground.get()))
        }

        fn start(
            &self,
            audio: UtteranceAudio,
            options: DictationOptions,
            live: bool,
        ) -> StartedCapture<FakeCapture> {
            let (source, audio_rx, stop) = match audio {
                UtteranceAudio::Microphone => ("pc", mpsc::channel().1, self.app_stop.clone()),
                UtteranceAudio::Phone(audio_rx, stop) => ("phone", audio_rx, stop),
            };
            let to = options.translate_to.unwrap_or("off");
            let started = format!("{source} live={live} to={to}");
            self.started.borrow_mut().push(started);
            let (speech, capture, updates_rx) = Speech::start(audio_rx, stop);
            self.speeches.borrow_mut().push_back(speech);
            Ok((capture, live.then_some(updates_rx)))
        }
    }

    /// Real controls and delivery worker over a fake [`World`] whose window 1 has the focus.
    pub(crate) fn spawn_control(
        active: DictatePrefs,
        app_stop: &StopToken,
        cost: Option<Arc<DictateCostRecorder>>,
    ) -> (Rc<World>, DictateControl<Rc<World>>, DeliveryWorker) {
        let world = Rc::new(World {
            foreground: Cell::new(1),
            started: RefCell::default(),
            speeches: RefCell::default(),
            input: Arc::default(),
            input_results: Arc::default(),
            trigger_held: Arc::default(),
            app_stop: app_stop.clone(),
        });
        let (input, results) = (world.input.clone(), world.input_results.clone());
        let held = world.trigger_held.clone();
        let inject_fn = move |op: LiveOp<'_>,
                              target: TargetIdentity,
                              primary_stop: &StopToken,
                              secondary_stop: &StopToken| {
            let id = target.top_hwnd.get();
            let (line, waits) = match op {
                LiveOp::Revise { backspaces, text } => {
                    (format!("{id}:back {backspaces} type {text:?}"), false)
                }
                LiveOp::Batch(text) => (format!("{id}:batch {text:?}"), true),
                LiveOp::Enter => (format!("{id}:enter"), true),
            };
            while waits && held.load(Ordering::Acquire) {
                if primary_stop.is_stopped() || secondary_stop.is_stopped() {
                    return Err(InjectDeliveryError::Cancelled { partial: false });
                }
                thread::sleep(Duration::from_millis(1));
            }
            input.lock().unwrap().push(line);
            results.lock().unwrap().pop_front().unwrap_or(Ok(()))
        };
        let options = DictationOptions::default();
        let (control, worker) = DictateControl::spawn(
            Rc::clone(&world),
            options,
            active,
            app_stop,
            cost,
            wait_fake,
            inject_fn,
        )
        .expect("delivery worker");
        (world, control, worker)
    }

    /// A phone connection that logs what it receives as `<conn_gen>> ...`.
    pub(crate) fn fake_phone(
        conn_gen: u64,
        stop: StopToken,
        log: &Arc<Mutex<Vec<String>>>,
    ) -> RemoteConn {
        let log = Arc::clone(log);
        RemoteConn {
            conn_gen,
            stop,
            send: Arc::new(move |msg| {
                let line = format!("{conn_gen}> {}", phone_line(msg));
                log.lock().unwrap().push(line);
            }),
        }
    }

    /// Waits until `log` has a line starting with `prefix`.
    pub(crate) fn wait_for_line(log: &Mutex<Vec<String>>, prefix: &str) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while !log.lock().unwrap().iter().any(|l| l.starts_with(prefix)) {
            assert!(
                Instant::now() < deadline,
                "no {prefix:?} in {:#?}",
                log.lock().unwrap()
            );
            thread::sleep(Duration::from_millis(1));
        }
    }

    /// A PC hotkey and phone 1 sharing one `DictateControl`.
    struct Both {
        world: Rc<World>,
        control: DictateControl<Rc<World>>,
        worker: DeliveryWorker,
        phone: Arc<Mutex<Vec<String>>>,
        /// Lines shown on the PC so far.
        shown: Vec<String>,
    }

    impl Both {
        fn new(active: DictatePrefs) -> Self {
            let (world, mut control, worker) = spawn_control(active, &StopToken::new(), None);
            let phone = Arc::default();
            control.connect_phone(fake_phone(1, StopToken::new(), &phone));
            Self {
                world,
                control,
                worker,
                phone,
                shown: Vec::new(),
            }
        }

        fn hotkey(&mut self, event: HoldEvent) {
            self.control.on_hold_event(event);
        }

        fn msg(&mut self, msg: RemoteClientMsg) {
            let event = RemoteEvent::Message { conn_gen: 1, msg };
            self.control.on_remote_event(event);
        }

        fn set(&self, change: impl FnOnce(&mut DictatePrefs)) {
            change(&mut self.control.starter.active.borrow_mut());
        }

        /// Waits until a line starting with `prefix` is shown on the PC, and returns it.
        fn expect_shown(&mut self, prefix: &str) -> String {
            loop {
                let event = self.worker.ui_rx.recv_timeout(Duration::from_secs(5));
                let line = match event {
                    Ok(WorkerUiEvent::Preview(_)) => continue,
                    Ok(
                        WorkerUiEvent::Sent(line)
                        | WorkerUiEvent::Notice(line)
                        | WorkerUiEvent::UsageWarn(line),
                    ) => line,
                    Err(_) => panic!("no {prefix:?} after {:#?}", self.shown),
                };
                self.shown.push(line.clone());
                if line.starts_with(prefix) {
                    return line;
                }
            }
        }

        fn expect_phone(&self, prefix: &str) {
            wait_for_line(&self.phone, prefix);
        }

        fn input(&self) -> Vec<String> {
            self.world.input.lock().unwrap().clone()
        }

        /// Ends the controls and returns everything that was typed.
        fn close(mut self) -> Vec<String> {
            self.control.cancel_local();
            drop(self.control);
            self.worker.thread.join().unwrap();
            let input = self.world.input.lock().unwrap().clone();
            input
        }
    }

    fn remote_start(uid: u64) -> RemoteClientMsg {
        RemoteClientMsg::Start { uid }
    }

    fn remote_stop(uid: u64) -> RemoteClientMsg {
        RemoteClientMsg::Stop { uid }
    }

    fn remote_enter(uid: u64) -> RemoteClientMsg {
        RemoteClientMsg::SendEnter { uid }
    }

    fn prefs(live: bool, submit: bool) -> DictatePrefs {
        DictatePrefs {
            live,
            submit,
            ..DictatePrefs::default()
        }
    }

    #[test]
    fn phone_and_pc_utterances_are_typed_in_the_order_they_were_spoken() {
        let mut both = Both::new(prefs(false, false));
        both.msg(remote_start(1));
        both.msg(remote_stop(1));
        // The PC may record while the phone's utterance is still finalizing, and finish first.
        both.world.foreground.set(2);
        both.hotkey(HoldEvent::Press);
        both.hotkey(HoldEvent::Press);
        both.msg(remote_start(2));
        both.msg(remote_stop(2));
        let [first, second, third] = [(); 3].map(|()| both.world.speech());
        third.finish("three");
        second.finish("two");
        first.finish("one");
        both.expect_phone("1> done 2 ");
        assert_eq!(
            both.close(),
            [
                "1:back 0 type \"one\"",
                "2:batch \"two\"",
                "2:back 0 type \"three\"",
            ]
        );
    }

    #[test]
    fn only_one_microphone_records_and_a_pending_enter_blocks_the_pc() {
        let mut both = Both::new(prefs(false, false));
        both.hotkey(HoldEvent::Press);
        both.msg(remote_start(1));
        both.expect_phone("1> error 1 PC microphone is active");
        assert_eq!(*both.world.started.borrow(), ["pc live=false to=off"]);
        both.hotkey(HoldEvent::Press);
        both.world.speech().finish("pc");
        both.expect_shown("[sent 2 chars");

        both.msg(remote_start(2));
        both.hotkey(HoldEvent::Press);
        both.expect_shown("[busy] The phone is recording");
        both.msg(remote_stop(2));
        both.world.speech().finish("phone");
        both.expect_phone("1> done 2 chars=5 can_send=true");

        both.world.trigger_held.store(true, Ordering::Release);
        both.msg(remote_enter(2));
        both.hotkey(HoldEvent::Press);
        both.expect_shown("[busy] Sending Enter");
        both.world.trigger_held.store(false, Ordering::Release);
        both.expect_phone("1> sent_enter 2");
        assert_eq!(both.world.started.borrow().len(), 2);
        both.close();
    }

    #[test]
    fn speaking_on_the_pc_revokes_the_phones_send() {
        // The phone's utterance completes before, or only after, the PC starts recording.
        for completes_first in [true, false] {
            let mut both = Both::new(prefs(false, false));
            both.msg(remote_start(1));
            both.msg(remote_stop(1));
            let phone = both.world.speech();
            if completes_first {
                phone.finish("one");
                both.expect_phone("1> done 1 chars=3 can_send=true");
            }
            both.hotkey(HoldEvent::Press);
            if !completes_first {
                phone.finish("one");
                both.expect_phone("1> done 1 chars=3 can_send=false");
            }
            both.hotkey(HoldEvent::Press);
            both.world.speech().finish("two");
            both.expect_shown("[sent 3 chars");
            both.expect_shown("[sent 3 chars");
            both.msg(remote_enter(1));
            both.expect_phone(&format!("1> error 1 {NOTHING_TO_SEND}"));
            assert_eq!(both.close(), ["1:back 0 type \"one\"", "1:batch \"two\""]);
        }
    }

    #[test]
    fn a_held_pc_hotkey_delays_the_phones_automatic_and_manual_enter() {
        for submit in [true, false] {
            let mut both = Both::new(prefs(false, submit));
            both.msg(remote_start(1));
            both.msg(remote_stop(1));
            if submit {
                both.world.trigger_held.store(true, Ordering::Release);
            }
            both.world.speech().finish("go");
            if !submit {
                both.expect_phone("1> done 1 chars=2 can_send=true");
                both.world.trigger_held.store(true, Ordering::Release);
                both.msg(remote_enter(1));
            }
            wait_for_line(&both.world.input, "1:back 0 type");
            thread::sleep(Duration::from_millis(50));
            assert_eq!(both.input(), ["1:back 0 type \"go\""]);
            both.world.trigger_held.store(false, Ordering::Release);
            both.expect_phone(["1> sent_enter 1", "1> done 1"][usize::from(submit)]);
            assert_eq!(both.close(), ["1:back 0 type \"go\"", "1:enter"]);
        }
    }

    #[test]
    fn an_empty_utterance_presses_no_enter_and_leaves_its_target_clean() {
        for source in ["pc batch", "pc live", "phone live"] {
            let is_phone = source == "phone live";
            let mut both = Both::new(prefs(source != "pc batch", true));
            for (uid, noise, text) in [(1, "um", ""), (2, "", "ok")] {
                if is_phone {
                    both.msg(remote_start(uid));
                } else {
                    both.hotkey(HoldEvent::Press);
                }
                let speech = both.world.speech();
                if !noise.is_empty() && source != "pc batch" {
                    speech.updates_tx.send(update("", noise)).unwrap();
                    wait_for_line(&both.world.input, "1:back 0 type \"um\"");
                }
                // Batch dictation has no receiver for updates.
                let _ = speech.updates_tx.send(final_packet(text));
                if is_phone {
                    both.msg(remote_stop(uid));
                } else {
                    both.hotkey(HoldEvent::Press);
                }
                speech.finish(text);
                if text.is_empty() {
                    both.expect_shown("[empty]");
                } else {
                    let sent = both.expect_shown("[sent");
                    assert_eq!(sent, "[sent 2 chars | 1.5s]", "{source}");
                }
            }
            if is_phone {
                both.expect_phone("1> info 1 [empty]");
                both.expect_phone("1> done 1 chars=0 can_send=false");
                both.expect_phone("1> idle 1");
            }
            let input = both.close();
            let enters = input.iter().filter(|line| *line == "1:enter").count();
            assert_eq!(enters, 1, "{source}: {input:?}");
            assert_eq!(input.last().unwrap(), "1:enter", "{source}");
        }
    }

    #[test]
    fn leftover_text_pauses_enter_for_both_sources_even_if_it_was_left_without_submit() {
        for left_by_phone in [true, false] {
            let mut both = Both::new(DictatePrefs {
                hold: true,
                ..prefs(true, false)
            });
            if left_by_phone {
                both.msg(remote_start(1));
            } else {
                both.hotkey(HoldEvent::Press);
            }
            // Nothing is ever confirmed, so only unconfirmed text stays behind.
            let speech = both.world.speech();
            speech.updates_tx.send(update("", "half")).unwrap();
            wait_for_line(&both.world.input, "1:back 0 type \"half\"");
            if left_by_phone {
                both.msg(RemoteClientMsg::Cancel { uid: 1 });
            } else {
                both.hotkey(HoldEvent::Cancel);
            }
            both.expect_shown("[cancelled] (");

            both.msg(remote_start(2));
            let speech = both.world.speech();
            speech.updates_tx.send(final_packet("two")).unwrap();
            both.msg(remote_stop(2));
            speech.finish("two");
            both.expect_phone("1> done 2 chars=3 can_send=false");

            both.set(|active| active.submit = true);
            both.hotkey(HoldEvent::Press);
            let speech = both.world.speech();
            speech.updates_tx.send(final_packet("three")).unwrap();
            both.hotkey(HoldEvent::Release);
            speech.finish("three");
            let sent = both.expect_shown("[sent 5 chars");
            assert!(sent.contains("auto-Enter paused"), "{sent}");
            assert!(!both.close().contains(&"1:enter".to_string()));
        }
    }

    #[test]
    fn a_failed_local_enter_blocks_the_phones_send_for_that_window() {
        let mut both = Both::new(prefs(false, true));
        *both.world.input_results.lock().unwrap() =
            VecDeque::from([Ok(()), failed("SendInput failed", false)]);
        both.hotkey(HoldEvent::Press);
        both.hotkey(HoldEvent::Press);
        both.world.speech().finish("one");
        let report = both.expect_shown("[error]");
        assert_eq!(
            report,
            "[error] SendInput failed (text remains in target; auto-Enter paused for this target)"
        );
        both.set(|active| active.submit = false);
        both.msg(remote_start(1));
        both.msg(remote_stop(1));
        both.world.speech().finish("two");
        both.expect_phone("1> done 1 chars=3 can_send=false");
        both.close();
    }

    #[test]
    fn changing_settings_never_affects_an_utterance_that_already_started() {
        for by_phone in [true, false] {
            let mut both = Both::new(DictatePrefs {
                to: Some(Lang::ZhHant),
                ..prefs(false, false)
            });
            for uid in [1, 2] {
                if by_phone {
                    both.msg(remote_start(uid));
                } else {
                    both.hotkey(HoldEvent::Press);
                }
                both.set(|active| {
                    active.live = true;
                    active.submit = true;
                    active.to = None;
                });
                let speech = both.world.speech();
                let _ = speech.updates_tx.send(final_packet("ok"));
                if by_phone {
                    both.msg(remote_stop(uid));
                } else {
                    both.hotkey(HoldEvent::Press);
                }
                speech.finish("ok");
                both.expect_shown("[sent 2 chars");
            }
            let source = ["pc", "phone"][usize::from(by_phone)];
            assert_eq!(
                *both.world.started.borrow(),
                [
                    format!("{source} live=false to=zh"),
                    format!("{source} live=true to=off"),
                ]
            );
            let batch = ["1:batch \"ok\"", "1:back 0 type \"ok\""][usize::from(by_phone)];
            assert_eq!(both.close(), [batch, "1:back 0 type \"ok\"", "1:enter"]);
        }
    }

    #[test]
    fn an_utterance_ends_the_way_it_started_when_hold_changes() {
        let mut both = Both::new(prefs(false, false));
        both.hotkey(HoldEvent::Press);
        both.set(|active| active.hold = true);
        both.hotkey(HoldEvent::Release);
        both.hotkey(HoldEvent::Cancel);
        assert_eq!(both.control.recording_source(), Some("PC microphone"));
        both.hotkey(HoldEvent::Press);
        assert_eq!(both.control.recording_source(), None);
        both.hotkey(HoldEvent::Release);

        both.hotkey(HoldEvent::Press);
        both.set(|active| active.hold = false);
        both.hotkey(HoldEvent::Press);
        assert_eq!(both.control.recording_source(), Some("PC microphone"));
        both.hotkey(HoldEvent::Release);
        assert_eq!(both.control.recording_source(), None);
        assert_eq!(both.world.started.borrow().len(), 2);

        both.world.speech().finish("one");
        both.world.speech().finish("two");
        both.expect_shown("[sent");
        both.expect_shown("[sent");
        both.close();
    }

    #[test]
    fn an_early_failure_ends_the_local_recording_with_one_report() {
        for live in [false, true] {
            let mut both = Both::new(prefs(live, false));
            both.hotkey(HoldEvent::Press);
            let local = both.control.active_local.as_ref().unwrap();
            local.utterance.cancel_token().stop();
            both.control.check_early_failure();
            assert_eq!(both.control.recording_source(), None);
            both.expect_shown("[error] Dictation stream ended unexpectedly");
            both.hotkey(HoldEvent::Press);
            assert_eq!(both.control.recording_source(), Some("PC microphone"));
            both.expect_shown(LISTENING);
            assert_eq!(both.shown.len(), 3, "{:?}", both.shown);
            both.close();
        }
    }

    #[test]
    fn nothing_is_typed_into_the_control_tui_itself() {
        let mut both = Both::new(prefs(true, false));
        let own = NonZeroIsize::new(9);
        (both.control.starter.self_window.borrow_mut()).observe(own, 0);
        both.world.foreground.set(9);
        both.hotkey(HoldEvent::Press);
        both.expect_shown(&format!("[error] {LOCAL_SELF_WINDOW}"));
        both.msg(remote_start(1));
        both.expect_phone(&format!("1> error 1 {REMOTE_SELF_WINDOW}"));
        both.expect_shown(&format!("[error] {REMOTE_SELF_WINDOW}"));
        assert!(both.world.started.borrow().is_empty());

        // Batch dictation types into the window that has the focus when recording stops.
        both.set(|active| active.live = false);
        both.hotkey(HoldEvent::Press);
        both.hotkey(HoldEvent::Press);
        both.expect_shown(&format!("[error] {LOCAL_SELF_WINDOW}"));
        both.hotkey(HoldEvent::Press);
        both.world.foreground.set(2);
        both.hotkey(HoldEvent::Press);
        let [_aborted, speech] = [(); 2].map(|()| both.world.speech());
        speech.finish("ok");
        both.expect_shown("[sent 2 chars");
        assert_eq!(both.close(), ["2:batch \"ok\""]);
    }

    // Usage cost

    fn cost_recorder(
        tag: &str,
        usage_json: &str,
    ) -> (std::path::PathBuf, Arc<DictateCostRecorder>) {
        let name = format!("rtt_tui_dictate_cost_{tag}_{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("usage.json"), usage_json).unwrap();
        let recorder = DictateCostRecorder::new(dir.clone());
        (dir, recorder)
    }

    /// A recorder with today's saved cost of $0.0142.
    pub(crate) fn seeded_recorder(tag: &str) -> (std::path::PathBuf, Arc<DictateCostRecorder>) {
        let today = current_local_date();
        cost_recorder(tag, &format!("{{\"{today}\": 0.0142}}"))
    }

    /// A recorder that has just failed to save an utterance to a broken `usage.json`.
    pub(crate) fn failed_recorder(tag: &str) -> (std::path::PathBuf, Arc<DictateCostRecorder>) {
        let (dir, recorder) = cost_recorder(tag, "{broken");
        let today = current_local_date();
        recorder.enqueue_for_test(today.clone(), 100);
        let wait_limit = Duration::from_secs(5);
        let cost = recorder.resolve_today_cost(&today, &StopToken::new(), wait_limit);
        assert_eq!(cost, TodayCost::Failed);
        (dir, recorder)
    }

    #[test]
    fn sent_line_adds_the_cost_of_today_only_when_it_is_known() {
        let stop = StopToken::new();
        assert_eq!(
            format_sent_line(5, 1.5, None, &stop),
            "[sent 5 chars | 1.5s]"
        );
        let (dir, recorder) = seeded_recorder("sent_line");
        assert_eq!(
            format_sent_line(5, 1.5, Some(&recorder), &stop),
            "[sent 5 chars | 1.5s | today $0.0142]"
        );
        recorder.enqueue_for_test(current_local_date(), 1_000);
        assert_eq!(
            format_sent_line(5, 1.5, Some(&recorder), &stop),
            "[sent 5 chars | 1.5s | today $0.0152]"
        );
        let _ = std::fs::remove_dir_all(&dir);

        let (dir, recorder) = failed_recorder("sent_line_failed");
        assert_eq!(
            format_sent_line(5, 1.5, Some(&recorder), &stop),
            "[sent 5 chars | 1.5s]"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn batch_consumes_the_save_warning_and_still_delivers() {
        let (dir, recorder) = failed_recorder("batch");
        let (tx, rx) = mpsc::channel::<FakePending>();
        let result = DictationResult {
            text: "valid".to_string(),
            audio_ms: 100,
        };
        tx.send(Ok(result)).unwrap();
        drop(tx);
        let mut delivered = Vec::new();
        run_delivery_loop_with(
            rx,
            StopToken::new(),
            Some(&recorder),
            |res| (target(1), res),
            |text, _, _| {
                delivered.push(text.to_string());
                Ok(())
            },
        );
        assert_eq!(delivered, ["valid"]);
        assert_eq!(recorder.take_unreported_error(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn live_shows_the_cost_after_enter() {
        let (dir, recorder) = seeded_recorder("live");
        let delivery = FakeDelivery {
            cost: Some(recorder),
            ..FakeDelivery::default()
        };
        assert_eq!(
            run_live(true, delivery, vec![live_job(1, &["Hello"], done())]),
            [
                "1:type \"Hello\"",
                "1:enter",
                "[sent 5 chars | 1.5s | today $0.0142]",
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn live_warns_once_about_a_failed_save_and_still_delivers() {
        let (dir, recorder) = failed_recorder("live_failed");
        let delivery = FakeDelivery {
            cost: Some(recorder),
            ..FakeDelivery::default()
        };
        let jobs = vec![
            live_job(1, &["Hello"], done()),
            live_job(1, &["World"], done()),
        ];
        let log = run_live(false, delivery, jobs);
        assert!(log[1].starts_with("[warn] Could not save usage.json: "));
        assert_eq!(log[0], "1:type \"Hello\"");
        assert_eq!(
            log[2..],
            [
                "[sent 5 chars | 1.5s]",
                "1:type \"World\"",
                "[sent 5 chars | 1.5s]",
            ]
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn remote_shows_the_cost_and_a_failed_save_on_the_pc_only() {
        for live in [true, false] {
            let (dir, recorder) = seeded_recorder(&format!("remote_{live}"));
            let mut remote = Remote::with_cost(live, false, vec![], vec![], Some(recorder));
            remote.connect(1);
            assert_eq!(remote.speak(1, 1, "one"), "chars=3 can_send=true");
            let pc_lines = remote.pc_lines.clone();
            remote.close();
            assert_eq!(
                *pc_lines.lock().unwrap(),
                ["[sent 3 chars | 1.5s | today $0.0142]"]
            );
            let _ = std::fs::remove_dir_all(&dir);

            let (dir, recorder) = failed_recorder(&format!("remote_failed_{live}"));
            let mut remote = Remote::with_cost(live, false, vec![], vec![], Some(recorder));
            remote.connect(1);
            assert_eq!(remote.speak(1, 1, "one"), "chars=3 can_send=true");
            let pc_lines = remote.pc_lines.clone();
            let log = remote.close();
            assert!(log.iter().all(|line| !line.contains("usage.json")));
            let pc_lines = pc_lines.lock().unwrap();
            assert_eq!(pc_lines.len(), 2);
            assert!(pc_lines[0].starts_with("[warn] Could not save usage.json: "));
            assert_eq!(pc_lines[1], "[sent 3 chars | 1.5s]");
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn delayed_save_failure_is_reported_while_idle_in_batch_live_and_remote() {
        // Batch: lock delays save failure past `[sent ...]`; idle loop consumes it without a second job.
        let (dir, recorder) = cost_recorder("delayed_batch", "{broken");
        let lock = std::fs::File::create(dir.join("usage.json.lock")).unwrap();
        lock.lock().unwrap();
        let (tx, rx) = mpsc::channel::<FakePending>();
        let (delivered_tx, delivered_rx) = mpsc::channel::<()>();
        let stop = StopToken::new();
        let worker_stop = stop.clone();
        let worker_rec = Arc::clone(&recorder);
        let worker = thread::spawn(move || {
            run_delivery_loop_with(
                rx,
                worker_stop,
                Some(&worker_rec),
                |res| {
                    worker_rec.enqueue_for_test(current_local_date(), 100);
                    (target(1), res)
                },
                |_, _, _| {
                    let _ = delivered_tx.send(());
                    Ok(())
                },
            );
        });
        tx.send(Ok(DictationResult {
            text: "hello".to_string(),
            audio_ms: 1_500,
        }))
        .unwrap();
        delivered_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("batch utterance delivered");
        thread::sleep(Duration::from_millis(150));
        drop(lock);
        let deadline = Instant::now() + Duration::from_secs(2);
        while recorder.today_cost(&current_local_date()) != TodayCost::Failed {
            assert!(Instant::now() < deadline, "save failure never occurred");
            thread::sleep(Duration::from_millis(5));
        }
        thread::sleep(Duration::from_millis(80));
        assert_eq!(
            recorder.take_unreported_error(),
            None,
            "idle batch loop should have consumed the delayed save warning"
        );
        stop.stop();
        drop(tx);
        worker.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        // Live: lock delays failure past `[sent ...]`; idle loop emits `[warn]` while tx stays open.
        let (dir, recorder) = cost_recorder("delayed_live", "{broken");
        let lock = std::fs::File::create(dir.join("usage.json.lock")).unwrap();
        lock.lock().unwrap();
        let (tx, rx) = mpsc::channel();
        let stop = StopToken::new();
        let mut delivery = FakeDelivery {
            cost: Some(Arc::clone(&recorder)),
            ..FakeDelivery::default()
        };
        let LiveScript { job, feed } = live_job(1, &["Hello"], done());
        delivery.feeds.push_back(feed);
        let log = Arc::clone(&delivery.log);
        let worker_stop = stop.clone();
        let worker = thread::spawn(move || delivery.run(rx, false, worker_stop));
        recorder.enqueue_for_test(current_local_date(), 100);
        tx.send(job).unwrap();
        let deadline = Instant::now() + Duration::from_secs(2);
        while !log.lock().unwrap().iter().any(|l| l.starts_with("[sent ")) {
            assert!(Instant::now() < deadline, "live sent line missing");
            thread::sleep(Duration::from_millis(5));
        }
        drop(lock);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !log
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("[warn] Could not save usage.json: "))
        {
            assert!(Instant::now() < deadline, "live idle warning never emitted");
            thread::sleep(Duration::from_millis(5));
        }
        stop.stop();
        drop(tx);
        worker.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        // Remote: lock delays failure past `[sent ...]`; idle loop emits `[warn]` on PC only.
        let (dir, recorder) = cost_recorder("delayed_remote", "{broken");
        let lock = std::fs::File::create(dir.join("usage.json.lock")).unwrap();
        lock.lock().unwrap();
        let mut remote =
            Remote::with_cost(true, false, vec![], vec![], Some(Arc::clone(&recorder)));
        remote.connect(1);
        recorder.enqueue_for_test(current_local_date(), 100);
        assert_eq!(remote.speak(1, 1, "one"), "chars=3 can_send=true");
        let pc_lines = remote.pc_lines.clone();
        drop(lock);
        let deadline = Instant::now() + Duration::from_secs(2);
        while !pc_lines
            .lock()
            .unwrap()
            .iter()
            .any(|l| l.starts_with("[warn] Could not save usage.json: "))
        {
            assert!(
                Instant::now() < deadline,
                "remote idle warning never emitted"
            );
            thread::sleep(Duration::from_millis(5));
        }
        let log = remote.close();
        assert!(log.iter().all(|line| !line.contains("usage.json")));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
