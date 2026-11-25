#![forbid(unsafe_code)]

//! RTT terminal executable (`rtt-tui`) sharing the engine and single-instance lock with `rtt`.

use std::process::ExitCode;

use log::LevelFilter;
use rtt_captions::LiveCaptionsSource;
use rtt_llm::KeySource;
use rtt_runtime::logging::init_file_logger;
use rtt_runtime::resolve_data_dir;
use rtt_runtime::single_instance::{InstanceAcquire, SingleInstanceGuard};
use rtt_tui::{is_stdout_terminal, parse_theme_from_args, resolve_theme, run_tui_app};

/// Error line written to stderr when another RTT instance holds the single-instance lock.
const ALREADY_RUNNING_MESSAGE: &str = "RTT가 이미 실행 중입니다.";

/// Error line written to stderr when stdout is not attached to a terminal.
const NOT_A_TERMINAL_MESSAGE: &str = "표준 출력이 터미널이 아닙니다. 터미널에서 실행해 주세요.";

fn main() -> ExitCode {
    let theme_choice = match parse_theme_from_args(std::env::args().skip(1), false) {
        Ok(choice) => choice,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::FAILURE;
        }
    };

    if !is_stdout_terminal() {
        eprintln!("{NOT_A_TERMINAL_MESSAGE}");
        return ExitCode::FAILURE;
    }

    let _instance_guard = match SingleInstanceGuard::acquire_default() {
        Ok(InstanceAcquire::Acquired(guard)) => guard,
        Ok(InstanceAcquire::AlreadyRunning) => {
            eprintln!("{ALREADY_RUNNING_MESSAGE}");
            return ExitCode::FAILURE;
        }
        Err(err) => {
            eprintln!("RTT 단일 실행 잠금 초기화 실패: {err}");
            return ExitCode::FAILURE;
        }
    };

    let data_dir = resolve_data_dir();
    let log_path = data_dir.join("rtt.log");
    if let Err(err) = init_file_logger(&log_path, LevelFilter::Info) {
        eprintln!("RTT 로그 초기화 실패: {err}");
    }

    // Resolve theme once BEFORE entering raw mode / alternate screen (R3-2).
    let resolution = resolve_theme(theme_choice);
    resolution.log_info();

    log::info!(
        target: "rtt_tui",
        "starting rtt-tui (data_dir={})",
        data_dir.display()
    );

    match run_tui_app(&data_dir, KeySource::System, resolution.theme, |config| {
        Box::new(LiveCaptionsSource::from_config(config))
    }) {
        Ok(()) => {
            log::info!(target: "rtt_tui", "rtt-tui exited cleanly");
            ExitCode::SUCCESS
        }
        Err(err) => {
            log::error!(target: "rtt_tui", "rtt-tui exited with error: {err}");
            eprintln!("rtt-tui 종료 오류: {err}");
            ExitCode::FAILURE
        }
    }
}
