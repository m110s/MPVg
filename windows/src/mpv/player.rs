//! mpv player: the mpv core (commands, properties, events) and the video thread, which
//! owns mpv's render context and the surface it draws into. Same as gSubtitler's Windows
//! player; the commands and events are those of MPVg's GTK engine (mpv_wrapper.rs,
//! player_wrapper.rs — a port of Celluloid's mpv integration).
//!
//! Video path: mpv signals a new frame (update callback) → the video thread renders it
//! at the size of the video area (Direct3D 11 texture, OpenGL FBO or a CPU buffer, see
//! `Backend`) → read back as BGRA (what GPUI wants) → `VideoFrame` in `Shared::frame` →
//! `notify(Wake::Frame)` → the UI takes the frame and paints it as an image
//! (`surface.rs`). When the size changes while paused, the current frame is rendered again.
//!
//! Unlike the GTK version, rendering does not run on the UI thread, so synchronous
//! property reads cannot deadlock with the renderer; the values the UI reads all the
//! time (position, duration, pause, end of file) still come from observed properties.

use super::ffi::{self, *};
use super::gl_context::GlContext;
use crate::app_log;
use mpvg_core::config::Config;
use mpvg_core::tracks::{Chapter, Track};
use std::cell::Cell;
use std::ffi::{c_void, CStr, CString};
use std::ptr::null_mut;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

/// What woke the UI
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wake {
    /// A new frame is in `Player::take_frame()`
    Frame,
    /// mpv has events (`Player::drain_events()`)
    Events,
}

/// One rendered frame, BGRA, rows top to bottom
pub struct VideoFrame {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EndFileReason {
    Eof,
    Stop,
    Quit,
    Error,
    Other,
}

/// mpv events the UI reacts to (see "Playback Pipeline" in the GTK version)
#[derive(Clone, Debug, PartialEq)]
pub enum MpvEvent {
    StartFile,
    FileLoaded,
    /// `track-list` changed: rebuild the audio and subtitle menus
    TracksChanged,
    /// `chapter-list` changed: chapter marks on the seek bar
    ChaptersChanged,
    PlaybackRestart,
    EndFile { reason: EndFileReason, error: Option<String> },
}

/// Last values mpv reported for the observed properties (no call into mpv)
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Observed {
    pub time_pos: f64,
    pub duration: f64,
    pub paused: bool,
    pub eof_reached: bool,
    /// mpv has its video output open (its own window: something is drawn there)
    pub vo_configured: bool,
}

const OBSERVE_TRACK_LIST: u64 = 1;
const OBSERVE_TIME_POS: u64 = 2;
const OBSERVE_DURATION: u64 = 3;
const OBSERVE_PAUSE: u64 = 4;
const OBSERVE_EOF_REACHED: u64 = 5;
const OBSERVE_CHAPTER_LIST: u64 = 6;
const OBSERVE_VO_CONFIGURED: u64 = 7;

#[derive(Default)]
struct RenderState {
    /// Size of the video area in device pixels (0 = not laid out yet)
    target: (u32, u32),
    /// Size of the last rendered frame
    rendered: (u32, u32),
    /// mpv called the update callback
    update: bool,
    /// Render again even without a new frame (after load / stop: black)
    force: bool,
    quit: bool,
}

struct Shared {
    state: Mutex<RenderState>,
    cv: Condvar,
    frame: Mutex<Option<VideoFrame>>,
    notify: Box<dyn Fn(Wake) + Send + Sync>,
    /// Software renderer: hwdec must be a copy-back variant (set by the video thread)
    software: std::sync::atomic::AtomicBool,
}

/// mpv_handle is thread safe (client API); the pointer itself is just not Send
#[derive(Clone, Copy)]
struct Handle(*mut mpv_handle);
unsafe impl Send for Handle {}
unsafe impl Sync for Handle {}

pub struct Player {
    api: &'static ffi::Api,
    mpv: Handle,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
    observed: Cell<Observed>,
}

/// mpv options from the settings (the GTK version sets the same in `MpvWrapper::initialize`).
/// `wid`: window mpv draws into by itself; without it the frames come through the render API.
pub fn options(c: &Config, wid: Option<i64>) -> Vec<(&'static str, String)> {
    let yes_no = |b: bool| if b { "yes" } else { "no" }.to_string();
    let watch_later = mpvg_core::media::watch_later_dir();
    let _ = std::fs::create_dir_all(&watch_later);
    let mut o = vec![
        ("keep-open", "yes".into()),
        ("pause", "no".into()),
        ("hwdec", c.hwdec.clone()),
        // Render API: the frame goes through a readback, not a swap chain with vsync, so
        // "display-*" modes would time frames to swaps that are not real
        ("video-sync", "audio".into()),
        ("hr-seek", "yes".into()),
        ("load-stats-overlay", "yes".into()),
        ("watch-later-directory", watch_later.to_string_lossy().to_string()),
        ("save-position-on-quit", yes_no(c.save_position_on_quit)),
        ("resume-playback", yes_no(c.save_position_on_quit)),
        ("loop-file", if c.repeat_mode == "repeat" { "inf" } else { "no" }.into()),
        ("sub-font-size", c.sub_font_size.to_string()),
        ("sub-scale", format!("{:.2}", c.sub_scale as f64 / 100.0)),
        ("sub-font", c.sub_font.clone()),
        ("sub-shadow-offset", c.sub_shadow_offset.to_string()),
        ("sub-border-size", c.sub_border_size.to_string()),
        ("sub-codepage", c.sub_codepage.clone()),
        ("sub-margin-y", c.sub_margin_y.to_string()),
        ("sub-bold", yes_no(c.sub_bold)),
        ("sub-italic", yes_no(c.sub_italic)),
        ("sub-border-style", c.sub_border_style.clone()),
        ("scale", c.scale.clone()),
        ("deinterlace", yes_no(c.deinterlace)),
        // No mpv OSD / input of its own: the app draws its controls
        ("osd-level", "0".into()),
        ("input-default-bindings", "no".into()),
        ("input-vo-keyboard", "no".into()),
    ];
    match wid {
        // Direct3D 11 first in both; the next one is tried when an output cannot start
        Some(wid) => o.extend([
            ("wid", wid.to_string()),
            ("vo", "gpu-next,gpu,direct3d".into()),
            ("taskbar-progress", "no".into()),
        ]),
        None => o.extend([("vo", "libmpv".into()), ("video-timing-offset", "0".into())]),
    }
    if c.video_aspect != "-1" {
        o.push(("video-aspect-override", c.video_aspect.clone()));
    }
    o
}

impl Player {
    /// Starts mpv and, without a window for it (`wid`), the video thread. `notify` is called
    /// from mpv / video threads.
    pub fn new(config: &Config, wid: Option<i64>, notify: impl Fn(Wake) + Send + Sync + 'static) -> Result<Self, String> {
        let api = ffi::api()?;
        #[cfg(unix)]
        unsafe {
            // mpv refuses to start unless LC_NUMERIC is "C"
            libc::setlocale(libc::LC_NUMERIC, b"C\0".as_ptr() as *const _);
        }
        let mpv = unsafe { (api.mpv_create)() };
        if mpv.is_null() {
            return Err("mpv_create failed".into());
        }
        let set = |k: &str, v: &str| {
            let (k, v) = (CString::new(k).unwrap(), CString::new(v).unwrap_or_default());
            unsafe { (api.mpv_set_option_string)(mpv, k.as_ptr(), v.as_ptr()) }
        };
        for (k, v) in options(config, wid) {
            set(k, &v);
        }
        // Diagnostics: extra options, e.g. MPVG_MPV_OPTS="mute=yes;sub-margin-y=115"
        if let Ok(extra) = std::env::var("MPVG_MPV_OPTS") {
            for kv in extra.split(';').filter(|kv| !kv.is_empty()) {
                if let Some((k, v)) = kv.split_once('=') {
                    app_log!("[mpv] MPVG_MPV_OPTS {k}={v}");
                    set(k, v);
                }
            }
        }
        let rc = unsafe { (api.mpv_initialize)(mpv) };
        if rc < 0 {
            unsafe { (api.mpv_terminate_destroy)(mpv) };
            return Err(format!("mpv_initialize failed: {}", ffi::error_string(rc)));
        }

        let shared = Arc::new(Shared {
            state: Mutex::new(RenderState::default()),
            cv: Condvar::new(),
            frame: Mutex::new(None),
            notify: Box::new(notify),
            software: Default::default(),
        });
        unsafe {
            (api.mpv_set_wakeup_callback)(mpv, Some(wakeup_cb), Arc::as_ptr(&shared) as *mut c_void);
            for (id, name, format) in [
                (OBSERVE_TRACK_LIST, "track-list", MPV_FORMAT_NONE),
                (OBSERVE_CHAPTER_LIST, "chapter-list", MPV_FORMAT_NONE),
                (OBSERVE_TIME_POS, "time-pos", MPV_FORMAT_DOUBLE),
                (OBSERVE_DURATION, "duration", MPV_FORMAT_DOUBLE),
                (OBSERVE_PAUSE, "pause", MPV_FORMAT_FLAG),
                (OBSERVE_EOF_REACHED, "eof-reached", MPV_FORMAT_FLAG),
                (OBSERVE_VO_CONFIGURED, "vo-configured", MPV_FORMAT_FLAG),
            ] {
                let n = CString::new(name).unwrap();
                (api.mpv_observe_property)(mpv, id, n.as_ptr(), format);
            }
        }

        if wid.is_some() {
            app_log!("[mpv] Video output: own window");
            return Ok(Self {
                api,
                mpv: Handle(mpv),
                shared,
                thread: None,
                observed: Cell::new(Observed { paused: true, ..Default::default() }),
            });
        }

        // The video thread reports whether the render context came up
        let (init_tx, init_rx) = std::sync::mpsc::channel();
        let thread = {
            let shared = shared.clone();
            let handle = Handle(mpv);
            let hwdec = config.hwdec.clone();
            std::thread::Builder::new()
                .name("video".into())
                .spawn(move || video_thread(api, handle, shared, hwdec, init_tx))
                .map_err(|e| e.to_string())?
        };
        let mut player = Self {
            api,
            mpv: Handle(mpv),
            shared,
            thread: Some(thread),
            observed: Cell::new(Observed { paused: true, ..Default::default() }),
        };
        match init_rx.recv() {
            Ok(Ok(())) => Ok(player),
            Ok(Err(e)) => {
                player.shutdown();
                Err(e)
            }
            Err(_) => {
                player.shutdown();
                Err("The video thread stopped".into())
            }
        }
    }

    fn shutdown(&mut self) {
        {
            let mut st = self.shared.state.lock().unwrap();
            st.quit = true;
        }
        self.shared.cv.notify_all();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        if !self.mpv.0.is_null() {
            unsafe {
                (self.api.mpv_set_wakeup_callback)(self.mpv.0, None, null_mut());
                (self.api.mpv_terminate_destroy)(self.mpv.0);
            }
            self.mpv = Handle(null_mut());
        }
    }

    // ── Video area ───────────────────────────────────────────────────────────

    /// Size of the video area in device pixels; a new size renders the frame again
    pub fn set_target_size(&self, width: u32, height: u32) {
        let mut st = self.shared.state.lock().unwrap();
        if st.target != (width, height) {
            st.target = (width, height);
            drop(st);
            self.shared.cv.notify_all();
        }
    }

    /// Latest frame (each frame is handed out once)
    pub fn take_frame(&self) -> Option<VideoFrame> {
        self.shared.frame.lock().unwrap().take()
    }

    /// Render again without a new frame from mpv (after stop: a black frame)
    pub fn redraw(&self) {
        self.shared.state.lock().unwrap().force = true;
        self.shared.cv.notify_all();
    }

    // ── Commands and properties ──────────────────────────────────────────────

    pub fn command(&self, args: &[&str]) -> Result<(), String> {
        let cargs: Vec<CString> = args.iter().map(|a| CString::new(*a).unwrap_or_default()).collect();
        let mut ptrs: Vec<*const std::ffi::c_char> = cargs.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        let rc = unsafe { (self.api.mpv_command)(self.mpv.0, ptrs.as_mut_ptr()) };
        if rc < 0 {
            Err(format!("{}: {}", args.first().unwrap_or(&""), ffi::error_string(rc)))
        } else {
            Ok(())
        }
    }

    fn command_async(&self, args: &[&str]) {
        let cargs: Vec<CString> = args.iter().map(|a| CString::new(*a).unwrap_or_default()).collect();
        let mut ptrs: Vec<*const std::ffi::c_char> = cargs.iter().map(|c| c.as_ptr()).collect();
        ptrs.push(std::ptr::null());
        unsafe { (self.api.mpv_command_async)(self.mpv.0, 0, ptrs.as_mut_ptr()) };
    }

    pub fn set_property_string(&self, name: &str, value: &str) {
        let (n, v) = (CString::new(name).unwrap(), CString::new(value).unwrap_or_default());
        let rc = unsafe { (self.api.mpv_set_property_string)(self.mpv.0, n.as_ptr(), v.as_ptr()) };
        if rc < 0 {
            app_log!("[mpv] set {name}={value}: {}", ffi::error_string(rc));
        }
    }

    pub fn get_property_str(&self, name: &str) -> Option<String> {
        let n = CString::new(name).ok()?;
        unsafe {
            let p = (self.api.mpv_get_property_string)(self.mpv.0, n.as_ptr());
            if p.is_null() {
                return None;
            }
            let s = CStr::from_ptr(p).to_string_lossy().into_owned();
            (self.api.mpv_free)(p as *mut c_void);
            (!s.is_empty()).then_some(s)
        }
    }

    pub fn get_property_f64(&self, name: &str) -> Option<f64> {
        let n = CString::new(name).ok()?;
        let mut v = 0f64;
        let rc = unsafe {
            (self.api.mpv_get_property)(self.mpv.0, n.as_ptr(), MPV_FORMAT_DOUBLE, &mut v as *mut f64 as *mut c_void)
        };
        (rc >= 0 && v.is_finite()).then_some(v)
    }

    pub fn get_property_i64(&self, name: &str) -> Option<i64> {
        let n = CString::new(name).ok()?;
        let mut v = 0i64;
        let rc = unsafe {
            (self.api.mpv_get_property)(self.mpv.0, n.as_ptr(), MPV_FORMAT_INT64, &mut v as *mut i64 as *mut c_void)
        };
        (rc >= 0).then_some(v)
    }

    pub fn get_property_flag(&self, name: &str) -> Option<bool> {
        let n = CString::new(name).ok()?;
        let mut v: i32 = 0;
        let rc = unsafe {
            (self.api.mpv_get_property)(self.mpv.0, n.as_ptr(), MPV_FORMAT_FLAG, &mut v as *mut i32 as *mut c_void)
        };
        (rc >= 0).then_some(v != 0)
    }

    /// Port of Celluloid's load_file: unpause first (VAAPI crashed on paused → load in the
    /// GTK version), no END_FILE for the replaced file, `force-media-title` for DLNA titles
    pub fn load_file(&self, path: &str, title: Option<&str>) -> Result<(), String> {
        self.set_property_string("force-media-title", title.unwrap_or(""));
        self.set_property_string("pause", "no");
        unsafe { (self.api.mpv_request_event)(self.mpv.0, MPV_EVENT_END_FILE, 0) };
        let rc = self.command(&["loadfile", path, "replace"]);
        unsafe { (self.api.mpv_request_event)(self.mpv.0, MPV_EVENT_END_FILE, 1) };
        rc?;
        self.set_observed(|o| o.paused = false);
        self.redraw();
        Ok(())
    }

    /// Stop: the stopped video does not resume next time (watch-later deleted)
    pub fn stop(&self) {
        self.delete_watch_later_config();
        let _ = self.command(&["stop"]);
        self.set_observed(|o| *o = Observed { paused: true, vo_configured: o.vo_configured, ..Default::default() });
        self.redraw();
    }

    pub fn set_paused(&self, paused: bool) {
        self.set_property_string("pause", if paused { "yes" } else { "no" });
        self.set_observed(|o| o.paused = paused);
    }

    /// Seek to `time`: keyframe seeks while dragging (fast, mpv's osc does the same),
    /// exact on release
    pub fn seek_to(&self, time: f64, exact: bool) {
        let t = format!("{:.3}", time.max(0.0));
        self.command_async(&["seek", &t, if exact { "absolute+exact" } else { "absolute+keyframes" }]);
    }

    /// ±seconds from the current position
    pub fn seek_relative(&self, seconds: f64) {
        self.command_async(&["seek", &format!("{seconds:.3}"), "relative"]);
    }

    /// Next / previous chapter
    pub fn chapter_step(&self, delta: i32) {
        self.command_async(&["add", "chapter", &delta.to_string()]);
    }

    pub fn set_volume(&self, volume: f64) {
        self.set_property_string("volume", &format!("{:.0}", volume.clamp(0.0, 100.0)));
    }

    /// Hardware decoding from Preferences (the software renderer needs a copy-back variant)
    pub fn set_hwdec(&self, hwdec: &str) {
        let software = self.shared.software.load(std::sync::atomic::Ordering::Relaxed);
        if software && hwdec != "no" && !hwdec.ends_with("-copy") {
            self.set_property_string("hwdec", &format!("{hwdec}-copy"));
        } else {
            self.set_property_string("hwdec", hwdec);
        }
    }

    /// Frames that came too late: not shown by the output, skipped by the decoder
    pub fn dropped_frames(&self) -> i64 {
        ["frame-drop-count", "decoder-frame-drop-count"].iter().filter_map(|p| self.get_property_i64(p)).sum()
    }

    /// mpv's own set of cheap scaling and HDR settings, until the app is closed
    pub fn use_fast_profile(&self) {
        if let Err(e) = self.command(&["apply-profile", "fast"]) {
            app_log!("[mpv] {e}");
        }
    }

    pub fn toggle_stats(&self) {
        let _ = self.command(&["script-binding", "stats/display-stats-toggle"]);
    }

    pub fn set_save_position_on_quit(&self, value: bool) {
        let v = if value { "yes" } else { "no" };
        self.set_property_string("save-position-on-quit", v);
        self.set_property_string("resume-playback", v);
    }

    pub fn set_repeat_mode(&self, mode: &str) {
        self.set_property_string("loop-file", if mode == "repeat" { "inf" } else { "no" });
    }

    pub fn delete_watch_later_config(&self) {
        let _ = self.command(&["delete-watch-later-config"]);
    }

    /// On close (like Celluloid); keeps at most 1000 watch-later files
    pub fn write_watch_later_config(&self) {
        let _ = self.command(&["write-watch-later-config"]);
        mpvg_core::media::cleanup_watch_later_dir(1000);
    }

    // ── Tracks, chapters, sizes ──────────────────────────────────────────────

    fn tracks(&self, kind: &str) -> Vec<Track> {
        let count = self.get_property_i64("track-list/count").unwrap_or(0);
        let mut out = Vec::new();
        for i in 0..count {
            if self.get_property_str(&format!("track-list/{i}/type")).as_deref() != Some(kind) {
                continue;
            }
            let Some(id) = self.get_property_i64(&format!("track-list/{i}/id")) else { continue };
            let external_filename = if self.get_property_flag(&format!("track-list/{i}/external")).unwrap_or(false) {
                self.get_property_str(&format!("track-list/{i}/external-filename"))
                    .map(|f| mpvg_core::tracks::file_name_of(&f).to_string())
            } else {
                None
            };
            out.push(Track {
                id,
                title: self.get_property_str(&format!("track-list/{i}/title")),
                lang: self.get_property_str(&format!("track-list/{i}/lang")),
                selected: self.get_property_flag(&format!("track-list/{i}/selected")).unwrap_or(false),
                external_filename,
            });
        }
        out
    }

    pub fn audio_tracks(&self) -> Vec<Track> {
        self.tracks("audio")
    }

    pub fn subtitle_tracks(&self) -> Vec<Track> {
        self.tracks("sub")
    }

    pub fn set_audio_track(&self, id: i64) {
        self.set_property_string("aid", &id.to_string());
    }

    /// 0 = subtitles off
    pub fn set_subtitle_track(&self, id: i64) {
        self.set_property_string("sid", &if id == 0 { "no".to_string() } else { id.to_string() });
    }

    /// External subtitle file, selected right away (Load button, drag and drop)
    pub fn add_subtitle_file(&self, path: &str) -> Result<(), String> {
        self.command(&["sub-add", path, "select"])
    }

    pub fn chapters(&self) -> Vec<Chapter> {
        let count = self.get_property_i64("chapter-list/count").unwrap_or(0);
        (0..count)
            .filter_map(|i| {
                let time = self.get_property_f64(&format!("chapter-list/{i}/time"))?;
                Some(Chapter { time, title: self.get_property_str(&format!("chapter-list/{i}/title")) })
            })
            .collect()
    }

    /// Display size as shown on screen: aspect corrected (dwidth/dheight) and rotated.
    /// `video-out-params/rotate` (not video-params/rotate): vo=libmpv rotates in the renderer.
    pub fn display_size(&self) -> Option<(i64, i64)> {
        let w = self.get_property_i64("dwidth").filter(|v| *v > 0)?;
        let h = self.get_property_i64("dheight").filter(|v| *v > 0)?;
        let rotate = self.get_property_i64("video-out-params/rotate").unwrap_or(0);
        Some(if rotate.rem_euclid(180) == 90 { (h, w) } else { (w, h) })
    }

    /// Display size from container info: valid at FileLoaded and always the new file's
    /// (dwidth/dheight still belong to the previous file then)
    pub fn demux_display_size(&self) -> Option<(i64, i64)> {
        let w = self.get_property_i64("current-tracks/video/demux-w").filter(|v| *v > 0)? as f64;
        let h = self.get_property_i64("current-tracks/video/demux-h").filter(|v| *v > 0)? as f64;
        let par = self.get_property_f64("current-tracks/video/demux-par").filter(|p| *p > 0.0).unwrap_or(1.0);
        let (dw, dh) = if par >= 1.0 { ((w * par).round(), h) } else { (w, (h / par).round()) };
        let rotation = self.get_property_i64("current-tracks/video/demux-rotation").unwrap_or(0);
        Some(if rotation.rem_euclid(180) == 90 { (dh as i64, dw as i64) } else { (dw as i64, dh as i64) })
    }

    pub fn title(&self) -> Option<String> {
        mpvg_core::tracks::display_title(
            self.get_property_str("media-title").as_deref(),
            self.get_property_str("filename").as_deref(),
        )
    }

    // ── Events ───────────────────────────────────────────────────────────────

    pub fn observed(&self) -> Observed {
        self.observed.get()
    }

    fn set_observed(&self, f: impl FnOnce(&mut Observed)) {
        let mut o = self.observed.get();
        f(&mut o);
        self.observed.set(o);
    }

    /// Reads all queued mpv events; observed values are cached in `observed()`
    pub fn drain_events(&self) -> Vec<MpvEvent> {
        let mut events = Vec::new();
        loop {
            let ev = unsafe { (self.api.mpv_wait_event)(self.mpv.0, 0.0) };
            if ev.is_null() {
                break;
            }
            let ev = unsafe { &*ev };
            match ev.event_id {
                MPV_EVENT_NONE | MPV_EVENT_SHUTDOWN => break,
                MPV_EVENT_START_FILE => events.push(MpvEvent::StartFile),
                MPV_EVENT_FILE_LOADED => events.push(MpvEvent::FileLoaded),
                MPV_EVENT_PLAYBACK_RESTART => events.push(MpvEvent::PlaybackRestart),
                MPV_EVENT_PROPERTY_CHANGE => match ev.reply_userdata {
                    OBSERVE_TRACK_LIST => events.push(MpvEvent::TracksChanged),
                    OBSERVE_CHAPTER_LIST => events.push(MpvEvent::ChaptersChanged),
                    id => {
                        // Unavailable property (nothing loaded): format NONE, data null
                        let prop = ev.data as *const mpv_event_property;
                        let value = |format: i32| unsafe {
                            (!prop.is_null() && (*prop).format == format && !(*prop).data.is_null())
                                .then(|| (*prop).data)
                        };
                        let double = || value(MPV_FORMAT_DOUBLE).map(|d| unsafe { *(d as *const f64) });
                        let flag = || value(MPV_FORMAT_FLAG).map(|d| unsafe { *(d as *const i32) != 0 });
                        self.set_observed(|o| match id {
                            OBSERVE_TIME_POS => o.time_pos = double().unwrap_or(0.0),
                            OBSERVE_DURATION => o.duration = double().unwrap_or(0.0),
                            OBSERVE_PAUSE => o.paused = flag().unwrap_or(true),
                            OBSERVE_EOF_REACHED => o.eof_reached = flag().unwrap_or(false),
                            OBSERVE_VO_CONFIGURED => o.vo_configured = flag().unwrap_or(false),
                            _ => {}
                        });
                    }
                },
                MPV_EVENT_END_FILE => {
                    let data = ev.data as *const mpv_event_end_file;
                    if data.is_null() {
                        continue;
                    }
                    let (reason, code) = unsafe { ((*data).reason, (*data).error) };
                    let reason = match reason {
                        MPV_END_FILE_REASON_EOF => EndFileReason::Eof,
                        MPV_END_FILE_REASON_STOP => EndFileReason::Stop,
                        MPV_END_FILE_REASON_QUIT => EndFileReason::Quit,
                        MPV_END_FILE_REASON_ERROR => EndFileReason::Error,
                        _ => EndFileReason::Other,
                    };
                    let error = (reason == EndFileReason::Error && code < 0).then(|| ffi::error_string(code));
                    events.push(MpvEvent::EndFile { reason, error });
                }
                _ => {}
            }
        }
        events
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.shutdown();
    }
}

unsafe extern "C" fn wakeup_cb(ctx: *mut c_void) {
    if let Some(shared) = (ctx as *const Shared).as_ref() {
        (shared.notify)(Wake::Events);
    }
}

unsafe extern "C" fn update_cb(ctx: *mut c_void) {
    if let Some(shared) = (ctx as *const Shared).as_ref() {
        shared.state.lock().unwrap().update = true;
        shared.cv.notify_all();
    }
}

/// FBO with a color renderbuffer, recreated when the size changes
struct Target {
    fbo: u32,
    rbo: u32,
    size: (u32, u32),
}

impl Target {
    unsafe fn ensure(&mut self, w: u32, h: u32) {
        if self.size == (w, h) && self.fbo != 0 {
            return;
        }
        self.free();
        gl::GenFramebuffers(1, &mut self.fbo);
        gl::GenRenderbuffers(1, &mut self.rbo);
        gl::BindRenderbuffer(gl::RENDERBUFFER, self.rbo);
        gl::RenderbufferStorage(gl::RENDERBUFFER, gl::RGBA8, w as i32, h as i32);
        gl::BindFramebuffer(gl::FRAMEBUFFER, self.fbo);
        gl::FramebufferRenderbuffer(gl::FRAMEBUFFER, gl::COLOR_ATTACHMENT0, gl::RENDERBUFFER, self.rbo);
        gl::BindFramebuffer(gl::FRAMEBUFFER, 0);
        self.size = (w, h);
    }

    unsafe fn free(&mut self) {
        if self.fbo != 0 {
            gl::DeleteFramebuffers(1, &self.fbo);
            gl::DeleteRenderbuffers(1, &self.rbo);
            self.fbo = 0;
            self.rbo = 0;
        }
    }
}

/// Where mpv renders. Tried in this order (`MPVG_VIDEO_BACKEND=d3d11|opengl|sw` forces one):
///   - Direct3D 11 (Windows): GPU or WARP, works wherever GPUI works
///   - OpenGL: Windows WGL / Linux EGL; needs OpenGL ≥ 2.1, which virtual machines and
///     Remote Desktop often lack (only Microsoft's GDI OpenGL 1.1 → "not supported")
///   - Software: always works, but scaling and colour conversion run on the CPU
enum Backend {
    #[cfg(windows)]
    D3d11(Box<super::d3d11::D3d11>),
    // The context must outlive the render context (freed first, in `video_thread`)
    OpenGl { _ctx: Box<GlContext>, target: Target },
    Software { buffer: Vec<u8> },
}

impl Backend {
    fn name(&self) -> &'static str {
        match self {
            #[cfg(windows)]
            Backend::D3d11(_) => "Direct3D 11",
            Backend::OpenGl { .. } => "OpenGL",
            Backend::Software { .. } => "software",
        }
    }

    /// Renders the current frame at w × h into `bgra` (rows top to bottom)
    unsafe fn render(&mut self, api: &ffi::Api, rctx: *mut mpv_render_context, w: u32, h: u32, bgra: &mut [u8]) -> Result<(), String> {
        match self {
            #[cfg(windows)]
            Backend::D3d11(d3d) => {
                let tex = d3d.target(w, h)?;
                let mut fbo = mpv_d3d11_fbo { tex };
                let mut rp = [
                    mpv_render_param { type_: MPV_RENDER_PARAM_D3D11_FBO, data: &mut fbo as *mut _ as *mut c_void },
                    mpv_render_param { type_: MPV_RENDER_PARAM_INVALID, data: null_mut() },
                ];
                let rc = (api.mpv_render_context_render)(rctx, rp.as_mut_ptr());
                if rc < 0 {
                    return Err(format!("render: {}", ffi::error_string(rc)));
                }
                d3d.read(bgra)
            }
            Backend::OpenGl { target, .. } => {
                target.ensure(w, h);
                let mut fbo = mpv_opengl_fbo { fbo: target.fbo as i32, w: w as i32, h: h as i32, internal_format: gl::RGBA8 as i32 };
                // No flip: mpv draws in GL orientation (bottom row first in memory), and
                // glReadPixels also starts at the bottom row → rows come out top to bottom
                let mut flip: i32 = 0;
                let mut rp = [
                    mpv_render_param { type_: MPV_RENDER_PARAM_OPENGL_FBO, data: &mut fbo as *mut _ as *mut c_void },
                    mpv_render_param { type_: MPV_RENDER_PARAM_FLIP_Y, data: &mut flip as *mut _ as *mut c_void },
                    mpv_render_param { type_: MPV_RENDER_PARAM_INVALID, data: null_mut() },
                ];
                (api.mpv_render_context_render)(rctx, rp.as_mut_ptr());
                gl::BindFramebuffer(gl::READ_FRAMEBUFFER, target.fbo);
                gl::PixelStorei(gl::PACK_ALIGNMENT, 4);
                gl::ReadPixels(0, 0, w as i32, h as i32, gl::BGRA, gl::UNSIGNED_BYTE, bgra.as_mut_ptr() as *mut c_void);
                gl::BindFramebuffer(gl::READ_FRAMEBUFFER, 0);
                Ok(())
            }
            Backend::Software { buffer } => {
                // mpv wants pointer and stride aligned to 64 bytes for its fast paths
                let row = w as usize * 4;
                let stride = row.div_ceil(64) * 64;
                let need = stride * h as usize + 64;
                if buffer.len() < need {
                    buffer.resize(need, 0);
                }
                let offset = buffer.as_ptr().align_offset(64);
                let ptr = buffer.as_mut_ptr().add(offset);
                let mut size: [i32; 2] = [w as i32, h as i32];
                let format = c"bgr0";
                let mut stride_param: usize = stride;
                let mut rp = [
                    mpv_render_param { type_: MPV_RENDER_PARAM_SW_SIZE, data: size.as_mut_ptr() as *mut c_void },
                    mpv_render_param { type_: MPV_RENDER_PARAM_SW_FORMAT, data: format.as_ptr() as *mut c_void },
                    mpv_render_param { type_: MPV_RENDER_PARAM_SW_STRIDE, data: &mut stride_param as *mut _ as *mut c_void },
                    mpv_render_param { type_: MPV_RENDER_PARAM_SW_POINTER, data: ptr as *mut c_void },
                    mpv_render_param { type_: MPV_RENDER_PARAM_INVALID, data: null_mut() },
                ];
                let rc = (api.mpv_render_context_render)(rctx, rp.as_mut_ptr());
                if rc < 0 {
                    return Err(format!("render: {}", ffi::error_string(rc)));
                }
                for y in 0..h as usize {
                    std::ptr::copy_nonoverlapping(ptr.add(y * stride), bgra.as_mut_ptr().add(y * row), row);
                }
                Ok(())
            }
        }
    }

    unsafe fn free(&mut self) {
        if let Backend::OpenGl { target, .. } = self {
            target.free();
        }
    }
}

fn create_render_context(
    api: &'static ffi::Api,
    mpv: Handle,
    kind: &str,
    hwdec: &str,
) -> Result<(Backend, *mut mpv_render_context), String> {
    let mut rctx: *mut mpv_render_context = null_mut();
    match kind {
        #[cfg(windows)]
        "d3d11" => {
            let d3d = Box::new(super::d3d11::D3d11::new()?);
            app_log!("[mpv] Direct3D 11 device: {}", d3d.adapter);
            let mut init = mpv_d3d11_init_params { device: d3d.device_ptr() };
            let mut params = [
                mpv_render_param { type_: MPV_RENDER_PARAM_API_TYPE, data: c"d3d11".as_ptr() as *mut c_void },
                mpv_render_param { type_: MPV_RENDER_PARAM_D3D11_INIT_PARAMS, data: &mut init as *mut _ as *mut c_void },
                mpv_render_param { type_: MPV_RENDER_PARAM_INVALID, data: null_mut() },
            ];
            let rc = unsafe { (api.mpv_render_context_create)(&mut rctx, mpv.0, params.as_mut_ptr()) };
            if rc < 0 {
                return Err(format!("mpv_render_context_create: {}", ffi::error_string(rc)));
            }
            Ok((Backend::D3d11(d3d), rctx))
        }
        "opengl" => {
            let ctx = Box::new(GlContext::new()?);
            gl::load_with(|name| ctx.proc_address(name));
            unsafe {
                let s = |e| {
                    let p = gl::GetString(e);
                    if p.is_null() { String::from("?") } else { CStr::from_ptr(p as *const _).to_string_lossy().into_owned() }
                };
                app_log!("[mpv] OpenGL {} · {} · {}", s(gl::VERSION), s(gl::RENDERER), s(gl::VENDOR));
            }
            let mut init = mpv_opengl_init_params {
                get_proc_address: Some(GlContext::mpv_get_proc_address),
                get_proc_address_ctx: &*ctx as *const GlContext as *mut c_void,
            };
            let mut params = [
                mpv_render_param { type_: MPV_RENDER_PARAM_API_TYPE, data: c"opengl".as_ptr() as *mut c_void },
                mpv_render_param { type_: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS, data: &mut init as *mut _ as *mut c_void },
                mpv_render_param { type_: MPV_RENDER_PARAM_INVALID, data: null_mut() },
            ];
            let rc = unsafe { (api.mpv_render_context_create)(&mut rctx, mpv.0, params.as_mut_ptr()) };
            if rc < 0 {
                return Err(format!("mpv_render_context_create: {}", ffi::error_string(rc)));
            }
            Ok((Backend::OpenGl { _ctx: ctx, target: Target { fbo: 0, rbo: 0, size: (0, 0) } }, rctx))
        }
        "sw" => {
            let mut params = [
                mpv_render_param { type_: MPV_RENDER_PARAM_API_TYPE, data: c"sw".as_ptr() as *mut c_void },
                mpv_render_param { type_: MPV_RENDER_PARAM_INVALID, data: null_mut() },
            ];
            let rc = unsafe { (api.mpv_render_context_create)(&mut rctx, mpv.0, params.as_mut_ptr()) };
            if rc < 0 {
                return Err(format!("mpv_render_context_create: {}", ffi::error_string(rc)));
            }
            // No GPU surface to hand hardware frames to: only copy-back decoding can work
            if hwdec != "no" && !hwdec.ends_with("-copy") {
                let copy = CString::new(format!("{hwdec}-copy")).unwrap();
                unsafe { (api.mpv_set_property_string)(mpv.0, c"hwdec".as_ptr(), copy.as_ptr()) };
            }
            Ok((Backend::Software { buffer: Vec::new() }, rctx))
        }
        other => Err(format!("unknown video backend {other:?}")),
    }
}

fn video_thread(
    api: &'static ffi::Api,
    mpv: Handle,
    shared: Arc<Shared>,
    hwdec: String,
    init_tx: std::sync::mpsc::Sender<Result<(), String>>,
) {
    let order: Vec<String> = match std::env::var("MPVG_VIDEO_BACKEND") {
        Ok(v) if !v.is_empty() => vec![v],
        _ if cfg!(windows) => vec!["d3d11".into(), "opengl".into(), "sw".into()],
        _ => vec!["opengl".into(), "sw".into()],
    };
    let mut errors = Vec::new();
    let mut chosen = None;
    for kind in &order {
        match create_render_context(api, mpv, kind, &hwdec) {
            Ok(ok) => {
                chosen = Some(ok);
                break;
            }
            Err(e) => {
                app_log!("[mpv] {kind} video output not available: {e}");
                errors.push(format!("{kind}: {e}"));
            }
        }
    }
    let Some((mut backend, rctx)) = chosen else {
        let _ = init_tx.send(Err(errors.join("\n")));
        return;
    };
    app_log!("[mpv] Video output: {}", backend.name());
    shared
        .software
        .store(matches!(backend, Backend::Software { .. }), std::sync::atomic::Ordering::Relaxed);
    unsafe {
        (api.mpv_render_context_set_update_callback)(rctx, Some(update_cb), Arc::as_ptr(&shared) as *mut c_void);
    }
    let _ = init_tx.send(Ok(()));

    let mut logged_error = false;
    loop {
        let (size, force) = {
            let mut st = shared.state.lock().unwrap();
            while !st.quit && !st.update && !st.force && (st.target == st.rendered || st.target.0 == 0) {
                st = shared.cv.wait(st).unwrap();
            }
            if st.quit {
                break;
            }
            let force = st.force || st.target != st.rendered;
            st.update = false;
            st.force = false;
            (st.target, force)
        };
        let flags = unsafe { (api.mpv_render_context_update)(rctx) };
        if flags & MPV_RENDER_UPDATE_FRAME == 0 && !force {
            continue;
        }
        let (w, h) = size;
        if w == 0 || h == 0 {
            continue;
        }
        let mut bgra = vec![0u8; w as usize * h as usize * 4];
        let result = unsafe { backend.render(api, rctx, w, h, &mut bgra) };
        unsafe { (api.mpv_render_context_report_swap)(rctx) };
        shared.state.lock().unwrap().rendered = size;
        if let Err(e) = result {
            if !logged_error {
                app_log!("[mpv] {} frame: {e}", backend.name());
                logged_error = true;
            }
            continue;
        }
        // Opaque: the GPU renderer blends, and mpv leaves alpha undefined
        for px in bgra.chunks_exact_mut(4) {
            px[3] = 255;
        }
        *shared.frame.lock().unwrap() = Some(VideoFrame { width: w, height: h, bgra });
        (shared.notify)(Wake::Frame);
    }

    unsafe {
        backend.free();
        (api.mpv_render_context_free)(rctx);
    }
    drop(backend);
}
