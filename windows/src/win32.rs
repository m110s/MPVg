//! What GPUI has no API for: hiding the cursor, keeping the screen on while a video
//! plays, resizing the window around its center. No-ops (or the GPUI fallback) on the
//! Linux development build.

use gpui_kit::*;

#[cfg(windows)]
pub fn hwnd(window: &Window) -> Option<winapi::shared::windef::HWND> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as winapi::shared::windef::HWND),
        _ => None,
    }
}

/// Cursor off until the mouse moves (GPUI sets it again on WM_SETCURSOR, which comes
/// with the next movement — that is also when the controls come back)
pub fn hide_cursor(window: &Window) {
    #[cfg(windows)]
    unsafe {
        use winapi::um::winuser::{GetCursorPos, SetCursor, WindowFromPoint};
        let Some(own) = hwnd(window) else { return };
        // Only when the pointer is over our window (not over another app on top of it)
        let mut p: winapi::shared::windef::POINT = std::mem::zeroed();
        if GetCursorPos(&mut p) != 0 && WindowFromPoint(p) == own {
            SetCursor(std::ptr::null_mut());
        }
    }
    #[cfg(not(windows))]
    let _ = window;
}

/// Moves the window with the pressed mouse (video area drag). GPUI's `start_window_move`
/// does nothing on Windows: the system move loop is started here instead. Posted, not
/// sent — the modal loop must not run inside a GPUI event handler.
pub fn start_window_move(window: &Window) {
    #[cfg(windows)]
    unsafe {
        use winapi::um::winuser::{HTCAPTION, PostMessageW, ReleaseCapture, SC_MOVE, WM_SYSCOMMAND};
        let Some(hwnd) = hwnd(window) else { return };
        // GPUI captured the mouse on the press; the move loop needs it free
        ReleaseCapture();
        PostMessageW(hwnd, WM_SYSCOMMAND, SC_MOVE | HTCAPTION as usize, 0);
    }
    #[cfg(not(windows))]
    window.start_window_move();
}

/// Screen saver / display sleep / system sleep blocked while `on`
pub fn keep_awake(on: bool) {
    #[cfg(windows)]
    unsafe {
        use winapi::um::winbase::SetThreadExecutionState;
        use winapi::um::winnt::{ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED};
        let flags = if on { ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS };
        SetThreadExecutionState(flags);
    }
    #[cfg(not(windows))]
    let _ = on;
}

/// New content size, keeping the window's center where it was (inside the visible
/// area of the monitor). GPUI's `resize` keeps the top-left corner.
pub fn resize_centered(window: &mut Window, content: Size<Pixels>, visible: Bounds<Pixels>) {
    let old = window.bounds();
    let center = old.center();
    let w = content.width.min(visible.size.width);
    let h = content.height.min(visible.size.height);
    let x = (center.x - w / 2.).max(visible.left()).min(visible.right() - w);
    let y = (center.y - h / 2.).max(visible.top()).min(visible.bottom() - h);
    window.resize(size(w, h));
    #[cfg(windows)]
    unsafe {
        use winapi::um::winuser::{GetWindowRect, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos};
        let Some(hwnd) = hwnd(window) else { return };
        // Move by the difference (the outer rectangle includes invisible borders)
        let scale = window.scale_factor();
        let dx = (f32::from(x - old.origin.x) * scale).round() as i32;
        let dy = (f32::from(y - old.origin.y) * scale).round() as i32;
        let mut r: winapi::shared::windef::RECT = std::mem::zeroed();
        if GetWindowRect(hwnd, &mut r) != 0 && (dx != 0 || dy != 0) {
            SetWindowPos(hwnd, std::ptr::null_mut(), r.left + dx, r.top + dy, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE);
        }
    }
    #[cfg(not(windows))]
    let _ = (x, y);
}
