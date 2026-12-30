//! MPVg for Windows: GPUI Kit UI over mpvg-core (settings, recent files, DLNA — the same
//! logic as the GTK version), video through libmpv (render API on a thread of its own,
//! see `mpv/`).
//!
//! The layout follows the Linux version: the video fills the window, the header bar
//! (Open, DLNA, Recent | title | fullscreen, stats, menu, window buttons) and the
//! controls bar (transport, seek bar, audio / subtitles / volume) float over it and hide
//! after a few seconds without mouse movement. Every menu is an MPVg popover
//! (`popover.rs`): one open at a time, so there are no hand-written "close the others"
//! lists like in the GTK version.
//!
//! `AppView` holds the state; its `impl` is split by area into the modules below.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod assets;
mod browse;
mod dlna_ui;
#[allow(dead_code)]
mod fluent;
mod log;
mod menus;
mod mpv;
mod osd;
mod playback;
mod popover;
mod settings;
#[allow(dead_code)]
mod settings_ui;
mod shortcuts;
mod single_instance;
mod win32;
mod widgets;

use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mpvg_core::config::Config;
use mpvg_core::tracks::{Chapter, Track};
use popover::Pop;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Instant;

actions!(
    mpvg,
    [
        OpenFile,
        Settings,
        ShowShortcuts,
        About,
        Quit,
        PlayPause,
        Stop,
        SeekBack,
        SeekFwd,
        SeekBackLong,
        SeekFwdLong,
        NextChapter,
        PrevChapter,
        VolumeUp,
        VolumeDown,
        ToggleMute,
        ToggleFullscreen,
        ToggleStats,
        Escape,
    ]
);

/// Key context of the player shortcuts (inputs have their own, so typing is not caught)
pub const PLAYER_CONTEXT: &str = "Player";

/// Window before the first video (Linux: 1280×720 when started without a file)
const DEFAULT_WINDOW: (f32, f32) = (1280., 720.);
/// Title bar of Settings
const HEADER_HEIGHT: f32 = 47.;
const MIN_WINDOW: (f32, f32) = (640., 360.);

pub struct AppView {
    // ── Video ──
    pub video: Entity<playback::VideoView>,
    pub player: Option<Rc<mpv::Player>>,
    pub video_error: Option<String>,
    pub config: Config,
    pub has_video: bool,
    /// What is playing: local path or URL, and the DLNA title
    pub source: Option<(String, Option<String>)>,
    pub title: SharedString,
    pub position: f64,
    pub duration: f64,
    pub paused: bool,
    pub audio_tracks: Vec<Track>,
    pub sub_tracks: Vec<Track>,
    pub chapters: Vec<Chapter>,
    pub volume: f64,
    pub muted: bool,
    /// Volume to restore on unmute
    pub previous_volume: f64,
    pub volume_osd: Option<Instant>,

    // ── Playback pipeline (see "Playback Pipeline" in the GTK version) ──
    /// Incremented per successful loadfile / per mpv StartFile: an error is shown only
    /// when it belongs to the latest load
    pub load_generation: u64,
    pub started_generation: u64,
    pub loaded_generation: u64,
    /// The window should follow the size of the file being loaded
    pub resize_pending: bool,
    /// Check the size again at the first PlaybackRestart (decoder vs container)
    pub size_check_pending: bool,
    pub applied_size: Option<(i64, i64)>,
    pub eof_handled: bool,
    pub keep_awake: bool,
    pub vo_configured: bool,
    pub smoothness: playback::Smoothness,

    // ── Seek bar ──
    /// Knob being dragged: position shown instead of mpv's
    pub seek_drag: Option<f64>,
    /// Pointer over the seek bar: (x in the bar, time)
    pub seek_hover: Option<(Pixels, f64)>,
    /// mpv still reports the old time-pos right after a seek: show the knob value
    pub seek_hold_until: Option<Instant>,
    pub last_drag_seek: Option<f64>,
    /// Seek bar / volume slider bounds from the last frame (pointer → value)
    pub seek_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub volume_bounds: Rc<Cell<Option<Bounds<Pixels>>>>,
    pub volume_drag: bool,

    // ── OSD ──
    pub controls_visible: bool,
    pub last_activity: Instant,
    pub last_mouse_pos: Option<Point<Pixels>>,
    pub over_header: bool,
    pub over_controls: bool,
    pub cursor_hidden: bool,
    /// Left button went down on the video (not on a bar): dragging moves the window
    pub drag_start: Option<Point<Pixels>>,
    /// Windows: the press on the header bar is left to the system (caption → window move),
    /// so it reaches the root handler too — which must then ignore it
    pub header_press: bool,
    pub popover: Option<Pop>,
    /// Settings over the whole window (settings.rs)
    pub settings: Option<Entity<settings::SettingsView>>,
    /// Buttons that open popovers: their bounds from the last frame
    pub anchors: Rc<RefCell<HashMap<Pop, Bounds<Pixels>>>>,
    pub browse: browse::BrowseState,
    pub dlna: dlna_ui::DlnaState,
    pub thumbs: playback::Thumbs,

    pub focus: FocusHandle,
    /// A popover with a search field closed: keys go back to the player
    pub refocus: bool,
    _subscriptions: Vec<Subscription>,
}

impl AppView {
    fn new(
        messages: Option<futures::channel::mpsc::UnboundedReceiver<String>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let config = Config::load();
        let this_weak = cx.entity().downgrade();
        let video = cx.new(|cx| playback::VideoView::new(this_weak.clone(), &config, window, cx));
        let (player, video_error) = {
            let v = video.read(cx);
            (v.video.player.clone(), v.video.error.clone())
        };
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let browse = browse::BrowseState::new(window, cx);
        let dlna = dlna_ui::DlnaState::new(window, cx);
        let mut subscriptions = Vec::new();
        browse.subscribe(&mut subscriptions, window, cx);
        dlna.subscribe(&mut subscriptions, window, cx);

        let mut this = Self {
            video,
            player,
            video_error,
            config,
            has_video: false,
            source: None,
            title: "MPVg".into(),
            position: 0.,
            duration: 0.,
            paused: true,
            audio_tracks: Vec::new(),
            sub_tracks: Vec::new(),
            chapters: Vec::new(),
            volume: 100.,
            muted: false,
            previous_volume: 100.,
            volume_osd: None,
            load_generation: 0,
            started_generation: 0,
            loaded_generation: 0,
            resize_pending: false,
            size_check_pending: false,
            applied_size: None,
            eof_handled: false,
            keep_awake: false,
            vo_configured: false,
            smoothness: Default::default(),
            seek_drag: None,
            seek_hover: None,
            seek_hold_until: None,
            last_drag_seek: None,
            seek_bounds: Default::default(),
            volume_bounds: Default::default(),
            volume_drag: false,
            controls_visible: true,
            last_activity: Instant::now(),
            last_mouse_pos: None,
            over_header: false,
            over_controls: false,
            cursor_hidden: false,
            drag_start: None,
            header_press: false,
            popover: None,
            settings: None,
            anchors: Default::default(),
            browse,
            dlna,
            thumbs: Default::default(),
            focus,
            refocus: false,
            _subscriptions: subscriptions,
        };
        this.thumbs.start(&this.config, window, cx);
        this.start_tick(window, cx);
        if mpv::native_window() {
            // The kit's root paints the theme background over the whole window; the black of
            // this view does that instead, and only where no video shows through
            window.defer(cx, |window, cx| {
                gpui_kit::base::Root::update(window, cx, |root, _, cx| {
                    root.style().background = Some(gpui_kit::transparent_black().into());
                    cx.notify();
                })
            });
        }
        // Window closes: playback position (watch-later)
        window.on_window_should_close(cx, move |_, cx| {
            let _ = this_weak.update(cx, |this, _| this.on_window_closing());
            true
        });

        // mpvg.exe <video | URL> ("Open with"); MPVG_VIDEO for development
        let arg = std::env::args().nth(1).or_else(|| std::env::var("MPVG_VIDEO").ok());
        if let Some(arg) = arg {
            this.open_argument(arg, window, cx);
        }
        // MPVG_PREFS=<page> for development
        if let Ok(page) = std::env::var("MPVG_PREFS") {
            let app = cx.weak_entity();
            window.defer(cx, move |window, cx| {
                let _ = app.update(cx, |app, cx| app.open_settings_page(&page, window, cx));
            });
        }
        // Later launches (single instance): window to the front, play their file
        if let Some(mut messages) = messages {
            cx.spawn_in(window, async move |this, cx| {
                use futures::StreamExt as _;
                while let Some(message) = messages.next().await {
                    let ok = this.update_in(cx, |this, window, cx| {
                        window.activate_window();
                        if !message.is_empty() {
                            this.open_argument(message, window, cx);
                        }
                    });
                    if ok.is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        this
    }

    /// File from the command line / Explorer / a second launch: video, subtitle or URL
    pub fn open_argument(&mut self, arg: String, window: &mut Window, cx: &mut Context<Self>) {
        self.close_settings(window, cx);
        let path = std::path::Path::new(&arg);
        if mpvg_core::media::is_subtitle_file(path) && self.has_video {
            self.add_subtitle(arg, window, cx);
        } else {
            self.start_playback(arg, None, window, cx);
        }
    }

    // ── Notifications ──────────────────────────────────────────────────────

    /// Linux: AdwToast
    pub fn toast(&self, text: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        let text: SharedString = text.into();
        app_log!("[toast] {}", text);
        crate::widgets::notify(Notification::info(text), false, window, cx);
    }

    pub fn toast_error(&self, text: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        let text: SharedString = text.into();
        app_log!("[toast] {}", text);
        crate::widgets::notify(Notification::error(text), true, window, cx);
    }

    /// Settings changed in the app (time mode, volume …): save right away
    pub fn save_config(&self) {
        if let Err(e) = self.config.save() {
            app_log!("Cannot save settings: {e}");
        }
    }

    // ── File dialog ────────────────────────────────────────────────────────

    pub fn pick_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popover(cx);
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Open Video")
            .add_filter("Video files", mpvg_core::media::VIDEO_EXTENSIONS)
            .add_filter("All files", &["*"]);
        let dir = self
            .source
            .as_ref()
            .map(|(s, _)| std::path::PathBuf::from(s))
            .and_then(|p| p.parent().filter(|d| d.is_dir()).map(|d| d.to_path_buf()));
        let dialog = match dir {
            Some(dir) => dialog.set_directory(dir),
            None => dialog,
        };
        cx.spawn_in(window, async move |this, cx| {
            if let Some(file) = dialog.pick_file().await {
                let path = file.path().to_string_lossy().to_string();
                let _ = this.update_in(cx, |this, window, cx| this.start_playback(path, None, window, cx));
            }
        })
        .detach();
    }

    pub fn pick_subtitle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dialog = rfd::AsyncFileDialog::new()
            .set_title("Select Subtitle File")
            .add_filter("Subtitle files", mpvg_core::media::SUBTITLE_EXTENSIONS)
            .add_filter("All files", &["*"]);
        let dir = self
            .source
            .as_ref()
            .map(|(s, _)| std::path::PathBuf::from(s))
            .and_then(|p| p.parent().filter(|d| d.is_dir()).map(|d| d.to_path_buf()));
        let dialog = match dir {
            Some(dir) => dialog.set_directory(dir),
            None => dialog,
        };
        cx.spawn_in(window, async move |this, cx| {
            if let Some(file) = dialog.pick_file().await {
                let path = file.path().to_string_lossy().to_string();
                let _ = this.update_in(cx, |this, window, cx| this.add_subtitle(path, window, cx));
            }
        })
        .detach();
    }

    pub fn toggle_fullscreen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.toggle_fullscreen();
        self.show_controls(cx);
    }

    /// Esc: close the popover first, then leave fullscreen
    fn escape(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.popover.is_some() {
            self.close_popover(cx);
        } else if window.is_fullscreen() {
            window.toggle_fullscreen();
        }
    }
}

impl Render for AppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.refocus) && !window.has_active_dialog(cx) {
            self.focus.focus(window, cx);
        }
        let root = div()
            .id("root")
            .size_full()
            .relative()
            .overflow_hidden()
            .font_family(fluent::ui_font())
            .on_action(cx.listener(|this, _: &Settings, window, cx| this.open_settings(None, window, cx)))
            .on_action(cx.listener(|this, _: &ShowShortcuts, window, cx| this.open_settings(Some(settings::Page::Shortcuts), window, cx)))
            .on_action(cx.listener(|this, _: &About, window, cx| this.open_settings(Some(settings::Page::About), window, cx)))
            .on_action(cx.listener(|this, _: &Quit, _, cx| {
                this.on_window_closing();
                cx.quit()
            }));
        match self.settings.clone() {
            Some(settings) => {
                let f = fluent::fluent(cx).clone();
                root.bg(f.chrome_solid).text_color(f.text1).track_focus(&self.focus).child(settings_ui::window_page(
                    settings.into(),
                    HEADER_HEIGHT,
                    cx,
                    Self::leave_settings,
                    Self::close_settings,
                ))
            }
            None => self.render_player(root, window, cx),
        }
    }
}

impl AppView {
    /// The video with everything over it
    fn render_player(&mut self, root: Stateful<Div>, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let draggable = self.config.video_area_draggable;
        // The video is in a window under this one: nothing may cover it
        let see_through = self.video.read(cx).video.see_through();
        // The player (video and bars) has the key context with the playback keys; the
        // popovers sit outside it, so typing in their search fields is not caught
        let player = div()
            .id("player")
            .size_full()
            .relative()
            .track_focus(&self.focus)
            .key_context(PLAYER_CONTEXT)
            .child(self.video.clone())
            .when(!self.has_video, |d| d.child(self.render_status_page()))
            .when_some(self.render_volume_osd(), |d, osd| d.child(osd))
            .when(self.controls_visible, |d| {
                d.child(self.render_header(window, cx)).child(self.render_controls(window, cx))
            });
        root.when(!see_through, |d| d.bg(rgb(0x000000)))
            .text_color(rgb(0xffffff))
            .on_action(cx.listener(|this, _: &OpenFile, window, cx| this.pick_video(window, cx)))
            .on_action(cx.listener(|this, _: &PlayPause, _, cx| this.toggle_playback(cx)))
            .on_action(cx.listener(|this, _: &Stop, window, cx| this.stop(window, cx)))
            .on_action(cx.listener(|this, _: &SeekBack, _, cx| this.seek_relative(-5., cx)))
            .on_action(cx.listener(|this, _: &SeekFwd, _, cx| this.seek_relative(5., cx)))
            .on_action(cx.listener(|this, _: &SeekBackLong, _, cx| this.seek_relative(-60., cx)))
            .on_action(cx.listener(|this, _: &SeekFwdLong, _, cx| this.seek_relative(60., cx)))
            .on_action(cx.listener(|this, _: &NextChapter, _, cx| this.chapter_step(1, cx)))
            .on_action(cx.listener(|this, _: &PrevChapter, _, cx| this.chapter_step(-1, cx)))
            .on_action(cx.listener(|this, _: &VolumeUp, _, cx| this.change_volume(5., cx)))
            .on_action(cx.listener(|this, _: &VolumeDown, _, cx| this.change_volume(-5., cx)))
            .on_action(cx.listener(|this, _: &ToggleMute, _, cx| this.toggle_mute(cx)))
            .on_action(cx.listener(|this, _: &ToggleFullscreen, window, cx| this.toggle_fullscreen(window, cx)))
            .on_action(cx.listener(|this, _: &ToggleStats, _, cx| this.toggle_stats(cx)))
            .on_action(cx.listener(|this, _: &Escape, window, cx| this.escape(window, cx)))
            .on_drop(cx.listener(|this, paths: &ExternalPaths, window, cx| this.on_drop(paths, window, cx)))
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, window, _| {
                let pressed = e.pressed_button == Some(MouseButton::Left);
                // Celluloid: left drag beyond 6 px on the video moves the window
                if let Some(start) = this.drag_start {
                    let d = e.position - start;
                    if !pressed {
                        this.drag_start = None;
                    } else if draggable && f32::from(d.x).powi(2) + f32::from(d.y).powi(2) > 36. {
                        this.drag_start = None;
                        win32::start_window_move(window);
                    }
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _: &MouseUpEvent, _, _| this.drag_start = None),
            )
            // Click outside every popover closes it (the popovers stop their own clicks)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.on_mouse_activity(e.position, cx);
                    if std::mem::take(&mut this.header_press) {
                        return;
                    }
                    let had_popover = this.popover.is_some();
                    this.drag_start = Some(e.position);
                    this.close_popover(cx);
                    if e.click_count == 2 && !had_popover {
                        this.toggle_fullscreen(window, cx);
                    }
                }),
            )
            // Right click: play / pause (Linux: video_right_click)
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.close_popover(cx);
                    this.toggle_playback(cx);
                }),
            )
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                if dy != 0. && this.popover.is_none() {
                    this.change_volume(if dy > 0. { 2. } else { -2. }, cx);
                }
            }))
            .child(player)
            .child(self.pointer_capture(cx))
            .when_some(self.render_seek_preview(), |d, preview| d.child(preview))
            .when_some(self.render_popover(window, cx), |d, pop| d.child(pop))
    }
}

fn main() {
    log::init();
    app_log!("MPVg {} for Windows", env!("CARGO_PKG_VERSION"));
    // Already running: send it the file and exit
    let messages = match single_instance::claim(&single_instance::message(std::env::args().nth(1))) {
        single_instance::Claim::Primary(rx) => rx,
        single_instance::Claim::Secondary => return,
    };
    let mut messages = Some(messages);

    gpui_kit::application().with_assets(assets::AppAssets).run(move |cx| {
        gpui_kit::init(cx);
        cx.set_app_identity("io.github.m110s.MPVg", "MPVg");
        cx.bind_keys([
            KeyBinding::new("ctrl-o", OpenFile, None),
            KeyBinding::new("ctrl-,", Settings, None),
            KeyBinding::new("ctrl-?", ShowShortcuts, None),
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("escape", Escape, None),
            KeyBinding::new("space", PlayPause, Some(PLAYER_CONTEXT)),
            KeyBinding::new("left", SeekBack, Some(PLAYER_CONTEXT)),
            KeyBinding::new("right", SeekFwd, Some(PLAYER_CONTEXT)),
            KeyBinding::new("shift-left", SeekBackLong, Some(PLAYER_CONTEXT)),
            KeyBinding::new("shift-right", SeekFwdLong, Some(PLAYER_CONTEXT)),
            KeyBinding::new("up", NextChapter, Some(PLAYER_CONTEXT)),
            KeyBinding::new("down", PrevChapter, Some(PLAYER_CONTEXT)),
            KeyBinding::new("+", VolumeUp, Some(PLAYER_CONTEXT)),
            KeyBinding::new("=", VolumeUp, Some(PLAYER_CONTEXT)),
            KeyBinding::new("shift-=", VolumeUp, Some(PLAYER_CONTEXT)),
            KeyBinding::new("-", VolumeDown, Some(PLAYER_CONTEXT)),
            KeyBinding::new("m", ToggleMute, Some(PLAYER_CONTEXT)),
            KeyBinding::new("f", ToggleFullscreen, Some(PLAYER_CONTEXT)),
            KeyBinding::new("f11", ToggleFullscreen, None),
            KeyBinding::new("shift-i", ToggleStats, Some(PLAYER_CONTEXT)),
        ]);
        settings_ui::bind_keys(cx);
        // Linux: ForceDark — a video player is dark; Settings and dialogs too
        fluent::apply(true, false, 14., cx);

        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(DEFAULT_WINDOW.0), px(DEFAULT_WINDOW.1)),
                cx,
            ))),
            window_min_size: Some(size(px(MIN_WINDOW.0), px(MIN_WINDOW.1))),
            // Transparent only where the video shows through (mpv's own window)
            window_background: if mpv::native_window() {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Opaque
            },
            ..gpui_kit::component::TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            // Alt+Tab and the taskbar
            window.set_window_title("MPVg");
            let messages = messages.take();
            cx.new(|cx| AppView::new(messages, window, cx))
        })
        .detach_and_log_err(cx);
    });
}
