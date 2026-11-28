#![forbid(unsafe_code)]

//! RTT terminal executable (`rtt`).

use std::process::ExitCode;
use std::sync::Arc;

use log::LevelFilter;
use rtt_captions::LiveCaptionsSource;
use rtt_llm::KeySource;
use rtt_runtime::logging::init_file_logger;
use rtt_runtime::single_instance::{InstanceAcquire, SingleInstanceGuard};
use rtt_runtime::{resolve_data_dir, CredentialKeyStore, APP_VERSION};
use rtt_tui::{is_stdout_terminal, parse_cli_args, resolve_theme, run_tui_app, TuiLaunchConfig};

/// Error line written to stderr when another RTT instance holds the single-instance lock.
const ALREADY_RUNNING_MESSAGE: &str = "RTT is already running.";

/// Error line written to stderr when stdout is not attached to a terminal.
const NOT_A_TERMINAL_MESSAGE: &str = "Standard output is not a terminal. Run rtt in a terminal.";

fn main() -> ExitCode {
    let cli = match parse_cli_args(std::env::args().skip(1)) {
        Ok(parsed) => parsed,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::FAILURE;
        }
    };

    if cli.help {
        print!("{}", rtt_tui::cli::help_text());
        return ExitCode::SUCCESS;
    }

    if cli.version {
        println!("rtt {APP_VERSION}");
        return ExitCode::SUCCESS;
    }

    if cli.merge_reviews {
        let data_dir = resolve_data_dir();
        let loaded = rtt_store::load_config(&data_dir);
        let store = rtt_notes::ReviewStore::new(data_dir);
        let settings = rtt_core::SharedNotesSettings::new(loaded.config.notes_settings());
        let queue = rtt_notes::ReviewQueue::new(store, settings);
        let mut stdout = std::io::stdout().lock();
        return match rtt_notes::run_merge_reviews(&queue, &mut stdout) {
            Ok(true) => ExitCode::SUCCESS,
            Ok(false) => ExitCode::FAILURE,
            Err(err) => {
                eprintln!("failed to write review merge output: {err}");
                ExitCode::FAILURE
            }
        };
    }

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
            eprintln!("Could not initialize single-instance lock: {err}");
            return ExitCode::FAILURE;
        }
    };

    let data_dir = resolve_data_dir();
    let log_path = data_dir.join("rtt.log");
    if let Err(err) = init_file_logger(&log_path, LevelFilter::Info) {
        eprintln!("Could not initialize log file: {err}");
    }

    // Resolve theme once BEFORE entering raw mode / alternate screen (R3-2).
    let resolution = resolve_theme(cli.theme);
    resolution.log_info();

    log::info!(
        target: "rtt_tui",
        "starting rtt (mode_override={:?}, mic_override={:?}, from_override={:?}, to_override={:?}, has_play_file={})",
        cli.mode.map(|m| m.as_str()),
        cli.mic.map(|m| m.as_str()),
        cli.from.map(|l| l.tag()),
        cli.to.map(|l| l.code()),
        cli.play_file.is_some()
    );

    let launch = TuiLaunchConfig {
        theme: resolution.theme,
        mode_override: cli.mode,
        mic_override: cli.mic,
        to_override: cli.to,
        from_override: cli.from,
        play_file: cli.play_file,
    };

    match run_tui_app(
        &data_dir,
        Arc::new(CredentialKeyStore),
        KeySource::System,
        launch,
        |config, clock, mic_switch, locale_switch| {
            Box::new(
                LiveCaptionsSource::from_config(config)
                    .with_clock(clock)
                    .with_mic_switch(mic_switch)
                    .with_locale_switch(locale_switch),
            )
        },
    ) {
        Ok(()) => {
            log::info!(target: "rtt_tui", "rtt exited cleanly");
            ExitCode::SUCCESS
        }
        Err(err) => {
            log::error!(target: "rtt_tui", "rtt exited with error: {err}");
            eprintln!("rtt exited with error: {err}");
            ExitCode::FAILURE
        }
    }
}
