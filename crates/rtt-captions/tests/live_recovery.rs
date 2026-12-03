//! Manual/ignored A1.5 integration test verifying recovery within 30s after `LiveCaptions.exe`
//! is force-terminated.
//!
//! Run manually only when the user is not actively using Windows Live Captions:
//!   cargo test -p rtt-captions --test live_recovery -- --ignored --nocapture

use std::process::Command;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use rtt_captions::{find_live_captions_window, LiveCaptionsConfig, LiveCaptionsSource};
use rtt_core::{CaptionEvent, CaptionSource, SourceStatus, StopToken};
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

struct StopOnDrop {
    stop: StopToken,
    handle: Option<JoinHandle<()>>,
}

impl StopOnDrop {
    fn stop_and_join(mut self) -> Duration {
        let started = Instant::now();
        self.stop.stop();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        started.elapsed()
    }
}

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.stop.stop();
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn format_statuses(events: &[(Instant, CaptionEvent)]) -> Vec<String> {
    events
        .iter()
        .filter_map(|(_, ev)| match ev {
            CaptionEvent::Status(s) => Some(format!("{s:?}")),
            CaptionEvent::Sentence(_) | CaptionEvent::AudioBilled { .. } => None,
        })
        .collect()
}

#[test]
#[ignore = "launches and force-kills LiveCaptions.exe; run manually only when user has no active Live Captions"]
fn recovers_ready_within_30s_after_forced_kill_a1_5() {
    assert!(
        find_live_captions_window().is_none(),
        "Refusing to run A1.5 test because a pre-existing LiveCaptionsDesktopWindow is open"
    );

    let cfg = LiveCaptionsConfig {
        poll_interval_ms: 50,
        hide_live_captions: true,
        ..LiveCaptionsConfig::default()
    };
    let source = Box::new(LiveCaptionsSource::new(cfg));
    let events = Arc::new(Mutex::new(Vec::<(Instant, CaptionEvent)>::new()));
    let sink_events = Arc::clone(&events);
    let stop = StopToken::new();

    let handle = thread::spawn({
        let stop = stop.clone();
        move || {
            source.run(
                Box::new(move |ev| {
                    sink_events.lock().expect("lock").push((Instant::now(), ev));
                }),
                stop,
            );
        }
    });
    let guard = StopOnDrop {
        stop,
        handle: Some(handle),
    };

    // Wait up to 20s for initial Ready.
    let wait_start = Instant::now();
    while wait_start.elapsed() < Duration::from_secs(20) {
        let ready = events
            .lock()
            .expect("lock")
            .iter()
            .any(|(_, e)| matches!(e, CaptionEvent::Status(SourceStatus::Ready)));
        if ready {
            break;
        }
        thread::sleep(Duration::from_millis(50));
    }

    let statuses_before_kill = format_statuses(&events.lock().expect("lock"));
    let initial_ready_count = events
        .lock()
        .expect("lock")
        .iter()
        .filter(|(_, e)| matches!(e, CaptionEvent::Status(SourceStatus::Ready)))
        .count();
    assert_eq!(
        initial_ready_count, 1,
        "expected initial Ready status, observed statuses={statuses_before_kill:?}"
    );

    // Force-kill only the LiveCaptions.exe PID owning the window we launched.
    let hwnd = find_live_captions_window().expect("LiveCaptionsDesktopWindow should exist");
    let mut pid: u32 = 0;
    // SAFETY: `hwnd` is a live top-level window handle and `pid` is a valid stack local.
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    assert!(pid > 0, "expected valid LiveCaptions.exe PID");

    let killed_at = Instant::now();
    let status = Command::new("taskkill")
        .args(["/F", "/PID", &pid.to_string()])
        .status()
        .expect("taskkill invocation");
    assert!(status.success(), "taskkill failed with {status}");

    // Wait up to 30s for Lost -> second Ready.
    let mut lost_at: Option<Instant> = None;
    let mut recovered_at: Option<Instant> = None;
    while killed_at.elapsed() < Duration::from_secs(30) {
        let evs = events.lock().expect("lock");
        let mut ready_seen = 0usize;
        for (at, ev) in evs.iter() {
            match ev {
                CaptionEvent::Status(SourceStatus::Lost { .. }) if lost_at.is_none() => {
                    lost_at = Some(*at);
                }
                CaptionEvent::Status(SourceStatus::Ready) => {
                    ready_seen += 1;
                    if ready_seen == 2 {
                        recovered_at = Some(*at);
                        break;
                    }
                }
                _ => {}
            }
        }
        if recovered_at.is_some() {
            break;
        }
        drop(evs);
        thread::sleep(Duration::from_millis(50));
    }

    let statuses_final = format_statuses(&events.lock().expect("lock"));
    let shutdown_elapsed = guard.stop_and_join();

    let lost = lost_at.unwrap_or_else(|| {
        panic!("expected SourceStatus::Lost after forced kill, statuses={statuses_final:?}")
    });
    let recovered = recovered_at.unwrap_or_else(|| {
        panic!("expected second SourceStatus::Ready within 30s, statuses={statuses_final:?}")
    });
    let lost_ms = lost.saturating_duration_since(killed_at).as_millis();
    let recovery_ms = recovered.saturating_duration_since(killed_at).as_millis();

    println!(
        "A1.5 PASS: detected_lost_ms={lost_ms} recovered_ready_ms={recovery_ms} shutdown_ms={}",
        shutdown_elapsed.as_millis()
    );
    assert!(recovery_ms <= 30_000, "recovery took {recovery_ms}ms > 30s");
    assert!(
        find_live_captions_window().is_none(),
        "expected our launched LiveCaptions.exe to close cleanly on stop"
    );
}
