// mpv integration: libmpv render API (OpenGL), options, file loading, events.
//
// The render context setup, frame rendering and file loading are a port of Celluloid's
// celluloid-mpv.c / celluloid-model.c (https://github.com/celluloid-player/celluloid,
// GPL-3.0-or-later, © the Celluloid developers). drain_events() follows EcoTubeHQ Player's
// process_mpv_events() (https://github.com/ecotubehq/player, GPL-3.0).
use libmpv_sys::*;
use std::ptr;
use std::ffi::{CString, c_void, c_char};
use gl;
use gtk::gdk;
use gtk::prelude::*;
use gtk::glib;

/// Events reported by mpv that the UI reacts to (instead of guessing with fixed delays).
#[derive(Debug, Clone, PartialEq)]
pub enum MpvEvent {
    /// A new file started loading (`loadfile` accepted).
    StartFile,
    /// File opened and demuxed: duration, metadata, media-title, track-list are valid now.
    FileLoaded,
    /// `track-list` changed (file loaded, external subtitle added, track added/removed).
    TracksChanged,
    /// Playback (re)started after loading or seeking (MPV_EVENT_PLAYBACK_RESTART).
    /// The first one after FileLoaded is the earliest point where `dwidth`/`dheight` are
    /// guaranteed to be the NEW file's. At FileLoaded (and even at the first VIDEO_RECONFIG)
    /// they are still the previous file's — measured, see engine tests.
    PlaybackRestart,
    /// Playback of a file ended. `error` is set when the file could not be played.
    EndFile { reason: EndFileReason, error: Option<String> },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EndFileReason {
    Eof,
    Stop,
    Quit,
    Error,
    Redirect,
    Unknown,
}

// Reply IDs for mpv_observe_property
const OBSERVE_TRACK_LIST: u64 = 1;
const OBSERVE_TIME_POS: u64 = 2;
const OBSERVE_DURATION: u64 = 3;
const OBSERVE_PAUSE: u64 = 4;
const OBSERVE_EOF_REACHED: u64 = 5;

/// Property values mpv pushes to us (MPV_EVENT_PROPERTY_CHANGE), updated in drain_events().
/// The UI reads these instead of calling mpv_get_property on the GTK main thread:
/// the main thread is also the render thread, and a synchronous get_property while mpv is
/// seeking deadlocks until vo_libmpv's 200ms "render not called" timeout — each call cost
/// 200ms during seekbar scrubbing (measured: UI timer blocked 400–800ms, 0.3 frames/s).
#[derive(Debug, Clone, Copy, Default)]
pub struct ObservedState {
    pub time_pos: f64,
    pub duration: f64,
    pub paused: bool,
    pub eof_reached: bool,
}

pub struct MpvWrapper {
    mpv_ctx: *mut mpv_handle,
    render_ctx: *mut mpv_render_context,
    update_callback: Option<Box<dyn Fn()>>,
    save_position_on_quit: bool,
    observed: std::cell::Cell<ObservedState>,
}

impl MpvWrapper {
    pub fn new() -> Result<Self, String> {
        Ok(Self {
            mpv_ctx: ptr::null_mut(),
            render_ctx: ptr::null_mut(),
            update_callback: None,
            save_position_on_quit: true,
            observed: std::cell::Cell::new(ObservedState { paused: true, ..Default::default() }),
        })
    }

    /// MPV update callback - called when mpv has a new frame ready
    unsafe extern "C" fn update_callback_c(ctx: *mut c_void) {
        if ctx.is_null() {
            return;
        }
        let callback = &*(ctx as *const Box<dyn Fn()>);
        callback();
    }

    /// Set the callback for when mpv wants to redraw
    pub fn set_update_callback<F: Fn() + 'static>(&mut self, callback: F) {
        self.update_callback = Some(Box::new(callback));
    }

    /// Port of get_proc_address from celluloid-mpv.c
    unsafe extern "C" fn get_proc_address(_ctx: *mut c_void, name: *const c_char) -> *mut c_void {
        // Try EGL first (Wayland)
        let egl_lib = libc::dlopen(b"libEGL.so.1\0".as_ptr() as *const i8, libc::RTLD_LAZY | libc::RTLD_NOLOAD);
        if !egl_lib.is_null() {
            let egl_get_proc = libc::dlsym(egl_lib, b"eglGetProcAddress\0".as_ptr() as *const i8);
            if !egl_get_proc.is_null() {
                let func: unsafe extern "C" fn(*const c_char) -> *mut c_void = std::mem::transmute(egl_get_proc);
                let addr = func(name);
                libc::dlclose(egl_lib);
                if !addr.is_null() {
                    return addr;
                }
            } else {
                libc::dlclose(egl_lib);
            }
        }

        // Fallback to dlsym
        libc::dlsym(libc::RTLD_DEFAULT, name)
    }

    /// Port of get_wl_display from celluloid-mpv.c
    unsafe fn get_wl_display() -> *mut c_void {
        let display = gdk::Display::default();
        if let Some(display) = display {
            // Check if Wayland
            let type_name = glib::types::Type::name(display.type_());
            if type_name == "GdkWaylandDisplay" {
                let lib = libc::dlopen(b"libgtk-4.so.1\0".as_ptr() as *const i8, libc::RTLD_LAZY | libc::RTLD_NOLOAD);
                if !lib.is_null() {
                    let sym = libc::dlsym(lib, b"gdk_wayland_display_get_wl_display\0".as_ptr() as *const i8);
                    if !sym.is_null() {
                        let func: unsafe extern "C" fn(*mut c_void) -> *mut c_void = std::mem::transmute(sym);
                        // Get raw GObject pointer (NOT Rust wrapper address)
                        let gdk_ptr = display.as_ptr() as *mut c_void;
                        let result = func(gdk_ptr);
                        libc::dlclose(lib);
                        return result;
                    }
                    libc::dlclose(lib);
                }
            }
        }
        ptr::null_mut()
    }

    /// Port of get_x11_display from celluloid-mpv.c
    unsafe fn get_x11_display() -> *mut c_void {
        let display = gdk::Display::default();
        if let Some(display) = display {
            // Check if X11
            let type_name = glib::types::Type::name(display.type_());
            if type_name == "GdkX11Display" {
                let lib = libc::dlopen(b"libgtk-4.so.1\0".as_ptr() as *const i8, libc::RTLD_LAZY | libc::RTLD_NOLOAD);
                if !lib.is_null() {
                    let sym = libc::dlsym(lib, b"gdk_x11_display_get_xdisplay\0".as_ptr() as *const i8);
                    if !sym.is_null() {
                        let func: unsafe extern "C" fn(*mut c_void) -> *mut c_void = std::mem::transmute(sym);
                        // Get raw GObject pointer (NOT Rust wrapper address)
                        let gdk_ptr = display.as_ptr() as *mut c_void;
                        let result = func(gdk_ptr);
                        libc::dlclose(lib);
                        return result;
                    }
                    libc::dlclose(lib);
                }
            }
        }
        ptr::null_mut()
    }

    /// Port of celluloid_mpv_init from celluloid-mpv.c
    pub fn initialize(&mut self, config: &crate::config::Config) -> Result<(), String> {
        unsafe {
            // Set locale for mpv
            let c_locale = CString::new("C").unwrap();
            libc::setlocale(libc::LC_NUMERIC, c_locale.as_ptr());

            // Create mpv instance
            self.mpv_ctx = mpv_create();
            if self.mpv_ctx.is_null() {
                return Err("Failed to create mpv context".into());
            }

            // Set basic options (minimal, like Celluloid)
            let set_opt = |key: &str, val: &str| {
                let k = CString::new(key).unwrap();
                let v = CString::new(val).unwrap();
                mpv_set_option_string(self.mpv_ctx, k.as_ptr(), v.as_ptr());
            };

            set_opt("vo", "libmpv");
            set_opt("keep-open", "yes");
            set_opt("pause", "no");

            // Video settings (from config)
            set_opt("hwdec", &config.hwdec);
            set_opt("video-sync", &config.video_sync);

            // Rendering happens on the GTK main thread. With the default (0.05s) mpv renders
            // frames early and BLOCKS mpv_render_context_render() until their display time —
            // measured ~35ms of every 41ms frame on 4K 24fps (UI starved). 0 = render when due,
            // GTK presents at the next vblank. Only affects video-sync=audio (Tsukimi does the same).
            set_opt("video-timing-offset", "0");

            set_opt("hr-seek", "yes");
            set_opt("load-stats-overlay", "yes");

            // Watch-later: MPV's built-in resume system (same approach as Celluloid)
            // MPV saves/restores playback position automatically
            let watch_later_dir = {
                let mut path = dirs::config_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
                path.push("mpvg");
                path.push("watch_later");
                std::fs::create_dir_all(&path).ok();
                path.to_string_lossy().to_string()
            };
            set_opt("watch-later-directory", &watch_later_dir);
            if config.save_position_on_quit {
                set_opt("save-position-on-quit", "yes");
                set_opt("resume-playback", "yes");
            } else {
                set_opt("save-position-on-quit", "no");
                set_opt("resume-playback", "no");
            }

            // Repeat mode
            if config.repeat_mode == "repeat" {
                set_opt("loop-file", "inf");
            } else {
                set_opt("loop-file", "no");
            }

            // Subtitle settings (from config)
            set_opt("sub-font-size", &config.sub_font_size.to_string());
            set_opt("sub-scale", &format!("{:.2}", config.sub_scale as f64 / 100.0));
            set_opt("sub-font", &config.sub_font);
            set_opt("sub-shadow-offset", &config.sub_shadow_offset.to_string());
            set_opt("sub-border-size", &config.sub_border_size.to_string());
            set_opt("sub-codepage", &config.sub_codepage);
            set_opt("sub-margin-y", &config.sub_margin_y.to_string());
            if config.sub_bold {
                set_opt("sub-bold", "yes");
            }
            if config.sub_italic {
                set_opt("sub-italic", "yes");
            }
            set_opt("sub-border-style", &config.sub_border_style);

            // Scale algorithm (upscaling filter)
            set_opt("scale", &config.scale);

            // Video aspect ratio override (-1 = auto/default)
            if config.video_aspect != "-1" {
                set_opt("video-aspect-override", &config.video_aspect);
            }

            // Deinterlace
            if config.deinterlace {
                set_opt("deinterlace", "yes");
            }

            // Diagnostics: extra options for experiments, e.g. MPVG_MPV_OPTS="video-timing-offset=0;video-sync=audio"
            if let Ok(extra) = std::env::var("MPVG_MPV_OPTS") {
                for kv in extra.split(';').filter(|kv| !kv.is_empty()) {
                    if let Some((k, v)) = kv.split_once('=') {
                        println!("MPVG_MPV_OPTS: {}={}", k, v);
                        set_opt(k, v);
                    }
                }
            }

            // Initialize mpv
            let rc = mpv_initialize(self.mpv_ctx);
            if rc < 0 {
                return Err(format!("mpv_initialize failed: {}", rc));
            }

            // Observe properties the UI depends on. MPV_FORMAT_NONE = change notification only,
            // the UI reads the current value when it handles the event. Values with a format are
            // delivered with the event and cached (see ObservedState).
            for (id, name, format) in [
                (OBSERVE_TRACK_LIST, "track-list", mpv_format_MPV_FORMAT_NONE),
                (OBSERVE_TIME_POS, "time-pos", mpv_format_MPV_FORMAT_DOUBLE),
                (OBSERVE_DURATION, "duration", mpv_format_MPV_FORMAT_DOUBLE),
                (OBSERVE_PAUSE, "pause", mpv_format_MPV_FORMAT_FLAG),
                (OBSERVE_EOF_REACHED, "eof-reached", mpv_format_MPV_FORMAT_FLAG),
            ] {
                let n = CString::new(name).unwrap();
                mpv_observe_property(self.mpv_ctx, id, n.as_ptr(), format);
            }

            println!("MPV initialized successfully");
            Ok(())
        }
    }

    /// Port of celluloid_mpv_init_gl from celluloid-mpv.c
    pub fn init_gl(&mut self) -> Result<(), String> {
        unsafe {
            if self.mpv_ctx.is_null() {
                return Err("MPV not initialized".into());
            }

            // Load GL functions
            gl::load_with(|s| {
                let name = CString::new(s).unwrap();
                Self::get_proc_address(ptr::null_mut(), name.as_ptr())
            });

            // Setup OpenGL init params - EXACTLY like Celluloid
            let init_params = mpv_opengl_init_params {
                get_proc_address: Some(Self::get_proc_address),
                get_proc_address_ctx: ptr::null_mut(),
                extra_exts: ptr::null(),
            };

            let api_type = CString::new("opengl").unwrap();
            let wl_display = Self::get_wl_display();
            let x11_display = Self::get_x11_display();

            // Build params array EXACTLY like Celluloid
            let params = [
                mpv_render_param {
                    type_: mpv_render_param_type_MPV_RENDER_PARAM_API_TYPE,
                    data: api_type.as_ptr() as *mut c_void,
                },
                mpv_render_param {
                    type_: mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                    data: &init_params as *const _ as *mut c_void,
                },
                mpv_render_param {
                    type_: mpv_render_param_type_MPV_RENDER_PARAM_WL_DISPLAY,
                    data: wl_display,
                },
                mpv_render_param {
                    type_: mpv_render_param_type_MPV_RENDER_PARAM_X11_DISPLAY,
                    data: x11_display,
                },
                mpv_render_param {
                    type_: mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];

            let rc = mpv_render_context_create(
                &mut self.render_ctx,
                self.mpv_ctx,
                params.as_ptr() as *mut _,
            );

            if rc < 0 {
                return Err(format!("mpv_render_context_create failed: {}", rc));
            }

            // Set update callback if one is registered
            if let Some(ref callback) = self.update_callback {
                let callback_ptr = callback as *const _ as *mut c_void;
                mpv_render_context_set_update_callback(
                    self.render_ctx,
                    Some(Self::update_callback_c),
                    callback_ptr,
                );
                println!("Update callback registered");
            }

            println!("GL render context created");
            Ok(())
        }
    }

    /// Free the render context. The OpenGL context it was created with MUST be current
    /// (GLArea::make_current) — mpv deletes its GL objects here. Safe to call twice.
    pub fn free_render_context(&mut self) {
        unsafe {
            if !self.render_ctx.is_null() {
                mpv_render_context_free(self.render_ctx);
                self.render_ctx = ptr::null_mut();
                println!("GL render context freed");
            }
        }
    }

    /// Orderly shutdown: free the render context (GL must be current) and destroy the core.
    /// mpv_terminate_destroy waits for mpv to finish (writes watch-later if enabled).
    pub fn shutdown(&mut self) {
        self.free_render_context();
        unsafe {
            if !self.mpv_ctx.is_null() {
                mpv_terminate_destroy(self.mpv_ctx);
                self.mpv_ctx = ptr::null_mut();
                println!("MPV terminated");
            }
        }
    }

    /// Check if mpv has updates ready (call before render_frame)
    pub fn check_update(&self) -> bool {
        unsafe {
            if self.render_ctx.is_null() {
                return false;
            }
            let flags = mpv_render_context_update(self.render_ctx);
            flags & mpv_render_update_flag_MPV_RENDER_UPDATE_FRAME as u64 != 0
        }
    }

    /// Port of celluloid_model_render_frame from celluloid-model.c
    pub fn render_frame(&mut self, width: i32, height: i32) {
        unsafe {
            if self.render_ctx.is_null() {
                return;
            }

            // FPS counter (disabled - uncomment for debugging)
            // self.frame_count += 1;
            // let now = Instant::now();
            // if self.fps_start_time.is_none() {
            //     self.fps_start_time = Some(now);
            // }
            //
            // // Every 120 frames (~5 seconds at 24fps), calculate average FPS
            // if self.frame_count % 120 == 0 {
            //     if let Some(start) = self.fps_start_time {
            //         let elapsed = now.duration_since(start).as_secs_f64();
            //         let avg_fps = self.frame_count as f64 / elapsed;
            //         println!("Average FPS over {} frames: {:.3}", self.frame_count, avg_fps);
            //     }
            // }

            // Get current FBO - EXACTLY like Celluloid
            let mut fbo: i32 = -1;
            gl::GetIntegerv(gl::FRAMEBUFFER_BINDING, &mut fbo);

            // Setup FBO params - EXACTLY like Celluloid
            let opengl_fbo = mpv_opengl_fbo {
                fbo,
                w: width,
                h: height,
                internal_format: 0,
            };

            let flip_y = 1i32;
            let params = [
                mpv_render_param {
                    type_: mpv_render_param_type_MPV_RENDER_PARAM_OPENGL_FBO,
                    data: &opengl_fbo as *const _ as *mut c_void,
                },
                mpv_render_param {
                    type_: mpv_render_param_type_MPV_RENDER_PARAM_FLIP_Y,
                    data: &flip_y as *const _ as *mut c_void,
                },
                mpv_render_param {
                    type_: mpv_render_param_type_MPV_RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];

            // Render - EXACTLY like Celluloid (no error check, no cleanup)
            mpv_render_context_render(self.render_ctx, params.as_ptr() as *mut _);
        }
    }

    /// Port of Celluloid's load_file from celluloid-mpv.c
    /// Key steps (matching Celluloid exactly):
    /// 1. Set pause=FALSE before loadfile (prevents VAAPI crash on paused→load transition)
    /// 2. Disable END_FILE events during load (prevents spurious end-file from previous video)
    /// 3. Issue loadfile command
    /// 4. Re-enable END_FILE events
    ///
    /// `title`: display title for streams whose URL has no meaningful name (DLNA).
    /// Sets `force-media-title` (cleared for normal files so metadata/filename is used).
    pub fn load_file(&self, path: &str, title: Option<&str>) -> Result<(), String> {
        unsafe {
            if self.mpv_ctx.is_null() {
                return Err("MPV not initialized".into());
            }

            self.set_property_string("force-media-title", title.unwrap_or(""));

            // Step 1: Unpause before loading (Celluloid: celluloid_mpv_set_property_flag(mpv, "pause", FALSE))
            let zero = 0i32;
            mpv_set_property(
                self.mpv_ctx,
                CString::new("pause").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_FLAG,
                &zero as *const _ as *mut c_void,
            );

            // Step 2: Disable END_FILE events during load
            mpv_request_event(self.mpv_ctx, mpv_event_id_MPV_EVENT_END_FILE, 0);

            // Step 3: Issue loadfile command
            let cmd = CString::new("loadfile").unwrap();
            let path_c = CString::new(path).unwrap();
            let replace = CString::new("replace").unwrap();
            let args = [cmd.as_ptr(), path_c.as_ptr(), replace.as_ptr(), ptr::null()];

            let rc = mpv_command(self.mpv_ctx, args.as_ptr() as *mut _);

            // Step 4: Re-enable END_FILE events
            mpv_request_event(self.mpv_ctx, mpv_event_id_MPV_EVENT_END_FILE, 1);

            if rc < 0 {
                return Err(format!("loadfile failed: {}", rc));
            }

            Ok(())
        }
    }

    pub fn get_mpv_handle(&self) -> *mut mpv_handle {
        self.mpv_ctx
    }

    pub fn set_property_string(&self, key: &str, value: &str) {
        if !self.mpv_ctx.is_null() {
            unsafe {
                let k = CString::new(key).unwrap();
                let v = CString::new(value).unwrap();
                mpv_set_property_string(self.mpv_ctx, k.as_ptr(), v.as_ptr());
            }
        }
    }

    pub fn set_save_position_on_quit(&mut self, value: bool) {
        self.save_position_on_quit = value;
        self.set_property_string("save-position-on-quit", if value { "yes" } else { "no" });
        self.set_property_string("resume-playback", if value { "yes" } else { "no" });
    }

    pub fn set_repeat_mode(&mut self, mode: &str) {
        if mode == "repeat" {
            self.set_property_string("loop-file", "inf");
        } else {
            self.set_property_string("loop-file", "no");
        }
    }

    /// Delete watch-later config for currently playing file (e.g. on Stop)
    pub fn delete_watch_later_config(&self) {
        unsafe {
            if self.mpv_ctx.is_null() {
                return;
            }
            let cmd = CString::new("delete-watch-later-config").unwrap();
            let args = [cmd.as_ptr(), ptr::null()];
            mpv_command(self.mpv_ctx, args.as_ptr() as *mut _);
        }
    }

    /// Write watch-later config explicitly (like Celluloid does on reset/quit)
    pub fn write_watch_later_config(&self) {
        unsafe {
            if self.mpv_ctx.is_null() {
                return;
            }
            let cmd = CString::new("write-watch-later-config").unwrap();
            let args = [cmd.as_ptr(), ptr::null()];
            mpv_command(self.mpv_ctx, args.as_ptr() as *mut _);
        }
        // Cleanup: keep at most 1000 watch-later files, delete oldest
        Self::cleanup_watch_later_dir(1000);
    }

    /// Remove oldest watch-later files if count exceeds max_files
    fn cleanup_watch_later_dir(max_files: usize) {
        let dir = {
            let mut path = dirs::config_dir().unwrap_or_else(|| std::path::PathBuf::from("."));
            path.push("mpvg");
            path.push("watch_later");
            path
        };
        let entries: Vec<_> = match std::fs::read_dir(&dir) {
            Ok(rd) => rd.filter_map(|e| e.ok()).collect(),
            Err(_) => return,
        };
        if entries.len() <= max_files {
            return;
        }
        // Sort by modification time, oldest first
        let mut files: Vec<_> = entries.into_iter()
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                let mtime = meta.modified().ok()?;
                Some((e.path(), mtime))
            })
            .collect();
        files.sort_by_key(|(_, mtime)| *mtime);
        // Delete oldest files to get back to max_files
        let to_remove = files.len().saturating_sub(max_files);
        for (path, _) in files.iter().take(to_remove) {
            let _ = std::fs::remove_file(path);
        }
    }

    /// Last values mpv reported for the observed properties (no call into mpv).
    pub fn observed(&self) -> ObservedState {
        self.observed.get()
    }

    /// Our own pause/play request: reflect it immediately (mpv's notification follows).
    pub fn set_observed_paused(&self, paused: bool) {
        let mut st = self.observed.get();
        st.paused = paused;
        self.observed.set(st);
    }

    /// Drain all pending MPV events from the queue.
    /// Port of Ecotube's process_mpv_events() — called via wakeup or timer.
    /// Without this, MPV event queue fills up and MPV stops responding properly.
    /// Returns the events the UI cares about, in order.
    pub fn drain_events(&self) -> Vec<MpvEvent> {
        let mut events = Vec::new();
        unsafe {
            if self.mpv_ctx.is_null() {
                return events;
            }
            loop {
                let event = mpv_wait_event(self.mpv_ctx, 0.0);
                if event.is_null() {
                    break;
                }
                let id = (*event).event_id;
                if id == mpv_event_id_MPV_EVENT_NONE || id == mpv_event_id_MPV_EVENT_SHUTDOWN {
                    break;
                }
                if id == mpv_event_id_MPV_EVENT_START_FILE {
                    events.push(MpvEvent::StartFile);
                } else if id == mpv_event_id_MPV_EVENT_FILE_LOADED {
                    events.push(MpvEvent::FileLoaded);
                } else if id == mpv_event_id_MPV_EVENT_PLAYBACK_RESTART {
                    events.push(MpvEvent::PlaybackRestart);
                } else if id == mpv_event_id_MPV_EVENT_PROPERTY_CHANGE {
                    let reply = (*event).reply_userdata;
                    if reply == OBSERVE_TRACK_LIST {
                        events.push(MpvEvent::TracksChanged);
                    } else {
                        // Unavailable property (no file loaded) → format NONE, data null
                        let prop = (*event).data as *const mpv_event_property;
                        let double = || -> Option<f64> {
                            if prop.is_null() || (*prop).format != mpv_format_MPV_FORMAT_DOUBLE || (*prop).data.is_null() {
                                return None;
                            }
                            Some(*((*prop).data as *const f64))
                        };
                        let flag = || -> Option<bool> {
                            if prop.is_null() || (*prop).format != mpv_format_MPV_FORMAT_FLAG || (*prop).data.is_null() {
                                return None;
                            }
                            Some(*((*prop).data as *const i32) != 0)
                        };
                        let mut st = self.observed.get();
                        match reply {
                            OBSERVE_TIME_POS => st.time_pos = double().unwrap_or(0.0),
                            OBSERVE_DURATION => st.duration = double().unwrap_or(0.0),
                            OBSERVE_PAUSE => st.paused = flag().unwrap_or(true),
                            OBSERVE_EOF_REACHED => st.eof_reached = flag().unwrap_or(false),
                            _ => {}
                        }
                        self.observed.set(st);
                    }
                } else if id == mpv_event_id_MPV_EVENT_END_FILE {
                    let data = (*event).data as *const mpv_event_end_file;
                    if !data.is_null() {
                        let reason = match (*data).reason as u32 {
                            r if r == mpv_end_file_reason_MPV_END_FILE_REASON_EOF as u32 => EndFileReason::Eof,
                            r if r == mpv_end_file_reason_MPV_END_FILE_REASON_STOP as u32 => EndFileReason::Stop,
                            r if r == mpv_end_file_reason_MPV_END_FILE_REASON_QUIT as u32 => EndFileReason::Quit,
                            r if r == mpv_end_file_reason_MPV_END_FILE_REASON_ERROR as u32 => EndFileReason::Error,
                            r if r == mpv_end_file_reason_MPV_END_FILE_REASON_REDIRECT as u32 => EndFileReason::Redirect,
                            _ => EndFileReason::Unknown,
                        };
                        let error = if reason == EndFileReason::Error && (*data).error < 0 {
                            let msg = mpv_error_string((*data).error);
                            if msg.is_null() {
                                Some(format!("error {}", (*data).error))
                            } else {
                                Some(std::ffi::CStr::from_ptr(msg).to_string_lossy().into_owned())
                            }
                        } else {
                            None
                        };
                        events.push(MpvEvent::EndFile { reason, error });
                    }
                }
            }
        }
        events
    }
}

impl Drop for MpvWrapper {
    fn drop(&mut self) {
        // Normally already done by shutdown() with the GL context current. Fallback only:
        // freeing the render context without a current GL context may leak GL objects.
        unsafe {
            if !self.render_ctx.is_null() {
                mpv_render_context_free(self.render_ctx);
            }
            if !self.mpv_ctx.is_null() {
                mpv_terminate_destroy(self.mpv_ctx);
            }
        }
    }
}
