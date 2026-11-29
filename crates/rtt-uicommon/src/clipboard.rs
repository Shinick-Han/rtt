//! Win32 clipboard helper (`CF_UNICODETEXT`).

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};

const CF_UNICODETEXT: u32 = 13;

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

fn decode_wide_null(wide: &[u16]) -> String {
    let len = wide
        .iter()
        .position(|&unit| unit == 0)
        .unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..len])
}

/// Copies UTF-8 text to the Windows clipboard as `CF_UNICODETEXT`.
///
/// Returns `true` if the clipboard was updated successfully.
pub fn copy_text_to_clipboard(text: &str) -> bool {
    let wide = to_wide_null(text);
    let byte_len = wide.len().saturating_mul(std::mem::size_of::<u16>());

    // SAFETY: Standard Win32 clipboard sequence (`OpenClipboard` -> `EmptyClipboard` ->
    // `GlobalAlloc`/`GlobalLock`/`GlobalUnlock` -> `SetClipboardData` -> `CloseClipboard`).
    // Ownership of `hmem` transfers to Windows only when `SetClipboardData` succeeds; on failure
    // we free `hmem` ourselves before closing the clipboard.
    unsafe {
        if OpenClipboard(None).is_err() {
            return false;
        }
        let _ = EmptyClipboard();
        let copied = match GlobalAlloc(GMEM_MOVEABLE, byte_len) {
            Ok(hmem) => {
                let ptr = GlobalLock(hmem);
                if ptr.is_null() {
                    let _ = GlobalFree(Some(hmem));
                    false
                } else {
                    std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr.cast::<u16>(), wide.len());
                    let _ = GlobalUnlock(hmem);
                    if SetClipboardData(CF_UNICODETEXT, Some(HANDLE(hmem.0))).is_ok() {
                        true
                    } else {
                        let _ = GlobalFree(Some(HGLOBAL(hmem.0)));
                        false
                    }
                }
            }
            Err(_) => false,
        };
        let _ = CloseClipboard();
        copied
    }
}

/// Reads UTF-8 text from the Windows clipboard (`CF_UNICODETEXT`).
///
/// Returns `None` if the clipboard cannot be opened, does not contain Unicode text, or cannot
/// be locked.
#[must_use]
pub fn read_text_from_clipboard() -> Option<String> {
    // SAFETY: Standard Win32 clipboard read sequence (`OpenClipboard` -> `GetClipboardData` ->
    // `GlobalSize` + `GlobalLock` -> copy UTF-16 slice up to NUL -> `GlobalUnlock` ->
    // `CloseClipboard`). The handle returned by `GetClipboardData` is owned by Windows and must
    // not be freed by the caller.
    unsafe {
        if OpenClipboard(None).is_err() {
            return None;
        }
        let result = match GetClipboardData(CF_UNICODETEXT) {
            Ok(handle) if !handle.is_invalid() => {
                let hmem = HGLOBAL(handle.0);
                let byte_len = GlobalSize(hmem);
                let unit_len = byte_len / std::mem::size_of::<u16>();
                if unit_len == 0 {
                    None
                } else {
                    let ptr = GlobalLock(hmem);
                    if ptr.is_null() {
                        None
                    } else {
                        let wide = std::slice::from_raw_parts(ptr.cast::<u16>(), unit_len);
                        let text = decode_wide_null(wide);
                        let _ = GlobalUnlock(hmem);
                        Some(text)
                    }
                }
            }
            _ => None,
        };
        let _ = CloseClipboard();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wide_roundtrip_handles_ascii_korean_and_nul_truncation() {
        let sample = "Hello 안녕\r\nworld";
        let encoded = to_wide_null(sample);
        assert_eq!(decode_wide_null(&encoded), sample);

        let mut with_trailing_garbage = encoded;
        with_trailing_garbage.extend_from_slice(&[b'X' as u16, b'Y' as u16]);
        assert_eq!(decode_wide_null(&with_trailing_garbage), sample);
        assert_eq!(decode_wide_null(&[]), "");
        assert_eq!(decode_wide_null(&[0]), "");
    }
}
