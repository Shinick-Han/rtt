//! P-L1 CLI probe (`lc-lang`) verifying Windows Live Captions registry language switching
//! (`lang-plan` section 4.6).

#![warn(missing_docs)]

mod probe;
mod win32;

use std::env;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use rtt_core::StopToken;

use crate::probe::{
    default_backup_path, restore_from_backup_file, run_probe, DryBackend, ProbeBackend,
    ProbeConfig, MAX_MEDIAN_RESTART_MS,
};
use crate::win32::{clear_ctrl_handler_state, install_ctrl_handler, Win32ProbeBackend};

enum CliAction {
    Help,
    RestoreBackup,
    Run(ProbeConfig),
}

fn usage() -> &'static str {
    "Usage: lc-lang [--dry] [--out <jsonl-path>] [--rounds <N>] [--wait-live-ms <ms>] [--timeout-ms <ms>] [--restore-backup]\n\
     \n\
     Options:\n\
       --dry                Run all 5 P-L1 checks against an in-memory fake backend (no real registry or Live Captions)\n\
       --out <path>         JSONL log file path (default: <OS temp>/rtt-p-l1-<mode>-<ts>-<pid>.jsonl)\n\
       --rounds <N>         Number of close->write->launch timing rounds for Check 3 (default: 5)\n\
       --wait-live-ms <ms>  Wait duration for Check 2 live registry edit (default: 5000 live, 0 dry)\n\
       --timeout-ms <ms>    Per-launch guidance banner timeout in ms (default: 15000)\n\
       --restore-backup     Restore CaptionLanguage from an existing temp backup file and exit\n\
       -h, --help           Show this help\n"
}

fn parse_args<I, S>(args: I) -> Result<CliAction, String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut iter = args.into_iter().map(Into::into);
    let _bin = iter.next();

    let mut dry = false;
    let mut out: Option<PathBuf> = None;
    let mut rounds: Option<usize> = None;
    let mut wait_live_ms: Option<u64> = None;
    let mut timeout_ms: Option<u64> = None;
    let mut restore_backup = false;

    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(CliAction::Help),
            "--dry" => dry = true,
            "--restore-backup" => restore_backup = true,
            "--out" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--out requires a file path".to_string())?;
                out = Some(PathBuf::from(val));
            }
            "--rounds" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--rounds requires an integer".to_string())?;
                let n = val
                    .parse::<usize>()
                    .map_err(|_| format!("invalid --rounds value: {val}"))?;
                if n == 0 {
                    return Err("--rounds must be >= 1".to_string());
                }
                rounds = Some(n);
            }
            "--wait-live-ms" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--wait-live-ms requires milliseconds".to_string())?;
                let ms = val
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --wait-live-ms value: {val}"))?;
                wait_live_ms = Some(ms);
            }
            "--timeout-ms" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--timeout-ms requires milliseconds".to_string())?;
                let ms = val
                    .parse::<u64>()
                    .map_err(|_| format!("invalid --timeout-ms value: {val}"))?;
                timeout_ms = Some(ms);
            }
            other => return Err(format!("unknown argument: {other}\n\n{}", usage())),
        }
    }

    if restore_backup {
        return Ok(CliAction::RestoreBackup);
    }

    let mut cfg = ProbeConfig::defaults(dry);
    if let Some(p) = out {
        cfg.output_path = p;
    }
    if let Some(r) = rounds {
        cfg.rounds = r;
    }
    if let Some(ms) = wait_live_ms {
        cfg.live_edit_wait = Duration::from_millis(ms);
    }
    if let Some(ms) = timeout_ms {
        cfg.launch_timeout = Duration::from_millis(ms);
    }
    Ok(CliAction::Run(cfg))
}

fn main() -> ExitCode {
    let action = match parse_args(env::args()) {
        Ok(a) => a,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(2);
        }
    };

    match action {
        CliAction::Help => {
            print!("{}", usage());
            ExitCode::SUCCESS
        }
        CliAction::RestoreBackup => {
            let backend = match Win32ProbeBackend::new() {
                Ok(b) => b,
                Err(err) => {
                    eprintln!("init error: {err}");
                    return ExitCode::from(1);
                }
            };
            let bp = default_backup_path();
            match restore_from_backup_file(&backend, &bp) {
                Ok(val) => {
                    println!("restored CaptionLanguage = {val:?}");
                    ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("restore error: {err}");
                    ExitCode::from(1)
                }
            }
        }
        CliAction::Run(cfg) => {
            let stop = StopToken::new();
            let outcome = if cfg.dry {
                let mut backend = DryBackend::new(Some("en-US".to_string()));
                run_probe(&mut backend, &cfg, &stop)
            } else {
                let mut backend = match Win32ProbeBackend::new() {
                    Ok(b) => b,
                    Err(err) => {
                        eprintln!("init error: {err}");
                        return ExitCode::from(1);
                    }
                };
                let orig = match backend.read_registry() {
                    Ok(v) => v,
                    Err(err) => {
                        eprintln!("registry read error: {err}");
                        return ExitCode::from(1);
                    }
                };
                if let Err(err) = install_ctrl_handler(stop.clone(), orig, cfg.backup_path.clone())
                {
                    eprintln!("warning: could not install Ctrl+C handler: {err}");
                }
                let res = run_probe(&mut backend, &cfg, &stop);
                clear_ctrl_handler_state();
                res
            };

            match outcome {
                Ok(summary) => {
                    println!(
                        "mode={} overall={} check1={} check2_live_changed={} check2_persisted_after_close={} check3_median_ms={} (limit<={}) check3={} check4_onscreen={} check4={} check5={} restored={} log={}",
                        if cfg.dry { "dry" } else { "live" },
                        if summary.overall_passed { "PASS" } else { "FAIL" },
                        summary.check1_passed,
                        summary.check2_changed_while_running,
                        summary.check2_persisted_after_close,
                        summary.check3_median_ms,
                        MAX_MEDIAN_RESTART_MS,
                        summary.check3_passed,
                        summary.check4_onscreen_count,
                        summary.check4_passed,
                        summary.check5_passed,
                        summary.restored_ok,
                        summary.output_path.display()
                    );
                    if summary.overall_passed {
                        ExitCode::SUCCESS
                    } else {
                        ExitCode::from(1)
                    }
                }
                Err(err) => {
                    eprintln!("probe error: {err}");
                    ExitCode::from(1)
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_parses_dry_and_custom_flags() {
        let act = parse_args(["lc-lang", "--dry", "--rounds", "3", "--wait-live-ms", "10"])
            .expect("parse");
        let CliAction::Run(cfg) = act else {
            panic!("expected Run");
        };
        assert!(cfg.dry);
        assert_eq!(cfg.rounds, 3);
        assert_eq!(cfg.live_edit_wait, Duration::from_millis(10));
        assert!(cfg.backup_path.is_none());
    }
}
