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

    /// Why this thread's desktop can't take user input, if it can't: a service's window station,
    /// or a locked or disconnected session (as on some CI runners).
    fn no_interactive_desktop() -> Option<String> {
        use windows_sys::Win32::Foundation::HANDLE;
        use windows_sys::Win32::System::StationsAndDesktops::{
            CloseDesktop, DESKTOP_READOBJECTS, GetProcessWindowStation, GetThreadDesktop,
            GetUserObjectInformationW, OpenInputDesktop, UOI_FLAGS, UOI_NAME, USEROBJECTFLAGS,
        };
        use windows_sys::Win32::System::Threading::GetCurrentThreadId;
        use windows_sys::Win32::UI::WindowsAndMessaging::WSF_VISIBLE;
        let name = |obj: HANDLE| {
            let mut buf = [0u16; 256];
            // SAFETY: `obj` is an open station or desktop handle; the buffer size is in bytes.
            unsafe {
                GetUserObjectInformationW(
                    obj,
                    UOI_NAME,
                    buf.as_mut_ptr().cast(),
                    size_of_val(&buf) as u32,
                    std::ptr::null_mut(),
                )
            };
            let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
            String::from_utf16_lossy(&buf[..len])
        };
        let mut flags = USEROBJECTFLAGS {
            fInherit: 0,
            fReserved: 0,
            dwFlags: 0,
        };
        // SAFETY: the process's own station handle (not closed); the buffer is sized for it.
        let ok = unsafe {
            GetUserObjectInformationW(
                GetProcessWindowStation(),
                UOI_FLAGS,
                (&raw mut flags).cast(),
                size_of::<USEROBJECTFLAGS>() as u32,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || flags.dwFlags & WSF_VISIBLE as u32 == 0 {
            return Some("the window station is not interactive".into());
        }
        // SAFETY: opens the desktop taking input, read-only; it is closed below.
        let input = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
        if input.is_null() {
            return Some("no input desktop (session locked or disconnected)".into());
        }
        let input_name = name(input);
        // SAFETY: `input` was opened above and is closed once.
        unsafe { CloseDesktop(input) };
        // SAFETY: this thread's desktop handle; it must not be closed.
        let own = name(unsafe { GetThreadDesktop(GetCurrentThreadId()) });
        (own != input_name).then(|| format!("input goes to desktop {input_name}, not {own}"))
    }

    #[test]
    fn topmost_toggles() {
        use windows_sys::Win32::Foundation::GetLastError;
        use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
        let _turn = WINDOWS.lock().unwrap_or_else(|e| e.into_inner());
        let h = test_window();
        // The app pins its shown window when the user clicks the pin.
        show_and_focus(h);
        set_topmost(h, true);
        // SAFETY: reads this thread's last Win32 error, as left by SetWindowPos.
        let err = unsafe { GetLastError() };
        if !is_topmost(h) {
            // SAFETY: both accept any window handle.
            let (style, fg) = unsafe {
                (
                    GetWindowLongPtrW(h as _, GWL_EXSTYLE),
                    GetForegroundWindow() as isize == h,
                )
            };
            eprintln!("ex-style {style:#x}, foreground {fg}");
            destroy(h);
            if let Some(why) = no_interactive_desktop() {
                eprintln!("skipped: no interactive desktop ({why}), z-order can't be set");
                return;
            }
            panic!("pinned on top (SetWindowPos error {err}, interactive desktop)");
        }
        set_topmost(h, false);
        assert!(!is_topmost(h), "unpinned");
        destroy(h);
    }
}
