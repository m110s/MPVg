//! The player side of `AppView`: the video view, loading (`start_playback` — the one
//! entry point like in the GTK version), mpv events, the periodic tick (position, EOF,
//! auto-hide, keep-awake), seeking, volume, tracks, seek bar thumbnails, closing.

use crate::mpv::{self, EndFileReason, MpvEvent, Thumb, Thumbnailer};
use crate::{AppView, app_log, win32};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mpvg_core::config::Config;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// The mpv surface as its own view: each new frame repaints only the video
pub struct VideoView {
    pub video: mpv::Video,
}

impl VideoView {
    pub fn new(app: WeakEntity<AppView>, config: &Config, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut video = mpv::Video::default();
        video.start(config, window, cx, |v: &mut Self| &mut v.video, move |_, window, cx| {
            // mpv events belong to the app (file loaded, tracks, sizes, errors)
            let app = app.clone();
            window.defer(cx, move |window, cx| {
                let _ = app.update(cx, |app, cx| app.on_mpv_events(window, cx));
            });
        });
        Self { video }
    }
}

impl Render for VideoView {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let black = !self.video.see_through();
        div().absolute().inset_0().when(black, |d| d.bg(rgb(0x000000))).child(self.video.element())
    }
}

/// Frames that came too late, see `check_smoothness`
#[derive(Default)]
pub struct Smoothness {
    /// Start of the period: when, late frames so far, position in the video
    since: Option<(Instant, i64, f64)>,
    /// Bad periods in a row
    bad: u32,
    fast: bool,
}

/// Volume / mute OSD stays this long (Linux: 1 s)
pub const VOLUME_OSD: Duration = Duration::from_millis(1000);
/// mpv still reports the old time-pos right after a seek: the knob stays where it was put
const SEEK_HOLD: Duration = Duration::from_millis(500);
/// Thumbnails while dragging: at most one per max(150 ms, 2 × the last one's time)
const THUMB_DRAG_INTERVAL: Duration = Duration::from_millis(150);
pub const THUMB_WIDTH: i32 = 256;

// ── Seek bar thumbnails ──────────────────────────────────────────────────────

/// Hover preview over the seek bar: a second, invisible mpv (see `mpv/thumbnailer.rs`)
#[derive(Default)]
pub struct Thumbs {
    thumbnailer: Option<Thumbnailer>,
    /// Latest thumbnail
    pub image: Option<Arc<RenderImage>>,
    /// Time of the last request (a new one only after the pointer moved ≥ 0.5 s)
    last_time: Option<f64>,
    last_request: Option<Instant>,
    took: Duration,
    /// Dragging: the position that waits for the throttle interval to end
    deferred: Option<f64>,
}

impl Thumbs {
    pub fn start(&mut self, _config: &Config, window: &mut Window, cx: &mut Context<AppView>) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Thumb>();
        self.thumbnailer = Thumbnailer::new(move |thumb| tx.unbounded_send(thumb).is_ok());
        if self.thumbnailer.is_none() {
            app_log!("[thumbs] thumbnailer not available");
            return;
        }
        cx.spawn_in(window, async move |this, cx| {
            use futures::StreamExt as _;
            while let Some(thumb) = rx.next().await {
                let ok = this.update_in(cx, |this, window, cx| this.on_thumbnail(thumb, window, cx));
                if ok.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub fn set_file(&mut self, path: Option<String>) {
        self.last_time = None;
        if let Some(t) = &self.thumbnailer {
            t.set_file(path);
        }
    }

    /// Forget the shown thumbnail (pointer left the bar)
    pub fn reset(&mut self) {
        self.last_time = None;
    }
}

// ── AppView: playback ────────────────────────────────────────────────────────

impl AppView {
    /// Every way of opening a file ends here (Open, bookmarks, DLNA, Recent, drag and drop,
    /// command line / second launch, "Play next in folder"). Everything that depends on the
    /// opened file reacts to mpv events (`on_mpv_events`).
    pub fn start_playback(&mut self, source: String, title: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(player) = self.player.clone() else {
            let why = self.video_error.clone().unwrap_or_else(|| "mpv is not available".into());
            self.toast_error(format!("Cannot play video: {why}"), window, cx);
            return;
        };
        app_log!("[play] {}{}", source, title.as_deref().map(|t| format!(" ({t})")).unwrap_or_default());
        if let Err(e) = player.load_file(&source, title.as_deref()) {
            self.toast_error(format!("Cannot open \u{201c}{}\u{201d}: {}", display_name(&source, title.as_deref()), e), window, cx);
            return;
        }
        self.load_generation += 1;
        self.has_video = true;
        self.video.update(cx, |v, _| v.video.hidden = false);
        self.resize_pending = true;
        self.size_check_pending = false;
        self.applied_size = None;
        self.eof_handled = false;
        self.smoothness.since = None;
        self.position = 0.;
        self.duration = 0.;
        self.paused = false;
        self.seek_drag = None;
        self.seek_hold_until = None;
        self.chapters.clear();
        self.title = title.clone().unwrap_or_else(|| file_stem(&source)).into();
        // Recent: local files only (DLNA URLs depend on the server)
        if !is_url(&source) {
            self.config.add_recent_file(source.clone());
            self.save_config();
        }
        self.source = Some((source, title));
        self.show_controls(cx);
        cx.notify();
    }

    /// External subtitle (Load in the subtitle popover, drag and drop, "Open with")
    pub fn add_subtitle(&mut self, path: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.player.clone() else { return };
        if !self.has_video {
            return;
        }
        match p.add_subtitle_file(&path) {
            Ok(()) => app_log!("[play] subtitle {path}"),
            Err(e) => self.toast_error(format!("Cannot load subtitle: {e}"), window, cx),
        }
    }

    /// Files dropped on the window: a subtitle while a video plays, otherwise the first video
    pub fn on_drop(&mut self, paths: &ExternalPaths, window: &mut Window, cx: &mut Context<Self>) {
        let paths = paths.paths();
        if let Some(sub) = paths.iter().find(|p| mpvg_core::media::is_subtitle_file(p)) {
            if self.has_video {
                self.add_subtitle(sub.to_string_lossy().to_string(), window, cx);
                return;
            }
        }
        let video = paths
            .iter()
            .find(|p| mpvg_core::media::is_video_file(p))
            .or_else(|| paths.iter().find(|p| !mpvg_core::media::is_subtitle_file(p)));
        if let Some(path) = video {
            self.start_playback(path.to_string_lossy().to_string(), None, window, cx);
        }
    }

    /// mpv events: see "Playback Pipeline" in the GTK version
    pub fn on_mpv_events(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.player.clone() else { return };
        let events = p.drain_events();
        let o = p.observed();
        let mut changed = o.paused != self.paused || (o.duration - self.duration).abs() > 0.01;
        if o.vo_configured != self.vo_configured {
            self.vo_configured = o.vo_configured;
            changed = true;
            self.video.update(cx, |_, cx| cx.notify());
        }
        if self.has_video {
            self.paused = o.paused;
            self.duration = o.duration;
        }
        for event in events {
            changed = true;
            match event {
                MpvEvent::StartFile => self.started_generation += 1,
                MpvEvent::FileLoaded => {
                    self.loaded_generation = self.started_generation;
                    if self.resize_pending && self.loaded_generation == self.load_generation {
                        // dwidth/dheight still belong to the previous file here: the
                        // container's size of this one, verified at the first PlaybackRestart
                        self.size_check_pending = true;
                        if let Some((w, h)) = p.demux_display_size() {
                            self.resize_pending = false;
                            self.applied_size = Some((w, h));
                            app_log!("[play] display size from container: {w}x{h}");
                            self.resize_window_to_video(w, h, window, cx);
                        }
                    }
                    if let Some(title) = p.title() {
                        self.title = title.into();
                    }
                    let path = p.get_property_str("path");
                    app_log!(
                        "[play] loaded {:?} (hwdec {:?})",
                        path,
                        p.get_property_str("hwdec-current")
                    );
                    self.thumbs.set_file(path);
                    self.chapters = p.chapters();
                }
                MpvEvent::TracksChanged => self.refresh_tracks(),
                MpvEvent::ChaptersChanged => self.chapters = p.chapters(),
                MpvEvent::PlaybackRestart => {
                    // First start of this file: dwidth/dheight are the new file's now. Resize
                    // when the container had no size, or correct it (aspect differs > 1 %)
                    if self.size_check_pending && self.loaded_generation == self.load_generation {
                        self.size_check_pending = false;
                        if let Some((w, h)) = p.display_size() {
                            let differs = match self.applied_size {
                                Some((aw, ah)) => ((w as f64 / h as f64) / (aw as f64 / ah as f64) - 1.).abs() > 0.01,
                                None => true,
                            };
                            if self.resize_pending || differs {
                                self.resize_pending = false;
                                self.applied_size = Some((w, h));
                                app_log!("[play] display size from mpv: {w}x{h}");
                                self.resize_window_to_video(w, h, window, cx);
                            }
                        }
                    }
                }
                MpvEvent::EndFile { reason: EndFileReason::Error, error } => {
                    // An error of a file the user already replaced with another one
                    if self.started_generation != self.load_generation {
                        app_log!("[play] ignoring error of a replaced file: {error:?}");
                        continue;
                    }
                    let message = error.unwrap_or_else(|| "unknown error".into());
                    let name = self
                        .source
                        .as_ref()
                        .map(|(s, t)| display_name(s, t.as_deref()))
                        .unwrap_or_else(|| "file".into());
                    self.reset_ui_to_idle(window, cx);
                    self.toast_error(format!("Cannot play \u{201c}{name}\u{201d}: {message}"), window, cx);
                }
                MpvEvent::EndFile { .. } => {}
            }
        }
        if changed {
            cx.notify();
        }
    }

    pub fn refresh_tracks(&mut self) {
        let Some(p) = self.player.clone() else { return };
        if self.has_video {
            self.audio_tracks = p.audio_tracks();
            self.sub_tracks = p.subtitle_tracks();
        } else {
            self.audio_tracks.clear();
            self.sub_tracks.clear();
        }
    }

    /// Stop / error: title, seek bar, chapter marks, track menus back to "nothing loaded"
    pub fn reset_ui_to_idle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.has_video = false;
        self.source = None;
        self.title = "MPVg".into();
        self.position = 0.;
        self.duration = 0.;
        self.paused = true;
        self.audio_tracks.clear();
        self.sub_tracks.clear();
        self.chapters.clear();
        self.seek_drag = None;
        self.seek_hover = None;
        self.resize_pending = false;
        self.size_check_pending = false;
        self.thumbs.set_file(None);
        self.set_keep_awake(false);
        self.video.update(cx, |v, cx| {
            v.video.clear(window);
            v.video.hidden = true;
            cx.notify();
        });
        cx.notify();
    }

    // ── Window size ──────────────────────────────────────────────────────────

    /// Video scaled to fill `window_scale` % of the monitor (up and down, aspect kept).
    /// Not when fullscreen / maximized or when auto-resize is off.
    fn resize_window_to_video(&mut self, width: i64, height: i64, window: &mut Window, cx: &mut Context<Self>) {
        if !self.config.auto_resize_window || width <= 0 || height <= 0 {
            return;
        }
        if window.is_fullscreen() || window.is_maximized() {
            app_log!("[play] resize skipped (fullscreen/maximized): video {width}x{height}");
            return;
        }
        let Some(display) = window.display(cx) else { return };
        let monitor = display.bounds().size;
        let scale = self.config.window_scale as f32 / 100.;
        let (max_w, max_h) = (f32::from(monitor.width) * scale, f32::from(monitor.height) * scale);
        let k = (max_w / width as f32).min(max_h / height as f32);
        let target = size(px((width as f32 * k).round()), px((height as f32 * k).round()));
        app_log!(
            "[play] window {}% of monitor {}x{}: video {width}x{height} -> {}x{}",
            self.config.window_scale,
            f32::from(monitor.width),
            f32::from(monitor.height),
            f32::from(target.width),
            f32::from(target.height)
        );
        win32::resize_centered(window, target, display.visible_bounds());
    }
}

// ── Tick, controls ───────────────────────────────────────────────────────────

impl AppView {
    /// 250 ms (Linux UI timer): position, EOF, auto-hide, volume OSD, keep-awake
    pub fn start_tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            loop {
                if this.update_in(cx, |this, window, cx| this.tick(window, cx)).is_err() {
                    break;
                }
                cx.background_executor().timer(Duration::from_millis(250)).await;
            }
        })
        .detach();
    }

    fn tick(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut changed = false;
        if let (Some(p), true) = (self.player.clone(), self.has_video) {
            let o = p.observed();
            // While dragging (and shortly after a seek) the knob is authoritative
            let knob_owned = self.seek_drag.is_some() || self.seek_hold_until.is_some_and(|t| Instant::now() < t);
            if !knob_owned && (o.time_pos - self.position).abs() > 0.001 {
                self.position = o.time_pos;
                changed = true;
            }
            if o.paused != self.paused || (o.duration - self.duration).abs() > 0.01 {
                self.paused = o.paused;
                self.duration = o.duration;
                changed = true;
            }
            self.set_keep_awake(!o.paused);
            self.check_smoothness(&p, o.time_pos, o.paused || o.eof_reached || knob_owned);
            if o.eof_reached {
                if !self.eof_handled {
                    self.eof_handled = true;
                    self.on_end_of_file(&p, window, cx);
                    changed = true;
                }
            } else {
                self.eof_handled = false;
            }
        } else {
            self.set_keep_awake(false);
        }
        if self.volume_osd.is_some_and(|t| t.elapsed() >= crate::playback::VOLUME_OSD) {
            self.volume_osd = None;
            changed = true;
        }
        if self.auto_hide_check(window) {
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    /// A computer too weak for the chosen scaling: when at least one frame in ten comes too
    /// late for a few seconds, mpv's `fast` profile takes over until the app is closed.
    /// Without sound mpv drops nothing and plays slower instead, so the time counts too.
    fn check_smoothness(&mut self, p: &mpv::Player, position: f64, idle: bool) {
        const PERIOD: Duration = Duration::from_secs(2);
        let network = self.source.as_ref().is_some_and(|(s, _)| is_url(s));
        let s = &mut self.smoothness;
        if idle {
            s.since = None;
            s.bad = 0;
            return;
        }
        let Some((since, before, from)) = s.since else {
            s.since = Some((Instant::now(), p.dropped_frames(), position));
            return;
        };
        let elapsed = since.elapsed().as_secs_f64();
        if elapsed < PERIOD.as_secs_f64() {
            return;
        }
        let dropped = p.dropped_frames();
        s.since = Some((Instant::now(), dropped, position));
        let fps = p.get_property_f64("container-fps").unwrap_or(24.).clamp(10., 120.);
        let late = (dropped - before).max(0) as f64 / (fps * elapsed);
        // Not after a jump back, nor for a network video: that one can be waiting for data
        let played = (position - from) / (elapsed * p.get_property_f64("speed").unwrap_or(1.).max(0.01));
        let slow = if network || played < 0. { 0. } else { (1. - played).max(0.) };
        if late < 0.1 && slow < 0.2 {
            s.bad = 0;
            return;
        }
        s.bad += 1;
        app_log!(
            "[play] {:.0}% of frames too late, {:.0}% slower than it should be ({} · {:?})",
            late * 100.,
            slow * 100.,
            p.get_property_str("current-vo").unwrap_or_default(),
            p.get_property_str("hwdec-current")
        );
        // The first period also has the start of the file
        if s.bad >= 2 && !s.fast {
            s.fast = true;
            app_log!("[play] switching to mpv's fast profile");
            p.use_fast_profile();
        }
    }

    /// "When video ends": stop (back to the start, no resume), repeat (mpv loops by
    /// itself, no EOF), or the next video in the folder
    fn on_end_of_file(&mut self, p: &mpv::Player, window: &mut Window, cx: &mut Context<Self>) {
        match self.config.repeat_mode.as_str() {
            "stop" => {
                p.delete_watch_later_config();
                p.seek_to(0., true);
            }
            "continuous" => {
                p.delete_watch_later_config();
                let next = self
                    .source
                    .as_ref()
                    .filter(|(s, _)| !is_url(s))
                    .and_then(|(s, _)| mpvg_core::media::find_next_video_in_folder(std::path::Path::new(s)));
                // No re-saving of the end position while loadfile replaces the file
                p.set_save_position_on_quit(false);
                match next {
                    Some(next) => {
                        app_log!("[play] continuous: next {next}");
                        self.start_playback(next, None, window, cx);
                    }
                    None => p.seek_to(0., true),
                }
                p.set_save_position_on_quit(self.config.save_position_on_quit);
            }
            _ => {}
        }
    }

    /// Screen saver / sleep blocked while a video plays (Linux: GtkApplication inhibit)
    pub fn set_keep_awake(&mut self, on: bool) {
        if self.keep_awake != on {
            self.keep_awake = on;
            win32::keep_awake(on);
        }
    }

    pub fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        if !self.has_video {
            return;
        }
        if let Some(p) = &self.player {
            self.paused = !self.paused;
            p.set_paused(self.paused);
        }
        cx.notify();
    }

    pub fn stop(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.has_video {
            return;
        }
        if let Some(p) = &self.player {
            p.stop();
        }
        self.reset_ui_to_idle(window, cx);
    }

    pub fn seek_relative(&mut self, delta: f64, cx: &mut Context<Self>) {
        if !self.has_video {
            return;
        }
        if let Some(p) = &self.player {
            p.seek_relative(delta);
        }
        self.show_controls(cx);
    }

    /// Absolute seek: keyframes while dragging, exact on release
    pub fn seek_to(&mut self, time: f64, exact: bool, cx: &mut Context<Self>) {
        if !self.has_video {
            return;
        }
        let time = if self.duration > 0. { time.clamp(0., self.duration) } else { time.max(0.) };
        if !exact && self.last_drag_seek == Some(time) {
            return;
        }
        self.last_drag_seek = if exact { None } else { Some(time) };
        if let Some(p) = &self.player {
            p.seek_to(time, exact);
        }
        self.position = time;
        self.seek_hold_until = Some(Instant::now() + SEEK_HOLD);
        cx.notify();
    }

    pub fn chapter_step(&mut self, delta: i32, cx: &mut Context<Self>) {
        if !self.has_video {
            return;
        }
        if let Some(p) = &self.player {
            p.chapter_step(delta);
        }
        self.show_controls(cx);
    }

    /// Volume 0–100 (slider, wheel, +/-). Any volume above 0 ends mute.
    pub fn set_volume(&mut self, volume: f64, cx: &mut Context<Self>) {
        self.volume = volume.clamp(0., 100.).round();
        self.muted = self.volume == 0.;
        if let Some(p) = &self.player {
            p.set_volume(self.volume);
        }
        self.volume_osd = Some(Instant::now());
        cx.notify();
    }

    pub fn change_volume(&mut self, delta: f64, cx: &mut Context<Self>) {
        self.set_volume(self.volume + delta, cx);
    }

    /// M, right click on the volume button, mute button in the popover
    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if self.muted {
            let v = if self.previous_volume > 0. { self.previous_volume } else { 50. };
            self.set_volume(v, cx);
        } else {
            self.previous_volume = self.volume;
            self.set_volume(0., cx);
        }
    }

    pub fn toggle_stats(&mut self, cx: &mut Context<Self>) {
        if !self.has_video {
            return;
        }
        if let Some(p) = &self.player {
            p.toggle_stats();
        }
        cx.notify();
    }

    pub fn select_audio_track(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(p) = &self.player {
            p.set_audio_track(id);
        }
        for t in &mut self.audio_tracks {
            t.selected = t.id == id;
        }
        cx.notify();
    }

    /// 0 = Disabled
    pub fn select_subtitle_track(&mut self, id: i64, cx: &mut Context<Self>) {
        if let Some(p) = &self.player {
            p.set_subtitle_track(id);
        }
        for t in &mut self.sub_tracks {
            t.selected = t.id == id;
        }
        cx.notify();
    }

    // ── Auto-hide ────────────────────────────────────────────────────────────

    /// Real mouse movement (≥ 1 px): controls and cursor back
    pub fn on_mouse_activity(&mut self, position: Point<Pixels>, cx: &mut Context<Self>) {
        let moved = self.last_mouse_pos.is_none_or(|last| {
            let d = position - last;
            f32::from(d.x).powi(2) + f32::from(d.y).powi(2) >= 1.
        });
        self.last_mouse_pos = Some(position);
        if moved {
            self.show_controls(cx);
        }
    }

    pub fn show_controls(&mut self, cx: &mut Context<Self>) {
        self.last_activity = Instant::now();
        self.cursor_hidden = false;
        if !self.controls_visible {
            self.controls_visible = true;
            cx.notify();
        }
    }

    /// Hide controls and cursor after `ui_auto_hide_delay` without movement — not while
    /// the pointer is on a bar, a popover is open or nothing plays. Returns true on change.
    fn auto_hide_check(&mut self, window: &mut Window) -> bool {
        let delay = Duration::from_secs_f64(self.config.ui_auto_hide_delay.clamp(0.5, 9.));
        let hold = !self.has_video
            || self.settings.is_some()
            || self.popover.is_some()
            || self.over_header
            || self.over_controls
            || self.seek_drag.is_some()
            || self.volume_drag;
        if hold || self.last_activity.elapsed() < delay {
            return false;
        }
        let mut changed = false;
        if self.controls_visible {
            self.controls_visible = false;
            self.seek_hover = None;
            changed = true;
        }
        if !self.cursor_hidden {
            self.cursor_hidden = true;
            win32::hide_cursor(window);
        }
        changed
    }

    // ── Closing ──────────────────────────────────────────────────────────────

    /// Window closes / Quit: playback position (watch-later) and keep-awake
    pub fn on_window_closing(&mut self) {
        if let (Some(p), true) = (&self.player, self.has_video) {
            if self.config.save_position_on_quit {
                p.write_watch_later_config();
            }
        }
        self.set_keep_awake(false);
    }

    // ── Thumbnails ───────────────────────────────────────────────────────────

    /// Pointer over the seek bar at `time`: ask for a thumbnail when it moved ≥ 0.5 s.
    /// Dragging: throttled, software decoding (the main video needs the GPU decoder).
    pub fn request_thumbnail(&mut self, time: f64, cx: &mut Context<Self>) {
        if self.thumbs.last_time.is_some_and(|t| (t - time).abs() < 0.5) {
            return;
        }
        self.thumbs.last_time = Some(time);
        let dragging = self.seek_drag.is_some();
        let interval = THUMB_DRAG_INTERVAL.max(self.thumbs.took * 2);
        let since = self.thumbs.last_request.map(|t| t.elapsed()).unwrap_or(Duration::MAX);
        if !dragging || since >= interval {
            self.thumbs.deferred = None;
            self.send_thumbnail_request(time);
        } else if self.thumbs.deferred.replace(time).is_none() {
            // The latest position goes out when the interval ends
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(interval - since).await;
                let _ = this.update(cx, |this, _| {
                    if let Some(t) = this.thumbs.deferred.take() {
                        this.send_thumbnail_request(t);
                    }
                });
            })
            .detach();
        }
    }

    fn send_thumbnail_request(&mut self, time: f64) {
        let hw = self.seek_drag.is_none();
        self.thumbs.last_request = Some(Instant::now());
        if let Some(t) = &mut self.thumbs.thumbnailer {
            t.request(time, THUMB_WIDTH, hw);
        }
    }

    fn on_thumbnail(&mut self, thumb: Thumb, window: &mut Window, cx: &mut Context<Self>) {
        self.thumbs.took = thumb.took;
        if std::env::var_os("MPVG_DEBUG_HOVER").is_some() {
            app_log!("[thumbs] id={} {}x{} in {:?}", thumb.id, thumb.width, thumb.height, thumb.took);
        }
        let Some(buffer) = image::RgbaImage::from_raw(thumb.width, thumb.height, thumb.bgra) else { return };
        let frames: smallvec::SmallVec<[image::Frame; 1]> = smallvec::SmallVec::from_elem(image::Frame::new(buffer), 1);
        if let Some(old) = self.thumbs.image.replace(Arc::new(RenderImage::new(frames))) {
            let _ = window.drop_image(old);
        }
        if self.seek_hover.is_some() {
            cx.notify();
        }
    }
}

// ── Helpers ──────────────────────────────────────────────────────────────────

pub fn is_url(source: &str) -> bool {
    source.contains("://")
}

fn file_stem(source: &str) -> String {
    let name = mpvg_core::tracks::file_name_of(source.trim_end_matches(['/', '\\']));
    std::path::Path::new(name).file_stem().and_then(|s| s.to_str()).unwrap_or(name).to_string()
}

/// Name in messages: DLNA title, else the file name from the path / URL
fn display_name(source: &str, title: Option<&str>) -> String {
    title
        .map(str::to_string)
        .unwrap_or_else(|| mpvg_core::tracks::file_name_of(source.trim_end_matches(['/', '\\'])).to_string())
}
