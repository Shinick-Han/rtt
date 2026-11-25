//! Windows Registry inspection and modification for `HKCU\Software\Microsoft\LiveCaptions\UI\AudioCaptureMode`.

use std::fs;
use std::path::{Path, PathBuf};

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE,
    REG_VALUE_TYPE,
};

/// Registry subkey under `HKEY_CURRENT_USER`.
pub const SUBKEY_DISPLAY: &str = r"HKCU\Software\Microsoft\LiveCaptions\UI";

/// Registry value name controlling Live Captions audio capture sources.
pub const VALUE_NAME_DISPLAY: &str = "AudioCaptureMode";

/// Valid range of `AudioCaptureMode` (`0`=none, `1`=system, `2`=mic, `3`=both).
pub const MAX_AUDIO_CAPTURE_MODE: u32 = 3;

/// Returns the temporary backup file path storing the pre-probe `AudioCaptureMode` state.
#[must_use]
pub fn default_backup_path() -> PathBuf {
    std::env::temp_dir().join("lc-mic-reg-backup.txt")
}

/// Abstract registry backend for unit testing without touching the real Windows Registry.
pub trait RegBackend {
    /// Reads `AudioCaptureMode` (`Ok(None)` if key or value is absent).
    fn read_mode(&mut self) -> Result<Option<u32>, String>;
    /// Writes `AudioCaptureMode` as `REG_DWORD`, creating the subkey if needed.
    fn write_mode(&mut self, value: u32) -> Result<(), String>;
    /// Deletes `AudioCaptureMode` (no-op if already absent).
    fn delete_mode(&mut self) -> Result<(), String>;
}

/// Live Win32 Registry backend for `HKCU\Software\Microsoft\LiveCaptions\UI`.
pub struct Win32RegBackend;

impl RegBackend for Win32RegBackend {
    fn read_mode(&mut self) -> Result<Option<u32>, String> {
        let mut hkey = HKEY::default();
        // SAFETY: `w!(...)` is a valid static UTF-16 string and `hkey` is a valid out pointer.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\LiveCaptions\\UI"),
                Some(0),
                KEY_READ,
                &mut hkey,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if status != ERROR_SUCCESS {
            return Err(format!("RegOpenKeyExW failed: {status:?}"));
        }

        let mut value_type = REG_VALUE_TYPE::default();
        let mut data = [0u8; 4];
        let mut data_len = data.len() as u32;
        // SAFETY: `hkey` is an open registry handle; `data` has capacity 4 bytes for REG_DWORD.
        let query_status = unsafe {
            RegQueryValueExW(
                hkey,
                w!("AudioCaptureMode"),
                None,
                Some(&mut value_type),
                Some(data.as_mut_ptr()),
                Some(&mut data_len),
            )
        };
        // SAFETY: Closing the handle opened above.
        unsafe {
            let _ = RegCloseKey(hkey);
        }

        if query_status == ERROR_FILE_NOT_FOUND {
            return Ok(None);
        }
        if query_status != ERROR_SUCCESS {
            return Err(format!("RegQueryValueExW failed: {query_status:?}"));
        }
        if value_type != REG_DWORD || data_len != 4 {
            return Err(format!(
                "unexpected registry value type={value_type:?} len={data_len}"
            ));
        }
        Ok(Some(u32::from_le_bytes(data)))
    }

    fn write_mode(&mut self, value: u32) -> Result<(), String> {
        let mut hkey = HKEY::default();
        // SAFETY: Creating/opening HKCU subkey with KEY_SET_VALUE.
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\LiveCaptions\\UI"),
                Some(0),
                PCWSTR::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                None,
                &mut hkey,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            return Err(format!("RegCreateKeyExW failed: {status:?}"));
        }

        let bytes = value.to_le_bytes();
        // SAFETY: `hkey` is open for KEY_SET_VALUE and `bytes` is a 4-byte REG_DWORD buffer.
        let set_status = unsafe {
            RegSetValueExW(
                hkey,
                w!("AudioCaptureMode"),
                Some(0),
                REG_DWORD,
                Some(&bytes),
            )
        };
        // SAFETY: Closing the handle opened above.
        unsafe {
            let _ = RegCloseKey(hkey);
        }

        if set_status != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW failed: {set_status:?}"));
        }
        Ok(())
    }

    fn delete_mode(&mut self) -> Result<(), String> {
        let mut hkey = HKEY::default();
        // SAFETY: Opening HKCU subkey for KEY_SET_VALUE to delete AudioCaptureMode.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\Microsoft\\LiveCaptions\\UI"),
                Some(0),
                KEY_SET_VALUE,
                &mut hkey,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(());
        }
        if status != ERROR_SUCCESS {
            return Err(format!("RegOpenKeyExW failed: {status:?}"));
        }

        // SAFETY: `hkey` is open for KEY_SET_VALUE.
        let del_status = unsafe { RegDeleteValueW(hkey, w!("AudioCaptureMode")) };
        // SAFETY: Closing the handle opened above.
        unsafe {
            let _ = RegCloseKey(hkey);
        }

        if del_status == ERROR_FILE_NOT_FOUND || del_status == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("RegDeleteValueW failed: {del_status:?}"))
        }
    }
}

/// Formats an optional `AudioCaptureMode` value for CLI output.
#[must_use]
pub fn format_mode_value(val: Option<u32>) -> String {
    match val {
        Some(v) => v.to_string(),
        None => "<absent>".to_string(),
    }
}

/// Runs `reg get`.
pub fn run_reg_get(backend: &mut dyn RegBackend) -> Result<String, String> {
    let val = backend.read_mode()?;
    Ok(format!(
        "{SUBKEY_DISPLAY}\\{VALUE_NAME_DISPLAY} = {}\n",
        format_mode_value(val)
    ))
}

/// Runs `reg set <0-3>`, saving the original pre-probe state to `backup_path` if not already saved.
pub fn run_reg_set(
    backend: &mut dyn RegBackend,
    value: u32,
    backup_path: &Path,
) -> Result<String, String> {
    if value > MAX_AUDIO_CAPTURE_MODE {
        return Err(format!(
            "AudioCaptureMode must be in 0..={MAX_AUDIO_CAPTURE_MODE}, got {value}"
        ));
    }

    let previous = backend.read_mode()?;
    if !backup_path.exists() {
        let encoded = match previous {
            Some(v) => format!("dword:{v}"),
            None => "absent".to_string(),
        };
        fs::write(backup_path, encoded)
            .map_err(|e| format!("failed to write registry backup file: {e}"))?;
    }

    backend.write_mode(value)?;
    let confirmed = backend.read_mode()?;
    Ok(format!(
        "{SUBKEY_DISPLAY}\\{VALUE_NAME_DISPLAY}\nprevious = {}\ncurrent  = {}\n",
        format_mode_value(previous),
        format_mode_value(confirmed)
    ))
}

/// Runs `reg restore`, restoring the saved pre-probe state from `backup_path` and removing the backup.
pub fn run_reg_restore(backend: &mut dyn RegBackend, backup_path: &Path) -> Result<String, String> {
    let raw = fs::read_to_string(backup_path)
        .map_err(|e| format!("no registry backup found to restore: {e}"))?;
    let trimmed = raw.trim();
    let target = if trimmed == "absent" {
        None
    } else if let Some(num) = trimmed.strip_prefix("dword:") {
        let v = num
            .parse::<u32>()
            .map_err(|e| format!("corrupt registry backup value {trimmed:?}: {e}"))?;
        Some(v)
    } else {
        return Err(format!("corrupt registry backup content: {trimmed:?}"));
    };

    match target {
        Some(v) => backend.write_mode(v)?,
        None => backend.delete_mode()?,
    }
    let _ = fs::remove_file(backup_path);
    let confirmed = backend.read_mode()?;
    Ok(format!(
        "{SUBKEY_DISPLAY}\\{VALUE_NAME_DISPLAY}\nrestored = {}\n",
        format_mode_value(confirmed)
    ))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static BACKUP_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_backup_path(tag: &str) -> PathBuf {
        let seq = BACKUP_SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "lc-mic-reg-test-{tag}-{}-{seq}.txt",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        path
    }

    struct FakeReg {
        val: Option<u32>,
    }

    impl RegBackend for FakeReg {
        fn read_mode(&mut self) -> Result<Option<u32>, String> {
            Ok(self.val)
        }

        fn write_mode(&mut self, value: u32) -> Result<(), String> {
            self.val = Some(value);
            Ok(())
        }

        fn delete_mode(&mut self) -> Result<(), String> {
            self.val = None;
            Ok(())
        }
    }

    #[test]
    fn reg_set_and_restore_from_absent_preserves_original_absence() {
        let backup = temp_backup_path("absent");
        let mut reg = FakeReg { val: None };

        let get0 = run_reg_get(&mut reg).expect("get0");
        assert!(get0.contains("<absent>"));

        let set1 = run_reg_set(&mut reg, 3, &backup).expect("set 3");
        assert!(set1.contains("previous = <absent>"));
        assert!(set1.contains("current  = 3"));
        assert_eq!(reg.val, Some(3));

        // Second set must NOT overwrite the original absent backup.
        let set2 = run_reg_set(&mut reg, 1, &backup).expect("set 1");
        assert!(set2.contains("previous = 3"));
        assert!(set2.contains("current  = 1"));

        let restored = run_reg_restore(&mut reg, &backup).expect("restore");
        assert!(restored.contains("restored = <absent>"));
        assert_eq!(reg.val, None);
        assert!(!backup.exists());
    }

    #[test]
    fn reg_set_and_restore_from_existing_dword() {
        let backup = temp_backup_path("existing");
        let mut reg = FakeReg { val: Some(1) };

        let _ = run_reg_set(&mut reg, 3, &backup).expect("set 3");
        assert_eq!(reg.val, Some(3));

        let restored = run_reg_restore(&mut reg, &backup).expect("restore");
        assert!(restored.contains("restored = 1"));
        assert_eq!(reg.val, Some(1));
        assert!(!backup.exists());
    }

    #[test]
    fn reg_set_rejects_out_of_range_mode() {
        let backup = temp_backup_path("oob");
        let mut reg = FakeReg { val: None };
        assert!(run_reg_set(&mut reg, 4, &backup).is_err());
        assert_eq!(reg.val, None);
        assert!(!backup.exists());
    }
}
