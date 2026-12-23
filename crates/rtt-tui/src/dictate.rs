//! Standalone voice-typing CLI runner (`rtt dictate`, Path A `KEYEVENTF_UNICODE`,
//! `docs/dictate-plan.md` v5).
//!
//! Captures microphone audio on a global Windows hotkey (toggle or push-to-talk), streams it to
//! Soniox real-time STT, and delivers finalized text in FIFO order via a dedicated delivery
//! worker without touching the Windows clipboard or printing raw transcripts to the console.

use std::io::{self, Write};
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::thread;
use std::time::{Duration, Instant};

use rtt_core::StopToken;
use rtt_runtime::dictate::{
    load_dictate_options, resolve_dictate_key, ActiveUtterance, DictationError, PendingUtterance,
    DICTATE_MUTEX_NAME,
};
use rtt_runtime::single_instance::{InstanceAcquire, SingleInstanceGuard};
use rtt_runtime::APP_VERSION;
use rtt_uicommon::hotkey::{HoldEvent, HotkeyHandle};
use rtt_uicommon::inject::{
    ctrl_c_requested, inject_text_guarded, is_shutdown_requested, ConsoleCtrlGuard, InjectError,
    InjectOptions, TargetIdentity,
};

use crate::cli::DictateCliArgs;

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

/// Runs the standalone `rtt dictate` global voice-typing loop until `Ctrl+C`.
pub fn run_dictate_cli(data_dir: &Path, args: &DictateCliArgs) -> Result<(), String> {
    let _instance_guard = match SingleInstanceGuard::acquire(DICTATE_MUTEX_NAME) {
        Ok(InstanceAcquire::Acquired(guard)) => guard,
        Ok(InstanceAcquire::AlreadyRunning) => {
            return Err("rtt dictate is already running.".to_string());
        }
        Err(err) => {
            return Err(format!("Could not initialize single-instance lock: {err}"));
        }
    };

    let api_key = resolve_dictate_key()?;
    let stt_options = load_dictate_options(data_dir, args.to);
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

    let (delivery_tx, delivery_rx) = mpsc::channel::<DeliveryJob>();
    let delivery_stop = app_stop.clone();
    let delivery_worker = thread::Builder::new()
        .name("rtt-dictate-deliver".to_string())
        .spawn(move || run_delivery_loop(delivery_rx, inject_opts, delivery_stop, trigger_held))
        .map_err(|err| format!("Could not spawn delivery worker: {err}"))?;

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
    if args.hold {
        println!(
            "Ready. Focus any terminal or app, hold {} to speak, and release to type. Ctrl+C to quit.",
            args.hotkey
        );
    } else {
        println!(
            "Ready. Focus any terminal or app and press {} to start/stop. Ctrl+C to quit.",
            args.hotkey
        );
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use rtt_runtime::dictate::DictationResult;
    use std::num::{NonZeroIsize, NonZeroU32};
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
}
