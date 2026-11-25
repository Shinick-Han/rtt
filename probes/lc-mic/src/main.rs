//! P-1 probe CLI (`lc-mic`) for inspecting Windows Live Captions UIA settings trees.

#![warn(missing_docs)]

mod cli;
mod tree;
mod uia;

use std::env;
use std::process::ExitCode;
use std::time::Duration;

use crate::cli::{parse_args, Command};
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
    }
}
