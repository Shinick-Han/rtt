//! `rtt usage` report built from `usage.json` (`docs/usage-visibility-plan.md` 3.2).

use std::collections::BTreeMap;
use std::path::Path;

use rtt_core::{Clock, SystemClock};
use rtt_store::{format_date, load_usage_strict, local_utc_offset, timestamp_to_offset_datetime};
use time::{Date, Duration, Month};

const RECENT_DAYS: usize = 7;
const BAR_WIDTH: f64 = 16.0;

/// Usage summary ready to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageReport {
    /// Report for stdout, at most 80 columns wide and ending with one newline.
    pub text: String,
    /// Warnings about `usage.json` entries that were left out of the report.
    pub notices: Vec<String>,
}

/// Reads `<data_dir>/usage.json` and formats it as of the current local date.
///
/// A missing file is an empty report. A file that cannot be read or parsed is an error naming it.
pub fn format_usage_report_for_data_dir(data_dir: &Path) -> Result<UsageReport, String> {
    let loaded = load_usage_strict(data_dir).map_err(|err| {
        let path = data_dir.join("usage.json");
        format!("Could not read {}: {err}", path.display())
    })?;
    let today = timestamp_to_offset_datetime(SystemClock.now(), local_utc_offset()).date();
    Ok(format_usage_report(&loaded.days, today, loaded.notices))
}

/// Formats `days` (`YYYY-MM-DD` to USD) as of `today`.
///
/// Keys that are not dates or lie after `today` are left out and counted in the notices, which
/// follow the given `notices`.
#[must_use]
pub fn format_usage_report(
    days: &BTreeMap<String, f64>,
    today: Date,
    mut notices: Vec<String>,
) -> UsageReport {
    let (mut invalid, mut future) = (0usize, 0usize);
    // In date order, because the keys are.
    let mut past: Vec<(Date, f64)> = Vec::new();
    for (key, usd) in days {
        match parse_day(key) {
            None => invalid += 1,
            Some(date) if date > today => future += 1,
            Some(date) => past.push((date, *usd)),
        }
    }
    for (count, kind) in [(invalid, "invalid"), (future, "future")] {
        if count > 0 {
            notices.push(format!(
                "Skipped {count} {kind} date entries in usage.json."
            ));
        }
    }

    // `sum()` of no floats is -0.0, which would print as `$-0.0000`.
    let total_since = |start: Date| {
        past.iter()
            .filter(|(date, _)| *date >= start)
            .fold(0.0_f64, |total, (_, usd)| total + usd)
    };
    let week_start = today.checked_sub(Duration::days(6)).unwrap_or(Date::MIN);
    let month_start = today.replace_day(1).unwrap_or(today);
    let today_label = format_date(today);
    let active: Vec<(Date, f64)> = past.iter().copied().filter(|(_, usd)| *usd > 0.0).collect();

    let mut text = "RTT Usage (local estimate)\n\n".to_string();
    for (label, usd) in [
        (format!("Today ({today_label})"), total_since(today)),
        ("Last 7 days".to_string(), total_since(week_start)),
        (
            format!("This month ({})", &today_label[..7]),
            total_since(month_start),
        ),
        (
            format!("All time ({} days)", active.len()),
            total_since(Date::MIN),
        ),
    ] {
        text.push_str(&format!("  {label:<24}${usd:.4}\n"));
    }

    if active.is_empty() {
        text.push_str("\nNo usage recorded yet.\n");
        return UsageReport { text, notices };
    }

    text.push_str("\nRecent days (last 7 with usage):\n");
    let recent = &active[active.len().saturating_sub(RECENT_DAYS)..];
    let max = recent.iter().fold(0.0_f64, |max, (_, usd)| max.max(*usd));
    let amount_width = format!("{max:.4}").len();
    for (date, usd) in recent {
        let mut label = format_date(*date);
        if *date == today {
            label.push_str("  (today)");
        }
        let bar = "#".repeat((usd / max * BAR_WIDTH).round().max(1.0) as usize);
        text.push_str(&format!("  {label:<24}${usd:<amount_width$.4}  {bar}\n"));
    }
    UsageReport { text, notices }
}

/// Parses a strict ASCII `YYYY-MM-DD` key.
fn parse_day(key: &str) -> Option<Date> {
    let shaped = key.len() == 10
        && key.bytes().enumerate().all(|(i, byte)| match i {
            4 | 7 => byte == b'-',
            _ => byte.is_ascii_digit(),
        });
    if !shaped {
        return None;
    }
    let month = Month::try_from(key[5..7].parse::<u8>().ok()?).ok()?;
    Date::from_calendar_date(key[..4].parse().ok()?, month, key[8..].parse().ok()?).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: Month, day: u8) -> Date {
        Date::from_calendar_date(year, month, day).unwrap()
    }

    fn day_map(entries: &[(&str, f64)]) -> BTreeMap<String, f64> {
        let days = entries.iter().map(|(day, usd)| (day.to_string(), *usd));
        days.collect()
    }

    fn report(entries: &[(&str, f64)], today: Date) -> UsageReport {
        let report = format_usage_report(&day_map(entries), today, Vec::new());
        assert!(report.text.ends_with('\n') && !report.text.ends_with("\n\n"));
        for line in report.text.lines() {
            assert!(line.len() <= 80 && line.is_ascii(), "{line:?}");
        }
        report
    }

    #[test]
    fn empty_usage_shows_zero_totals_and_a_hint() {
        let expected = "RTT Usage (local estimate)\n\
             \n\
             \x20\x20Today (2026-12-24)      $0.0000\n\
             \x20\x20Last 7 days             $0.0000\n\
             \x20\x20This month (2026-12)    $0.0000\n\
             \x20\x20All time (0 days)       $0.0000\n\
             \n\
             No usage recorded yet.\n";
        let today = date(2026, Month::December, 24);
        assert_eq!(report(&[], today).text, expected);
        assert_eq!(report(&[("2026-12-24", 0.0)], today).text, expected);
    }

    #[test]
    fn report_lists_recent_days_oldest_first_with_proportional_bars() {
        let report = report(
            &[
                ("2026-11-30", 0.5),
                ("2026-12-18", 0.0120),
                ("2026-12-19", 0.0045),
                ("2026-12-20", 0.0210),
                ("2026-12-21", 0.0),
                ("2026-12-24", 0.0142),
            ],
            date(2026, Month::December, 24),
        );
        assert_eq!(
            report.text,
            "RTT Usage (local estimate)\n\
             \n\
             \x20\x20Today (2026-12-24)      $0.0142\n\
             \x20\x20Last 7 days             $0.0517\n\
             \x20\x20This month (2026-12)    $0.0517\n\
             \x20\x20All time (5 days)       $0.5517\n\
             \n\
             Recent days (last 7 with usage):\n\
             \x20\x202026-11-30              $0.5000  ################\n\
             \x20\x202026-12-18              $0.0120  #\n\
             \x20\x202026-12-19              $0.0045  #\n\
             \x20\x202026-12-20              $0.0210  #\n\
             \x20\x202026-12-24  (today)     $0.0142  #\n"
        );
        assert!(report.notices.is_empty());
    }

    #[test]
    fn recent_days_keep_the_newest_seven_and_align_wide_amounts() {
        let entries: Vec<(String, f64)> = (1..=9)
            .map(|day| (format!("2026-12-0{day}"), f64::from(day) * 1.5))
            .collect();
        let entries: Vec<(&str, f64)> = entries.iter().map(|(d, usd)| (d.as_str(), *usd)).collect();
        let text = report(&entries, date(2026, Month::December, 10)).text;
        let rows: Vec<&str> = text.lines().skip(8).collect();
        assert_eq!(rows.len(), 7);
        assert_eq!(rows[0], "  2026-12-03              $4.5000   #####");
        assert_eq!(
            rows[6],
            "  2026-12-09              $13.5000  ################"
        );
    }

    #[test]
    fn seven_day_window_crosses_month_year_and_leap_day() {
        for (today, inside, outside) in [
            (date(2024, Month::March, 1), "2024-02-24", "2024-02-23"),
            (date(2025, Month::March, 1), "2025-02-23", "2025-02-22"),
            (date(2026, Month::January, 2), "2025-12-27", "2025-12-26"),
        ] {
            let text = report(&[(inside, 1.0), (outside, 10.0)], today).text;
            assert!(text.contains("Last 7 days             $1.0000\n"), "{text}");
            assert!(text.contains(")    $0.0000\n"), "other month: {text}");
            assert!(text.contains("All time (2 days)       $11.0000\n"));
        }
    }

    #[test]
    fn invalid_and_future_keys_are_left_out_with_notices() {
        let days = [
            ("2026-12-24", 1.0),
            ("2026-12-25", 20.0),
            ("2027-01-01", 20.0),
            ("2026-02-30", 300.0),
            ("2026-1-1", 300.0),
            ("+026-01-01", 300.0),
            ("total", 300.0),
        ];
        let report = format_usage_report(
            &day_map(&days),
            date(2026, Month::December, 24),
            vec!["earlier".to_string()],
        );
        assert_eq!(report.text.matches("$1.0000").count(), 5);
        assert!(report.text.contains("All time (1 days)"));
        assert_eq!(
            report.notices,
            [
                "earlier",
                "Skipped 4 invalid date entries in usage.json.",
                "Skipped 2 future date entries in usage.json.",
            ]
        );
    }

    #[test]
    fn data_dir_report_fails_with_the_path_only_when_the_file_is_broken() {
        let dir = std::env::temp_dir().join(format!("rtt_usage_report_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let text = format_usage_report_for_data_dir(&dir).unwrap().text;
        assert!(text.ends_with("\nNo usage recorded yet.\n"));
        assert!(!dir.exists());

        std::fs::create_dir_all(&dir).unwrap();
        for broken in ["", "{\"2026-12-24\": 0.1", "[]"] {
            std::fs::write(dir.join("usage.json"), broken).unwrap();
            let err = format_usage_report_for_data_dir(&dir).unwrap_err();
            assert!(err.contains("usage.json"), "{broken:?}: {err}");
        }

        std::fs::write(
            dir.join("usage.json"),
            r#"{"2020-01-02": 0.25, "2020-01-03": "x"}"#,
        )
        .unwrap();
        let report = format_usage_report_for_data_dir(&dir).unwrap();
        assert!(report
            .text
            .contains("  2020-01-02              $0.2500  ####"));
        assert_eq!(report.notices.len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
