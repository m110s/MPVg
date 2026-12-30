//! The window mpv draws into by itself (Windows): a child of the main window, under
//! GPUI's content (`vendor/README.md`), at the place of the video area.
//!
//! This is how other players on Windows do it: the decoded frame stays on the GPU and mpv
//! presents it with its own Direct3D 11 swap chain. The render API path (`d3d11.rs`)
//! has to copy every frame to RAM and upload it again for GPUI, which weak laptops
//! cannot do in time for 4K.
//!
//! The window is disabled, so mouse, keyboard and drops go to the main window as if it
//! were not there.

use gpui_kit::*;
use std::cell::Cell;
use std::ptr::null_mut;
use winapi::shared::windef::HWND;
use winapi::um::libloaderapi::GetModuleHandleW;
use winapi::um::winuser::*;

pub struct VideoWindow {
    hwnd: HWND,
    /// Place in the main window in device pixels (`None`: hidden)
    place: Cell<Option<(i32, i32, i32, i32)>>,
}

impl VideoWindow {
    pub fn new(window: &Window) -> Option<Self> {
        let parent = crate::win32::hwnd(window)?;
        let class: Vec<u16> = "MPVgVideo\0".encode_utf16().collect();
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(DefWindowProcW);
            wc.hInstance = instance;
            wc.lpszClassName = class.as_ptr();
            RegisterClassW(&wc);
            let hwnd = CreateWindowExW(
                WS_EX_NOPARENTNOTIFY,
                class.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_DISABLED | WS_CLIPCHILDREN | WS_CLIPSIBLINGS,
                0,
                0,
                16,
                16,
                parent,
                null_mut(),
                instance,
                null_mut(),
            );
            (!hwnd.is_null()).then(|| Self { hwnd, place: Cell::new(None) })
        }
    }

    /// For mpv's `wid`
    pub fn id(&self) -> i64 {
        self.hwnd as usize as i64
    }

    /// Follows the video area; `None` hides it
    pub fn place(&self, place: Option<(i32, i32, i32, i32)>) {
        if self.place.replace(place) == place {
            return;
        }
        let flags = SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER;
        unsafe {
            match place {
                Some((x, y, w, h)) => SetWindowPos(self.hwnd, null_mut(), x, y, w, h, flags | SWP_SHOWWINDOW),
                None => SetWindowPos(self.hwnd, null_mut(), 0, 0, 0, 0, flags | SWP_NOMOVE | SWP_NOSIZE | SWP_HIDEWINDOW),
            };
        }
    }
}

impl Drop for VideoWindow {
    fn drop(&mut self) {
        // Already gone when the main window was closed first
        unsafe {
            if IsWindow(self.hwnd) != 0 {
                DestroyWindow(self.hwnd);
            }
        }
    }
}
