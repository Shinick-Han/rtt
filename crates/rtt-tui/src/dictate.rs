//! Standalone voice-typing CLI runner (`rtt dictate`, Path A `KEYEVENTF_UNICODE`,
//! `docs/dictate-plan.md` v5).
//!
//! Captures microphone audio on a global Windows hotkey (toggle or push-to-talk), streams it to
//! Soniox real-time STT, and delivers finalized text in FIFO order via a dedicated delivery
//! worker without touching the Windows clipboard or printing raw transcripts to the console.
//!
//! With `--live` (`docs/dictate-live-edit-plan.md` v4 section 5), confirmed words are typed while
//! the user is still speaking, and a terminal `stderr` shows the unconfirmed preview on one line.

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
    ctrl_c_requested, inject_enter_guarded, inject_text_guarded, inject_text_stream_chunk,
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
        stt_options,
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
        println!("Live: confirmed words are typed as you speak, into the window focused at start.");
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
        |chunk, target, utterance_stop| match chunk {
            Some(text) => inject_text_stream_chunk(text, target, &inject_stop, utterance_stop),
            None => inject_enter_guarded(target, &inject_stop, utterance_stop, &trigger_held),
        },
        |line| match line {
            LiveLine::Preview(text) => show_preview(text),
            LiveLine::Sent(line) => println!("{line}"),
            LiveLine::Notice(line) => eprintln!("{line}"),
        },
    );
}

/// Types live utterances strictly in order as their words are confirmed, checking each final
/// result before any `Enter` (`inject_fn(None, ..)`).
///
/// A target left holding text from a failed or cancelled utterance gets no automatic `Enter` for
/// the rest of the run, so the leftover is never submitted together with a later utterance.
fn run_live_delivery_loop_with<P>(
    rx: mpsc::Receiver<LiveDeliveryJob<P>>,
    opts: InjectOptions,
    app_stop: StopToken,
    mut wait_fn: impl FnMut(P) -> Result<DictationResult, DictationError>,
    mut inject_fn: impl FnMut(
        Option<&str>,
        TargetIdentity,
        &StopToken,
    ) -> Result<(), InjectDeliveryError>,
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
        let (mut typed_chars, mut any_typed, mut body_complete) = (0, false, false);

        // Yields the notice for an utterance that did not complete normally.
        let mut notice = 'utterance: {
            while !stopped() {
                let delta = match job.updates_rx.recv_timeout(EVENT_POLL) {
                    Ok(DictationUpdate::FinalDelta(delta)) => delta,
                    Ok(DictationUpdate::Interim(text)) => {
                        show(LiveLine::Preview(&text));
                        continue;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                };
                let chunk = if any_typed {
                    delta.as_str()
                } else {
                    delta.trim_start()
                };
                if chunk.is_empty() || stopped() {
                    continue;
                }
                match inject_fn(Some(chunk), job.target, &job.utterance_stop) {
                    Ok(()) => {
                        typed_chars += chunk.chars().count();
                        any_typed = true;
                    }
                    Err(InjectDeliveryError::Cancelled { partial }) => {
                        any_typed |= partial;
                        break;
                    }
                    Err(InjectDeliveryError::Failed { reason, partial }) => {
                        any_typed |= partial;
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
                Ok(_) if !any_typed => {
                    show(LiveLine::Notice("[empty]".to_string()));
                    continue 'jobs;
                }
                Ok(res) => (res.audio_ms as f64) / 1000.0,
                Err(DictationError::Cancelled) if is_shutdown_requested(&app_stop) => break 'jobs,
                Err(DictationError::Cancelled) => break 'utterance "[cancelled]".to_string(),
                Err(DictationError::Failed(err)) => break 'utterance format!("[error] {err}"),
            };
            body_complete = true;

            let mut sent = format!("[sent {typed_chars} chars | {secs:.1}s]");
            if opts.submit && dirty_submit_targets.contains(&job.target) {
                sent.push_str(" (auto-Enter paused for this target after prior partial failure; press Enter manually or restart rtt dictate)");
            } else if opts.submit {
                match inject_fn(None, job.target, &job.utterance_stop) {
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

        if any_typed {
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

    /// Fake typing target. Scripted results are used in order; once empty, calls succeed.
    #[derive(Default)]
    struct FakeDelivery {
        log: Arc<Mutex<Vec<String>>>,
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
                |chunk, target, utterance_stop| {
                    let id = target.top_hwnd.get();
                    let results = if let Some(text) = chunk {
                        push(format!("{id}:type {text:?}"));
                        &mut self.chunk_results
                    } else {
                        while self.trigger_held.load(Ordering::Acquire) {
                            thread::sleep(Duration::from_millis(1));
                        }
                        push(format!("{id}:enter"));
                        &mut self.enter_results
                    };
                    let res = results.pop_front().unwrap_or(Ok(()));
                    if matches!(res, Err(InjectDeliveryError::Cancelled { .. })) {
                        utterance_stop.stop();
                    }
                    res
                },
                |line| match line {
                    LiveLine::Preview(_) => {}
                    LiveLine::Sent(line) | LiveLine::Notice(line) => push(line),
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

    /// An utterance whose words and ending are already queued.
    fn live_job(
        id: isize,
        deltas: &[&str],
        end: LiveUtteranceEnd<FakePending>,
    ) -> LiveDeliveryJob<FakePending> {
        let (updates_tx, updates_rx) = mpsc::channel();
        for delta in deltas {
            updates_tx
                .send(DictationUpdate::FinalDelta(delta.to_string()))
                .unwrap();
        }
        let (end_tx, end_rx) = mpsc::channel();
        end_tx.send(end).unwrap();
        LiveDeliveryJob {
            target: target(id),
            updates_rx,
            utterance_stop: StopToken::new(),
            end_rx,
        }
    }

    fn run_live(
        submit: bool,
        delivery: FakeDelivery,
        jobs: Vec<LiveDeliveryJob<FakePending>>,
    ) -> Vec<String> {
        let log = delivery.log.clone();
        let (tx, rx) = mpsc::channel();
        for job in jobs {
            tx.send(job).unwrap();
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
        let first_stop = first.utterance_stop.clone();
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
                LiveUtteranceEnd::Finished(Err(DictationError::Failed(no_translation.into()))),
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
            tx.send(live_job(1, &["queued"], done())).unwrap();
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
