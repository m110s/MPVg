// src/settings.rs
use gio::prelude::*;
use gio::Settings as GioSettings;
//use glib::clone;

const SCHEMA_ID: &str = "io.github.ecotubehq.EcoTubeRs";
const WINDOW_STATE_SCHEMA: &str = "io.github.ecotubehq.EcoTubeRs.window-state";

#[derive(Debug, Clone)]
pub struct Settings {
    main: GioSettings,
    window_state: GioSettings,
}

impl Settings {
    pub fn new() -> Self {
        Self {
            main: GioSettings::new(SCHEMA_ID),
            window_state: GioSettings::new(WINDOW_STATE_SCHEMA),
        }
    }

    // Window state settings
    pub fn window_width(&self) -> i32 {
        self.window_state.int("width")
    }

    pub fn window_height(&self) -> i32 {
        self.window_state.int("height")
    }

    pub fn window_maximized(&self) -> bool {
        self.window_state.boolean("maximized")
    }

    pub fn set_window_size(&self, width: i32, height: i32) {
        let _ = self.window_state.set_int("width", width);
        let _ = self.window_state.set_int("height", height);
    }

    pub fn set_window_maximized(&self, maximized: bool) {
        let _ = self.window_state.set_boolean("maximized", maximized);
    }

    // Playlist settings
    pub fn playlist_visible(&self) -> bool {
        self.window_state.boolean("show-playlist")
    }

    pub fn set_playlist_visible(&self, visible: bool) {
        let _ = self.window_state.set_boolean("show-playlist", visible);
    }

    pub fn playlist_width(&self) -> i32 {
        self.window_state.int("playlist-width")
    }

    pub fn set_playlist_width(&self, width: i32) {
        let _ = self.window_state.set_int("playlist-width", width);
    }

    // Controls settings
    pub fn controls_visible(&self) -> bool {
        self.window_state.boolean("show-controls")
    }

    pub fn set_controls_visible(&self, visible: bool) {
        let _ = self.window_state.set_boolean("show-controls", visible);
    }

    // Volume settings
    pub fn volume(&self) -> f64 {
        self.window_state.double("volume")
    }

    pub fn set_volume(&self, volume: f64) {
        let _ = self.window_state.set_double("volume", volume.clamp(0.0, 1.0));
    }

    // Interface settings
    pub fn client_side_decorations(&self) -> bool {
        self.main.boolean("csd-enable")
    }

    pub fn dark_theme(&self) -> bool {
        self.main.boolean("dark-theme-enable")
    }

    pub fn floating_controls(&self) -> bool {
        self.main.boolean("always-use-floating-controls")
    }

    pub fn floating_header_bar(&self) -> bool {
        self.main.boolean("always-use-floating-header-bar")
    }

    pub fn autofit_video(&self) -> bool {
        self.main.boolean("autofit-enable")
    }

    pub fn draggable_video_area(&self) -> bool {
        self.main.boolean("draggable-video-area-enable")
    }

    pub fn autohide_cursor(&self) -> bool {
        self.main.boolean("always-autohide-cursor")
    }

    // MPV settings
    pub fn mpv_options(&self) -> String {
        self.main.string("mpv-options").to_string()
    }

    pub fn set_mpv_options(&self, options: &str) {
        let _ = self.main.set_string("mpv-options", options);
    }

    pub fn use_vulkan(&self) -> bool {
        self.main.boolean("mpv-use-vulkan")
    }

    // Video quality settings
    pub fn video_quality(&self) -> i32 {
        self.main.int("youtube-video-quality")
    }

    pub fn audio_quality(&self) -> i32 {
        self.main.int("youtube-audio-quality")
    }

    pub fn video_output(&self) -> i32 {
        self.main.int("youtube-video-output")
    }

    // Subtitle settings
    pub fn subtitle_font(&self) -> String {
        self.main.string("subtitle-font").to_string()
    }

    pub fn set_subtitle_font(&self, font: &str) {
        let _ = self.main.set_string("subtitle-font", font);
    }

    pub fn subtitle_size(&self) -> i32 {
        self.main.int("subtitle-size")
    }

    pub fn set_subtitle_size(&self, size: i32) {
        let _ = self.main.set_int("subtitle-size", size);
    }

    // MPV Default Config Options (for preferences UI)
    // These will be used to override defaults in MpvWrapper::initialize()

    pub fn mpv_hwdec(&self) -> String {
        // Default: "auto"
        self.main.string("mpv-hwdec").to_string()
    }

    pub fn set_mpv_hwdec(&self, value: &str) {
        let _ = self.main.set_string("mpv-hwdec", value);
    }

    pub fn mpv_video_sync(&self) -> String {
        // Default: "display-resample"
        self.main.string("mpv-video-sync").to_string()
    }

    pub fn set_mpv_video_sync(&self, value: &str) {
        let _ = self.main.set_string("mpv-video-sync", value);
    }

    pub fn mpv_autofit(&self) -> String {
        // Default: "70%"
        self.main.string("mpv-autofit").to_string()
    }

    pub fn set_mpv_autofit(&self, value: &str) {
        let _ = self.main.set_string("mpv-autofit", value);
    }

    pub fn mpv_geometry(&self) -> String {
        // Default: "100%:30%"
        self.main.string("mpv-geometry").to_string()
    }

    pub fn set_mpv_geometry(&self, value: &str) {
        let _ = self.main.set_string("mpv-geometry", value);
    }

    pub fn mpv_save_position_on_quit(&self) -> bool {
        // Default: true
        self.main.boolean("mpv-save-position-on-quit")
    }

    pub fn set_mpv_save_position_on_quit(&self, value: bool) {
        let _ = self.main.set_boolean("mpv-save-position-on-quit", value);
    }

    pub fn mpv_sub_font_size(&self) -> i32 {
        // Default: 44
        self.main.int("mpv-sub-font-size")
    }

    pub fn set_mpv_sub_font_size(&self, value: i32) {
        let _ = self.main.set_int("mpv-sub-font-size", value);
    }

    pub fn mpv_sub_font(&self) -> String {
        // Default: "Roboto"
        self.main.string("mpv-sub-font").to_string()
    }

    pub fn set_mpv_sub_font(&self, value: &str) {
        let _ = self.main.set_string("mpv-sub-font", value);
    }

    pub fn mpv_sub_shadow_offset(&self) -> f64 {
        // Default: 0.5
        self.main.double("mpv-sub-shadow-offset")
    }

    pub fn set_mpv_sub_shadow_offset(&self, value: f64) {
        let _ = self.main.set_double("mpv-sub-shadow-offset", value);
    }

    pub fn mpv_sub_border_size(&self) -> i32 {
        // Default: 3
        self.main.int("mpv-sub-border-size")
    }

    pub fn set_mpv_sub_border_size(&self, value: i32) {
        let _ = self.main.set_int("mpv-sub-border-size", value);
    }

    pub fn mpv_sub_codepage(&self) -> String {
        // Default: "windows-1250" (for Serbian characters)
        self.main.string("mpv-sub-codepage").to_string()
    }

    pub fn set_mpv_sub_codepage(&self, value: &str) {
        let _ = self.main.set_string("mpv-sub-codepage", value);
    }

    pub fn mpv_sub_margin_y(&self) -> i32 {
        // Default: 7
        self.main.int("mpv-sub-margin-y")
    }

    pub fn set_mpv_sub_margin_y(&self, value: i32) {
        let _ = self.main.set_int("mpv-sub-margin-y", value);
    }

    // Window sizing setting
    pub fn window_auto_size_scale(&self) -> f64 {
        // Default: 0.70 (70% of monitor size)
        let value = self.main.double("window-auto-size-scale");
        if value > 0.0 && value <= 1.0 {
            value
        } else {
            0.70 // Default fallback
        }
    }

    pub fn set_window_auto_size_scale(&self, value: f64) {
        let clamped = value.clamp(0.1, 1.0); // Allow 10%-100%
        let _ = self.main.set_double("window-auto-size-scale", clamped);
    }

    // DLNA settings
    #[cfg(feature = "dlna-support")]
    pub fn dlna_enabled(&self) -> bool {
        self.main.boolean("dlna-enable")
    }

    #[cfg(feature = "dlna-support")]
    pub fn dlna_auto_discover(&self) -> bool {
        self.main.boolean("dlna-auto-discover")
    }

    // Bind signals for settings changes
    /*
    pub fn connect_changed<F>(&self, callback: F)
    where
        F: Fn(&str) + 'static,
    {
        self.main.connect_changed(clone!(@strong callback => move |_, key| {
            callback(key);
        }));

        self.window_state.connect_changed(clone!(@strong callback => move |_, key| {
            callback(key);
        }));
    }
    */

    // Apply all pending changes
    pub fn apply(&self) {
        // GSettings automatically syncs, but we can force it if needed
        let _ = self.main.apply();
        let _ = self.window_state.apply();
    }
}


impl Default for Settings {
    fn default() -> Self {
        Self::new()
    }
}
