// src/config.rs - JSON configuration for MPVg settings
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use chrono::{DateTime, Utc};

const MAX_RECENT_FILES: usize = 10;
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecentFile {
    pub path: String,
    pub filename: String,
    pub folder: String,
    pub last_used: DateTime<Utc>,
}

impl RecentFile {
    pub fn new(path: String) -> Self {
        let path_obj = Path::new(&path);
        let filename = path_obj
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("")
            .to_string();
        let folder = path_obj
            .parent()
            .and_then(|p| p.to_str())
            .unwrap_or("")
            .to_string();

        RecentFile {
            path,
            filename,
            folder,
            last_used: Utc::now(),
        }
    }

    pub fn matches_search(&self, query: &str) -> bool {
        if query.is_empty() {
            return true;
        }
        let query_lower = query.to_lowercase();
        self.filename.to_lowercase().contains(&query_lower) ||
        self.folder.to_lowercase().contains(&query_lower)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DlnaConfig {
    pub default_server_url: String,
    pub default_server_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub dlna: Option<DlnaConfig>,
    #[serde(default = "default_true")]
    pub save_position_on_quit: bool,

    // Video settings
    #[serde(default = "default_hwdec")]
    pub hwdec: String,
    #[serde(default = "default_video_sync")]
    pub video_sync: String,
    #[serde(default)]
    pub deinterlace: bool,
    #[serde(default = "default_video_aspect")]
    pub video_aspect: String,
    #[serde(default = "default_scale")]
    pub scale: String,

    // Subtitle settings
    #[serde(default = "default_sub_font")]
    pub sub_font: String,
    #[serde(default = "default_sub_font_size")]
    pub sub_font_size: i32,
    /// mpv `sub-scale` in percent (100 = 1.0). Multiplies sub-font-size for text subs and
    /// also scales ASS/SSA dialogue (sub-ass-override=scale, mpv default), unlike sub-font-size
    #[serde(default = "default_sub_scale")]
    pub sub_scale: i32,
    #[serde(default = "default_sub_border_size")]
    pub sub_border_size: f64,
    #[serde(default = "default_sub_shadow_offset")]
    pub sub_shadow_offset: f64,
    #[serde(default = "default_sub_margin_y")]
    pub sub_margin_y: i32,
    #[serde(default = "default_sub_codepage")]
    pub sub_codepage: String,
    #[serde(default)]
    pub sub_bold: bool,
    #[serde(default)]
    pub sub_italic: bool,
    #[serde(default = "default_sub_border_style")]
    pub sub_border_style: String,

    // UI settings
    #[serde(default)]
    pub time_remaining_mode: bool,  // false = duration, true = remaining time
    #[serde(default)]
    pub video_area_draggable: bool,  // false = disabled, true = left-click drag to move window
    #[serde(default = "default_ui_auto_hide_delay")]
    pub ui_auto_hide_delay: f64,  // Seconds of inactivity before hiding UI (0.5-9.0)
    #[serde(default = "default_repeat_mode")]
    pub repeat_mode: String,  // "stop", "repeat", "continuous"
    #[serde(default = "default_true")]
    pub auto_resize_window: bool,  // Resize window when loading new video
    #[serde(default = "default_window_scale")]
    pub window_scale: i32,  // Window size as % of monitor resolution (40-100)
    #[serde(default = "default_bar_opacity")]
    pub bar_opacity: i32,  // Floating bars opacity 30-100% (step 10)
    #[serde(default)]
    pub edge_to_edge_bars: bool,  // Full transparency: edge-to-edge bars with gradient shadow
    #[serde(default = "default_popover_opacity")]
    pub popover_opacity: i32,  // Popover background opacity 30-100% (step 10)
    #[serde(default = "default_true")]
    pub show_dlna_button: bool,  // Show DLNA button in header bar
    #[serde(default = "default_true")]
    pub show_recent_button: bool,  // Show Recent button in header bar

    // Recent files
    #[serde(default)]
    pub recent_files: Vec<RecentFile>,

    // Bookmark folders
    #[serde(default)]
    pub bookmark_folders: Vec<String>,
}

fn default_true() -> bool { true }
// Windows: mpv picks D3D11VA / NVDEC itself; Linux: VAAPI (AMD/Intel)
fn default_hwdec() -> String { if cfg!(windows) { "auto".into() } else { "vaapi".into() } }
fn default_video_sync() -> String { "display-resample".into() }
fn default_sub_font() -> String { if cfg!(windows) { "Segoe UI".into() } else { "Roboto".into() } }
fn default_sub_font_size() -> i32 { 44 }
fn default_sub_scale() -> i32 { 100 }
fn default_sub_border_size() -> f64 { 3.0 }
fn default_sub_shadow_offset() -> f64 { 0.5 }
fn default_sub_margin_y() -> i32 { 7 }
fn default_sub_codepage() -> String { "windows-1250".into() }
fn default_scale() -> String { "lanczos".into() }
fn default_video_aspect() -> String { "-1".into() }
fn default_sub_border_style() -> String { "outline-and-shadow".into() }
fn default_ui_auto_hide_delay() -> f64 { 3.0 }
fn default_repeat_mode() -> String { "stop".into() }
fn default_window_scale() -> i32 { 80 }
fn default_bar_opacity() -> i32 { 80 }
fn default_popover_opacity() -> i32 { 65 }

impl Default for Config {
    fn default() -> Self {
        Config {
            dlna: None,
            save_position_on_quit: true,
            hwdec: default_hwdec(),
            video_sync: default_video_sync(),
            deinterlace: false,
            video_aspect: default_video_aspect(),
            scale: default_scale(),
            sub_font: default_sub_font(),
            sub_font_size: default_sub_font_size(),
            sub_scale: default_sub_scale(),
            sub_border_size: default_sub_border_size(),
            sub_shadow_offset: default_sub_shadow_offset(),
            sub_margin_y: default_sub_margin_y(),
            sub_codepage: default_sub_codepage(),
            sub_bold: false,
            sub_italic: false,
            sub_border_style: default_sub_border_style(),
            time_remaining_mode: false,
            video_area_draggable: false,
            ui_auto_hide_delay: default_ui_auto_hide_delay(),
            repeat_mode: default_repeat_mode(),
            auto_resize_window: true,
            window_scale: default_window_scale(),
            bar_opacity: default_bar_opacity(),
            edge_to_edge_bars: false,
            popover_opacity: default_popover_opacity(),
            show_dlna_button: true,
            show_recent_button: true,
            recent_files: Vec::new(),
            bookmark_folders: Vec::new(),
        }
    }
}

impl Config {
    /// Get the config file path: ~/.config/mpvg/config.json
    pub fn config_path() -> PathBuf {
        let mut path = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
        path.push("mpvg");
        fs::create_dir_all(&path).ok(); // Create directory if it doesn't exist
        path.push("config.json");
        path
    }

    /// Load config from JSON file
    pub fn load() -> Self {
        let path = Self::config_path();
        if let Ok(contents) = fs::read_to_string(&path) {
            // Try to load with new format first
            if let Ok(config) = serde_json::from_str::<Config>(&contents) {
                println!("Loaded config from: {}", path.display());
                return config;
            }

        }
        println!("Using default config (file not found or invalid)");
        Config::default()
    }

    /// Save config to JSON file
    pub fn save(&self) -> Result<(), Box<dyn std::error::Error>> {
        let path = Self::config_path();
        let json = serde_json::to_string_pretty(self)?;
        fs::write(&path, json)?;
        println!("Saved config to: {}", path.display());
        Ok(())
    }

    /// Get DLNA default server
    pub fn get_dlna_server(&self) -> Option<(String, String)> {
        self.dlna.as_ref().map(|d| (d.default_server_url.clone(), d.default_server_name.clone()))
    }

    /// Set DLNA default server
    pub fn set_dlna_server(&mut self, url: String, name: String) {
        self.dlna = Some(DlnaConfig {
            default_server_url: url,
            default_server_name: name,
        });
    }

    /// Add file to recent files list (removes duplicates, limits to MAX_RECENT_FILES)
    pub fn add_recent_file(&mut self, path: String) {
        // Remove if already exists
        self.recent_files.retain(|f| f.path != path);

        // Insert at front
        self.recent_files.insert(0, RecentFile::new(path));

        // Truncate to max
        if self.recent_files.len() > MAX_RECENT_FILES {
            self.recent_files.truncate(MAX_RECENT_FILES);
        }
    }

    /// Remove file from recent files list
    pub fn remove_recent_file(&mut self, path: &str) {
        self.recent_files.retain(|f| f.path != path);
    }

    /// Clear all recent files
    pub fn clear_recent_files(&mut self) {
        self.recent_files.clear();
    }

    /// Get recent files (returns clone to avoid borrow issues)
    pub fn get_recent_files(&self) -> Vec<RecentFile> {
        self.recent_files.clone()
    }

    /// Add bookmark folder
    pub fn add_bookmark_folder(&mut self, path: String) {
        if !self.bookmark_folders.contains(&path) {
            self.bookmark_folders.push(path);
        }
    }

    /// Remove bookmark folder
    pub fn remove_bookmark_folder(&mut self, path: &str) {
        self.bookmark_folders.retain(|f| f != path);
    }
}
