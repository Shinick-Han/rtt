//! Win32 native chrome helpers (Win11 DWM titlebar colors, titlebar icon hiding, clipboard).

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::core::BOOL;
use windows::Win32::Foundation::{GlobalFree, HANDLE, HGLOBAL, HWND, LPARAM, RECT};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE,
};
use windows::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Controls::{
    SetWindowThemeAttribute, WTA_NONCLIENT, WTA_OPTIONS, WTNCA_NODRAWICON, WTNCA_NOSYSMENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible, SetWindowPos,
    SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
};

const CF_UNICODETEXT: u32 = 13;

fn to_wide_null(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

const fn rgb_to_colorref(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) | ((g as u32) << 8) | ((b as u32) << 16)
}

/// Finds the current process's visible top-level main window (`HWND`).
pub fn find_own_main_hwnd() -> Option<HWND> {
    struct Search {
        pid: u32,
        found: HWND,
    }

    // SAFETY: Invoked synchronously by `EnumWindows` with `LPARAM` pointing to stack `Search`.
    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: `lparam.0` is the valid pointer to `Search` created in `find_own_main_hwnd`.
        let state = unsafe { &mut *(lparam.0 as *mut Search) };
        let mut win_pid = 0u32;
        // SAFETY: `GetWindowThreadProcessId` writes a `u32` into our valid stack variable.
        unsafe {
            GetWindowThreadProcessId(hwnd, Some(&mut win_pid));
        }
        // SAFETY: `IsWindowVisible` has no preconditions beyond a valid `HWND` from `EnumWindows`.
        if win_pid == state.pid && unsafe { IsWindowVisible(hwnd).as_bool() } {
            let mut rect = RECT::default();
            // SAFETY: `GetWindowRect` writes into our valid stack `RECT`.
            if unsafe { GetWindowRect(hwnd, &mut rect).is_ok() }
                && (rect.right - rect.left) > 100
                && (rect.bottom - rect.top) > 100
            {
                state.found = hwnd;
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut search = Search {
        // SAFETY: `GetCurrentProcessId` has no preconditions.
        pid: unsafe { GetCurrentProcessId() },
        found: HWND::default(),
    };
    let ptr = (&mut search as *mut Search) as isize;
    // SAFETY: `enum_proc` accesses `search` only during the synchronous `EnumWindows` call.
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(ptr));
    }

    if search.found.is_invalid() {
        None
    } else {
        Some(search.found)
    }
}

/// Applies Win11 DWM titlebar colors matching R4-B tokens (`bg` caption, `t3` title text).
///
/// Unsupported attributes on older Windows builds are ignored gracefully.
pub fn apply_dwm_titlebar(is_dark: bool) {
    let Some(hwnd) = find_own_main_hwnd() else {
        return;
    };

    let dark_flag: i32 = i32::from(is_dark);
    // Light: bg #ffffff, t3 #8b95a1 | Dark: bg #17171c, t3 #74777f
    let caption = if is_dark {
        rgb_to_colorref(0x17, 0x17, 0x1c)
    } else {
        rgb_to_colorref(0xff, 0xff, 0xff)
    };
    let text = if is_dark {
        rgb_to_colorref(0x74, 0x77, 0x7f)
    } else {
        rgb_to_colorref(0x8b, 0x95, 0xa1)
    };

    // SAFETY: `hwnd` is our live top-level window and each attribute pointer references a valid
    // 4-byte stack scalar matching the byte length argument.
    unsafe {
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            (&raw const dark_flag).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_CAPTION_COLOR,
            (&raw const caption).cast(),
            std::mem::size_of::<u32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_TEXT_COLOR,
            (&raw const text).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

/// Hides the default Win32 titlebar icon via DWM non-client theme attributes (`WTNCA_NODRAWICON`)
/// so only the `"RTT"` caption text appears, while keeping the taskbar icon and all native
/// resize/minimize/Snap/always-on-top styles untouched.
pub fn hide_titlebar_icon() {
    let Some(hwnd) = find_own_main_hwnd() else {
        return;
    };

    let flags = WTNCA_NODRAWICON | WTNCA_NOSYSMENU;
    let options = WTA_OPTIONS {
        dwFlags: flags,
        dwMask: flags,
    };

    // SAFETY: `hwnd` is our own live top-level window and `options` is a properly initialized
    // `WTA_OPTIONS` struct whose exact byte size is passed to `SetWindowThemeAttribute`.
    // No window styles or taskbar icons are modified.
    unsafe {
        let _ = SetWindowThemeAttribute(
            hwnd,
            WTA_NONCLIENT,
            (&raw const options).cast(),
            std::mem::size_of::<WTA_OPTIONS>() as u32,
        );
        let _ = SetWindowPos(
            hwnd,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_rgb_to_win32_bgr_colorref() {
        assert_eq!(rgb_to_colorref(0xff, 0xff, 0xff), 0x00ff_ffff);
        assert_eq!(rgb_to_colorref(0x17, 0x17, 0x1c), 0x001c_1717);
        assert_eq!(rgb_to_colorref(0x8b, 0x95, 0xa1), 0x00a1_958b);
        assert_eq!(rgb_to_colorref(0x74, 0x77, 0x7f), 0x007f_7774);
    }
}
