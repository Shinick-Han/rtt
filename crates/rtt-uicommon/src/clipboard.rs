//! Win32 clipboard helper (`CF_UNICODETEXT`).

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::core::{w, PCWSTR};
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, GetClipboardData, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{
    GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock, GMEM_MOVEABLE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WINDOW_STYLE,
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

/// Creates an invisible message-only window on the current thread to own the clipboard.
fn create_clipboard_owner() -> Option<HWND> {
    // SAFETY: `STATIC` is a system window class, the class name is a NUL-terminated literal, and
    // every other pointer or handle argument is null or the documented `HWND_MESSAGE` parent.
    unsafe {
        CreateWindowExW(
            WINDOW_EX_STYLE(0),
            w!("STATIC"),
            PCWSTR::null(),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        )
    }
    .ok()
}

/// Copies UTF-8 text to the Windows clipboard as `CF_UNICODETEXT`.
///
/// Returns `true` if the clipboard was updated successfully.
pub fn copy_text_to_clipboard(text: &str) -> bool {
    // `SetClipboardData` fails after `EmptyClipboard` if the clipboard was opened without a window.
    let Some(owner) = create_clipboard_owner() else {
        return false;
    };
    let copied = set_clipboard_text(owner, &to_wide_null(text));
    // SAFETY: `owner` was created above on this same thread and is destroyed exactly once. The
    // clipboard data is already rendered, so it outlives its owner window.
    let _ = unsafe { DestroyWindow(owner) };
    copied
}

/// Replaces the clipboard contents with NUL-terminated UTF-16 `wide`, on behalf of `owner`.
fn set_clipboard_text(owner: HWND, wide: &[u16]) -> bool {
    let byte_len = std::mem::size_of_val(wide);

    // SAFETY: Standard Win32 clipboard sequence (`OpenClipboard` -> `EmptyClipboard` ->
    // `GlobalAlloc`/`GlobalLock`/`GlobalUnlock` -> `SetClipboardData` -> `CloseClipboard`).
    // The copy writes exactly the `byte_len` bytes allocated for `wide`.
    // Ownership of `hmem` transfers to Windows only when `SetClipboardData` succeeds; on failure
    // we free `hmem` ourselves before closing the clipboard.
    unsafe {
        if OpenClipboard(Some(owner)).is_err() {
            return false;
        }
        if EmptyClipboard().is_err() {
            let _ = CloseClipboard();
            return false;
        }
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

    #[test]
    fn clipboard_owner_window_can_be_created_and_destroyed() {
        // Does not open or change the clipboard.
        let owner = create_clipboard_owner().expect("message-only window");
        // SAFETY: `owner` was just created on this thread and is destroyed once.
        assert!(unsafe { DestroyWindow(owner) }.is_ok());
    }
}
