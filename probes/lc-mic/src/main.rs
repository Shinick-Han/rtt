//! P-1 probe CLI (`lc-mic`) for inspecting and controlling Windows Live Captions microphone settings.

#![warn(missing_docs)]

mod cli;
mod mic;
mod reg;
mod tree;
mod uia;

use std::env;
use std::process::ExitCode;
use std::time::Duration;

use crate::cli::{parse_args, Command, RegAction};
use crate::mic::{on_off, run_mic_get, run_mic_set};
use crate::reg::{default_backup_path, run_reg_get, run_reg_restore, run_reg_set, Win32RegBackend};
use crate::tree::run_dump_with_backend;
use crate::uia::Win32ProbeBackend;

fn main() -> ExitCode {
    let cmd = match parse_args(env::args()) {
        Ok(cmd) => cmd,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };

    match cmd {
        Command::Dump {
            invokes,
            hide,
            wait_ms,
        } => {
            let mut backend = match Win32ProbeBackend::attach(hide, Duration::from_millis(wait_ms))
            {
                Ok(b) => b,
                Err(err) => {
                    eprintln!("attach error: {err}");
                    return ExitCode::from(1);
                }
            };
            match run_dump_with_backend(&mut backend, &invokes) {
                Ok(report) => {
                    print!("{report}");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("dump error: {err}");
                    ExitCode::from(1)
                }
            }
        }
        Command::Get {
            hide,
            hide_strategy,
            wait_ms,
        } => {
            let wait = Duration::from_millis(wait_ms);
            let mut backend = match Win32ProbeBackend::attach(hide, wait) {
                Ok(b) => b,
                Err(err) => {
                    eprintln!("attach error: {err}");
                    return ExitCode::from(1);
                }
            };
            match run_mic_get(&mut backend, hide_strategy, wait) {
                Ok(outcome) => {
                    println!(
                        "mic={} elapsed_ms={} hide={} strategy={} mic_error_tip={}",
                        on_off(outcome.enabled),
                        outcome.elapsed.as_millis(),
                        hide,
                        hide_strategy,
                        if outcome.mic_error_tip_visible {
                            "visible"
                        } else {
                            "hidden"
                        }
                    );
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("get error: {err}");
                    ExitCode::from(1)
                }
            }
        }
        Command::Set {
            on,
            hide,
            hide_strategy,
            wait_ms,
        } => {
            let wait = Duration::from_millis(wait_ms);
            let mut backend = match Win32ProbeBackend::attach(hide, wait) {
                Ok(b) => b,
                Err(err) => {
                    eprintln!("attach error: {err}");
                    return ExitCode::from(1);
                }
            };
            match run_mic_set(&mut backend, on, hide_strategy, wait) {
                Ok(outcome) => {
                    println!(
                        "before={} after={} toggled={} elapsed_ms={} hide={} strategy={} mic_error_tip={}",
                        on_off(outcome.before),
                        on_off(outcome.after),
                        outcome.toggled,
                        outcome.elapsed.as_millis(),
                        hide,
                        hide_strategy,
                        if outcome.mic_error_tip_visible {
                            "visible"
                        } else {
                            "hidden"
                        }
                    );
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("set error: {err}");
                    ExitCode::from(1)
                }
            }
        }
        Command::Reg { action, hide: _ } => {
            let mut backend = Win32RegBackend;
            let backup = default_backup_path();
            let result = match action {
                RegAction::Get => run_reg_get(&mut backend),
                RegAction::Set(val) => run_reg_set(&mut backend, val, &backup),
                RegAction::Restore => run_reg_restore(&mut backend, &backup),
            };
            match result {
                Ok(out) => {
                    print!("{out}");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("reg error: {err}");
                    ExitCode::from(1)
                }
            }
        }
    }
}
