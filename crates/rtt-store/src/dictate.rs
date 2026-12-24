//! Persistent `rtt dictate` preferences (`dictate.json`, `docs/dictate-control-tui-plan.md` v4
//! section 3).

use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use rtt_core::Lang;
use serde_json::{Map, Value};

use crate::StoreError;

const DICTATE_FILE_NAME: &str = "dictate.json";

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Saved `rtt dictate` defaults.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DictatePrefs {
    /// Type text live while speaking instead of once at the end.
    pub live: bool,
    /// Record while the hotkey is held instead of toggling on each press.
    pub hold: bool,
    /// Start the phone remote.
    pub remote: bool,
    /// Translation target, or `None` to type the spoken language.
    pub to: Option<Lang>,
    /// Press Enter after each utterance.
    pub submit: bool,
}

/// Result of loading `dictate.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DictatePrefsLoadResult {
    /// Loaded preferences, with defaults for missing or invalid fields.
    pub prefs: DictatePrefs,
    /// User-facing notices describing an unusable file or invalid fields.
    pub notices: Vec<String>,
    /// Whether the file exists but is unreadable or not a JSON object.
    pub corrupt: bool,
}

/// Loads `<data_dir>/dictate.json`.
///
/// A missing file yields defaults with no notices, and is not created. An invalid field falls back
/// to its default with a notice; unknown keys are ignored.
#[must_use]
pub fn load_dictate_prefs(data_dir: &Path) -> DictatePrefsLoadResult {
    let map = match read_object(&data_dir.join(DICTATE_FILE_NAME)) {
        Ok(map) => map,
        Err(reason) => {
            return DictatePrefsLoadResult {
                notices: vec![format!("{reason}; using default dictate settings.")],
                corrupt: true,
                ..Default::default()
            };
        }
    };

    let mut notices = Vec::new();
    let prefs = DictatePrefs {
        live: field(&map, "live", Value::as_bool, &mut notices),
        hold: field(&map, "hold", Value::as_bool, &mut notices),
        remote: field(&map, "remote", Value::as_bool, &mut notices),
        to: field(&map, "to", parse_to, &mut notices),
        submit: field(&map, "submit", Value::as_bool, &mut notices),
    };
    DictatePrefsLoadResult {
        prefs,
        notices,
        corrupt: false,
    }
}

/// Saves `prefs` to `<data_dir>/dictate.json` atomically, keeping unknown keys.
///
/// An existing file that is unreadable or not a JSON object is left untouched and reported as
/// [`StoreError::Io`] with [`ErrorKind::InvalidData`].
pub fn save_dictate_prefs(data_dir: &Path, prefs: &DictatePrefs) -> Result<(), StoreError> {
    let path = data_dir.join(DICTATE_FILE_NAME);
    let mut map = read_object(&path)
        .map_err(|reason| io_error(&path)(io::Error::new(ErrorKind::InvalidData, reason)))?;

    let to = prefs.to.map_or(Value::Null, |lang| lang.code().into());
    map.insert("live".to_string(), prefs.live.into());
    map.insert("hold".to_string(), prefs.hold.into());
    map.insert("remote".to_string(), prefs.remote.into());
    map.insert("to".to_string(), to);
    map.insert("submit".to_string(), prefs.submit.into());
    let serialized = serde_json::to_string_pretty(&map)?;

    fs::create_dir_all(data_dir).map_err(io_error(data_dir))?;
    let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_path = data_dir.join(format!(
        "{DICTATE_FILE_NAME}.tmp.{}.{seq}",
        std::process::id()
    ));
    write_synced(&tmp_path, &serialized)
        .map_err(io_error(&tmp_path))
        .and_then(|()| fs::rename(&tmp_path, &path).map_err(io_error(&path)))
        .inspect_err(|_| {
            let _ = fs::remove_file(&tmp_path);
        })
}

/// Reads the root object at `path`; a missing file is an empty object.
fn read_object(path: &Path) -> Result<Map<String, Value>, String> {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Map::new()),
        Err(err) => return Err(format!("Could not read dictate.json: {err}")),
    };
    match serde_json::from_str(raw.strip_prefix('\u{feff}').unwrap_or(&raw)) {
        Ok(Value::Object(map)) => Ok(map),
        Ok(_) => Err("dictate.json root is not a JSON object".to_string()),
        Err(err) => Err(format!("dictate.json is not valid JSON: {err}")),
    }
}

fn field<T: Default>(
    map: &Map<String, Value>,
    key: &str,
    parse: impl FnOnce(&Value) -> Option<T>,
    notices: &mut Vec<String>,
) -> T {
    let Some(value) = map.get(key) else {
        return T::default();
    };
    parse(value).unwrap_or_else(|| {
        notices.push(format!(
            "dictate.json has an invalid \"{key}\" value; using the default."
        ));
        T::default()
    })
}

fn parse_to(value: &Value) -> Option<Option<Lang>> {
    match value {
        Value::Null => Some(None),
        Value::String(code) => Lang::from_code(code).map(Some),
        _ => None,
    }
}

fn write_synced(path: &Path, serialized: &str) -> io::Result<()> {
    let mut file = File::create(path)?;
    file.write_all(serialized.as_bytes())?;
    file.write_all(b"\n")?;
    file.sync_all()
}

fn io_error(path: &Path) -> impl FnOnce(io::Error) -> StoreError + '_ {
    move |source| StoreError::Io {
        path: path.to_path_buf(),
        source,
    }
}
