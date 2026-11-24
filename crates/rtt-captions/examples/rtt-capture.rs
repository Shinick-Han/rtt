//! Example binary (`rtt-capture`) that records raw Windows Live Captions snapshots as JSONL
//! (`{"t_ms": 0, "text": "..."}`) for offline fixture authoring and testing (T1.7).
//!
//! Usage:
//!   cargo run -p rtt-captions --example rtt-capture -- --out capture.snapshots.jsonl --duration-secs 120
//!   cargo run -p rtt-captions --example rtt-capture -- --dump-tree
//!
//! Safety note:
//! - If `LiveCaptions.exe` is already running, this tool operates read-only and never hides,
//!   moves, or closes the user's existing window.
//! - Only a `LiveCaptions.exe` instance launched by this tool is closed on exit.

use std::env;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use rtt_captions::{
    find_live_captions_window, LiveCaptionsController, SnapshotRecord, UiaCaptionReader,
};
use rtt_core::StopToken;

#[derive(Debug)]
struct Args {
    out_path: Option<PathBuf>,
    duration_secs: u64,
    interval_ms: u64,
    startup_timeout_secs: u64,
    dump_tree: bool,
    attach_only: bool,
}

impl Default for Args {
    fn default() -> Self {
        Self {
            out_path: None,
            duration_secs: 120,
            interval_ms: 50,
            startup_timeout_secs: 15,
            dump_tree: false,
            attach_only: false,
        }
    }
}

fn parse_args<I, S>(args: I) -> Result<Args, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut cfg = Args::default();
    let mut iter = args.into_iter().skip(1);

    while let Some(arg) = iter.next() {
        match arg.as_ref() {
            "--out" => {
                let path = iter
                    .next()
                    .ok_or_else(|| "--out requires a file path".to_string())?;
                cfg.out_path = Some(PathBuf::from(path.as_ref()));
            }
            "--duration-secs" => {
                let v = iter
                    .next()
                    .ok_or_else(|| "--duration-secs requires a value".to_string())?;
                cfg.duration_secs = v
                    .as_ref()
                    .parse::<u64>()
                    .map_err(|e| format!("invalid --duration-secs: {e}"))?;
            }
            "--interval-ms" => {
                let v = iter
                    .next()
                    .ok_or_else(|| "--interval-ms requires a value".to_string())?;
                cfg.interval_ms = v
                    .as_ref()
                    .parse::<u64>()
                    .map_err(|e| format!("invalid --interval-ms: {e}"))?;
                if cfg.interval_ms == 0 {
                    return Err("--interval-ms must be > 0".to_string());
                }
            }
            "--startup-timeout-secs" => {
                let v = iter
                    .next()
                    .ok_or_else(|| "--startup-timeout-secs requires a value".to_string())?;
                cfg.startup_timeout_secs = v
                    .as_ref()
                    .parse::<u64>()
                    .map_err(|e| format!("invalid --startup-timeout-secs: {e}"))?;
            }
            "--dump-tree" => {
                cfg.dump_tree = true;
            }
            "--attach-only" => {
                cfg.attach_only = true;
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
    }
    Ok(cfg)
}

fn run(cfg: &Args) -> Result<(), String> {
    let stop = StopToken::new();
    let timeout = Duration::from_secs(cfg.startup_timeout_secs);

    let (_controller_guard, initial_hwnd) = if cfg.attach_only {
        let hwnd = find_live_captions_window()
            .ok_or_else(|| "LiveCaptionsDesktopWindow not found (--attach-only)".to_string())?;
        (None, hwnd)
    } else {
        let controller =
            LiveCaptionsController::attach_or_launch(timeout, &stop).map_err(|e| e.to_string())?;
        let hwnd = controller.hwnd();
        (Some(controller), hwnd)
    };
    let mut reader = UiaCaptionReader::new().map_err(|e| e.to_string())?;

    if cfg.dump_tree {
        let ids = reader
            .dump_automation_ids(initial_hwnd)
            .map_err(|e| e.to_string())?;
        for id in ids {
            println!("{id}");
        }
        return Ok(());
    }

    let (hwnd, initial) = reader
        .wait_for_first_read(initial_hwnd, timeout, &stop)
        .map_err(|e| e.to_string())?;

    let mut writer: Box<dyn Write> = match &cfg.out_path {
        Some(path) => {
            let file = File::create(path)
                .map_err(|e| format!("failed to create {}: {e}", path.display()))?;
            Box::new(BufWriter::new(file))
        }
        None => Box::new(BufWriter::new(io::stdout())),
    };

    let start = Instant::now();
    let deadline = start + Duration::from_secs(cfg.duration_secs);
    let interval = Duration::from_millis(cfg.interval_ms);

    let mut last_text = initial.clone();
    write_record(&mut *writer, 0, &initial)?;

    let mut next_tick = start + interval;
    while Instant::now() < deadline {
        let now = Instant::now();
        if next_tick > now {
            thread::sleep((next_tick - now).min(deadline.saturating_duration_since(now)));
        }
        if Instant::now() >= deadline {
            break;
        }

        if let Ok(text) = reader.read_text(hwnd) {
            if text != last_text {
                let t_ms = start.elapsed().as_millis() as u64;
                write_record(&mut *writer, t_ms, &text)?;
                let _ = writer.flush();
                last_text = text;
            }
        }
        next_tick += interval;
    }

    writer
        .flush()
        .map_err(|e| format!("failed to flush output: {e}"))?;
    Ok(())
}

fn write_record(writer: &mut dyn Write, t_ms: u64, text: &str) -> Result<(), String> {
    let rec = SnapshotRecord {
        t_ms,
        text: text.to_string(),
    };
    let line = serde_json::to_string(&rec).map_err(|e| format!("json serialize error: {e}"))?;
    writeln!(writer, "{line}").map_err(|e| format!("write error: {e}"))
}

fn main() -> ExitCode {
    let cfg = match parse_args(env::args()) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("argument error: {err}");
            return ExitCode::from(2);
        }
    };

    match run(&cfg) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("rtt-capture error: {err}");
            ExitCode::from(1)
        }
    }
}
