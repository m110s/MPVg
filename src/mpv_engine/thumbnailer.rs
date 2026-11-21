// Seekbar hover thumbnails from a second, invisible mpv instance (same idea as mpv's thumbfast).
//
// The worker thread keeps the file open, so each thumbnail is just a keyframe seek + one decoded
// frame (measured on 4K HEVC HDR: ~45–60ms with hwdec=auto-copy) instead of starting
// ffmpegthumbnailer per thumbnail (~170ms+, reopens the file every time, washed-out HDR colors).
// mpv's screenshot conversion tone-maps HDR → thumbnails look like the video.
//
// Requests are "latest wins": while one thumbnail is being made, newer requests replace each
// other, so the preview always catches up with the pointer instead of working through a queue.
//
// Decoder per request (measured, 4K HEVC HDR):
// - hovering: hwdec=auto-copy — 16 thumbnails/s (software: 9/s)
// - while the main video is being dragged: software — the main player decodes on the same GPU
//   (VAAPI); hardware thumbnails cost the main seek ~16% of its frames, software ones nothing
//   (CPU has room). Switching hwdec at runtime only reinitializes the decoder.

use libmpv_sys::*;
use std::ffi::{CStr, CString};
use std::ptr;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// A decoded thumbnail, `bgr0` pixels (= GDK B8g8r8x8).
pub struct Thumb {
    /// Request id it answers (the UI ignores answers to outdated requests if it wants to)
    pub id: u64,
    pub width: i32,
    pub height: i32,
    pub stride: usize,
    pub data: Vec<u8>,
    /// Time the worker spent on it (seek + decode + grab) — slow sources (NAS) take longer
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
    /// File the UI wants thumbnails of (None = unload)
    path: Option<String>,
    /// Latest request
    request: Option<Request>,
    quit: bool,
}

pub struct Thumbnailer {
    shared: Arc<(Mutex<State>, Condvar)>,
    next_id: u64,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Thumbnailer {
    /// Starts the worker thread. Finished thumbnails are sent to `results`.
    pub fn new(results: async_channel::Sender<Thumb>) -> Self {
        // mpv_create() refuses to work unless LC_NUMERIC is "C" (GTK sets the user's locale).
        // The main mpv sets it too, but only at GLArea realize — later than this. setlocale is
        // process-global and not thread-safe: do it here on the main thread, before the worker.
        unsafe {
            let c = CString::new("C").unwrap();
            libc::setlocale(libc::LC_NUMERIC, c.as_ptr());
        }
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let thread = {
            let shared = shared.clone();
            std::thread::Builder::new()
                .name("mpvg-thumbnailer".into())
                .spawn(move || worker(shared, results))
                .ok()
        };
        Self { shared, next_id: 0, thread }
    }

    /// File to take thumbnails from (None = close the file, e.g. playback stopped).
    pub fn set_file(&self, path: Option<String>) {
        let (lock, cvar) = &*self.shared;
        let mut st = lock.lock().unwrap();
        if st.path != path {
            st.path = path;
            st.request = None;
            cvar.notify_one();
        }
    }

    /// Ask for a thumbnail at `time` seconds, `width` pixels wide. Replaces an unanswered request.
    /// `hw`: hardware decoding (faster) — pass false while the main video is busy seeking.
    /// Returns the request id.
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
        // Tell the worker to quit, but don't join: it may be waiting up to 15s for a file on a
        // slow share to open, which would delay closing the app. It exits after its current job.
        let (lock, cvar) = &*self.shared;
        lock.lock().unwrap().quit = true;
        cvar.notify_one();
        drop(self.thread.take());
    }
}

struct Mpv(*mut mpv_handle);

impl Drop for Mpv {
    fn drop(&mut self) {
        unsafe { mpv_terminate_destroy(self.0) };
    }
}

impl Mpv {
    fn new() -> Option<Self> {
        unsafe {
            let ctx = mpv_create();
            if ctx.is_null() {
                return None;
            }
            let mpv = Mpv(ctx);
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
                // Keyframe seeks only: fast, a thumbnail doesn't need the exact frame
                ("hr-seek", "no"),
                // HW decode + copy back to RAM (the scale filter needs it), ~2x faster than
                // software for 4K HEVC; falls back to software decoding automatically
                ("hwdec", "auto-copy"),
                ("vd-lavc-skiploopfilter", "all"),
                ("vd-lavc-fast", "yes"),
                ("sws-scaler", "fast-bilinear"),
                ("vf", "scale=w=256:h=-2"),
                // Small demuxer buffers: we only ever need one frame
                ("demuxer-max-bytes", "8MiB"),
                ("demuxer-readahead-secs", "0"),
            ] {
                mpv.set_option(k, v);
            }
            // Diagnostics: MPVG_THUMB_HWDEC=no|auto-copy|... overrides the decoder choice
            if let Ok(hw) = std::env::var("MPVG_THUMB_HWDEC") {
                mpv.set_option("hwdec", &hw);
            }
            if mpv_initialize(ctx) < 0 {
                return None;
            }
            Some(mpv)
        }
    }

    fn set_option(&self, k: &str, v: &str) {
        let (k, v) = (CString::new(k).unwrap(), CString::new(v).unwrap());
        unsafe { mpv_set_option_string(self.0, k.as_ptr(), v.as_ptr()) };
    }

    fn command(&self, args: &[&str]) -> bool {
        let owned: Vec<CString> = args.iter().map(|a| CString::new(*a).unwrap()).collect();
        let mut ptrs: Vec<*const i8> = owned.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(ptr::null());
        unsafe { mpv_command(self.0, ptrs.as_mut_ptr()) >= 0 }
    }

    /// Wait for one of `wanted` events. Returns the event id, or None on timeout / error end.
    fn wait_for(&self, wanted: &[u32], timeout: Duration) -> Option<u32> {
        let deadline = Instant::now() + timeout;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            let ev = unsafe { &*mpv_wait_event(self.0, left.as_secs_f64()) };
            let id = ev.event_id;
            if wanted.contains(&id) {
                return Some(id);
            }
            if id == mpv_event_id_MPV_EVENT_END_FILE || id == mpv_event_id_MPV_EVENT_SHUTDOWN {
                return None;
            }
        }
    }

    /// `screenshot-raw video`: the current frame after the video filters (scaled), as bgr0
    fn grab(&self) -> Option<(i32, i32, usize, Vec<u8>)> {
        let cmd = [CString::new("screenshot-raw").unwrap(), CString::new("video").unwrap()];
        let mut args: Vec<*const i8> = cmd.iter().map(|c| c.as_ptr()).collect();
        args.push(ptr::null());
        unsafe {
            let mut node: mpv_node = std::mem::zeroed();
            if mpv_command_ret(self.0, args.as_mut_ptr(), &mut node) < 0 {
                return None;
            }
            let mut out = (0i32, 0i32, 0usize, None::<Vec<u8>>, false);
            if node.format == mpv_format_MPV_FORMAT_NODE_MAP && !node.u.list.is_null() {
                let list = &*node.u.list;
                for i in 0..list.num as usize {
                    let key = CStr::from_ptr(*list.keys.add(i)).to_bytes();
                    let val = &*list.values.add(i);
                    match key {
                        b"w" if val.format == mpv_format_MPV_FORMAT_INT64 => out.0 = val.u.int64 as i32,
                        b"h" if val.format == mpv_format_MPV_FORMAT_INT64 => out.1 = val.u.int64 as i32,
                        b"stride" if val.format == mpv_format_MPV_FORMAT_INT64 => out.2 = val.u.int64 as usize,
                        b"format" if val.format == mpv_format_MPV_FORMAT_STRING => {
                            out.4 = CStr::from_ptr(val.u.string).to_bytes() == b"bgr0";
                        }
                        b"data" if val.format == mpv_format_MPV_FORMAT_BYTE_ARRAY && !val.u.ba.is_null() => {
                            let ba = &*val.u.ba;
                            out.3 = Some(std::slice::from_raw_parts(ba.data as *const u8, ba.size as usize).to_vec());
                        }
                        _ => {}
                    }
                }
            }
            mpv_free_node_contents(&mut node);
            let (w, h, stride, data, bgr0) = out;
            let data = data?;
            if !bgr0 || w <= 0 || h <= 0 || stride < w as usize * 4 || data.len() < stride * h as usize {
                return None;
            }
            Some((w, h, stride, data))
        }
    }
}

fn worker(shared: Arc<(Mutex<State>, Condvar)>, results: async_channel::Sender<Thumb>) {
    let Some(mpv) = Mpv::new() else {
        eprintln!("Thumbnailer: mpv init failed");
        return;
    };
    const RESTART: u32 = mpv_event_id_MPV_EVENT_PLAYBACK_RESTART;
    let mut loaded: Option<String> = None; // file currently open in our mpv
    let mut width = 256;
    let hw_forced = std::env::var("MPVG_THUMB_HWDEC").is_ok();
    let mut hw = true;

    loop {
        // Wait for work: a new file to open/close, or a thumbnail request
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
                    // Paused load still decodes the first frame → PLAYBACK_RESTART
                    if mpv.wait_for(&[RESTART], Duration::from_secs(15)).is_none() {
                        eprintln!("Thumbnailer: could not open {}", p);
                        // Keep `loaded` so we don't retry forever; requests just fail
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
            let vf = format!("scale=w={}:h=-2", w);
            let _ = mpv.command(&["set", "vf", &vf]);
        }
        if want_hw != hw && !hw_forced {
            hw = want_hw;
            let _ = mpv.command(&["set", "hwdec", if hw { "auto-copy" } else { "no" }]);
        }
        let started = Instant::now();
        let t = format!("{:.3}", time.max(0.0));
        if !mpv.command(&["seek", &t, "absolute+keyframes"]) {
            continue;
        }
        if mpv.wait_for(&[RESTART], Duration::from_secs(5)).is_none() {
            continue;
        }
        if let Some((width, height, stride, data)) = mpv.grab() {
            let took = started.elapsed();
            if results.send_blocking(Thumb { id, width, height, stride, data, took }).is_err() {
                return; // UI gone
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Thumbnails come from the requested position, the latest request wins, and the
    /// worker survives file changes.
    #[test]
    fn thumbnails_follow_requests() {
        let dir = std::env::temp_dir().join(format!("mpvg-thumb-tests-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("t.mkv");
        // Solid colors per 2s segment (red, green, blue), keyframe every 1s
        let ok = std::process::Command::new("ffmpeg")
            .args(["-v", "error", "-y",
                   "-f", "lavfi", "-i", "color=red:size=640x360:rate=25:duration=2",
                   "-f", "lavfi", "-i", "color=green:size=640x360:rate=25:duration=2",
                   "-f", "lavfi", "-i", "color=blue:size=640x360:rate=25:duration=2",
                   "-filter_complex", "[0][1][2]concat=n=3:v=1",
                   "-c:v", "libx264", "-preset", "ultrafast", "-g", "25"])
            .arg(&file)
            .status().map(|s| s.success()).unwrap_or(false);
        if !ok {
            eprintln!("ffmpeg not available - skipping thumbnailer test");
            return;
        }
        let (tx, rx) = async_channel::unbounded();
        let mut th = Thumbnailer::new(tx);
        th.set_file(Some(file.to_string_lossy().into_owned()));

        let get = |rx: &async_channel::Receiver<Thumb>, want: u64| -> Thumb {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                assert!(Instant::now() < deadline, "no thumbnail for request {}", want);
                match rx.try_recv() {
                    Ok(t) if t.id == want => return t,
                    Ok(_) => {}
                    Err(_) => std::thread::sleep(Duration::from_millis(10)),
                }
            }
        };
        // Dominant channel of the center pixel (bgr0)
        let color = |t: &Thumb| -> &'static str {
            let o = (t.height as usize / 2) * t.stride + (t.width as usize / 2) * 4;
            let (b, g, r) = (t.data[o], t.data[o + 1], t.data[o + 2]);
            if r > g && r > b { "red" } else if g > b { "green" } else { "blue" }
        };

        let id = th.request(3.0, 256, true);
        let t = get(&rx, id);
        assert_eq!(t.width, 256);
        assert_eq!(color(&t), "green");

        // Burst of requests: only the last one must be answered eventually
        for s in [0.5, 1.0, 1.5, 2.5, 3.5] {
            th.request(s, 256, s > 2.0);
        }
        let id = th.request(5.0, 160, false);
        let t = get(&rx, id);
        assert_eq!(color(&t), "blue");
        assert_eq!(t.width, 160);

        let id = th.request(0.5, 256, true);
        assert_eq!(color(&get(&rx, id)), "red");

        th.set_file(None);
        drop(th);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
