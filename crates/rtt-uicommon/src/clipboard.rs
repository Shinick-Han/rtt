//! Win32 clipboard helper (`CF_UNICODETEXT`).

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

const CF_UNICODETEXT: u32 = 13;

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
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
