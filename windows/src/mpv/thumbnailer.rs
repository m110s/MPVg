//! Seek bar thumbnails: a second, invisible mpv in a worker thread (like mpv's thumbfast;
//! port of the GTK version's thumbnailer.rs). The file stays open; per thumbnail
//! `seek <t> absolute+keyframes` → wait for PLAYBACK_RESTART → `screenshot-raw video`
//! (bgr0, scaled to the thumbnail width by a `vf`).
//!
//! Latest request wins: a newer request replaces one that was not answered yet, so the
//! preview catches up with the pointer instead of working through a queue.

use super::ffi::{self, *};
use std::ffi::{CStr, CString};
use std::ptr;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

pub struct Thumb {
    pub id: u64,
    pub width: u32,
    pub height: u32,
    /// BGRA, opaque, rows top to bottom
    pub bgra: Vec<u8>,
    pub took: Duration,
}

#[derive(Clone, Copy)]
struct Request {
    id: u64,
    time: f64,
    width: i32,
    hw: bool,
}

#[derive(Default)]
struct State {
    path: Option<String>,
    request: Option<Request>,
    quit: bool,
}

pub struct Thumbnailer {
    shared: Arc<(Mutex<State>, Condvar)>,
    next_id: u64,
}

impl Thumbnailer {
    /// Starts the worker; thumbnails are sent to `results`
    pub fn new(results: impl Fn(Thumb) -> bool + Send + 'static) -> Option<Self> {
        let api = ffi::api().ok()?;
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let worker_shared = shared.clone();
        std::thread::Builder::new()
            .name("thumbnailer".into())
            .spawn(move || worker(api, worker_shared, results))
            .ok()?;
        Some(Self { shared, next_id: 0 })
    }

    /// File to take thumbnails from (None: nothing playing)
    pub fn set_file(&self, path: Option<String>) {
        let (lock, cvar) = &*self.shared;
        let mut st = lock.lock().unwrap();
        if st.path != path {
            st.path = path;
            st.request = None;
            cvar.notify_one();
        }
    }

    /// Thumbnail at `time`, `width` px wide; `hw`: GPU decoding (off while the main video
    /// is being dragged — both decoding on the GPU cost the main seek frames)
    pub fn request(&mut self, time: f64, width: i32, hw: bool) -> u64 {
        self.next_id += 1;
        let (lock, cvar) = &*self.shared;
        let mut st = lock.lock().unwrap();
        st.request = Some(Request { id: self.next_id, time, width, hw });
        cvar.notify_one();
        self.next_id
    }
}

impl Drop for Thumbnailer {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        lock.lock().unwrap().quit = true;
        cvar.notify_one();
    }
}

struct Mpv {
    api: &'static ffi::Api,
    ctx: *mut mpv_handle,
}

impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe { (self.api.mpv_terminate_destroy)(self.ctx) };
    }
}

impl Mpv {
    fn new(api: &'static ffi::Api) -> Option<Self> {
        let ctx = unsafe { (api.mpv_create)() };
        if ctx.is_null() {
            return None;
        }
        let mpv = Mpv { api, ctx };
        for (k, v) in [
            ("config", "no"),
            ("terminal", "no"),
            ("load-scripts", "no"),
            ("ytdl", "no"),
            ("vo", "null"),
            ("ao", "null"),
            ("aid", "no"),
            ("sid", "no"),
            ("sub-auto", "no"),
            ("audio-file-auto", "no"),
            ("pause", "yes"),
            ("keep-open", "always"),
            ("idle", "yes"),
            ("resume-playback", "no"),
            ("save-position-on-quit", "no"),
            ("hr-seek", "no"),
            ("hwdec", "auto-copy"),
            ("vd-lavc-skiploopfilter", "all"),
            ("vd-lavc-fast", "yes"),
            ("sws-scaler", "fast-bilinear"),
            ("vf", "scale=w=256:h=-2"),
            ("demuxer-max-bytes", "8MiB"),
            ("demuxer-readahead-secs", "0"),
        ] {
            mpv.set_option(k, v);
        }
        if let Ok(hw) = std::env::var("MPVG_THUMB_HWDEC") {
            mpv.set_option("hwdec", &hw);
        }
        if unsafe { (api.mpv_initialize)(ctx) } < 0 {
            return None;
        }
        Some(mpv)
    }

    fn set_option(&self, k: &str, v: &str) {
        let (k, v) = (CString::new(k).unwrap(), CString::new(v).unwrap());
        unsafe { (self.api.mpv_set_option_string)(self.ctx, k.as_ptr(), v.as_ptr()) };
    }

    fn command(&self, args: &[&str]) -> bool {
        let owned: Vec<CString> = args.iter().map(|a| CString::new(*a).unwrap_or_default()).collect();
        let mut ptrs: Vec<*const std::ffi::c_char> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(ptr::null());
        unsafe { (self.api.mpv_command)(self.ctx, ptrs.as_mut_ptr()) >= 0 }
    }

    /// Waits for one of `wanted` (None: timeout, file ended or mpv quit)
    fn wait_for(&self, wanted: &[i32], timeout: Duration) -> Option<i32> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            let ev = unsafe { &*(self.api.mpv_wait_event)(self.ctx, left.as_secs_f64()) };
            let id = ev.event_id;
            if wanted.contains(&id) {
                return Some(id);
            }
            if id == MPV_EVENT_END_FILE || id == MPV_EVENT_SHUTDOWN {
                return None;
            }
        }
    }

    /// `screenshot-raw video` → (width, height, BGRA)
    fn grab(&self) -> Option<(u32, u32, Vec<u8>)> {
        let cmd = [CString::new("screenshot-raw").unwrap(), CString::new("video").unwrap()];
        let mut args: Vec<*const std::ffi::c_char> = cmd.iter().map(|c| c.as_ptr()).collect();
        args.push(ptr::null());
        unsafe {
            let mut node: mpv_node = std::mem::zeroed();
            if (self.api.mpv_command_ret)(self.ctx, args.as_mut_ptr(), &mut node) < 0 {
                return None;
            }
            let (mut w, mut h, mut stride, mut data, mut bgr0) = (0i64, 0i64, 0i64, None::<Vec<u8>>, false);
            if node.format == MPV_FORMAT_NODE_MAP && !node.u.list.is_null() {
                let list = &*node.u.list;
                for i in 0..list.num.max(0) as usize {
                    let key = CStr::from_ptr(*list.keys.add(i)).to_bytes();
                    let val = &*list.values.add(i);
                    match key {
                        b"w" if val.format == MPV_FORMAT_INT64 => w = val.u.int64,
                        b"h" if val.format == MPV_FORMAT_INT64 => h = val.u.int64,
                        b"stride" if val.format == MPV_FORMAT_INT64 => stride = val.u.int64,
                        b"format" if val.format == MPV_FORMAT_STRING => {
                            bgr0 = CStr::from_ptr(val.u.string).to_bytes() == b"bgr0";
                        }
                        b"data" if val.format == MPV_FORMAT_BYTE_ARRAY && !val.u.ba.is_null() => {
                            let ba = &*val.u.ba;
                            data = Some(std::slice::from_raw_parts(ba.data as *const u8, ba.size).to_vec());
                        }
                        _ => {}
                    }
                }
            }
            (self.api.mpv_free_node_contents)(&mut node);
            let data = data?;
            let (w, h, stride) = (w as usize, h as usize, stride as usize);
            if !bgr0 || w == 0 || h == 0 || stride < w * 4 || data.len() < stride * h {
                return None;
            }
            // Tight rows, opaque alpha (bgr0 leaves it undefined)
            let mut bgra = Vec::with_capacity(w * h * 4);
            for y in 0..h {
                bgra.extend_from_slice(&data[y * stride..y * stride + w * 4]);
            }
            for px in bgra.chunks_exact_mut(4) {
                px[3] = 255;
            }
            Some((w as u32, h as u32, bgra))
        }
    }
}

fn worker(api: &'static ffi::Api, shared: Arc<(Mutex<State>, Condvar)>, results: impl Fn(Thumb) -> bool) {
    let Some(mpv) = Mpv::new(api) else {
        crate::app_log!("[thumbnails] mpv init failed");
        return;
    };
    let mut loaded: Option<String> = None;
    let mut width = 256;
    let hw_forced = std::env::var("MPVG_THUMB_HWDEC").is_ok();
    let mut hw = true;

    loop {
        let (path, request) = {
            let (lock, cvar) = &*shared;
            let mut st = lock.lock().unwrap();
            while !st.quit && st.path == loaded && st.request.is_none() {
                st = cvar.wait(st).unwrap();
            }
            if st.quit {
                return;
            }
            (st.path.clone(), st.request.take())
        };

        if path != loaded {
            loaded = path.clone();
            match &path {
                Some(p) => {
                    let _ = mpv.command(&["loadfile", p]);
                    if mpv.wait_for(&[MPV_EVENT_PLAYBACK_RESTART], Duration::from_secs(15)).is_none() {
                        crate::app_log!("[thumbnails] could not open {p}");
                    }
                }
                None => {
                    let _ = mpv.command(&["stop"]);
                }
            }
        }

        let Some(Request { id, time, width: w, hw: want_hw }) = request else { continue };
        if loaded.is_none() {
            continue;
        }
        if w != width {
            width = w;
            let _ = mpv.command(&["set", "vf", &format!("scale=w={w}:h=-2")]);
        }
        if want_hw != hw && !hw_forced {
            hw = want_hw;
            let _ = mpv.command(&["set", "hwdec", if hw { "auto-copy" } else { "no" }]);
        }
        let started = Instant::now();
        if !mpv.command(&["seek", &format!("{:.3}", time.max(0.0)), "absolute+keyframes"]) {
            continue;
        }
        if mpv.wait_for(&[MPV_EVENT_PLAYBACK_RESTART], Duration::from_secs(5)).is_none() {
            continue;
        }
        if let Some((width, height, bgra)) = mpv.grab() {
            if !results(Thumb { id, width, height, bgra, took: started.elapsed() }) {
                return; // UI gone
            }
        }
    }
}
