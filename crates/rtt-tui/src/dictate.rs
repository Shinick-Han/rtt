//! Standalone voice-typing CLI runner (`rtt dictate`, Path A `KEYEVENTF_UNICODE`,
//! `docs/dictate-plan.md` v5).
//!
//! Captures microphone audio on a global Windows hotkey (toggle or push-to-talk), streams it to
//! Soniox real-time STT, and delivers finalized text in FIFO order via a dedicated delivery
//! worker without touching the Windows clipboard or printing raw transcripts to the console.
//!
//! With `--live` (`docs/dictate-live-interim-plan.md` v3), speech is typed at the cursor before it
//! is confirmed and revised in place with `Backspace`; a terminal `stderr` also previews it on one
//! line.

use std::collections::HashSet;
use std::io::{self, IsTerminal, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::{Lang, SecretText, StopToken};
use rtt_runtime::dictate::{
    load_dictate_options, resolve_dictate_key, ActiveUtterance, DictationError, DictationOptions,
    DictationResult, DictationUpdate, PendingUtterance, DICTATE_MUTEX_NAME,
};
use rtt_runtime::single_instance::{InstanceAcquire, SingleInstanceGuard};
use rtt_runtime::APP_VERSION;
use rtt_uicommon::hotkey::{HoldEvent, HotkeyHandle};
use rtt_uicommon::inject::{
    ctrl_c_requested, inject_enter_guarded, inject_live_revision, inject_text_guarded,
    is_shutdown_requested, ConsoleCtrlGuard, InjectDeliveryError, InjectError, InjectOptions,
    TargetIdentity,
};
use unicode_width::UnicodeWidthChar;

use crate::cli::{DictateCliArgs, DictateMode};

const EVENT_POLL: Duration = Duration::from_millis(20);
const HEALTH_POLL: Duration = Duration::from_millis(50);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DictateSignal {
    Toggle,
    Start,
    Stop,
    Cancel,
}

struct DeliveryJob {
    pending: PendingUtterance,
    target: TargetIdentity,
}

/// Shared single-instance lock, API key, and STT options initialized for all `rtt dictate` modes.
pub(crate) struct DictateSessionInit {
    pub(crate) _instance_guard: SingleInstanceGuard,
    pub(crate) api_key: SecretText,
    pub(crate) stt_options: DictationOptions,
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
    })
}

/// Runs the standalone `rtt dictate` global voice-typing loop until `Ctrl+C`.
pub fn run_dictate_cli(data_dir: &Path, args: &DictateCliArgs) -> Result<(), String> {
    if args.mode == DictateMode::Edit {
        return crate::dictate_edit::run_dictate_edit_cli(data_dir, args);
    }

    let DictateSessionInit {
        _instance_guard,
        api_key,
        mut stt_options,
    } = init_dictate_session(data_dir, args.to)?;
    let inject_opts = InjectOptions {
        submit: args.submit,
    };

    let _ctrl_guard = ConsoleCtrlGuard::install()?;
    let app_stop = StopToken::new();

    let (sig_tx, sig_rx) = mpsc::channel::<DictateSignal>();
    let hotkey_handle = if args.hold {
        HotkeyHandle::start_hold_checked(
            args.hotkey.clone(),
            app_stop.clone(),
            Box::new(move |ev| {
                let sig = match ev {
                    HoldEvent::Press => DictateSignal::Start,
                    HoldEvent::Release => DictateSignal::Stop,
                    HoldEvent::Cancel => DictateSignal::Cancel,
                };
                let _ = sig_tx.send(sig);
            }),
        )?
    } else {
        HotkeyHandle::start_checked(
            args.hotkey.clone(),
            app_stop.clone(),
            Box::new(move || {
                let _ = sig_tx.send(DictateSignal::Toggle);
            }),
        )?
    };
    let trigger_held = hotkey_handle.trigger_held();

    if args.mode == DictateMode::Live {
        // Confirm words sooner after a pause (500 ms is the shortest Soniox accepts).
        stt_options.max_endpoint_delay_ms = Some(500);
        let (live_tx, live_rx) = mpsc::channel();
        let worker_stop = app_stop.clone();
        let live_worker = thread::Builder::new()
            .name("rtt-dictate-live".to_string())
            .spawn(move || run_live_delivery_loop(live_rx, inject_opts, worker_stop, trigger_held))
            .map_err(|err| format!("Could not spawn delivery worker: {err}"))?;
        print_banner(args);
        run_live_control_loop(&sig_rx, live_tx, &api_key, &stt_options, &app_stop);
        let _ = live_worker.join();
        hotkey_handle.stop_and_join();
        let _ = writeln!(io::stderr(), "rtt dictate stopped.");
        return Ok(());
    }

    let (delivery_tx, delivery_rx) = mpsc::channel::<DeliveryJob>();
    let delivery_stop = app_stop.clone();
    let delivery_worker = thread::Builder::new()
        .name("rtt-dictate-deliver".to_string())
        .spawn(move || run_delivery_loop(delivery_rx, inject_opts, delivery_stop, trigger_held))
        .map_err(|err| format!("Could not spawn delivery worker: {err}"))?;

    print_banner(args);

    let mut active: Option<ActiveUtterance> = None;
    let mut last_health_check = Instant::now();

    while !app_stop.is_stopped() {
        if ctrl_c_requested() {
            app_stop.stop();
            break;
        }

        if let Some(ref utterance) = active {
            if last_health_check.elapsed() >= HEALTH_POLL {
                last_health_check = Instant::now();
                if utterance.has_early_failure() {
                    if let Some(failed) = active.take() {
                        match failed.abort() {
                            Some(err) => eprintln!("[error] {err}"),
                            None if !app_stop.is_stopped() && !ctrl_c_requested() => {
                                eprintln!("[error] Dictation stream ended unexpectedly");
                            }
                            None => {}
                        }
                    }
                }
            }
        }

        let signal = match sig_rx.recv_timeout(EVENT_POLL) {
            Ok(sig) => sig,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };

        if ctrl_c_requested() {
            app_stop.stop();
            break;
        }

        if signal == DictateSignal::Cancel {
            if let Some(utterance) = active.take() {
                let _ = utterance.abort();
                eprintln!("[cancelled]");
            }
            continue;
        }

        let should_start = match (signal, active.is_some()) {
            (DictateSignal::Toggle, false) | (DictateSignal::Start, false) => true,
            (DictateSignal::Toggle, true) | (DictateSignal::Stop, true) => false,
            _ => continue,
        };

        if should_start {
            match ActiveUtterance::start(api_key.clone(), stt_options.clone(), app_stop.clone()) {
                Ok(utterance) => {
                    active = Some(utterance);
                    last_health_check = Instant::now();
                    eprintln!("[listening]");
                }
                Err(err) => {
                    eprintln!("[error] {err}");
                }
            }
        } else if let Some(utterance) = active.take() {
            match TargetIdentity::capture() {
                Ok(target) => {
                    let pending = utterance.stop_capture();
                    if delivery_tx.send(DeliveryJob { pending, target }).is_err() {
                        break;
                    }
                }
                Err(err) => {
                    let _ = utterance.abort();
                    eprintln!("[error] {err}");
                }
            }
        }
    }

    // Strict shutdown sequence (docs/dictate-plan.md 2.4):
    // 1. Signal stop immediately.
    app_stop.stop();
    // 2. Cancel active recording.
    if let Some(utterance) = active.take() {
        utterance.cancel();
    }
    // 3. Close delivery queue so queued unstarted utterances are discarded.
    drop(delivery_tx);
    // 4. Join delivery worker and hotkey thread before dropping ConsoleCtrlGuard.
    let _ = delivery_worker.join();
    hotkey_handle.stop_and_join();

    let _ = writeln!(io::stderr(), "rtt dictate stopped.");
    Ok(())
}

fn run_delivery_loop(
    rx: mpsc::Receiver<DeliveryJob>,
    opts: InjectOptions,
    stop: StopToken,
    trigger_held: Arc<AtomicBool>,
) {
    run_delivery_loop_with(
        rx,
        stop,
        |job| (job.target, job.pending.wait()),
        |text, target, stop| inject_text_guarded(text, target, opts, stop, &trigger_held),
    );
}

fn run_delivery_loop_with<J, W, I>(
    rx: mpsc::Receiver<J>,
    stop: StopToken,
    mut wait_fn: W,
    mut inject_fn: I,
) where
    W: FnMut(
        J,
    ) -> (
        TargetIdentity,
        Result<rtt_runtime::dictate::DictationResult, DictationError>,
    ),
    I: FnMut(&str, TargetIdentity, &StopToken) -> Result<(), InjectError>,
{
    while !is_shutdown_requested(&stop) {
        let job = match rx.recv_timeout(EVENT_POLL) {
            Ok(job) => job,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if is_shutdown_requested(&stop) {
            break;
        }
        let (target, outcome) = wait_fn(job);
        match outcome {
            Ok(res) if res.text.is_empty() => {
                eprintln!("[empty]");
            }
            Ok(res) => {
                if is_shutdown_requested(&stop) {
                    break;
                }
                let chars = res.text.chars().count();
                let secs = (res.audio_ms as f64) / 1000.0;
                match inject_fn(&res.text, target, &stop) {
                    Ok(()) => {
                        println!("[sent {chars} chars | {secs:.1}s]");
                    }
                    Err(InjectError::Cancelled) => break,
                    Err(InjectError::Failed(err)) => {
                        eprintln!("[error] {err}");
                    }
                }
            }
            Err(DictationError::Cancelled) => break,
            Err(DictationError::Failed(err)) => {
                eprintln!("[error] {err}");
            }
        }
    }
}

fn print_banner(args: &DictateCliArgs) {
    let trigger_label = if args.hold { "hold" } else { "toggle" };
    let mode_label = match args.to {
        Some(lang) => format!("translate -> {}", lang.code()),
        None => "transcribe (ko+en)".to_string(),
    };
    let enter_label = if args.submit { "auto" } else { "manual" };

    println!("rtt dictate {APP_VERSION}");
    println!(
        "Hotkey: {} ({trigger_label}) | Input: unicode | Enter: {enter_label} | Mode: {mode_label}",
        args.hotkey
    );
    let live = args.mode == DictateMode::Live;
    if live {
        println!("Live: speech is typed at the cursor as you speak and corrected with Backspace.");
        println!("Keep the cursor, window and terminal tab where they are while speaking.");
        if args.hold && args.submit {
            println!(
                "Back-to-back holds wait for the previous Enter, sent once the key is released."
            );
        }
    }
    if args.hold {
        let on_release = if live { "finish" } else { "type" };
        println!(
            "Ready. Focus any terminal or app, hold {} to speak, and release to {on_release}. Ctrl+C to quit.",
            args.hotkey
        );
    } else {
        println!(
            "Ready. Focus any terminal or app and press {} to start/stop. Ctrl+C to quit.",
            args.hotkey
        );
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

/// Records utterances on hotkey signals until shutdown, then cancels the active recording and
/// closes the delivery queue.
fn run_live_control_loop(
    sig_rx: &mpsc::Receiver<DictateSignal>,
    live_tx: mpsc::Sender<LiveDeliveryJob>,
    api_key: &SecretText,
    stt_options: &DictationOptions,
    app_stop: &StopToken,
) {
    let mut active: Option<(ActiveUtterance, mpsc::Sender<LiveUtteranceEnd>)> = None;

    while !is_shutdown_requested(app_stop) {
        if let Some((utterance, end_tx)) = active.take_if(|(u, _)| u.has_early_failure()) {
            // A failed send means the worker already reported this utterance.
            let _ = end_tx.send(LiveUtteranceEnd::EarlyFailed(utterance.abort()));
        }

        let signal = match sig_rx.recv_timeout(EVENT_POLL) {
            Ok(sig) => sig,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        if is_shutdown_requested(app_stop) {
            break;
        }

        match signal {
            DictateSignal::Cancel => {
                if let Some((utterance, end_tx)) = active.take() {
                    let _ = utterance.abort();
                    let _ = end_tx.send(LiveUtteranceEnd::Cancelled);
                }
            }
            DictateSignal::Start | DictateSignal::Toggle if active.is_none() => {
                let started = TargetIdentity::capture().and_then(|target| {
                    ActiveUtterance::start_streaming(
                        api_key.clone(),
                        stt_options.clone(),
                        app_stop.clone(),
                    )
                    .map(|(utterance, updates_rx)| (target, utterance, updates_rx))
                });
                match started {
                    Ok((target, utterance, updates_rx)) => {
                        let (end_tx, end_rx) = mpsc::channel();
                        let job = LiveDeliveryJob {
                            target,
                            updates_rx,
                            utterance_stop: utterance.cancel_token(),
                            end_rx,
                        };
                        active = Some((utterance, end_tx));
                        if live_tx.send(job).is_err() {
                            break;
                        }
                        // The previous utterance may still be showing its preview.
                        show_preview("");
                        eprintln!("[listening]");
                    }
                    Err(err) => {
                        show_preview("");
                        eprintln!("[error] {err}");
                    }
                }
            }
            DictateSignal::Stop | DictateSignal::Toggle => {
                if let Some((utterance, end_tx)) = active.take() {
                    let _ = end_tx.send(LiveUtteranceEnd::Finished(utterance.stop_capture()));
                }
            }
            DictateSignal::Start => {}
        }
    }

    app_stop.stop();
    if let Some((utterance, _end_tx)) = active {
        utterance.cancel();
    }
}

/// Replaces the one-line preview when `stderr` is a terminal; empty text clears it.
fn show_preview(text: &str) {
    // `supports_ansi` also enables escape sequences on consoles that start with them off.
    if !io::stderr().is_terminal() || !ratatui::crossterm::ansi_support::supports_ansi() {
        return;
    }
    let cols = ratatui::crossterm::terminal::size().map_or(80, |(cols, _)| cols);
    // Leave room for "> " and one spare column so the line never wraps.
    let tail = preview_tail(text, usize::from(cols).saturating_sub(3));
    let prompt = if tail.is_empty() { "" } else { "> " };
    let _ = write!(io::stderr(), "\r\x1b[2K{prompt}{tail}");
}

/// Keeps the end of `text` that fits in `max_width` columns, dropping control characters.
fn preview_tail(text: &str, max_width: usize) -> String {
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

enum LiveLine<'a> {
    Preview(&'a str),
    Sent(String),
    Notice(String),
}

/// Keyboard input the live worker sends to the target.
enum LiveOp<'a> {
    Revise { backspaces: usize, text: &'a str },
    Enter,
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
    final_ends_with_combinable_jamo: bool,
}

/// Edit that turns `typed_tail` into newly confirmed text plus the new unconfirmed tail.
struct PlannedRevision {
    backspaces: usize,
    append: String,
    added_final_chars: usize,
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
            added_final_chars: new_final.chars().count(),
            next_tail: new_interim.to_string(),
            next_ends_with_jamo,
        }
    }

    fn commit_revision(&mut self, plan: PlannedRevision) {
        self.locked_final_chars += plan.added_final_chars;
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

fn run_live_delivery_loop(
    rx: mpsc::Receiver<LiveDeliveryJob>,
    opts: InjectOptions,
    app_stop: StopToken,
    trigger_held: Arc<AtomicBool>,
) {
    let inject_stop = app_stop.clone();
    run_live_delivery_loop_with(
        rx,
        opts,
        app_stop,
        PendingUtterance::wait,
        |op, target, utterance_stop| match op {
            LiveOp::Revise { backspaces, text } => {
                inject_live_revision(backspaces, text, target, &inject_stop, utterance_stop)
            }
            LiveOp::Enter => {
                inject_enter_guarded(target, &inject_stop, utterance_stop, &trigger_held)
            }
        },
        |line| match line {
            LiveLine::Preview(text) => show_preview(text),
            LiveLine::Sent(line) => println!("{line}"),
            LiveLine::Notice(line) => eprintln!("{line}"),
        },
    );
}

/// Types live utterances strictly in order, revising unconfirmed words in place, and checks each
/// final result before the closing revision and any `Enter`. A failed or cancelled utterance is
/// left as typed: its target may have changed, so nothing is deleted.
///
/// A target left holding text from a failed or cancelled utterance gets no automatic `Enter` for
/// the rest of the run, so the leftover is never submitted together with a later utterance.
fn run_live_delivery_loop_with<P>(
    rx: mpsc::Receiver<LiveDeliveryJob<P>>,
    opts: InjectOptions,
    app_stop: StopToken,
    mut wait_fn: impl FnMut(P) -> Result<DictationResult, DictationError>,
    mut inject_fn: impl FnMut(LiveOp<'_>, TargetIdentity, &StopToken) -> Result<(), InjectDeliveryError>,
    mut show: impl FnMut(LiveLine<'_>),
) {
    let mut dirty_submit_targets: HashSet<TargetIdentity> = HashSet::new();

    'jobs: while !is_shutdown_requested(&app_stop) {
        let job = match rx.recv_timeout(EVENT_POLL) {
            Ok(job) => job,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        };
        let stopped = || is_shutdown_requested(&app_stop) || job.utterance_stop.is_stopped();
        let mut tracker = LiveDraftTracker::default();
        let (mut ever_typed, mut body_complete) = (false, false);
        let mut deferred_final_delta = String::new();

        // Yields the notice for an utterance that did not complete normally.
        let mut notice = 'utterance: {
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
                    deferred_final_delta = batch.final_delta;
                    break;
                }

                show(LiveLine::Preview(&batch.interim));
                let plan = tracker.plan_revision(
                    &batch.final_delta,
                    &batch.interim,
                    batch.interim_is_source_fallback,
                );
                match tracker.apply(plan, &mut ever_typed, |op| {
                    inject_fn(op, job.target, &job.utterance_stop)
                }) {
                    Ok(()) => {}
                    Err(InjectDeliveryError::Cancelled { .. }) => break,
                    Err(InjectDeliveryError::Failed { reason, .. }) => {
                        // The control loop sees an early failure and closes the microphone.
                        job.utterance_stop.stop();
                        break 'utterance format!("[error] {reason}");
                    }
                }
            }
            show(LiveLine::Preview(""));

            let end = loop {
                if is_shutdown_requested(&app_stop) {
                    break 'jobs;
                }
                match job.end_rx.recv_timeout(EVENT_POLL) {
                    Ok(end) => break end,
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    // The control loop drops the sender unused only while shutting down.
                    Err(mpsc::RecvTimeoutError::Disconnected) => break 'jobs,
                }
            };
            let pending = match end {
                LiveUtteranceEnd::Finished(pending) => pending,
                LiveUtteranceEnd::Cancelled => break 'utterance "[cancelled]".to_string(),
                LiveUtteranceEnd::EarlyFailed(err) => {
                    let reason = err.as_deref();
                    let reason = reason.unwrap_or("Dictation stream ended unexpectedly");
                    break 'utterance format!("[error] {reason}");
                }
            };
            let secs = match wait_fn(pending) {
                Ok(res) => (res.audio_ms as f64) / 1000.0,
                Err(DictationError::Cancelled) if is_shutdown_requested(&app_stop) => break 'jobs,
                Err(DictationError::Cancelled) => break 'utterance "[cancelled]".to_string(),
                Err(DictationError::Failed(err)) => break 'utterance format!("[error] {err}"),
            };

            // Type the last confirmed words and delete whatever was never confirmed.
            let plan = tracker.plan_revision(&deferred_final_delta, "", false);
            match tracker.apply(plan, &mut ever_typed, |op| {
                inject_fn(op, job.target, &job.utterance_stop)
            }) {
                Ok(()) => {}
                Err(InjectDeliveryError::Cancelled { .. }) => {
                    if is_shutdown_requested(&app_stop) {
                        break 'jobs;
                    }
                    break 'utterance "[cancelled]".to_string();
                }
                Err(InjectDeliveryError::Failed { reason, .. }) => {
                    break 'utterance format!("[error] {reason}");
                }
            }
            let chars = tracker.locked_final_chars;
            if chars == 0 {
                show(LiveLine::Notice("[empty]".to_string()));
                continue 'jobs;
            }
            body_complete = true;

            let mut sent = format!("[sent {chars} chars | {secs:.1}s]");
            if opts.submit && dirty_submit_targets.contains(&job.target) {
                sent.push_str(" (auto-Enter paused for this target after prior partial failure; press Enter manually or restart rtt dictate)");
            } else if opts.submit {
                match inject_fn(LiveOp::Enter, job.target, &job.utterance_stop) {
                    Ok(()) => {}
                    Err(InjectDeliveryError::Cancelled { .. }) => {
                        if is_shutdown_requested(&app_stop) {
                            break 'jobs;
                        }
                        break 'utterance "[cancelled]".to_string();
                    }
                    Err(InjectDeliveryError::Failed { reason, partial }) => {
                        let maybe = if partial {
                            " (Enter may already have been sent)"
                        } else {
                            ""
                        };
                        break 'utterance format!("[error] {reason}{maybe}");
                    }
                }
            }
            show(LiveLine::Sent(sent));
            continue 'jobs;
        };

        if ever_typed {
            let left = if body_complete {
                "text"
            } else {
                "partial text"
            };
            notice.push_str(&format!(" ({left} remains in target"));
            if opts.submit {
                dirty_submit_targets.insert(job.target);
                notice.push_str("; auto-Enter paused for this target");
            }
            notice.push(')');
        }
        show(LiveLine::Preview(""));
        show(LiveLine::Notice(notice));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::num::{NonZeroIsize, NonZeroU32};
    use std::sync::atomic::Ordering;
    use std::sync::{Arc, Mutex};

    fn target(id: isize) -> TargetIdentity {
        TargetIdentity {
            top_hwnd: NonZeroIsize::new(id).unwrap(),
            pid: NonZeroU32::new(id as u32).unwrap(),
            focus_hwnd: NonZeroIsize::new(id + 100).unwrap(),
        }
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
        job: LiveDeliveryJob<FakePending>,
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
    }

    type FakePending = Result<DictationResult, DictationError>;

    impl FakeDelivery {
        fn run(
            mut self,
            rx: mpsc::Receiver<LiveDeliveryJob<FakePending>>,
            submit: bool,
            app_stop: StopToken,
        ) {
            let push = |line: String| self.log.lock().unwrap().push(line);
            run_live_delivery_loop_with(
                rx,
                InjectOptions { submit },
                app_stop,
                |pending| pending,
                |op, target, utterance_stop| {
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
                |line| match line {
                    LiveLine::Preview(text) => {
                        if !text.is_empty() {
                            self.previews.lock().unwrap().push(text.to_string());
                        }
                        if let Some(feed) = self.feeds.front_mut() {
                            feed.advance();
                        }
                    }
                    // Every utterance ends with exactly one of these.
                    LiveLine::Sent(line) | LiveLine::Notice(line) => {
                        push(line);
                        self.feeds.pop_front();
                    }
                },
            );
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
}
