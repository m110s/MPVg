// PlayerWrapper - Adapter that wraps MpvWrapper to provide the same API as Player
use super::mpv_wrapper::MpvWrapper;
use libmpv_sys::*;
use std::ffi::{CString, CStr, c_void};
use std::ptr;

pub struct PlayerWrapper {
    mpv_wrapper: MpvWrapper,
    initialized: bool,
    has_render_context: bool,
    // Cached state
    paused: bool,
    // Force next render (set on resize/fullscreen to redraw paused frame)
    force_render: bool,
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
}

impl PlayerWrapper {
    pub fn new() -> Self {
        Self {
            mpv_wrapper: MpvWrapper::new().unwrap(),
            initialized: false,
            has_render_context: false,
            paused: true,
            force_render: false,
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

    pub fn get_mpv_wrapper_mut(&mut self) -> &mut MpvWrapper {
        &mut self.mpv_wrapper
    }

    pub fn has_render_context(&self) -> bool {
        self.has_render_context
    }

    /// Request a forced render on next frame (e.g., after resize/fullscreen toggle).
    /// This redraws the last MPV frame even when paused.
    pub fn request_render(&mut self) {
        self.force_render = true;
    }

    pub fn render_opengl(&mut self, _widget: &gtk::GLArea, width: i32, height: i32) -> Result<(), MpvEngineError> {
        let has_new_frame = self.mpv_wrapper.check_update();
        if has_new_frame || self.force_render {
            self.force_render = false;
            self.mpv_wrapper.render_frame(width, height);
        }
        Ok(())
    }

    pub fn load_file(&mut self, path: &str) -> Result<(), MpvEngineError> {
        // mpv_wrapper.load_file() unpauses before loadfile (Celluloid approach)
        self.mpv_wrapper.load_file(path)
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
    pub fn drain_events(&self) -> bool {
        self.mpv_wrapper.drain_events()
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
            let absolute = CString::new("absolute").unwrap();
            let args = [cmd.as_ptr(), time_str.as_ptr(), absolute.as_ptr(), ptr::null()];

            let rc = libmpv_sys::mpv_command_async(handle, 0, args.as_ptr() as *mut _);
            if rc < 0 {
                return Err(MpvEngineError(format!("set_time_pos failed: {}", rc)));
            }

            Ok(())
        }
    }

    pub fn get_duration(&self) -> f64 {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return 0.0;
            }

            let mut duration: f64 = 0.0;
            let rc = mpv_get_property(
                handle,
                CString::new("duration").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_DOUBLE,
                &mut duration as *mut _ as *mut c_void,
            );

            if rc == 0 {
                duration
            } else {
                0.0
            }
        }
    }

    pub fn is_paused(&self) -> bool {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return true;
            }

            let mut paused: i32 = 1;
            let rc = mpv_get_property(
                handle,
                CString::new("pause").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_FLAG,
                &mut paused as *mut _ as *mut c_void,
            );

            if rc == 0 {
                paused != 0
            } else {
                true
            }
        }
    }

    pub fn is_eof_reached(&self) -> bool {
        unsafe {
            let handle = self.mpv_wrapper.get_mpv_handle();
            if handle.is_null() {
                return false;
            }
            let mut eof: i32 = 0;
            let rc = mpv_get_property(
                handle,
                CString::new("eof-reached").unwrap().as_ptr(),
                mpv_format_MPV_FORMAT_FLAG,
                &mut eof as *mut _ as *mut c_void,
            );
            rc == 0 && eof != 0
        }
    }

    pub fn process_events(&mut self) -> bool {
        self.mpv_wrapper.drain_events()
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
