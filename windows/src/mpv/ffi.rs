//! libmpv C API, loaded at run time (libloading).
//!
//! Windows: `libmpv-2.dll` from `bin\` next to the .exe (the installer bundles it), then
//! next to the .exe, then the DLL search path. Linux (development): `libmpv.so.2`.
//! Loading at run time means the build needs no mpv import library or headers, and a
//! missing DLL is an error message in the app instead of a crash at start.

#![allow(non_camel_case_types, dead_code)]

use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;

pub type mpv_handle = c_void;
pub type mpv_render_context = c_void;

pub const MPV_FORMAT_NONE: c_int = 0;
pub const MPV_FORMAT_STRING: c_int = 1;
pub const MPV_FORMAT_FLAG: c_int = 3;
pub const MPV_FORMAT_INT64: c_int = 4;
pub const MPV_FORMAT_DOUBLE: c_int = 5;
pub const MPV_FORMAT_NODE_MAP: c_int = 8;
pub const MPV_FORMAT_BYTE_ARRAY: c_int = 9;

pub const MPV_EVENT_NONE: c_int = 0;
pub const MPV_EVENT_SHUTDOWN: c_int = 1;
pub const MPV_EVENT_START_FILE: c_int = 6;
pub const MPV_EVENT_END_FILE: c_int = 7;
pub const MPV_EVENT_FILE_LOADED: c_int = 8;
pub const MPV_EVENT_PLAYBACK_RESTART: c_int = 21;
pub const MPV_EVENT_PROPERTY_CHANGE: c_int = 22;

pub const MPV_END_FILE_REASON_EOF: c_int = 0;
pub const MPV_END_FILE_REASON_STOP: c_int = 2;
pub const MPV_END_FILE_REASON_QUIT: c_int = 3;
pub const MPV_END_FILE_REASON_ERROR: c_int = 4;

pub const MPV_RENDER_PARAM_INVALID: c_int = 0;
pub const MPV_RENDER_PARAM_API_TYPE: c_int = 1;
pub const MPV_RENDER_PARAM_OPENGL_INIT_PARAMS: c_int = 2;
pub const MPV_RENDER_PARAM_OPENGL_FBO: c_int = 3;
pub const MPV_RENDER_PARAM_FLIP_Y: c_int = 4;
pub const MPV_RENDER_PARAM_X11_DISPLAY: c_int = 8;
pub const MPV_RENDER_PARAM_SW_SIZE: c_int = 17;
pub const MPV_RENDER_PARAM_SW_FORMAT: c_int = 18;
pub const MPV_RENDER_PARAM_SW_STRIDE: c_int = 19;
pub const MPV_RENDER_PARAM_SW_POINTER: c_int = 20;
pub const MPV_RENDER_PARAM_D3D11_INIT_PARAMS: c_int = 21;
pub const MPV_RENDER_PARAM_D3D11_FBO: c_int = 22;

pub const MPV_RENDER_UPDATE_FRAME: u64 = 1;

#[repr(C)]
pub struct mpv_event {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_event_end_file {
    pub reason: c_int,
    pub error: c_int,
    pub playlist_entry_id: i64,
    pub playlist_insert_id: i64,
    pub playlist_insert_num_entries: c_int,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union mpv_node_u {
    pub string: *mut c_char,
    pub flag: c_int,
    pub int64: i64,
    pub double_: f64,
    pub list: *mut mpv_node_list,
    pub ba: *mut mpv_byte_array,
}

#[repr(C)]
pub struct mpv_node {
    pub u: mpv_node_u,
    pub format: c_int,
}

#[repr(C)]
pub struct mpv_node_list {
    pub num: c_int,
    pub values: *mut mpv_node,
    pub keys: *mut *mut c_char,
}

#[repr(C)]
pub struct mpv_byte_array {
    pub data: *mut c_void,
    pub size: usize,
}

#[repr(C)]
pub struct mpv_event_property {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct mpv_render_param {
    pub type_: c_int,
    pub data: *mut c_void,
}

pub type GetProcAddressFn = unsafe extern "C" fn(ctx: *mut c_void, name: *const c_char) -> *mut c_void;

#[repr(C)]
pub struct mpv_opengl_init_params {
    pub get_proc_address: Option<GetProcAddressFn>,
    pub get_proc_address_ctx: *mut c_void,
}

#[repr(C)]
pub struct mpv_d3d11_init_params {
    pub device: *mut c_void,
}

#[repr(C)]
pub struct mpv_d3d11_fbo {
    pub tex: *mut c_void,
}

#[repr(C)]
pub struct mpv_opengl_fbo {
    pub fbo: c_int,
    pub w: c_int,
    pub h: c_int,
    pub internal_format: c_int,
}

pub type Callback = unsafe extern "C" fn(ctx: *mut c_void);

macro_rules! mpv_api {
    ($( $name:ident : fn($($arg:ty),*) $(-> $ret:ty)? ;)*) => {
        /// libmpv functions this app uses
        pub struct Api {
            _lib: libloading::Library,
            $( pub $name: unsafe extern "C" fn($($arg),*) $(-> $ret)?, )*
        }

        impl Api {
            unsafe fn load(lib: libloading::Library) -> Result<Self, String> {
                $(
                    let $name = *lib
                        .get::<unsafe extern "C" fn($($arg),*) $(-> $ret)?>(concat!(stringify!($name), "\0").as_bytes())
                        .map_err(|e| format!("libmpv has no {}: {e}", stringify!($name)))?;
                )*
                Ok(Self { _lib: lib, $($name,)* })
            }
        }
    };
}

mpv_api! {
    mpv_client_api_version: fn() -> u64;
    mpv_create: fn() -> *mut mpv_handle;
    mpv_initialize: fn(*mut mpv_handle) -> c_int;
    mpv_terminate_destroy: fn(*mut mpv_handle);
    mpv_error_string: fn(c_int) -> *const c_char;
    mpv_free: fn(*mut c_void);
    mpv_set_option_string: fn(*mut mpv_handle, *const c_char, *const c_char) -> c_int;
    mpv_set_property: fn(*mut mpv_handle, *const c_char, c_int, *mut c_void) -> c_int;
    mpv_set_property_string: fn(*mut mpv_handle, *const c_char, *const c_char) -> c_int;
    mpv_get_property: fn(*mut mpv_handle, *const c_char, c_int, *mut c_void) -> c_int;
    mpv_get_property_string: fn(*mut mpv_handle, *const c_char) -> *mut c_char;
    mpv_observe_property: fn(*mut mpv_handle, u64, *const c_char, c_int) -> c_int;
    mpv_command: fn(*mut mpv_handle, *mut *const c_char) -> c_int;
    mpv_command_async: fn(*mut mpv_handle, u64, *mut *const c_char) -> c_int;
    mpv_command_ret: fn(*mut mpv_handle, *mut *const c_char, *mut mpv_node) -> c_int;
    mpv_free_node_contents: fn(*mut mpv_node);
    mpv_request_event: fn(*mut mpv_handle, c_int, c_int) -> c_int;
    mpv_wait_event: fn(*mut mpv_handle, f64) -> *mut mpv_event;
    mpv_set_wakeup_callback: fn(*mut mpv_handle, Option<Callback>, *mut c_void);
    mpv_render_context_create: fn(*mut *mut mpv_render_context, *mut mpv_handle, *mut mpv_render_param) -> c_int;
    mpv_render_context_set_update_callback: fn(*mut mpv_render_context, Option<Callback>, *mut c_void);
    mpv_render_context_update: fn(*mut mpv_render_context) -> u64;
    mpv_render_context_render: fn(*mut mpv_render_context, *mut mpv_render_param) -> c_int;
    mpv_render_context_report_swap: fn(*mut mpv_render_context);
    mpv_render_context_free: fn(*mut mpv_render_context);
}

/// Library file names to try, in order
fn candidates() -> Vec<std::path::PathBuf> {
    #[cfg(windows)]
    let names = ["libmpv-2.dll", "mpv-2.dll", "mpv-1.dll"];
    #[cfg(not(windows))]
    let names = ["libmpv.so.2", "libmpv.so"];
    let mut out = Vec::new();
    if let Some(dir) = crate::log::app_dir() {
        for n in names {
            out.push(dir.join("bin").join(n));
            out.push(dir.join(n));
        }
    }
    out.extend(names.iter().map(std::path::PathBuf::from));
    out
}

static API: OnceLock<Result<Api, String>> = OnceLock::new();

/// The loaded libmpv, or why it could not be loaded
pub fn api() -> Result<&'static Api, String> {
    API.get_or_init(|| {
        let mut errors = Vec::new();
        for path in candidates() {
            // Bare names go through the system search; full paths only when they exist
            if path.components().count() > 1 && !path.exists() {
                continue;
            }
            match unsafe { libloading::Library::new(&path) } {
                Ok(lib) => {
                    let api = unsafe { Api::load(lib) }?;
                    let v = unsafe { (api.mpv_client_api_version)() };
                    crate::app_log!(
                        "[mpv] loaded {} (client API {}.{})",
                        path.display(),
                        v >> 16,
                        v & 0xffff
                    );
                    return Ok(api);
                }
                Err(e) => errors.push(format!("{}: {e}", path.display())),
            }
        }
        Err(format!("libmpv was not found ({})", errors.join("; ")))
    })
    .as_ref()
    .map_err(|e| e.clone())
}

pub fn error_string(code: c_int) -> String {
    match api() {
        Ok(api) => unsafe {
            let p = (api.mpv_error_string)(code);
            if p.is_null() {
                code.to_string()
            } else {
                std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
            }
        },
        Err(_) => code.to_string(),
    }
}
