// PlayerWrapper - Adapter that wraps MpvWrapper to provide the same API as Player
use super::mpv_wrapper::{MpvEvent, MpvWrapper, ObservedState};
use libmpv_sys::*;
use std::collections::VecDeque;
use std::ffi::{CString, CStr, c_void};
use std::ptr;

pub struct PlayerWrapper {
    mpv_wrapper: MpvWrapper,
    initialized: bool,
    has_render_context: bool,
    // Cached state
    paused: bool,
    // Events drained from mpv but not yet handled by the UI.
    // mpv's queue can be drained from several places (event timer, seek throttle);
    // buffering here guarantees no event is lost.
    pending_events: VecDeque<MpvEvent>,
}

// Dummy error type to match Player API
#[derive(Debug)]
#[allow(dead_code)]
pub struct MpvEngineError(String);

// Chapter structure
#[derive(Debug, Clone)]
pub struct Chapter {
    pub time: f64,
    pub title: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Track {
    pub id: i64,
    pub title: Option<String>,
    pub lang: Option<String>,
    pub selected: bool,
    /// File name of an external track (subtitle file next to the video, or added via Load)
    pub external_filename: Option<String>,
}

impl PlayerWrapper {
    pub fn new() -> Self {
        Self {
            mpv_wrapper: MpvWrapper::new().unwrap(),
            initialized: false,
            has_render_context: false,
            paused: true,
            pending_events: VecDeque::new(),
        }
    }

    pub fn initialize(&mut self, config: &crate::config::Config) -> Result<(), MpvEngineError> {
        if self.initialized {
            return Ok(());
        }

        self.mpv_wrapper.initialize(config)
            .map_err(|e| MpvEngineError(e))?;

        self.initialized = true;
        Ok(())
    }

    pub fn create_render_context(&mut self) -> Result<(), MpvEngineError> {
        if self.has_render_context {
            return Ok(());
        }

        self.mpv_wrapper.init_gl()
            .map_err(|e| MpvEngineError(e))?;

        self.has_render_context = true;
        Ok(())
    }

    /// Free the render context (GLArea unrealize). GL context must be current.
    /// A later create_render_context() recreates it (GLArea realized again).
    pub fn destroy_render_context(&mut self) {
        if self.has_render_context {
            self.mpv_wrapper.free_render_context();
            self.has_render_context = false;
        }
    }

    /// Orderly shutdown at app exit (GL context should be current if a render context exists)
    pub fn shutdown(&mut self) {
        self.mpv_wrapper.shutdown();
        self.has_render_context = false;
        self.initialized = false;
    }

    pub fn get_mpv_wrapper_mut(&mut self) -> &mut MpvWrapper {
        &mut self.mpv_wrapper
    }

    pub fn has_render_context(&self) -> bool {
        self.has_render_context
    }

    /// True if mpv has a new video frame to draw (MPV_RENDER_UPDATE_FRAME).
    /// Call after mpv's update callback fired, before queueing a GLArea render.
    pub fn has_new_frame(&self) -> bool {
        self.mpv_wrapper.check_update()
    }

    /// Render the current mpv frame into the GLArea framebuffer.
    ///
    /// Must draw on EVERY render signal: GtkGLArea hands out a texture from a pool,
    /// whose content is whatever was drawn into it some frames ago. Skipping the draw
    /// (e.g. when mpv reports no new frame) would show that stale frame → judder/flash.
    /// mpv redraws the last frame cheaply when there is no new one.
    pub fn render_opengl(&mut self, _widget: &gtk::GLArea, width: i32, height: i32) -> Result<(), MpvEngineError> {
        // Acknowledge the update (required after mpv's update callback fired)
        let _ = self.mpv_wrapper.check_update();
        self.mpv_wrapper.render_frame(width, height);
        Ok(())
    }

    /// Load a file or URL. `title` overrides the displayed media title (used for DLNA streams).
    pub fn load_file(&mut self, path: &str, title: Option<&str>) -> Result<(), MpvEngineError> {
        // mpv_wrapper.load_file() unpauses before loadfile (Celluloid approach)
        self.mpv_wrapper.load_file(path, title)
            .map_err(|e| MpvEngineError(e))?;
        self.paused = false;
        Ok(())
    }

    pub fn play(&mut self) -> Result<(), MpvEngineError> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return Err(MpvEngineError("MPV not initialized".into()));
            }

            let zero = 0i32;
            let rc = mpv_set_property(
                handle,
                CString::new("pause").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_FLAG,
                &zero as *const _ as *mut c_void,
            );

            if rc < 0 {
                return Err(MpvEngineError(format!("play failed: {}", rc)));
            }

            self.paused = false;
            self.mpv_wrapper.set_observed_paused(false);
            Ok(())
        }
    }

    pub fn pause(&mut self) -> Result<(), MpvEngineError> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return Err(MpvEngineError("MPV not initialized".into()));
            }

            let one = 1i32;
            let rc = mpv_set_property(
                handle,
                CString::new("pause").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_FLAG,
                &one as *const _ as *mut c_void,
            );

            if rc < 0 {
                return Err(MpvEngineError(format!("pause failed: {}", rc)));
            }

            self.paused = true;
            self.mpv_wrapper.set_observed_paused(true);
            Ok(())
        }
    }

    pub fn stop(&mut self) -> Result<(), MpvEngineError> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return Err(MpvEngineError("MPV not initialized".into()));
            }

            let cmd = CString::new("stop").unwrap();
            let args = [cmd.as_ptr(), ptr::null()];

            let rc = mpv_command(handle, args.as_ptr() as *mut _);
            if rc < 0 {
                return Err(MpvEngineError(format!("stop failed: {}", rc)));
            }

            self.paused = true;
            Ok(())
        }
    }

    pub fn seek(&mut self, seconds: f64) -> Result<(), MpvEngineError> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return Err(MpvEngineError("MPV not initialized".into()));
            }

            let cmd = CString::new("seek").unwrap();
            let offset = CString::new(format!("{}", seconds)).unwrap();
            let relative = CString::new("relative").unwrap();
            let args = [cmd.as_ptr(), offset.as_ptr(), relative.as_ptr(), ptr::null()];

            let rc = mpv_command(handle, args.as_ptr() as *mut _);
            if rc < 0 {
                return Err(MpvEngineError(format!("seek failed: {}", rc)));
            }

            Ok(())
        }
    }


    #[allow(dead_code)]
    pub fn seek_absolute(&mut self, seconds: f64) -> Result<(), MpvEngineError> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return Err(MpvEngineError("MPV not initialized".into()));
            }

            let cmd = CString::new("seek").unwrap();
            let offset = CString::new(format!("{}", seconds)).unwrap();
            let absolute = CString::new("absolute").unwrap();
            let args = [cmd.as_ptr(), offset.as_ptr(), absolute.as_ptr(), ptr::null()];

            let rc = mpv_command_async(handle, 0, args.as_ptr() as *mut _);
            if rc < 0 {
                return Err(MpvEngineError(format!("seek_absolute failed: {}", rc)));
            }

            Ok(())
        }
    }

    pub fn set_volume(&mut self, volume: f64) -> Result<(), MpvEngineError> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return Err(MpvEngineError("MPV not initialized".into()));
            }

            let vol = volume * 100.0; // MPV uses 0-100
            let rc = mpv_set_property(
                handle,
                CString::new("volume").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_DOUBLE,
                &vol as *const _ as *mut c_void,
            );

            if rc < 0 {
                return Err(MpvEngineError(format!("set_volume failed: {}", rc)));
            }

            Ok(())
        }
    }

    /// Synchronous read — blocks up to 200ms while mpv is seeking when called on the render
    /// (GTK main) thread. UI code uses observed().time_pos; this is for tests (exact value
    /// right after PlaybackRestart).
    #[allow(dead_code)]
    pub fn get_time_pos(&self) -> f64 {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return 0.0;
            }

            let mut time_pos: f64 = 0.0;
            let rc = mpv_get_property(
                handle,
                CString::new("time-pos").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_DOUBLE,
                &mut time_pos as *mut _ as *mut c_void,
            );

            if rc == 0 {
                time_pos
            } else {
                0.0
            }
        }
    }

    pub fn set_time_pos(&mut self, time: f64) -> Result<(), MpvEngineError> {
        self.seek_to(time, true)
    }

    /// Async absolute seek. `exact = false` → keyframe seek (fast, used while dragging the
    /// seekbar, like mpv's OSC); `exact = true` → precise seek (hr-seek) to the exact frame.
    pub fn seek_to(&mut self, time: f64, exact: bool) -> Result<(), MpvEngineError> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return Err(MpvEngineError("MPV not initialized".into()));
            }

            // Use async seek command - does NOT block the UI thread
            // mpv_command blocks until seek completes (slow for H.264/HEVC)
            // mpv_command_async returns immediately, MPV seeks in background
            let cmd = CString::new("seek").unwrap();
            let time_str = CString::new(format!("{}", time)).unwrap();
            let flags = CString::new(if exact { "absolute+exact" } else { "absolute+keyframes" }).unwrap();
            let args = [cmd.as_ptr(), time_str.as_ptr(), flags.as_ptr(), ptr::null()];

            let rc = libmpv_sys::mpv_command_async(handle, 0, args.as_ptr() as *mut _);
            if rc < 0 {
                return Err(MpvEngineError(format!("seek_to failed: {}", rc)));
            }

            Ok(())
        }
    }

    /// time-pos / duration / pause / eof-reached as last reported by mpv (updated by
    /// process_events). The UI must use these on the GTK main thread (= render thread):
    /// synchronous mpv_get_property blocks up to 200ms while mpv is seeking.
    pub fn observed(&self) -> ObservedState {
        self.mpv_wrapper.observed()
    }

    /// Drain mpv's event queue into the internal buffer (safe to call from anywhere).
    pub fn process_events(&mut self) {
        let events = self.mpv_wrapper.drain_events();
        self.pending_events.extend(events);
    }

    /// Take all buffered events for the UI to handle.
    pub fn take_events(&mut self) -> Vec<MpvEvent> {
        self.pending_events.drain(..).collect()
    }

    /// Display size of the video as it appears on screen: aspect ratio corrected
    /// (anamorphic DVD/TV content) and rotated (phone videos with rotation metadata).
    pub fn get_display_size(&self) -> Option<(i64, i64)> {
        let w = self.get_video_width()?;
        let h = self.get_video_height()?;
        // dwidth/dheight = video-out-params/dw,dh. Rotation still to be applied by the VO
        // is video-out-params/rotate: vo=libmpv rotates in the renderer (dwidth unrotated,
        // rotate=90/270); other VOs get a rotate filter (dwidth already rotated, rotate=0).
        // video-params/rotate must NOT be used — it would double-rotate in the filter case.
        let rotate = self.get_property_i64("video-out-params/rotate").unwrap_or(0);
        if rotate.rem_euclid(180) == 90 {
            Some((h, w))
        } else {
            Some((w, h))
        }
    }

    /// Display size of the current file's video track from container (demuxer) info.
    /// Unlike dwidth/dheight this is valid already at FileLoaded (no decoding needed) and
    /// never belongs to the previous file. Same conventions as get_display_size():
    /// pixel aspect applied by enlarging the smaller dimension (like mpv), rotation applied.
    pub fn get_demux_display_size(&self) -> Option<(i64, i64)> {
        let w = self.get_property_i64("current-tracks/video/demux-w").filter(|v| *v > 0)? as f64;
        let h = self.get_property_i64("current-tracks/video/demux-h").filter(|v| *v > 0)? as f64;
        let par = self.get_property_f64("current-tracks/video/demux-par").filter(|p| *p > 0.0).unwrap_or(1.0);
        let (dw, dh) = if par >= 1.0 { ((w * par).round(), h) } else { (w, (h / par).round()) };
        let rotation = self.get_property_i64("current-tracks/video/demux-rotation").unwrap_or(0);
        if rotation.rem_euclid(180) == 90 {
            Some((dh as i64, dw as i64))
        } else {
            Some((dw as i64, dh as i64))
        }
    }

    pub fn get_property_f64(&self, name: &str) -> Option<f64> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return None;
            }
            let mut value: f64 = 0.0;
            let n = CString::new(name).ok()?;
            let rc = mpv_get_property(handle, n.as_ptr(), mpv_format_MPV_FORMAT_DOUBLE,
                                      &mut value as *mut _ as *mut c_void);
            if rc == 0 { Some(value) } else { None }
        }
    }

    pub fn get_property_flag(&self, name: &str) -> bool {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return false;
            }
            let mut value: i32 = 0;
            let Ok(n) = CString::new(name) else { return false };
            let rc = mpv_get_property(handle, n.as_ptr(), mpv_format_MPV_FORMAT_FLAG,
                                      &mut value as *mut _ as *mut c_void);
            rc == 0 && value != 0
        }
    }

    pub fn get_property_i64(&self, name: &str) -> Option<i64> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return None;
            }
            let mut value: i64 = 0;
            let n = CString::new(name).ok()?;
            let rc = mpv_get_property(handle, n.as_ptr(), mpv_format_MPV_FORMAT_INT64,
                                      &mut value as *mut _ as *mut c_void);
            if rc == 0 { Some(value) } else { None }
        }
    }

    pub fn get_property_string(&self, name: &str) -> Option<String> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return None;
            }
            let n = CString::new(name).ok()?;
            let mut ptr_out: *mut std::os::raw::c_char = ptr::null_mut();
            let rc = mpv_get_property(handle, n.as_ptr(), mpv_format_MPV_FORMAT_STRING,
                                      &mut ptr_out as *mut _ as *mut c_void);
            if rc == 0 && !ptr_out.is_null() {
                let s = CStr::from_ptr(ptr_out).to_string_lossy().into_owned();
                mpv_free(ptr_out as *mut c_void);
                Some(s)
            } else {
                None
            }
        }
    }

    pub fn get_audio_track(&self) -> i64 {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return -1;
            }

            let mut aid: i64 = -1;
            let rc = mpv_get_property(
                handle,
                CString::new("aid").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_INT64,
                &mut aid as *mut _ as *mut c_void,
            );

            if rc == 0 { aid } else { -1 }
        }
    }

    pub fn set_audio_track(&mut self, id: i64) -> Result<(), MpvEngineError> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return Err(MpvEngineError("MPV not initialized".into()));
            }

            let rc = mpv_set_property(
                handle,
                CString::new("aid").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_INT64,
                &id as *const _ as *mut c_void,
            );

            if rc < 0 {
                return Err(MpvEngineError(format!("set_audio_track failed: {}", rc)));
            }

            Ok(())
        }
    }

    pub fn get_subtitle_track(&self) -> i64 {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return -1;
            }

            let mut sid: i64 = -1;
            let rc = mpv_get_property(
                handle,
                CString::new("sid").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_INT64,
                &mut sid as *mut _ as *mut c_void,
            );

            if rc == 0 { sid } else { -1 }
        }
    }

    pub fn set_subtitle_track(&mut self, id: i64) -> Result<(), MpvEngineError> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return Err(MpvEngineError("MPV not initialized".into()));
            }

            let rc = mpv_set_property(
                handle,
                CString::new("sid").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_INT64,
                &id as *const _ as *mut c_void,
            );

            if rc < 0 {
                return Err(MpvEngineError(format!("set_subtitle_track failed: {}", rc)));
            }

            Ok(())
        }
    }

    /// Add external subtitle file and select it
    pub fn add_subtitle_file(&mut self, path: &str) -> Result<(), MpvEngineError> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return Err(MpvEngineError("MPV not initialized".into()));
            }

            // Use sub-add command to load external subtitle
            let cmd = CString::new("sub-add").unwrap();
            let file_path = CString::new(path).unwrap();
            let select = CString::new("select").unwrap();

            let args = [
                cmd.as_ptr(),
                file_path.as_ptr(),
                select.as_ptr(),
                std::ptr::null(),
            ];

            let rc = mpv_command(handle, args.as_ptr() as *mut _);

            if rc < 0 {
                return Err(MpvEngineError(format!("add_subtitle_file failed: {}", rc)));
            }

            Ok(())
        }
    }

    pub fn set_property_string(&self, key: &str, value: &str) {
        self.mpv_wrapper.set_property_string(key, value);
    }

    /// Toggle MPV's built-in stats overlay (Stats for nerds)
    pub fn toggle_stats(&self) {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return;
            }
            let cmd = CString::new("script-binding").unwrap();
            let arg = CString::new("stats/display-stats-toggle").unwrap();
            let args = [cmd.as_ptr(), arg.as_ptr(), ptr::null()];
            mpv_command_async(handle, 0, args.as_ptr() as *mut _);
        }
    }

    pub fn set_save_position_on_quit(&mut self, value: bool) {
        self.mpv_wrapper.set_save_position_on_quit(value);
    }

    pub fn set_repeat_mode(&mut self, mode: &str) {
        self.mpv_wrapper.set_repeat_mode(mode);
    }

    pub fn delete_watch_later_config(&self) {
        self.mpv_wrapper.delete_watch_later_config();
    }

    pub fn write_watch_later_config(&self) {
        self.mpv_wrapper.write_watch_later_config();
    }

    /// Get list of audio tracks
    pub fn get_audio_tracks(&self) -> Vec<Track> {
        self.get_tracks_by_type("audio")
    }

    /// Get list of subtitle tracks
    pub fn get_subtitle_tracks(&self) -> Vec<Track> {
        self.get_tracks_by_type("sub")
    }

    /// Get tracks of a specific type from MPV's track-list
    fn get_tracks_by_type(&self, track_type: &str) -> Vec<Track> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return Vec::new();
            }

            let mut tracks = Vec::new();
            let mut count: i64 = 0;

            // Get total track count
            let rc = mpv_get_property(
                handle,
                CString::new("track-list/count").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_INT64,
                &mut count as *mut _ as *mut c_void,
            );

            if rc != 0 || count == 0 {
                return tracks;
            }

            let current_audio = self.get_audio_track();
            let current_sub = self.get_subtitle_track();

            // Iterate through all tracks
            for i in 0..count {
                // Get track type
                let type_prop = format!("track-list/{}/type", i);
                let mut type_ptr: *mut i8 = ptr::null_mut();
                let rc = mpv_get_property(
                    handle,
                    CString::new(type_prop).unwrap().as_ptr(),
                    mpv_format_MPV_FORMAT_STRING,
                    &mut type_ptr as *mut _ as *mut c_void,
                );

                if rc != 0 || type_ptr.is_null() {
                    continue;
                }

                let type_str = std::ffi::CStr::from_ptr(type_ptr).to_string_lossy().into_owned();
                mpv_free(type_ptr as *mut c_void);

                // Skip if not the type we're looking for
                if type_str != track_type {
                    continue;
                }

                // Get track ID
                let id_prop = format!("track-list/{}/id", i);
                let mut track_id: i64 = 0;
                let rc = mpv_get_property(
                    handle,
                    CString::new(id_prop).unwrap().as_ptr(),
                    mpv_format_MPV_FORMAT_INT64,
                    &mut track_id as *mut _ as *mut c_void,
                );

                if rc != 0 {
                    continue;
                }

                // Get title (optional)
                let title_prop = format!("track-list/{}/title", i);
                let mut title_ptr: *mut i8 = ptr::null_mut();
                mpv_get_property(
                    handle,
                    CString::new(title_prop).unwrap().as_ptr(),
                    mpv_format_MPV_FORMAT_STRING,
                    &mut title_ptr as *mut _ as *mut c_void,
                );

                let title = if !title_ptr.is_null() {
                    let t = Some(std::ffi::CStr::from_ptr(title_ptr).to_string_lossy().into_owned());
                    mpv_free(title_ptr as *mut c_void);
                    t
                } else {
                    None
                };

                // Get language (optional)
                let lang_prop = format!("track-list/{}/lang", i);
                let mut lang_ptr: *mut i8 = ptr::null_mut();
                mpv_get_property(
                    handle,
                    CString::new(lang_prop).unwrap().as_ptr(),
                    mpv_format_MPV_FORMAT_STRING,
                    &mut lang_ptr as *mut _ as *mut c_void,
                );

                let lang = if !lang_ptr.is_null() {
                    let l = Some(std::ffi::CStr::from_ptr(lang_ptr).to_string_lossy().into_owned());
                    mpv_free(lang_ptr as *mut c_void);
                    l
                } else {
                    None
                };

                // External track (separate subtitle/audio file): keep its file name for the menu
                let external_filename = if self.get_property_flag(&format!("track-list/{}/external", i)) {
                    self.get_property_string(&format!("track-list/{}/external-filename", i))
                        .map(|f| f.rsplit('/').next().unwrap_or(&f).to_string())
                } else {
                    None
                };

                // Determine if this track is selected
                let selected = match track_type {
                    "audio" => track_id == current_audio,
                    "sub" => track_id == current_sub,
                    _ => false,
                };

                tracks.push(Track {
                    id: track_id,
                    title,
                    lang,
                    selected,
                    external_filename,
                });
            }

            tracks
        }
    }

    pub fn get_chapters(&self) -> Vec<Chapter> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return Vec::new();
            }

            // Read chapter count
            let count_prop = CString::new("chapter-list/count").unwrap();
            let mut count: i64 = 0;
            let rc = mpv_get_property(
                handle,
                count_prop.as_ptr(),
                mpv_format_MPV_FORMAT_INT64,
                &mut count as *mut i64 as *mut c_void,
            );

            if rc != 0 || count == 0 {
                return Vec::new();
            }

            let mut chapters = Vec::new();
            for i in 0..count {
                // Read chapter time
                let time_prop = CString::new(format!("chapter-list/{}/time", i)).unwrap();
                let mut time: f64 = 0.0;
                let rc = mpv_get_property(
                    handle,
                    time_prop.as_ptr(),
                    mpv_format_MPV_FORMAT_DOUBLE,
                    &mut time as *mut f64 as *mut c_void,
                );

                if rc != 0 {
                    continue;
                }

                // Read chapter title (optional)
                let title_prop = CString::new(format!("chapter-list/{}/title", i)).unwrap();
                let mut title_ptr: *mut i8 = ptr::null_mut();
                let rc = mpv_get_property(
                    handle,
                    title_prop.as_ptr(),
                    mpv_format_MPV_FORMAT_STRING,
                    &mut title_ptr as *mut _ as *mut c_void,
                );

                let title = if rc == 0 && !title_ptr.is_null() {
                    let result = CStr::from_ptr(title_ptr).to_string_lossy().into_owned();
                    mpv_free(title_ptr as *mut c_void);
                    Some(result)
                } else {
                    None
                };

                chapters.push(Chapter { time, title });
            }

            chapters
        }
    }

    /// Get video width (dwidth - display width)
    pub fn get_video_width(&self) -> Option<i64> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return None;
            }

            let mut width: i64 = 0;
            let rc = mpv_get_property(
                handle,
                CString::new("dwidth").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_INT64,
                &mut width as *mut _ as *mut c_void,
            );

            if rc == 0 && width > 0 {
                Some(width)
            } else {
                None
            }
        }
    }

    /// Get video height (dheight - display height)
    pub fn get_video_height(&self) -> Option<i64> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return None;
            }

            let mut height: i64 = 0;
            let rc = mpv_get_property(
                handle,
                CString::new("dheight").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_INT64,
                &mut height as *mut _ as *mut c_void,
            );

            if rc == 0 && height > 0 {
                Some(height)
            } else {
                None
            }
        }
    }

    /// Get media title from metadata, returns None if not available
    pub fn get_media_title(&self) -> Option<String> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return None;
            }

            let mut title_ptr: *mut std::os::raw::c_char = std::ptr::null_mut();
            let rc = mpv_get_property(
                handle,
                CString::new("media-title").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_STRING,
                &mut title_ptr as *mut _ as *mut c_void,
            );

            if rc == 0 && !title_ptr.is_null() {
                let c_str = CStr::from_ptr(title_ptr);
                let title = c_str.to_string_lossy().into_owned();
                mpv_free(title_ptr as *mut c_void);
                Some(title)
            } else {
                None
            }
        }
    }

    /// Get filename from filename property
    pub fn get_filename(&self) -> Option<String> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return None;
            }

            let mut path_ptr: *mut std::os::raw::c_char = std::ptr::null_mut();
            let rc = mpv_get_property(
                handle,
                CString::new("filename").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_STRING,
                &mut path_ptr as *mut _ as *mut c_void,
            );

            if rc == 0 && !path_ptr.is_null() {
                let c_str = CStr::from_ptr(path_ptr);
                let filename = c_str.to_string_lossy().into_owned();
                mpv_free(path_ptr as *mut c_void);
                Some(filename)
            } else {
                None
            }
        }
    }

    /// Get full path/URL from path property
    pub fn get_path(&self) -> Option<String> {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return None;
            }

            let mut path_ptr: *mut std::os::raw::c_char = std::ptr::null_mut();
            let rc = mpv_get_property(
                handle,
                CString::new("path").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_STRING,
                &mut path_ptr as *mut _ as *mut c_void,
            );

            if rc == 0 && !path_ptr.is_null() {
                let c_str = CStr::from_ptr(path_ptr);
                let path = c_str.to_string_lossy().into_owned();
                mpv_free(path_ptr as *mut c_void);
                Some(path)
            } else {
                None
            }
        }
    }
}

/// Engine tests: run real libmpv headless (vo=null, ao=null) against generated media.
/// Run with: cargo test --release engine_ -- --test-threads=1 --nocapture
#[cfg(test)]
mod tests {
    use super::*;
    use crate::mpv_engine::mpv_wrapper::EndFileReason;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::{Duration, Instant};

    /// Generate test media once into a temp dir. Returns None if ffmpeg is unavailable.
    /// Tests run in parallel threads: generation is guarded by a OnceLock, otherwise two tests
    /// could write/read the same file at the same time (flaky failures).
    fn media_dir() -> Option<PathBuf> {
        static MEDIA: std::sync::OnceLock<Option<PathBuf>> = std::sync::OnceLock::new();
        MEDIA.get_or_init(generate_media).clone()
    }

    fn generate_media() -> Option<PathBuf> {
        let dir = std::env::temp_dir().join(format!("mpvg-engine-tests-{}", std::process::id()));
        std::fs::create_dir_all(&dir).ok()?;
        let ff = |args: &[&str]| -> bool {
            Command::new("ffmpeg").args(["-v", "error", "-y"]).args(args).current_dir(&dir)
                .status().map(|s| s.success()).unwrap_or(false)
        };
        let ok = ff(&["-f", "lavfi", "-i", "testsrc=size=720x576:rate=25:duration=4",
                      "-f", "lavfi", "-i", "sine=frequency=440:duration=4",
                      "-f", "lavfi", "-i", "sine=frequency=880:duration=4",
                      "-map", "0", "-map", "1", "-map", "2", "-c:v", "libx264", "-preset", "ultrafast",
                      "-c:a", "aac", "-metadata:s:a:0", "title=Commentary, Director",
                      "-metadata:s:a:1", "language=srp", "-metadata:s:a:1", "title=Srpski",
                      "-aspect", "16:9", "anamorphic.mkv"])
            && ff(&["-f", "lavfi", "-i", "testsrc=size=1280x720:rate=30:duration=4",
                    "-f", "lavfi", "-i", "sine=duration=4", "-c:v", "libx264", "-preset", "ultrafast",
                    "-c:a", "aac", "-shortest", "plain720.mp4"])
            && ff(&["-display_rotation", "90", "-i", "plain720.mp4", "-c", "copy", "rotated.mp4"])
            && ff(&["-f", "lavfi", "-i", "testsrc=size=1920x804:rate=24:duration=4",
                    "-c:v", "libx264", "-preset", "ultrafast", "scope.mkv"])
            // Fixed GOP: keyframes exactly every 2s (0, 2, 4, 6) — for keyframe vs exact seeks
            && ff(&["-f", "lavfi", "-i", "testsrc=size=320x240:rate=25:duration=8",
                    "-c:v", "libx264", "-preset", "ultrafast",
                    "-x264-params", "keyint=50:min-keyint=50:scenecut=0", "gop2s.mkv"]);
        if !ok {
            eprintln!("ffmpeg not available - skipping engine tests");
            return None;
        }
        std::fs::copy(dir.join("plain720.mp4"), dir.join("withsub.mp4")).ok()?;
        std::fs::write(dir.join("withsub.srt"), "1\n00:00:00,500 --> 00:00:03,000\nSpoljni titl\n").ok()?;
        std::fs::write(dir.join("extra.srt"), "1\n00:00:00,500 --> 00:00:03,000\nDodatni titl\n").ok()?;
        // Random bytes with a video extension: mpv must report an error, not "success"
        let junk: Vec<u8> = (0..200_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        std::fs::write(dir.join("broken.mkv"), junk).ok()?;
        Some(dir)
    }

    fn new_player() -> PlayerWrapper {
        let mut p = PlayerWrapper::new();
        p.initialize(&crate::config::Config::default()).expect("mpv init");
        // Headless: no render context, no sound
        p.set_property_string("vo", "null");
        p.set_property_string("ao", "null");
        // Don't touch the user's watch-later data
        p.set_save_position_on_quit(false);
        p
    }

    /// Pump mpv events until `done(all_events_so_far)` is true or timeout.
    fn pump_until(p: &mut PlayerWrapper, timeout_ms: u64, mut done: impl FnMut(&[MpvEvent]) -> bool) -> Vec<MpvEvent> {
        let start = Instant::now();
        let mut all = Vec::new();
        while start.elapsed() < Duration::from_millis(timeout_ms) {
            p.process_events();
            all.extend(p.take_events());
            if done(&all) {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        all
    }

    /// Load and wait like the UI does: until mpv reports a video size change AFTER the
    /// new file started and the size is readable (or an error ends the file).
    fn load_and_wait(p: &mut PlayerWrapper, path: &Path, title: Option<&str>) -> Vec<MpvEvent> {
        p.load_file(path.to_str().unwrap(), title).expect("loadfile");
        let start = Instant::now();
        let mut all: Vec<MpvEvent> = Vec::new();
        while start.elapsed() < Duration::from_millis(5000) {
            p.process_events();
            all.extend(p.take_events());
            if all.iter().any(|e| matches!(e, MpvEvent::EndFile { reason: EndFileReason::Error, .. })) {
                break;
            }
            // Ignore events from before this file's StartFile (e.g. initial observe notification)
            let started = all.iter().rposition(|e| *e == MpvEvent::StartFile);
            if let Some(i) = started {
                let after = &all[i..];
                if after.contains(&MpvEvent::FileLoaded)
                    && after.contains(&MpvEvent::PlaybackRestart)
                    && p.get_display_size().is_some()
                {
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        all
    }

    /// Events after the last StartFile (= belonging to the most recently loaded file)
    fn since_last_start(ev: &[MpvEvent]) -> &[MpvEvent] {
        match ev.iter().rposition(|e| *e == MpvEvent::StartFile) {
            Some(i) => &ev[i..],
            None => &[],
        }
    }

    /// Seekbar drag uses keyframe seeks (fast, like mpv's OSC), release uses an exact seek.
    #[test]
    fn engine_keyframe_and_exact_seeks() {
        let Some(dir) = media_dir() else { return };
        let mut p = new_player();
        load_and_wait(&mut p, &dir.join("gop2s.mkv"), None);
        p.pause().unwrap();

        let seek_and_wait = |p: &mut PlayerWrapper, t: f64, exact: bool| -> f64 {
            let _ = p.take_events();
            p.seek_to(t, exact).expect("seek_to");
            let ev = pump_until(p, 5000, |ev| ev.contains(&MpvEvent::PlaybackRestart));
            assert!(ev.contains(&MpvEvent::PlaybackRestart), "no PlaybackRestart after seek to {} (exact={})", t, exact);
            p.get_time_pos()
        };

        // Keyframe seek lands on a keyframe (multiple of 2s), not on the requested 3.0
        let kf = seek_and_wait(&mut p, 3.0, false);
        let off = (kf / 2.0 - (kf / 2.0).round()).abs() * 2.0;
        assert!(off < 0.05, "keyframe seek to 3.0 landed at {} — not a keyframe", kf);
        assert!((kf - 3.0).abs() > 0.5, "keyframe seek to 3.0 landed at {} — looks exact", kf);

        // Exact seek lands on the requested frame
        let ex = seek_and_wait(&mut p, 5.0, true);
        assert!((ex - 5.0).abs() < 0.05, "exact seek to 5.0 landed at {}", ex);

        // The UI reads observed values (pushed by mpv as property-change events, no blocking call)
        let start = Instant::now();
        while !p_obs_ok(&p) && start.elapsed() < Duration::from_secs(2) {
            p.process_events();
            std::thread::sleep(Duration::from_millis(10));
        }
        let o = p.observed();
        assert!((o.duration - 8.0).abs() < 0.2, "observed duration {}", o.duration);
        assert!((o.time_pos - 5.0).abs() < 0.05, "observed time-pos {}", o.time_pos);
        assert!(o.paused, "observed pause");
        assert!(!o.eof_reached, "observed eof-reached");
        p.shutdown();

        fn p_obs_ok(p: &PlayerWrapper) -> bool {
            let o = p.observed();
            (o.time_pos - 5.0).abs() < 0.05 && o.duration > 0.0
        }
    }

    #[test]
    fn engine_tracks_and_titles_come_from_mpv() {
        let Some(dir) = media_dir() else { return };
        let mut p = new_player();
        let ev = load_and_wait(&mut p, &dir.join("anamorphic.mkv"), None);
        assert!(ev.contains(&MpvEvent::FileLoaded), "no FileLoaded: {:?}", ev);
        assert!(ev.contains(&MpvEvent::TracksChanged), "no TracksChanged: {:?}", ev);

        let audio = p.get_audio_tracks();
        assert_eq!(audio.len(), 2, "audio tracks: {:?}", audio);
        // Title with a comma and missing language must survive intact
        assert_eq!(audio[0].title.as_deref(), Some("Commentary, Director"));
        assert_eq!(audio[0].lang, None);
        assert_eq!(audio[1].title.as_deref(), Some("Srpski"));
        assert_eq!(audio[1].lang.as_deref(), Some("srp"));
        assert_eq!(audio.iter().filter(|t| t.selected).count(), 1, "exactly one selected audio track");
    }

    #[test]
    fn engine_display_size_is_aspect_corrected() {
        let Some(dir) = media_dir() else { return };
        let mut p = new_player();
        load_and_wait(&mut p, &dir.join("anamorphic.mkv"), None);
        // 720x576 stored, 16:9 display aspect → 1024x576 on screen
        assert_eq!(p.get_display_size(), Some((1024, 576)));
    }

    #[test]
    fn engine_display_size_is_rotated() {
        let Some(dir) = media_dir() else { return };
        let mut p = new_player();
        load_and_wait(&mut p, &dir.join("rotated.mp4"), None);
        // 1280x720 stored with 90° rotation → portrait on screen
        assert_eq!(p.get_display_size(), Some((720, 1280)));
    }

    #[test]
    fn engine_broken_file_reports_error() {
        let Some(dir) = media_dir() else { return };
        let mut p = new_player();
        let ev = load_and_wait(&mut p, &dir.join("broken.mkv"), None);
        let err = ev.iter().find_map(|e| match e {
            MpvEvent::EndFile { reason: EndFileReason::Error, error } => Some(error.clone()),
            _ => None,
        });
        assert!(err.is_some(), "expected EndFile(Error), got {:?}", ev);
        assert!(err.unwrap().is_some(), "error message missing");
        assert!(!ev.contains(&MpvEvent::FileLoaded), "broken file must not report FileLoaded");
    }

    #[test]
    fn engine_external_subtitles_trigger_track_change() {
        let Some(dir) = media_dir() else { return };
        let mut p = new_player();
        load_and_wait(&mut p, &dir.join("withsub.mp4"), None);
        // withsub.srt next to the video is auto-loaded by mpv
        let subs = p.get_subtitle_tracks();
        assert_eq!(subs.len(), 1, "auto-loaded external sub: {:?}", subs);
        assert_eq!(subs[0].external_filename.as_deref(), Some("withsub.srt"));

        // Adding a subtitle file must emit TracksChanged (UI refreshes the menu from that)
        p.add_subtitle_file(dir.join("extra.srt").to_str().unwrap()).unwrap();
        let ev = pump_until(&mut p, 3000, |ev| ev.contains(&MpvEvent::TracksChanged));
        assert!(ev.contains(&MpvEvent::TracksChanged), "no TracksChanged after sub-add: {:?}", ev);
        let subs = p.get_subtitle_tracks();
        assert_eq!(subs.len(), 2, "after sub-add: {:?}", subs);
        assert!(subs.iter().any(|t| t.selected), "added subtitle should be selected");
    }

    #[test]
    fn engine_switching_files_replaces_tracks() {
        let Some(dir) = media_dir() else { return };
        let mut p = new_player();
        load_and_wait(&mut p, &dir.join("anamorphic.mkv"), None);
        assert_eq!(p.get_audio_tracks().len(), 2);
        let ev = load_and_wait(&mut p, &dir.join("plain720.mp4"), None);
        assert!(ev.contains(&MpvEvent::TracksChanged));
        assert_eq!(p.get_audio_tracks().len(), 1, "stale tracks from previous file");
        assert_eq!(p.get_display_size(), Some((1280, 720)));
    }

    #[test]
    fn engine_same_size_file_still_reports_size() {
        // The UI checks the window size at the first PlaybackRestart after each new file.
        // Two files with identical resolution must still produce the event.
        let Some(dir) = media_dir() else { return };
        let mut p = new_player();
        load_and_wait(&mut p, &dir.join("plain720.mp4"), None);
        let ev = load_and_wait(&mut p, &dir.join("withsub.mp4"), None);
        let cur = since_last_start(&ev);
        assert!(cur.contains(&MpvEvent::PlaybackRestart), "no size event for 2nd file: {:?}", ev);
        assert_eq!(p.get_display_size(), Some((1280, 720)));
    }

    #[test]
    fn engine_window_size_sources_belong_to_new_file() {
        // Regression (a 16:9 film opened from Recent after a 2.35:1 one): the window got the
        // PREVIOUS film's aspect ratio. At FileLoaded dwidth/dheight are still the previous
        // file's; container (demux) info is correct immediately, dwidth at PlaybackRestart.
        let Some(dir) = media_dir() else { return };
        let mut p = new_player();
        let chain = [
            ("scope.mkv", (1920, 804)),
            ("anamorphic.mkv", (1024, 576)),
            ("rotated.mp4", (720, 1280)),
            ("plain720.mp4", (1280, 720)),
            ("scope.mkv", (1920, 804)),
        ];
        for (file, expected) in chain {
            p.load_file(dir.join(file).to_str().unwrap(), None).unwrap();
            let start = Instant::now();
            let (mut demux_at_loaded, mut dwidth_at_loaded, mut size_at_restart) = (None, None, None);
            while start.elapsed() < Duration::from_secs(5) && size_at_restart.is_none() {
                p.process_events();
                for e in p.take_events() {
                    match e {
                        MpvEvent::FileLoaded => {
                            demux_at_loaded = Some(p.get_demux_display_size());
                            dwidth_at_loaded = Some(p.get_display_size());
                        }
                        MpvEvent::PlaybackRestart if demux_at_loaded.is_some() && size_at_restart.is_none() => {
                            size_at_restart = Some(p.get_display_size());
                        }
                        _ => {}
                    }
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            println!("{:15} demux@FileLoaded {:?} | dwidth@FileLoaded {:?} (stale!) | dwidth@PlaybackRestart {:?}",
                     file, demux_at_loaded, dwidth_at_loaded, size_at_restart);
            assert_eq!(demux_at_loaded, Some(Some(expected)), "{}: demux size at FileLoaded", file);
            assert_eq!(size_at_restart, Some(Some(expected)), "{}: display size at first PlaybackRestart", file);
        }
    }

    #[test]
    fn engine_error_does_not_follow_good_file() {
        // Loading a good file right after a broken one: the broken file's error must come
        // before the good file's StartFile (the UI uses this ordering to ignore stale errors).
        let Some(dir) = media_dir() else { return };
        let mut p = new_player();
        p.load_file(dir.join("broken.mkv").to_str().unwrap(), None).unwrap();
        let ev = load_and_wait(&mut p, &dir.join("plain720.mp4"), None);
        let cur = since_last_start(&ev);
        assert!(cur.contains(&MpvEvent::FileLoaded), "good file not loaded: {:?}", ev);
        assert!(!cur.iter().any(|e| matches!(e, MpvEvent::EndFile { reason: EndFileReason::Error, .. })),
                "error reported after good file started: {:?}", ev);
        let starts = ev.iter().filter(|e| **e == MpvEvent::StartFile).count();
        println!("events: {:?} (StartFile count {})", ev, starts);
    }

    #[test]
    fn engine_forced_title_for_streams() {
        let Some(dir) = media_dir() else { return };
        let mut p = new_player();
        load_and_wait(&mut p, &dir.join("plain720.mp4"), Some("Naslov sa DLNA servera"));
        assert_eq!(p.get_media_title().as_deref(), Some("Naslov sa DLNA servera"));
        // A normal file afterwards must not inherit the forced title
        load_and_wait(&mut p, &dir.join("withsub.mp4"), None);
        assert_eq!(p.get_media_title().as_deref(), Some("withsub.mp4"));
    }

    /// Live test against a real DLNA server (network dependent, run explicitly):
    /// MPVG_TEST_DLNA_URL=http://host:port/rootDesc.xml cargo test --release engine_dlna -- --ignored --nocapture
    #[test]
    #[ignore]
    fn engine_dlna_stream_live() {
        use crate::dlna::{DlnaClient, DlnaItem, DlnaServer};
        let Ok(url) = std::env::var("MPVG_TEST_DLNA_URL") else {
            eprintln!("MPVG_TEST_DLNA_URL not set - skipping");
            return;
        };
        let mut client = DlnaClient::new().unwrap();
        client.connect(DlnaServer { friendly_name: "test".into(), url, device_type: String::new() }).unwrap();

        let t = Instant::now();
        let root = client.browse("0", 0).expect("browse root");
        println!("root: {} items in {:?}", root.len(), t.elapsed());
        assert!(!root.is_empty());

        // Depth-first search for the first playable video item (bounded)
        fn find_video(client: &DlnaClient, id: &str, depth: u32, visited: &mut u32) -> Option<DlnaItem> {
            if depth > 6 || *visited > 60 { return None; }
            *visited += 1;
            let items = client.browse(id, 0).ok()?;
            let video_exts = [".mkv", ".mp4", ".avi", ".m4v", ".ts", ".webm", ".mov"];
            if let Some(v) = items.iter().find(|i| !i.is_container && i.url.as_deref()
                .map(|u| video_exts.iter().any(|e| u.to_lowercase().ends_with(e))).unwrap_or(false)) {
                return Some(v.clone());
            }
            for c in items.iter().filter(|i| i.is_container) {
                if let Some(v) = find_video(client, &c.id, depth + 1, visited) { return Some(v); }
            }
            None
        }
        let mut visited = 0;
        let t = Instant::now();
        let video = find_video(&client, "0", 0, &mut visited).expect("no video found on server");
        println!("found '{}' after browsing {} folders in {:?}: {:?}", video.title, visited, t.elapsed(), video.url);

        let mut p = new_player();
        let t = Instant::now();
        p.load_file(video.url.as_deref().unwrap(), Some(&video.title)).unwrap();
        let ev = pump_until(&mut p, 20000, |ev| {
            (ev.contains(&MpvEvent::FileLoaded) && p_size_known(ev))
                || ev.iter().any(|e| matches!(e, MpvEvent::EndFile { reason: EndFileReason::Error, .. }))
        });
        fn p_size_known(ev: &[MpvEvent]) -> bool {
            ev.iter().rposition(|e| *e == MpvEvent::PlaybackRestart) > ev.iter().position(|e| *e == MpvEvent::FileLoaded)
        }
        println!("events after {:?}: {:?}", t.elapsed(), ev);
        assert!(ev.contains(&MpvEvent::FileLoaded), "stream did not load: {:?}", ev);
        // Size may need a moment after the event
        let size = pump_until(&mut p, 3000, |_| false).len(); let _ = size;
        println!("display size: {:?}", p.get_display_size());
        println!("audio tracks: {:?}", p.get_audio_tracks());
        println!("subtitle tracks: {:?}", p.get_subtitle_tracks());
        println!("media-title: {:?}", p.get_media_title());
        assert!(p.get_display_size().is_some(), "no video size for DLNA stream");
        assert!(!p.get_audio_tracks().is_empty(), "no audio tracks for DLNA stream");
        assert_eq!(p.get_media_title().as_deref(), Some(video.title.as_str()));
    }

    /// Measure how long mpv needs until tracks/size are known, for real files:
    /// MPVG_TEST_FILES='/path/a.mkv|/path/b.mkv' cargo test --release engine_load_timing -- --ignored --nocapture
    #[test]
    #[ignore]
    fn engine_load_timing_live() {
        let Ok(files) = std::env::var("MPVG_TEST_FILES") else { return };
        let mut p = new_player();
        for f in files.split('|').filter(|f| !f.is_empty()) {
            let t = Instant::now();
            p.load_file(f, None).unwrap();
            let mut loaded_at = None;
            let mut size_at = None;
            while t.elapsed() < Duration::from_secs(20) && (loaded_at.is_none() || size_at.is_none()) {
                p.process_events();
                let started = true;
                for e in p.take_events() {
                    match e {
                        MpvEvent::FileLoaded if started => loaded_at = loaded_at.or(Some(t.elapsed())),
                        MpvEvent::EndFile { reason: EndFileReason::Error, error } => { println!("ERROR {:?}", error); loaded_at = Some(t.elapsed()); size_at = Some(t.elapsed()); }
                        _ => {}
                    }
                }
                if loaded_at.is_some() && size_at.is_none() && p.get_display_size().is_some() {
                    size_at = Some(t.elapsed());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            println!("{:>6.0}ms tracks ({} audio, {} sub) | {:>6.0}ms size {:?} | {}",
                     loaded_at.map(|d| d.as_secs_f64() * 1000.0).unwrap_or(-1.0),
                     p.get_audio_tracks().len(), p.get_subtitle_tracks().len(),
                     size_at.map(|d| d.as_secs_f64() * 1000.0).unwrap_or(-1.0), p.get_display_size(),
                     f.rsplit('/').next().unwrap_or(f));
        }
    }
}
