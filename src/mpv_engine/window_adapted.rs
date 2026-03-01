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

const APP_ID: &str = "rs.mpvg.MPVg";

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

/// Calculate popover x-offset so its left edge is `margin` px from the window's left edge.
/// GTK centers the popover on the parent button; this computes how far to shift it.
fn calc_popover_offset(button: &impl gtk::prelude::WidgetExt, popover: &gtk::Popover, margin: i32) -> i32 {
    let popover_w = popover.width();
    // If popover hasn't been allocated yet, use preferred width
    let popover_w = if popover_w > 1 { popover_w } else {
        let (_, natural) = popover.preferred_size();
        natural.width()
    };
    let btn_w = button.width();
    // button position relative to its toplevel window
    let btn_x = if let Some(point) = button.compute_point(
        &button.root().unwrap().upcast::<gtk::Widget>(),
        &gtk::graphene::Point::new(0.0, 0.0),
    ) {
        point.x() as i32
    } else {
        0
    };
    // Without offset, popover left edge = btn_x + btn_w/2 - popover_w/2
    // We want left edge at `margin` px from window left
    // offset = margin - btn_x - btn_w/2 + popover_w/2
    margin - btn_x - btn_w / 2 + popover_w / 2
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

/// Helper function to find SearchEntry in popover (for refresh after remove)
fn find_search_entry_in_popover(listbox: &gtk::ListBox) -> Option<gtk::SearchEntry> {
    // Walk up: listbox -> scroll -> main_box -> popover
    let mut current = listbox.parent();
    while let Some(widget) = current {
        if let Ok(popover) = widget.clone().downcast::<gtk::Popover>() {
            // Search recursively in popover children
            return find_search_entry_recursive(popover.child().as_ref());
        }
        current = widget.parent();
    }
    None
}

/// Recursive helper to find SearchEntry widget
fn find_search_entry_recursive(widget: Option<&gtk::Widget>) -> Option<gtk::SearchEntry> {
    if let Some(w) = widget {
        if let Ok(entry) = w.clone().downcast::<gtk::SearchEntry>() {
            return Some(entry);
        }

        // Try first child if this is a container
        if let Some(first_child) = w.first_child() {
            if let Some(found) = find_search_entry_recursive(Some(&first_child)) {
                return Some(found);
            }

            // Try siblings
            let mut sibling = first_child.next_sibling();
            while let Some(s) = sibling {
                if let Some(found) = find_search_entry_recursive(Some(&s)) {
                    return Some(found);
                }
                sibling = s.next_sibling();
            }
        }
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

/// Track information from ffprobe
#[derive(Debug, Clone)]
#[allow(dead_code)]
struct TrackInfo {
    pub index: i32,
    pub title: Option<String>,
    pub lang: Option<String>,
    pub codec: Option<String>,
}

/// Video metadata from ffprobe (dimensions + tracks)
#[derive(Debug, Clone)]
struct VideoMetadata {
    pub width: i32,
    pub height: i32,
    pub audio_tracks: Vec<TrackInfo>,
    pub subtitle_tracks: Vec<TrackInfo>,
}

/// Get video metadata using ffprobe (dimensions + audio + subtitle tracks)
fn get_video_metadata_ffprobe(path: &str) -> Option<VideoMetadata> {
    // Get dimensions
    let dimensions_output = Command::new("ffprobe")
        .args(&[
            "-v", "error",
            "-select_streams", "v:0",
            "-show_entries", "stream=width,height",
            "-of", "csv=s=x:p=0",
            path
        ])
        .output()
        .ok()?;

    if !dimensions_output.status.success() {
        return None;
    }

    let dimensions = String::from_utf8_lossy(&dimensions_output.stdout);
    // Take only first line (m2ts files may report multiple video streams)
    let first_line = dimensions.lines().next().unwrap_or("").trim();
    let parts: Vec<&str> = first_line.split('x').collect();

    let (width, height) = if parts.len() >= 2 {
        // HDR files may have extra fields from side_data (e.g., "3840x1600x")
        let w = parts[0].parse::<i32>().ok()?;
        let h = parts[1].parse::<i32>().ok()?;
        (w, h)
    } else {
        return None;
    };

    // Get audio tracks
    // Format: index,codec_name,language,title (title may be missing)
    let audio_output = Command::new("ffprobe")
        .args(&[
            "-v", "error",
            "-select_streams", "a",
            "-show_entries", "stream=index,codec_name:stream_tags=language,title",
            "-of", "csv=p=0",
            path
        ])
        .output()
        .ok()?;

    let mut audio_tracks = Vec::new();
    if audio_output.status.success() {
        for line in String::from_utf8_lossy(&audio_output.stdout).lines() {
            let parts: Vec<&str> = line.split(',').collect();
            if parts.len() >= 1 {
                if let Ok(index) = parts[0].parse::<i32>() {
                    // CSV format: index,codec_name,language,title
                    let codec = if parts.len() > 1 && !parts[1].is_empty() { Some(parts[1].to_string()) } else { None };
                    let lang = if parts.len() > 2 && !parts[2].is_empty() { Some(parts[2].to_string()) } else { None };
                    let title = if parts.len() > 3 && !parts[3].is_empty() { Some(parts[3].to_string()) } else { None };

                    audio_tracks.push(TrackInfo { index, title, lang, codec });
                }
            }
        }
    }

    // Get subtitle tracks
    // Format: index,codec_name,language,title (title may be missing)
    let subtitle_output = Command::new("ffprobe")
        .args(&[
            "-v", "error",
            "-select_streams", "s",
            "-show_entries", "stream=index,codec_name:stream_tags=language,title",
            "-of", "csv=p=0",
            path
        ])
        .output()
        .ok()?;

    let mut subtitle_tracks = Vec::new();
    if subtitle_output.status.success() {
        for line in String::from_utf8_lossy(&subtitle_output.stdout).lines() {
            let parts: Vec<&str> = line.split(',').collect();
            if parts.len() >= 1 {
                if let Ok(index) = parts[0].parse::<i32>() {
                    // CSV format: index,codec_name,language,title
                    let codec = if parts.len() > 1 && !parts[1].is_empty() { Some(parts[1].to_string()) } else { None };
                    let lang = if parts.len() > 2 && !parts[2].is_empty() { Some(parts[2].to_string()) } else { None };
                    let title = if parts.len() > 3 && !parts[3].is_empty() { Some(parts[3].to_string()) } else { None };

                    subtitle_tracks.push(TrackInfo { index, title, lang, codec });
                }
            }
        }
    }

    Some(VideoMetadata {
        width,
        height,
        audio_tracks,
        subtitle_tracks,
    })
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
                if let Some(path) = file.path() {
                    let path_str = path.to_string_lossy().to_string();
                    println!("File to open: {:?}", path);

                    // Try to get video metadata using ffprobe BEFORE opening window
                    let metadata = get_video_metadata_ffprobe(&path_str);
                    if let Some(ref meta) = metadata {
                        println!("Video metadata from ffprobe: {}x{}, {} audio tracks, {} subtitle tracks",
                                 meta.width, meta.height,
                                 meta.audio_tracks.len(), meta.subtitle_tracks.len());
                    } else {
                        println!("Could not read video metadata from ffprobe");
                    }

                    // Check if window already exists (single instance mode)
                    if app.active_window().is_some() {
                        // Window exists — use custom action to load file in existing window
                        println!("Single instance: loading file in existing window: {}", path_str);
                        app.activate_action("load-file", Some(&path_str.to_variant()));
                    } else {
                        // First launch — store file and metadata for realize callback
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

        // Store video metadata for track population
        let current_metadata: Rc<RefCell<Option<VideoMetadata>>> = Rc::new(RefCell::new(None));

        // Timer SourceIds for cancelling pending populate timers on new file load
        let subtitle_populate_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let audio_populate_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
        let resize_poll_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));

        // Function to resize window based on video resolution
        // Window will never exceed a percentage of monitor size (default 70%, configurable in preferences)
        let resize_window_to_video = Rc::new({
            let player = player.clone();
            let window = window.clone();
            let current_metadata = current_metadata.clone();
            let config = config.clone();
            let resize_poll_timer = resize_poll_timer.clone();
            move || {
                // Cancel any existing resize polling timer
                if let Some(old_id) = resize_poll_timer.borrow_mut().take() {
                    old_id.remove();
                }

                // Skip resize if auto-resize is disabled
                if !config.borrow().auto_resize_window {
                    return;
                }
                let window_scale = config.borrow().window_scale as f64 / 100.0;
                // Try ffprobe metadata first (instant, available for local files)
                if let Some(ref metadata) = *current_metadata.borrow() {
                    if metadata.width > 0 && metadata.height > 0 {
                        println!("Resize from ffprobe metadata: {}x{}", metadata.width, metadata.height);
                        let video_width = metadata.width as i64;
                        let video_height = metadata.height as i64;
                        use gtk::prelude::RootExt;
                        let display = RootExt::display(&window);
                        if let Some(surface) = window.surface() {
                            if let Some(monitor) = display.monitor_at_surface(&surface) {
                                let geometry = monitor.geometry();
                                let max_width = (geometry.width() as f64 * window_scale) as i32;
                                let max_height = (geometry.height() as f64 * window_scale) as i32;
                                // Scale video to fill window_scale % of monitor (both up and down)
                                let scale = (max_width as f64 / video_width as f64)
                                    .min(max_height as f64 / video_height as f64);
                                let target_width = (video_width as f64 * scale) as i32;
                                let target_height = (video_height as f64 * scale) as i32;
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
                        }
                        return;
                    }
                }

                // No ffprobe data (DLNA streams) — delay 500ms to let MPV start loading,
                // then poll with "2 consecutive matches" to ensure dimensions are stable
                let player = player.clone();
                let window = window.clone();
                let resize_poll_timer_for_closure = resize_poll_timer.clone();
                let resize_poll_timer_for_store = resize_poll_timer.clone();
                let id = glib::timeout_add_local(std::time::Duration::from_millis(100), move || {
                    let resize_poll_timer = resize_poll_timer_for_closure.clone();
                    let attempt = Rc::new(std::cell::Cell::new(0u32));
                    let prev_dims: Rc<std::cell::Cell<Option<(i64, i64)>>> = Rc::new(std::cell::Cell::new(None));
                    let player = player.clone();
                    let window = window.clone();
                    let resize_poll_timer_inner = resize_poll_timer.clone();
                    let poll_id = glib::timeout_add_local(std::time::Duration::from_millis(200), move || {
                        let current = attempt.get();
                        attempt.set(current + 1);

                        if let Ok(p) = player.try_borrow() {
                            if let (Some(w), Some(h)) = (p.get_video_width(), p.get_video_height()) {
                                let dims = (w, h);
                                if prev_dims.get() == Some(dims) {
                                    // 2 consecutive polls agree — dimensions are stable
                                    println!("Resize from MPV (stable after {} polls): {}x{}", current + 1, w, h);
                                    use gtk::prelude::RootExt;
                                    let display = RootExt::display(&window);
                                    if let Some(surface) = window.surface() {
                                        if let Some(monitor) = display.monitor_at_surface(&surface) {
                                            let geometry = monitor.geometry();
                                            let max_width = (geometry.width() as f64 * window_scale) as i32;
                                            let max_height = (geometry.height() as f64 * window_scale) as i32;
                                            let mut target_width = w as i32;
                                            let mut target_height = h as i32;
                                            let scale = (max_width as f64 / target_width as f64)
                                                .min(max_height as f64 / target_height as f64);
                                            target_width = (target_width as f64 * scale) as i32;
                                            target_height = (target_height as f64 * scale) as i32;
                                            println!("Window scaled to {}% of monitor {}x{}: video {}x{} -> window {}x{}",
                                                     (window_scale * 100.0) as i32,
                                                     geometry.width(), geometry.height(),
                                                     w, h, target_width, target_height);
                                            window.set_resizable(false);
                                            window.set_default_size(target_width, target_height);
                                        }
                                    }
                                    resize_poll_timer_inner.borrow_mut().take();
                                    return glib::ControlFlow::Break;
                                } else {
                                    println!("Resize poll {}: got {}x{}, waiting for confirmation...", current + 1, w, h);
                                    prev_dims.set(Some(dims));
                                }
                            }
                        }

                        if current >= 25 {
                            // Give up after 5s — use last known dimensions if available
                            if let Some((w, h)) = prev_dims.get() {
                                println!("Resize from MPV (timeout, using last known): {}x{}", w, h);
                                use gtk::prelude::RootExt;
                                let display = RootExt::display(&window);
                                if let Some(surface) = window.surface() {
                                    if let Some(monitor) = display.monitor_at_surface(&surface) {
                                        let geometry = monitor.geometry();
                                        let max_width = (geometry.width() as f64 * window_scale) as i32;
                                        let max_height = (geometry.height() as f64 * window_scale) as i32;
                                        let scale = (max_width as f64 / w as f64)
                                            .min(max_height as f64 / h as f64);
                                        let target_width = (w as f64 * scale) as i32;
                                        let target_height = (h as f64 * scale) as i32;
                                        window.set_resizable(false);
                                        window.set_default_size(target_width, target_height);
                                    }
                                }
                            } else {
                                println!("Warning: Could not get video dimensions after 5s");
                            }
                            resize_poll_timer_inner.borrow_mut().take();
                            return glib::ControlFlow::Break;
                        }
                        glib::ControlFlow::Continue
                    });
                    *resize_poll_timer.borrow_mut() = Some(poll_id);
                    glib::ControlFlow::Break
                });
                *resize_poll_timer_for_store.borrow_mut() = Some(id);
            }
        });

        // Function to update title from video metadata
        let title_label_ref: Rc<RefCell<Option<gtk::Label>>> = Rc::new(RefCell::new(None));
        let update_title = {
            let player = player.clone();
            let title_label_ref = title_label_ref.clone();
            Rc::new(move || {
                glib::timeout_add_local_once(std::time::Duration::from_millis(300), {
                    let player = player.clone();
                    let title_label_ref = title_label_ref.clone();
                    move || {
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
                                        // Use explicit media-title from metadata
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
                    }
                });
            })
        };


        // Function to populate tracks from ffprobe metadata (faster, used for initial load)
        let populate_tracks_from_metadata = Rc::new({
            let player = player.clone();
            let subtitle_box_ref = subtitle_box_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let audio_box_ref = audio_box_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let current_metadata = current_metadata.clone();

            move || {
                // Populate subtitle tracks from metadata
                if let (Some(sub_box), Some(ref metadata)) = (subtitle_box_ref.borrow().as_ref(), current_metadata.borrow().as_ref()) {
                    // Clear existing children
                    while let Some(child) = sub_box.first_child() {
                        sub_box.remove(&child);
                    }

                    // Add "Disabled" option first
                    let sub_none_btn = gtk::CheckButton::new();
                    let sub_none_label = gtk::Label::new(Some("Disabled"));
                    let sub_none_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                    sub_none_box.append(&sub_none_btn);
                    sub_none_box.append(&sub_none_label);
                    sub_box.append(&sub_none_box);
                    sub_none_btn.set_active(true); // Default to disabled

                    let player_none = player.clone();
                    sub_none_btn.connect_toggled(move |btn| {
                        if btn.is_active() {
                            if let Ok(mut p) = player_none.try_borrow_mut() {
                                let _ = p.set_subtitle_track(0);
                                println!("Subtitle disabled");
                            }
                            // CheckButton group automatically updates UI - no need to close popover
                        }
                    });

                    if metadata.subtitle_tracks.is_empty() {
                        let label = gtk::Label::new(Some("No subtitle tracks"));
                        sub_box.append(&label);
                    } else {
                        for (mpv_track_id, track_info) in metadata.subtitle_tracks.iter().enumerate() {
                            let track_btn = gtk::CheckButton::new();
                            track_btn.set_group(Some(&sub_none_btn));

                            // MPV track ID starts from 1 (not 0)
                            let mpv_id = (mpv_track_id + 1) as i64;

                            let track_label = if let Some(ref title) = track_info.title {
                                format!("{}", title)
                            } else if let Some(ref lang) = track_info.lang {
                                format!("Track {} ({})", mpv_id, lang)
                            } else {
                                format!("Track {}", mpv_id)
                            };

                            let label = gtk::Label::new(Some(&track_label));
                            let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                            hbox.append(&track_btn);
                            hbox.append(&label);

                            let player_clone = player.clone();
                            track_btn.connect_toggled(move |btn| {
                                if btn.is_active() {
                                    if let Ok(mut p) = player_clone.try_borrow_mut() {
                                        let _ = p.set_subtitle_track(mpv_id);
                                        println!("Selected subtitle track: {} (MPV ID)", mpv_id);
                                    }
                                    // CheckButton group automatically updates UI - no need to close popover
                                    // User will close it by clicking outside
                                }
                            });

                            sub_box.append(&hbox);
                        }
                        println!("Loaded {} subtitle tracks from metadata", metadata.subtitle_tracks.len());
                    }
                    if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                        wrap_popover_content(sub_pop, sub_box, 450);
                    }
                }

                // Populate audio tracks from metadata
                if let (Some(audio_box), Some(ref metadata)) = (audio_box_ref.borrow().as_ref(), current_metadata.borrow().as_ref()) {
                    // Clear existing children
                    while let Some(child) = audio_box.first_child() {
                        audio_box.remove(&child);
                    }

                    if metadata.audio_tracks.is_empty() {
                        let label = gtk::Label::new(Some("No audio tracks"));
                        audio_box.append(&label);
                    } else {
                        // Hidden anchor button to ensure radio button style
                        let group_anchor = gtk::CheckButton::new();

                        for (mpv_track_id, track_info) in metadata.audio_tracks.iter().enumerate() {
                            let track_btn = gtk::CheckButton::new();
                            track_btn.set_group(Some(&group_anchor));

                            // MPV track ID starts from 1 (not 0)
                            let mpv_id = (mpv_track_id + 1) as i64;

                            // Select first audio track by default
                            if mpv_track_id == 0 {
                                track_btn.set_active(true);
                            }

                            let track_label = if let Some(ref title) = track_info.title {
                                format!("{}", title)
                            } else if let Some(ref lang) = track_info.lang {
                                format!("Track {} ({})", mpv_id, lang)
                            } else {
                                format!("Track {}", mpv_id)
                            };

                            let label = gtk::Label::new(Some(&track_label));
                            let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                            hbox.append(&track_btn);
                            hbox.append(&label);

                            let player_clone = player.clone();
                            track_btn.connect_toggled(move |btn| {
                                if btn.is_active() {
                                    if let Ok(mut p) = player_clone.try_borrow_mut() {
                                        let _ = p.set_audio_track(mpv_id);
                                        println!("Selected audio track: {} (MPV ID)", mpv_id);
                                    }
                                    // CheckButton group automatically updates UI - no need to close popover
                                }
                            });

                            audio_box.append(&hbox);
                        }
                        println!("Loaded {} audio tracks from metadata", metadata.audio_tracks.len());
                    }
                    if let Some(aud_pop) = audio_popover_ref.borrow().as_ref() {
                        wrap_popover_content(aud_pop, audio_box, 450);
                    }
                }
            }
        });

        // Function to populate subtitle tracks from MPV (fallback for Open button scenario)
        let populate_subtitle_tracks = Rc::new({
            let player = player.clone();
            let subtitle_box_ref = subtitle_box_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let window = window.clone();

            move || {
                // Delay 200ms to allow MPV to fully load track info
                glib::timeout_add_local_once(std::time::Duration::from_millis(200), {
                    let player = player.clone();
                    let subtitle_box_ref = subtitle_box_ref.clone();
                    let subtitle_popover_ref = subtitle_popover_ref.clone();
                    let window = window.clone();

                    move || {
                        if let (Ok(p), Some(sub_box)) = (player.try_borrow(), subtitle_box_ref.borrow().as_ref()) {
                            // Clear all existing children
                            while let Some(child) = sub_box.first_child() {
                                sub_box.remove(&child);
                            }

                            // Add "Disabled" option first
                            let sub_none_btn = gtk::CheckButton::new();
                            let sub_none_label = gtk::Label::new(Some("Disabled"));
                            let sub_none_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                            sub_none_box.append(&sub_none_btn);
                            sub_none_box.append(&sub_none_label);
                            sub_box.append(&sub_none_box);

                            let subtitle_tracks = p.get_subtitle_tracks();
                            let current_sub = p.get_subtitle_track();

                            // Set "Disabled" active if no subtitle is selected
                            sub_none_btn.set_active(current_sub == 0 || current_sub == -1);

                            let player_none = player.clone();
                            sub_none_btn.connect_toggled(move |btn| {
                                if btn.is_active() {
                                    if let Ok(mut p) = player_none.try_borrow_mut() {
                                        let _ = p.set_subtitle_track(0);
                                        println!("Subtitle disabled");
                                    }
                                }
                            });

                            // Separator before Load button
                            let sep1 = gtk::Separator::new(gtk::Orientation::Horizontal);
                            sub_box.append(&sep1);

                            // Load Subtitle File button
                            let load_sub_btn = gtk::Button::new();
                            let load_sub_hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                            let load_sub_icon = gtk::Image::from_icon_name("document-open-symbolic");
                            let load_sub_label = gtk::Label::new(Some("Load"));
                            load_sub_hbox.append(&load_sub_icon);
                            load_sub_hbox.append(&load_sub_label);
                            load_sub_btn.set_child(Some(&load_sub_hbox));
                            load_sub_btn.add_css_class("flat");
                            sub_box.append(&load_sub_btn);

                            load_sub_btn.connect_clicked({
                                let player = player.clone();
                                let subtitle_box_ref = subtitle_box_ref.clone();
                                let window = window.clone();
                                move |_| {
                                    let file_dialog = gtk::FileDialog::new();
                                    file_dialog.set_title("Select Subtitle File");

                                    let filter = gtk::FileFilter::new();
                                    filter.set_name(Some("Subtitle Files"));
                                    filter.add_pattern("*.srt");
                                    filter.add_pattern("*.ass");
                                    filter.add_pattern("*.ssa");
                                    filter.add_pattern("*.vtt");
                                    filter.add_pattern("*.sub");

                                    let filters = gio::ListStore::new::<gtk::FileFilter>();
                                    filters.append(&filter);
                                    file_dialog.set_filters(Some(&filters));

                                    file_dialog.open(Some(&window), gio::Cancellable::NONE, {
                                        let player = player.clone();
                                        let subtitle_box_ref = subtitle_box_ref.clone();
                                        let window = window.clone();
                                        move |result| {
                                            if let Ok(file) = result {
                                                if let Some(path) = file.path() {
                                                    let path_str = path.to_string_lossy().to_string();
                                                    println!("Loading subtitle file: {}", path_str);

                                                    match player.try_borrow_mut() {
                                                        Ok(mut p) => {
                                                            if let Err(e) = p.add_subtitle_file(&path_str) {
                                                                eprintln!("Failed to add subtitle: {:?}", e);
                                                                return;
                                                            }
                                                            drop(p);

                                                            // Refresh subtitle tracks after 500ms
                                                            glib::timeout_add_local_once(std::time::Duration::from_millis(500), {
                                                                let player = player.clone();
                                                                let subtitle_box_ref = subtitle_box_ref.clone();
                                                                let window = window.clone();
                                                                move || {
                                                                    // Inline re-populate (same logic)
                                                                    if let (Ok(p), Some(sub_box)) = (player.try_borrow(), subtitle_box_ref.borrow().as_ref()) {
                                                                        while let Some(child) = sub_box.first_child() {
                                                                            sub_box.remove(&child);
                                                                        }
                                                                        // Re-create Disabled option
                                                                        let sub_none_btn = gtk::CheckButton::new();
                                                                        let sub_none_label = gtk::Label::new(Some("Disabled"));
                                                                        let sub_none_box = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                                                                        sub_none_box.append(&sub_none_btn);
                                                                        sub_none_box.append(&sub_none_label);
                                                                        sub_box.append(&sub_none_box);
                                                                        let current_sub = p.get_subtitle_track();
                                                                        sub_none_btn.set_active(current_sub == 0 || current_sub == -1);
                                                                        let player_none = player.clone();
                                                                        sub_none_btn.connect_toggled(move |btn| {
                                                                            if btn.is_active() {
                                                                                if let Ok(mut p) = player_none.try_borrow_mut() {
                                                                                    let _ = p.set_subtitle_track(0);
                                                                                }
                                                                            }
                                                                        });
                                                                        // Separator + Load button
                                                                        let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
                                                                        sub_box.append(&sep);
                                                                        let btn = gtk::Button::new();
                                                                        let bx = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                                                                        bx.append(&gtk::Image::from_icon_name("document-open-symbolic"));
                                                                        bx.append(&gtk::Label::new(Some("Load")));
                                                                        btn.set_child(Some(&bx));
                                                                        btn.add_css_class("flat");
                                                                        // Re-wire load button (simple: just print message since recursive is complex)
                                                                        btn.connect_clicked({
                                                                            let player = player.clone();
                                                                            let window = window.clone();
                                                                            move |_| {
                                                                                let file_dialog = gtk::FileDialog::new();
                                                                                file_dialog.set_title("Select Subtitle File");
                                                                                let filter = gtk::FileFilter::new();
                                                                                filter.set_name(Some("Subtitle Files"));
                                                                                filter.add_pattern("*.srt");
                                                                                filter.add_pattern("*.ass");
                                                                                filter.add_pattern("*.ssa");
                                                                                filter.add_pattern("*.vtt");
                                                                                filter.add_pattern("*.sub");
                                                                                let filters = gio::ListStore::new::<gtk::FileFilter>();
                                                                                filters.append(&filter);
                                                                                file_dialog.set_filters(Some(&filters));
                                                                                file_dialog.open(Some(&window), gio::Cancellable::NONE, {
                                                                                    let player = player.clone();
                                                                                    move |result| {
                                                                                        if let Ok(file) = result {
                                                                                            if let Some(path) = file.path() {
                                                                                                if let Ok(mut p) = player.try_borrow_mut() {
                                                                                                    let _ = p.add_subtitle_file(&path.to_string_lossy());
                                                                                                }
                                                                                            }
                                                                                        }
                                                                                    }
                                                                                });
                                                                            }
                                                                        });
                                                                        sub_box.append(&btn);
                                                                        // Separator + tracks
                                                                        let sep2 = gtk::Separator::new(gtk::Orientation::Horizontal);
                                                                        sub_box.append(&sep2);
                                                                        for track in p.get_subtitle_tracks() {
                                                                            let track_btn = gtk::CheckButton::new();
                                                                            track_btn.set_group(Some(&sub_none_btn));
                                                                            track_btn.set_active(track.selected);
                                                                            let track_label = if let Some(title) = &track.title {
                                                                                title.clone()
                                                                            } else if let Some(lang) = &track.lang {
                                                                                format!("Track {} ({})", track.id, lang)
                                                                            } else {
                                                                                format!("Track {}", track.id)
                                                                            };
                                                                            let label = gtk::Label::new(Some(&track_label));
                                                                            label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                                                                            label.set_max_width_chars(15);
                                                                            label.set_xalign(0.0);
                                                                            let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                                                                            hbox.append(&track_btn);
                                                                            hbox.append(&label);
                                                                            let player_clone = player.clone();
                                                                            let track_id = track.id;
                                                                            track_btn.connect_toggled(move |btn| {
                                                                                if btn.is_active() {
                                                                                    if let Ok(mut p) = player_clone.try_borrow_mut() {
                                                                                        let _ = p.set_subtitle_track(track_id);
                                                                                    }
                                                                                }
                                                                            });
                                                                            sub_box.append(&hbox);
                                                                        }
                                                                    }
                                                                }
                                                            });
                                                        }
                                                        Err(_) => {
                                                            eprintln!("Could not borrow player for subtitle add");
                                                        }
                                                    }
                                                }
                                            }
                                        }
                                    });
                                }
                            });

                            // Separator before tracks
                            let sep2 = gtk::Separator::new(gtk::Orientation::Horizontal);
                            sub_box.append(&sep2);

                            let track_count = subtitle_tracks.len();
                            if track_count == 0 {
                                let label = gtk::Label::new(Some("No subtitle tracks"));
                                sub_box.append(&label);
                            } else {
                                for track in subtitle_tracks {
                                    let track_btn = gtk::CheckButton::new();
                                    track_btn.set_group(Some(&sub_none_btn));
                                    track_btn.set_active(track.selected);

                                    let track_label = if let Some(title) = &track.title {
                                        format!("{}", title)
                                    } else if let Some(lang) = &track.lang {
                                        format!("Track {} ({})", track.id, lang)
                                    } else {
                                        format!("Track {}", track.id)
                                    };

                                    let label = gtk::Label::new(Some(&track_label));
                                    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                                    label.set_max_width_chars(15);
                                    label.set_xalign(0.0);
                                    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                                    hbox.append(&track_btn);
                                    hbox.append(&label);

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

                                    sub_box.append(&hbox);
                                }

                                println!("Loaded {} subtitle tracks", track_count);
                            }
                            if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                                wrap_popover_content(sub_pop, sub_box, 450);
                            }
                        }
                    }
                });
            }
        });

        // Populate audio tracks from MPV (for DLNA streams without ffprobe metadata)
        let populate_audio_tracks = Rc::new({
            let player = player.clone();
            let audio_box_ref = audio_box_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();

            move || {
                // Delay 200ms to allow MPV to fully load track info
                glib::timeout_add_local_once(std::time::Duration::from_millis(200), {
                    let player = player.clone();
                    let audio_box_ref = audio_box_ref.clone();
                    let audio_popover_ref = audio_popover_ref.clone();

                    move || {
                        if let (Ok(p), Some(audio_box)) = (player.try_borrow(), audio_box_ref.borrow().as_ref()) {
                            // Clear existing children
                            while let Some(child) = audio_box.first_child() {
                                audio_box.remove(&child);
                            }

                            let audio_tracks = p.get_audio_tracks();
                            let _current_audio = p.get_audio_track();

                            let track_count = audio_tracks.len();
                            if track_count == 0 {
                                let label = gtk::Label::new(Some("No audio tracks"));
                                audio_box.append(&label);
                            } else {
                                // Hidden anchor button to ensure radio button style
                                let group_anchor = gtk::CheckButton::new();

                                for track in audio_tracks {
                                    let track_btn = gtk::CheckButton::new();
                                    track_btn.set_group(Some(&group_anchor));

                                    track_btn.set_active(track.selected);

                                    let track_label = if let Some(title) = &track.title {
                                        format!("{}", title)
                                    } else if let Some(lang) = &track.lang {
                                        format!("Track {} ({})", track.id, lang)
                                    } else {
                                        format!("Track {}", track.id)
                                    };

                                    let label = gtk::Label::new(Some(&track_label));
                                    let hbox = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                                    hbox.append(&track_btn);
                                    hbox.append(&label);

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

                                    audio_box.append(&hbox);
                                }

                                println!("Populated {} audio tracks from MPV", track_count);
                            }
                            if let Some(aud_pop) = audio_popover_ref.borrow().as_ref() {
                                wrap_popover_content(aud_pop, audio_box, 450);
                            }
                        }
                    }
                });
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
                        if p.is_paused() {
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
            let has_video = has_video.clone();
            let pending_video_show = pending_video_show.clone();
            let video_stack = video_stack.clone();
            let video_metadata = video_metadata.clone();
            let populate_tracks_from_metadata = populate_tracks_from_metadata.clone();
            let schedule_subtitle_populate = schedule_subtitle_populate.clone();
            let current_metadata = current_metadata.clone();
            let update_title = update_title.clone();
            let config = config.clone();
            move |widget| {
                if *realize_called.borrow() {
                    println!("WARNING: realize called AGAIN - skipping re-initialization");
                    return;
                }
                *realize_called.borrow_mut() = true;

                println!("GLArea realize - initializing MpvWrapper");
                widget.make_current();

                let mut p = player.borrow_mut();
                if let Err(e) = p.initialize(&config.borrow()) {
                    eprintln!("MPV init failed: {:?}", e);
                    return;
                }

                // Apply save-position-on-quit from config
                p.set_save_position_on_quit(config.borrow().save_position_on_quit);

                // Render update: atomic flag + high-priority idle check (like Ecotube)
                let needs_render = Arc::new(AtomicBool::new(false));

                // Poll atomic flag every 4ms (effectively immediate while keeping CPU low)
                // This is much faster than 16ms and close to Ecotube's g_idle_add approach
                glib::timeout_add_local(std::time::Duration::from_millis(4), {
                    let video_widget_weak = video_widget_weak.clone();
                    let needs_render = needs_render.clone();
                    let pending_video_show = pending_video_show.clone();
                    let video_stack = video_stack.clone();
                    move || {
                        if video_widget_weak.upgrade().is_none() {
                            return glib::ControlFlow::Break;
                        }
                        if needs_render.swap(false, Ordering::Relaxed) {
                            if let Some(video_widget) = video_widget_weak.upgrade() {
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

                // Drop the mutable borrow before scheduling idle callback
                drop(p);

                // Auto-load file if opened via double-click
                // Use idle_add to ensure everything is properly initialized
                let path_to_load = file_to_open.borrow().clone(); // Clone and drop borrow immediately
                if let Some(path_clone) = path_to_load {
                    let player = player.clone();
                    let has_video = has_video.clone();
                    let pending_video_show = pending_video_show.clone();
                    let _widget = widget.clone();

                    println!("Scheduling auto-load for: {}", path_clone);

                    // Delay file loading to let GL context and VAAPI stabilize after realize
                    // (idle_add fires too soon — causes SIGSEGV in Mesa VAAPI on some drivers)
                    glib::timeout_add_local_once(std::time::Duration::from_millis(500), {
                        let populate_tracks_from_metadata = populate_tracks_from_metadata.clone();
                        let schedule_subtitle_populate = schedule_subtitle_populate.clone();
                        let current_metadata = current_metadata.clone();
                        let video_metadata = video_metadata.clone();
                        let update_title = update_title.clone();
                        let config = config.clone();
                        let pending_video_show = pending_video_show.clone();
                        move || {
                        // Copy metadata from app-level storage to window-level storage
                        if let Some(metadata) = video_metadata.borrow().clone() {
                            *current_metadata.borrow_mut() = Some(metadata);
                        }

                        println!("Auto-loading file from double-click: {}", path_clone);

                        if let Ok(mut p) = player.try_borrow_mut() {
                            if let Err(e) = p.load_file(&path_clone) {
                                eprintln!("Failed to auto-load file: {:?}", e);
                            } else {
                                // Video loaded successfully
                                *has_video.borrow_mut() = true;
                                pending_video_show.set(true);
                                println!("File auto-loaded successfully!");

                                // Drop mutable borrow before calling other functions
                                drop(p);

                                // Add to recent files
                                config.borrow_mut().add_recent_file(path_clone.clone());
                                let _ = config.borrow().save();

                                // NOTE: No need to resize window - already sized correctly via ffprobe before window creation

                                // Update title from metadata
                                update_title();

                                // Populate audio and subtitle tracks from metadata (fast, embedded only)
                                populate_tracks_from_metadata();

                                // After MPV loads, also populate from MPV to include external subtitles
                                // Small delay to let MPV scan for external subtitle files
                                schedule_subtitle_populate(500);

                            }
                        }
                        }
                    });

                    // Clear the file_to_open so it doesn't load again
                    *file_to_open.borrow_mut() = None;
                }
            }
        });

        // Resize callback - queue render when size changes
        video_widget.connect_resize({
            let video_widget = video_widget.clone();
            move |_, _width, _height| {
                video_widget.queue_render();
            }
        });

        // Render callback - simplified with MpvWrapper
        video_widget.connect_render({
            let player = player.clone();
            let has_video = has_video.clone();
            move |widget, _context| {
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

                let scale = widget.scale_factor();
                let fb_width = width * scale;
                let fb_height = height * scale;

                match player.try_borrow_mut() {
                    Ok(mut p) => {
                        if p.has_render_context() {
                            let _ = p.render_opengl(widget, fb_width, fb_height);
                        }
                    }
                    Err(_) => {}
                }

                glib::Propagation::Stop
            }
        });

        // Re-render when GLArea resizes (e.g., fullscreen toggle while paused)
        video_widget.connect_resize({
            let video_widget = video_widget.clone();
            let player = player.clone();
            move |_, _, _| {
                if let Ok(mut p) = player.try_borrow_mut() {
                    p.request_render();
                }
                video_widget.queue_render();
            }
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


        let open_main_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        open_main_box.set_size_request(450, -1);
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
            let player = player.clone();
            let video_widget = video_widget.clone();
            let has_video = has_video.clone();
            let pending_video_show = pending_video_show.clone();
            let config = config.clone();
            let populate_tracks_from_metadata = populate_tracks_from_metadata.clone();
            let schedule_subtitle_populate = schedule_subtitle_populate.clone();
            let current_metadata = current_metadata.clone();
            let resize_window_to_video = resize_window_to_video.clone();
            let update_title = update_title.clone();
            let open_popover = open_popover.clone();
            move |_| {
                println!("OPEN Load button clicked!");

                // Close popover before opening file dialog
                open_popover.popdown();

                // Force realize GLArea if not already realized
                if !video_widget.is_realized() {
                    println!("Forcing GLArea realize...");
                    video_widget.realize();

                    // Give GTK time to process realize
                    let main_context = glib::MainContext::default();
                    for _ in 0..5 {
                        main_context.iteration(false);
                    }
                }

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

                let video_widget_clone = video_widget.clone();
                let pending_video_show_clone = pending_video_show.clone();
                dialog.open(Some(&window), gio::Cancellable::NONE, {
                    let player = player.clone();
                    let has_video = has_video.clone();
                    let config = config.clone();
                    let populate_tracks_from_metadata = populate_tracks_from_metadata.clone();
                    let schedule_subtitle_populate = schedule_subtitle_populate.clone();
                    let current_metadata = current_metadata.clone();
                    let resize_window_to_video = resize_window_to_video.clone();
                    let update_title = update_title.clone();
                    move |result| {
                        let _video_widget = video_widget_clone.clone();
                        let pending_video_show = pending_video_show_clone.clone();
                        match result {
                            Ok(file) => {
                                if let Some(path) = file.path() {
                                    let path_str = path.to_string_lossy().to_string();
                                    println!("Loading file: {:?}", path);

                                    // Get metadata using ffprobe BEFORE loading into MPV
                                    if let Some(metadata) = get_video_metadata_ffprobe(&path_str) {
                                        println!("Metadata from ffprobe: {}x{}, {} audio, {} subtitle tracks",
                                                 metadata.width, metadata.height,
                                                 metadata.audio_tracks.len(), metadata.subtitle_tracks.len());
                                        *current_metadata.borrow_mut() = Some(metadata);
                                    }

                                    // Player is already initialized in realize callback
                                    match player.try_borrow_mut() {
                                        Ok(mut p) => {
                                            if let Err(e) = p.load_file(&path_str) {
                                                eprintln!("Failed to load file: {:?}", e);
                                                return;
                                            }

                                            // Video loaded successfully
                                            *has_video.borrow_mut() = true;

                                            // Add to recent files
                                            config.borrow_mut().add_recent_file(path_str.clone());
                                            let _ = config.borrow().save();

                                            // Show video view when first frame is ready
                                            pending_video_show.set(true);
                                            println!("File loaded successfully!");

                                            // Drop mutable borrow before calling other functions
                                            drop(p);

                                            // Resize window to 70% of video resolution
                                            resize_window_to_video();

                                            // Update title from metadata
                                            update_title();

                                            // Populate audio and subtitle tracks from metadata (fast, embedded only)
                                            populate_tracks_from_metadata();

                                            // After MPV loads, also populate from MPV to include external subtitles
                                            schedule_subtitle_populate(500);
                                        }
                                        Err(_) => {
                                            eprintln!("Could not borrow player");
                                        }
                                    }
                                }
                            }
                            Err(_) => {
                                // Dialog cancelled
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
        open_back_btn.set_icon_name("go-previous-symbolic");
        open_back_btn.add_css_class("flat");
        open_back_btn.set_visible(false);
        open_nav_box.append(&open_back_btn);

        let open_breadcrumb = gtk::Label::new(None);
        open_breadcrumb.set_hexpand(true);
        open_breadcrumb.set_xalign(0.0);
        open_breadcrumb.set_ellipsize(gtk::pango::EllipsizeMode::Start);
        open_breadcrumb.set_max_width_chars(1);
        open_breadcrumb.add_css_class("dim-label");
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
        open_scroll.set_min_content_width(450);
        open_scroll.set_min_content_height(100);
        open_scroll.set_max_content_height(415);
        open_scroll.set_propagate_natural_height(true);

        let open_listbox = gtk::ListBox::new();
        open_listbox.set_selection_mode(gtk::SelectionMode::None);
        open_scroll.set_child(Some(&open_listbox));
        open_main_box.append(&open_scroll);

        open_popover.set_child(Some(&open_main_box));
        open_button.set_popover(Some(&open_popover));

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
                    name_label.set_xalign(0.0);
                    name_label.set_hexpand(true);
                    name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    name_label.set_max_width_chars(1);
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
                    name_label.set_xalign(0.0);
                    name_label.set_hexpand(true);
                    name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    name_label.set_max_width_chars(1);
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
                    name_label.set_xalign(0.0);
                    name_label.set_hexpand(true);
                    name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    name_label.set_max_width_chars(1);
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
            let player = player.clone();
            let video_widget = video_widget.clone();
            let has_video = has_video.clone();
            let pending_video_show = pending_video_show.clone();
            let config = config.clone();
            let populate_tracks_from_metadata = populate_tracks_from_metadata.clone();
            let schedule_subtitle_populate = schedule_subtitle_populate.clone();
            let current_metadata = current_metadata.clone();
            let resize_window_to_video = resize_window_to_video.clone();
            let update_title = update_title.clone();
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

                    // Force realize GLArea if not already
                    if !video_widget.is_realized() {
                        video_widget.realize();
                        let main_context = glib::MainContext::default();
                        for _ in 0..5 {
                            main_context.iteration(false);
                        }
                    }

                    // Get metadata using ffprobe
                    if let Some(metadata) = get_video_metadata_ffprobe(&path) {
                        *current_metadata.borrow_mut() = Some(metadata);
                    }

                    match player.try_borrow_mut() {
                        Ok(mut p) => {
                            if let Err(e) = p.load_file(&path) {
                                eprintln!("Failed to load file: {:?}", e);
                                return;
                            }

                            *has_video.borrow_mut() = true;

                            config.borrow_mut().add_recent_file(path.clone());
                            let _ = config.borrow().save();

                            pending_video_show.set(true);

                            drop(p);

                            resize_window_to_video();
                            update_title();
                            populate_tracks_from_metadata();
                            schedule_subtitle_populate(500);
                        }
                        Err(_) => {
                            eprintln!("Could not borrow player");
                        }
                    }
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
            let open_button = open_button.clone();
            move |popover| {
                let offset = calc_popover_offset(&open_button, popover, 20);
                popover.set_offset(offset, 0);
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

        // Track if mouse is over UI elements (for auto-hide logic)
        let mouse_over_ui = Rc::new(RefCell::new(false));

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

                // Title (ellipsized to fit)
                let name_label = gtk::Label::new(Some(&item.title));
                name_label.set_xalign(0.0);
                name_label.set_hexpand(true);
                name_label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                name_label.set_max_width_chars(1); // Let layout determine actual width
                hbox.append(&name_label);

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
        back_button.set_icon_name("go-previous-symbolic");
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
        breadcrumb_label.add_css_class("dim-label");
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

        // ScrolledWindow for list - fixed width, flexible height
        let scrolled = gtk::ScrolledWindow::new();
        scrolled.set_min_content_width(450);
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
            let _dlna_client = dlna_client.clone();
            let player = player.clone();
            let video_widget = video_widget.clone();
            let has_video = has_video.clone();
            let pending_video_show = pending_video_show.clone();
            let resize_window_to_video = resize_window_to_video.clone();
            let update_title = update_title.clone();
            let schedule_audio_populate = schedule_audio_populate.clone();
            let schedule_subtitle_populate = schedule_subtitle_populate.clone();
            let nav_stack = nav_stack.clone();
            let update_breadcrumb = update_breadcrumb.clone();
            let browse_and_populate = browse_and_populate.clone();
            let current_metadata = current_metadata.clone();
            move |_, row| {
                // Get item data from row (use data() to keep it, or steal + restore)
                let item_id: Option<String> = unsafe { row.steal_data("dlna_item_id") };
                let is_container: Option<bool> = unsafe { row.steal_data("dlna_is_container") };
                let stream_url: Option<String> = unsafe { row.steal_data("dlna_stream_url") };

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

                // If it's a video file, play it
                if let (Some(false), Some(url)) = (is_container, stream_url) {
                    println!("Playing DLNA stream: {}", url);

                    if !video_widget.is_realized() {
                        video_widget.realize();
                    }

                    match player.try_borrow_mut() {
                        Ok(mut p) => {
                            if let Err(e) = p.load_file(&url) {
                                eprintln!("Failed to load DLNA stream: {:?}", e);
                                return;
                            }

                            *has_video.borrow_mut() = true;

                            // Note: DLNA streams not added to recent files
                            // (stream URLs are server-dependent and lack meaningful names)

                            drop(p);

                            // Show video widget when first frame is ready
                            pending_video_show.set(true);

                            // Clear ffprobe metadata so resize uses MPV polling for DLNA streams
                            *current_metadata.borrow_mut() = None;

                            resize_window_to_video();
                            update_title();

                            schedule_audio_populate(500);
                            schedule_subtitle_populate(500);
                        }
                        Err(_) => {
                            eprintln!("Could not borrow player to load DLNA stream");
                        }
                    }
                    return;
                }

                // If it's a folder, navigate into it (content swap)
                if let (Some(true), Some(id)) = (is_container, item_id) {
                    // Extract folder name from row
                    let folder_name = if let Some(child) = row.child() {
                        if let Ok(hbox) = child.downcast::<gtk::Box>() {
                            if let Some(icon) = hbox.first_child() {
                                if let Some(label) = icon.next_sibling() {
                                    if let Ok(l) = label.downcast::<gtk::Label>() {
                                        l.text().to_string()
                                    } else { "Folder".to_string() }
                                } else { "Folder".to_string() }
                            } else { "Folder".to_string() }
                        } else { "Folder".to_string() }
                    } else { "Folder".to_string() };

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
            let dlna_button = dlna_button.clone();

            move |popover| {
                let offset = calc_popover_offset(&dlna_button, popover, 20);
                popover.set_offset(offset, 0);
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
        // Offset calculated dynamically in connect_show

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
        // Offset calculated dynamically in connect_show
        recent_button.set_popover(Some(&recent_popover));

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
            let recent_button = recent_button.clone();
            move |popover| {
                let offset = calc_popover_offset(&recent_button, popover, 20);
                popover.set_offset(offset, 0);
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

                                // Refresh list
                                if let Some(listbox) = find_parent_listbox(btn.upcast_ref::<gtk::Widget>()) {
                                    if let Some(search_entry) = find_search_entry_in_popover(&listbox) {
                                        let query = search_entry.text().to_string();

                                        // Clear listbox
                                        while let Some(child) = listbox.first_child() {
                                            listbox.remove(&child);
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
                                            listbox.append(&empty_row);
                                        } else {
                                            // Recreate rows (inline logic duplicated from above)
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

                                                // Recursive handler (same logic)
                                                let path_for_remove = recent_file.path.clone();
                                                remove_btn.connect_clicked({
                                                    let config = config.clone();
                                                    let path = path_for_remove.clone();
                                                    move |btn| {
                                                        config.borrow_mut().remove_recent_file(&path);
                                                        let _ = config.borrow().save();

                                                        if let Some(listbox) = find_parent_listbox(btn.upcast_ref::<gtk::Widget>()) {
                                                            if let Some(search_entry) = find_search_entry_in_popover(&listbox) {
                                                                let query = search_entry.text().to_string();
                                                                while let Some(child) = listbox.first_child() {
                                                                    listbox.remove(&child);
                                                                }
                                                                let recent_files = config.borrow().get_recent_files();
                                                                let filtered: Vec<_> = recent_files.iter()
                                                                    .filter(|f| f.matches_search(&query))
                                                                    .collect();
                                                                if filtered.is_empty() {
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
                                                    }
                                                });

                                                row_box.append(&remove_btn);
                                                row.set_child(Some(&row_box));

                                                // Store path in row data
                                                unsafe {
                                                    row.set_data("file_path", recent_file.path.clone());
                                                }

                                                listbox.append(&row);
                                            }
                                        }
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
                                    if let Some(search_entry) = find_search_entry_in_popover(&listbox) {
                                        let query = search_entry.text().to_string();
                                        while let Some(child) = listbox.first_child() {
                                            listbox.remove(&child);
                                        }
                                        let recent_files = config.borrow().get_recent_files();
                                        let filtered: Vec<_> = recent_files.iter()
                                            .filter(|f| f.matches_search(&query))
                                            .collect();
                                        if filtered.is_empty() {
                                            let empty_row = gtk::ListBoxRow::new();
                                            empty_row.set_activatable(false);
                                            let empty_label = gtk::Label::new(Some("No recent files"));
                                            empty_label.add_css_class("dim-label");
                                            empty_label.set_margin_top(20);
                                            empty_label.set_margin_bottom(20);
                                            empty_row.set_child(Some(&empty_label));
                                            listbox.append(&empty_row);
                                        } else {
                                            // Recreate filtered rows (inline)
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
                                                row_box.append(&remove_btn);

                                                row.set_child(Some(&row_box));
                                                unsafe {
                                                    row.set_data("file_path", recent_file.path.clone());
                                                }
                                                listbox.append(&row);
                                            }
                                        }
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
            let player = player.clone();
            let video_widget = video_widget.clone();
            let has_video = has_video.clone();
            let pending_video_show = pending_video_show.clone();
            let config = config.clone();
            let current_metadata = current_metadata.clone();
            let populate_tracks_from_metadata = populate_tracks_from_metadata.clone();
            let schedule_subtitle_populate = schedule_subtitle_populate.clone();
            let resize_window_to_video = resize_window_to_video.clone();
            let update_title = update_title.clone();
            let recent_popover = recent_popover.clone();
            move |_, row| {
                // Get path from row data
                let path: Option<String> = unsafe { row.steal_data("file_path") };
                if let Some(path_str) = path {
                    // Check if file still exists
                    if !std::path::Path::new(&path_str).exists() {
                        eprintln!("File no longer exists: {}", path_str);
                        config.borrow_mut().remove_recent_file(&path_str);
                        let _ = config.borrow().save();
                        return;
                    }

                    println!("Loading recent file: {}", path_str);

                    // Force realize GLArea if not already
                    if !video_widget.is_realized() {
                        println!("Forcing GLArea realize...");
                        video_widget.realize();

                        let main_context = glib::MainContext::default();
                        for _ in 0..5 {
                            main_context.iteration(false);
                        }
                    }

                    // Get metadata using ffprobe
                    if let Some(metadata) = get_video_metadata_ffprobe(&path_str) {
                        println!("Metadata from ffprobe: {}x{}, {} audio, {} subtitle tracks",
                                 metadata.width, metadata.height,
                                 metadata.audio_tracks.len(), metadata.subtitle_tracks.len());
                        *current_metadata.borrow_mut() = Some(metadata);
                    }

                    // Load file
                    match player.try_borrow_mut() {
                        Ok(mut p) => {
                            if let Err(e) = p.load_file(&path_str) {
                                eprintln!("Failed to load file: {:?}", e);
                                return;
                            }

                            *has_video.borrow_mut() = true;

                            // Add to recent files (updates timestamp)
                            config.borrow_mut().add_recent_file(path_str.clone());
                            let _ = config.borrow().save();

                            // Populate tracks from metadata
                            populate_tracks_from_metadata();

                            // Show video when first frame is ready
                            pending_video_show.set(true);
                            println!("Recent file loaded successfully!");

                            drop(p);

                            // Resize window
                            resize_window_to_video();

                            // Update title (300ms delay)
                            glib::timeout_add_local_once(std::time::Duration::from_millis(300), {
                                let update_title = update_title.clone();
                                move || {
                                    update_title();
                                }
                            });

                            // Populate subtitle tracks (500ms delay for external files)
                            schedule_subtitle_populate(500);

                            // Close popover
                            recent_popover.popdown();
                        }
                        Err(_) => {
                            eprintln!("Could not borrow player");
                        }
                    }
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

        // Add motion controller to recent popover for UI auto-hide
        let recent_popover_motion = gtk::EventControllerMotion::new();
        recent_popover_motion.connect_enter({
            let mouse_over_ui = mouse_over_ui.clone();
            move |_, _, _| {
                *mouse_over_ui.borrow_mut() = true;
            }
        });
        recent_popover_motion.connect_leave({
            let mouse_over_ui = mouse_over_ui.clone();
            move |_| {
                *mouse_over_ui.borrow_mut() = false;
            }
        });
        recent_popover.add_controller(recent_popover_motion);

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
                about.set_application_icon("rs.mpvg.MPVg");
                about.set_version("0.1.0");
                about.set_developer_name("MPVg Team");
                about.set_comments("Modern video player built with Rust + GTK4 + libmpv");
                about.set_website("https://github.com/yourusername/mpvg");
                about.set_issue_url("https://github.com/yourusername/mpvg/issues");
                about.set_license_type(gtk::License::Gpl30);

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
        *menu_popover_ref.borrow_mut() = Some(menu_popover.clone());

        // Motion controller for hamburger menu popover (prevents UI auto-hide)
        let menu_popover_motion = gtk::EventControllerMotion::new();
        menu_popover_motion.connect_enter({
            let mouse_over_ui = mouse_over_ui.clone();
            move |_, _, _| {
                *mouse_over_ui.borrow_mut() = true;
            }
        });
        menu_popover_motion.connect_leave({
            let mouse_over_ui = mouse_over_ui.clone();
            move |_| {
                *mouse_over_ui.borrow_mut() = false;
            }
        });
        menu_popover.add_controller(menu_popover_motion);

        // GestureClick for cross-popover close on hamburger button
        let menu_gesture = gtk::GestureClick::new();
        menu_gesture.connect_pressed({
            let menu_popover = menu_popover.clone();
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
                    if p.is_paused() {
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

        // change-value: only fires on USER interaction (drag, click, keyboard)
        // NOT fired by programmatic set_value() — no user_seeking flag needed
        // Store pending seek value, throttle timer sends actual seek command
        let pending_seek = Rc::new(Cell::new(None::<f64>));

        seek_bar.connect_change_value({
            let has_video = has_video.clone();
            let pending_seek = pending_seek.clone();
            move |_scale, _scroll_type, value| {
                if *has_video.borrow() {
                    pending_seek.set(Some(value));
                }
                glib::Propagation::Proceed
            }
        });

        // Throttled seek: send pending seek every 50ms to avoid flooding MPV
        glib::timeout_add_local(std::time::Duration::from_millis(50), {
            let player = player.clone();
            let pending_seek = pending_seek.clone();
            let has_video = has_video.clone();
            move || {
                if let Some(seek_time) = pending_seek.replace(None) {
                    if *has_video.borrow() {
                        if let Ok(mut p) = player.try_borrow_mut() {
                            // Drain MPV event queue before sending new seek
                            // Prevents async reply events from accumulating
                            p.process_events();
                            let _ = p.set_time_pos(seek_time);
                        }
                    }
                }
                glib::ControlFlow::Continue
            }
        });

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
                    let duration = p.get_duration();
                    let time_pos = p.get_time_pos();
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

        // Stop button handler (needs seek_bar and time labels to be created first)
        stop_btn.connect_clicked({
            let player = player.clone();
            let has_video = has_video.clone();
            let play_pause_btn = play_pause_btn.clone();
            let video_widget = video_widget.clone();
            let video_stack = video_stack.clone();
            let status_page = status_page.clone();
            let seek_bar = seek_bar.clone();
            let current_time_label = current_time_label.clone();
            let total_time_label = total_time_label.clone();
            move |_| {
                if let Ok(mut p) = player.try_borrow_mut() {
                    // Remove saved position so it doesn't resume after stop
                    p.delete_watch_later_config();
                    let _ = p.stop();
                    *has_video.borrow_mut() = false;
                    // Force render cycle to clear GLArea to black (prevents stale frame flash)
                    video_widget.queue_render();
                    play_pause_btn.set_icon_name("mpvg-play-symbolic");
                    seek_bar.set_value(0.0);
                    seek_bar.set_range(0.0, 1.0);
                    current_time_label.set_text("00:00");
                    total_time_label.set_text("00:00");
                    video_stack.set_visible_child(&status_page);
                }
            }
        });

        // Seek preview popover (time + thumbnail on hover)
        let seek_popover = gtk::Popover::new();
        seek_popover.set_parent(&seek_bar);
        seek_popover.set_position(gtk::PositionType::Top);
        seek_popover.set_autohide(false);
        seek_popover.set_can_focus(false);
        seek_popover.add_css_class("seek-preview-popover");

        let popover_content = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let popover_image = gtk::Picture::new();
        popover_image.set_size_request(256, 144);
        let popover_label = gtk::Label::new(None);
        popover_label.set_justify(gtk::Justification::Center);
        popover_label.set_halign(gtk::Align::Center);
        popover_content.append(&popover_image);
        popover_content.append(&popover_label);
        seek_popover.set_child(Some(&popover_content));

        // Shared state for thumbnail generation
        let current_video_path: Rc<RefCell<Option<String>>> = Rc::new(RefCell::new(None));
        let last_thumb_time: Rc<Cell<f64>> = Rc::new(Cell::new(-1.0));
        let thumb_pending: Rc<Cell<bool>> = Rc::new(Cell::new(false));

        // Motion controller on seekbar for hover preview
        let seek_motion = gtk::EventControllerMotion::new();

        seek_motion.connect_enter({
            let seek_popover = seek_popover.clone();
            let has_video = has_video.clone();
            move |_, _, _| {
                if *has_video.borrow() {
                    seek_popover.popup();
                }
            }
        });

        seek_motion.connect_leave({
            let seek_popover = seek_popover.clone();
            let last_thumb_time = last_thumb_time.clone();
            move |_| {
                seek_popover.popdown();
                last_thumb_time.set(-1.0);
            }
        });

        seek_motion.connect_motion({
            let seek_bar = seek_bar.clone();
            let seek_popover = seek_popover.clone();
            let popover_label = popover_label.clone();
            let popover_image = popover_image.clone();
            let has_video = has_video.clone();
            let last_duration = Rc::new(Cell::new(0.0f64));
            let player = player.clone();
            let chapter_list = chapter_list.clone();
            let current_video_path = current_video_path.clone();
            let last_thumb_time = last_thumb_time.clone();
            let thumb_pending = thumb_pending.clone();
            move |_, x, _| {
                if !*has_video.borrow() { return; }

                // Get duration from player
                let duration = if let Ok(p) = player.try_borrow() {
                    let d = p.get_duration();
                    last_duration.set(d);
                    d
                } else {
                    last_duration.get()
                };
                if duration <= 0.0 { return; }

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

                // Format time label (with chapter title if applicable)
                let show_hours = duration >= 3600.0;
                let time_text = format_time(time, show_hours);

                let chapters = chapter_list.borrow();
                let mut chapter_title: Option<&str> = None;
                for i in 0..chapters.len() {
                    let (ch_time, ref title) = chapters[i];
                    if ch_time > time {
                        if i > 0 {
                            if let Some(ref t) = chapters[i - 1].1 {
                                chapter_title = Some(t.as_str());
                            }
                        }
                        break;
                    } else if i == chapters.len() - 1 {
                        if let Some(ref t) = title {
                            chapter_title = Some(t.as_str());
                        }
                    }
                }

                if let Some(title) = chapter_title {
                    popover_label.set_markup(&format!(
                        "<b>{}</b>\n<span>{}</span>",
                        glib::markup_escape_text(title),
                        time_text
                    ));
                } else {
                    popover_label.set_text(&time_text);
                }

                // Generate thumbnail (throttled: only if time changed by >1s)
                let time_int = time as i64;
                let last_time_int = last_thumb_time.get() as i64;
                if time_int != last_time_int && !thumb_pending.get() {
                    last_thumb_time.set(time);
                    let video_path = current_video_path.borrow().clone();
                    if let Some(path) = video_path {
                        thumb_pending.set(true);
                        let popover_image = popover_image.clone();
                        let thumb_pending = thumb_pending.clone();
                        let thumb_path = format!("/tmp/mpvg_thumb_{}.png", std::process::id());
                        let time_secs = time as i32;
                        glib::spawn_future_local(async move {
                            let thumb_path_clone = thumb_path.clone();
                            let result = gio::spawn_blocking(move || {
                                // ffmpegthumbnailer -t accepts percentage (0-100) or absolute time with format HH:MM:SS
                                let time_str = format!("{:02}:{:02}:{:02}", time_secs / 3600, (time_secs % 3600) / 60, time_secs % 60);
                                let ok = std::process::Command::new("ffmpegthumbnailer")
                                    .args(["-i", &path, "-o", &thumb_path_clone, "-t", &time_str, "-s", "256"])
                                    .output()
                                    .map(|o| o.status.success())
                                    .unwrap_or(false);
                                if ok {
                                    std::fs::read(&thumb_path_clone).ok()
                                } else {
                                    None
                                }
                            }).await;
                            // Only update image if we got a valid thumbnail
                            // On failure, keep previous thumbnail visible
                            if let Ok(Some(bytes)) = result {
                                if !bytes.is_empty() {
                                    let gbytes = glib::Bytes::from(&bytes);
                                    if let Ok(texture) = gtk::gdk::Texture::from_bytes(&gbytes) {
                                        popover_image.set_paintable(Some(&texture));
                                    }
                                }
                            }
                            thumb_pending.set(false);
                        });
                    }
                }
            }
        });

        seek_bar.add_controller(seek_motion);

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
        let audio_label = gtk::Label::new(Some("No audio tracks"));
        audio_box.append(&audio_label);

        // Store reference for later population
        *audio_box_ref.borrow_mut() = Some(audio_box.clone());
        *audio_popover_ref.borrow_mut() = Some(audio_popover.clone());

        audio_popover.set_child(Some(&audio_box));
        audio_btn.set_popover(Some(&audio_popover));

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
        let subtitle_label = gtk::Label::new(Some("No subtitle tracks"));
        subtitle_box.append(&subtitle_label);

        // Store reference for later population
        *subtitle_box_ref.borrow_mut() = Some(subtitle_box.clone());

        subtitle_popover.set_child(Some(&subtitle_box));
        subtitle_btn.set_popover(Some(&subtitle_popover));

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

        // Volume control - use VolumeButton which has proper icon thresholds
        #[allow(deprecated)]
        let volume_btn = gtk::VolumeButton::new();

        // Custom embedded volume icons
        // ScaleButton icon order: [0]=min value, [1]=max value, [2..]=intermediate
        volume_btn.set_icons(&[
            "mpvg-volume-muted-symbolic",   // 0% (min)
            "mpvg-volume-high-symbolic",    // 100% (max)
            "mpvg-volume-low-symbolic",     // ~1-50% (intermediate)
            "mpvg-volume-medium-symbolic",  // ~51-99% (intermediate)
        ]);

        // Create adjustment for 0-100 range
        let adjustment = gtk::Adjustment::new(100.0, 0.0, 100.0, 2.0, 10.0, 0.0);
        volume_btn.set_adjustment(&adjustment);
        volume_btn.set_value(100.0); // 100% default
        volume_btn.set_tooltip_text(Some("Volume"));

        // VolumeButton is a ScaleButton which is a MenuButton - access its popover
        use gtk::prelude::Cast;
        if let Some(menu_button) = volume_btn.dynamic_cast_ref::<gtk::MenuButton>() {
            if let Some(popover) = menu_button.popover() {
                if let Some(popover) = popover.downcast_ref::<gtk::Popover>() {
                    popover.set_autohide(false);

                    // Store volume popover reference
                    *volume_popover_ref.borrow_mut() = Some(popover.clone());

                    // Close other popovers when volume popover opens
                    popover.connect_show({
                        let audio_popover_ref = audio_popover_ref.clone();
                        let subtitle_popover_ref = subtitle_popover_ref.clone();
                        let dlna_popover_ref = dlna_popover_ref.clone();
                        let recent_popover_ref = recent_popover_ref.clone();
                        let open_popover_ref = open_popover_ref.clone();
                        move |_| {
                            if let Some(aud_pop) = audio_popover_ref.borrow().as_ref() {
                                if aud_pop.is_visible() { aud_pop.popdown(); }
                            }
                            if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                                if sub_pop.is_visible() { sub_pop.popdown(); }
                            }
                            if let Some(dlna_pop) = dlna_popover_ref.borrow().as_ref() {
                                if dlna_pop.is_visible() { dlna_pop.popdown(); }
                            }
                            if let Some(rec_pop) = recent_popover_ref.borrow().as_ref() {
                                if rec_pop.is_visible() { rec_pop.popdown(); }
                            }
                            if let Some(open_pop) = open_popover_ref.borrow().as_ref() {
                                if open_pop.is_visible() { open_pop.popdown(); }
                            }
                        }
                    });
                }
            }

        }

        // GestureClick on volume button to close other popovers (volume has special ScaleButton behavior)
        let volume_click = gtk::GestureClick::new();
        volume_click.connect_pressed({
            let audio_popover_ref = audio_popover_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            move |_, _, _, _| {
                if let Some(aud_pop) = audio_popover_ref.borrow().as_ref() {
                    if aud_pop.is_visible() { aud_pop.popdown(); }
                }
                if let Some(sub_pop) = subtitle_popover_ref.borrow().as_ref() {
                    if sub_pop.is_visible() { sub_pop.popdown(); }
                }
                if let Some(dlna_pop) = dlna_popover_ref.borrow().as_ref() {
                    if dlna_pop.is_visible() { dlna_pop.popdown(); }
                }
                if let Some(rec_pop) = recent_popover_ref.borrow().as_ref() {
                    if rec_pop.is_visible() { rec_pop.popdown(); }
                }
                if let Some(menu_pop) = menu_popover_ref.borrow().as_ref() {
                    if menu_pop.is_visible() { menu_pop.popdown(); }
                }
                if let Some(open_pop) = open_popover_ref.borrow().as_ref() {
                    if open_pop.is_visible() { open_pop.popdown(); }
                }
            }
        });
        volume_btn.add_controller(volume_click);

        // Track previous volume for mute toggle
        let previous_volume = Rc::new(RefCell::new(100.0));
        let is_muted = Rc::new(RefCell::new(false));
        let osd_version = Rc::new(RefCell::new(0u32));

        volume_btn.connect_value_changed({
            let player = player.clone();
            let is_muted = is_muted.clone();
            let previous_volume = previous_volume.clone();
            let volume_osd = volume_osd.clone();
            let osd_version = osd_version.clone();
            move |_, value| {
                // If not muted and value changed, update previous volume
                if !*is_muted.borrow() && value > 0.0 {
                    *previous_volume.borrow_mut() = value;
                }

                if let Ok(mut p) = player.try_borrow_mut() {
                    let _ = p.set_volume(value / 100.0); // Convert to 0.0-1.0
                }

                // Show OSD
                volume_osd.set_text(&format!("Volume: {}%", value as i32));
                volume_osd.set_visible(true);

                // Increment version to invalidate previous timer
                let current_version = *osd_version.borrow() + 1;
                *osd_version.borrow_mut() = current_version;

                // Hide OSD after 1 second (check version to see if still valid)
                glib::timeout_add_seconds_local(1, {
                    let volume_osd = volume_osd.clone();
                    let osd_version = osd_version.clone();
                    move || {
                        // Only hide if this is still the current version
                        if *osd_version.borrow() == current_version {
                            volume_osd.set_visible(false);
                        }
                        glib::ControlFlow::Break
                    }
                });
            }
        });

        // Right-click to mute/unmute
        let volume_gesture = gtk::GestureClick::new();
        volume_gesture.set_button(3); // Right mouse button
        volume_gesture.connect_pressed({
            let volume_btn = volume_btn.clone();
            let is_muted = is_muted.clone();
            let previous_volume = previous_volume.clone();
            move |_, _, _, _| {
                if *is_muted.borrow() {
                    // Unmute - restore previous volume
                    volume_btn.set_value(*previous_volume.borrow());
                    *is_muted.borrow_mut() = false;
                } else {
                    // Mute - save current and set to 0
                    *previous_volume.borrow_mut() = volume_btn.value();
                    volume_btn.set_value(0.0);
                    *is_muted.borrow_mut() = true;
                }
            }
        });
        volume_btn.add_controller(volume_gesture);

        let popup = volume_btn.popup().downcast::<gtk::Popover>().unwrap();
        popup.set_position(gtk::PositionType::Top);
        popup.set_has_arrow(true);
        popup.set_offset(0, -5); // Move 5px more up

        // Store volume popover reference for auto-hide check
        *volume_popover_ref.borrow_mut() = Some(popup.clone());

        right_controls.append(&volume_btn);

        // Scroll wheel on video to control volume
        let video_scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        video_scroll.connect_scroll({
            let volume_btn = volume_btn.clone();
            move |_, _dx, dy| {
                let current = volume_btn.value();
                if dy < 0.0 {
                    // Scroll up - increase volume
                    volume_btn.set_value((current + 2.0).min(100.0));
                } else {
                    // Scroll down - decrease volume
                    volume_btn.set_value((current - 2.0).max(0.0));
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
            let header_bar = header_bar.clone();
            let controls_toolbar = controls_toolbar.clone();
            let controls_visible = controls_visible.clone();
            let last_mouse_activity = last_mouse_activity.clone();
            let video_widget = video_widget.clone();
            let mouse_over_ui = mouse_over_ui.clone();
            let dlna_popover_ref = dlna_popover_ref.clone();
            let recent_popover_ref = recent_popover_ref.clone();
            let menu_popover_ref = menu_popover_ref.clone();
            let open_popover_ref = open_popover_ref.clone();
            let subtitle_popover_ref = subtitle_popover_ref.clone();
            let audio_popover_ref = audio_popover_ref.clone();
            let volume_popover_ref = volume_popover_ref.clone();
            let config = config.clone();

            move || {
                let now = std::time::Instant::now();
                let last_activity = *last_mouse_activity.borrow();
                let elapsed = now.duration_since(last_activity).as_secs_f64();
                let is_visible = *controls_visible.borrow();
                let mut is_over_ui = *mouse_over_ui.borrow();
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

        // Add motion controllers to header_bar and controls_toolbar to track mouse over UI
        let header_motion = gtk::EventControllerMotion::new();
        header_motion.connect_enter({
            let mouse_over_ui = mouse_over_ui.clone();
            move |_, _, _| {
                *mouse_over_ui.borrow_mut() = true;
            }
        });
        header_motion.connect_leave({
            let mouse_over_ui = mouse_over_ui.clone();
            move |_| {
                *mouse_over_ui.borrow_mut() = false;
            }
        });
        header_bar.add_controller(header_motion);

        // Note: header_bar click handler removed - DLNA MenuButton has autohide behavior

        let toolbar_motion = gtk::EventControllerMotion::new();
        toolbar_motion.connect_enter({
            let mouse_over_ui = mouse_over_ui.clone();
            move |_, _, _| {
                *mouse_over_ui.borrow_mut() = true;
            }
        });
        toolbar_motion.connect_leave({
            let mouse_over_ui = mouse_over_ui.clone();
            move |_| {
                *mouse_over_ui.borrow_mut() = false;
            }
        });
        controls_toolbar.add_controller(toolbar_motion);

        // Note: controls_toolbar click handler removed - DLNA MenuButton has autohide behavior

        // Add motion controllers to popover-s to prevent UI auto-hide when mouse is over them
        if let Some(audio_pop) = audio_popover_ref.borrow().as_ref() {
            let audio_popover_motion = gtk::EventControllerMotion::new();
            audio_popover_motion.connect_enter({
                let mouse_over_ui = mouse_over_ui.clone();
                move |_, _, _| {
                    *mouse_over_ui.borrow_mut() = true;
                }
            });
            audio_popover_motion.connect_leave({
                let mouse_over_ui = mouse_over_ui.clone();
                move |_| {
                    *mouse_over_ui.borrow_mut() = false;
                }
            });
            audio_pop.add_controller(audio_popover_motion);
        }

        if let Some(subtitle_pop) = subtitle_popover_ref.borrow().as_ref() {
            let subtitle_popover_motion = gtk::EventControllerMotion::new();
            subtitle_popover_motion.connect_enter({
                let mouse_over_ui = mouse_over_ui.clone();
                move |_, _, _| {
                    *mouse_over_ui.borrow_mut() = true;
                }
            });
            subtitle_popover_motion.connect_leave({
                let mouse_over_ui = mouse_over_ui.clone();
                move |_| {
                    *mouse_over_ui.borrow_mut() = false;
                }
            });
            subtitle_pop.add_controller(subtitle_popover_motion);
        }

        // Add motion controller to DLNA popover
        let dlna_popover_motion = gtk::EventControllerMotion::new();
        dlna_popover_motion.connect_enter({
            let mouse_over_ui = mouse_over_ui.clone();
            move |_, _, _| {
                *mouse_over_ui.borrow_mut() = true;
            }
        });
        dlna_popover_motion.connect_leave({
            let mouse_over_ui = mouse_over_ui.clone();
            move |_| {
                *mouse_over_ui.borrow_mut() = false;
            }
        });
        dlna_popover.add_controller(dlna_popover_motion);

        // Add motion controller to Open popover
        let open_popover_motion = gtk::EventControllerMotion::new();
        open_popover_motion.connect_enter({
            let mouse_over_ui = mouse_over_ui.clone();
            move |_, _, _| {
                *mouse_over_ui.borrow_mut() = true;
            }
        });
        open_popover_motion.connect_leave({
            let mouse_over_ui = mouse_over_ui.clone();
            move |_| {
                *mouse_over_ui.borrow_mut() = false;
            }
        });
        open_popover.add_controller(open_popover_motion);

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
            let video_widget = video_widget.clone();
            let has_video = has_video.clone();
            let pending_video_show = pending_video_show.clone();
            let config = config.clone();
            let current_metadata = current_metadata.clone();
            let resize_window_to_video = resize_window_to_video.clone();
            let update_title = update_title.clone();
            let populate_tracks_from_metadata = populate_tracks_from_metadata.clone();
            let schedule_subtitle_populate = schedule_subtitle_populate.clone();
            move |_, value, _, _| {
                if let Ok(file) = value.get::<gio::File>() {
                    if let Some(path) = file.path() {
                        let path_str = path.to_string_lossy().to_string();
                        println!("Drag and drop: {}", path_str);

                        // Check if it's a subtitle file
                        let is_subtitle = path_str.to_lowercase().ends_with(".srt") ||
                                         path_str.to_lowercase().ends_with(".ass") ||
                                         path_str.to_lowercase().ends_with(".ssa") ||
                                         path_str.to_lowercase().ends_with(".vtt") ||
                                         path_str.to_lowercase().ends_with(".sub");

                        if is_subtitle {
                            // Load as subtitle if video is already playing
                            if *has_video.borrow() {
                                match player.try_borrow_mut() {
                                    Ok(mut p) => {
                                        if let Err(e) = p.add_subtitle_file(&path_str) {
                                            eprintln!("Failed to add subtitle: {:?}", e);
                                            return false;
                                        }
                                        println!("Subtitle loaded: {}", path_str);

                                        // Refresh subtitle tracks after 500ms
                                        schedule_subtitle_populate(500);
                                        return true;
                                    }
                                    Err(_) => {
                                        eprintln!("Could not borrow player for subtitle add");
                                        return false;
                                    }
                                }
                            } else {
                                println!("Cannot add subtitle: no video loaded");
                                return false;
                            }
                        }

                        // Force realize GLArea if not already realized
                        if !video_widget.is_realized() {
                            video_widget.realize();
                            let main_context = glib::MainContext::default();
                            for _ in 0..5 {
                                main_context.iteration(false);
                            }
                        }

                        // Get metadata using ffprobe
                        if let Some(metadata) = get_video_metadata_ffprobe(&path_str) {
                            *current_metadata.borrow_mut() = Some(metadata);
                        }

                        // Load file (same as Open button)
                        match player.try_borrow_mut() {
                            Ok(mut p) => {
                                if let Err(e) = p.load_file(&path_str) {
                                    eprintln!("Failed to load dropped file: {:?}", e);
                                    return false;
                                }

                                *has_video.borrow_mut() = true;

                                // Add to recent files
                                config.borrow_mut().add_recent_file(path_str.clone());
                                let _ = config.borrow().save();

                                pending_video_show.set(true);

                                drop(p);

                                resize_window_to_video();
                                update_title();
                                populate_tracks_from_metadata();

                                schedule_subtitle_populate(500);

                            }
                            Err(_) => {
                                eprintln!("Could not borrow player for drag and drop");
                                return false;
                            }
                        }

                        return true;
                    }
                }
                false
            }
        });
        main_overlay.add_controller(drop_target);

        // Keyboard shortcuts for seeking and fullscreen
        let key_controller = gtk::EventControllerKey::new();
        key_controller.connect_key_pressed({
            let player = player.clone();
            let has_video = has_video.clone();
            let window = window.clone();
            let volume_btn = volume_btn.clone();
            let chapter_times = chapter_times.clone();
            move |_, keyval, _keycode, _state| {
                let mut handled = false;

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
                    let current = volume_btn.value();
                    volume_btn.set_value((current + 2.0).min(100.0));
                    handled = true;
                }
                if !handled && (keyval == gtk::gdk::Key::minus || keyval == gtk::gdk::Key::KP_Subtract) {
                    let current = volume_btn.value();
                    volume_btn.set_value((current - 2.0).max(0.0));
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
                        if p.is_paused() {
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
                                let current_time = p.get_time_pos();
                                let chapters = chapter_times.borrow();

                                if let Some(&next_chapter) = chapters.iter().find(|&&t| t > current_time + 0.5) {
                                    drop(chapters);
                                    let _ = p.set_time_pos(next_chapter);
                                }
                                true
                            }
                            gtk::gdk::Key::Down => {
                                // Down: jump to previous chapter
                                let current_time = p.get_time_pos();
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
            let player = player.clone();
            move |window| {
                if window.is_fullscreen() {
                    fullscreen_header_btn.set_icon_name("mpvg-fullscreen-exit-symbolic");
                    fullscreen_header_btn.set_tooltip_text(Some("Exit Fullscreen"));
                } else {
                    fullscreen_header_btn.set_icon_name("mpvg-fullscreen-symbolic");
                    fullscreen_header_btn.set_tooltip_text(Some("Fullscreen"));
                }
                // Re-render current frame when toggling fullscreen while paused
                if let Ok(mut p) = player.try_borrow_mut() {
                    p.request_render();
                }
                video_widget.queue_render();
            }
        });

        window.set_content(Some(&main_overlay));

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
            let gresource_bytes = glib::Bytes::from_static(include_bytes!("../../data/mpvg.gresource"));
            if let Ok(resource) = gio::Resource::from_data(&gresource_bytes) {
                gio::resources_register(&resource);
                icon_theme.add_resource_path("/com/github/mpvg/icons");
            }
        }

        // Fast timer: process MPV events frequently (like Ecotube's event-driven wakeup)
        // This must NOT be in the same timer as UI updates to avoid blocking seekbar
        glib::timeout_add_local(std::time::Duration::from_millis(16), {
            let player = player.clone();
            move || {
                if let Ok(mut p) = player.try_borrow_mut() {
                    p.process_events();
                }
                glib::ControlFlow::Continue
            }
        });

        // Slow timer: UI updates only (250ms like Ecotube)
        glib::timeout_add_local(std::time::Duration::from_millis(250), {
            let player = player.clone();
            let current_time_label = current_time_label.clone();
            let total_time_label = total_time_label.clone();
            let seek_bar = seek_bar.clone();
            let play_pause_btn = play_pause_btn.clone();
            let has_video = has_video.clone();
            let last_duration = Rc::new(Cell::new(0.0f64));
            let chapter_times = chapter_times.clone();
            let chapter_list = chapter_list.clone();
            let current_video_path = current_video_path.clone();
            let inhibit_cookie = inhibit_cookie.clone();
            let app = app.clone();
            let window = window.clone();
            let time_remaining_mode = time_remaining_mode.clone();
            let config = config.clone();
            let eof_handled = Rc::new(Cell::new(false));
            move || {
                // When no video loaded, reset state and uninhibit screen saver
                if !*has_video.borrow() {
                    last_duration.set(0.0);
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
                    let video_playing = !p.is_paused();
                    if p.is_paused() {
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
                    let current_time = p.get_time_pos();
                    let duration = p.get_duration();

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

                            // Update video path for thumbnail generation
                            *current_video_path.borrow_mut() = p.get_path();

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
                            *chapter_list.borrow_mut() = chapters.iter()
                                .filter(|ch| ch.time >= 0.0)
                                .map(|ch| (ch.time, ch.title.clone()))
                                .collect();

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

                        // set_value does NOT trigger change-value, safe to call always
                        seek_bar.set_value(current_time);
                    }

                    // Handle EOF: reset finished video and optionally load next
                    if p.is_eof_reached() {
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
            move |_| {
                if let Ok(p) = player.try_borrow() {
                    p.write_watch_later_config();
                }
                glib::Propagation::Proceed
            }
        });

        // Single instance: register "load-file" action for loading files in existing window
        let load_file_action = gio::SimpleAction::new("load-file", Some(&String::static_variant_type()));
        load_file_action.connect_activate({
            let player = player.clone();
            let video_widget = video_widget.clone();
            let has_video = has_video.clone();
            let pending_video_show = pending_video_show.clone();
            let config = config.clone();
            let current_metadata = current_metadata.clone();
            let resize_window_to_video = resize_window_to_video.clone();
            let update_title = update_title.clone();
            let populate_tracks_from_metadata = populate_tracks_from_metadata.clone();
            let schedule_subtitle_populate = schedule_subtitle_populate.clone();
            let window = window.clone();
            move |_, param| {
                if let Some(path_str) = param.and_then(|v| v.get::<String>()) {
                    println!("load-file action: {}", path_str);

                    // Force realize GLArea if not already realized
                    if !video_widget.is_realized() {
                        println!("load-file: GLArea NOT realized, forcing realize...");
                        video_widget.realize();
                        let main_context = glib::MainContext::default();
                        for _ in 0..5 {
                            main_context.iteration(false);
                        }
                    } else {
                        println!("load-file: GLArea already realized");
                    }

                    // Get metadata using ffprobe
                    if let Some(metadata) = get_video_metadata_ffprobe(&path_str) {
                        println!("load-file: Metadata from ffprobe: {}x{}, {} audio, {} subtitle tracks",
                                 metadata.width, metadata.height,
                                 metadata.audio_tracks.len(), metadata.subtitle_tracks.len());
                        *current_metadata.borrow_mut() = Some(metadata);
                    }

                    // Load file (same as DnD)
                    match player.try_borrow_mut() {
                        Ok(mut p) => {
                            if let Err(e) = p.load_file(&path_str) {
                                eprintln!("Failed to load file via action: {:?}", e);
                                return;
                            }

                            *has_video.borrow_mut() = true;

                            // Add to recent files
                            config.borrow_mut().add_recent_file(path_str.clone());
                            let _ = config.borrow().save();

                            pending_video_show.set(true);

                            drop(p);

                            // Delay resize to allow window to stabilize after MPV re-initialization
                            glib::timeout_add_local_once(std::time::Duration::from_millis(200), {
                                let resize_window_to_video = resize_window_to_video.clone();
                                move || {
                                    resize_window_to_video();
                                }
                            });

                            update_title();
                            populate_tracks_from_metadata();

                            schedule_subtitle_populate(500);

                            window.present();
                        }
                        Err(_) => {
                            eprintln!("Could not borrow player for load-file action");
                        }
                    }
                }
            }
        });
        app.add_action(&load_file_action);

        window.present();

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
