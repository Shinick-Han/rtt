//! Loader for the user-curated terminology list `glossary.json` (`m1-context-plan` M1-C2).

use std::fs;
use std::io::ErrorKind;
use std::path::Path;

use rtt_core::GlossaryEntry;
use serde_json::Value;

/// File name of the glossary inside the RTT data directory.
pub const GLOSSARY_FILE_NAME: &str = "glossary.json";

/// Result of loading `glossary.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GlossaryLoadResult {
    /// Valid entries in file order.
    pub entries: Vec<GlossaryEntry>,
    /// User-facing notices describing an unreadable file, malformed JSON, or skipped values.
    pub notices: Vec<String>,
}

/// Loads `<data_dir>/glossary.json`.
///
/// A missing file yields no entries and no notices, and is not created.
#[must_use]
pub fn load_glossary(data_dir: &Path) -> GlossaryLoadResult {
    match fs::read_to_string(data_dir.join(GLOSSARY_FILE_NAME)) {
        Ok(raw) => parse_glossary_str(&raw),
        Err(err) if err.kind() == ErrorKind::NotFound => GlossaryLoadResult::default(),
        Err(err) => {
            let mut result = GlossaryLoadResult::default();
            push_notice(
                &mut result.notices,
                format!("Could not read glossary.json; glossary not loaded: {err}"),
            );
            result
        }
    }
}

/// Parses `glossary.json` text: a JSON array whose items are term strings or
/// `{ "term", "aliases"?, "note"? }` objects.
///
/// A leading UTF-8 BOM is ignored. Invalid items are skipped with a notice naming their 1-based
/// position while valid items still load; an invalid `aliases` or `note` value is dropped with a
/// notice and the term is kept.
#[must_use]
pub fn parse_glossary_str(raw: &str) -> GlossaryLoadResult {
    let raw = raw.strip_prefix('\u{feff}').unwrap_or(raw);
    let mut result = GlossaryLoadResult::default();
    let items = match serde_json::from_str::<Value>(raw) {
        Ok(Value::Array(items)) => items,
        Ok(_) => {
            push_notice(
                &mut result.notices,
                "glossary.json root is not a JSON array; glossary not loaded.".to_string(),
            );
            return result;
        }
        Err(err) => {
            push_notice(
                &mut result.notices,
                format!("Could not parse glossary.json; glossary not loaded: {err}"),
            );
            return result;
        }
    };

    for (index, item) in items.iter().enumerate() {
        let n = index + 1;
        match parse_entry(item, n, &mut result.notices) {
            Some(entry) => result.entries.push(entry),
            None => push_notice(
                &mut result.notices,
                format!(
                    "Skipped glossary.json entry #{n} (expected a term string or an object with a non-empty \"term\")."
                ),
            ),
        }
    }
    result
}

fn parse_entry(item: &Value, n: usize, notices: &mut Vec<String>) -> Option<GlossaryEntry> {
    let (term, obj) = match item {
        Value::String(term) => (term.as_str(), None),
        Value::Object(obj) => (obj.get("term")?.as_str()?, Some(obj)),
        _ => return None,
    };
    let term = term.trim();
    if term.is_empty() {
        return None;
    }
    let mut entry = GlossaryEntry {
        term: term.to_string(),
        aliases: Vec::new(),
        note: None,
    };
    let Some(obj) = obj else {
        return Some(entry);
    };

    match obj.get("aliases") {
        None => {}
        Some(Value::Array(aliases)) => {
            let mut bad = false;
            for alias in aliases {
                match alias.as_str().map(str::trim) {
                    Some("") => {}
                    Some(alias) => entry.aliases.push(alias.to_string()),
                    None => bad = true,
                }
            }
            if bad {
                push_notice(
                    notices,
                    format!("Ignored non-string aliases in glossary.json entry #{n}."),
                );
            }
        }
        Some(_) => push_notice(
            notices,
            format!(
                "Ignored invalid 'aliases' in glossary.json entry #{n} (expected an array of strings)."
            ),
        ),
    }

    match obj.get("note") {
        None => {}
        Some(Value::String(note)) => {
            let note = note.trim();
            if !note.is_empty() {
                entry.note = Some(note.to_string());
            }
        }
        Some(_) => push_notice(
            notices,
            format!("Ignored invalid 'note' in glossary.json entry #{n} (expected a string)."),
        ),
    }

    Some(entry)
}

fn push_notice(notices: &mut Vec<String>, notice: String) {
    log::warn!("{notice}");
    notices.push(notice);
}
