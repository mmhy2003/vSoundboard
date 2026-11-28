//! The only place with Win32 calls on vSoundboard's own window: GPUI has no hide/show or runtime always-on-top.
//!
//! Handles are passed as `isize` so they are `Send` and can be stored.

use gpui_kit::Window;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongPtrW, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindowVisible,
    SW_HIDE, SW_RESTORE, SW_SHOW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetForegroundWindow,
    SetWindowPos, ShowWindow, WS_EX_TOPMOST,
};

/// The Win32 handle of a GPUI window.
pub fn hwnd_of(window: &Window) -> Option<isize> {
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

/// Hides the window (to the tray); nothing is painted until it is shown again.
pub fn hide(hwnd: isize) {
    // SAFETY: ShowWindow accepts any window handle; a stale one just fails.
    unsafe { ShowWindow(hwnd as _, SW_HIDE) };
}

/// Shows the window, restores it if minimized, and brings it to the front.
pub fn show_and_focus(hwnd: isize) {
    // SAFETY: these calls accept any window handle; a stale one just fails.
    unsafe {
        ShowWindow(hwnd as _, SW_SHOW);
        if IsIconic(hwnd as _) != 0 {
            ShowWindow(hwnd as _, SW_RESTORE);
        }
        SetForegroundWindow(hwnd as _);
    }
}

/// Keeps the window above all others (`on`) or returns it to the normal z-order.
pub fn set_topmost(hwnd: isize, on: bool) {
    let after = if on { HWND_TOPMOST } else { HWND_NOTOPMOST };
    // SAFETY: SetWindowPos accepts any window handle; position, size and focus are left alone.
    unsafe {
        SetWindowPos(
            hwnd as _,
            after,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        )
    };
}

/// Whether the window is shown (not hidden in the tray).
pub fn is_visible(hwnd: isize) -> bool {
    // SAFETY: IsWindowVisible accepts any window handle.
    unsafe { IsWindowVisible(hwnd as _) != 0 }
}

/// Whether the window is pinned above all others.
pub fn is_topmost(hwnd: isize) -> bool {
    // SAFETY: GetWindowLongPtrW accepts any window handle; a stale one returns 0.
    let style = unsafe { GetWindowLongPtrW(hwnd as _, GWL_EXSTYLE) };
    style as u32 & WS_EX_TOPMOST != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, WS_OVERLAPPEDWINDOW,
    };
    use windows_sys::w;

    /// Z-order and the foreground window are desktop-wide: a parallel test activating its window
    /// can drop a concurrent HWND_TOPMOST, so these tests take turns.
    static WINDOWS: Mutex<()> = Mutex::new(());

    /// A real, hidden Win32 window, so the helpers are tested without GPUI.
    fn test_window() -> isize {
        // SAFETY: a built-in window class with NUL-terminated names and no parent, menu or data.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                w!("STATIC"),
                w!("vsb-test"),
                WS_OVERLAPPEDWINDOW,
                0,
                0,
                100,
                100,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        assert!(!hwnd.is_null(), "CreateWindowExW failed");
        hwnd as isize
    }

    fn destroy(hwnd: isize) {
        // SAFETY: the window was created by `test_window` on this thread and is destroyed once.
        unsafe { DestroyWindow(hwnd as _) };
    }

    #[test]
    fn hide_and_show() {
        let _turn = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
        let h = test_window();
        show_and_focus(h);
        assert!(is_visible(h), "visible after show_and_focus");
        hide(h);
        assert!(!is_visible(h), "hidden after hide");
        destroy(h);
    }

    #[test]
    fn topmost_toggles() {
        let _turn = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
        let h = test_window();
        set_topmost(h, true);
        assert!(is_topmost(h), "pinned on top");
        set_topmost(h, false);
        assert!(!is_topmost(h), "unpinned");
        destroy(h);
    }
}
