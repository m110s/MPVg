//! Offscreen OpenGL context for mpv's render API.
//!
//! GPUI draws with Direct3D 11 (Windows) / wgpu (Linux) and has no GL surface mpv could
//! draw into. mpv therefore renders in its own context on the video thread
//! (`player.rs`), into an FBO the size of the video area, and the frame is read back
//! and shown as a GPUI image.
//!   - Windows: WGL on a hidden 16×16 window (the pixel format needs a window DC; the
//!     window is never shown, rendering goes to our FBO)
//!   - Linux (development only): EGL without a surface (Mesa surfaceless platform)

use std::ffi::{c_char, c_void, CStr};

pub struct GlContext {
    imp: imp::Context,
}

impl GlContext {
    /// Creates the context and makes it current on this thread
    pub fn new() -> Result<Self, String> {
        let imp = imp::Context::new()?;
        Ok(Self { imp })
    }

    pub fn proc_address(&self, name: &str) -> *const c_void {
        self.imp.proc_address(name)
    }

    /// `get_proc_address` for mpv: `ctx` = `&GlContext`
    pub unsafe extern "C" fn mpv_get_proc_address(ctx: *mut c_void, name: *const c_char) -> *mut c_void {
        if ctx.is_null() || name.is_null() {
            return std::ptr::null_mut();
        }
        let this = &*(ctx as *const GlContext);
        match CStr::from_ptr(name).to_str() {
            Ok(n) => this.proc_address(n) as *mut c_void,
            Err(_) => std::ptr::null_mut(),
        }
    }
}

#[cfg(windows)]
mod imp {
    use std::ffi::{c_void, CString};
    use std::ptr::null_mut;
    use winapi::shared::minwindef::HMODULE;
    use winapi::shared::windef::{HDC, HGLRC, HWND};
    use winapi::um::libloaderapi::{GetModuleHandleW, GetProcAddress, LoadLibraryA};
    use winapi::um::wingdi::*;
    use winapi::um::winuser::*;

    pub struct Context {
        hwnd: HWND,
        hdc: HDC,
        hglrc: HGLRC,
        opengl32: HMODULE,
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    impl Context {
        pub fn new() -> Result<Self, String> {
            unsafe {
                let hinst = GetModuleHandleW(null_mut());
                let class = wide("MPVgVideoGL");
                let mut wc: WNDCLASSW = std::mem::zeroed();
                wc.style = CS_OWNDC;
                wc.lpfnWndProc = Some(DefWindowProcW);
                wc.hInstance = hinst;
                wc.lpszClassName = class.as_ptr();
                // Fails harmlessly when the class is already registered (second video thread)
                RegisterClassW(&wc);
                let title = wide("MPVg GL");
                let hwnd = CreateWindowExW(
                    0,
                    class.as_ptr(),
                    title.as_ptr(),
                    WS_OVERLAPPEDWINDOW,
                    0,
                    0,
                    16,
                    16,
                    null_mut(),
                    null_mut(),
                    hinst,
                    null_mut(),
                );
                if hwnd.is_null() {
                    return Err("CreateWindowEx for the GL context failed".into());
                }
                let hdc = GetDC(hwnd);
                let mut pfd: PIXELFORMATDESCRIPTOR = std::mem::zeroed();
                pfd.nSize = std::mem::size_of::<PIXELFORMATDESCRIPTOR>() as u16;
                pfd.nVersion = 1;
                pfd.dwFlags = PFD_DRAW_TO_WINDOW | PFD_SUPPORT_OPENGL | PFD_DOUBLEBUFFER;
                pfd.iPixelType = PFD_TYPE_RGBA;
                pfd.cColorBits = 32;
                pfd.cAlphaBits = 8;
                pfd.iLayerType = PFD_MAIN_PLANE;
                let format = ChoosePixelFormat(hdc, &pfd);
                if format == 0 || SetPixelFormat(hdc, format, &pfd) == 0 {
                    ReleaseDC(hwnd, hdc);
                    DestroyWindow(hwnd);
                    return Err("No OpenGL pixel format (graphics driver without OpenGL?)".into());
                }
                let hglrc = wglCreateContext(hdc);
                if hglrc.is_null() || wglMakeCurrent(hdc, hglrc) == 0 {
                    ReleaseDC(hwnd, hdc);
                    DestroyWindow(hwnd);
                    return Err("wglCreateContext failed (graphics driver without OpenGL?)".into());
                }
                let opengl32 = LoadLibraryA(b"opengl32.dll\0".as_ptr() as *const i8);
                Ok(Self { hwnd, hdc, hglrc, opengl32 })
            }
        }

        pub fn proc_address(&self, name: &str) -> *const c_void {
            let Ok(c) = CString::new(name) else { return std::ptr::null() };
            unsafe {
                // wglGetProcAddress only knows extension / GL > 1.1 functions; it may
                // return 1, 2, 3 or -1 instead of NULL. GL 1.1 comes from opengl32.dll.
                let p = wglGetProcAddress(c.as_ptr()) as isize;
                if !matches!(p, 0 | 1 | 2 | 3 | -1) {
                    return p as *const c_void;
                }
                if self.opengl32.is_null() {
                    return std::ptr::null();
                }
                GetProcAddress(self.opengl32, c.as_ptr()) as *const c_void
            }
        }
    }

    impl Drop for Context {
        fn drop(&mut self) {
            unsafe {
                wglMakeCurrent(null_mut(), null_mut());
                wglDeleteContext(self.hglrc);
                ReleaseDC(self.hwnd, self.hdc);
                DestroyWindow(self.hwnd);
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    use khronos_egl as egl;
    use std::ffi::c_void;

    const PLATFORM_SURFACELESS_MESA: egl::Enum = 0x31DD;

    pub struct Context {
        egl: egl::DynamicInstance<egl::EGL1_4>,
        display: egl::Display,
        context: egl::Context,
    }

    impl Context {
        pub fn new() -> Result<Self, String> {
            let egl = unsafe { egl::DynamicInstance::<egl::EGL1_4>::load_required() }
                .map_err(|e| format!("libEGL: {e}"))?;
            // Surfaceless platform (no X11 / Wayland connection needed); fall back to the default display
            let display = egl
                .upcast::<egl::EGL1_5>()
                .and_then(|egl15| unsafe {
                    egl15
                        .get_platform_display(PLATFORM_SURFACELESS_MESA, egl::DEFAULT_DISPLAY, &[egl::ATTRIB_NONE])
                        .ok()
                })
                .or_else(|| unsafe { egl.get_display(egl::DEFAULT_DISPLAY) })
                .ok_or("No EGL display")?;
            egl.initialize(display).map_err(|e| format!("eglInitialize: {e}"))?;
            egl.bind_api(egl::OPENGL_API).map_err(|e| format!("eglBindAPI: {e}"))?;
            let config = egl
                .choose_first_config(display, &[egl::RENDERABLE_TYPE, egl::OPENGL_BIT, egl::SURFACE_TYPE, 0, egl::NONE])
                .map_err(|e| format!("eglChooseConfig: {e}"))?
                .ok_or("No EGL config for desktop OpenGL")?;
            let context = egl
                .create_context(display, config, None, &[egl::NONE])
                .map_err(|e| format!("eglCreateContext: {e}"))?;
            egl.make_current(display, None, None, Some(context))
                .map_err(|e| format!("eglMakeCurrent: {e}"))?;
            Ok(Self { egl, display, context })
        }

        pub fn proc_address(&self, name: &str) -> *const c_void {
            self.egl
                .get_proc_address(name)
                .map_or(std::ptr::null(), |f| f as *const c_void)
        }
    }

    impl Drop for Context {
        fn drop(&mut self) {
            let _ = self.egl.make_current(self.display, None, None, None);
            let _ = self.egl.destroy_context(self.display, self.context);
        }
    }
}
