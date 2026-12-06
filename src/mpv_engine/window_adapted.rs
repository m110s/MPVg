// window_adapted.rs - Original window.rs using PlayerWrapper (MpvWrapper engine)
use crate::styles::generate_css;
use crate::dlna::{DlnaClient, DlnaItem, DlnaServer};
use crate::config::Config;
use gtk::prelude::*;
use gtk::{gio, glib};
use libadwaita as adw;
use libadwaita::prelude::*;
use std::rc::Rc;
use std::cell::{Cell, RefCell};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::process::Command;
use super::player_wrapper::PlayerWrapper as Player;
use super::mpv_wrapper::{EndFileReason, MpvEvent};
use super::thumbnailer::{Thumb, Thumbnailer};

const APP_ID: &str = "io.github.m110s.MPVg";

fn format_time(seconds: f64, show_hours: bool) -> String {
    let total_secs = seconds as i32;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if show_hours {
        format!("{:01}:{:02}:{:02}", h, m, s)
    } else {
        format!("{:02}:{:02}", m, s)
    }
}

const VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "mkv", "avi", "webm", "mov", "flv", "wmv", "m4v", "ts", "mpg", "mpeg", "3gp", "ogv",
];

/// Find the next video file in the same folder, sorted alphabetically (case-insensitive).
/// Returns None if current file is the last or only video in the folder.
fn find_next_video_in_folder(current: &std::path::Path) -> Option<String> {
    let parent = current.parent()?;
    let current_name = current.file_name()?.to_str()?;

    let mut videos: Vec<String> = std::fs::read_dir(parent)
        .ok()?
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let path = e.path();
            if !path.is_file() {
                return None;
            }
            let ext = path.extension()?.to_str()?.to_lowercase();
            if VIDEO_EXTENSIONS.contains(&ext.as_str()) {
                Some(path.to_string_lossy().to_string())
            } else {
                None
            }
        })
        .collect();

    videos.sort_by(|a, b| {
        let a_name = std::path::Path::new(a).file_name().unwrap_or_default().to_str().unwrap_or("");
        let b_name = std::path::Path::new(b).file_name().unwrap_or_default().to_str().unwrap_or("");
        a_name.to_lowercase().cmp(&b_name.to_lowercase())
    });

    let current_idx = videos.iter().position(|v| {
        std::path::Path::new(v).file_name().and_then(|n| n.to_str()) == Some(current_name)
    })?;

    if current_idx + 1 < videos.len() {
        Some(videos[current_idx + 1].clone())
    } else {
        None
    }
}

/// Header popovers (Open, DLNA) size to their content within this range.
const POPOVER_MIN_WIDTH: i32 = 220;
const POPOVER_MAX_WIDTH: i32 = 450;
/// Max natural width of list item labels in chars (actual width is clamped by POPOVER_MAX_WIDTH).
const POPOVER_LABEL_CHARS: i32 = 60;

/// Hide the button's tooltip while its popover is open (otherwise the tooltip stays
/// on top of the popover), and restore it when the popover closes.
/// `set_tooltip_text(None)` triggers a tooltip query, which hides an already visible tooltip.
fn hide_tooltip_while_open(button: &impl IsA<gtk::Widget>, popover: &gtk::Popover) {
    let button = button.clone().upcast::<gtk::Widget>();
    let saved: Rc<RefCell<Option<glib::GString>>> = Rc::new(RefCell::new(None));
    popover.connect_show({
        let button = button.clone();
        let saved = saved.clone();
        move |_| {
            if let Some(text) = button.tooltip_text() {
                *saved.borrow_mut() = Some(text);
                button.set_tooltip_text(None);
            }
        }
    });
    popover.connect_closed(move |_| {
        if let Some(text) = saved.borrow_mut().take() {
            button.set_tooltip_text(Some(&text));
        }
    });
}

/// Seekbar preview thumbnail width (logical pixels)
const THUMB_WIDTH: i32 = 256;

/// Diagnostics (MPVG_DEBUG_SLOW): prints when a main-thread section took longer than 15ms.
/// `let _g = SlowGuard::new("name");` at the start of a callback.
struct SlowGuard(&'static str, std::time::Instant);
impl SlowGuard {
    fn new(name: &'static str) -> Self { SlowGuard(name, std::time::Instant::now()) }
}
impl Drop for SlowGuard {
    fn drop(&mut self) {
        static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if *ON.get_or_init(|| std::env::var("MPVG_DEBUG_SLOW").is_ok()) {
            let ms = self.1.elapsed().as_secs_f64() * 1000.0;
            if ms > 15.0 {
                println!("SLOW {}: {:.0}ms", self.0, ms);
            }
        }
    }
}

/// True if the pointer is currently over one of `widgets` (or their children) in `window`.
/// Asks GDK for the real pointer position instead of tracking enter/leave: crossing events are
/// lost when a widget/popover/dialog disappears under the pointer, leaving a stale "over UI" state.
/// On Wayland `device_position` returns None when the pointer is not over the window surface
/// (e.g. over a popover — callers treat visible popovers separately — or outside the window).
fn pointer_over_any(window: &adw::ApplicationWindow, widgets: &[&gtk::Widget]) -> bool {
    let Some(surface) = window.surface() else { return false };
    let Some(pointer) = gtk::prelude::WidgetExt::display(window).default_seat().and_then(|s| s.pointer()) else {
        return false;
    };
    let Some((sx, sy, _)) = surface.device_position(&pointer) else { return false };
    // Surface coordinates include client-side shadow margins; convert to window coordinates
    let (tx, ty) = window.surface_transform();
    let Some(target) = window.pick(sx - tx, sy - ty, gtk::PickFlags::DEFAULT) else { return false };
    widgets.iter().any(|w| target == **w || target.is_ancestor(*w))
}

/// Diagnostics: render the window (exactly what is on screen, incl. the video frame)
/// to a PNG. Enabled only via MPVG_DEBUG_SNAPSHOT_DIR (GNOME blocks external screenshots).
fn save_window_snapshot(window: &adw::ApplicationWindow, path: &std::path::Path) {
    let (w, h) = (window.width(), window.height());
    let target: gtk::Widget = window.content().unwrap_or_else(|| window.clone().upcast());
    let paintable = gtk::WidgetPaintable::new(Some(&target));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(snapshot.upcast_ref::<gtk::gdk::Snapshot>(), w as f64, h as f64);
    let Some(node) = snapshot.to_node() else {
        eprintln!("DEBUG snapshot: empty render node ({}x{}, mapped {})", w, h, window.is_mapped());
        return;
    };
    let Some(renderer) = window.renderer() else {
        eprintln!("DEBUG snapshot: no renderer");
        return;
    };
    let texture = renderer.render_texture(&node, None);
    match texture.save_to_png(path) {
        Ok(()) => println!("DEBUG snapshot {} ({}x{} window)", path.display(), w, h),
        Err(e) => eprintln!("DEBUG snapshot failed: {}", e),
    }
}

/// Diagnostics: render a widget (e.g. an open popover, which is its own surface) to a PNG
fn save_widget_snapshot(widget: &impl IsA<gtk::Widget>, path: &std::path::Path) {
    let widget = widget.as_ref();
    let (w, h) = (widget.width(), widget.height());
    let paintable = gtk::WidgetPaintable::new(Some(widget));
    let snapshot = gtk::Snapshot::new();
    paintable.snapshot(snapshot.upcast_ref::<gtk::gdk::Snapshot>(), w as f64, h as f64);
    let (Some(node), Some(native)) = (snapshot.to_node(), widget.native()) else {
        eprintln!("DEBUG widget snapshot: nothing to render ({}x{})", w, h);
        return;
    };
    let Some(renderer) = native.renderer() else { return };
    match renderer.render_texture(&node, None).save_to_png(path) {
        Ok(()) => println!("DEBUG widget snapshot {} ({}x{})", path.display(), w, h),
        Err(e) => eprintln!("DEBUG widget snapshot failed: {}", e),
    }
}

/// Empty-state text in track menus (same style as "No recent files")
fn empty_menu_label(text: &str) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("dim-label");
    label.set_margin_top(8);
    label.set_margin_bottom(8);
    label.set_margin_start(8);
    label.set_margin_end(8);
    label
}

/// Audio/subtitle menu row: radio button whose label is its CHILD, so the whole row is clickable
/// (a separate label next to the button only reacted to clicks on the circle). Bold like the
/// header popover lists, ellipsized for long titles.
fn track_check_button(text: &str, tooltip: Option<&str>) -> gtk::CheckButton {
    let label = gtk::Label::new(Some(text));
    label.add_css_class("heading");
    label.set_xalign(0.0);
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_max_width_chars(26);
    label.set_tooltip_text(Some(tooltip.unwrap_or(text)));
    let btn = gtk::CheckButton::new();
    btn.set_child(Some(&label));
    btn.add_css_class("track-row");
    btn
}

/// Wrap content_box in ScrolledWindow if it has many children, or set directly on popover
fn wrap_popover_content(popover: &gtk::Popover, content_box: &gtk::Box, max_height: i32) {
    let mut count = 0;
    let mut child = content_box.first_child();
    while let Some(c) = child {
        count += 1;
        child = c.next_sibling();
    }
    // Detach content_box from its current parent (either popover directly or a ScrolledWindow)
    // First check if content_box is inside a ScrolledWindow
    if let Some(parent) = content_box.parent() {
        if let Ok(scroll) = parent.clone().downcast::<gtk::ScrolledWindow>() {
            // content_box is inside ScrolledWindow — remove it from scroll first
            scroll.set_child(None::<&gtk::Widget>);
            // Now remove the scroll from popover
            popover.set_child(None::<&gtk::Widget>);
        } else {
            // content_box is direct child of popover
            popover.set_child(None::<&gtk::Widget>);
        }
    }
    if count > 10 {
        let scroll = gtk::ScrolledWindow::new();
        scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scroll.set_propagate_natural_width(true);
        scroll.set_propagate_natural_height(true);
        scroll.set_max_content_height(max_height);
        scroll.set_child(Some(content_box));
        popover.set_child(Some(&scroll));
    } else {
        popover.set_child(Some(content_box));
    }
}

/// Helper function to find parent ListBox by walking up widget tree
fn find_parent_listbox(widget: &gtk::Widget) -> Option<gtk::ListBox> {
    let mut current = Some(widget.clone());
    while let Some(w) = current {
        if let Ok(listbox) = w.clone().downcast::<gtk::ListBox>() {
            return Some(listbox);
        }
        current = w.parent();
    }
    None
}

/// Recursive search helper function for DLNA
fn recursive_search_helper(
    client: &DlnaClient,
    object_id: &str,
    query: &str,
    current_depth: i32,
    max_depth: i32,
    current_path: &str,
    search_active: &Rc<RefCell<bool>>,
) -> Vec<(DlnaItem, String)> {
    // Check if search was cancelled (popover closed)
    if !*search_active.borrow() {
        return vec![];
    }

    let mut results = vec![];

    // Browse current folder
    let items = match client.browse(object_id, 0) {
        Ok(items) => items,
        Err(_) => return results,
    };

    let query_lower = query.to_lowercase();

    for item in items {
        // Check if search was cancelled
        if !*search_active.borrow() {
            return vec![];
        }

        // Check if item matches query
        if item.title.to_lowercase().contains(&query_lower) {
            results.push((item.clone(), current_path.to_string()));
        }

        // Recurse into subfolders if within depth limit
        if item.is_container && current_depth < max_depth {
            let sub_path = if current_path.is_empty() {
                item.title.clone()
            } else {
                format!("{} / {}", current_path, item.title)
            };

            // Recursive call
            let sub_results = recursive_search_helper(
                client,
                &item.id,
                query,
                current_depth + 1,
                max_depth,
                &sub_path,
                search_active,
            );
            results.extend(sub_results);
        }
    }

    results
}

/// Video display size from ffprobe — used ONLY to size the window before it is shown
/// (file passed on the command line). Everything else (tracks, later resizes) comes from mpv.
#[derive(Debug, Clone)]
struct VideoMetadata {
    pub width: i32,
    pub height: i32,
}

/// Display size of the first real video stream: sample aspect ratio applied (anamorphic
/// DVD/TV) and rotation metadata applied (phone videos). Single ffprobe call, JSON output.
/// Returns None if ffprobe is missing (e.g. Flatpak) or the file has no video.
fn get_video_metadata_ffprobe(path: &str) -> Option<VideoMetadata> {
    let output = Command::new("ffprobe")
        .args(&[
            "-v", "error",
            "-select_streams", "v",
            "-show_entries", "stream=width,height,sample_aspect_ratio:stream_disposition=attached_pic:stream_side_data=rotation:stream_tags=rotate",
            "-of", "json",
            path,
        ])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let json: serde_json::Value = serde_json::from_slice(&output.stdout).ok()?;
    parse_ffprobe_display_size(&json)
}

fn parse_ffprobe_display_size(json: &serde_json::Value) -> Option<VideoMetadata> {
    let stream = json.get("streams")?.as_array()?.iter().find(|s| {
        // Skip cover art (attached pictures are "video" streams too)
        s.pointer("/disposition/attached_pic").and_then(|v| v.as_i64()).unwrap_or(0) == 0
            && s.get("width").and_then(|v| v.as_i64()).unwrap_or(0) > 0
    })?;
    let w = stream.get("width")?.as_i64()? as f64;
    let h = stream.get("height")?.as_i64()? as f64;

    // Sample aspect ratio "num:den" ("0:1" / missing = square pixels)
    let sar = stream.get("sample_aspect_ratio").and_then(|v| v.as_str()).and_then(|s| {
        let (n, d) = s.split_once(':')?;
        let (n, d) = (n.parse::<f64>().ok()?, d.parse::<f64>().ok()?);
        if n > 0.0 && d > 0.0 { Some(n / d) } else { None }
    }).unwrap_or(1.0);
    // Same convention as mpv (dwidth/dheight): enlarge the smaller dimension, never shrink
    // (SAR > 1 → wider; SAR < 1 → taller, e.g. 3840x2148 @ 179:180 → 3840x2160)
    let (mut dw, mut dh) = if sar >= 1.0 {
        ((w * sar).round() as i32, h as i32)
    } else {
        (w as i32, (h / sar).round() as i32)
    };

    let rotation = stream.get("side_data_list").and_then(|l| l.as_array())
        .and_then(|l| l.iter().find_map(|sd| sd.get("rotation").and_then(|r| r.as_f64())))
        .or_else(|| stream.pointer("/tags/rotate").and_then(|r| r.as_str()).and_then(|r| r.parse::<f64>().ok()))
        .unwrap_or(0.0);
    if (rotation.round() as i64).rem_euclid(180) == 90 {
        std::mem::swap(&mut dw, &mut dh);
    }
    Some(VideoMetadata { width: dw, height: dh })
}

pub fn run() -> gtk::glib::ExitCode {
    env_logger::init();
    println!("Starting MPVg Player");

    gtk::init().expect("Failed to initialize GTK");
    adw::init().expect("Failed to initialize libadwaita");

    // Force dark theme globally (affects all windows including dialogs)
    if let Some(display) = gtk::gdk::Display::default() {
        let style_manager = adw::StyleManager::for_display(&display);
        style_manager.set_color_scheme(adw::ColorScheme::ForceDark);
    }

    let app = adw::Application::new(Some(APP_ID), gio::ApplicationFlags::HANDLES_OPEN);

    // Load configuration from JSON file
    let config: Rc<RefCell<Config>> = Rc::new(RefCell::new(Config::load()));

    // Store the file to open (if opened via double-click) and its metadata
    let file_to_open: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
    let video_metadata: Rc<RefCell<Option<VideoMetadata>>> = Rc::new(RefCell::new(None));

    app.connect_open({
        let file_to_open = file_to_open.clone();
        let video_metadata = video_metadata.clone();
        move |app, files, _hint| {
            // Store the first file path
            if let Some(file) = files.first() {
                // Local file → path; network URL (mpvg http://...) → URI as-is for mpv
                let source = file.path().map(|p| p.to_string_lossy().to_string())
                    .or_else(|| {
                        let uri = file.uri().to_string();
                        let scheme = uri.split(':').next().unwrap_or("").to_lowercase();
                        ["http", "https", "rtsp", "rtmp", "smb", "ftp"].contains(&scheme.as_str()).then_some(uri)
                    });
                if let Some(path_str) = source {
                    println!("File to open: {:?}", path_str);

                    // Check if window already exists (single instance mode)
                    if app.active_window().is_some() {
                        // Window exists — use custom action to load file in existing window
                        println!("Single instance: loading file in existing window: {}", path_str);
                        app.activate_action("load-file", Some(&path_str.to_variant()));
                    } else {
                        // First launch — read display size with ffprobe BEFORE opening the window,
                        // so it appears at the right size (no resize flicker)
                        // (local files only — probing a URL would block on the network)
                        let metadata = if path_str.contains("://") { None } else { get_video_metadata_ffprobe(&path_str) };
                        if let Some(ref meta) = metadata {
                            println!("Video display size from ffprobe: {}x{}", meta.width, meta.height);
                        } else {
                            println!("Could not read video size from ffprobe (window will resize when mpv knows it)");
                        }
                        // Store file and metadata for realize callback
                        *video_metadata.borrow_mut() = metadata;
                        *file_to_open.borrow_mut() = Some(path_str);
                        app.activate();
                    }
                }
            }
        }
    });

    app.connect_activate({
        let file_to_open = file_to_open.clone();
        let video_metadata = video_metadata.clone();
        move |app| {
            // Single instance: if window already exists, just present it
            if let Some(window) = app.active_window() {
                window.present();
                return;
            }

            let window = adw::ApplicationWindow::new(app);
            window.set_title(Some("MPVg Player"));

            // Calculate initial window size based on video dimensions (if available)
            let (initial_width, initial_height) = if let Some(ref metadata) = *video_metadata.borrow() {
                let video_width = metadata.width;
                let video_height = metadata.height;
                // Get default display to calculate window size
                let display = gtk::gdk::Display::default().expect("Could not get default display");

                // Get primary monitor (or first monitor)
                let monitor = if let Some(mon) = display.monitors().item(0) {
                    mon.downcast::<gtk::gdk::Monitor>().ok()
                } else {
                    None
                };

                if let Some(monitor) = monitor {
                    let geometry = monitor.geometry();
                    let window_scale = config.borrow().window_scale as f64 / 100.0;

                    let max_width = (geometry.width() as f64 * window_scale) as i32;
                    let max_height = (geometry.height() as f64 * window_scale) as i32;

                    // Scale video to fill window_scale % of monitor (both up and down)
                    let scale = (max_width as f64 / video_width as f64)
                        .min(max_height as f64 / video_height as f64);
                    let target_width = (video_width as f64 * scale) as i32;
                    let target_height = (video_height as f64 * scale) as i32;
                    println!("Initial window scaled to {}% of monitor {}x{}: video {}x{} -> window {}x{}",
                             (window_scale * 100.0) as i32,
                             geometry.width(), geometry.height(),
                             video_width, video_height, target_width, target_height);

                    (target_width, target_height)
                } else {
                    (1280, 720) // Fallback
                }
            } else {
                (1280, 720) // Default size if no video dimensions available
            };

            window.set_default_size(initial_width, initial_height);

            let player = Rc::new(RefCell::new(Player::new()));
            let has_video = Rc::new(RefCell::new(false)); // Track if video is loaded
            // Flag: video loaded, waiting for first frame before showing video widget
            // Prevents stale frame flash when loading after stop
            let pending_video_show = Rc::new(Cell::new(false));

            // Screen saver / suspend inhibit cookie (0 = not inhibited)
            let inhibit_cookie: Rc<Cell<u32>> = Rc::new(Cell::new(0));
            // Set on window close-request: periodic timers stop (mpv is shut down, window destroyed)
            let closing: Rc<Cell<bool>> = Rc::new(Cell::new(false));

            // Chapter times for keyboard navigation
            let chapter_times: Rc<RefCell<Vec<f64>>> = Rc::new(RefCell::new(Vec::new()));
            // Chapter info (time, title) for hover popover
            let chapter_list: Rc<RefCell<Vec<(f64, Option<String>)>>> = Rc::new(RefCell::new(Vec::new()));

            // DLNA client for browsing media servers
            let dlna_client = Rc::new(RefCell::new(
                DlnaClient::new().expect("Failed to create DLNA client")
            ));
            let dlna_server: Rc<RefCell<Option<DlnaServer>>> = Rc::new(RefCell::new(None));

        // Store track box and popover references for later population
        let subtitle_box_ref: Rc<RefCell<Option<gtk::Box>>> = Rc::new(RefCell::new(None));
        let subtitle_popover_ref: Rc<RefCell<Option<gtk::Popover>>> = Rc::new(RefCell::new(None));
        let audio_box_ref: Rc<RefCell<Option<gtk::Box>>> = Rc::new(RefCell::new(None));
        let audio_popover_ref: Rc<RefCell<Option<gtk::Popover>>> = Rc::new(RefCell::new(None));
        let volume_popover_ref: Rc<RefCell<Option<gtk::Popover>>> = Rc::new(RefCell::new(None));
        let dlna_popover_ref: Rc<RefCell<Option<gtk::Popover>>> = Rc::new(RefCell::new(None));
        let recent_popover_ref: Rc<RefCell<Option<gtk::Popover>>> = Rc::new(RefCell::new(None));
        let menu_popover_ref: Rc<RefCell<Option<gtk::Popover>>> = Rc::new(RefCell::new(None));
        let open_popover_ref: Rc<RefCell<Option<gtk::Popover>>> = Rc::new(RefCell::new(None));

        // Timer SourceIds for cancelling pending populate timers on new file load
        let subtitle_populate_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let audio_populate_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        // Window sizing per file: set by start_playback; the window is resized at FileLoaded
        // (container size) and verified at the first PlaybackRestart (decoded size)
        let resize_pending: Rc<Cell<bool>> = Rc::new(Cell::new(false));
        let size_check_pending: Rc<Cell<bool>> = Rc::new(Cell::new(false));
        let applied_size: Rc<Cell<Option<(i64, i64)>>> = Rc::new(Cell::new(None));

        // Resize the window to the video's display size (aspect corrected + rotated, from mpv).
        // Window fills `window_scale`% of the monitor (scales both up and down).
        let resize_window_to_video: Rc<dyn Fn(i64, i64)> = Rc::new({
            let window = window.clone();
            let config = config.clone();
            move |video_width: i64, video_height: i64| {
                if !config.borrow().auto_resize_window || video_width <= 0 || video_height <= 0 {
                    return;
                }
                // Resizing a fullscreen/maximized window would only take effect later and surprise the user
                if window.is_fullscreen() || window.is_maximized() {
                    println!("Resize skipped (fullscreen/maximized): video {}x{}", video_width, video_height);
                    return;
                }
                let window_scale = config.borrow().window_scale as f64 / 100.0;
                use gtk::prelude::RootExt;
                let display = RootExt::display(&window);
                let Some(surface) = window.surface() else { return };
                let Some(monitor) = display.monitor_at_surface(&surface) else { return };
                let geometry = monitor.geometry();
                let max_width = geometry.width() as f64 * window_scale;
                let max_height = geometry.height() as f64 * window_scale;
                // Scale video to fill window_scale % of monitor (both up and down)
                let scale = (max_width / video_width as f64).min(max_height / video_height as f64);
                let target_width = (video_width as f64 * scale).round() as i32;
                let target_height = (video_height as f64 * scale).round() as i32;
                println!("Window scaled to {}% of monitor {}x{}: video {}x{} -> window {}x{}",
                         (window_scale * 100.0) as i32,
                         geometry.width(), geometry.height(),
                         video_width, video_height, target_width, target_height);
                // Force resize on Wayland: set_resizable(false) forces compositor
                // to use our size. Stays false — compositor caches user-resize
                // and reverts on set_resizable(true).
                window.set_resizable(false);
                window.set_default_size(target_width, target_height);
            }
        });

        // mpv cannot query the display refresh rate through the render API. Without it,
        // display-sync modes (video-sync=display-resample, the default) silently fall back to
        // audio sync. Tell mpv the refresh rate of the monitor the window is on.
        let last_display_mhz: Rc<Cell<i32>> = Rc::new(Cell::new(0));
        let update_display_fps: Rc<dyn Fn()> = Rc::new({
            let window = window.clone();
            let player = player.clone();
            let last_display_mhz = last_display_mhz.clone();
            move || {
                use gtk::prelude::RootExt;
                let Some(surface) = window.surface() else { return };
                let Some(monitor) = RootExt::display(&window).monitor_at_surface(&surface) else { return };
                let mhz = monitor.refresh_rate();
                if mhz <= 0 || mhz == last_display_mhz.get() {
                    return;
                }
                if let Ok(p) = player.try_borrow() {
                    // Only once mpv exists (otherwise the value would be lost)
                    if p.has_render_context() {
                        let fps = format!("{:.3}", mhz as f64 / 1000.0);
                        p.set_property_string("display-fps-override", &fps);
                        last_display_mhz.set(mhz);
                        println!("Display refresh rate for mpv: {} Hz", fps);
                    }
                }
            }
        });

        // Function to update title from video metadata
        let title_label_ref: Rc<RefCell<Option<gtk::Label>>> = Rc::new(RefCell::new(None));
        // Called on mpv's FileLoaded event, when media-title/filename are valid
        let update_title = {
            let player = player.clone();
            let title_label_ref = title_label_ref.clone();
            Rc::new(move || {
                if let (Ok(p), Some(label)) = (player.try_borrow(), title_label_ref.borrow().as_ref()) {
                    // Try to get media-title from metadata first
                    let title = if let Some(media_title) = p.get_media_title() {
                        // Check if media_title is just the filename (MPV default behavior)
                        if let Some(filename) = p.get_filename() {
                            if media_title == filename {
                                // Strip extension from filename
                                std::path::Path::new(&filename)
                                    .file_stem()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or(&filename)
                                    .to_string()
                            } else {
                                // Use explicit media-title from metadata (or forced DLNA title)
                                media_title
                            }
                        } else {
                            media_title
                        }
                    } else if let Some(filename) = p.get_filename() {
                        // Fallback to filename without extension
                        std::path::Path::new(&filename)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or(&filename)
                            .to_string()
                    } else {
                        "MPVg Player".to_string()
                    };

                    label.set_text(&title);
                }
            })
        };

        // Track menus are rebuilt from mpv's track-list (the single source of truth) whenever mpv
        // reports TracksChanged: file loaded, external subtitle auto-loaded or added, file switched.
        // Works the same for local files, network shares and DLNA streams (no ffprobe needed).

        let track_label_text = |track: &super::player_wrapper::Track| -> String {
            // External file: mpv's title is just the leftover of the file name (e.g. "srt")
            // (the full file name is shown as tooltip)
            if let Some(file) = &track.external_filename {
                let ext = file.rsplit('.').next().unwrap_or("");
                let title = track.title.as_deref().filter(|t| !t.eq_ignore_ascii_case(ext) && !t.is_empty());
                return match (title, &track.lang) {
                    (Some(t), Some(lang)) => format!("{} ({})", t, lang),
                    (Some(t), None) => t.to_string(),
                    (None, Some(lang)) => format!("External ({})", lang),
                    (None, None) => format!("External ({})", ext.to_uppercase()),
                };
            }
            match (&track.title, &track.lang) {
                (Some(title), Some(lang)) => format!("{} ({})", title, lang),
                (Some(title), None) => title.clone(),
                (None, Some(lang)) => format!("Track {} ({})", track.id, lang),
                (None, None) => format!("Track {}", track.id),
            }
        };

        let populate_subtitle_tracks = Rc::new({
            let player = player.clone();
            let has_video = has_video.clone();
            let subtitle_box_ref = subtitle_box_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let window = window.clone();

            move || {
                let Some(sub_box) = subtitle_box_ref.borrow().clone() else { return };
                let Ok(p) = player.try_borrow() else {
                    eprintln!("populate_subtitle_tracks: player busy");
                    return;
                };
                // Clear all existing children
                while let Some(child) = sub_box.first_child() {
                    sub_box.remove(&child);
                }

                if !*has_video.borrow() {
                    // No video: only placeholder (Load needs a video to attach to)
                    sub_box.append(&empty_menu_label("No subtitle tracks"));
                    if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                        wrap_popover_content(sub_pop, &sub_box, 450);
                    }
                    return;
                }

                // "Disabled" option first
                let sub_none_btn = track_check_button("Disabled", None);
                sub_box.append(&sub_none_btn);

                let subtitle_tracks = p.get_subtitle_tracks();
                let current_sub = p.get_subtitle_track();
                drop(p);

                // Set active BEFORE connecting the handler (don't send a command to mpv)
                sub_none_btn.set_active(current_sub <= 0);
                let player_none = player.clone();
                sub_none_btn.connect_toggled(move |btn| {
                    if btn.is_active() {
                        if let Ok(mut p) = player_none.try_borrow_mut() {
                            let _ = p.set_subtitle_track(0);
                            println!("Subtitle disabled");
                        }
                    }
                });

                // Separator + Load button (external subtitle file)
                sub_box.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
                let load_sub_btn = gtk::Button::new();
                let load_sub_hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                load_sub_hbox.append(&gtk::Image::from_icon_name("document-open-symbolic"));
                load_sub_hbox.append(&gtk::Label::new(Some("Load")));
                load_sub_btn.set_child(Some(&load_sub_hbox));
                load_sub_btn.add_css_class("flat");
                sub_box.append(&load_sub_btn);

                load_sub_btn.connect_clicked({
                    let player = player.clone();
                    let window = window.clone();
                    move |_| {
                        let file_dialog = gtk::FileDialog::new();
                        file_dialog.set_title("Select Subtitle File");

                        let filter = gtk::FileFilter::new();
                        filter.set_name(Some("Subtitle Files"));
                        for pattern in ["*.srt", "*.ass", "*.ssa", "*.vtt", "*.sub"] {
                            filter.add_pattern(pattern);
                        }
                        let filters = gio::ListStore::new::<gtk::FileFilter>();
                        filters.append(&filter);
                        file_dialog.set_filters(Some(&filters));

                        file_dialog.open(Some(&window), gio::Cancellable::NONE, {
                            let player = player.clone();
                            move |result| {
                                let Ok(file) = result else { return };
                                let Some(path) = file.path() else { return };
                                let path_str = path.to_string_lossy().to_string();
                                println!("Loading subtitle file: {}", path_str);
                                match player.try_borrow_mut() {
                                    // Menu refreshes itself on mpv's TracksChanged event
                                    Ok(mut p) => {
                                        if let Err(e) = p.add_subtitle_file(&path_str) {
                                            eprintln!("Failed to add subtitle: {:?}", e);
                                        }
                                    }
                                    Err(_) => eprintln!("Could not borrow player for subtitle add"),
                                }
                            }
                        });
                    }
                });

                // Separator before tracks
                sub_box.append(&gtk::Separator::new(gtk::Orientation::Horizontal));

                if subtitle_tracks.is_empty() {
                    sub_box.append(&empty_menu_label("No subtitle tracks"));
                } else {
                    for track in &subtitle_tracks {
                        let track_btn = track_check_button(&track_label_text(track), track.external_filename.as_deref());
                        track_btn.set_group(Some(&sub_none_btn));
                        track_btn.set_active(track.selected);

                        let player_clone = player.clone();
                        let track_id = track.id;
                        track_btn.connect_toggled(move |btn| {
                            if btn.is_active() {
                                if let Ok(mut p) = player_clone.try_borrow_mut() {
                                    let _ = p.set_subtitle_track(track_id);
                                    println!("Subtitle track {} selected", track_id);
                                }
                            }
                        });

                        sub_box.append(&track_btn);
                    }
                }
                println!("Populated {} subtitle tracks from MPV", subtitle_tracks.len());
                if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                    wrap_popover_content(sub_pop, &sub_box, 450);
                }
            }
        });

        let populate_audio_tracks = Rc::new({
            let player = player.clone();
            let has_video = has_video.clone();
            let audio_box_ref = audio_box_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();

            move || {
                let Some(audio_box) = audio_box_ref.borrow().clone() else { return };
                let Ok(p) = player.try_borrow() else {
                    eprintln!("populate_audio_tracks: player busy");
                    return;
                };
                // Clear existing children
                while let Some(child) = audio_box.first_child() {
                    audio_box.remove(&child);
                }

                let audio_tracks = if *has_video.borrow() { p.get_audio_tracks() } else { Vec::new() };
                drop(p);

                if audio_tracks.is_empty() {
                    audio_box.append(&empty_menu_label("No audio tracks"));
                } else {
                    // Hidden anchor button to ensure radio button style
                    let group_anchor = gtk::CheckButton::new();

                    for track in &audio_tracks {
                        let track_btn = track_check_button(&track_label_text(track), track.external_filename.as_deref());
                        track_btn.set_group(Some(&group_anchor));
                        // Set active BEFORE connecting the handler (don't send a command to mpv)
                        track_btn.set_active(track.selected);

                        let player_clone = player.clone();
                        let track_id = track.id;
                        track_btn.connect_toggled(move |btn| {
                            if btn.is_active() {
                                if let Ok(mut p) = player_clone.try_borrow_mut() {
                                    let _ = p.set_audio_track(track_id);
                                    println!("Audio track {} selected", track_id);
                                }
                            }
                        });

                        audio_box.append(&track_btn);
                    }
                }
                println!("Populated {} audio tracks from MPV", audio_tracks.len());
                if let Some(aud_pop) = audio_popover_ref.borrow().as_ref() {
                    wrap_popover_content(aud_pop, &audio_box, 450);
                }
            }
        });

        // Helper: schedule subtitle populate with cancellation of pending timer
        let schedule_subtitle_populate = Rc::new({
            let populate_subtitle_tracks = populate_subtitle_tracks.clone();
            let subtitle_populate_timer = subtitle_populate_timer.clone();
            move |delay_ms: u64| {
                // Cancel any pending subtitle populate timer
                if let Some(old_id) = subtitle_populate_timer.borrow_mut().take() {
                    old_id.remove();
                }
                let populate_subtitle_tracks = populate_subtitle_tracks.clone();
                let timer_for_closure = subtitle_populate_timer.clone();
                let id = glib::timeout_add_local_once(std::time::Duration::from_millis(delay_ms), move || {
                    *timer_for_closure.borrow_mut() = None;
                    populate_subtitle_tracks();
                });
                *subtitle_populate_timer.borrow_mut() = Some(id);
            }
        });

        // Helper: schedule audio populate with cancellation of pending timer
        let schedule_audio_populate = Rc::new({
            let populate_audio_tracks = populate_audio_tracks.clone();
            let audio_populate_timer = audio_populate_timer.clone();
            move |delay_ms: u64| {
                // Cancel any pending audio populate timer
                if let Some(old_id) = audio_populate_timer.borrow_mut().take() {
                    old_id.remove();
                }
                let populate_audio_tracks = populate_audio_tracks.clone();
                let timer_for_closure = audio_populate_timer.clone();
                let id = glib::timeout_add_local_once(std::time::Duration::from_millis(delay_ms), move || {
                    *timer_for_closure.borrow_mut() = None;
                    populate_audio_tracks();
                });
                *audio_populate_timer.borrow_mut() = Some(id);
            }
        });

        // Kreiraj widget-e
        let video_widget = gtk::GLArea::new();
        video_widget.set_vexpand(true);
        video_widget.set_hexpand(true);
        video_widget.set_auto_render(false); // Manual render to save memory
        video_widget.set_has_depth_buffer(false);
        video_widget.set_has_stencil_buffer(false);

        // Load generation counters: each successful loadfile increments `load_generation`,
        // each mpv StartFile event increments `started_generation`. An error event only
        // resets the UI if it belongs to the most recent load (not to a file the user
        // already replaced by clicking another one).
        let load_generation: Rc<Cell<u64>> = Rc::new(Cell::new(0));
        let started_generation: Rc<Cell<u64>> = Rc::new(Cell::new(0));
        // = started_generation when that file reported FileLoaded (its video reconfig is trustworthy)
        let loaded_generation: Rc<Cell<u64>> = Rc::new(Cell::new(0));
        // What was last passed to start_playback (mpv clears `path` before reporting an error)
        let current_source: Rc<RefCell<Option<(String, Option<String>)>>> = Rc::new(RefCell::new(None));
        // Toast overlay for user-visible messages (playback errors, missing files).
        // Becomes the window content (wrapping main_overlay) further below.
        let toast_overlay = adw::ToastOverlay::new();
        // Error toast currently shown — dismissed when the next file starts
        let error_toast: Rc<RefCell<Option<adw::Toast>>> = Rc::new(RefCell::new(None));
        // Diagnostics: number of GLArea render callbacks (MPVG_DEBUG_SNAPSHOT_DIR)
        let render_count: Rc<Cell<u64>> = Rc::new(Cell::new(0));
        // Diagnostics: number of PlaybackRestart events (MPVG_DEBUG_SCRUB — frames shown while scrubbing)
        let restart_count: Rc<Cell<u64>> = Rc::new(Cell::new(0));

        // Single entry point for playing anything (local file, network share, DLNA URL).
        // Everything that depends on the file being opened (title, tracks, window size,
        // errors) is handled when mpv reports the corresponding event.
        //   source:        path or URL
        //   title:         display title override (DLNA item title), None for files
        //   add_to_recent: remember in Recent (local files only)
        let start_playback: Rc<dyn Fn(&str, Option<&str>, bool) -> bool> = Rc::new({
            let player = player.clone();
            let video_widget = video_widget.clone();
            let has_video = has_video.clone();
            let pending_video_show = pending_video_show.clone();
            let config = config.clone();
            let resize_pending = resize_pending.clone();
            let size_check_pending = size_check_pending.clone();
            let applied_size = applied_size.clone();
            let load_generation = load_generation.clone();
            let current_source = current_source.clone();
            let error_toast = error_toast.clone();
            move |source: &str, title: Option<&str>, add_to_recent: bool| -> bool {
                println!("start_playback: {} (title: {:?})", source, title);
                if let Some(toast) = error_toast.borrow_mut().take() {
                    toast.dismiss();
                }

                // GLArea must be realized (mpv render context) before loading
                if !video_widget.is_realized() {
                    println!("Forcing GLArea realize...");
                    video_widget.realize();
                    let main_context = glib::MainContext::default();
                    for _ in 0..5 {
                        main_context.iteration(false);
                    }
                }

                match player.try_borrow_mut() {
                    Ok(mut p) => {
                        if let Err(e) = p.load_file(source, title) {
                            eprintln!("Failed to load {}: {:?}", source, e);
                            return false;
                        }
                    }
                    Err(_) => {
                        eprintln!("Could not borrow player to load {}", source);
                        return false;
                    }
                }

                load_generation.set(load_generation.get() + 1);
                *current_source.borrow_mut() = Some((source.to_string(), title.map(|t| t.to_string())));
                *has_video.borrow_mut() = true;
                // Show video widget when the first frame is ready
                pending_video_show.set(true);
                // Resize window once mpv knows this file's display size
                resize_pending.set(true);
                size_check_pending.set(false);
                applied_size.set(None);

                // Recent is for local files only (URLs are server-dependent)
                if add_to_recent && !source.contains("://") {
                    config.borrow_mut().add_recent_file(source.to_string());
                    let _ = config.borrow().save();
                }
                true
            }
        });

        // Double-click on video to toggle fullscreen
        let video_double_click = gtk::GestureClick::new();
        video_double_click.set_button(1); // Left mouse button
        video_double_click.connect_pressed({
            let window = window.clone();
            move |gesture, n_press, _x, _y| {
                if n_press == 2 {
                    // Double click detected
                    if window.is_fullscreen() {
                        window.unfullscreen();
                        let w = window.clone();
                        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                            w.set_resizable(false);
                        });
                    } else {
                        window.set_resizable(true);
                        window.fullscreen();
                    }
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                }
            }
        });
        video_widget.add_controller(video_double_click);

        // Right-click on video to toggle play/pause
        let video_right_click = gtk::GestureClick::new();
        video_right_click.set_button(3); // Right mouse button
        video_right_click.connect_pressed({
            let player = player.clone();
            let has_video = has_video.clone();
            move |gesture, _n_press, _x, _y| {
                // Only respond if video is loaded
                if *has_video.borrow() {
                    if let Ok(mut p) = player.try_borrow_mut() {
                        if p.observed().paused {
                            let _ = p.play();
                        } else {
                            let _ = p.pause();
                        }
                        gesture.set_state(gtk::EventSequenceState::Claimed);
                    }
                }
            }
        });
        video_widget.add_controller(video_right_click);

        // Left-click on video to close any open popovers
        let video_left_click = gtk::GestureClick::new();
        video_left_click.set_button(1); // Left mouse button
        video_left_click.connect_pressed({
            let volume_popover_ref = volume_popover_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            move |_, n_press, _x, _y| {
                // Only handle single clicks (not double-clicks)
                if n_press == 1 {
                    if let Some(popover) = subtitle_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                    if let Some(popover) = volume_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                    if let Some(popover) = audio_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                    if let Some(popover) = dlna_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                    if let Some(popover) = recent_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                    if let Some(popover) = open_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                }
            }
        });
        video_widget.add_controller(video_left_click);

        let status_page = adw::StatusPage::new();
        status_page.set_title("Welcome to MPVg");
        status_page.set_description(Some("Press Open or drag your video file here."));
        status_page.set_icon_name(Some("video-x-generic-symbolic"));
        status_page.set_vexpand(true);
        status_page.set_valign(gtk::Align::Center);

        let video_stack = gtk::Stack::new();
        video_stack.set_vexpand(true);
        video_stack.set_hexpand(true);
        video_stack.add_child(&video_widget);
        video_stack.add_child(&status_page);
        video_stack.set_visible_child(&status_page);

        let main_overlay = gtk::Overlay::new();
        let video_area = gtk::Box::new(gtk::Orientation::Vertical, 0);
        video_area.set_vexpand(true);
        video_area.set_hexpand(true);
        video_area.add_css_class("video-area");

        video_area.append(&video_stack);
        main_overlay.set_child(Some(&video_area));

        // Note: video_area click handler removed - DLNA MenuButton has autohide behavior

        // Video area draggable - Celluloid-style implementation
        // Add GestureDrag to video_area (like Celluloid adds to CelluloidVideoArea container)
        // This allows dragging even when no video is loaded (on status page)
        let video_drag = gtk::GestureDrag::new();
        video_drag.set_button(1); // Left mouse button

        video_drag.connect_drag_update({
            let window = window.clone();
            let config = config.clone();
            move |gesture, offset_x, offset_y| {
                // Check if draggable is enabled in config
                if !config.borrow().video_area_draggable {
                    return;
                }

                // Only start dragging if distance > 6px (like Celluloid)
                // This prevents accidental drags on simple clicks
                if offset_x * offset_x + offset_y * offset_y > 6.0 * 6.0 {
                    // Get start point
                    if let Some((start_x, start_y)) = gesture.start_point() {
                        // Get surface and device
                        if let Some(surface) = window.surface() {
                            if let Some(device) = gesture.device() {
                                // Cast surface to GdkToplevel
                                let toplevel: gtk::gdk::Toplevel = surface
                                    .downcast()
                                    .expect("Surface should be Toplevel");

                                // Begin window move
                                toplevel.begin_move(
                                    &device,
                                    1, // button
                                    start_x,
                                    start_y,
                                    gtk::gdk::CURRENT_TIME
                                );

                                gesture.set_state(gtk::EventSequenceState::Claimed);
                            }
                        }
                    }
                }
            }
        });
        video_area.add_controller(video_drag);

        // Click on video_area to close popovers
        let video_area_click = gtk::GestureClick::new();
        video_area_click.set_button(1); // Left mouse button
        video_area_click.connect_pressed({
            let volume_popover_ref = volume_popover_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            move |_, n_press, _x, _y| {
                if n_press == 1 {
                    if let Some(popover) = subtitle_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                    if let Some(popover) = volume_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                    if let Some(popover) = audio_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                    if let Some(popover) = dlna_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                    if let Some(popover) = recent_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                    if let Some(popover) = menu_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                    if let Some(popover) = open_popover_ref.borrow().as_ref() {
                        if popover.is_visible() { popover.popdown(); }
                    }
                }
            }
        });
        video_area.add_controller(video_area_click);

        // Realize callback - initialize MPV with MpvWrapper
        let realize_called = Rc::new(RefCell::new(false));
        video_widget.connect_realize({
            let player = player.clone();
            let video_widget_weak = video_widget.downgrade();
            let realize_called = realize_called.clone();
            let file_to_open = file_to_open.clone();
            let pending_video_show = pending_video_show.clone();
            let video_stack = video_stack.clone();
            let start_playback = start_playback.clone();
            let config = config.clone();
            move |widget| {
                widget.make_current();
                if let Some(e) = widget.error() {
                    eprintln!("GLArea has no usable GL context: {}", e);
                    return;
                }

                // Realized again (after unrealize): mpv core and timers exist, only the render
                // context (bound to the GL context that was destroyed) has to be recreated
                if *realize_called.borrow() {
                    println!("GLArea realized again - recreating mpv render context");
                    if let Ok(mut p) = player.try_borrow_mut() {
                        if let Err(e) = p.create_render_context() {
                            eprintln!("GL re-init failed: {:?}", e);
                        }
                    }
                    return;
                }
                *realize_called.borrow_mut() = true;

                println!("GLArea realize - initializing MpvWrapper");

                let mut p = player.borrow_mut();
                if let Err(e) = p.initialize(&config.borrow()) {
                    eprintln!("MPV init failed: {:?}", e);
                    return;
                }

                // Apply save-position-on-quit from config
                p.set_save_position_on_quit(config.borrow().save_position_on_quit);

                // Render update: mpv's update callback (any thread) only sets an atomic flag.
                // The main loop checks it every 4ms and queues a GLArea render only when mpv
                // really has a new frame (MPV_RENDER_UPDATE_FRAME) — same as Celluloid.
                let needs_render = Arc::new(AtomicBool::new(false));

                glib::timeout_add_local(std::time::Duration::from_millis(4), {
                    let video_widget_weak = video_widget_weak.clone();
                    let needs_render = needs_render.clone();
                    let pending_video_show = pending_video_show.clone();
                    let video_stack = video_stack.clone();
                    let player = player.clone();
                    move || {
                        let _slow = SlowGuard::new("render-check-4ms");
                        let Some(video_widget) = video_widget_weak.upgrade() else {
                            return glib::ControlFlow::Break;
                        };
                        if needs_render.swap(false, Ordering::Relaxed) {
                            // If the player is busy, render anyway (rendering an unchanged frame is harmless)
                            let new_frame = player.try_borrow().map(|p| p.has_new_frame()).unwrap_or(true);
                            if new_frame {
                                // Show video widget on first frame after load
                                if pending_video_show.get() {
                                    pending_video_show.set(false);
                                    video_stack.set_visible_child(&video_widget);
                                }
                                video_widget.queue_render();
                            }
                        }
                        glib::ControlFlow::Continue
                    }
                });

                p.get_mpv_wrapper_mut().set_update_callback(move || {
                    needs_render.store(true, Ordering::Relaxed);
                });

                if let Err(e) = p.create_render_context() {
                    eprintln!("GL init failed: {:?}", e);
                    return;
                }

                println!("MpvWrapper + GL initialized successfully");

                // Drop the mutable borrow before scheduling the auto-load
                drop(p);

                // Auto-load file if opened via double-click / command line
                let path_to_load = file_to_open.borrow_mut().take();
                if let Some(path) = path_to_load {
                    println!("Scheduling auto-load for: {}", path);
                    // Delay file loading to let GL context and VAAPI stabilize after realize
                    // (idle_add fires too soon — causes SIGSEGV in Mesa VAAPI on some drivers)
                    let start_playback = start_playback.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                        start_playback(&path, None, true);
                    });
                }
            }
        });

        // GLArea unrealize (window closed, widget re-parented, GL context lost): the render
        // context must be freed while ITS GL context is still current (render.h). Recreated
        // in the realize handler if the widget is realized again.
        video_widget.connect_unrealize({
            let player = player.clone();
            move |widget| {
                widget.make_current();
                if let Ok(mut p) = player.try_borrow_mut() {
                    p.destroy_render_context();
                }
            }
        });

        // Diagnostics (MPVG_DEBUG_SNAPSHOT_DIR): save the next rendered video frame (glReadPixels)
        let debug_frame_request: Rc<RefCell<Option<std::path::PathBuf>>> = Rc::new(RefCell::new(None));

        // Diagnostics (MPVG_DEBUG_STATS): time spent inside mpv render on the main thread
        let render_time_total: Rc<Cell<f64>> = Rc::new(Cell::new(0.0));
        let render_time_max: Rc<Cell<f64>> = Rc::new(Cell::new(0.0));
        let debug_stats = std::env::var("MPVG_DEBUG_STATS").is_ok();

        // Render callback
        video_widget.connect_render({
            let player = player.clone();
            let has_video = has_video.clone();
            let render_count = render_count.clone();
            let render_time_total = render_time_total.clone();
            let render_time_max = render_time_max.clone();
            let debug_frame_request = debug_frame_request.clone();
            move |widget, _context| {
                let _slow = SlowGuard::new("render");
                render_count.set(render_count.get() + 1);
                let width = widget.width();
                let height = widget.height();

                if width <= 0 || height <= 0 {
                    return glib::Propagation::Stop;
                }

                // When no video is loaded (after stop), clear to black
                // to prevent stale last frame from being shown on next load
                if !*has_video.borrow() {
                    unsafe {
                        gl::ClearColor(0.0, 0.0, 0.0, 1.0);
                        gl::Clear(gl::COLOR_BUFFER_BIT);
                    }
                    return glib::Propagation::Stop;
                }

                // Same buffer size GtkGLArea allocates (integer scale factor)
                let scale = widget.scale_factor();
                let fb_width = width * scale;
                let fb_height = height * scale;

                // GtkGLArea's framebuffer (mpv renders into it)
                let mut gtk_fbo: i32 = 0;
                unsafe { gl::GetIntegerv(gl::FRAMEBUFFER_BINDING, &mut gtk_fbo); }

                match player.try_borrow_mut() {
                    Ok(mut p) => {
                        if p.has_render_context() {
                            let t = std::time::Instant::now();
                            let _ = p.render_opengl(widget, fb_width, fb_height);
                            let ms = t.elapsed().as_secs_f64() * 1000.0;
                            render_time_total.set(render_time_total.get() + ms);
                            if ms > render_time_max.get() {
                                render_time_max.set(ms);
                            }
                        }
                    }
                    Err(_) => eprintln!("render: player busy, frame skipped"),
                }

                if let Some(path) = debug_frame_request.borrow_mut().take() {
                    // Read back exactly what mpv drew into GtkGLArea's framebuffer
                    let (w, h) = (fb_width as usize, fb_height as usize);
                    let mut pixels = vec![0u8; w * h * 4];
                    unsafe {
                        let mut read_fbo: i32 = 0;
                        gl::GetIntegerv(gl::READ_FRAMEBUFFER_BINDING, &mut read_fbo);
                        gl::BindFramebuffer(gl::READ_FRAMEBUFFER, gtk_fbo as u32);
                        gl::PixelStorei(gl::PACK_ALIGNMENT, 1);
                        gl::ReadPixels(0, 0, fb_width, fb_height, gl::RGBA, gl::UNSIGNED_BYTE,
                                       pixels.as_mut_ptr() as *mut std::ffi::c_void);
                        let err = gl::GetError();
                        println!("DEBUG readback: gtk fbo {} | read fbo after mpv {} | glGetError 0x{:x}", gtk_fbo, read_fbo, err);
                    }
                    // GL rows are bottom-up
                    let mut flipped = vec![0u8; w * h * 4];
                    for y in 0..h {
                        flipped[y * w * 4..(y + 1) * w * 4]
                            .copy_from_slice(&pixels[(h - 1 - y) * w * 4..(h - y) * w * 4]);
                    }
                    let transparent = flipped.chunks(4).filter(|px| px[3] == 0).count();
                    // Opaque for viewing (GTK composites the GLArea as opaque video anyway)
                    for px in flipped.chunks_mut(4) {
                        px[3] = 255;
                    }
                    println!("DEBUG frame alpha: {}% transparent pixels", transparent * 100 / (w * h).max(1));
                    let bytes = glib::Bytes::from_owned(flipped);
                    let texture = gtk::gdk::MemoryTexture::new(fb_width, fb_height,
                        gtk::gdk::MemoryFormat::R8g8b8a8, &bytes, w * 4);
                    match texture.save_to_png(&path) {
                        Ok(()) => println!("DEBUG frame {} ({}x{} framebuffer)", path.display(), fb_width, fb_height),
                        Err(e) => eprintln!("DEBUG frame failed: {}", e),
                    }
                }

                glib::Propagation::Stop
            }
        });

        // MPVG_DEBUG_SLOW heartbeat: main loop gaps > 50ms (stalls outside guarded callbacks)
        if std::env::var("MPVG_DEBUG_SLOW").is_ok() {
            let last = Cell::new(std::time::Instant::now());
            glib::timeout_add_local(std::time::Duration::from_millis(10), move || {
                let gap = last.get().elapsed().as_secs_f64() * 1000.0;
                if gap > 50.0 {
                    println!("SLOW main-loop gap: {:.0}ms", gap);
                }
                last.set(std::time::Instant::now());
                glib::ControlFlow::Continue
            });
        }

        if debug_stats {
            let player = player.clone();
            let render_count = render_count.clone();
            let render_time_total = render_time_total.clone();
            let render_time_max = render_time_max.clone();
            let last_count = Cell::new(0u64);
            let closing = closing.clone();
            glib::timeout_add_local(std::time::Duration::from_secs(5), move || {
                if closing.get() { return glib::ControlFlow::Break; }
                let n = render_count.get() - last_count.get();
                last_count.set(render_count.get());
                if let Ok(p) = player.try_borrow() {
                    let prop = |k: &str| p.get_property_string(k).unwrap_or_else(|| "-".into());
                    println!("STATS 5s: renders {} ({:.1}/s) | render avg {:.2}ms max {:.2}ms | pos {} | drop {} dec-drop {} delayed {} mistimed {} | sync {} display-fps {} vsync-jitter {} | fps {} | hwdec {}",
                             n, n as f64 / 5.0,
                             if n > 0 { render_time_total.get() / n as f64 } else { 0.0 }, render_time_max.get(),
                             prop("time-pos"), prop("frame-drop-count"), prop("decoder-frame-drop-count"),
                             prop("vo-delayed-frame-count"), prop("mistimed-frame-count"),
                             prop("video-sync"), prop("display-fps"), prop("vsync-jitter"),
                             prop("estimated-vf-fps"), prop("hwdec-current"));
                }
                render_time_total.set(0.0);
                render_time_max.set(0.0);
                glib::ControlFlow::Continue
            });
        }

        // Re-render when GLArea resizes (e.g., fullscreen toggle while paused).
        // The render callback always draws, so the last frame is redrawn at the new size.
        video_widget.connect_resize(|widget, _, _| {
            widget.queue_render();
        });

        // FLOATING OSD HEADER BAR
        let header_bar = adw::HeaderBar::new();
        header_bar.set_valign(gtk::Align::Start);
        header_bar.set_halign(gtk::Align::Fill);
        header_bar.add_css_class("osd");
        header_bar.set_show_start_title_buttons(false);
        header_bar.set_show_end_title_buttons(true);

        // Title label with ellipsize
        let title_label = gtk::Label::new(Some("MPVg Player"));
        title_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title_label.set_max_width_chars(100);
        title_label.add_css_class("title");
        header_bar.set_title_widget(Some(&title_label));

        // Store label reference for update_title function
        *title_label_ref.borrow_mut() = Some(title_label.clone());

        // Open MenuButton with popover (Load + Search + Bookmark folders)
        let open_button = gtk::MenuButton::new();
        open_button.set_label("Open");
        open_button.set_tooltip_text(Some("Open video files and browse bookmarks"));

        let open_popover = gtk::Popover::new();
        open_popover.set_position(gtk::PositionType::Bottom);
        open_popover.set_has_arrow(true);
        open_popover.set_autohide(false);
        // Default GTK positioning: centered under button, compositor slides it to stay on screen


        let open_main_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        open_main_box.set_size_request(POPOVER_MIN_WIDTH, -1);
        open_main_box.set_margin_top(6);
        open_main_box.set_margin_bottom(6);
        open_main_box.set_margin_start(6);
        open_main_box.set_margin_end(6);

        // Load button (same pattern as subtitle Load button)
        let open_load_btn = gtk::Button::new();
        let open_load_hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let open_load_icon = gtk::Image::from_icon_name("document-open-symbolic");
        let open_load_label = gtk::Label::new(Some("Load"));
        open_load_hbox.append(&open_load_icon);
        open_load_hbox.append(&open_load_label);
        open_load_btn.set_child(Some(&open_load_hbox));
        open_load_btn.add_css_class("flat");
        open_load_btn.set_margin_bottom(4);
        open_main_box.append(&open_load_btn);

        // Load button click handler — opens FileDialog
        open_load_btn.connect_clicked({
            let window = window.clone();
            let start_playback = start_playback.clone();
            let open_popover = open_popover.clone();
            move |_| {
                println!("OPEN Load button clicked!");

                // Close popover before opening file dialog
                open_popover.popdown();

                let dialog = gtk::FileDialog::builder()
                    .title("Open Video File")
                    .modal(true)
                    .build();

                let video_filter = gtk::FileFilter::new();
                video_filter.set_name(Some("Video Files"));
                video_filter.add_mime_type("video/*");
                video_filter.add_mime_type("audio/*");

                let all_filter = gtk::FileFilter::new();
                all_filter.set_name(Some("All Files"));
                all_filter.add_pattern("*");

                let filters = gio::ListStore::new::<gtk::FileFilter>();
                filters.append(&video_filter);
                filters.append(&all_filter);
                dialog.set_filters(Some(&filters));
                dialog.set_default_filter(Some(&video_filter));

                dialog.open(Some(&window), gio::Cancellable::NONE, {
                    let start_playback = start_playback.clone();
                    move |result| {
                        // Err = dialog cancelled
                        if let Ok(file) = result {
                            if let Some(path) = file.path() {
                                start_playback(&path.to_string_lossy(), None, true);
                            }
                        }
                    }
                });
            }
        });

        // Separator after Load
        let open_sep1 = gtk::Separator::new(gtk::Orientation::Horizontal);
        open_main_box.append(&open_sep1);

        // Navigation header (back button + breadcrumb) — hidden at root
        let open_nav_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        open_nav_box.set_margin_top(4);
        open_nav_box.set_margin_bottom(4);

        let open_back_btn = gtk::Button::new();
        open_back_btn.set_icon_name("mpvg-go-back-symbolic");
        open_back_btn.add_css_class("flat");
        open_back_btn.set_visible(false);
        open_nav_box.append(&open_back_btn);

        let open_breadcrumb = gtk::Label::new(None);
        open_breadcrumb.set_hexpand(true);
        open_breadcrumb.set_xalign(0.0);
        open_breadcrumb.set_ellipsize(gtk::pango::EllipsizeMode::Start);
        open_breadcrumb.set_max_width_chars(1);
        open_breadcrumb.add_css_class("heading");
        open_nav_box.append(&open_breadcrumb);

        open_nav_box.set_visible(false);
        open_main_box.append(&open_nav_box);

        // Search entry
        let open_search_entry = gtk::SearchEntry::new();
        open_search_entry.set_placeholder_text(Some("Search..."));
        open_search_entry.set_margin_top(4);
        open_search_entry.set_margin_bottom(4);
        open_main_box.append(&open_search_entry);

        // Escape key in search closes popover
        let open_search_key = gtk::EventControllerKey::new();
        open_search_key.connect_key_pressed({
            let open_popover = open_popover.clone();
            move |_, key, _, _| {
                if key == gtk::gdk::Key::Escape {
                    open_popover.popdown();
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
        });
        open_search_entry.add_controller(open_search_key);

        // Separator after search
        let open_sep2 = gtk::Separator::new(gtk::Orientation::Horizontal);
        open_main_box.append(&open_sep2);

        // Bookmark folders scrollable list
        let open_scroll = gtk::ScrolledWindow::new();
        open_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        // Width follows content (POPOVER_MIN_WIDTH..POPOVER_MAX_WIDTH), longer names ellipsize
        open_scroll.set_propagate_natural_width(true);
        open_scroll.set_max_content_width(POPOVER_MAX_WIDTH);
        open_scroll.set_min_content_height(100);
        open_scroll.set_max_content_height(415);
        open_scroll.set_propagate_natural_height(true);

        let open_listbox = gtk::ListBox::new();
        open_listbox.set_selection_mode(gtk::SelectionMode::None);
        open_scroll.set_child(Some(&open_listbox));
        open_main_box.append(&open_scroll);

        open_popover.set_child(Some(&open_main_box));
        open_button.set_popover(Some(&open_popover));
        hide_tooltip_while_open(&open_button, &open_popover);

        // Navigation state for folder browsing
        let open_nav_stack: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));

        // Helper: populate open listbox with bookmark folders (root level)
        let populate_open_bookmarks: Rc<dyn Fn()> = Rc::new({
            let open_listbox = open_listbox.clone();
            let config = config.clone();
            let open_nav_box = open_nav_box.clone();
            let open_back_btn = open_back_btn.clone();
            let open_breadcrumb = open_breadcrumb.clone();
            let open_nav_stack = open_nav_stack.clone();
            let open_search_entry = open_search_entry.clone();
            move || {
                // Reset navigation state
                open_nav_stack.borrow_mut().clear();
                open_nav_box.set_visible(false);
                open_back_btn.set_visible(false);
                open_breadcrumb.set_text("");

                // Clear listbox
                while let Some(row) = open_listbox.first_child() {
                    open_listbox.remove(&row);
                }

                let bookmarks = config.borrow().bookmark_folders.clone();
                let query = open_search_entry.text().to_string().to_lowercase();

                if bookmarks.is_empty() {
                    let placeholder = gtk::Label::new(Some("No bookmark folders\nAdd folders in Preferences → Bookmarks"));
                    placeholder.add_css_class("dim-label");
                    placeholder.set_margin_top(20);
                    placeholder.set_margin_bottom(20);
                    placeholder.set_justify(gtk::Justification::Center);
                    let row = gtk::ListBoxRow::new();
                    row.set_activatable(false);
                    row.set_child(Some(&placeholder));
                    open_listbox.append(&row);
                    return;
                }

                for folder_path in &bookmarks {
                    let folder_name = std::path::Path::new(folder_path)
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or(folder_path)
                        .to_string();

                    // Filter by search query
                    if !query.is_empty() && !folder_name.to_lowercase().contains(&query) {
                        continue;
                    }

                    let row = gtk::ListBoxRow::new();
                    row.set_activatable(true);

                    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    hbox.set_margin_top(6);
                    hbox.set_margin_bottom(6);
                    hbox.set_margin_start(8);
                    hbox.set_margin_end(8);

                    let icon = gtk::Image::from_icon_name("folder-symbolic");
                    hbox.append(&icon);

                    let name_label = gtk::Label::new(Some(&folder_name));
                    name_label.add_css_class("heading");
                    name_label.set_xalign(0.0);
                    name_label.set_hexpand(true);
                    name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    name_label.set_max_width_chars(POPOVER_LABEL_CHARS);
                    hbox.append(&name_label);

                    let arrow = gtk::Label::new(Some("›"));
                    arrow.add_css_class("dim-label");
                    hbox.append(&arrow);

                    unsafe {
                        row.set_data("bookmark_path", folder_path.clone());
                        row.set_data("is_folder", true);
                    }

                    row.set_child(Some(&hbox));
                    open_listbox.append(&row);
                }
            }
        });

        // Helper: populate open listbox with directory contents
        let populate_open_directory: Rc<dyn Fn(&str)> = Rc::new({
            let open_listbox = open_listbox.clone();
            let open_search_entry = open_search_entry.clone();
            move |dir_path: &str| {
                // Clear listbox
                while let Some(row) = open_listbox.first_child() {
                    open_listbox.remove(&row);
                }

                let query = open_search_entry.text().to_string().to_lowercase();
                let video_exts: Vec<&str> = vec!["mp4", "mkv", "avi", "webm", "mov", "flv", "wmv", "m4v", "ts", "mpg", "mpeg", "3gp", "ogv", "m2ts"];

                let dir = match std::fs::read_dir(dir_path) {
                    Ok(d) => d,
                    Err(e) => {
                        eprintln!("Failed to read directory {}: {}", dir_path, e);
                        let placeholder = gtk::Label::new(Some("Could not read directory"));
                        placeholder.add_css_class("dim-label");
                        placeholder.set_margin_top(20);
                        placeholder.set_margin_bottom(20);
                        let row = gtk::ListBoxRow::new();
                        row.set_activatable(false);
                        row.set_child(Some(&placeholder));
                        open_listbox.append(&row);
                        return;
                    }
                };

                let mut folders: Vec<(String, String)> = Vec::new(); // (name, path)
                let mut files: Vec<(String, String)> = Vec::new();   // (name, path)

                for entry in dir.flatten() {
                    let path = entry.path();
                    let name = entry.file_name().to_string_lossy().to_string();

                    // Skip hidden files
                    if name.starts_with('.') {
                        continue;
                    }

                    // Filter by search
                    if !query.is_empty() && !name.to_lowercase().contains(&query) {
                        continue;
                    }

                    if path.is_dir() {
                        folders.push((name, path.to_string_lossy().to_string()));
                    } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
                        if video_exts.contains(&ext.to_lowercase().as_str()) {
                            files.push((name, path.to_string_lossy().to_string()));
                        }
                    }
                }

                // Sort alphabetically case-insensitive
                folders.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
                files.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));

                if folders.is_empty() && files.is_empty() {
                    let placeholder = gtk::Label::new(Some("No video files or folders"));
                    placeholder.add_css_class("dim-label");
                    placeholder.set_margin_top(20);
                    placeholder.set_margin_bottom(20);
                    let row = gtk::ListBoxRow::new();
                    row.set_activatable(false);
                    row.set_child(Some(&placeholder));
                    open_listbox.append(&row);
                    return;
                }

                // Add folders first
                for (name, path) in &folders {
                    let row = gtk::ListBoxRow::new();
                    row.set_activatable(true);

                    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    hbox.set_margin_top(6);
                    hbox.set_margin_bottom(6);
                    hbox.set_margin_start(8);
                    hbox.set_margin_end(8);

                    let icon = gtk::Image::from_icon_name("folder-symbolic");
                    hbox.append(&icon);

                    let name_label = gtk::Label::new(Some(name));
                    name_label.add_css_class("heading");
                    name_label.set_xalign(0.0);
                    name_label.set_hexpand(true);
                    name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    name_label.set_max_width_chars(POPOVER_LABEL_CHARS);
                    hbox.append(&name_label);

                    let arrow = gtk::Label::new(Some("›"));
                    arrow.add_css_class("dim-label");
                    hbox.append(&arrow);

                    unsafe {
                        row.set_data("bookmark_path", path.clone());
                        row.set_data("is_folder", true);
                    }

                    row.set_child(Some(&hbox));
                    open_listbox.append(&row);
                }

                // Then video files
                for (name, path) in &files {
                    let row = gtk::ListBoxRow::new();
                    row.set_activatable(true);

                    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    hbox.set_margin_top(6);
                    hbox.set_margin_bottom(6);
                    hbox.set_margin_start(8);
                    hbox.set_margin_end(8);

                    let icon = gtk::Image::from_icon_name("video-x-generic-symbolic");
                    icon.add_css_class("accent");
                    hbox.append(&icon);

                    let name_label = gtk::Label::new(Some(name));
                    name_label.add_css_class("heading");
                    name_label.set_xalign(0.0);
                    name_label.set_hexpand(true);
                    name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    name_label.set_max_width_chars(POPOVER_LABEL_CHARS);
                    hbox.append(&name_label);

                    unsafe {
                        row.set_data("bookmark_path", path.clone());
                        row.set_data("is_folder", false);
                    }

                    row.set_child(Some(&hbox));
                    open_listbox.append(&row);
                }
            }
        });

        // Listbox row activation — browse folder or load video
        open_listbox.connect_row_activated({
            let start_playback = start_playback.clone();
            let open_nav_stack = open_nav_stack.clone();
            let open_nav_box = open_nav_box.clone();
            let open_back_btn = open_back_btn.clone();
            let open_breadcrumb = open_breadcrumb.clone();
            let populate_open_directory = populate_open_directory.clone();
            let open_popover = open_popover.clone();
            let open_search_entry = open_search_entry.clone();
            move |_listbox, row| {
                let path: Option<String> = unsafe { row.steal_data("bookmark_path") };
                let is_folder: Option<bool> = unsafe { row.steal_data("is_folder") };

                // Re-store data so row can be clicked again
                if let Some(ref p) = path {
                    unsafe { row.set_data("bookmark_path", p.clone()); }
                }
                if let Some(f) = is_folder {
                    unsafe { row.set_data("is_folder", f); }
                }

                let Some(path) = path else { return };
                let is_folder = is_folder.unwrap_or(false);

                if is_folder {
                    // Navigate into folder
                    open_nav_stack.borrow_mut().push(path.clone());

                    // Update breadcrumb
                    let stack = open_nav_stack.borrow();
                    let names: Vec<String> = stack.iter().map(|p| {
                        std::path::Path::new(p)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(p)
                            .to_string()
                    }).collect();
                    open_breadcrumb.set_text(&format!("/ {}", names.join(" / ")));
                    open_nav_box.set_visible(true);
                    open_back_btn.set_visible(true);

                    // Clear search when navigating
                    open_search_entry.set_text("");

                    // Browse directory
                    populate_open_directory(&path);
                } else {
                    // Load video file
                    println!("Loading video from bookmark: {}", path);

                    // Close popover
                    open_popover.popdown();
                    start_playback(&path, None, true);
                }
            }
        });

        // Back button — navigate to parent or root
        open_back_btn.connect_clicked({
            let open_nav_stack = open_nav_stack.clone();
            let open_nav_box = open_nav_box.clone();
            let open_back_btn = open_back_btn.clone();
            let open_breadcrumb = open_breadcrumb.clone();
            let populate_open_bookmarks = populate_open_bookmarks.clone();
            let populate_open_directory = populate_open_directory.clone();
            move |_| {
                let mut stack = open_nav_stack.borrow_mut();
                stack.pop(); // Remove current directory

                if stack.is_empty() {
                    // Back to root — show bookmarks
                    drop(stack);
                    populate_open_bookmarks();
                } else {
                    // Back to parent directory
                    let parent = stack.last().cloned().unwrap();

                    // Update breadcrumb
                    let names: Vec<String> = stack.iter().map(|p| {
                        std::path::Path::new(p)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or(p)
                            .to_string()
                    }).collect();
                    open_breadcrumb.set_text(&format!("/ {}", names.join(" / ")));
                    open_nav_box.set_visible(true);
                    open_back_btn.set_visible(true);

                    drop(stack);
                    populate_open_directory(&parent);
                }
            }
        });

        // Search filtering
        open_search_entry.connect_search_changed({
            let open_nav_stack = open_nav_stack.clone();
            let populate_open_bookmarks = populate_open_bookmarks.clone();
            let populate_open_directory = populate_open_directory.clone();
            move |_| {
                let stack = open_nav_stack.borrow();
                if stack.is_empty() {
                    // At root — filter bookmarks
                    drop(stack);
                    populate_open_bookmarks();
                } else {
                    // Inside folder — filter directory contents
                    let current_dir = stack.last().cloned().unwrap();
                    drop(stack);
                    populate_open_directory(&current_dir);
                }
            }
        });

        // Populate bookmarks on popover show
        open_popover.connect_show({
            let populate_open_bookmarks = populate_open_bookmarks.clone();
            let open_search_entry = open_search_entry.clone();
            move |_| {
                open_search_entry.set_text("");
                populate_open_bookmarks();
            }
        });

        // Store popover ref for cross-closing
        *open_popover_ref.borrow_mut() = Some(open_popover.clone());

        // GestureClick on Open button for cross-popover closing
        let open_click = gtk::GestureClick::new();
        open_click.connect_pressed({
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let open_popover = open_popover.clone();
            move |gesture, _, _, _| {
                // If own popover is already open, claim event to prevent MenuButton reopen
                if open_popover.is_visible() {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    open_popover.popdown();
                    return;
                }

                let mut should_open = false;

                if let Some(pop) = subtitle_popover_ref.borrow().as_ref() {
                    if pop.is_visible() { pop.popdown(); should_open = true; }
                }
                if let Some(pop) = audio_popover_ref.borrow().as_ref() {
                    if pop.is_visible() { pop.popdown(); should_open = true; }
                }
                if let Some(pop) = volume_popover_ref.borrow().as_ref() {
                    if pop.is_visible() { pop.popdown(); should_open = true; }
                }
                if let Some(pop) = dlna_popover_ref.borrow().as_ref() {
                    if pop.is_visible() { pop.popdown(); should_open = true; }
                }
                if let Some(pop) = recent_popover_ref.borrow().as_ref() {
                    if pop.is_visible() { pop.popdown(); should_open = true; }
                }
                if let Some(pop) = menu_popover_ref.borrow().as_ref() {
                    if pop.is_visible() { pop.popdown(); should_open = true; }
                }

                if should_open {
                    let open_popover = open_popover.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
                        open_popover.popup();
                    });
                }
            }
        });
        open_button.add_controller(open_click);

        header_bar.pack_start(&open_button);

        // Helper function to populate listbox with DLNA items
        let populate_dlna_listbox: Rc<dyn Fn(&gtk::ListBox, &[DlnaItem])> = Rc::new(|listbox: &gtk::ListBox, items: &[DlnaItem]| {
            // Remove all existing rows
            while let Some(row) = listbox.first_child() {
                listbox.remove(&row);
            }

            // Add new rows from DLNA items
            for item in items {
                let row = gtk::ListBoxRow::new();
                row.set_activatable(true);

                let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                hbox.set_margin_top(6);
                hbox.set_margin_bottom(6);
                hbox.set_margin_start(8);
                hbox.set_margin_end(8);

                // Icon based on type
                let icon_widget = if item.is_container {
                    let img = gtk::Image::from_icon_name("folder-symbolic");
                    img.upcast::<gtk::Widget>()
                } else {
                    let img = gtk::Image::from_icon_name("video-x-generic-symbolic");
                    img.add_css_class("accent");
                    img.upcast::<gtk::Widget>()
                };
                hbox.append(&icon_widget);

                // Title (ellipsized to fit). Search results come as "title\npath":
                // title is shown bold (like Recent), path below it dimmed.
                let (title, path) = match item.title.split_once('\n') {
                    Some((t, p)) => (t, Some(p)),
                    None => (item.title.as_str(), None),
                };
                let text_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
                text_box.set_hexpand(true);
                text_box.set_valign(gtk::Align::Center);

                let name_label = gtk::Label::new(Some(title));
                name_label.add_css_class("heading");
                name_label.set_xalign(0.0);
                name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                name_label.set_max_width_chars(POPOVER_LABEL_CHARS); // Natural width drives popover width (clamped by scroll max)
                text_box.append(&name_label);

                if let Some(path) = path {
                    let path_label = gtk::Label::new(Some(path));
                    path_label.add_css_class("dim-label");
                    path_label.set_xalign(0.0);
                    path_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                    path_label.set_max_width_chars(POPOVER_LABEL_CHARS);
                    text_box.append(&path_label);
                }
                hbox.append(&text_box);

                // Arrow for folders only
                if item.is_container {
                    let arrow = gtk::Label::new(Some("›"));
                    arrow.add_css_class("dim-label");
                    hbox.append(&arrow);
                }

                // Store item ID in row data (for browse calls)
                unsafe {
                    row.set_data("dlna_item_id", item.id.clone());
                    row.set_data("dlna_is_container", item.is_container);
                    if let Some(url) = &item.url {
                        row.set_data("dlna_stream_url", url.clone());
                    }
                    // Item title (without search-result path) — shown as media title when playing
                    row.set_data("dlna_title", title.to_string());
                }

                row.set_child(Some(&hbox));
                listbox.append(&row);
            }
        });

        // DLNA MenuButton with popover (single popover with content swapping)
        let dlna_button = gtk::MenuButton::new();
        dlna_button.set_label("DLNA");
        dlna_button.set_tooltip_text(Some("Browse DLNA server"));

        // Create DLNA popover
        let dlna_popover = gtk::Popover::new();
        let dlna_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        dlna_box.set_size_request(POPOVER_MIN_WIDTH, -1);
        dlna_box.set_margin_top(6);
        dlna_box.set_margin_bottom(6);
        dlna_box.set_margin_start(6);
        dlna_box.set_margin_end(6);

        // Header
        let dlna_header = gtk::Label::new(Some("DLNA"));
        dlna_header.add_css_class("heading");
        dlna_header.set_xalign(0.0);
        dlna_header.set_margin_top(8);
        dlna_header.set_margin_bottom(4);
        dlna_header.set_margin_start(12);
        dlna_header.set_margin_end(12);
        dlna_box.append(&dlna_header);

        // Breadcrumb navigation bar (Back button + path)
        let breadcrumb_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        breadcrumb_box.set_margin_start(8);
        breadcrumb_box.set_margin_end(8);
        breadcrumb_box.set_margin_bottom(4);

        let back_button = gtk::Button::new();
        back_button.set_icon_name("mpvg-go-back-symbolic");
        back_button.set_tooltip_text(Some("Back"));
        back_button.add_css_class("flat");
        back_button.set_visible(false); // Hidden at root level
        breadcrumb_box.append(&back_button);

        // Breadcrumb label showing current path (empty at root level)
        let breadcrumb_label = gtk::Label::new(None);
        breadcrumb_label.set_xalign(0.0);
        breadcrumb_label.set_hexpand(true);
        breadcrumb_label.set_ellipsize(gtk::pango::EllipsizeMode::Start);  // Ellipsize at start to always show current folder
        breadcrumb_label.set_max_width_chars(1);  // Single line, auto-fits available space
        breadcrumb_label.add_css_class("heading");
        breadcrumb_box.append(&breadcrumb_label);

        dlna_box.append(&breadcrumb_box);

        let separator = gtk::Separator::new(gtk::Orientation::Horizontal);
        separator.set_margin_bottom(4);
        dlna_box.append(&separator);

        // Search bar with entry field
        let search_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        search_box.set_margin_start(8);
        search_box.set_margin_end(8);
        search_box.set_margin_bottom(4);

        let search_entry = gtk::SearchEntry::new();
        search_entry.set_placeholder_text(Some("Search..."));
        search_entry.set_hexpand(true);
        search_box.append(&search_entry);

        dlna_box.append(&search_box);

        let search_separator = gtk::Separator::new(gtk::Orientation::Horizontal);
        search_separator.set_margin_bottom(4);
        dlna_box.append(&search_separator);

        // Search state: active search flag and timeout handle
        let search_active: Rc<RefCell<bool>> = Rc::new(RefCell::new(false));
        let search_timeout_id: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));

        // ScrolledWindow for list - width follows content (POPOVER_MIN_WIDTH..POPOVER_MAX_WIDTH), flexible height
        let scrolled = gtk::ScrolledWindow::new();
        scrolled.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
        scrolled.set_propagate_natural_width(true);
        scrolled.set_max_content_width(POPOVER_MAX_WIDTH);
        scrolled.set_min_content_height(100);
        scrolled.set_max_content_height(415);
        scrolled.set_propagate_natural_height(true);

        // ListBox for folders/files
        let listbox = gtk::ListBox::new();
        listbox.set_selection_mode(gtk::SelectionMode::None);

        // Navigation stack: Vec of (object_id, folder_name) for breadcrumb trail
        // Root level is ("0", "Root")
        let nav_stack: Rc<RefCell<Vec<(String, String)>>> = Rc::new(RefCell::new(vec![]));

        // Helper to update breadcrumb display from nav_stack
        let update_breadcrumb = {
            let nav_stack = nav_stack.clone();
            let back_button = back_button.clone();
            let breadcrumb_label = breadcrumb_label.clone();

            Rc::new(move || {
                let stack = nav_stack.borrow();

                // Update breadcrumb label with full path
                if stack.is_empty() {
                    back_button.set_visible(false);
                    breadcrumb_label.set_text("");  // Empty at root level
                } else {
                    back_button.set_visible(true);
                    // Build path string: / Folder1 / Folder2 / Current
                    let path = stack.iter()
                        .map(|(_, name)| name.as_str())
                        .collect::<Vec<_>>()
                        .join(" / ");
                    breadcrumb_label.set_text(&format!("/ {}", path));
                }
            })
        };

        // Helper to browse a folder and populate the listbox
        let browse_and_populate = {
            let dlna_client = dlna_client.clone();
            let listbox = listbox.clone();
            let populate_dlna_listbox = populate_dlna_listbox.clone();
            Rc::new(move |object_id: &str| -> bool {
                let client = dlna_client.borrow();
                match client.browse(object_id, 0) {
                    Ok(items) => {
                        println!("Browse '{}': {} items", object_id, items.len());
                        populate_dlna_listbox(&listbox, &items);
                        true
                    }
                    Err(e) => {
                        eprintln!("Failed to browse '{}': {}", object_id, e);
                        false
                    }
                }
            })
        };



        // Search entry changed handler - debounced search
        search_entry.connect_search_changed({
            let search_timeout_id = search_timeout_id.clone();
            let search_active = search_active.clone();
            let dlna_client = dlna_client.clone();
            let listbox = listbox.clone();
            let populate_dlna_listbox = populate_dlna_listbox.clone();
            let nav_stack = nav_stack.clone();

            move |entry| {
                let query = entry.text().to_string();

                // Cancel previous timeout - just set flag and let it expire naturally
                // Attempting to remove may fail if timeout already fired
                *search_timeout_id.borrow_mut() = None;

                // If search is empty, restore normal browse
                if query.trim().is_empty() {
                    *search_active.borrow_mut() = false;

                    // Restore current folder content
                    let current_id = {
                        let stack = nav_stack.borrow();
                        stack.last().map(|(id, _)| id.clone()).unwrap_or_else(|| "0".to_string())
                    };

                    let client = dlna_client.borrow();
                    if let Ok(items) = client.browse(&current_id, 0) {
                        populate_dlna_listbox(&listbox, &items);
                    }
                    return;
                }

                // Set up debounced search (1000ms)
                let query_clone = query.clone();
                let search_active = search_active.clone();
                let dlna_client = dlna_client.clone();
                let listbox = listbox.clone();
                let populate_dlna_listbox = populate_dlna_listbox.clone();
                let nav_stack = nav_stack.clone();

                let timeout_id_for_check = glib::timeout_add_local_once(std::time::Duration::from_millis(1000), move || {
                    // Start search
                    *search_active.borrow_mut() = true;

                    // Get current folder ID
                    let current_id = {
                        let stack = nav_stack.borrow();
                        stack.last().map(|(id, _)| id.clone()).unwrap_or_else(|| "0".to_string())
                    };

                    println!("Searching for '{}' from object_id '{}'...", query_clone, current_id);

                    // Perform recursive search (max depth 2)
                    let client = dlna_client.borrow();
                    let results = recursive_search_helper(&client, &current_id, &query_clone, 0, 2, "", &search_active);

                    // Check if search was cancelled
                    if !*search_active.borrow() {
                        println!("Search cancelled");
                        return;
                    }

                    println!("Found {} results", results.len());

                    // Create search result items with path labels
                    let mut search_items = vec![];
                    for (mut item, path) in results {
                        // Append path to title for display
                        if !path.is_empty() {
                            item.title = format!("{}\n{}", item.title, path);
                        }
                        search_items.push(item);
                    }

                    // Populate listbox with results
                    populate_dlna_listbox(&listbox, &search_items);
                });

                *search_timeout_id.borrow_mut() = Some(timeout_id_for_check);
            }
        });

        // Clear search when popover closes
        dlna_popover.connect_hide({
            let search_active = search_active.clone();
            let search_entry = search_entry.clone();
            move |_| {
                *search_active.borrow_mut() = false;
                search_entry.set_text("");  // Clear search field
            }
        });

        // Handle Escape key in search entry - propagate to close popover
        let search_key_controller = gtk::EventControllerKey::new();
        search_key_controller.connect_key_pressed({
            let dlna_popover = dlna_popover.clone();
            move |_, key, _, _| {
                if key == gtk::gdk::Key::Escape {
                    dlna_popover.popdown();
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
        });
        search_entry.add_controller(search_key_controller);

        // Back button handler — go up one level
        back_button.connect_clicked({
            let nav_stack = nav_stack.clone();
            let update_breadcrumb = update_breadcrumb.clone();
            let browse_and_populate = browse_and_populate.clone();
            move |_| {
                let parent_id = {
                    let mut stack = nav_stack.borrow_mut();
                    if stack.is_empty() {
                        return;
                    }
                    stack.pop();
                    // Parent is now the last item in stack, or "0" for root
                    stack.last().map(|(id, _)| id.clone()).unwrap_or_else(|| "0".to_string())
                };
                browse_and_populate(&parent_id);
                update_breadcrumb();
            }
        });

        // Listbox row activation — navigate into folder or play file
        listbox.connect_row_activated({
            let start_playback = start_playback.clone();
            let nav_stack = nav_stack.clone();
            let update_breadcrumb = update_breadcrumb.clone();
            let browse_and_populate = browse_and_populate.clone();
            move |_, row| {
                // Get item data from row (steal + restore so the row can be clicked again)
                let item_id: Option<String> = unsafe { row.steal_data("dlna_item_id") };
                let is_container: Option<bool> = unsafe { row.steal_data("dlna_is_container") };
                let stream_url: Option<String> = unsafe { row.steal_data("dlna_stream_url") };
                let item_title: Option<String> = unsafe { row.steal_data("dlna_title") };

                // Restore data for future clicks
                if let Some(ref id) = item_id {
                    unsafe { row.set_data("dlna_item_id", id.clone()); }
                }
                if let Some(container) = is_container {
                    unsafe { row.set_data("dlna_is_container", container); }
                }
                if let Some(ref url) = stream_url {
                    unsafe { row.set_data("dlna_stream_url", url.clone()); }
                }
                if let Some(ref t) = item_title {
                    unsafe { row.set_data("dlna_title", t.clone()); }
                }

                // If it's a video file, play it.
                // Stream URLs (e.g. .../MediaItems/123.mkv) have no meaningful name, so the
                // DLNA item title is passed as media title. Not added to Recent (server-dependent URLs).
                if let (Some(false), Some(url)) = (is_container, stream_url) {
                    println!("Playing DLNA stream: {}", url);
                    start_playback(&url, item_title.as_deref(), false);
                    return;
                }

                // If it's a folder, navigate into it (content swap)
                if let (Some(true), Some(id)) = (is_container, item_id) {
                    // Extract folder name from row: hbox -> [icon, text_box -> [name_label, path_label?], arrow]
                    let folder_name = row.child()
                        .and_then(|child| child.first_child())          // icon
                        .and_then(|icon| icon.next_sibling())           // text_box
                        .and_then(|text_box| text_box.first_child())    // name_label
                        .and_then(|label| label.downcast::<gtk::Label>().ok())
                        .map(|l| l.text().to_string())
                        .unwrap_or_else(|| "Folder".to_string());

                    println!("Navigating into: {}", folder_name);

                    // Browse the folder and swap content
                    if browse_and_populate(&id) {
                        // Push onto navigation stack
                        nav_stack.borrow_mut().push((id, folder_name));
                        update_breadcrumb();
                    }
                }
            }
        });

        scrolled.set_child(Some(&listbox));
        dlna_box.append(&scrolled);

        dlna_popover.set_child(Some(&dlna_box));
        dlna_button.set_popover(Some(&dlna_popover));
        hide_tooltip_while_open(&dlna_button, &dlna_popover);

        // Load default server from config and populate when popover is shown
        dlna_popover.connect_show({
            let dlna_client = dlna_client.clone();
            let dlna_server = dlna_server.clone();
            let dlna_header = dlna_header.clone();
            let listbox = listbox.clone();
            let config = config.clone();
            let nav_stack = nav_stack.clone();
            let update_breadcrumb = update_breadcrumb.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();

            move |_| {
                // Close other popovers
                if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                    if sub_pop.is_visible() { sub_pop.popdown(); }
                }
                if let Some(aud_pop) = audio_popover_ref.borrow().as_ref() {
                    if aud_pop.is_visible() { aud_pop.popdown(); }
                }
                if let Some(vol_pop) = volume_popover_ref.borrow().as_ref() {
                    if vol_pop.is_visible() { vol_pop.popdown(); }
                }
                if let Some(rec_pop) = recent_popover_ref.borrow().as_ref() {
                    if rec_pop.is_visible() { rec_pop.popdown(); }
                }
                if let Some(open_pop) = open_popover_ref.borrow().as_ref() {
                    if open_pop.is_visible() { open_pop.popdown(); }
                }

                println!("DLNA popover opened - loading default server from config...");

                // Reset navigation to root
                nav_stack.borrow_mut().clear();
                update_breadcrumb();

                // Load default server from config (instant, no discovery)
                if let Some((url, name)) = config.borrow().get_dlna_server() {
                    println!("Using default DLNA server: {} ({})", name, url);

                    let server = crate::dlna::DlnaServer {
                        friendly_name: name.clone(),
                        url: url.clone(),
                        device_type: String::new(),
                    };

                    *dlna_server.borrow_mut() = Some(server.clone());
                    dlna_header.set_text(&format!("DLNA: {}", server.friendly_name));

                    let mut client_mut = dlna_client.borrow_mut();
                    if let Err(e) = client_mut.connect(server.clone()) {
                        eprintln!("Failed to connect to DLNA server: {}", e);
                        dlna_header.set_text("DLNA: Connection failed");
                        return;
                    }

                    match client_mut.browse("0", 0) {
                        Ok(items) => {
                            println!("Root folder contains {} items", items.len());
                            populate_dlna_listbox(&listbox, &items);
                        }
                        Err(e) => {
                            eprintln!("Failed to browse root folder: {}", e);
                            dlna_header.set_text("DLNA: Browse failed");
                        }
                    }
                } else {
                    println!("No default DLNA server configured");
                    dlna_header.set_text("DLNA: No default server");

                    while let Some(child) = listbox.first_child() {
                        listbox.remove(&child);
                    }

                    let message_row = gtk::ListBoxRow::new();
                    message_row.set_activatable(false);
                    let message_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
                    message_box.set_margin_top(20);
                    message_box.set_margin_bottom(20);
                    message_box.set_margin_start(12);
                    message_box.set_margin_end(12);

                    let message = gtk::Label::new(Some("No default server configured.\nPlease set one in Preferences → DLNA."));
                    message.set_halign(gtk::Align::Center);
                    message.add_css_class("dim-label");
                    message_box.append(&message);

                    message_row.set_child(Some(&message_box));
                    listbox.append(&message_row);
                }
            }
        });

        // Store DLNA popover reference
        *dlna_popover_ref.borrow_mut() = Some(dlna_popover.clone());

        // Positioning
        dlna_popover.set_position(gtk::PositionType::Bottom);
        dlna_popover.set_has_arrow(true);
        dlna_popover.set_autohide(false);
        // Default GTK positioning: centered under button, compositor slides it to stay on screen

        // Return focus to window when DLNA popover closes
        dlna_popover.connect_closed({
            let window = window.clone();
            move |_| {
                gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
            }
        });

        // GestureClick on DLNA button to close other popovers and manually open DLNA
        let dlna_click = gtk::GestureClick::new();
        dlna_click.connect_pressed({
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            let dlna_popover = dlna_popover.clone();
            move |gesture, _, _, _| {
                if dlna_popover.is_visible() {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    dlna_popover.popdown();
                    return;
                }

                let mut should_open = false;

                if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                    if sub_pop.is_visible() { sub_pop.popdown(); should_open = true; }
                }
                if let Some(aud_pop) = audio_popover_ref.borrow().as_ref() {
                    if aud_pop.is_visible() { aud_pop.popdown(); should_open = true; }
                }
                if let Some(vol_pop) = volume_popover_ref.borrow().as_ref() {
                    if vol_pop.is_visible() { vol_pop.popdown(); should_open = true; }
                }
                if let Some(rec_pop) = recent_popover_ref.borrow().as_ref() {
                    if rec_pop.is_visible() { rec_pop.popdown(); should_open = true; }
                }
                if let Some(menu_pop) = menu_popover_ref.borrow().as_ref() {
                    if menu_pop.is_visible() { menu_pop.popdown(); should_open = true; }
                }
                if let Some(open_pop) = open_popover_ref.borrow().as_ref() {
                    if open_pop.is_visible() { open_pop.popdown(); should_open = true; }
                }

                if should_open {
                    let dlna_popover = dlna_popover.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
                        dlna_popover.popup();
                    });
                }
            }
        });
        dlna_button.add_controller(dlna_click);

        header_bar.pack_start(&dlna_button);
        dlna_button.set_visible(config.borrow().show_dlna_button);

        // ==================== RECENT FILES BUTTON ====================
        let recent_button = gtk::MenuButton::new();
        recent_button.set_label("Recent");
        recent_button.set_tooltip_text(Some("Recent video files"));

        let recent_popover = gtk::Popover::new();
        recent_popover.set_position(gtk::PositionType::Bottom);
        recent_popover.set_has_arrow(true);
        recent_popover.set_autohide(false);
        // Default GTK positioning: centered under button, compositor slides it to stay on screen
        recent_button.set_popover(Some(&recent_popover));
        hide_tooltip_while_open(&recent_button, &recent_popover);

        let recent_main_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        recent_main_box.set_size_request(500, -1);

        // Header with search
        let recent_header_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        recent_header_box.set_margin_start(12);
        recent_header_box.set_margin_end(12);
        recent_header_box.set_margin_top(8);
        recent_header_box.set_margin_bottom(8);

        let recent_search_entry = gtk::SearchEntry::new();
        recent_search_entry.set_placeholder_text(Some("Search recent files..."));
        recent_search_entry.set_hexpand(true);
        recent_header_box.append(&recent_search_entry);

        // Handle Escape key in search entry - propagate to close popover
        let recent_search_key = gtk::EventControllerKey::new();
        recent_search_key.connect_key_pressed({
            let recent_popover = recent_popover.clone();
            move |_, key, _, _| {
                if key == gtk::gdk::Key::Escape {
                    recent_popover.popdown();
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
        });
        recent_search_entry.add_controller(recent_search_key);

        recent_main_box.append(&recent_header_box);

        // Scrolled window with listbox
        let recent_scroll = gtk::ScrolledWindow::new();
        recent_scroll.set_min_content_width(450);
        recent_scroll.set_min_content_height(100);
        recent_scroll.set_max_content_height(415);
        recent_scroll.set_propagate_natural_height(true);  // CRITICAL - like DLNA popover

        let recent_listbox = gtk::ListBox::new();
        recent_scroll.set_child(Some(&recent_listbox));
        recent_main_box.append(&recent_scroll);

        // Footer with clear button
        let recent_footer_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        recent_footer_box.set_margin_start(12);
        recent_footer_box.set_margin_end(12);
        recent_footer_box.set_margin_top(8);
        recent_footer_box.set_margin_bottom(12);

        let clear_recent_btn = gtk::Button::with_label("Clear All Recent");
        clear_recent_btn.add_css_class("destructive-action");
        clear_recent_btn.set_hexpand(true);
        recent_footer_box.append(&clear_recent_btn);

        recent_main_box.append(&recent_footer_box);
        recent_popover.set_child(Some(&recent_main_box));

        // Popover show handler - load and populate recent files
        recent_popover.connect_show({
            let recent_listbox = recent_listbox.clone();
            let config = config.clone();
            move |_| {
                // Clear listbox
                while let Some(child) = recent_listbox.first_child() {
                    recent_listbox.remove(&child);
                }

                // Get recent files from config
                let recent_files = config.borrow().get_recent_files();

                if recent_files.is_empty() {
                    // Empty state
                    let empty_row = gtk::ListBoxRow::new();
                    empty_row.set_activatable(false);
                    let empty_label = gtk::Label::new(Some("No recent files"));
                    empty_label.add_css_class("dim-label");
                    empty_label.set_margin_top(20);
                    empty_label.set_margin_bottom(20);
                    empty_row.set_child(Some(&empty_label));
                    recent_listbox.append(&empty_row);
                } else {
                    // Create rows for each file
                    for recent_file in recent_files {
                        let row = gtk::ListBoxRow::new();
                        let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                        row_box.set_margin_start(12);
                        row_box.set_margin_end(12);
                        row_box.set_margin_top(8);
                        row_box.set_margin_bottom(8);

                        // Icon - start with accent, check existence async
                        let icon = gtk::Image::from_icon_name("video-x-generic-symbolic");
                        icon.add_css_class("accent");
                        row_box.append(&icon);

                        // Check file existence on background thread, update icon on main thread
                        let file_path = recent_file.path.clone();
                        let icon_ref = icon.clone();
                        glib::spawn_future_local(async move {
                            let path = file_path.clone();
                            let exists = gio::spawn_blocking(move || {
                                std::path::Path::new(&path).exists()
                            }).await.unwrap_or(true);
                            if !exists {
                                icon_ref.set_icon_name(Some("dialog-warning-symbolic"));
                                icon_ref.remove_css_class("accent");
                                icon_ref.add_css_class("dim-label");
                            }
                        });

                        // File info (filename + folder)
                        let info_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
                        info_box.set_hexpand(true);

                        let filename_label = gtk::Label::new(Some(&recent_file.filename));
                        filename_label.add_css_class("heading");
                        filename_label.set_halign(gtk::Align::Start);
                        filename_label.set_xalign(0.0);
                        filename_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                        filename_label.set_lines(1);
                        filename_label.set_max_width_chars(-1);  // No character limit
                        filename_label.set_wrap(false);
                        info_box.append(&filename_label);

                        let folder_label = gtk::Label::new(Some(&recent_file.folder));
                        folder_label.add_css_class("dim-label");
                        folder_label.set_halign(gtk::Align::Start);
                        folder_label.set_xalign(0.0);
                        folder_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                        folder_label.set_lines(1);
                        folder_label.set_max_width_chars(-1);  // No character limit
                        folder_label.set_wrap(false);
                        info_box.append(&folder_label);

                        row_box.append(&info_box);

                        // Remove button
                        let remove_btn = gtk::Button::new();
                        remove_btn.set_icon_name("user-trash-symbolic");
                        remove_btn.set_valign(gtk::Align::Center);
                        remove_btn.add_css_class("flat");

                        // Store path in remove button for handler
                        let path_for_remove = recent_file.path.clone();
                        remove_btn.connect_clicked({
                            let config = config.clone();
                            let path = path_for_remove.clone();
                            move |btn| {
                                // Remove from config
                                config.borrow_mut().remove_recent_file(&path);
                                let _ = config.borrow().save();

                                // Remove just this row from the listbox
                                if let Some(listbox) = find_parent_listbox(btn.upcast_ref::<gtk::Widget>()) {
                                    if let Some(row) = btn.ancestor(gtk::ListBoxRow::static_type()) {
                                        let row = row.downcast_ref::<gtk::ListBoxRow>().unwrap();
                                        listbox.remove(row);
                                    }

                                    // If listbox is now empty, show empty state
                                    if listbox.first_child().is_none() {
                                        let empty_row = gtk::ListBoxRow::new();
                                        empty_row.set_activatable(false);
                                        let empty_label = gtk::Label::new(Some("No recent files"));
                                        empty_label.add_css_class("dim-label");
                                        empty_label.set_margin_top(20);
                                        empty_label.set_margin_bottom(20);
                                        empty_row.set_child(Some(&empty_label));
                                        listbox.append(&empty_row);
                                    }
                                }
                            }
                        });

                        row_box.append(&remove_btn);
                        row.set_child(Some(&row_box));

                        // Store path in row data
                        unsafe {
                            row.set_data("file_path", recent_file.path.clone());
                        }

                        recent_listbox.append(&row);
                    }
                }
            }
        });

        // Search entry change handler
        recent_search_entry.connect_search_changed({
            let recent_listbox = recent_listbox.clone();
            let config = config.clone();
            move |entry| {
                let query = entry.text().to_string();

                // Clear listbox
                while let Some(child) = recent_listbox.first_child() {
                    recent_listbox.remove(&child);
                }

                // Get recent files and filter
                let recent_files = config.borrow().get_recent_files();
                let filtered: Vec<_> = recent_files.iter()
                    .filter(|f| f.matches_search(&query))
                    .collect();

                if filtered.is_empty() {
                    // Empty state
                    let empty_row = gtk::ListBoxRow::new();
                    empty_row.set_activatable(false);
                    let empty_label = gtk::Label::new(Some("No recent files"));
                    empty_label.add_css_class("dim-label");
                    empty_label.set_margin_top(20);
                    empty_label.set_margin_bottom(20);
                    empty_row.set_child(Some(&empty_label));
                    recent_listbox.append(&empty_row);
                } else {
                    // Create rows (duplicated logic)
                    for recent_file in filtered {
                        let row = gtk::ListBoxRow::new();
                        let row_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                        row_box.set_margin_start(12);
                        row_box.set_margin_end(12);
                        row_box.set_margin_top(8);
                        row_box.set_margin_bottom(8);

                        let icon = gtk::Image::from_icon_name("video-x-generic-symbolic");
                        icon.add_css_class("accent");
                        row_box.append(&icon);
                        let file_path = recent_file.path.clone();
                        let icon_ref = icon.clone();
                        glib::spawn_future_local(async move {
                            let path = file_path.clone();
                            let exists = gio::spawn_blocking(move || {
                                std::path::Path::new(&path).exists()
                            }).await.unwrap_or(true);
                            if !exists {
                                icon_ref.set_icon_name(Some("dialog-warning-symbolic"));
                                icon_ref.remove_css_class("accent");
                                icon_ref.add_css_class("dim-label");
                            }
                        });

                        let info_box = gtk::Box::new(gtk::Orientation::Vertical, 2);
                        info_box.set_hexpand(true);

                        let filename_label = gtk::Label::new(Some(&recent_file.filename));
                        filename_label.add_css_class("heading");
                        filename_label.set_halign(gtk::Align::Start);
                        filename_label.set_xalign(0.0);
                        filename_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                        filename_label.set_lines(1);
                        filename_label.set_max_width_chars(-1);
                        filename_label.set_wrap(false);
                        info_box.append(&filename_label);

                        let folder_label = gtk::Label::new(Some(&recent_file.folder));
                        folder_label.add_css_class("dim-label");
                        folder_label.set_halign(gtk::Align::Start);
                        folder_label.set_xalign(0.0);
                        folder_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                        folder_label.set_lines(1);
                        folder_label.set_max_width_chars(-1);
                        folder_label.set_wrap(false);
                        info_box.append(&folder_label);

                        row_box.append(&info_box);

                        let remove_btn = gtk::Button::new();
                        remove_btn.set_icon_name("user-trash-symbolic");
                        remove_btn.set_valign(gtk::Align::Center);
                        remove_btn.add_css_class("flat");

                        let path_for_remove = recent_file.path.clone();
                        remove_btn.connect_clicked({
                            let config = config.clone();
                            let path = path_for_remove.clone();
                            move |btn| {
                                config.borrow_mut().remove_recent_file(&path);
                                let _ = config.borrow().save();

                                if let Some(listbox) = find_parent_listbox(btn.upcast_ref::<gtk::Widget>()) {
                                    if let Some(row) = btn.ancestor(gtk::ListBoxRow::static_type()) {
                                        let row = row.downcast_ref::<gtk::ListBoxRow>().unwrap();
                                        listbox.remove(row);
                                    }

                                    if listbox.first_child().is_none() {
                                        let empty_row = gtk::ListBoxRow::new();
                                        empty_row.set_activatable(false);
                                        let empty_label = gtk::Label::new(Some("No recent files"));
                                        empty_label.add_css_class("dim-label");
                                        empty_label.set_margin_top(20);
                                        empty_label.set_margin_bottom(20);
                                        empty_row.set_child(Some(&empty_label));
                                        listbox.append(&empty_row);
                                    }
                                }
                            }
                        });

                        row_box.append(&remove_btn);
                        row.set_child(Some(&row_box));

                        unsafe {
                            row.set_data("file_path", recent_file.path.clone());
                        }

                        recent_listbox.append(&row);
                    }
                }
            }
        });

        // Clear button handler
        clear_recent_btn.connect_clicked({
            let recent_listbox = recent_listbox.clone();
            let config = config.clone();
            move |_| {
                config.borrow_mut().clear_recent_files();
                let _ = config.borrow().save();

                // Clear listbox and show empty state
                while let Some(child) = recent_listbox.first_child() {
                    recent_listbox.remove(&child);
                }

                let empty_row = gtk::ListBoxRow::new();
                empty_row.set_activatable(false);
                let empty_label = gtk::Label::new(Some("No recent files"));
                empty_label.add_css_class("dim-label");
                empty_label.set_margin_top(20);
                empty_label.set_margin_bottom(20);
                empty_row.set_child(Some(&empty_label));
                recent_listbox.append(&empty_row);
            }
        });

        // Listbox row activated - load video
        recent_listbox.connect_row_activated({
            let start_playback = start_playback.clone();
            let recent_popover = recent_popover.clone();
            let toast_overlay = toast_overlay.clone();
            move |_, row| {
                // Get path from row data (steal + restore so the row can be clicked again)
                let path: Option<String> = unsafe { row.steal_data("file_path") };
                let Some(path_str) = path else { return };
                unsafe { row.set_data("file_path", path_str.clone()); }

                // Check if file still exists
                if !std::path::Path::new(&path_str).exists() {
                    // Keep it in Recent: the file may be on a drive/share that is just not mounted
                    eprintln!("File not found: {}", path_str);
                    let name = path_str.rsplit('/').next().unwrap_or(&path_str);
                    let toast = adw::Toast::new(&format!("File not found: {} (drive or network share not mounted?)", name));
                    toast.set_timeout(6);
                    toast_overlay.add_toast(toast);
                    return;
                }

                println!("Loading recent file: {}", path_str);
                if start_playback(&path_str, None, true) {
                    recent_popover.popdown();
                }
            }
        });

        // Store recent popover reference
        *recent_popover_ref.borrow_mut() = Some(recent_popover.clone());

        // Close other popovers when recent opens
        recent_popover.connect_show({
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            move |_| {
                if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                    if sub_pop.is_visible() { sub_pop.popdown(); }
                }
                if let Some(aud_pop) = audio_popover_ref.borrow().as_ref() {
                    if aud_pop.is_visible() { aud_pop.popdown(); }
                }
                if let Some(vol_pop) = volume_popover_ref.borrow().as_ref() {
                    if vol_pop.is_visible() { vol_pop.popdown(); }
                }
                if let Some(dlna_pop) = dlna_popover_ref.borrow().as_ref() {
                    if dlna_pop.is_visible() { dlna_pop.popdown(); }
                }
                if let Some(open_pop) = open_popover_ref.borrow().as_ref() {
                    if open_pop.is_visible() { open_pop.popdown(); }
                }
            }
        });

        // Return focus to window when recent popover closes
        recent_popover.connect_closed({
            let window = window.clone();
            move |_| {
                gtk::prelude::GtkWindowExt::set_focus(&window, None::<&gtk::Widget>);
            }
        });

        // GestureClick on Recent button to close other popovers and manually open Recent
        let recent_click = gtk::GestureClick::new();
        recent_click.connect_pressed({
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            let recent_popover = recent_popover.clone();
            move |gesture, _, _, _| {
                if recent_popover.is_visible() {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    recent_popover.popdown();
                    return;
                }

                let mut should_open = false;

                if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                    if sub_pop.is_visible() { sub_pop.popdown(); should_open = true; }
                }
                if let Some(aud_pop) = audio_popover_ref.borrow().as_ref() {
                    if aud_pop.is_visible() { aud_pop.popdown(); should_open = true; }
                }
                if let Some(vol_pop) = volume_popover_ref.borrow().as_ref() {
                    if vol_pop.is_visible() { vol_pop.popdown(); should_open = true; }
                }
                if let Some(dlna_pop) = dlna_popover_ref.borrow().as_ref() {
                    if dlna_pop.is_visible() { dlna_pop.popdown(); should_open = true; }
                }
                if let Some(menu_pop) = menu_popover_ref.borrow().as_ref() {
                    if menu_pop.is_visible() { menu_pop.popdown(); should_open = true; }
                }
                if let Some(open_pop) = open_popover_ref.borrow().as_ref() {
                    if open_pop.is_visible() { open_pop.popdown(); should_open = true; }
                }

                if should_open {
                    let recent_popover = recent_popover.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
                        recent_popover.popup();
                    });
                }
            }
        });
        recent_button.add_controller(recent_click);

        header_bar.pack_start(&recent_button);
        recent_button.set_visible(config.borrow().show_recent_button);

        let menu_button = gtk::MenuButton::new();
        menu_button.set_icon_name("mpvg-open-menu-symbolic");
        menu_button.set_tooltip_text(Some("Main menu"));

        // Create hamburger menu popover
        let menu_popover = gtk::Popover::new();
        menu_popover.set_has_arrow(true);
        menu_popover.set_autohide(false);
        let menu_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        menu_box.set_margin_top(4);
        menu_box.set_margin_bottom(4);

        // Keyboard Shortcuts button
        let shortcuts_btn = gtk::Button::new();
        shortcuts_btn.set_label("Shortcuts");
        shortcuts_btn.set_has_frame(false);
        shortcuts_btn.connect_clicked({
            let window = window.clone();
            let menu_popover = menu_popover.clone();
            move |_| {
                menu_popover.popdown();

                // Pure AdwShortcutsDialog (standard GNOME widget)
                let shortcuts_dialog = adw::ShortcutsDialog::new();

                // Playback
                let playback = adw::ShortcutsSection::new(Some("Playback"));
                playback.add(adw::ShortcutsItem::new("Play / Pause", "space"));
                shortcuts_dialog.add(playback);

                // Seeking
                let seeking = adw::ShortcutsSection::new(Some("Seeking"));
                seeking.add(adw::ShortcutsItem::new("Seek backward 5s", "Left"));
                seeking.add(adw::ShortcutsItem::new("Seek forward 5s", "Right"));
                seeking.add(adw::ShortcutsItem::new("Seek backward 60s", "<Shift>Left"));
                seeking.add(adw::ShortcutsItem::new("Seek forward 60s", "<Shift>Right"));
                seeking.add(adw::ShortcutsItem::new("Next chapter", "Up"));
                seeking.add(adw::ShortcutsItem::new("Previous chapter", "Down"));
                shortcuts_dialog.add(seeking);

                // Volume
                let volume = adw::ShortcutsSection::new(Some("Volume"));
                volume.add(adw::ShortcutsItem::new("Volume up", "plus"));
                volume.add(adw::ShortcutsItem::new("Volume down", "minus"));
                volume.add(adw::ShortcutsItem::new("Mute / unmute", "m"));
                shortcuts_dialog.add(volume);

                // Display
                let display = adw::ShortcutsSection::new(Some("Display"));
                display.add(adw::ShortcutsItem::new("Toggle fullscreen", "f"));
                display.add(adw::ShortcutsItem::new("Toggle stats overlay", "<Shift>i"));
                display.add(adw::ShortcutsItem::new("Close popover / Exit fullscreen", "Escape"));
                shortcuts_dialog.add(display);

                // Allow resize for dialog overlay
                window.set_resizable(true);
                shortcuts_dialog.connect_closed({
                    let window = window.clone();
                    move |_| {
                        if !window.is_fullscreen() {
                            window.set_resizable(false);
                        }
                    }
                });
                shortcuts_dialog.present(Some(&window));
            }
        });
        menu_box.append(&shortcuts_btn);

        // Separator
        let menu_sep1 = gtk::Separator::new(gtk::Orientation::Horizontal);
        menu_sep1.set_margin_top(2);
        menu_sep1.set_margin_bottom(2);
        menu_box.append(&menu_sep1);

        // CSS provider (shared for live opacity updates from Preferences)
        let css_provider = gtk::CssProvider::new();

        // Preferences button
        let preferences_btn = gtk::Button::new();
        preferences_btn.set_label("Preferences");
        preferences_btn.set_has_frame(false);
        preferences_btn.connect_clicked({
            let window = window.clone();
            let menu_popover = menu_popover.clone();
            let config = config.clone();
            let player = player.clone();
            let css_provider = css_provider.clone();
            move |_| {
                menu_popover.popdown();

                // Create preferences dialog (PreferencesWindow is deprecated since 1.6)
                let prefs = adw::PreferencesDialog::new();
                prefs.set_title("Preferences");
                prefs.set_search_enabled(true);

                // General page
                let general_page = adw::PreferencesPage::new();
                general_page.set_title("General");
                general_page.set_icon_name(Some("preferences-system-symbolic"));

                let general_group = adw::PreferencesGroup::new();
                general_group.set_title("Playback");
                general_group.set_description(Some("Playback behavior settings"));

                // Save position on quit
                let save_pos_row = adw::SwitchRow::new();
                save_pos_row.set_title("Remember playback position");
                save_pos_row.set_subtitle("Resume videos from where you left off");
                save_pos_row.set_tooltip_text(Some("When enabled, MPVg saves your position when you close a video\nand resumes from that point when you reopen it.\nPosition data is stored in ~/.config/mpvg/watch_later/"));
                save_pos_row.set_active(config.borrow().save_position_on_quit);

                save_pos_row.connect_active_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let active = row.is_active();
                        config.borrow_mut().save_position_on_quit = active;
                        if let Err(e) = config.borrow().save() {
                            eprintln!("Failed to save config: {}", e);
                        }
                        // Update MPV setting live
                        if let Ok(mut p) = player.try_borrow_mut() {
                            p.set_save_position_on_quit(active);
                        }
                    }
                });
                general_group.add(&save_pos_row);

                // Repeat mode
                let repeat_row = adw::ComboRow::new();
                repeat_row.set_title("When video ends");
                repeat_row.set_subtitle("Action to take when playback finishes");
                repeat_row.set_tooltip_text(Some("When video ends\n\n\
                    • Stop — pause on last frame, next play starts from beginning\n\
                    • Repeat — loop the same file indefinitely\n\
                    • Play next in folder — play next video alphabetically"));
                let repeat_options = gtk::StringList::new(&["Stop", "Repeat", "Play next in folder"]);
                repeat_row.set_model(Some(&repeat_options));
                let current_mode = config.borrow().repeat_mode.clone();
                repeat_row.set_selected(match current_mode.as_str() {
                    "repeat" => 1,
                    "continuous" => 2,
                    _ => 0,
                });

                repeat_row.connect_selected_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let mode = match row.selected() {
                            1 => "repeat",
                            2 => "continuous",
                            _ => "stop",
                        };
                        config.borrow_mut().repeat_mode = mode.to_string();
                        if let Err(e) = config.borrow().save() {
                            eprintln!("Failed to save config: {}", e);
                        }
                        if let Ok(mut p) = player.try_borrow_mut() {
                            p.set_repeat_mode(mode);
                        }
                    }
                });
                general_group.add(&repeat_row);

                general_page.add(&general_group);

                // Interface group
                let interface_group = adw::PreferencesGroup::new();
                interface_group.set_title("Interface");
                interface_group.set_description(Some("User interface behavior"));

                // Video area draggable
                let draggable_row = adw::SwitchRow::new();
                draggable_row.set_title("Make video area draggable");
                draggable_row.set_subtitle("Left-click and drag video to move window");
                draggable_row.set_tooltip_text(Some("When enabled, you can move the window by clicking\nand dragging the video area. Short clicks still work normally.\nRequires 6px of movement to start dragging."));
                draggable_row.set_active(config.borrow().video_area_draggable);

                draggable_row.connect_active_notify({
                    let config = config.clone();
                    move |row| {
                        let active = row.is_active();
                        config.borrow_mut().video_area_draggable = active;
                        if let Err(e) = config.borrow().save() {
                            eprintln!("Failed to save config: {}", e);
                        }
                        println!("Video area draggable: {} (requires restart)", active);
                    }
                });
                interface_group.add(&draggable_row);

                // Show DLNA button
                let show_dlna_row = adw::SwitchRow::new();
                show_dlna_row.set_title("Show DLNA button");
                show_dlna_row.set_subtitle("Browse DLNA/UPnP media servers");
                show_dlna_row.set_active(config.borrow().show_dlna_button);

                show_dlna_row.connect_active_notify({
                    let config = config.clone();
                    let dlna_button = dlna_button.clone();
                    move |row| {
                        let active = row.is_active();
                        dlna_button.set_visible(active);
                        config.borrow_mut().show_dlna_button = active;
                        if let Err(e) = config.borrow().save() {
                            eprintln!("Failed to save config: {}", e);
                        }
                    }
                });
                interface_group.add(&show_dlna_row);

                // Show Recent button
                let show_recent_row = adw::SwitchRow::new();
                show_recent_row.set_title("Show Recent button");
                show_recent_row.set_subtitle("Quick access to recently played files");
                show_recent_row.set_active(config.borrow().show_recent_button);

                show_recent_row.connect_active_notify({
                    let config = config.clone();
                    let recent_button = recent_button.clone();
                    move |row| {
                        let active = row.is_active();
                        recent_button.set_visible(active);
                        config.borrow_mut().show_recent_button = active;
                        if let Err(e) = config.borrow().save() {
                            eprintln!("Failed to save config: {}", e);
                        }
                    }
                });
                interface_group.add(&show_recent_row);

                // UI Auto-hide delay
                let auto_hide_row = adw::SpinRow::builder()
                    .title("UI auto-hide delay")
                    .subtitle("Seconds of inactivity before hiding controls and cursor")
                    .adjustment(&gtk::Adjustment::new(
                        config.borrow().ui_auto_hide_delay,  // current value
                        0.5,  // min
                        9.0,  // max
                        0.5,  // step increment
                        1.0,  // page increment
                        0.0,  // page size
                    ))
                    .digits(1)  // one decimal place
                    .build();
                auto_hide_row.set_tooltip_text(Some("How long to wait after mouse stops moving before\nhiding the controls bar, header bar, and cursor.\nRange: 0.5 to 9.0 seconds, in 0.5s steps."));

                auto_hide_row.connect_changed({
                    let config = config.clone();
                    move |row| {
                        let value = row.value();
                        config.borrow_mut().ui_auto_hide_delay = value;
                        if let Err(e) = config.borrow().save() {
                            eprintln!("Failed to save config: {}", e);
                        }
                    }
                });
                interface_group.add(&auto_hide_row);

                // Bar opacity
                let bar_opacity_row = adw::SpinRow::builder()
                    .title("Floating bars opacity")
                    .subtitle("Transparency of header bar and controls toolbar")
                    .adjustment(&gtk::Adjustment::new(
                        config.borrow().bar_opacity as f64,  // current value
                        30.0,   // min
                        100.0,  // max
                        5.0,    // step increment
                        5.0,    // page increment
                        0.0,    // page size
                    ))
                    .digits(0)
                    .build();
                bar_opacity_row.set_tooltip_text(Some("Controls the background opacity of the floating header bar\nand bottom controls toolbar. Lower values make the bars\nmore transparent, showing more of the video behind them.\nRange: 30-100%. Disabled when edge-to-edge mode is active."));

                bar_opacity_row.connect_value_notify({
                    let config = config.clone();
                    let css_provider = css_provider.clone();
                    move |row| {
                        let value = row.value() as i32;
                        config.borrow_mut().bar_opacity = value;
                        if let Err(e) = config.borrow().save() {
                            eprintln!("Failed to save config: {}", e);
                        }
                        css_provider.load_from_string(&generate_css(value, config.borrow().edge_to_edge_bars, config.borrow().popover_opacity));
                    }
                });
                interface_group.add(&bar_opacity_row);

                // Edge-to-edge bars (full transparency with gradient shadow)
                let edge_row = adw::SwitchRow::new();
                edge_row.set_title("Edge-to-edge bars - full transparency");
                edge_row.set_subtitle("Bars stretch to window edges with gradient shadow");
                edge_row.set_tooltip_text(Some("When enabled, the header and controls bars extend to\nthe window edges without background, using a gradient\nshadow for readability.\nThe opacity slider is ignored in this mode."));
                edge_row.set_active(config.borrow().edge_to_edge_bars);

                edge_row.connect_active_notify({
                    let config = config.clone();
                    let css_provider = css_provider.clone();
                    let bar_opacity_row = bar_opacity_row.clone();
                    move |row| {
                        let active = row.is_active();
                        config.borrow_mut().edge_to_edge_bars = active;
                        if let Err(e) = config.borrow().save() {
                            eprintln!("Failed to save config: {}", e);
                        }
                        bar_opacity_row.set_sensitive(!active);
                        css_provider.load_from_string(&generate_css(config.borrow().bar_opacity, active, config.borrow().popover_opacity));
                    }
                });
                bar_opacity_row.set_sensitive(!config.borrow().edge_to_edge_bars);
                interface_group.add(&edge_row);

                // Popover opacity
                let popover_opacity_row = adw::SpinRow::new(
                    Some(&gtk::Adjustment::new(
                        config.borrow().popover_opacity as f64,
                        30.0, 100.0, 5.0, 5.0, 0.0,
                    )),
                    5.0, 0,
                );
                popover_opacity_row.set_title("Popover opacity");
                popover_opacity_row.set_subtitle("Background opacity for all popup menus (30-100%)");

                popover_opacity_row.connect_value_notify({
                    let config = config.clone();
                    let css_provider = css_provider.clone();
                    move |row| {
                        let value = row.value() as i32;
                        config.borrow_mut().popover_opacity = value;
                        if let Err(e) = config.borrow().save() {
                            eprintln!("Failed to save config: {}", e);
                        }
                        css_provider.load_from_string(&generate_css(config.borrow().bar_opacity, config.borrow().edge_to_edge_bars, value));
                    }
                });
                interface_group.add(&popover_opacity_row);

                general_page.add(&interface_group);

                // Window group
                let window_group = adw::PreferencesGroup::new();
                window_group.set_title("Window");
                window_group.set_description(Some("Window sizing behavior"));

                // Auto-resize window on file change
                let auto_resize_row = adw::SwitchRow::new();
                auto_resize_row.set_title("Auto-resize window");
                auto_resize_row.set_subtitle("Resize window to video dimensions when loading files");
                auto_resize_row.set_tooltip_text(Some("When enabled, the window resizes to match video dimensions\neach time a new file is loaded. Disable to keep the current\nwindow size when switching between videos."));
                auto_resize_row.set_active(config.borrow().auto_resize_window);

                auto_resize_row.connect_active_notify({
                    let config = config.clone();
                    move |row| {
                        let active = row.is_active();
                        config.borrow_mut().auto_resize_window = active;
                        if let Err(e) = config.borrow().save() {
                            eprintln!("Failed to save config: {}", e);
                        }
                    }
                });
                window_group.add(&auto_resize_row);

                // Window scale percentage
                let window_scale_row = adw::SpinRow::builder()
                    .title("Window scale")
                    .subtitle("Maximum window size as percentage of screen resolution")
                    .adjustment(&gtk::Adjustment::new(
                        config.borrow().window_scale as f64,  // current value
                        40.0,   // min
                        100.0,  // max
                        1.0,    // step increment
                        10.0,   // page increment
                        0.0,    // page size
                    ))
                    .digits(0)  // whole numbers only
                    .build();
                window_scale_row.set_tooltip_text(Some("Limits the maximum window size relative to your monitor.\nFor example, 80% on a 1920x1080 screen means the window\nwill not exceed 1536x864 pixels. Range: 40-100%."));

                window_scale_row.connect_value_notify({
                    let config = config.clone();
                    move |row| {
                        let value = row.value() as i32;
                        config.borrow_mut().window_scale = value;
                        if let Err(e) = config.borrow().save() {
                            eprintln!("Failed to save config: {}", e);
                        }
                    }
                });
                window_group.add(&window_scale_row);

                general_page.add(&window_group);
                prefs.add(&general_page);

                // Video page
                let video_page = adw::PreferencesPage::new();
                video_page.set_title("Video");
                video_page.set_icon_name(Some("video-display-symbolic"));

                let video_group = adw::PreferencesGroup::new();
                video_group.set_title("Video Settings");
                video_group.set_description(Some("Hardware acceleration and video playback settings"));

                // Hardware Decoding (hwdec)
                let hwdec_values = ["auto", "vaapi", "vaapi-copy", "nvdec", "nvdec-copy", "cuda-copy", "vulkan-copy", "vulkan", "no"];
                let hwdec_labels = ["Auto", "VAAPI (AMD/Intel)", "VAAPI (copy)", "NVDEC (NVIDIA)", "NVDEC (copy)", "CUDA (copy)", "Vulkan (copy)", "Vulkan (requires vo=gpu-next)", "Off"];
                let hwdec_disabled: [bool; 9] = [false, false, false, false, false, false, false, true, false]; // vulkan disabled
                let hwdec_model = gtk::StringList::new(&hwdec_labels);
                let hwdec_row = adw::ComboRow::new();
                hwdec_row.set_title("Hardware Decoding");
                hwdec_row.set_subtitle("GPU-accelerated video decoding (hwdec)");
                hwdec_row.set_tooltip_text(Some("Hardware Decoding (hwdec)\n\n\
                    • Auto — auto-detect (requires restart to apply)\n\n\
                    AMD / Intel:\n\
                    • VAAPI — best for AMD/Intel, AV1 HW support\n\
                    • VAAPI (copy) — VAAPI with copy-back to RAM\n\
                    NVIDIA:\n\
                    • NVDEC — NVIDIA hardware decoding (recommended)\n\
                    • NVDEC (copy) — NVDEC with copy-back to RAM\n\
                    • CUDA (copy) — CUDA decoding with copy-back\n\
                    General:\n\
                    • Vulkan (copy) — Vulkan with copy-back to RAM\n\
                    • Off — software decoding only"));
                hwdec_row.set_model(Some(&hwdec_model));
                let current_hwdec = config.borrow().hwdec.clone();
                let initial_hwdec_idx = hwdec_values.iter().position(|v| *v == current_hwdec).unwrap_or(0) as u32;
                hwdec_row.set_selected(initial_hwdec_idx);
                let prev_hwdec_idx = Rc::new(std::cell::Cell::new(initial_hwdec_idx));
                hwdec_row.connect_selected_notify({
                    let config = config.clone();
                    let player = player.clone();
                    let prev_hwdec_idx = prev_hwdec_idx.clone();
                    move |row| {
                        let idx = row.selected() as usize;
                        if idx < hwdec_values.len() {
                            // Skip disabled options — revert to previous selection
                            if hwdec_disabled[idx] {
                                row.set_selected(prev_hwdec_idx.get());
                                return;
                            }
                            prev_hwdec_idx.set(idx as u32);
                            let val = hwdec_values[idx];
                            config.borrow_mut().hwdec = val.to_string();
                            let _ = config.borrow().save();
                            if let Ok(p) = player.try_borrow() {
                                p.set_property_string("hwdec", val);
                            }
                        }
                    }
                });
                video_group.add(&hwdec_row);

                // Video Sync
                let vsync_values = ["display-resample", "audio", "display-vdrop"];
                let vsync_labels = ["Display Resample", "Audio", "Display VDrop"];
                let vsync_model = gtk::StringList::new(&vsync_labels);
                let vsync_row = adw::ComboRow::new();
                vsync_row.set_title("Video Sync");
                vsync_row.set_subtitle("Method for synchronizing video to display (video-sync)");
                vsync_row.set_tooltip_text(Some("Video Sync (video-sync)\n\n\
                    • Display Resample — smooth, synced to refresh rate\n\
                    • Audio — sync video to audio clock\n\
                    • Display VDrop — drop frames to match display"));
                vsync_row.set_model(Some(&vsync_model));
                let current_vsync = config.borrow().video_sync.clone();
                vsync_row.set_selected(
                    vsync_values.iter().position(|v| *v == current_vsync).unwrap_or(0) as u32
                );
                vsync_row.connect_selected_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let idx = row.selected() as usize;
                        if idx < vsync_values.len() {
                            let val = vsync_values[idx];
                            config.borrow_mut().video_sync = val.to_string();
                            let _ = config.borrow().save();
                            if let Ok(p) = player.try_borrow() {
                                p.set_property_string("video-sync", val);
                            }
                        }
                    }
                });
                video_group.add(&vsync_row);

                // Scale Algorithm (ComboRow)
                let scale_values = ["lanczos", "bilinear", "bicubic_fast", "spline16", "spline36", "spline64", "mitchell", "ewa_lanczos", "ewa_lanczossharp"];
                let scale_labels = [
                    "Lanczos (default, sharp)",
                    "Bilinear (fast, soft)",
                    "Bicubic Fast (fast, balanced)",
                    "Spline16 (good quality)",
                    "Spline36 (higher quality)",
                    "Spline64 (highest spline)",
                    "Mitchell (balanced sharpness)",
                    "EWA Lanczos (high quality, slow)",
                    "EWA Lanczos Sharp (sharpest, slow)",
                ];
                let scale_model = gtk::StringList::new(&scale_labels);
                let scale_row = adw::ComboRow::new();
                scale_row.set_title("Upscale Algorithm");
                scale_row.set_subtitle("Filter used when video is upscaled to display resolution (scale)");
                scale_row.set_tooltip_text(Some("Upscale Algorithm (scale)\n\n\
                    • Lanczos — default, sharp edges\n\
                    • Bilinear — fastest, soft image\n\
                    • Bicubic Fast — fast, balanced quality\n\
                    • Spline16 — good quality, moderate speed\n\
                    • Spline36 — higher quality\n\
                    • Spline64 — highest spline quality\n\
                    • Mitchell — balanced sharpness/ringing\n\
                    • EWA Lanczos — high quality, GPU intensive\n\
                    • EWA Lanczos Sharp — sharpest, GPU intensive"));
                scale_row.set_model(Some(&scale_model));
                let current_scale = config.borrow().scale.clone();
                scale_row.set_selected(
                    scale_values.iter().position(|v| *v == current_scale).unwrap_or(0) as u32
                );
                scale_row.connect_selected_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let idx = row.selected() as usize;
                        if idx < scale_values.len() {
                            let val = scale_values[idx];
                            config.borrow_mut().scale = val.to_string();
                            let _ = config.borrow().save();
                            if let Ok(p) = player.try_borrow() {
                                p.set_property_string("scale", val);
                            }
                        }
                    }
                });
                video_group.add(&scale_row);

                // Deinterlace (SwitchRow)
                let deinterlace_row = adw::SwitchRow::new();
                deinterlace_row.set_title("Deinterlace");
                deinterlace_row.set_subtitle("Remove interlacing artifacts from old TV/DVD content (deinterlace)");
                deinterlace_row.set_tooltip_text(Some("Enable for interlaced sources (old DVDs, TV recordings).\nRemoves horizontal line artifacts (combing) from video.\nNot needed for modern progressive content."));
                deinterlace_row.set_active(config.borrow().deinterlace);
                deinterlace_row.connect_active_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let val = row.is_active();
                        config.borrow_mut().deinterlace = val;
                        let _ = config.borrow().save();
                        if let Ok(p) = player.try_borrow() {
                            p.set_property_string("deinterlace", if val { "yes" } else { "no" });
                        }
                    }
                });
                video_group.add(&deinterlace_row);

                // Video Aspect Ratio Override (ComboRow)
                let aspect_values = ["-1", "4:3", "16:9", "16:10", "1.85:1", "2.35:1"];
                let aspect_labels = [
                    "Auto (original)",
                    "4:3 (classic TV)",
                    "16:9 (widescreen)",
                    "16:10 (widescreen)",
                    "1.85:1 (theatrical)",
                    "2.35:1 (cinemascope)",
                ];
                let aspect_model = gtk::StringList::new(&aspect_labels);
                let aspect_row = adw::ComboRow::new();
                aspect_row.set_title("Aspect Ratio");
                aspect_row.set_subtitle("Override video aspect ratio for incorrectly tagged files (video-aspect-override)");
                aspect_row.set_tooltip_text(Some("Aspect Ratio (video-aspect-override)\n\n\
                    • Auto — use original video ratio\n\
                    • 4:3 — classic TV, old content\n\
                    • 16:9 — modern widescreen\n\
                    • 16:10 — widescreen monitors\n\
                    • 1.85:1 — theatrical widescreen\n\
                    • 2.35:1 — cinemascope, ultra-wide"));
                aspect_row.set_model(Some(&aspect_model));
                let current_aspect = config.borrow().video_aspect.clone();
                aspect_row.set_selected(
                    aspect_values.iter().position(|v| *v == current_aspect).unwrap_or(0) as u32
                );
                aspect_row.connect_selected_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let idx = row.selected() as usize;
                        if idx < aspect_values.len() {
                            let val = aspect_values[idx];
                            config.borrow_mut().video_aspect = val.to_string();
                            let _ = config.borrow().save();
                            if let Ok(p) = player.try_borrow() {
                                p.set_property_string("video-aspect-override", val);
                            }
                        }
                    }
                });
                video_group.add(&aspect_row);

                video_page.add(&video_group);
                prefs.add(&video_page);

                // Subtitle page
                let subtitle_page = adw::PreferencesPage::new();
                subtitle_page.set_title("Subtitle");
                subtitle_page.set_icon_name(Some("mpvg-subtitles-symbolic"));

                // Font group
                let font_group = adw::PreferencesGroup::new();
                font_group.set_title("Font");
                font_group.set_description(Some("Subtitle font and size settings"));

                // Sub Font (ComboRow with system fonts from fc-list)
                let font_families: Vec<String> = {
                    let output = std::process::Command::new("fc-list")
                        .args(["-f", "%{family[0]}\n"])
                        .output();
                    match output {
                        Ok(out) => {
                            let mut fonts: Vec<String> = String::from_utf8_lossy(&out.stdout)
                                .lines()
                                .filter(|l| !l.is_empty())
                                .map(|l| l.to_string())
                                .collect();
                            fonts.sort_unstable();
                            fonts.dedup();
                            fonts
                        }
                        Err(_) => vec!["Roboto".into(), "Sans".into(), "Serif".into(), "Monospace".into()],
                    }
                };
                let font_labels: Vec<&str> = font_families.iter().map(|s| s.as_str()).collect();
                let font_model = gtk::StringList::new(&font_labels);
                let font_row = adw::ComboRow::new();
                font_row.set_title("Font");
                font_row.set_tooltip_text(Some("Font family used for rendering subtitles (sub-font).\nPopulated from system-installed fonts.\nCommon choices: Roboto, Noto Sans, Arial, DejaVu Sans."));
                font_row.set_model(Some(&font_model));
                let current_font = config.borrow().sub_font.clone();
                font_row.set_selected(
                    font_families.iter().position(|f| f == &current_font).unwrap_or(0) as u32
                );
                font_row.connect_selected_notify({
                    let config = config.clone();
                    let player = player.clone();
                    let font_families = font_families.clone();
                    move |row| {
                        let idx = row.selected() as usize;
                        if idx < font_families.len() {
                            let val = &font_families[idx];
                            config.borrow_mut().sub_font = val.clone();
                            let _ = config.borrow().save();
                            if let Ok(p) = player.try_borrow() {
                                p.set_property_string("sub-font", val);
                            }
                        }
                    }
                });
                font_group.add(&font_row);

                // Sub Font Size (SpinRow)
                let font_size_adj = gtk::Adjustment::new(
                    config.borrow().sub_font_size as f64, 8.0, 100.0, 1.0, 5.0, 0.0
                );
                let font_size_row = adw::SpinRow::new(Some(&font_size_adj), 1.0, 0);
                font_size_row.set_title("Font Size");
                font_size_row.set_subtitle("sub-font-size");
                font_size_row.set_tooltip_text(Some("Subtitle text size in pixels (sub-font-size).\nDefault: 44. Range: 8-100.\nLarger values improve readability on high-resolution displays."));
                font_size_row.connect_value_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let val = row.value() as i32;
                        config.borrow_mut().sub_font_size = val;
                        let _ = config.borrow().save();
                        if let Ok(p) = player.try_borrow() {
                            p.set_property_string("sub-font-size", &val.to_string());
                        }
                    }
                });
                font_group.add(&font_size_row);

                // Sub Scale (SpinRow, percent) — multiplies Font Size for SRT and also
                // scales ASS/SSA dialogue (sub-font-size doesn't affect ASS styles)
                let sub_scale_adj = gtk::Adjustment::new(
                    config.borrow().sub_scale as f64, 50.0, 200.0, 5.0, 10.0, 0.0
                );
                let sub_scale_row = adw::SpinRow::new(Some(&sub_scale_adj), 5.0, 0);
                sub_scale_row.set_title("Scale (%)");
                sub_scale_row.set_subtitle("sub-scale — also ASS/SSA subtitles");
                sub_scale_row.set_tooltip_text(Some("Subtitle scale factor (sub-scale), 100% = original size.\nPlain text (SRT): multiplies Font Size.\nASS/SSA: scales dialogue (Font Size has no effect there);\nsigns/typesetting are left unchanged.\nDefault: 100%. Range: 50-200%."));
                sub_scale_row.connect_value_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let val = row.value().round() as i32;
                        config.borrow_mut().sub_scale = val;
                        let _ = config.borrow().save();
                        if let Ok(p) = player.try_borrow() {
                            p.set_property_string("sub-scale", &format!("{:.2}", val as f64 / 100.0));
                        }
                    }
                });
                font_group.add(&sub_scale_row);

                // Style group
                let style_group = adw::PreferencesGroup::new();
                style_group.set_title("Style");
                style_group.set_description(Some("Border, shadow and position"));

                // Sub Bold (SwitchRow)
                let bold_row = adw::SwitchRow::new();
                bold_row.set_title("Bold");
                bold_row.set_subtitle("Force bold style on all subtitles (sub-bold)");
                bold_row.set_tooltip_text(Some("Force bold rendering on all subtitle text (sub-bold).\nUseful for thin fonts that are hard to read on video.\nDoes not affect ASS/SSA styled subtitles."));
                bold_row.set_active(config.borrow().sub_bold);
                bold_row.connect_active_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let val = row.is_active();
                        config.borrow_mut().sub_bold = val;
                        let _ = config.borrow().save();
                        if let Ok(p) = player.try_borrow() {
                            p.set_property_string("sub-bold", if val { "yes" } else { "no" });
                        }
                    }
                });
                style_group.add(&bold_row);

                // Sub Italic (SwitchRow)
                let italic_row = adw::SwitchRow::new();
                italic_row.set_title("Italic");
                italic_row.set_subtitle("Force italic style on all subtitles (sub-italic)");
                italic_row.set_tooltip_text(Some("Force italic rendering on all subtitle text (sub-italic).\nApplies to SRT and other plain text subtitle formats.\nDoes not affect ASS/SSA styled subtitles."));
                italic_row.set_active(config.borrow().sub_italic);
                italic_row.connect_active_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let val = row.is_active();
                        config.borrow_mut().sub_italic = val;
                        let _ = config.borrow().save();
                        if let Ok(p) = player.try_borrow() {
                            p.set_property_string("sub-italic", if val { "yes" } else { "no" });
                        }
                    }
                });
                style_group.add(&italic_row);

                // Sub Border Style (ComboRow)
                let border_style_values = ["outline-and-shadow", "opaque-box", "background-box"];
                let border_style_labels = [
                    "Outline and Shadow",
                    "Opaque Box",
                    "Background Box",
                ];
                let border_style_model = gtk::StringList::new(&border_style_labels);
                let border_style_row = adw::ComboRow::new();
                border_style_row.set_title("Border Style");
                border_style_row.set_subtitle("How subtitle borders are rendered (sub-border-style)");
                border_style_row.set_tooltip_text(Some("Border Style (sub-border-style)\n\n\
                    • Outline and Shadow — text outline + drop shadow\n\
                    • Opaque Box — solid box behind each character\n\
                    • Background Box — semi-transparent box behind text"));
                border_style_row.set_model(Some(&border_style_model));
                let current_border_style = config.borrow().sub_border_style.clone();
                border_style_row.set_selected(
                    border_style_values.iter().position(|v| *v == current_border_style).unwrap_or(0) as u32
                );
                border_style_row.connect_selected_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let idx = row.selected() as usize;
                        if idx < border_style_values.len() {
                            let val = border_style_values[idx];
                            config.borrow_mut().sub_border_style = val.to_string();
                            let _ = config.borrow().save();
                            if let Ok(p) = player.try_borrow() {
                                p.set_property_string("sub-border-style", val);
                            }
                        }
                    }
                });
                style_group.add(&border_style_row);

                // Sub Border Size (SpinRow, step 0.5)
                let border_adj = gtk::Adjustment::new(
                    config.borrow().sub_border_size, 0.0, 10.0, 0.5, 1.0, 0.0
                );
                let border_row = adw::SpinRow::new(Some(&border_adj), 0.5, 1);
                border_row.set_title("Border Size");
                border_row.set_subtitle("Outline thickness around subtitle text (sub-border-size)");
                border_row.set_tooltip_text(Some("Thickness of the outline around subtitle text (sub-border-size).\nDefault: 3.0. Range: 0-10, step 0.5.\nHigher values improve readability on bright backgrounds."));
                border_row.connect_value_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let val = row.value();
                        config.borrow_mut().sub_border_size = val;
                        let _ = config.borrow().save();
                        if let Ok(p) = player.try_borrow() {
                            p.set_property_string("sub-border-size", &val.to_string());
                        }
                    }
                });
                style_group.add(&border_row);

                // Sub Shadow Offset (SpinRow, step 0.1)
                let shadow_adj = gtk::Adjustment::new(
                    config.borrow().sub_shadow_offset, 0.0, 5.0, 0.1, 0.5, 0.0
                );
                let shadow_row = adw::SpinRow::new(Some(&shadow_adj), 0.1, 1);
                shadow_row.set_title("Shadow Offset");
                shadow_row.set_subtitle("Shadow distance for readability (sub-shadow-offset)");
                shadow_row.set_tooltip_text(Some("Distance of the drop shadow behind subtitle text (sub-shadow-offset).\nDefault: 0.5. Range: 0-5, step 0.1.\nAdds depth and improves readability on complex backgrounds."));
                shadow_row.connect_value_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let val = row.value();
                        config.borrow_mut().sub_shadow_offset = val;
                        let _ = config.borrow().save();
                        if let Ok(p) = player.try_borrow() {
                            p.set_property_string("sub-shadow-offset", &val.to_string());
                        }
                    }
                });
                style_group.add(&shadow_row);

                // Sub Margin Y (SpinRow)
                let margin_adj = gtk::Adjustment::new(
                    config.borrow().sub_margin_y as f64, 0.0, 100.0, 1.0, 5.0, 0.0
                );
                let margin_row = adw::SpinRow::new(Some(&margin_adj), 1.0, 0);
                margin_row.set_title("Bottom Margin");
                margin_row.set_subtitle("Distance from bottom edge in pixels (sub-margin-y)");
                margin_row.set_tooltip_text(Some("Vertical distance from the bottom edge of the video (sub-margin-y).\nDefault: 7. Range: 0-100 pixels.\nHigher values move subtitles further up from the bottom."));
                margin_row.connect_value_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let val = row.value() as i32;
                        config.borrow_mut().sub_margin_y = val;
                        let _ = config.borrow().save();
                        if let Ok(p) = player.try_borrow() {
                            p.set_property_string("sub-margin-y", &val.to_string());
                        }
                    }
                });
                style_group.add(&margin_row);

                // Encoding group
                let encoding_group = adw::PreferencesGroup::new();
                encoding_group.set_title("Encoding");

                // Sub Codepage (ComboRow)
                let codepage_values = ["windows-1250", "utf-8", "latin1", "cp1251", "cp1252"];
                let codepage_labels = [
                    "Windows-1250 (Central European)",
                    "UTF-8 (Unicode)",
                    "Latin-1 (Western European)",
                    "CP1251 (Cyrillic)",
                    "CP1252 (Western European)",
                ];
                let codepage_model = gtk::StringList::new(&codepage_labels);
                let codepage_row = adw::ComboRow::new();
                codepage_row.set_title("Character Encoding");
                codepage_row.set_subtitle("Fallback encoding for non-UTF8 subtitle files (sub-codepage)");
                codepage_row.set_tooltip_text(Some("Character Encoding (sub-codepage)\n\n\
                    • Windows-1250 — Central European (Serbian, Czech, Polish)\n\
                    • UTF-8 — Unicode, modern subtitle files\n\
                    • Latin-1 — Western European languages\n\
                    • CP1251 — Cyrillic (Russian, Bulgarian)\n\
                    • CP1252 — Western European (Windows)"));
                codepage_row.set_model(Some(&codepage_model));
                let current_codepage = config.borrow().sub_codepage.clone();
                codepage_row.set_selected(
                    codepage_values.iter().position(|v| *v == current_codepage).unwrap_or(0) as u32
                );
                codepage_row.connect_selected_notify({
                    let config = config.clone();
                    let player = player.clone();
                    move |row| {
                        let idx = row.selected() as usize;
                        if idx < codepage_values.len() {
                            let val = codepage_values[idx];
                            config.borrow_mut().sub_codepage = val.to_string();
                            let _ = config.borrow().save();
                            if let Ok(p) = player.try_borrow() {
                                p.set_property_string("sub-codepage", val);
                            }
                        }
                    }
                });
                encoding_group.add(&codepage_row);

                subtitle_page.add(&font_group);
                subtitle_page.add(&encoding_group);
                subtitle_page.add(&style_group);
                prefs.add(&subtitle_page);

                // DLNA page
                let dlna_page = adw::PreferencesPage::new();
                dlna_page.set_title("DLNA");
                dlna_page.set_icon_name(Some("network-server-symbolic"));

                let dlna_group = adw::PreferencesGroup::new();
                dlna_group.set_title("DLNA Server");
                dlna_group.set_description(Some("Configure DLNA/UPnP media server connection"));

                // Default server display with tooltip
                let default_server_tooltip = "The default DLNA server is used when opening the DLNA\n\
                    browser from the header bar. Saves discovery time by\n\
                    connecting directly to the saved server URL.\n\
                    Set via 'Add to Default' button below after discovering servers.";

                // Default server box (plain box instead of ActionRow)
                let default_server_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
                default_server_box.set_margin_top(8);
                default_server_box.set_margin_bottom(8);
                default_server_box.set_margin_start(12);
                default_server_box.set_margin_end(12);

                let default_title = gtk::Label::new(Some("Default Server"));
                default_title.set_halign(gtk::Align::Start);
                default_title.add_css_class("heading");
                default_server_box.append(&default_title);

                let default_subtitle = gtk::Label::new(None);
                default_subtitle.set_halign(gtk::Align::Start);
                default_subtitle.add_css_class("dim-label");
                default_subtitle.set_wrap(true);
                default_subtitle.set_wrap_mode(gtk::pango::WrapMode::Word);

                // Load default server from config
                if let Some((url, name)) = config.borrow().get_dlna_server() {
                    default_subtitle.set_text(&format!("{}\n{}", name, url));
                } else {
                    default_subtitle.set_text("No default server set");
                }

                default_server_box.append(&default_subtitle);

                // Wrap in ListBoxRow
                let default_row = gtk::ListBoxRow::new();
                default_row.set_activatable(false);
                default_row.set_child(Some(&default_server_box));

                // Create ListBox with boxed-list style
                let default_listbox = gtk::ListBox::new();
                default_listbox.set_selection_mode(gtk::SelectionMode::None);
                default_listbox.add_css_class("boxed-list");
                default_listbox.append(&default_row);
                default_listbox.set_tooltip_text(Some(default_server_tooltip));

                dlna_group.add(&default_listbox);

                dlna_page.add(&dlna_group);

                // Available servers group
                let servers_group = adw::PreferencesGroup::new();
                servers_group.set_title("Available Servers");
                servers_group.set_description(Some("Click 'Search DLNA' to discover servers on your network"));
                servers_group.set_tooltip_text(Some("Discovers DLNA/UPnP media servers on your local network\nvia SSDP protocol (3 second scan). Select a server from\nthe list and click 'Add to Default' to save it."));

                // ScrolledWindow for server list
                let servers_scroll = gtk::ScrolledWindow::new();
                servers_scroll.set_min_content_height(200);
                servers_scroll.set_max_content_height(300);
                servers_scroll.set_vexpand(false);

                let servers_listbox = gtk::ListBox::new();
                servers_listbox.set_selection_mode(gtk::SelectionMode::Single);
                servers_listbox.add_css_class("boxed-list");

                servers_scroll.set_child(Some(&servers_listbox));

                // Add scrolled window directly to group (without extra ListBox wrapper)
                servers_group.add(&servers_scroll);
                dlna_page.add(&servers_group);

                // Buttons group (no title, no boxed-list style)
                let buttons_group = adw::PreferencesGroup::new();

                // Button box with proper alignment
                let button_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                button_box.set_margin_top(6);
                button_box.set_margin_bottom(6);
                button_box.set_margin_start(6);
                button_box.set_margin_end(6);

                // Search button (left aligned)
                let search_btn = gtk::Button::with_label("Search DLNA");
                search_btn.set_tooltip_text(Some("Scan local network for DLNA/UPnP media servers (3s timeout)"));
                search_btn.set_halign(gtk::Align::Start);
                search_btn.set_hexpand(false);
                button_box.append(&search_btn);

                // Spacer to push next button to the right
                let spacer = gtk::Box::new(gtk::Orientation::Horizontal, 0);
                spacer.set_hexpand(true);
                button_box.append(&spacer);

                // Add to default button (right aligned, initially disabled)
                let add_default_btn = gtk::Button::with_label("Add to Default");
                add_default_btn.set_tooltip_text(Some("Save selected server as default for quick access\nfrom the DLNA button in the header bar"));
                add_default_btn.set_halign(gtk::Align::End);
                add_default_btn.set_hexpand(false);
                add_default_btn.set_sensitive(false); // Disabled until server selected
                button_box.append(&add_default_btn);

                // Add button box to group (without ListBox wrapper to avoid border)
                buttons_group.add(&button_box);
                dlna_page.add(&buttons_group);

                // Enable "Add to Default" when server is selected
                servers_listbox.connect_row_selected({
                    let add_default_btn = add_default_btn.clone();
                    move |_, selected_row| {
                        add_default_btn.set_sensitive(selected_row.is_some());
                    }
                });

                // Search button functionality
                search_btn.connect_clicked({
                    let servers_listbox = servers_listbox.clone();
                    let dlna_client = dlna_client.clone();
                    move |btn| {
                        btn.set_sensitive(false);
                        btn.set_label("Searching...");

                        // Clear existing servers
                        while let Some(row) = servers_listbox.first_child() {
                            servers_listbox.remove(&row);
                        }

                        // Add searching indicator
                        let searching_row = gtk::ListBoxRow::new();
                        let searching_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
                        searching_box.set_margin_top(8);
                        searching_box.set_margin_bottom(8);
                        searching_box.set_margin_start(12);
                        searching_box.set_margin_end(12);

                        let searching_label = gtk::Label::new(Some("Searching for DLNA servers..."));
                        searching_label.set_halign(gtk::Align::Start);
                        searching_box.append(&searching_label);

                        searching_row.set_child(Some(&searching_box));
                        searching_row.set_activatable(false);
                        servers_listbox.append(&searching_row);

                        // Perform discovery using glib timeout (runs on main thread)
                        // Note: This will block UI for ~3s during discovery
                        glib::timeout_add_local_once(std::time::Duration::from_millis(100), {
                            let servers_listbox = servers_listbox.clone();
                            let btn = btn.clone();
                            let dlna_client = dlna_client.clone();

                            move || {
                                // Clear searching indicator
                                while let Some(row) = servers_listbox.first_child() {
                                    servers_listbox.remove(&row);
                                }

                                // Perform discovery (blocks for ~3s)
                                let client = dlna_client.borrow();
                                let discovery_result = client.discover_servers(3);
                                drop(client);

                                match discovery_result {
                                    Ok(servers) => {
                                        if servers.is_empty() {
                                            // No servers found
                                            let no_servers_row = gtk::ListBoxRow::new();
                                            let no_servers_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
                                            no_servers_box.set_margin_top(8);
                                            no_servers_box.set_margin_bottom(8);
                                            no_servers_box.set_margin_start(12);
                                            no_servers_box.set_margin_end(12);

                                            let label = gtk::Label::new(Some("No DLNA servers found on network"));
                                            label.set_halign(gtk::Align::Start);
                                            label.add_css_class("dim-label");
                                            no_servers_box.append(&label);

                                            no_servers_row.set_child(Some(&no_servers_box));
                                            no_servers_row.set_activatable(false);
                                            servers_listbox.append(&no_servers_row);
                                        } else {
                                            // Populate with found servers
                                            for server in servers {
                                                let server_row = gtk::ListBoxRow::new();
                                                server_row.set_activatable(true);

                                                let server_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
                                                server_box.set_margin_top(8);
                                                server_box.set_margin_bottom(8);
                                                server_box.set_margin_start(12);
                                                server_box.set_margin_end(12);

                                                // Server name
                                                let name_label = gtk::Label::new(Some(&server.friendly_name));
                                                name_label.set_halign(gtk::Align::Start);
                                                name_label.add_css_class("heading");
                                                server_box.append(&name_label);

                                                // Server URL
                                                let url_label = gtk::Label::new(Some(&server.url));
                                                url_label.set_halign(gtk::Align::Start);
                                                url_label.add_css_class("dim-label");
                                                url_label.add_css_class("caption");
                                                server_box.append(&url_label);

                                                server_row.set_child(Some(&server_box));

                                                // Store server data in row
                                                unsafe {
                                                    server_row.set_data("dlna_server_url", server.url.clone());
                                                    server_row.set_data("dlna_server_name", server.friendly_name.clone());
                                                }

                                                servers_listbox.append(&server_row);
                                            }
                                        }
                                    }
                                    Err(e) => {
                                        // Discovery failed
                                        let error_row = gtk::ListBoxRow::new();
                                        let error_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
                                        error_box.set_margin_top(8);
                                        error_box.set_margin_bottom(8);
                                        error_box.set_margin_start(12);
                                        error_box.set_margin_end(12);

                                        let label = gtk::Label::new(Some(&format!("Discovery failed: {}", e)));
                                        label.set_halign(gtk::Align::Start);
                                        label.add_css_class("error");
                                        error_box.append(&label);

                                        error_row.set_child(Some(&error_box));
                                        error_row.set_activatable(false);
                                        servers_listbox.append(&error_row);
                                    }
                                }

                                // Re-enable button
                                btn.set_sensitive(true);
                                btn.set_label("Search DLNA");
                            }
                        });
                    }
                });

                // Add to default button functionality
                add_default_btn.connect_clicked({
                    let servers_listbox = servers_listbox.clone();
                    let default_subtitle = default_subtitle.clone();
                    let dlna_server = dlna_server.clone();
                    let config = config.clone();
                    move |_| {
                        if let Some(selected) = servers_listbox.selected_row() {
                            // Get server data from row
                            let server_url: Option<String> = unsafe { selected.steal_data("dlna_server_url") };
                            let server_name: Option<String> = unsafe { selected.steal_data("dlna_server_name") };

                            if let (Some(url), Some(name)) = (server_url.clone(), server_name.clone()) {
                                // Update default server subtitle
                                default_subtitle.set_text(&format!("{}\n{}", name, url));

                                // Create DlnaServer and store in shared state
                                let server = crate::dlna::DlnaServer {
                                    friendly_name: name.clone(),
                                    url: url.clone(),
                                    device_type: String::new(),
                                };

                                *dlna_server.borrow_mut() = Some(server);

                                println!("Set default DLNA server: {} ({})", name, url);

                                // Save to config file
                                let mut cfg = config.borrow_mut();
                                cfg.set_dlna_server(url.clone(), name.clone());
                                if let Err(e) = cfg.save() {
                                    eprintln!("Failed to save config: {}", e);
                                } else {
                                    println!("Config saved successfully");
                                }
                            }

                            // Re-set data for future selections
                            if let (Some(url), Some(name)) = (server_url, server_name) {
                                unsafe {
                                    selected.set_data("dlna_server_url", url);
                                    selected.set_data("dlna_server_name", name);
                                }
                            }
                        }
                    }
                });
                prefs.add(&dlna_page);

                // Bookmarks page
                let bookmarks_page = adw::PreferencesPage::new();
                bookmarks_page.set_title("Bookmarks");
                bookmarks_page.set_icon_name(Some("user-bookmarks-symbolic"));

                let bookmarks_group = adw::PreferencesGroup::new();
                bookmarks_group.set_title("Bookmark Folders");
                bookmarks_group.set_description(Some("Folders that appear in the Open menu for quick browsing"));
                bookmarks_group.set_tooltip_text(Some("Bookmark folders provide quick access to your video directories.\nAdded folders appear in the Open button popover where you can\nbrowse their contents, navigate subfolders, and play videos.\nUse the trash icon to remove a folder from the list."));

                // ScrolledWindow for bookmark list
                let bookmarks_scroll = gtk::ScrolledWindow::new();
                bookmarks_scroll.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Automatic);
                bookmarks_scroll.set_min_content_height(200);
                bookmarks_scroll.set_max_content_height(400);
                bookmarks_scroll.set_propagate_natural_height(true);

                let bookmarks_listbox = gtk::ListBox::new();
                bookmarks_listbox.set_selection_mode(gtk::SelectionMode::None);
                bookmarks_listbox.add_css_class("boxed-list");
                bookmarks_scroll.set_child(Some(&bookmarks_listbox));

                // Helper to populate bookmarks list in preferences
                // Use Rc<RefCell<Option<...>>> to break circular reference (closure references itself)
                let populate_bookmarks_prefs: Rc<RefCell<Option<Rc<dyn Fn()>>>> = Rc::new(RefCell::new(None));
                *populate_bookmarks_prefs.borrow_mut() = Some(Rc::new({
                    let bookmarks_listbox = bookmarks_listbox.clone();
                    let config = config.clone();
                    let populate_bookmarks_prefs = populate_bookmarks_prefs.clone();
                    move || {
                        while let Some(row) = bookmarks_listbox.first_child() {
                            bookmarks_listbox.remove(&row);
                        }

                        let folders = config.borrow().bookmark_folders.clone();

                        if folders.is_empty() {
                            let placeholder = gtk::Label::new(Some("No bookmark folders added"));
                            placeholder.add_css_class("dim-label");
                            placeholder.set_margin_top(20);
                            placeholder.set_margin_bottom(20);
                            let row = gtk::ListBoxRow::new();
                            row.set_activatable(false);
                            row.set_child(Some(&placeholder));
                            bookmarks_listbox.append(&row);
                            return;
                        }

                        for folder_path in &folders {
                            let row = gtk::ListBoxRow::new();
                            row.set_activatable(false);

                            let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                            hbox.set_margin_top(8);
                            hbox.set_margin_bottom(8);
                            hbox.set_margin_start(12);
                            hbox.set_margin_end(12);

                            let icon = gtk::Image::from_icon_name("folder-symbolic");
                            hbox.append(&icon);

                            let path_label = gtk::Label::new(Some(folder_path));
                            path_label.set_xalign(0.0);
                            path_label.set_hexpand(true);
                            path_label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                            hbox.append(&path_label);

                            // Remove button
                            let remove_btn = gtk::Button::from_icon_name("user-trash-symbolic");
                            remove_btn.add_css_class("flat");
                            remove_btn.set_valign(gtk::Align::Center);

                            let folder_path_clone = folder_path.clone();
                            let config_clone = config.clone();
                            let populate_ref = populate_bookmarks_prefs.clone();
                            remove_btn.connect_clicked(move |_| {
                                config_clone.borrow_mut().remove_bookmark_folder(&folder_path_clone);
                                let _ = config_clone.borrow().save();
                                if let Some(f) = populate_ref.borrow().as_ref() {
                                    f();
                                }
                            });

                            hbox.append(&remove_btn);
                            row.set_child(Some(&hbox));
                            bookmarks_listbox.append(&row);
                        }
                    }
                }));

                // Initial populate
                if let Some(f) = populate_bookmarks_prefs.borrow().as_ref() {
                    f();
                }

                bookmarks_group.add(&bookmarks_scroll);
                bookmarks_page.add(&bookmarks_group);

                // Add Folder button
                let add_folder_group = adw::PreferencesGroup::new();
                let add_folder_box = gtk::Box::new(gtk::Orientation::Horizontal, 12);
                add_folder_box.set_margin_top(6);
                add_folder_box.set_margin_bottom(6);
                add_folder_box.set_margin_start(6);

                let add_folder_btn = gtk::Button::with_label("Add Folder");
                add_folder_btn.set_tooltip_text(Some("Opens a folder picker to select a directory.\nThe folder will appear in the Open menu popover\nfor quick browsing of local video files."));
                add_folder_btn.set_halign(gtk::Align::Start);
                add_folder_btn.connect_clicked({
                    let config = config.clone();
                    let window = window.clone();
                    let populate_bookmarks_prefs = populate_bookmarks_prefs.clone();
                    move |_| {
                        let dialog = gtk::FileDialog::builder()
                            .title("Select Bookmark Folder")
                            .modal(true)
                            .build();

                        dialog.select_folder(Some(&window), gio::Cancellable::NONE, {
                            let config = config.clone();
                            let populate_bookmarks_prefs = populate_bookmarks_prefs.clone();
                            move |result| {
                                if let Ok(folder) = result {
                                    if let Some(path) = folder.path() {
                                        let path_str = path.to_string_lossy().to_string();
                                        config.borrow_mut().add_bookmark_folder(path_str);
                                        let _ = config.borrow().save();
                                        if let Some(f) = populate_bookmarks_prefs.borrow().as_ref() {
                                            f();
                                        }
                                    }
                                }
                            }
                        });
                    }
                });
                add_folder_box.append(&add_folder_btn);
                add_folder_group.add(&add_folder_box);
                bookmarks_page.add(&add_folder_group);

                prefs.add(&bookmarks_page);

                // Allow resize for dialog overlay
                window.set_resizable(true);
                prefs.connect_closed({
                    let window = window.clone();
                    move |_| {
                        if !window.is_fullscreen() {
                            window.set_resizable(false);
                        }
                    }
                });
                prefs.present(Some(&window));
            }
        });
        menu_box.append(&preferences_btn);

        // About button
        let about_btn = gtk::Button::new();
        about_btn.set_label("About MPVg");
        about_btn.set_has_frame(false);
        about_btn.connect_clicked({
            let window = window.clone();
            let menu_popover = menu_popover.clone();
            move |_| {
                menu_popover.popdown();

                // Create about dialog
                let about = adw::AboutDialog::new();
                about.set_application_name("MPVg");
                about.set_application_icon(APP_ID);
                about.set_version(env!("CARGO_PKG_VERSION"));
                about.set_copyright("© 2025–2026");
                about.set_developers(&["Milos", "Claude.ai"]);
                about.set_comments("Video player for GNOME powered by mpv");
                about.set_website("https://github.com/m110s/MPVg");
                about.set_issue_url("https://github.com/m110s/MPVg/issues");
                about.set_license_type(gtk::License::Gpl30);
                // Projects whose code, ideas and design MPVg builds on
                about.add_acknowledgement_section(
                    Some("Inspired by"),
                    &[
                        "Celluloid https://celluloid-player.github.io/",
                        "EcoTubeHQ Player https://github.com/ecotubehq/player",
                        "Cine https://github.com/diegopvlk/Cine",
                    ],
                );

                // Allow resize for dialog overlay
                window.set_resizable(true);
                about.connect_closed({
                    let window = window.clone();
                    move |_| {
                        if !window.is_fullscreen() {
                            window.set_resizable(false);
                        }
                    }
                });
                about.present(Some(&window));
            }
        });
        menu_box.append(&about_btn);

        menu_popover.set_child(Some(&menu_box));
        menu_button.set_popover(Some(&menu_popover));
        hide_tooltip_while_open(&menu_button, &menu_popover);
        *menu_popover_ref.borrow_mut() = Some(menu_popover.clone());

        // GestureClick for cross-popover close on hamburger button
        let menu_gesture = gtk::GestureClick::new();
        menu_gesture.connect_pressed({
            let menu_popover = menu_popover.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            move |gesture, _, _, _| {
                if menu_popover.is_visible() {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    menu_popover.popdown();
                } else {
                    if let Some(pop) = dlna_popover_ref.borrow().as_ref() {
                        if pop.is_visible() { pop.popdown(); }
                    }
                    if let Some(pop) = recent_popover_ref.borrow().as_ref() {
                        if pop.is_visible() { pop.popdown(); }
                    }
                    if let Some(pop) = audio_popover_ref.borrow().as_ref() {
                        if pop.is_visible() { pop.popdown(); }
                    }
                    if let Some(pop) = subtitle_popover_ref.borrow().as_ref() {
                        if pop.is_visible() { pop.popdown(); }
                    }
                    if let Some(pop) = open_popover_ref.borrow().as_ref() {
                        if pop.is_visible() { pop.popdown(); }
                    }
                    if let Some(pop) = volume_popover_ref.borrow().as_ref() {
                        if pop.is_visible() { pop.popdown(); }
                    }
                    glib::timeout_add_local_once(std::time::Duration::from_millis(50), {
                        let menu_popover = menu_popover.clone();
                        move || { menu_popover.popup(); }
                    });
                }
            }
        });
        menu_button.add_controller(menu_gesture);

        let fullscreen_header_btn = gtk::Button::new();
        fullscreen_header_btn.set_icon_name("mpvg-fullscreen-symbolic");
        fullscreen_header_btn.set_tooltip_text(Some("Fullscreen"));
        fullscreen_header_btn.connect_clicked({
            let window = window.clone();
            move |_| {
                if window.is_fullscreen() {
                    window.unfullscreen();
                    let w = window.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                        w.set_resizable(false);
                    });
                } else {
                    window.set_resizable(true);
                    window.fullscreen();
                }
            }
        });

        let info_btn = gtk::Button::new();
        info_btn.set_icon_name("mpvg-stats-symbolic");
        info_btn.set_tooltip_text(Some("Stats (Shift+I)"));
        info_btn.connect_clicked({
            let player = player.clone();
            move |_| {
                if let Ok(p) = player.try_borrow() {
                    p.toggle_stats();
                }
            }
        });

        header_bar.pack_end(&menu_button);
        header_bar.pack_end(&info_btn);
        header_bar.pack_end(&fullscreen_header_btn);

        main_overlay.add_overlay(&header_bar);

        // Volume OSD overlay (top-right corner)
        let volume_osd = gtk::Label::new(Some("Volume: 100%"));
        volume_osd.set_halign(gtk::Align::End);
        volume_osd.set_valign(gtk::Align::Start);
        volume_osd.set_margin_top(90); // Below header bar, moved down more
        volume_osd.set_margin_end(40); // More spacing from right edge
        volume_osd.add_css_class("title-2"); // Larger font size
        volume_osd.set_visible(false); // Hidden by default

        // Apply custom CSS for transparent background
        let osd_css_provider = gtk::CssProvider::new();
        osd_css_provider.load_from_string("
            .volume-osd {
                background: transparent;
                color: white;
                text-shadow: 2px 2px 4px rgba(0,0,0,0.8);
            }
        ");
        gtk::style_context_add_provider_for_display(
            &gtk::prelude::WidgetExt::display(&volume_osd),
            &osd_css_provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        volume_osd.add_css_class("volume-osd");

        main_overlay.add_overlay(&volume_osd);

        // FLOATING OSD CONTROLS
        let controls_toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        controls_toolbar.set_valign(gtk::Align::End);
        controls_toolbar.set_halign(gtk::Align::Fill);
        controls_toolbar.add_css_class("toolbar");
        controls_toolbar.add_css_class("osd");

        let transport_box = gtk::Box::new(gtk::Orientation::Horizontal, 4);

        let seek_back_btn = gtk::Button::new();
        seek_back_btn.set_icon_name("mpvg-seek-backward-symbolic");
        seek_back_btn.set_tooltip_text(Some("Seek backward 5s"));
        seek_back_btn.connect_clicked({
            let player = player.clone();
            move |_| {
                if let Ok(mut p) = player.try_borrow_mut() {
                    let _ = p.seek(-5.0);
                }
            }
        });

        let play_pause_btn = gtk::Button::new();
        play_pause_btn.set_icon_name("mpvg-play-symbolic");
        play_pause_btn.set_tooltip_text(Some("Play/Pause"));
        play_pause_btn.connect_clicked({
            let player = player.clone();
            let has_video = has_video.clone();
            let play_pause_btn = play_pause_btn.clone();
            move |_| {
                // Only respond if video is loaded
                if !*has_video.borrow() {
                    return;
                }

                if let Ok(mut p) = player.try_borrow_mut() {
                    if p.observed().paused {
                        let _ = p.play();
                        play_pause_btn.set_icon_name("mpvg-pause-symbolic");
                    } else {
                        let _ = p.pause();
                        play_pause_btn.set_icon_name("mpvg-play-symbolic");
                    }
                }
            }
        });

        let stop_btn = gtk::Button::new();
        stop_btn.set_icon_name("mpvg-stop-symbolic");
        stop_btn.set_tooltip_text(Some("Stop"));
        // stop_btn.connect_clicked is set up after seek_bar/time_labels are created (below)

        let seek_forward_btn = gtk::Button::new();
        seek_forward_btn.set_icon_name("mpvg-seek-forward-symbolic");
        seek_forward_btn.set_tooltip_text(Some("Seek forward 5s"));
        seek_forward_btn.connect_clicked({
            let player = player.clone();
            move |_| {
                if let Ok(mut p) = player.try_borrow_mut() {
                    let _ = p.seek(5.0);
                }
            }
        });

        transport_box.append(&seek_back_btn);
        transport_box.append(&play_pause_btn);
        transport_box.append(&stop_btn);
        transport_box.append(&seek_forward_btn);

        let seek_area = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        seek_area.set_hexpand(true);

        let current_time_label = gtk::Label::new(Some("00:00"));
        current_time_label.add_css_class("numeric");

        // Seekbar: range 0..duration (seconds), like Ecotube
        // Range updated by 250ms timer when duration changes
        let seek_bar = gtk::Scale::new(gtk::Orientation::Horizontal, None::<&gtk::Adjustment>);
        seek_bar.set_range(0.0, 1.0);
        seek_bar.set_hexpand(true);
        seek_bar.set_draw_value(false);
        seek_bar.set_value(0.0);
        seek_bar.set_can_focus(false);
        seek_bar.set_sensitive(false); // Disabled until video is loaded

        // Seeking from the seekbar works like mpv's OSC:
        // - while dragging: every change is sent immediately as a KEYFRAME seek (fast — mpv shows
        //   a frame right away; a pending seek is replaced by the newer one inside mpv, and mpv
        //   shows a frame before starting the next one, so the picture follows the knob)
        // - on button release: one EXACT seek to the final position
        // - other changes (scroll wheel): exact seek
        // Old approach (exact hr-seek every 50ms) was choppy: each exact seek decodes from the
        // previous keyframe, a newer seek aborted it before a frame was shown → big jumps.
        let seek_dragging = Rc::new(Cell::new(false));
        let last_drag_seek = Rc::new(Cell::new(None::<f64>));
        // Position updates (250ms timer) must not move the knob while dragging, nor shortly after
        // the release until mpv finished the exact seek (time-pos is still the old position).
        let seek_hold_until = Rc::new(Cell::new(None::<std::time::Instant>));

        let send_seek = {
            let player = player.clone();
            let has_video = has_video.clone();
            let seek_hold_until = seek_hold_until.clone();
            move |time: f64, exact: bool| {
                if !*has_video.borrow() { return; }
                seek_hold_until.set(Some(std::time::Instant::now() + std::time::Duration::from_millis(500)));
                if let Ok(mut p) = player.try_borrow_mut() {
                    // Drain MPV event queue before sending a new seek (async replies accumulate)
                    p.process_events();
                    let _ = p.seek_to(time, exact);
                }
            }
        };

        // change-value: only fires on USER interaction (drag, click, scroll) — NOT on set_value()
        seek_bar.connect_change_value({
            let seek_dragging = seek_dragging.clone();
            let last_drag_seek = last_drag_seek.clone();
            let send_seek = send_seek.clone();
            move |scale, _scroll_type, value| {
                // GTK may report a value outside the range (it clamps later)
                let adj = scale.adjustment();
                let value = value.clamp(adj.lower(), adj.upper());
                if seek_dragging.get() {
                    // Mouse events may pile up — skip identical seeks (like the OSC)
                    if last_drag_seek.get() != Some(value) {
                        last_drag_seek.set(Some(value));
                        send_seek(value, false);
                    }
                } else {
                    send_seek(value, true);
                }
                glib::Propagation::Proceed
            }
        });

        // Button press/release on the seekbar. EventControllerLegacy in the capture phase sees the
        // raw events before GtkRange's own gestures (which would cancel a GestureClick/Drag of ours).
        let seek_buttons = gtk::EventControllerLegacy::new();
        seek_buttons.set_propagation_phase(gtk::PropagationPhase::Capture);
        seek_buttons.connect_event({
            let seek_bar = seek_bar.clone();
            let seek_dragging = seek_dragging.clone();
            let last_drag_seek = last_drag_seek.clone();
            let send_seek = send_seek.clone();
            move |_, event| {
                let primary = event
                    .downcast_ref::<gtk::gdk::ButtonEvent>()
                    .map_or(false, |b| b.button() == gtk::gdk::BUTTON_PRIMARY);
                match event.event_type() {
                    gtk::gdk::EventType::ButtonPress if primary => {
                        seek_dragging.set(true);
                        last_drag_seek.set(None);
                    }
                    gtk::gdk::EventType::ButtonRelease if primary && seek_dragging.get() => {
                        seek_dragging.set(false);
                        // Land exactly where the knob was released (only if the user moved it)
                        if last_drag_seek.replace(None).is_some() {
                            send_seek(seek_bar.value(), true);
                        }
                    }
                    _ => {}
                }
                glib::Propagation::Proceed
            }
        });
        seek_bar.add_controller(seek_buttons);


        let total_time_label = gtk::Label::new(Some("00:00"));
        total_time_label.add_css_class("numeric");

        // Time display mode: false = duration, true = remaining time
        // Load from config
        let time_remaining_mode = Rc::new(RefCell::new(config.borrow().time_remaining_mode));

        // Click handler to toggle between duration and remaining time
        let time_label_click = gtk::GestureClick::new();
        time_label_click.set_button(1); // left click
        time_label_click.connect_released({
            let time_remaining_mode = time_remaining_mode.clone();
            let total_time_label = total_time_label.clone();
            let player = player.clone();
            let config = config.clone();
            move |_, _, _, _| {
                let mut mode = time_remaining_mode.borrow_mut();
                *mode = !*mode;

                // Save to config
                config.borrow_mut().time_remaining_mode = *mode;
                if let Err(e) = config.borrow().save() {
                    eprintln!("Failed to save config: {}", e);
                }

                // Update label immediately
                if let Ok(p) = player.try_borrow() {
                    let duration = p.observed().duration;
                    let time_pos = p.observed().time_pos;
                    if duration > 0.0 {
                        let show_hours = duration >= 3600.0;
                        if *mode {
                            // Remaining time mode
                            let remaining = duration - time_pos;
                            total_time_label.set_text(&format!("-{}", format_time(remaining, show_hours)));
                        } else {
                            // Duration mode (with space to reserve minus sign width)
                            total_time_label.set_text(&format!(" {}", format_time(duration, show_hours)));
                        }
                    }
                }
            }
        });
        total_time_label.add_controller(time_label_click);

        // Return the UI to the "no video" state (Stop button, playback error)
        let reset_ui_to_idle: Rc<dyn Fn()> = Rc::new({
            let has_video = has_video.clone();
            let pending_video_show = pending_video_show.clone();
            let resize_pending = resize_pending.clone();
            let play_pause_btn = play_pause_btn.clone();
            let video_widget = video_widget.clone();
            let video_stack = video_stack.clone();
            let status_page = status_page.clone();
            let seek_bar = seek_bar.clone();
            let current_time_label = current_time_label.clone();
            let total_time_label = total_time_label.clone();
            let title_label_ref = title_label_ref.clone();
            let populate_audio_tracks = populate_audio_tracks.clone();
            let populate_subtitle_tracks = populate_subtitle_tracks.clone();
            move || {
                *has_video.borrow_mut() = false;
                pending_video_show.set(false);
                resize_pending.set(false);
                // Force render cycle to clear GLArea to black (prevents stale frame flash)
                video_widget.queue_render();
                play_pause_btn.set_icon_name("mpvg-play-symbolic");
                seek_bar.set_value(0.0);
                seek_bar.set_range(0.0, 1.0);
                seek_bar.clear_marks();
                current_time_label.set_text("00:00");
                total_time_label.set_text("00:00");
                video_stack.set_visible_child(&status_page);
                if let Some(label) = title_label_ref.borrow().as_ref() {
                    label.set_text("MPVg Player");
                }
                // Menus show placeholders (has_video is false now)
                populate_audio_tracks();
                populate_subtitle_tracks();
            }
        });

        // Stop button handler (needs seek_bar and time labels to be created first)
        stop_btn.connect_clicked({
            let player = player.clone();
            let reset_ui_to_idle = reset_ui_to_idle.clone();
            move |_| {
                if let Ok(mut p) = player.try_borrow_mut() {
                    // Remove saved position so it doesn't resume after stop
                    p.delete_watch_later_config();
                    let _ = p.stop();
                } else {
                    return;
                }
                reset_ui_to_idle();
            }
        });

        // Seek preview popover (time + thumbnail on hover)
        let seek_popover = gtk::Popover::new();
        seek_popover.set_parent(&seek_bar);
        seek_popover.set_position(gtk::PositionType::Top);
        seek_popover.set_autohide(false);
        seek_popover.set_can_focus(false);
        seek_popover.add_css_class("seek-preview-popover");

        // Popover SIZE MUST STAY CONSTANT while it is open: when its minimum size grows, GTK closes
        // it by itself (gtk_popover_native_layout → is_acceptable_size → popdown). That was the
        // "preview disappears at the first chapter mark" bug: the label went from 1 line (time)
        // to 2 lines (chapter title + time). Hence: separate chapter label that keeps its line
        // (" " when there is no title), ellipsized so a long title can't widen the popover.
        let popover_content = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let popover_image = gtk::Picture::new();
        popover_image.set_size_request(THUMB_WIDTH, 144);
        let popover_chapter = gtk::Label::new(None);
        popover_chapter.add_css_class("heading");
        popover_chapter.set_halign(gtk::Align::Center);
        popover_chapter.set_ellipsize(gtk::pango::EllipsizeMode::End);
        popover_chapter.set_max_width_chars(28);
        popover_chapter.set_visible(false);
        let popover_label = gtk::Label::new(None);
        popover_label.set_halign(gtk::Align::Center);
        popover_content.append(&popover_image);
        popover_content.append(&popover_chapter);
        popover_content.append(&popover_label);
        seek_popover.set_child(Some(&popover_content));

        // Thumbnails from a second mpv instance in a worker thread (see thumbnailer.rs)
        let last_thumb_time: Rc<Cell<f64>> = Rc::new(Cell::new(-1.0));
        let (thumb_tx, thumb_rx) = async_channel::unbounded::<Thumb>();
        let thumbnailer = Rc::new(RefCell::new(Thumbnailer::new(thumb_tx)));
        // Diagnostics: MPVG_DEBUG_HOVER — log seekbar hover / preview popover / thumbnail state
        let debug_hover = std::env::var("MPVG_DEBUG_HOVER").is_ok();
        // Request time per id (debug: thumbnail latency)
        let thumb_requested: Rc<RefCell<std::collections::HashMap<u64, std::time::Instant>>> = Rc::default();
        let thumbs_received = Rc::new(Cell::new(0u64)); // diagnostics (MPVG_DEBUG_SCRUB)
        // How long the last thumbnail took to make (drag throttle adapts to slow sources)
        let thumb_took = Rc::new(Cell::new(std::time::Duration::ZERO));
        glib::spawn_future_local({
            let popover_image = popover_image.clone();
            let thumb_requested = thumb_requested.clone();
            let thumbs_received = thumbs_received.clone();
            let thumb_took = thumb_took.clone();
            async move {
                while let Ok(t) = thumb_rx.recv().await {
                    thumbs_received.set(thumbs_received.get() + 1);
                    thumb_took.set(t.took);
                    if debug_hover {
                        let mut req = thumb_requested.borrow_mut();
                        let ms = req.get(&t.id).map(|i| i.elapsed().as_secs_f64() * 1000.0).unwrap_or(-1.0);
                        let skipped = req.keys().filter(|k| **k < t.id).count();
                        req.retain(|k, _| *k > t.id);
                        println!("HOVER thumb id={} {}x{} in {:.0}ms ({} older requests skipped)", t.id, t.width, t.height, ms, skipped);
                    }
                    let bytes = glib::Bytes::from_owned(t.data);
                    let texture = gtk::gdk::MemoryTexture::new(
                        t.width, t.height, gtk::gdk::MemoryFormat::B8g8r8x8, &bytes, t.stride);
                    popover_image.set_paintable(Some(&texture));
                }
            }
        });

        if debug_hover {
            seek_popover.connect_map(|_| println!("HOVER popover map"));
            seek_popover.connect_unmap(|_| println!("HOVER popover unmap"));
            seek_popover.connect_closed(|_| println!("HOVER popover closed"));
        }

        // Thumbnail request. While DRAGGING at most one per max(150ms, 2 × time the last thumbnail
        // took): the video itself shows the frames, and the thumbnailer competes with the main
        // seek for the GPU decoder (→ software decoding while dragging, thumbnailer.rs) and for
        // disk/network (→ slow sources like a NAS automatically get fewer thumbnails).
        // Measured, main seek frames/s while dragging without → with thumbnails: 1080p no effect,
        // local 4K HEVC 18.4 → 16.7, 4K from NAS 8.0 → 5.8 (one thumbnail per step: 5.5).
        // A deferred request makes sure the last position is shown.
        const THUMB_DRAG_INTERVAL: std::time::Duration = std::time::Duration::from_millis(150);
        let thumb_last_request = Rc::new(Cell::new(std::time::Instant::now() - THUMB_DRAG_INTERVAL));
        let thumb_deferred = Rc::new(Cell::new(None::<f64>));
        let request_thumb: Rc<dyn Fn(f64)> = Rc::new({
            let thumbnailer = thumbnailer.clone();
            let thumb_took = thumb_took.clone();
            let thumb_requested = thumb_requested.clone();
            let seek_dragging = seek_dragging.clone();
            move |time: f64| {
                let send = {
                    let thumbnailer = thumbnailer.clone();
                    let seek_dragging = seek_dragging.clone();
                    let thumb_requested = thumb_requested.clone();
                    let thumb_last_request = thumb_last_request.clone();
                    move |time: f64| {
                        thumb_last_request.set(std::time::Instant::now());
                        // Software decoding while the main video is being dragged (see thumbnailer.rs)
                        let hw = !seek_dragging.get();
                        let id = thumbnailer.borrow_mut().request(time, THUMB_WIDTH, hw);
                        if debug_hover {
                            thumb_requested.borrow_mut().insert(id, std::time::Instant::now());
                        }
                    }
                };
                let since = thumb_last_request.get().elapsed();
                let interval = THUMB_DRAG_INTERVAL.max(thumb_took.get() * 2);
                if !seek_dragging.get() || since >= interval {
                    thumb_deferred.set(None);
                    send(time);
                } else if thumb_deferred.replace(Some(time)).is_none() {
                    // First deferred position in this interval: send the latest one when it ends
                    let thumb_deferred = thumb_deferred.clone();
                    glib::timeout_add_local_once(interval - since, move || {
                        if let Some(t) = thumb_deferred.take() {
                            send(t);
                        }
                    });
                }
            }
        });

        // Motion controller on seekbar for hover preview
        let seek_motion = gtk::EventControllerMotion::new();

        seek_motion.connect_enter({
            let seek_popover = seek_popover.clone();
            let has_video = has_video.clone();
            move |_, x, y| {
                if debug_hover { println!("HOVER enter {:.0},{:.0}", x, y); }
                if *has_video.borrow() {
                    seek_popover.popup();
                }
            }
        });

        seek_motion.connect_leave({
            let seek_popover = seek_popover.clone();
            let last_thumb_time = last_thumb_time.clone();
            move |_| {
                if debug_hover { println!("HOVER leave"); }
                seek_popover.popdown();
                last_thumb_time.set(-1.0);
            }
        });

        seek_motion.connect_motion({
            let seek_bar = seek_bar.clone();
            let seek_popover = seek_popover.clone();
            let popover_label = popover_label.clone();
            let popover_chapter = popover_chapter.clone();
            let has_video = has_video.clone();
            let chapter_list = chapter_list.clone();
            let last_thumb_time = last_thumb_time.clone();
            let request_thumb = request_thumb.clone();
            move |_, x, y| {
                let _slow = SlowGuard::new("seek-hover-motion");
                if debug_hover {
                    let (mw, nw, _, _) = seek_popover.measure(gtk::Orientation::Horizontal, -1);
                    let (mh, nh, _, _) = seek_popover.measure(gtk::Orientation::Vertical, -1);
                    println!("HOVER motion {:.0},{:.0} visible={} size={}x{} min={}x{} nat={}x{} label={:?} chapter={:?}",
                             x, y, seek_popover.is_visible(), seek_popover.width(), seek_popover.height(),
                             mw, mh, nw, nh, popover_label.text(), popover_chapter.text());
                }
                if !*has_video.borrow() { return; }

                // Duration = seekbar range (no mpv call on the main/render thread)
                let duration = seek_bar.adjustment().upper();
                if duration <= 1.0 { return; }

                // Calculate time from mouse X position on trough
                let range_rect = gtk::prelude::RangeExt::range_rect(&seek_bar);
                let margin = 1;
                let trough_start = range_rect.x() + margin;
                let trough_length = range_rect.width() - 2 * margin;
                if trough_length <= 0 { return; }

                let clamped_x = x.clamp(trough_start as f64, (trough_start + trough_length) as f64);
                let progress = (clamped_x - trough_start as f64) / trough_length as f64;
                let time = progress * duration;

                // Position popover above trough — use range_rect.y() for consistent position
                // regardless of chapter marks, minus gap so cursor can't reach popover
                let rect = gtk::gdk::Rectangle::new(clamped_x as i32, range_rect.y() - 22, 1, 1);
                seek_popover.set_pointing_to(Some(&rect));

                popover_label.set_text(&format_time(time, duration >= 3600.0));

                // Chapter title: the last chapter starting at or before `time`. The chapter line
                // is shown for every position of a file with titled chapters (" " before the
                // first one) so the popover size never changes (see popover comment above).
                // (visibility is set per file when the chapter list is read — 250ms UI timer)
                let chapters = chapter_list.borrow();
                if popover_chapter.is_visible() {
                    let title = chapters.iter()
                        .filter(|(t, _)| *t <= time)
                        .last()
                        .and_then(|(_, title)| title.as_deref());
                    popover_chapter.set_text(title.unwrap_or(" "));
                }

                // Thumbnail: ask for every new position — the thumbnailer answers only the latest
                // request, so the preview keeps up with the pointer (also while dragging)
                if (time - last_thumb_time.get()).abs() >= 0.5 {
                    last_thumb_time.set(time);
                    request_thumb(time);
                }
            }
        });

        // Safety net: if GTK closes the preview while the pointer is still on the seekbar
        // (e.g. its content grew — see the popover size comment), open it again
        seek_popover.connect_closed({
            let seek_motion = seek_motion.clone();
            let has_video = has_video.clone();
            move |popover| {
                let popover = popover.clone();
                let seek_motion = seek_motion.clone();
                let has_video = has_video.clone();
                glib::idle_add_local_once(move || {
                    if seek_motion.contains_pointer() && *has_video.borrow() && !popover.is_visible() {
                        if debug_hover { println!("HOVER popover closed by GTK while hovering → reopen"); }
                        popover.popup();
                    }
                });
            }
        });

        seek_bar.add_controller(seek_motion);

        // Diagnostics: MPVG_DEBUG_SCRUB="from,to,secs,hz[,v][,t]" (fractions of duration; default
        // "0.1,0.4,3,60") — simulates dragging the seekbar knob through the same code path
        // (keyframe seek per step, exact seek at the end) 3s after the video starts, then reports
        // how many frames mpv actually showed (PlaybackRestart) and how long the main loop stalled.
        if let Ok(spec) = std::env::var("MPVG_DEBUG_SCRUB") {
            let v: Vec<f64> = spec.split(',').filter_map(|s| s.trim().parse().ok()).collect();
            let (from, to, secs, hz) = (
                *v.first().unwrap_or(&0.1), *v.get(1).unwrap_or(&0.4),
                *v.get(2).unwrap_or(&3.0), *v.get(3).unwrap_or(&60.0),
            );
            let steps = (secs * hz).round().max(1.0) as u32;
            let player = player.clone();
            let has_video = has_video.clone();
            let seek_bar = seek_bar.clone();
            let seek_dragging = seek_dragging.clone();
            let render_count = render_count.clone();
            let restart_count = restart_count.clone();
            let send_seek = send_seek.clone();
            let ready_since: Cell<Option<std::time::Instant>> = Cell::new(None);
            let step = Cell::new(0u32);
            let base = Cell::new((0u64, 0u64));
            let started = Cell::new(std::time::Instant::now());
            let last_tick = Cell::new(std::time::Instant::now());
            let max_gap = Cell::new(0.0f64);
            let seek_ms = Cell::new((0.0f64, 0.0f64)); // total, max
            let last_pos = Cell::new(-1.0f64);
            let positions_shown = Cell::new(0u64);
            let verbose = spec.contains('v');
            // t = also request a hover thumbnail per step, through the same throttle as the UI
            // h = hover only: thumbnail requests without seeking/dragging (preview smoothness)
            let hover_only = spec.contains('h');
            let with_thumbs = spec.contains('t') || hover_only;
            let thumbs_received = thumbs_received.clone();
            let thumbs_base = Cell::new(0u64);
            let request_thumb = request_thumb.clone();
            glib::timeout_add_local(std::time::Duration::from_secs_f64(1.0 / hz), move || {
                let now = std::time::Instant::now();
                if step.get() == 0 {
                    let duration = seek_bar.adjustment().upper();
                    if !*has_video.borrow() || duration <= 1.0 { return glib::ControlFlow::Continue; }
                    let since = *ready_since.get().get_or_insert(now);
                    ready_since.set(Some(since));
                    if now.duration_since(since).as_secs_f64() < 3.0 { return glib::ControlFlow::Continue; }
                    println!("SCRUB start: {:.0}s → {:.0}s in {}s, {} steps @ {}Hz (duration {:.0}s)",
                             from * duration, to * duration, secs, steps, hz, duration);
                    base.set((render_count.get(), restart_count.get()));
                    thumbs_base.set(thumbs_received.get());
                    started.set(now);
                    last_tick.set(now);
                    seek_dragging.set(!hover_only);
                }
                let gap = now.duration_since(last_tick.get()).as_secs_f64() * 1000.0;
                last_tick.set(now);
                if gap > max_gap.get() { max_gap.set(gap); }

                let duration = seek_bar.adjustment().upper();
                let i = step.get();
                let t = (from + (to - from) * (i as f64 / steps as f64)) * duration;
                let exact = i >= steps;
                if exact { seek_dragging.set(false); }
                let t0 = std::time::Instant::now();
                if !hover_only {
                    seek_bar.set_value(t);
                    send_seek(t, exact);
                }
                if with_thumbs {
                    request_thumb(t);
                }
                let ms = t0.elapsed().as_secs_f64() * 1000.0;
                let (tot, mx) = seek_ms.get();
                seek_ms.set((tot + ms, mx.max(ms)));
                // A new position after a seek = mpv displayed a frame from the new location
                let pos = player.try_borrow().map(|p| p.observed().time_pos).unwrap_or(-1.0);
                if (pos - last_pos.get()).abs() > 0.5 {
                    last_pos.set(pos);
                    positions_shown.set(positions_shown.get() + 1);
                    if verbose {
                        println!("SCRUB   +{:5.0}ms showing {:.2}s (knob {:.2}s)",
                                 now.duration_since(started.get()).as_secs_f64() * 1000.0, pos, t);
                    }
                }
                step.set(i + 1);
                if exact {
                    let elapsed = now.duration_since(started.get()).as_secs_f64();
                    let (r0, s0) = base.get();
                    let renders = render_count.get() - r0;
                    let shown = restart_count.get() - s0;
                    println!("SCRUB done in {:.2}s: {} seeks, {} new positions shown ({:.1}/s), {} PlaybackRestart, {} renders ({:.1}/s), main-loop max gap {:.0}ms, send_seek avg {:.2}ms max {:.2}ms",
                             elapsed, steps + 1, positions_shown.get(), positions_shown.get() as f64 / elapsed,
                             shown, renders, renders as f64 / elapsed,
                             max_gap.get(), seek_ms.get().0 / (steps + 1) as f64, seek_ms.get().1);
                    if with_thumbs {
                        let n = thumbs_received.get() - thumbs_base.get();
                        println!("SCRUB thumbnails: {} received ({:.1}/s)", n, n as f64 / elapsed);
                    }
                    return glib::ControlFlow::Break;
                }
                glib::ControlFlow::Continue
            });
        }

        seek_area.append(&current_time_label);
        seek_area.append(&seek_bar);
        seek_area.append(&total_time_label);

        let right_controls = gtk::Box::new(gtk::Orientation::Horizontal, 4);

        // Store subtitle_box reference for later population
        // Helper closure to populate track popovers when video loads
        // Audio track selection button
        let audio_btn = gtk::MenuButton::new();
        audio_btn.set_icon_name("mpvg-audio-symbolic");
        audio_btn.set_tooltip_text(Some("Audio Track"));

        // Create audio tracks popover
        let audio_popover = gtk::Popover::new();
        let audio_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        audio_box.set_margin_top(6);
        audio_box.set_margin_bottom(6);
        audio_box.set_margin_start(12);
        audio_box.set_margin_end(12);

        // Placeholder - will be populated when video loads
        let audio_label = empty_menu_label("No audio tracks");
        audio_box.append(&audio_label);

        // Store reference for later population
        *audio_box_ref.borrow_mut() = Some(audio_box.clone());
        *audio_popover_ref.borrow_mut() = Some(audio_popover.clone());

        audio_popover.set_child(Some(&audio_box));
        audio_btn.set_popover(Some(&audio_popover));
        hide_tooltip_while_open(&audio_btn, &audio_popover);

        // CRITICAL: Set properties directly on popover AFTER set_popover
        audio_popover.set_autohide(false);
        audio_popover.set_position(gtk::PositionType::Top);
        audio_popover.set_has_arrow(true);
        audio_popover.set_offset(0, -5);

        // Close other popovers when this one opens
        audio_popover.connect_show({
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            move |_| {
                if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                    if sub_pop.is_visible() { sub_pop.popdown(); }
                }
                if let Some(vol_pop) = volume_popover_ref.borrow().as_ref() {
                    if vol_pop.is_visible() { vol_pop.popdown(); }
                }
                if let Some(rec_pop) = recent_popover_ref.borrow().as_ref() {
                    if rec_pop.is_visible() { rec_pop.popdown(); }
                }
                if let Some(dlna_pop) = dlna_popover_ref.borrow().as_ref() {
                    if dlna_pop.is_visible() { dlna_pop.popdown(); }
                }
                if let Some(open_pop) = open_popover_ref.borrow().as_ref() {
                    if open_pop.is_visible() { open_pop.popdown(); }
                }
            }
        });

        // GestureClick on audio button to close other popovers and manually open audio if needed
        let audio_click = gtk::GestureClick::new();
        audio_click.connect_pressed({
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            let audio_popover = audio_popover.clone();
            move |gesture, _, _, _| {
                if audio_popover.is_visible() {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    audio_popover.popdown();
                    return;
                }

                let mut should_open = false;

                if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                    if sub_pop.is_visible() { sub_pop.popdown(); should_open = true; }
                }
                if let Some(vol_pop) = volume_popover_ref.borrow().as_ref() {
                    if vol_pop.is_visible() { vol_pop.popdown(); should_open = true; }
                }
                if let Some(rec_pop) = recent_popover_ref.borrow().as_ref() {
                    if rec_pop.is_visible() { rec_pop.popdown(); should_open = true; }
                }
                if let Some(dlna_pop) = dlna_popover_ref.borrow().as_ref() {
                    if dlna_pop.is_visible() { dlna_pop.popdown(); should_open = true; }
                }
                if let Some(menu_pop) = menu_popover_ref.borrow().as_ref() {
                    if menu_pop.is_visible() { menu_pop.popdown(); should_open = true; }
                }
                if let Some(open_pop) = open_popover_ref.borrow().as_ref() {
                    if open_pop.is_visible() { open_pop.popdown(); should_open = true; }
                }

                if should_open {
                    let audio_popover = audio_popover.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
                        audio_popover.popup();
                    });
                }
            }
        });
        audio_btn.add_controller(audio_click);

        right_controls.append(&audio_btn);

        // Subtitle selection button
        let subtitle_btn = gtk::MenuButton::new();
        subtitle_btn.set_icon_name("mpvg-subtitles-symbolic");
        subtitle_btn.set_tooltip_text(Some("Subtitles"));

        // Create subtitle tracks popover
        let subtitle_popover = gtk::Popover::new();
        let subtitle_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        subtitle_box.set_margin_top(6);
        subtitle_box.set_margin_bottom(6);
        subtitle_box.set_margin_start(12);
        subtitle_box.set_margin_end(12);

        // Placeholder - will be populated when video loads (same as audio)
        let subtitle_label = empty_menu_label("No subtitle tracks");
        subtitle_box.append(&subtitle_label);

        // Store reference for later population
        *subtitle_box_ref.borrow_mut() = Some(subtitle_box.clone());

        subtitle_popover.set_child(Some(&subtitle_box));
        subtitle_btn.set_popover(Some(&subtitle_popover));
        hide_tooltip_while_open(&subtitle_btn, &subtitle_popover);

        // Store popover reference for later population
        *subtitle_popover_ref.borrow_mut() = Some(subtitle_popover.clone());

        // CRITICAL: Set properties directly on popover AFTER set_popover
        subtitle_popover.set_autohide(false);
        subtitle_popover.set_position(gtk::PositionType::Top);
        subtitle_popover.set_has_arrow(true);
        subtitle_popover.set_offset(0, -5);

        // Close other popovers when this one opens
        subtitle_popover.connect_show({
            let audio_popover_ref = audio_popover_ref.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            move |_| {
                if let Some(aud_pop) = audio_popover_ref.borrow().as_ref() {
                    if aud_pop.is_visible() { aud_pop.popdown(); }
                }
                if let Some(vol_pop) = volume_popover_ref.borrow().as_ref() {
                    if vol_pop.is_visible() { vol_pop.popdown(); }
                }
                if let Some(rec_pop) = recent_popover_ref.borrow().as_ref() {
                    if rec_pop.is_visible() { rec_pop.popdown(); }
                }
                if let Some(dlna_pop) = dlna_popover_ref.borrow().as_ref() {
                    if dlna_pop.is_visible() { dlna_pop.popdown(); }
                }
                if let Some(open_pop) = open_popover_ref.borrow().as_ref() {
                    if open_pop.is_visible() { open_pop.popdown(); }
                }
            }
        });

        let subtitle_click = gtk::GestureClick::new();
        subtitle_click.connect_pressed({
            let audio_popover_ref = audio_popover_ref.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            let subtitle_popover = subtitle_popover.clone();
            move |gesture, _, _, _| {
                if subtitle_popover.is_visible() {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    subtitle_popover.popdown();
                    return;
                }

                let mut should_open = false;

                if let Some(aud_pop) = audio_popover_ref.borrow().as_ref() {
                    if aud_pop.is_visible() { aud_pop.popdown(); should_open = true; }
                }
                if let Some(vol_pop) = volume_popover_ref.borrow().as_ref() {
                    if vol_pop.is_visible() { vol_pop.popdown(); should_open = true; }
                }
                if let Some(rec_pop) = recent_popover_ref.borrow().as_ref() {
                    if rec_pop.is_visible() { rec_pop.popdown(); should_open = true; }
                }
                if let Some(dlna_pop) = dlna_popover_ref.borrow().as_ref() {
                    if dlna_pop.is_visible() { dlna_pop.popdown(); should_open = true; }
                }
                if let Some(menu_pop) = menu_popover_ref.borrow().as_ref() {
                    if menu_pop.is_visible() { menu_pop.popdown(); should_open = true; }
                }
                if let Some(open_pop) = open_popover_ref.borrow().as_ref() {
                    if open_pop.is_visible() { open_pop.popdown(); should_open = true; }
                }

                if should_open {
                    let subtitle_popover = subtitle_popover.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
                        subtitle_popover.popup();
                    });
                }
            }
        });
        subtitle_btn.add_controller(subtitle_click);

        right_controls.append(&subtitle_btn);

        // Volume control: MenuButton + popover, built like the audio/subtitle buttons (same look,
        // same open-upward position, same click/switch behavior). Replaces the deprecated
        // gtk::VolumeButton (own popover style, CSS hacks, +/- buttons).
        let volume_btn = gtk::MenuButton::new();
        volume_btn.set_icon_name("mpvg-volume-high-symbolic");
        volume_btn.set_tooltip_text(Some("Volume"));

        // Single source of truth for the volume (0-100 %): slider, scroll, keys, mute all use it
        let volume_adjustment = gtk::Adjustment::new(100.0, 0.0, 100.0, 2.0, 10.0, 0.0);

        let volume_popover = gtk::Popover::new();
        let volume_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
        volume_box.set_margin_top(8);
        volume_box.set_margin_bottom(6);
        volume_box.set_margin_start(6);
        volume_box.set_margin_end(6);

        let volume_value_label = gtk::Label::new(Some("100%"));
        volume_value_label.add_css_class("heading");
        volume_value_label.add_css_class("numeric");
        volume_value_label.set_width_chars(4);
        volume_box.append(&volume_value_label);

        let volume_scale = gtk::Scale::new(gtk::Orientation::Vertical, Some(&volume_adjustment));
        volume_scale.set_inverted(true); // 100% at the top
        volume_scale.set_draw_value(false);
        volume_scale.set_size_request(-1, 140);
        volume_scale.set_halign(gtk::Align::Center);
        volume_scale.add_css_class("volume-scale");
        volume_box.append(&volume_scale);

        let volume_mute_btn = gtk::Button::from_icon_name("mpvg-volume-muted-symbolic");
        volume_mute_btn.add_css_class("flat");
        volume_mute_btn.add_css_class("circular");
        volume_mute_btn.set_halign(gtk::Align::Center);
        volume_mute_btn.set_tooltip_text(Some("Mute (M, or right-click the volume button)"));
        volume_box.append(&volume_mute_btn);

        volume_popover.set_child(Some(&volume_box));
        volume_btn.set_popover(Some(&volume_popover));
        hide_tooltip_while_open(&volume_btn, &volume_popover);
        // Same as audio/subtitle: set AFTER set_popover
        volume_popover.set_autohide(false);
        volume_popover.set_position(gtk::PositionType::Top);
        volume_popover.set_has_arrow(true);
        volume_popover.set_offset(0, -5);
        *volume_popover_ref.borrow_mut() = Some(volume_popover.clone());

        // Close other popovers when this one opens
        volume_popover.connect_show({
            let audio_popover_ref = audio_popover_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            move |_| {
                for r in [&audio_popover_ref, &subtitle_popover_ref, &dlna_popover_ref, &recent_popover_ref, &open_popover_ref] {
                    if let Some(pop) = r.borrow().as_ref() {
                        if pop.is_visible() { pop.popdown(); }
                    }
                }
            }
        });

        // Left click: same switching behavior as audio/subtitle (close own popover on second
        // click, close others and open this one with one click)
        let volume_click = gtk::GestureClick::new();
        volume_click.connect_pressed({
            let audio_popover_ref = audio_popover_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            let volume_popover = volume_popover.clone();
            move |gesture, _, _, _| {
                if volume_popover.is_visible() {
                    gesture.set_state(gtk::EventSequenceState::Claimed);
                    volume_popover.popdown();
                    return;
                }
                let mut should_open = false;
                for r in [&audio_popover_ref, &subtitle_popover_ref, &dlna_popover_ref, &recent_popover_ref, &menu_popover_ref, &open_popover_ref] {
                    if let Some(pop) = r.borrow().as_ref() {
                        if pop.is_visible() { pop.popdown(); should_open = true; }
                    }
                }
                if should_open {
                    let volume_popover = volume_popover.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_millis(50), move || {
                        volume_popover.popup();
                    });
                }
            }
        });
        volume_btn.add_controller(volume_click);

        // Mute state: muted = volume 0 reached via mute; any other volume change clears it
        let previous_volume = Rc::new(Cell::new(100.0f64));
        let is_muted = Rc::new(Cell::new(false));
        let osd_version = Rc::new(Cell::new(0u32));

        volume_adjustment.connect_value_changed({
            let player = player.clone();
            let is_muted = is_muted.clone();
            let previous_volume = previous_volume.clone();
            let volume_osd = volume_osd.clone();
            let osd_version = osd_version.clone();
            let volume_btn = volume_btn.clone();
            let volume_value_label = volume_value_label.clone();
            move |adj| {
                let value = adj.value();
                if value > 0.0 {
                    // Moving the slider / scrolling / keys while muted = unmuted
                    is_muted.set(false);
                    previous_volume.set(value);
                }

                if let Ok(mut p) = player.try_borrow_mut() {
                    let _ = p.set_volume(value / 100.0); // Convert to 0.0-1.0
                }

                let icon = if value <= 0.0 {
                    "mpvg-volume-muted-symbolic"
                } else if value < 34.0 {
                    "mpvg-volume-low-symbolic"
                } else if value < 67.0 {
                    "mpvg-volume-medium-symbolic"
                } else {
                    "mpvg-volume-high-symbolic"
                };
                volume_btn.set_icon_name(icon);
                volume_value_label.set_text(&format!("{}%", value.round() as i32));

                // Show OSD, hide after 1 second (version check: only the latest change hides it)
                if value <= 0.0 {
                    volume_osd.set_text("Muted");
                } else {
                    volume_osd.set_text(&format!("Volume: {}%", value.round() as i32));
                }
                volume_osd.set_visible(true);
                let current_version = osd_version.get() + 1;
                osd_version.set(current_version);
                let volume_osd = volume_osd.clone();
                let osd_version = osd_version.clone();
                glib::timeout_add_seconds_local_once(1, move || {
                    if osd_version.get() == current_version {
                        volume_osd.set_visible(false);
                    }
                });
            }
        });

        // Mute toggle (right-click on the button, or the mute button in the popover)
        let toggle_mute: Rc<dyn Fn()> = Rc::new({
            let volume_adjustment = volume_adjustment.clone();
            let is_muted = is_muted.clone();
            let previous_volume = previous_volume.clone();
            move || {
                if is_muted.get() || volume_adjustment.value() <= 0.0 {
                    let restore = if previous_volume.get() > 0.0 { previous_volume.get() } else { 50.0 };
                    volume_adjustment.set_value(restore);
                } else {
                    previous_volume.set(volume_adjustment.value());
                    volume_adjustment.set_value(0.0);
                    is_muted.set(true);
                }
            }
        });
        volume_mute_btn.connect_clicked({
            let toggle_mute = toggle_mute.clone();
            move |_| toggle_mute()
        });
        let volume_gesture = gtk::GestureClick::new();
        volume_gesture.set_button(3); // Right mouse button
        volume_gesture.connect_pressed({
            let toggle_mute = toggle_mute.clone();
            move |_, _, _, _| toggle_mute()
        });
        volume_btn.add_controller(volume_gesture);

        // Scroll on the volume button changes the volume (like the old VolumeButton did)
        let volume_btn_scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        volume_btn_scroll.connect_scroll({
            let volume_adjustment = volume_adjustment.clone();
            move |_, _dx, dy| {
                let current = volume_adjustment.value();
                volume_adjustment.set_value(if dy < 0.0 { (current + 2.0).min(100.0) } else { (current - 2.0).max(0.0) });
                glib::Propagation::Stop
            }
        });
        volume_btn.add_controller(volume_btn_scroll);

        right_controls.append(&volume_btn);

        // Scroll wheel on video to control volume
        let video_scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        video_scroll.connect_scroll({
            let volume_adjustment = volume_adjustment.clone();
            move |_, _dx, dy| {
                let current = volume_adjustment.value();
                if dy < 0.0 {
                    // Scroll up - increase volume
                    volume_adjustment.set_value((current + 2.0).min(100.0));
                } else {
                    // Scroll down - decrease volume
                    volume_adjustment.set_value((current - 2.0).max(0.0));
                }
                glib::Propagation::Stop
            }
        });
        video_widget.add_controller(video_scroll);

        controls_toolbar.append(&transport_box);
        controls_toolbar.append(&seek_area);
        controls_toolbar.append(&right_controls);

        main_overlay.add_overlay(&controls_toolbar);

        // Click on header_bar to close popovers (except when clicking on buttons)
        let header_click = gtk::GestureClick::new();
        header_click.connect_pressed({
            let volume_popover_ref = volume_popover_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            move |_, _, _, _| {
                if let Some(popover) = subtitle_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
                if let Some(popover) = volume_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
                if let Some(popover) = audio_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
                if let Some(popover) = dlna_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
                if let Some(popover) = recent_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
                if let Some(popover) = menu_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
                if let Some(popover) = open_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
            }
        });
        header_bar.add_controller(header_click);

        let controls_click = gtk::GestureClick::new();
        controls_click.connect_pressed({
            let volume_popover_ref = volume_popover_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            move |_, _, _, _| {
                if let Some(popover) = subtitle_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
                if let Some(popover) = volume_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
                if let Some(popover) = audio_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
                if let Some(popover) = dlna_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
                if let Some(popover) = recent_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
                if let Some(popover) = menu_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
                if let Some(popover) = open_popover_ref.borrow().as_ref() {
                    if popover.is_visible() { popover.popdown(); }
                }
            }
        });
        controls_toolbar.add_controller(controls_click);

        // Auto-hide kontrole - track last mouse activity
        let controls_visible = Rc::new(RefCell::new(true));
        let last_mouse_activity = Rc::new(RefCell::new(std::time::Instant::now()));
        let last_mouse_pos = Rc::new(RefCell::new((0.0f64, 0.0f64)));

        // Periodic checker - runs every 500ms to check if we should hide UI
        glib::timeout_add_local(std::time::Duration::from_millis(500), {
            let closing = closing.clone();
            let header_bar = header_bar.clone();
            let controls_toolbar = controls_toolbar.clone();
            let controls_visible = controls_visible.clone();
            let last_mouse_activity = last_mouse_activity.clone();
            let video_widget = video_widget.clone();
            let window = window.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let config = config.clone();

            move || {
                let _slow = SlowGuard::new("autohide-500ms");
                if closing.get() { return glib::ControlFlow::Break; }
                let now = std::time::Instant::now();
                let last_activity = *last_mouse_activity.borrow();
                let elapsed = now.duration_since(last_activity).as_secs_f64();
                let is_visible = *controls_visible.borrow();
                // Real pointer position, not enter/leave flags: those got stuck when a widget
                // disappeared under the pointer (Preferences from the hamburger popover → OSD never hid)
                let mut is_over_ui = pointer_over_any(
                    &window,
                    &[header_bar.upcast_ref(), controls_toolbar.upcast_ref()],
                );
                let delay = config.borrow().ui_auto_hide_delay;

                // Check if any popover is visible (header or toolbar)
                if let Some(dlna_pop) = dlna_popover_ref.borrow().as_ref() {
                    if dlna_pop.is_visible() { is_over_ui = true; }
                }
                if let Some(rec_pop) = recent_popover_ref.borrow().as_ref() {
                    if rec_pop.is_visible() { is_over_ui = true; }
                }
                if let Some(menu_pop) = menu_popover_ref.borrow().as_ref() {
                    if menu_pop.is_visible() { is_over_ui = true; }
                }
                if let Some(open_pop) = open_popover_ref.borrow().as_ref() {
                    if open_pop.is_visible() { is_over_ui = true; }
                }
                if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                    if sub_pop.is_visible() { is_over_ui = true; }
                }
                if let Some(aud_pop) = audio_popover_ref.borrow().as_ref() {
                    if aud_pop.is_visible() { is_over_ui = true; }
                }
                if let Some(vol_pop) = volume_popover_ref.borrow().as_ref() {
                    if vol_pop.is_visible() { is_over_ui = true; }
                }

                // If delay seconds passed AND mouse is NOT over UI, hide UI and cursor
                if elapsed >= delay && is_visible && !is_over_ui {
                    header_bar.set_visible(false);
                    controls_toolbar.set_visible(false);
                    *controls_visible.borrow_mut() = false;
                    video_widget.set_cursor_from_name(Some("none"));
                }
                // If recent mouse activity, show UI and cursor
                else if elapsed < delay && !is_visible {
                    println!("[SHOW] elapsed={}s, was_visible=false", elapsed);
                    header_bar.set_visible(true);
                    controls_toolbar.set_visible(true);
                    *controls_visible.borrow_mut() = true;
                    video_widget.set_cursor_from_name(Some("default"));
                }

                glib::ControlFlow::Continue
            }
        });

        // Note: header_bar click handler removed - DLNA MenuButton has autohide behavior

        // Note: controls_toolbar click handler removed - DLNA MenuButton has autohide behavior

        let motion_controller = gtk::EventControllerMotion::new();

        motion_controller.connect_enter({
           let last_mouse_activity = last_mouse_activity.clone();
           move |_, _x, _y| {
               *last_mouse_activity.borrow_mut() = std::time::Instant::now();
           }
        });

        motion_controller.connect_leave({
           let last_mouse_activity = last_mouse_activity.clone();
           move |_| {
               *last_mouse_activity.borrow_mut() = std::time::Instant::now();
           }
        });

        motion_controller.connect_motion({
           let last_mouse_activity = last_mouse_activity.clone();
           let last_mouse_pos = last_mouse_pos.clone();
           let controls_visible = controls_visible.clone();
           let header_bar = header_bar.clone();
           let controls_toolbar = controls_toolbar.clone();
           let video_widget = video_widget.clone();
           move |_, x, y| {
               // Only update if mouse position actually changed
               let last_pos = *last_mouse_pos.borrow();
               let distance = ((x - last_pos.0).powi(2) + (y - last_pos.1).powi(2)).sqrt();

               // Ignore tiny movements (< 1 pixel) which might be noise/rounding
               if distance >= 1.0 {
                   *last_mouse_pos.borrow_mut() = (x, y);
                   *last_mouse_activity.borrow_mut() = std::time::Instant::now();

                   // Immediately show UI if hidden (no waiting for 1s timer)
                   if !*controls_visible.borrow() {
                       header_bar.set_visible(true);
                       controls_toolbar.set_visible(true);
                       *controls_visible.borrow_mut() = true;
                       video_widget.set_cursor_from_name(Some("default"));
                   }
               }
           }
        });

        main_overlay.add_controller(motion_controller);

        // Drag and drop support - load video/subtitle files dropped onto the player
        let drop_target = gtk::DropTarget::new(gio::File::static_type(), gtk::gdk::DragAction::COPY);
        drop_target.connect_drop({
            let player = player.clone();
            let has_video = has_video.clone();
            let start_playback = start_playback.clone();
            move |_, value, _, _| {
                let Ok(file) = value.get::<gio::File>() else { return false };
                let Some(path) = file.path() else { return false };
                let path_str = path.to_string_lossy().to_string();
                println!("Drag and drop: {}", path_str);

                // Subtitle file → add to the playing video
                let lower = path_str.to_lowercase();
                let is_subtitle = [".srt", ".ass", ".ssa", ".vtt", ".sub"].iter().any(|ext| lower.ends_with(ext));
                if is_subtitle {
                    if !*has_video.borrow() {
                        println!("Cannot add subtitle: no video loaded");
                        return false;
                    }
                    return match player.try_borrow_mut() {
                        // Subtitle menu refreshes itself on mpv's TracksChanged event
                        Ok(mut p) => match p.add_subtitle_file(&path_str) {
                            Ok(()) => {
                                println!("Subtitle loaded: {}", path_str);
                                true
                            }
                            Err(e) => {
                                eprintln!("Failed to add subtitle: {:?}", e);
                                false
                            }
                        },
                        Err(_) => {
                            eprintln!("Could not borrow player for subtitle add");
                            false
                        }
                    };
                }

                start_playback(&path_str, None, true)
            }
        });
        main_overlay.add_controller(drop_target);

        // Keyboard shortcuts for seeking and fullscreen
        let key_controller = gtk::EventControllerKey::new();
        key_controller.connect_key_pressed({
            let player = player.clone();
            let toggle_mute = toggle_mute.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let has_video = has_video.clone();
            let window = window.clone();
            let volume_adjustment = volume_adjustment.clone();
            let chapter_times = chapter_times.clone();
            move |_, keyval, _keycode, _state| {
                let mut handled = false;

                // M: mute / unmute (same key as mpv)
                if keyval == gtk::gdk::Key::m || keyval == gtk::gdk::Key::M {
                    toggle_mute();
                    return glib::Propagation::Stop;
                }

                // F key for fullscreen (works always)
                if keyval == gtk::gdk::Key::f || keyval == gtk::gdk::Key::F {
                    if window.is_fullscreen() {
                        window.unfullscreen();
                        let w = window.clone();
                        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                            w.set_resizable(false);
                        });
                    } else {
                        window.set_resizable(true);
                        window.fullscreen();
                    }
                    handled = true;
                }

                // Shift+I for stats overlay (MPV standard)
                if !handled && keyval == gtk::gdk::Key::I && _state.contains(gtk::gdk::ModifierType::SHIFT_MASK) {
                    if let Ok(p) = player.try_borrow() {
                        p.toggle_stats();
                    }
                    handled = true;
                }

                // +/- keys for volume control (works always)
                if !handled && (keyval == gtk::gdk::Key::plus || keyval == gtk::gdk::Key::equal || keyval == gtk::gdk::Key::KP_Add) {
                    let current = volume_adjustment.value();
                    volume_adjustment.set_value((current + 2.0).min(100.0));
                    handled = true;
                }
                if !handled && (keyval == gtk::gdk::Key::minus || keyval == gtk::gdk::Key::KP_Subtract) {
                    let current = volume_adjustment.value();
                    volume_adjustment.set_value((current - 2.0).max(0.0));
                    handled = true;
                }

                // Escape closes popovers first, then exits fullscreen
                if !handled && keyval == gtk::gdk::Key::Escape {
                    // Try to close any open popover first
                    let mut popover_closed = false;

                    if let Some(popover) = subtitle_popover_ref.borrow().as_ref() {
                        if popover.is_visible() {
                            popover.popdown();
                            popover_closed = true;
                        }
                    if let Some(popover) = volume_popover_ref.borrow().as_ref() {
                        if popover.is_visible() {
                            popover.popdown();
                            popover_closed = true;
                        }
                    }
                    }
                    if let Some(popover) = audio_popover_ref.borrow().as_ref() {
                        if popover.is_visible() {
                            popover.popdown();
                            popover_closed = true;
                        }
                    }
                    if let Some(popover) = dlna_popover_ref.borrow().as_ref() {
                        if popover.is_visible() {
                            popover.popdown();
                            popover_closed = true;
                        }
                    }
                    if let Some(popover) = recent_popover_ref.borrow().as_ref() {
                        if popover.is_visible() {
                            popover.popdown();
                            popover_closed = true;
                        }
                    }
                    if let Some(popover) = menu_popover_ref.borrow().as_ref() {
                        if popover.is_visible() {
                            popover.popdown();
                            popover_closed = true;
                        }
                    }
                    if let Some(popover) = open_popover_ref.borrow().as_ref() {
                        if popover.is_visible() {
                            popover.popdown();
                            popover_closed = true;
                        }
                    }

                    // If a popover was closed, mark as handled
                    if popover_closed {
                        handled = true;
                    }
                    // Otherwise, if in fullscreen, exit fullscreen
                    else if window.is_fullscreen() {
                        window.unfullscreen();
                        let w = window.clone();
                        glib::timeout_add_local_once(std::time::Duration::from_millis(500), move || {
                            w.set_resizable(false);
                        });
                        handled = true;
                    }
                }

                // Space for play/pause (only if video is loaded)
                if !handled && *has_video.borrow() && keyval == gtk::gdk::Key::space {
                    if let Ok(mut p) = player.try_borrow_mut() {
                        if p.observed().paused {
                            let _ = p.play();
                        } else {
                            let _ = p.pause();
                        }
                        handled = true;
                    }
                }

                // Arrow key handling with modifiers
                if !handled && *has_video.borrow() {
                    handled = if let Ok(mut p) = player.try_borrow_mut() {
                        // Check for Shift modifier
                        let shift_pressed = _state.contains(gtk::gdk::ModifierType::SHIFT_MASK);
                        match keyval {
                            gtk::gdk::Key::Left => {
                                if shift_pressed {
                                    // Shift+Left: seek backward 60s
                                    let _ = p.seek(-60.0);
                                } else {
                                    // Left: seek backward 5s
                                    let _ = p.seek(-5.0);
                                }
                                true
                            }
                            gtk::gdk::Key::Right => {
                                if shift_pressed {
                                    // Shift+Right: seek forward 60s
                                    let _ = p.seek(60.0);
                                } else {
                                    // Right: seek forward 5s
                                    let _ = p.seek(5.0);
                                }
                                true
                            }
                            gtk::gdk::Key::Up => {
                                // Up: jump to next chapter
                                let current_time = p.observed().time_pos;
                                let chapters = chapter_times.borrow();

                                if let Some(&next_chapter) = chapters.iter().find(|&&t| t > current_time + 0.5) {
                                    drop(chapters);
                                    let _ = p.set_time_pos(next_chapter);
                                }
                                true
                            }
                            gtk::gdk::Key::Down => {
                                // Down: jump to previous chapter
                                let current_time = p.observed().time_pos;
                                let chapters = chapter_times.borrow();

                                if let Some(&prev_chapter) = chapters.iter().rev().find(|&&t| t < current_time - 0.5) {
                                    drop(chapters);
                                    let _ = p.set_time_pos(prev_chapter);
                                }
                                true
                            }
                            _ => false
                        }
                    } else {
                        false
                    };
                }

                if handled {
                    glib::Propagation::Stop
                } else {
                    glib::Propagation::Proceed
                }
            }
        });

        window.add_controller(key_controller);

        // Listen for fullscreen state changes to sync button icon and re-render paused frame
        window.connect_fullscreened_notify({
            let fullscreen_header_btn = fullscreen_header_btn.clone();
            let video_widget = video_widget.clone();
            move |window| {
                if window.is_fullscreen() {
                    fullscreen_header_btn.set_icon_name("mpvg-fullscreen-exit-symbolic");
                    fullscreen_header_btn.set_tooltip_text(Some("Exit Fullscreen"));
                } else {
                    fullscreen_header_btn.set_icon_name("mpvg-fullscreen-symbolic");
                    fullscreen_header_btn.set_tooltip_text(Some("Fullscreen"));
                }
                // Re-render current frame when toggling fullscreen while paused
                video_widget.queue_render();
            }
        });

        toast_overlay.set_child(Some(&main_overlay));
        window.set_content(Some(&toast_overlay));

        css_provider.load_from_string(&generate_css(config.borrow().bar_opacity, config.borrow().edge_to_edge_bars, config.borrow().popover_opacity));

        gtk::style_context_add_provider_for_display(
            &gtk::prelude::WidgetExt::display(&window),
            &css_provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );

        // Register custom icons (mpvg-audio-symbolic, mpvg-subtitles-symbolic)
        {
            let display = gtk::prelude::WidgetExt::display(&window);
            let icon_theme = gtk::IconTheme::for_display(&display);

            // Load compiled gresource with custom icons
            let gresource_bytes = glib::Bytes::from_static(include_bytes!(concat!(env!("OUT_DIR"), "/mpvg.gresource")));
            if let Ok(resource) = gio::Resource::from_data(&gresource_bytes) {
                gio::resources_register(&resource);
                icon_theme.add_resource_path("/io/github/m110s/MPVg/icons");
            }
        }

        // Fast timer: process MPV events frequently (like Ecotube's event-driven wakeup)
        // and react to them. This must NOT be in the same timer as UI updates to avoid
        // blocking the seekbar.
        glib::timeout_add_local(std::time::Duration::from_millis(16), {
            let closing = closing.clone();
            let player = player.clone();
            let window = window.clone();
            let audio_box_ref = audio_box_ref.clone();
            let subtitle_box_ref = subtitle_box_ref.clone();
            let title_label_ref = title_label_ref.clone();
            let update_title = update_title.clone();
            let schedule_audio_populate = schedule_audio_populate.clone();
            let schedule_subtitle_populate = schedule_subtitle_populate.clone();
            let resize_window_to_video = resize_window_to_video.clone();
            let resize_pending = resize_pending.clone();
            let size_check_pending = size_check_pending.clone();
            let applied_size = applied_size.clone();
            let load_generation = load_generation.clone();
            let started_generation = started_generation.clone();
            let loaded_generation = loaded_generation.clone();
            let current_source = current_source.clone();
            let error_toast = error_toast.clone();
            let render_count = render_count.clone();
            let restart_count = restart_count.clone();
            let debug_frame_request = debug_frame_request.clone();
            let video_widget = video_widget.clone();
            let update_display_fps = update_display_fps.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let thumbnailer = thumbnailer.clone();
            let reset_ui_to_idle = reset_ui_to_idle.clone();
            let toast_overlay = toast_overlay.clone();
            move || {
                let _slow = SlowGuard::new("event-timer-16ms");
                if closing.get() { return glib::ControlFlow::Break; }
                let events = match player.try_borrow_mut() {
                    Ok(mut p) => {
                        p.process_events();
                        p.take_events()
                    }
                    Err(_) => return glib::ControlFlow::Continue,
                };

                for event in events {
                    match event {
                        MpvEvent::StartFile => {
                            started_generation.set(started_generation.get() + 1);
                        }
                        MpvEvent::FileLoaded => {
                            loaded_generation.set(started_generation.get());
                            if resize_pending.get() && loaded_generation.get() == load_generation.get() {
                                // dwidth/dheight are still the PREVIOUS file's here — use the
                                // container's size of this file, verify at first PlaybackRestart
                                size_check_pending.set(true);
                                let demux = player.try_borrow().ok().and_then(|p| p.get_demux_display_size());
                                if let Some((w, h)) = demux {
                                    resize_pending.set(false);
                                    applied_size.set(Some((w, h)));
                                    println!("Video display size from container: {}x{}", w, h);
                                    resize_window_to_video(w, h);
                                }
                            }
                            update_display_fps();
                            update_title();
                            if let Ok(p) = player.try_borrow() {
                                // File for seekbar thumbnails (set per file, not per duration change)
                                thumbnailer.borrow().set_file(p.get_path());
                                let monitor_hz = window.surface().and_then(|surface| {
                                    use gtk::prelude::RootExt;
                                    RootExt::display(&window).monitor_at_surface(&surface)
                                }).map(|m| m.refresh_rate() as f64 / 1000.0);
                                println!("File loaded: {:?} (display-fps: {:?}, monitor: {:?} Hz, hwdec: {:?}, video-sync: {:?})",
                                         p.get_path(),
                                         p.get_property_string("display-fps"),
                                         monitor_hz,
                                         p.get_property_string("hwdec-current"),
                                         p.get_property_string("video-sync"));
                            }
                            if let Ok(dir) = std::env::var("MPVG_DEBUG_SNAPSHOT_DIR") {
                                window.present();
                                let n = load_generation.get();
                                let window = window.clone();
                                let player = player.clone();
                                let render_count = render_count.clone();
                                let debug_frame_request = debug_frame_request.clone();
                                let video_widget = video_widget.clone();
                                let audio_popover_ref = audio_popover_ref.clone();
                                let subtitle_popover_ref = subtitle_popover_ref.clone();
                                let volume_popover_ref = volume_popover_ref.clone();
                                let open_popover_ref = open_popover_ref.clone();
                                let recent_popover_ref = recent_popover_ref.clone();
                                let dlna_popover_ref = dlna_popover_ref.clone();
                                let menu_popover_ref = menu_popover_ref.clone();
                                let audio_box_ref = audio_box_ref.clone();
                                let subtitle_box_ref = subtitle_box_ref.clone();
                                let title_label_ref = title_label_ref.clone();
                                glib::timeout_add_local_once(std::time::Duration::from_millis(2500), move || {
                                    if let Ok(p) = player.try_borrow() {
                                        let count = |b: &Option<gtk::Box>| {
                                            let mut n = 0;
                                            let mut c = b.as_ref().and_then(|b| b.first_child());
                                            while let Some(w) = c { n += 1; c = w.next_sibling(); }
                                            n
                                        };
                                        println!("DEBUG renders so far: {} | time-pos {:?}", render_count.get(), p.get_property_string("time-pos"));
                                        println!("DEBUG state: window {}x{} | mpv display {:?} | hwdec {:?} | audio rows {} | sub rows {} | title {:?} | audio {:?} | subs {:?}",
                                                 window.width(), window.height(), p.get_display_size(),
                                                 p.get_property_string("hwdec-current"),
                                                 count(&audio_box_ref.borrow()), count(&subtitle_box_ref.borrow()),
                                                 title_label_ref.borrow().as_ref().map(|l| l.text().to_string()),
                                                 p.get_audio_tracks().iter().map(|t| (t.id, t.title.clone(), t.lang.clone(), t.selected)).collect::<Vec<_>>(),
                                                 p.get_subtitle_tracks().iter().map(|t| (t.id, t.title.clone(), t.lang.clone(), t.selected)).collect::<Vec<_>>());
                                    }
                                    let path = std::path::Path::new(&dir).join(format!("load-{:02}.png", n));
                                    save_window_snapshot(&window, &path);
                                    *debug_frame_request.borrow_mut() =
                                        Some(std::path::Path::new(&dir).join(format!("load-{:02}-frame.png", n)));
                                    video_widget.queue_render();
                                    // MPVG_DEBUG_POPOVERS="audio,subtitle,volume": open each, snapshot it
                                    if let Ok(list) = std::env::var("MPVG_DEBUG_POPOVERS") {
                                        let pops: Vec<(String, Option<gtk::Popover>)> = list.split(',').map(|name| {
                                            let r = match name {
                                                "audio" => audio_popover_ref.borrow().clone(),
                                                "subtitle" => subtitle_popover_ref.borrow().clone(),
                                                "volume" => volume_popover_ref.borrow().clone(),
                                                "open" => open_popover_ref.borrow().clone(),
                                                "recent" => recent_popover_ref.borrow().clone(),
                                                "dlna" => dlna_popover_ref.borrow().clone(),
                                                "menu" => menu_popover_ref.borrow().clone(),
                                                _ => None,
                                            };
                                            (name.to_string(), r)
                                        }).collect();
                                        for (i, (name, pop)) in pops.into_iter().enumerate() {
                                            let Some(pop) = pop else { continue };
                                            let dir = dir.clone();
                                            glib::timeout_add_local_once(std::time::Duration::from_millis(1200 * i as u64 + 300), move || {
                                                pop.popup();
                                                let path = std::path::Path::new(&dir).join(format!("popover-{}.png", name));
                                                glib::timeout_add_local_once(std::time::Duration::from_millis(700), move || {
                                                    save_widget_snapshot(&pop, &path);
                                                    pop.popdown();
                                                });
                                            });
                                        }
                                    }
                                });
                            }
                        }
                        MpvEvent::TracksChanged => {
                            // track-list can change several times in a row (file + external subs):
                            // short debounce, rebuild menus once
                            schedule_audio_populate(30);
                            schedule_subtitle_populate(30);
                        }
                        MpvEvent::PlaybackRestart => {
                            restart_count.set(restart_count.get() + 1);
                            // First playback start of this file: dwidth/dheight are now guaranteed to
                            // be the new file's. Resize if the container had no size, or correct it if
                            // the decoder disagrees with the container (aspect differs > 1%).
                            if size_check_pending.get() && loaded_generation.get() == load_generation.get() {
                                size_check_pending.set(false);
                                let size = player.try_borrow().ok().and_then(|p| p.get_display_size());
                                if let Some((w, h)) = size {
                                    let differs = match applied_size.get() {
                                        Some((aw, ah)) => ((w as f64 / h as f64) / (aw as f64 / ah as f64) - 1.0).abs() > 0.01,
                                        None => true,
                                    };
                                    if resize_pending.get() || differs {
                                        resize_pending.set(false);
                                        applied_size.set(Some((w, h)));
                                        println!("Video display size from mpv: {}x{}", w, h);
                                        resize_window_to_video(w, h);
                                    }
                                }
                            }
                        }
                        MpvEvent::EndFile { reason: EndFileReason::Error, error } => {
                            // Ignore errors of a file the user already replaced with another one
                            if started_generation.get() != load_generation.get() {
                                println!("Ignoring error of replaced file: {:?}", error);
                                continue;
                            }
                            let message = error.unwrap_or_else(|| "unknown error".to_string());
                            // Name for the message: DLNA title, else file name from path/URL
                            let name = current_source.borrow().as_ref().map(|(src, title)| {
                                title.clone().unwrap_or_else(|| {
                                    src.trim_end_matches('/').rsplit('/').next().unwrap_or(src).to_string()
                                })
                            }).unwrap_or_else(|| "file".to_string());
                            eprintln!("Playback error: {} ({})", message, name);
                            reset_ui_to_idle();
                            let toast = adw::Toast::new(&format!("Cannot play \u{201c}{}\u{201d}: {}", name, message));
                            toast.set_timeout(8);
                            toast_overlay.add_toast(toast.clone());
                            *error_toast.borrow_mut() = Some(toast);
                            if let Ok(dir) = std::env::var("MPVG_DEBUG_SNAPSHOT_DIR") {
                                let n = load_generation.get();
                                let window = window.clone();
                                glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
                                    let path = std::path::Path::new(&dir).join(format!("load-{:02}-error.png", n));
                                    save_window_snapshot(&window, &path);
                                });
                            }
                        }
                        MpvEvent::EndFile { .. } => {}
                    }
                }
                glib::ControlFlow::Continue
            }
        });

        // Slow timer: UI updates only (250ms like Ecotube)
        glib::timeout_add_local(std::time::Duration::from_millis(250), {
            let closing = closing.clone();
            let player = player.clone();
            let current_time_label = current_time_label.clone();
            let total_time_label = total_time_label.clone();
            let seek_bar = seek_bar.clone();
            let seek_dragging = seek_dragging.clone();
            let seek_hold_until = seek_hold_until.clone();
            let play_pause_btn = play_pause_btn.clone();
            let has_video = has_video.clone();
            let thumbnailer = thumbnailer.clone();
            let popover_chapter = popover_chapter.clone();
            let last_duration = Rc::new(Cell::new(0.0f64));
            let chapter_times = chapter_times.clone();
            let chapter_list = chapter_list.clone();
            let inhibit_cookie = inhibit_cookie.clone();
            let app = app.clone();
            let window = window.clone();
            let time_remaining_mode = time_remaining_mode.clone();
            let config = config.clone();
            let eof_handled = Rc::new(Cell::new(false));
            move || {
                let _slow = SlowGuard::new("ui-timer-250ms");
                if closing.get() { return glib::ControlFlow::Break; }
                // When no video loaded, reset state and uninhibit screen saver
                if !*has_video.borrow() {
                    last_duration.set(0.0);
                    // Stopped / error: close the file in the thumbnail mpv (cheap no-op if already)
                    thumbnailer.borrow().set_file(None);
                    play_pause_btn.set_icon_name("mpvg-play-symbolic");
                    seek_bar.set_sensitive(false); // Disable seekbar when no video
                    if inhibit_cookie.get() != 0 {
                        app.uninhibit(inhibit_cookie.get());
                        inhibit_cookie.set(0);
                    }
                    return glib::ControlFlow::Continue;
                }

                // Enable seekbar when video is loaded
                if !seek_bar.is_sensitive() {
                    seek_bar.set_sensitive(true);
                }

                if let Ok(p) = player.try_borrow() {
                    // Update play/pause button icon and screen saver inhibit
                    let video_playing = !p.observed().paused;
                    if p.observed().paused {
                        play_pause_btn.set_icon_name("mpvg-play-symbolic");
                    } else {
                        play_pause_btn.set_icon_name("mpvg-pause-symbolic");
                    }

                    // Inhibit screen saver / suspend while video is playing
                    if video_playing && inhibit_cookie.get() == 0 {
                        let cookie = app.inhibit(
                            Some(&window),
                            gtk::ApplicationInhibitFlags::IDLE | gtk::ApplicationInhibitFlags::SUSPEND,
                            Some("Video is playing"),
                        );
                        inhibit_cookie.set(cookie);
                    } else if !video_playing && inhibit_cookie.get() != 0 {
                        app.uninhibit(inhibit_cookie.get());
                        inhibit_cookie.set(0);
                    }

                    // Update UI
                    // While the user drags the knob (and briefly after a seek, until mpv's time-pos
                    // catches up) the knob position is authoritative: show it, don't move the knob
                    let knob_owned = seek_dragging.get()
                        || seek_hold_until.get().map_or(false, |t| std::time::Instant::now() < t);
                    let current_time = if knob_owned { seek_bar.value() } else { p.observed().time_pos };
                    let duration = p.observed().duration;

                    if duration > 0.0 {
                        let show_hours = duration >= 3600.0;
                        current_time_label.set_text(&format_time(current_time, show_hours));

                        // Update total_time_label based on mode (duration or remaining)
                        // Always reserve space for minus sign to prevent layout shift
                        if *time_remaining_mode.borrow() {
                            let remaining = duration - current_time;
                            total_time_label.set_text(&format!("-{}", format_time(remaining, show_hours)));
                        } else {
                            total_time_label.set_text(&format!(" {}", format_time(duration, show_hours)));
                        }

                        // Update seekbar range when duration changes (like Ecotube's update_label)
                        if (duration - last_duration.get()).abs() > 0.5 {
                            seek_bar.set_range(0.0, duration);
                            last_duration.set(duration);

                            // Clear existing chapter marks
                            seek_bar.clear_marks();

                            // Read and add chapter marks
                            let chapters = p.get_chapters();

                            // Filter out negative chapters, but keep chapter 0.0 as "start"
                            let mut times: Vec<f64> = chapters.iter()
                                .map(|ch| ch.time)
                                .filter(|&t| t >= 0.0)
                                .collect();

                            // Only add chapter at 0.0 if video has chapters (not for chapter-less videos)
                            if !times.is_empty() && !times.iter().any(|&t| t < 0.5) {
                                times.insert(0, 0.0);
                            }

                            *chapter_times.borrow_mut() = times;

                            // Store chapter info with titles for hover popover
                            // mpv reports chapter times relative to the file start: the first chapter
                            // can be slightly negative (e.g. -0.083s for an MKV starting at 0.083s) —
                            // dropping it lost "Chapter 01" before the first mark. Clamp instead.
                            *chapter_list.borrow_mut() = chapters.iter()
                                .filter(|ch| ch.time > -1.0)
                                .map(|ch| (ch.time.max(0.0), ch.title.clone()))
                                .collect();
                            // Hover preview: chapter line for the whole file or not at all (a line
                            // appearing while the preview is open would make GTK close it)
                            popover_chapter.set_visible(chapter_list.borrow().iter().any(|(_, t)| t.is_some()));
                            popover_chapter.set_text(" ");

                            for chapter in chapters {
                                // Skip negative/zero chapters
                                if chapter.time > 0.0 {
                                    seek_bar.add_mark(
                                        chapter.time,
                                        gtk::PositionType::Top,
                                        None,
                                    );
                                }
                            }
                        }

                        // set_value does NOT trigger change-value
                        if !knob_owned {
                            seek_bar.set_value(current_time);
                        }
                    }

                    // Handle EOF: reset finished video and optionally load next
                    if p.observed().eof_reached {
                        if !eof_handled.get() {
                            eof_handled.set(true);
                            let mode = config.borrow().repeat_mode.clone();
                            if mode == "stop" {
                                // Delete watch-later so finished video starts from beginning next time
                                p.delete_watch_later_config();
                                drop(p);
                                if let Ok(mut p) = player.try_borrow_mut() {
                                    let _ = p.seek_absolute(0.0);
                                }
                            } else if mode == "continuous" {
                                // Get next file and delete watch-later before dropping immutable borrow
                                p.delete_watch_later_config();
                                let next_file = p.get_path().and_then(|current_path| {
                                    let path = std::path::Path::new(&current_path);
                                    find_next_video_in_folder(path)
                                });
                                drop(p);
                                // Disable save-position so loadfile won't re-save end-position
                                // for the finished video (prevents resume-loop)
                                let save_pos = config.borrow().save_position_on_quit;
                                if let Ok(mut p) = player.try_borrow_mut() {
                                    p.set_save_position_on_quit(false);
                                }
                                if let Some(next) = next_file {
                                    println!("Continuous play: loading next file: {}", next);
                                    if let Some(app) = window.application() {
                                        app.activate_action("load-file", Some(&next.to_variant()));
                                    }
                                } else {
                                    // Last/only video in folder — reset to beginning
                                    if let Ok(mut p) = player.try_borrow_mut() {
                                        let _ = p.seek_absolute(0.0);
                                    }
                                }
                                // Re-enable save-position after loadfile
                                if let Ok(mut p) = player.try_borrow_mut() {
                                    p.set_save_position_on_quit(save_pos);
                                }
                            }
                        }
                    } else {
                        eof_handled.set(false);
                    }
                }
                glib::ControlFlow::Continue
            }
        });

        // Save playback position when window is closed (MPV's built-in watch-later)
        window.connect_close_request({
            let player = player.clone();
            let video_widget = video_widget.clone();
            let closing = closing.clone();
            let inhibit_cookie = inhibit_cookie.clone();
            let app = app.clone();
            move |_| {
                closing.set(true);
                // Release the screensaver/suspend inhibit while the window still exists
                // (doing it later from a timer, after the window is gone, crashes GTK)
                if inhibit_cookie.get() != 0 {
                    app.uninhibit(inhibit_cookie.get());
                    inhibit_cookie.set(0);
                }
                if let Ok(mut p) = player.try_borrow_mut() {
                    p.write_watch_later_config();
                    // Orderly mpv shutdown while the GL context still exists
                    // (render context first, with its GL context current, then the core)
                    if video_widget.is_realized() {
                        video_widget.make_current();
                    }
                    p.shutdown();
                }
                glib::Propagation::Proceed
            }
        });

        // Single instance: register "load-file" action for loading files in existing window
        // Quit (Ctrl+Q, GNOME standard) — goes through close-request, so mpv shuts down orderly
        let quit_action = gio::SimpleAction::new("quit", None);
        quit_action.connect_activate({
            let window = window.clone();
            move |_, _| window.close()
        });
        app.add_action(&quit_action);
        app.set_accels_for_action("app.quit", &["<Control>q"]);

        let load_file_action = gio::SimpleAction::new("load-file", Some(&String::static_variant_type()));
        load_file_action.connect_activate({
            let start_playback = start_playback.clone();
            let window = window.clone();
            move |_, param| {
                if let Some(path_str) = param.and_then(|v| v.get::<String>()) {
                    println!("load-file action: {}", path_str);
                    if start_playback(&path_str, None, true) {
                        window.present();
                    }
                }
            }
        });
        app.add_action(&load_file_action);

        window.present();

        // Window moved to another monitor → update mpv's display refresh rate
        if let Some(surface) = window.surface() {
            let update_display_fps = update_display_fps.clone();
            surface.connect_enter_monitor(move |_, _| update_display_fps());
        }

        // If file was provided via command line / double-click, force realize
        // Show video widget first so GTK realizes it naturally, then load file
        if file_to_open.borrow().is_some() {
            println!("File provided on launch - showing video widget for natural realize");
            video_stack.set_visible_child(&video_widget);
        }
        }
    });

    app.run()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn size(json: &str) -> Option<(i32, i32)> {
        let v: serde_json::Value = serde_json::from_str(json).unwrap();
        parse_ffprobe_display_size(&v).map(|m| (m.width, m.height))
    }

    #[test]
    fn ffprobe_square_pixels() {
        assert_eq!(size(r#"{"streams":[{"width":1920,"height":800,"sample_aspect_ratio":"1:1","disposition":{"attached_pic":0}}]}"#),
                   Some((1920, 800)));
    }

    #[test]
    fn ffprobe_anamorphic_uses_sample_aspect_ratio() {
        // Real output for a 720x576 PAL 16:9 file
        assert_eq!(size(r#"{"streams":[{"width":720,"height":576,"sample_aspect_ratio":"64:45","disposition":{"attached_pic":0},"tags":{}}]}"#),
                   Some((1024, 576)));
    }

    #[test]
    fn ffprobe_sar_below_one_matches_mpv() {
        // Real file: 3840x2148, SAR 179:180 (DAR 16:9) — mpv reports dwidth/dheight 3840x2160
        assert_eq!(size(r#"{"streams":[{"width":3840,"height":2148,"sample_aspect_ratio":"179:180","disposition":{"attached_pic":0},"side_data_list":[{}]}]}"#),
                   Some((3840, 2160)));
    }

    #[test]
    fn ffprobe_rotation_side_data_swaps() {
        // Real output for a 1280x720 file with 90° display matrix
        assert_eq!(size(r#"{"streams":[{"width":1280,"height":720,"sample_aspect_ratio":"1:1","disposition":{"attached_pic":0},"tags":{},"side_data_list":[{"rotation":90}]}]}"#),
                   Some((720, 1280)));
        assert_eq!(size(r#"{"streams":[{"width":1280,"height":720,"side_data_list":[{"rotation":-90}]}]}"#),
                   Some((720, 1280)));
        assert_eq!(size(r#"{"streams":[{"width":1280,"height":720,"side_data_list":[{"rotation":180}]}]}"#),
                   Some((1280, 720)));
    }

    #[test]
    fn ffprobe_legacy_rotate_tag() {
        assert_eq!(size(r#"{"streams":[{"width":1920,"height":1080,"tags":{"rotate":"270"}}]}"#),
                   Some((1080, 1920)));
    }

    #[test]
    fn ffprobe_skips_cover_art() {
        // MP4/MKV cover art is a "video" stream with attached_pic=1 — must not size the window
        assert_eq!(size(r#"{"streams":[
            {"width":600,"height":600,"disposition":{"attached_pic":1}},
            {"width":3840,"height":1600,"sample_aspect_ratio":"1:1","disposition":{"attached_pic":0}}]}"#),
                   Some((3840, 1600)));
    }

    #[test]
    fn ffprobe_unknown_sar_and_no_video() {
        assert_eq!(size(r#"{"streams":[{"width":1280,"height":720,"sample_aspect_ratio":"0:1"}]}"#), Some((1280, 720)));
        assert_eq!(size(r#"{"streams":[]}"#), None);
        assert_eq!(size(r#"{}"#), None);
    }
}
