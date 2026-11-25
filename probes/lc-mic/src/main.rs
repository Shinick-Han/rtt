//! P-1 probe CLI (`lc-mic`) for inspecting and controlling Windows Live Captions microphone settings.

#![warn(missing_docs)]

mod cli;
mod reg;
mod tree;
mod uia;

use std::env;
use std::process::ExitCode;
use std::time::Duration;

use crate::cli::{parse_args, Command, RegAction};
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
