#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::process::ExitCode;

use mic_drill_analyze::{analyze_dataset, format_report, load_drill_dir};

fn usage() {
    eprintln!("Usage: mic-drill-analyze <drill-dir>");
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let Some(first) = args.next() else {
        usage();
        return ExitCode::from(2);
    };
    if matches!(first.as_str(), "-h" | "--help") {
        usage();
        return ExitCode::SUCCESS;
    }
    if args.next().is_some() {
        eprintln!("error: expected a single drill directory path");
        usage();
        return ExitCode::from(2);
    }

    let dir = PathBuf::from(first);
    match load_drill_dir(&dir) {
        Ok(dataset) => {
            let report = analyze_dataset(&dataset);
            print!("{}", format_report(&report));
            ExitCode::SUCCESS
        }
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::FAILURE
        }
    }
}
