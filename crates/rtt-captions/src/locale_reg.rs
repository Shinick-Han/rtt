//! Windows Registry access for Live Captions recognition locale and installed speech packs
//! (`lang-plan` section 1.3 and 4.4 C-L1..C-L3).
//!
//! All real registry I/O is placed behind [`CaptionRegistry`] so unit tests exercise parsing,
//! ordering, error handling, and switching exclusively against in-memory fakes (C-L3).

use std::collections::HashSet;

use log::{debug, warn};
use rtt_core::CaptionLocale;
use windows::core::{w, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    ERROR_FILE_NOT_FOUND, ERROR_MORE_DATA, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW,
    RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_ENUMERATE_SUB_KEYS, KEY_READ, KEY_SET_VALUE,
    REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};

/// Registry subkey under `HKEY_CURRENT_USER` storing Live Captions UI settings.
pub const LIVE_CAPTIONS_UI_SUBKEY: &str = r"Software\Microsoft\LiveCaptions\UI";

/// Registry value name (`REG_SZ`) storing the active Live Captions language tag (e.g. `en-US`).
pub const CAPTION_LANGUAGE_VALUE: &str = "CaptionLanguage";

/// Registry subkey under `HKEY_CURRENT_USER` listing installed per-user AppModel packages.
pub const SPEECH_PACKAGES_SUBKEY: &str = r"Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

/// Package key prefix identifying Windows Live Captions speech packs.
pub const SPEECH_PACKAGE_PREFIX: &str = "MicrosoftWindows.Speech.";

/// Abstract registry backend for reading/writing Live Captions language settings (C-L3).
pub trait CaptionRegistry: Send + Sync {
    /// Reads `HKCU\Software\Microsoft\LiveCaptions\UI\CaptionLanguage`.
    ///
    /// Returns `Ok(None)` when the key or value does not exist.
    fn read_caption_language(&self) -> Result<Option<String>, String>;

    /// Writes `HKCU\Software\Microsoft\LiveCaptions\UI\CaptionLanguage` as `REG_SZ`.
    fn write_caption_language(&self, tag: &str) -> Result<(), String>;

    /// Deletes `HKCU\Software\Microsoft\LiveCaptions\UI\CaptionLanguage` (no-op if absent).
    fn delete_caption_language(&self) -> Result<(), String> {
        Ok(())
    }

    /// Lists all subkey names under `AppModel\Repository\Packages`.
    fn list_speech_package_keys(&self) -> Result<Vec<String>, String>;
}

/// Real Windows Registry implementation of [`CaptionRegistry`].
#[derive(Debug, Default, Clone, Copy)]
pub struct Win32CaptionRegistry;

impl CaptionRegistry for Win32CaptionRegistry {
    fn read_caption_language(&self) -> Result<Option<String>, String> {
        let mut hkey = HKEY::default();
        // SAFETY: `w!(...)` is a static null-terminated UTF-16 string and `hkey` is a valid out pointer.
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

        let result = query_reg_sz(hkey, w!("CaptionLanguage"));
        // SAFETY: `hkey` was opened successfully above and is closed once here.
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        result
    }

    fn write_caption_language(&self, tag: &str) -> Result<(), String> {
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

        let wide: Vec<u16> = tag.encode_utf16().chain(std::iter::once(0u16)).collect();
        let bytes: Vec<u8> = wide.iter().flat_map(|u| u.to_le_bytes()).collect();
        // SAFETY: `hkey` is open for KEY_SET_VALUE and `bytes` is a null-terminated UTF-16LE buffer.
        let set_status =
            unsafe { RegSetValueExW(hkey, w!("CaptionLanguage"), Some(0), REG_SZ, Some(&bytes)) };
        // SAFETY: Closing the handle opened above.
        unsafe {
            let _ = RegCloseKey(hkey);
        }

        if set_status != ERROR_SUCCESS {
            return Err(format!("RegSetValueExW failed: {set_status:?}"));
        }
        Ok(())
    }

    fn delete_caption_language(&self) -> Result<(), String> {
        let mut hkey = HKEY::default();
        // SAFETY: Opening HKCU subkey for KEY_SET_VALUE to delete CaptionLanguage.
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
        let del_status = unsafe { RegDeleteValueW(hkey, w!("CaptionLanguage")) };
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

    fn list_speech_package_keys(&self) -> Result<Vec<String>, String> {
        let mut hkey = HKEY::default();
        // SAFETY: Static UTF-16 subkey path under HKEY_CURRENT_USER opened read-only for enumeration.
        let status = unsafe {
            RegOpenKeyExW(
                HKEY_CURRENT_USER,
                w!("Software\\Classes\\Local Settings\\Software\\Microsoft\\Windows\\CurrentVersion\\AppModel\\Repository\\Packages"),
                Some(0),
                KEY_READ | KEY_ENUMERATE_SUB_KEYS,
                &mut hkey,
            )
        };
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(Vec::new());
        }
        if status != ERROR_SUCCESS {
            return Err(format!("RegOpenKeyExW(Packages) failed: {status:?}"));
        }

        let mut names = Vec::new();
        let mut index = 0u32;
        let mut buf = vec![0u16; 512];

        loop {
            let mut len = buf.len() as u32;
            // SAFETY: `hkey` is open for enumeration; `buf` holds `len` u16 elements.
            let enum_status = unsafe {
                RegEnumKeyExW(
                    hkey,
                    index,
                    Some(PWSTR(buf.as_mut_ptr())),
                    &mut len,
                    None,
                    None,
                    None,
                    None,
                )
            };

            if enum_status == ERROR_NO_MORE_ITEMS {
                break;
            }
            if enum_status == ERROR_MORE_DATA {
                if buf.len() < 4096 {
                    buf.resize(buf.len() * 2, 0);
                    continue;
                }
                index = index.saturating_add(1);
                continue;
            }
            if enum_status != ERROR_SUCCESS {
                // SAFETY: Closing handle on error path.
                unsafe {
                    let _ = RegCloseKey(hkey);
                }
                return Err(format!(
                    "RegEnumKeyExW failed at index {index}: {enum_status:?}"
                ));
            }

            let name = String::from_utf16_lossy(&buf[..len as usize]);
            names.push(name);
            index = index.saturating_add(1);
        }

        // SAFETY: Closing the handle opened above.
        unsafe {
            let _ = RegCloseKey(hkey);
        }
        Ok(names)
    }
}

pub(crate) fn query_reg_sz(hkey: HKEY, value_name: PCWSTR) -> Result<Option<String>, String> {
    let mut value_type = REG_VALUE_TYPE::default();
    let mut data_len = 0u32;
    // SAFETY: Querying required buffer length on an open registry key handle.
    let size_status = unsafe {
        RegQueryValueExW(
            hkey,
            value_name,
            None,
            Some(&mut value_type),
            None,
            Some(&mut data_len),
        )
    };
    if size_status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if size_status != ERROR_SUCCESS {
        return Err(format!("RegQueryValueExW(size) failed: {size_status:?}"));
    }
    if value_type != REG_SZ {
        return Err(format!(
            "unexpected registry value type {value_type:?} (expected REG_SZ)"
        ));
    }
    if data_len == 0 {
        return Ok(Some(String::new()));
    }

    let mut data = vec![0u8; data_len as usize];
    let mut actual_len = data_len;
    // SAFETY: `data` has capacity `data_len` bytes for reading the REG_SZ payload.
    let read_status = unsafe {
        RegQueryValueExW(
            hkey,
            value_name,
            None,
            Some(&mut value_type),
            Some(data.as_mut_ptr()),
            Some(&mut actual_len),
        )
    };
    if read_status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if read_status != ERROR_SUCCESS {
        return Err(format!("RegQueryValueExW(data) failed: {read_status:?}"));
    }
    if value_type != REG_SZ {
        return Err(format!(
            "unexpected registry value type {value_type:?} (expected REG_SZ)"
        ));
    }

    let byte_count = (actual_len as usize).min(data.len());
    let wide_len = byte_count / 2;
    let mut wide = Vec::with_capacity(wide_len);
    let (chunks, _) = data[..wide_len * 2].as_chunks::<2>();
    for chunk in chunks {
        wide.push(u16::from_le_bytes(*chunk));
    }
    while wide.last() == Some(&0) {
        wide.pop();
    }
    let text = String::from_utf16_lossy(&wide).trim().to_string();
    Ok(Some(text))
}

pub(crate) fn query_reg_dword(hkey: HKEY, value_name: PCWSTR) -> Result<Option<u32>, String> {
    let mut value_type = REG_VALUE_TYPE::default();
    let mut value: u32 = 0;
    let mut data_len = std::mem::size_of::<u32>() as u32;
    // SAFETY: `hkey` is an open registry key handle; `value` is a stack `u32` (4 bytes)
    // and `data_len` is initialized to 4 bytes.
    let status = unsafe {
        RegQueryValueExW(
            hkey,
            value_name,
            None,
            Some(&mut value_type),
            Some((&mut value as *mut u32).cast::<u8>()),
            Some(&mut data_len),
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(None);
    }
    if status != ERROR_SUCCESS {
        return Err(format!("RegQueryValueExW(dword) failed: {status:?}"));
    }
    if value_type != REG_DWORD || data_len as usize != std::mem::size_of::<u32>() {
        return Err(format!(
            "unexpected registry value type {value_type:?} / len {data_len} (expected REG_DWORD)"
        ));
    }
    Ok(Some(value))
}

const TRANSLATION_SUFFIX: &str = ".Translation";

fn parse_locale_tag(raw: &str) -> Option<CaptionLocale> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let base = if trimmed
        .len()
        .checked_sub(TRANSLATION_SUFFIX.len())
        .is_some_and(|start| {
            trimmed.as_bytes()[start..].eq_ignore_ascii_case(TRANSLATION_SUFFIX.as_bytes())
        }) {
        &trimmed[..trimmed.len() - TRANSLATION_SUFFIX.len()]
    } else {
        trimmed
    };
    if base.eq_ignore_ascii_case("zh-Hans-CN") {
        return Some(CaptionLocale::ZhCn);
    }
    if base.eq_ignore_ascii_case("zh-Hant-HK") {
        return Some(CaptionLocale::ZhHk);
    }
    if base.eq_ignore_ascii_case("zh-Hant-TW") {
        return Some(CaptionLocale::ZhTw);
    }
    CaptionLocale::from_tag(base)
}

/// Extracts a supported [`CaptionLocale`] from an AppModel package subkey name matching
/// `MicrosoftWindows.Speech.<tag>.1_...` or `MicrosoftWindows.Speech.<tag>.Translation.1_...`
/// (C-L2, LF-C1).
#[must_use]
pub fn parse_speech_package_locale(key_name: &str) -> Option<CaptionLocale> {
    let prefix = key_name.as_bytes().get(..SPEECH_PACKAGE_PREFIX.len())?;
    if !prefix.eq_ignore_ascii_case(SPEECH_PACKAGE_PREFIX.as_bytes()) {
        return None;
    }
    let rest = &key_name[SPEECH_PACKAGE_PREFIX.len()..];
    let (tag, _tail) = rest.split_once(".1_")?;
    parse_locale_tag(tag)
}

/// Reads the current Live Captions recognition locale via `reg` (C-L1, LF-C1).
///
/// Returns `None` and logs when the value is missing, unreadable, or unrecognized.
#[must_use]
pub fn current_caption_locale_with(reg: &dyn CaptionRegistry) -> Option<CaptionLocale> {
    match reg.read_caption_language() {
        Ok(Some(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                debug!("Live Captions CaptionLanguage registry value is empty");
                return None;
            }
            match parse_locale_tag(trimmed) {
                Some(loc) => Some(loc),
                None => {
                    warn!("unknown Live Captions CaptionLanguage registry value: {trimmed:?}");
                    None
                }
            }
        }
        Ok(None) => {
            debug!("Live Captions CaptionLanguage registry value not found");
            None
        }
        Err(err) => {
            warn!("failed to read Live Captions CaptionLanguage registry value: {err}");
            None
        }
    }
}

/// Lists Live Captions locales with installed speech packs via `reg`, in [`CaptionLocale::ALL`]
/// order (C-L2).
///
/// Always includes [`current_caption_locale_with`] if present. On enumeration failure, logs and
/// falls back to the current locale (or an empty list if none).
#[must_use]
pub fn installed_caption_locales_with(reg: &dyn CaptionRegistry) -> Vec<CaptionLocale> {
    let current = current_caption_locale_with(reg);
    let mut found = HashSet::new();

    match reg.list_speech_package_keys() {
        Ok(keys) => {
            for key in keys {
                if let Some(loc) = parse_speech_package_locale(&key) {
                    found.insert(loc);
                }
            }
        }
        Err(err) => {
            warn!("failed to enumerate installed Live Captions speech packages: {err}");
            return current.into_iter().collect();
        }
    }

    if let Some(cur) = current {
        found.insert(cur);
    }

    CaptionLocale::ALL
        .into_iter()
        .filter(|loc| found.contains(loc))
        .collect()
}

/// Lists installed Live Captions speech packs on this machine in [`CaptionLocale::ALL`] order
/// (C-L2).
#[must_use]
pub fn installed_caption_locales() -> Vec<CaptionLocale> {
    installed_caption_locales_with(&Win32CaptionRegistry)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeRegistry {
        caption_lang: Result<Option<String>, String>,
        packages: Result<Vec<String>, String>,
    }

    impl CaptionRegistry for FakeRegistry {
        fn read_caption_language(&self) -> Result<Option<String>, String> {
            self.caption_lang.clone()
        }

        fn write_caption_language(&self, _tag: &str) -> Result<(), String> {
            Ok(())
        }

        fn list_speech_package_keys(&self) -> Result<Vec<String>, String> {
            self.packages.clone()
        }
    }

    #[test]
    fn c_t1_reads_caption_locale_and_returns_none_for_unknown_or_missing() {
        let reg_en = FakeRegistry {
            caption_lang: Ok(Some("en-US".to_string())),
            packages: Ok(Vec::new()),
        };
        assert_eq!(
            current_caption_locale_with(&reg_en),
            Some(CaptionLocale::EnUs)
        );

        let reg_ko_case = FakeRegistry {
            caption_lang: Ok(Some("  KO-kr  ".to_string())),
            packages: Ok(Vec::new()),
        };
        assert_eq!(
            current_caption_locale_with(&reg_ko_case),
            Some(CaptionLocale::KoKr)
        );

        let reg_unknown = FakeRegistry {
            caption_lang: Ok(Some("xx-YY".to_string())),
            packages: Ok(Vec::new()),
        };
        assert_eq!(current_caption_locale_with(&reg_unknown), None);

        let reg_missing = FakeRegistry {
            caption_lang: Ok(None),
            packages: Ok(Vec::new()),
        };
        assert_eq!(current_caption_locale_with(&reg_missing), None);

        let reg_err = FakeRegistry {
            caption_lang: Err("access denied".to_string()),
            packages: Ok(Vec::new()),
        };
        assert_eq!(current_caption_locale_with(&reg_err), None);
    }

    #[test]
    fn c_t2_discovers_installed_speech_packages_in_all_order_and_includes_current() {
        // Packages with version tails, mixed non-speech packages, unknown tags, duplicates,
        // non-`.1_` versions, and a current locale missing from the package list.
        let reg = FakeRegistry {
            caption_lang: Ok(Some("ja-JP".to_string())),
            packages: Ok(vec![
                "Microsoft.WindowsTerminal_1.21.2911.0_x64__8wekyb3d8bbwe".to_string(),
                "MicrosoftWindows.Speech.ko-KR.1_1.0.13.0_x64__cw5n1h2txyewy".to_string(),
                "MicrosoftWindows.Speech.en-US.1_1.0.28.0_x64__cw5n1h2txyewy".to_string(),
                "MicrosoftWindows.Speech.en-US.1_1.0.29.0_x64__cw5n1h2txyewy".to_string(),
                "MicrosoftWindows.Speech.xx-YY.1_1.0.1.0_x64__cw5n1h2txyewy".to_string(),
                "MicrosoftWindows.Speech.de-DE.2_1.0.1.0_x64__cw5n1h2txyewy".to_string(),
                "MicrosoftWindows.Speech.zh-CN.1_1.0.5.0_x64__cw5n1h2txyewy".to_string(),
                "SomeOther.Package_1.0.0.0_neutral__abc".to_string(),
            ]),
        };

        // Must be deduplicated, in CaptionLocale::ALL order (EnUs, ZhCn, KoKr, JaJp),
        // including current (JaJp) even though absent from Packages.
        assert_eq!(
            installed_caption_locales_with(&reg),
            vec![
                CaptionLocale::EnUs,
                CaptionLocale::ZhCn,
                CaptionLocale::KoKr,
                CaptionLocale::JaJp,
            ]
        );

        // Enumeration failure falls back to [current] when known.
        let reg_fail_with_current = FakeRegistry {
            caption_lang: Ok(Some("ko-KR".to_string())),
            packages: Err("registry error".to_string()),
        };
        assert_eq!(
            installed_caption_locales_with(&reg_fail_with_current),
            vec![CaptionLocale::KoKr]
        );

        // Enumeration failure with no current value returns empty vec.
        let reg_fail_none = FakeRegistry {
            caption_lang: Ok(None),
            packages: Err("registry error".to_string()),
        };
        assert!(installed_caption_locales_with(&reg_fail_none).is_empty());
    }

    #[test]
    fn lf_t1_parses_copilot_translation_packages_and_chinese_script_aliases() {
        assert_eq!(
            parse_speech_package_locale(
                "MicrosoftWindows.Speech.en-US.Translation.1_1.0.2.0_x64__cw5n1h2txyewy"
            ),
            Some(CaptionLocale::EnUs)
        );
        assert_eq!(
            parse_speech_package_locale(
                "MicrosoftWindows.Speech.ko-KR.translation.1_1.0.2.0_x64__cw5n1h2txyewy"
            ),
            Some(CaptionLocale::KoKr)
        );
        assert_eq!(
            parse_speech_package_locale(
                "MicrosoftWindows.Speech.zh-Hans-CN.Translation.1_1.0.2.0_x64__cw5n1h2txyewy"
            ),
            Some(CaptionLocale::ZhCn)
        );
        assert_eq!(
            parse_speech_package_locale(
                "MicrosoftWindows.Speech.zh-Hant-HK.1_1.0.2.0_x64__cw5n1h2txyewy"
            ),
            Some(CaptionLocale::ZhHk)
        );
        assert_eq!(
            parse_speech_package_locale(
                "MicrosoftWindows.Speech.zh-Hant-TW.Translation.1_1.0.2.0_x64__cw5n1h2txyewy"
            ),
            Some(CaptionLocale::ZhTw)
        );
        assert_eq!(
            parse_speech_package_locale(
                "MicrosoftWindows.Speech.de-DE.2_1.0.1.0_x64__cw5n1h2txyewy"
            ),
            None
        );
        assert_eq!(
            parse_speech_package_locale(
                "MicrosoftWindows.Speech.de-DE.Translation.2_1.0.1.0_x64__cw5n1h2txyewy"
            ),
            None
        );

        let reg = FakeRegistry {
            caption_lang: Ok(Some("  en-US.Translation  ".to_string())),
            packages: Ok(vec![
                "MicrosoftWindows.Speech.en-US.1_1.0.28.0_x64__cw5n1h2txyewy".to_string(),
                "MicrosoftWindows.Speech.en-US.Translation.1_1.0.2.0_x64__cw5n1h2txyewy"
                    .to_string(),
                "MicrosoftWindows.Speech.ko-KR.Translation.1_1.0.2.0_x64__cw5n1h2txyewy"
                    .to_string(),
                "MicrosoftWindows.Speech.zh-Hans-CN.Translation.1_1.0.2.0_x64__cw5n1h2txyewy"
                    .to_string(),
                "MicrosoftWindows.Speech.de-DE.2_1.0.1.0_x64__cw5n1h2txyewy".to_string(),
            ]),
        };
        assert_eq!(current_caption_locale_with(&reg), Some(CaptionLocale::EnUs));
        assert_eq!(
            installed_caption_locales_with(&reg),
            vec![
                CaptionLocale::EnUs,
                CaptionLocale::ZhCn,
                CaptionLocale::KoKr
            ]
        );

        for (raw, expected) in [
            ("en-US.Translation", Some(CaptionLocale::EnUs)),
            ("  KO-kr.translation  ", Some(CaptionLocale::KoKr)),
            ("zh-Hans-CN", Some(CaptionLocale::ZhCn)),
            ("zh-Hant-HK", Some(CaptionLocale::ZhHk)),
            ("zh-Hant-TW", Some(CaptionLocale::ZhTw)),
            ("zh-Hans-CN.Translation", Some(CaptionLocale::ZhCn)),
        ] {
            let r = FakeRegistry {
                caption_lang: Ok(Some(raw.to_string())),
                packages: Ok(Vec::new()),
            };
            assert_eq!(current_caption_locale_with(&r), expected, "raw={raw:?}");
        }
    }
}
