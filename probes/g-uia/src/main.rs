//! Gate G-UIA measurement probe for reading Windows Live Captions via UI Automation.

mod metrics;
mod stats;
mod uia;

use std::env;
use std::process::ExitCode;
use std::thread;
use std::time::{Duration, Instant};

use crate::metrics::{current_cpu_times, current_memory};
use crate::stats::{cpu_percent_of_one_core, evaluate_gate, ReadStats};
use crate::uia::LiveCaptionsSession;

/// Parsed command-line configuration for the G-UIA probe.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Config {
    duration_secs: u64,
    interval_ms: u64,
    startup_timeout_secs: u64,
    check_minimized: bool,
    minimize_during_poll: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            duration_secs: 300,
            interval_ms: 50,
            startup_timeout_secs: 15,
            check_minimized: true,
            minimize_during_poll: true,
        }
    }
}

fn parse_args<I, S>(args: I) -> Result<Config, String>
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut cfg = Config::default();
    let mut iter = args.into_iter().skip(1);

    while let Some(arg) = iter.next() {
        match arg.as_ref() {
            "--duration-secs" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--duration-secs requires a value".to_string())?;
                cfg.duration_secs = val
                    .as_ref()
                    .parse::<u64>()
                    .map_err(|e| format!("invalid --duration-secs: {e}"))?;
            }
            "--interval-ms" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--interval-ms requires a value".to_string())?;
                cfg.interval_ms = val
                    .as_ref()
                    .parse::<u64>()
                    .map_err(|e| format!("invalid --interval-ms: {e}"))?;
                if cfg.interval_ms == 0 {
                    return Err("--interval-ms must be greater than 0".to_string());
                }
            }
            "--startup-timeout-secs" => {
                let val = iter
                    .next()
                    .ok_or_else(|| "--startup-timeout-secs requires a value".to_string())?;
                cfg.startup_timeout_secs = val
                    .as_ref()
                    .parse::<u64>()
                    .map_err(|e| format!("invalid --startup-timeout-secs: {e}"))?;
            }
            "--no-check-minimized" => {
                cfg.check_minimized = false;
            }
            "--check-minimized" => {
                cfg.check_minimized = true;
            }
            "--no-minimize-during-poll" => {
                cfg.minimize_during_poll = false;
            }
            other => {
                return Err(format!("unknown argument: {other}"));
            }
        }
    }

    Ok(cfg)
}

fn run_probe(cfg: &Config) -> Result<bool, String> {
    let process_wall_start = Instant::now();
    let startup_timeout = Duration::from_secs(cfg.startup_timeout_secs);

    let (mut session, startup) = LiveCaptionsSession::connect(startup_timeout)?;
    let capabilities = session.inspect_capabilities();

    let min_report = if cfg.check_minimized {
        Some(session.check_minimized_behavior(cfg.minimize_during_poll))
    } else {
        None
    };

    let poll_duration = Duration::from_secs(cfg.duration_secs);
    let interval = Duration::from_millis(cfg.interval_ms);
    let expected_samples = ((cfg.duration_secs * 1000) / cfg.interval_ms) as usize + 16;
    let mut stats = ReadStats::with_capacity(expected_samples);

    let mem_start = current_memory()?;
    let cpu_start = current_cpu_times()?;
    let poll_start = Instant::now();
    let poll_deadline = poll_start + poll_duration;
    let mut next_tick = poll_start;

    while Instant::now() < poll_deadline {
        let read_start = Instant::now();
        match session.read_cached_or_reacquire() {
            Ok((text, reacquired)) => {
                let elapsed_us = read_start.elapsed().as_micros() as u64;
                if reacquired {
                    stats.record_reacquire();
                }
                stats.record_success(&text, elapsed_us);
            }
            Err(_) => {
                stats.record_reacquire();
                stats.record_failure();
            }
        }

        next_tick += interval;
        let now = Instant::now();
        if next_tick > now {
            let sleep_for = (next_tick - now).min(poll_deadline.saturating_duration_since(now));
            if !sleep_for.is_zero() {
                thread::sleep(sleep_for);
            }
        } else {
            next_tick = now;
        }
    }

    let poll_wall_ms = poll_start.elapsed().as_secs_f64() * 1000.0;
    let cpu_end = current_cpu_times()?;
    let mem_end = current_memory()?;
    let total_wall_ms = process_wall_start.elapsed().as_secs_f64() * 1000.0;

    let poll_cpu = cpu_end.saturating_sub(cpu_start);
    let poll_cpu_pct = cpu_percent_of_one_core(poll_cpu.total_ms(), poll_wall_ms);
    let total_cpu_pct = cpu_percent_of_one_core(cpu_end.total_ms(), total_wall_ms);
    let pass = evaluate_gate(stats.successes, stats.attempts, poll_cpu_pct);

    println!("=== G-UIA Probe Report ===");
    println!("launched_by_us: {}", startup.launched_by_us);
    println!("initially_minimized: {}", startup.initially_minimized);
    println!("window_found_ms: {:.2}", startup.window_found_ms);
    println!("element_found_ms: {:.2}", startup.element_found_ms);
    println!("first_read_ms: {:.2}", startup.first_read_ms);
    println!("first_read_len_bytes: {}", startup.first_read_len);
    println!("first_read_name_kind: {}", startup.first_read_kind);

    match capabilities {
        Ok(cap) => {
            println!("uia_control_type_id: {}", cap.control_type_id);
            println!("uia_text_pattern_available: {}", cap.text_pattern_available);
            println!(
                "uia_text_pattern2_available: {}",
                cap.text_pattern2_available
            );
            println!(
                "uia_value_pattern_available: {}",
                cap.value_pattern_available
            );
            println!("uia_live_setting: {}", cap.live_setting);
            println!("uia_is_offscreen: {}", cap.is_offscreen);
        }
        Err(err) => {
            println!("uia_capabilities_error: {err}");
        }
    }

    if let Some(m) = min_report {
        println!("minimized_check_ran: {}", m.ran);
        if m.ran {
            println!(
                "minimized_check_normal: {}/{} (avg_ms={:?})",
                m.normal_successes, m.normal_attempts, m.normal_avg_ms
            );
            println!("minimized_check_confirmed_iconic: {}", m.confirmed_iconic);
            println!(
                "minimized_check_minimized: {}/{} (avg_ms={:?})",
                m.minimized_successes, m.minimized_attempts, m.minimized_avg_ms
            );
            println!(
                "minimized_check_minimized_is_offscreen: {:?}",
                m.minimized_is_offscreen
            );
            println!("minimized_check_minimized_len: {:?}", m.minimized_len);
            println!("minimized_check_minimized_kind: {:?}", m.minimized_kind);
            println!(
                "minimized_check_restored: {}/{}",
                m.restored_successes, m.restored_attempts
            );
            println!(
                "poll_window_kept_minimized: {}",
                cfg.minimize_during_poll && session.launched_by_us()
            );
        }
    }

    println!("poll_duration_target_secs: {}", cfg.duration_secs);
    println!("poll_interval_ms: {}", cfg.interval_ms);
    println!("poll_wall_ms: {:.2}", poll_wall_ms);
    println!("read_attempts: {}", stats.attempts);
    println!("read_successes: {}", stats.successes);
    println!("read_failures: {}", stats.failures);
    println!("element_reacquires: {}", stats.reacquires);
    println!("text_changes: {}", stats.text_changes);
    println!("text_len_min_bytes: {:?}", stats.min_len);
    println!("text_len_max_bytes: {:?}", stats.max_len);
    println!("text_len_last_bytes: {:?}", stats.last_len);
    println!("poll_first_name_kind: {:?}", stats.first_name_kind);
    println!("poll_last_name_kind: {:?}", stats.last_name_kind);
    println!(
        "poll_name_kind_counts: empty={} whitespace={} guidance={} non_empty={}",
        stats.empty_reads, stats.whitespace_reads, stats.guidance_reads, stats.non_empty_reads
    );

    if let Some(lat) = stats.latency_summary() {
        println!("read_latency_avg_ms: {:.3}", lat.avg_ms);
        println!("read_latency_p50_ms: {:.3}", lat.p50_ms);
        println!("read_latency_p95_ms: {:.3}", lat.p95_ms);
        println!("read_latency_p99_ms: {:.3}", lat.p99_ms);
        println!("read_latency_max_ms: {:.3}", lat.max_ms);
    }

    println!("poll_cpu_kernel_ms: {:.3}", poll_cpu.kernel_ms());
    println!("poll_cpu_user_ms: {:.3}", poll_cpu.user_ms());
    println!("poll_cpu_total_ms: {:.3}", poll_cpu.total_ms());
    println!("poll_cpu_percent_1core: {:.4}%", poll_cpu_pct);
    println!("process_total_wall_ms: {:.2}", total_wall_ms);
    println!("process_total_cpu_ms: {:.3}", cpu_end.total_ms());
    println!("process_total_cpu_percent_1core: {:.4}%", total_cpu_pct);
    println!(
        "working_set_start_mb: {:.2}",
        mem_start.working_set_bytes as f64 / (1024.0 * 1024.0)
    );
    println!(
        "working_set_end_mb: {:.2}",
        mem_end.working_set_bytes as f64 / (1024.0 * 1024.0)
    );
    println!(
        "working_set_peak_mb: {:.2}",
        mem_end.peak_working_set_bytes as f64 / (1024.0 * 1024.0)
    );
    println!(
        "private_bytes_end_mb: {:.2}",
        mem_end.private_bytes as f64 / (1024.0 * 1024.0)
    );
    println!("gate_verdict: {}", if pass { "PASS" } else { "FAIL" });
    println!("will_close_live_captions: {}", session.launched_by_us());

    Ok(pass)
}

fn main() -> ExitCode {
    let cfg = match parse_args(env::args()) {
        Ok(cfg) => cfg,
        Err(err) => {
            eprintln!("argument error: {err}");
            return ExitCode::from(2);
        }
    };

    match run_probe(&cfg) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(err) => {
            eprintln!("probe error: {err}");
            ExitCode::from(1)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_args_defaults_and_overrides() {
        let default_cfg = parse_args(["g-uia"]).unwrap();
        assert_eq!(default_cfg.duration_secs, 300);
        assert_eq!(default_cfg.interval_ms, 50);
        assert_eq!(default_cfg.startup_timeout_secs, 15);
        assert!(default_cfg.check_minimized);

        let custom = parse_args([
            "g-uia",
            "--duration-secs",
            "10",
            "--interval-ms",
            "25",
            "--startup-timeout-secs",
            "20",
            "--no-check-minimized",
        ])
        .unwrap();
        assert_eq!(custom.duration_secs, 10);
        assert_eq!(custom.interval_ms, 25);
        assert_eq!(custom.startup_timeout_secs, 20);
        assert!(!custom.check_minimized);
    }

    #[test]
    fn parse_args_rejects_zero_interval_and_unknown_flag() {
        assert!(parse_args(["g-uia", "--interval-ms", "0"]).is_err());
        assert!(parse_args(["g-uia", "--unknown"]).is_err());
    }
}
