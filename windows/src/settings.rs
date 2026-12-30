//! Settings (Ctrl+, or the main menu; Linux: AdwPreferencesDialog): a page of the window with
//! navigation and search. Every change is saved to config.json right away; mpv options go to
//! the running player too. Left out: Video Sync (the Windows renderer times frames by the
//! audio clock).

use crate::fluent::{Fluent, fluent, glyph, icon, s};
use crate::settings_ui::{
    Card, ItemList, ListChange, NavItem, Pager, Section, add_button, button, choice, stepper, switch,
};
use crate::{AppView, about, app_log, shortcuts};
use gpui_kit::component::{Disableable as _, WindowExt as _};
use gpui_kit::*;
use mpvg_core::config::Config;
use mpvg_core::dlna::{DlnaClient, DlnaServer};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Playback,
    Window,
    Controls,
    Video,
    Subtitles,
    Servers,
    Bookmarks,
    Shortcuts,
    About,
}

/// The navigation, in the order of `PAGES`
const PAGES: [Page; 9] = [
    Page::Playback,
    Page::Window,
    Page::Controls,
    Page::Video,
    Page::Subtitles,
    Page::Servers,
    Page::Bookmarks,
    Page::Shortcuts,
    Page::About,
];
const NAV: &[NavItem] = &[
    NavItem { icon: icon::PLAY, label: "Playback", separated: false },
    NavItem { icon: icon::PICTURE, label: "Window", separated: false },
    NavItem { icon: icon::EQUALIZER, label: "Controls", separated: false },
    NavItem { icon: icon::VIDEO, label: "Video", separated: false },
    NavItem { icon: icon::CLOSED_CAPTION, label: "Subtitles", separated: false },
    NavItem { icon: icon::NETWORK, label: "Media servers", separated: false },
    NavItem { icon: icon::STAR, label: "Bookmarks", separated: false },
    NavItem { icon: icon::KEYBOARD, label: "Keyboard shortcuts", separated: true },
    NavItem { icon: icon::INFO, label: "About", separated: false },
];

const REPEAT_MODES: &[(&str, &str)] =
    &[("stop", "Stop"), ("repeat", "Repeat"), ("continuous", "Play next in folder")];
#[cfg(windows)]
const HWDEC: &[(&str, &str)] = &[
    ("auto", "Auto"),
    ("d3d11va", "D3D11VA (any GPU)"),
    ("nvdec", "NVDEC (NVIDIA)"),
    ("auto-copy", "Auto (copy)"),
    ("d3d11va-copy", "D3D11VA (copy)"),
    ("nvdec-copy", "NVDEC (copy)"),
    ("auto-safe", "Auto (safe)"),
    ("no", "Off"),
];
#[cfg(not(windows))]
const HWDEC: &[(&str, &str)] = &[
    ("vaapi", "VAAPI"),
    ("vaapi-copy", "VAAPI (copy)"),
    ("auto-copy", "Auto (copy)"),
    ("auto", "Auto"),
    ("auto-safe", "Auto (safe)"),
    ("no", "Off"),
];
const SCALE: &[(&str, &str)] = &[
    ("bilinear", "Bilinear (fast)"),
    ("lanczos", "Lanczos (default)"),
    ("ewa_lanczos", "EWA Lanczos (high quality)"),
    ("spline36", "Spline36"),
    ("mitchell", "Mitchell"),
];
const ASPECT: &[(&str, &str)] = &[
    ("-1", "Auto"),
    ("4:3", "4:3"),
    ("16:9", "16:9"),
    ("16:10", "16:10"),
    ("1.85:1", "1.85:1"),
    ("2.35:1", "2.35:1"),
];
const BORDER_STYLES: &[(&str, &str)] =
    &[("outline-and-shadow", "Outline & Shadow"), ("opaque-box", "Opaque Box"), ("background-box", "Background Box")];
const CODEPAGES: &[(&str, &str)] = &[
    ("windows-1250", "Windows-1250 (Central European)"),
    ("utf-8", "UTF-8"),
    ("latin1", "Latin-1 (ISO-8859-1)"),
    ("cp1251", "Windows-1251 (Cyrillic)"),
    ("cp1252", "Windows-1252 (Western)"),
];

pub struct SettingsView {
    app: WeakEntity<AppView>,
    pager: Pager,
    fonts: Vec<String>,
    servers: Vec<DlnaServer>,
    searching: bool,
    searched: bool,
    /// The video was playing when Settings opened: it goes on after
    resume: bool,
    _subscription: Subscription,
}

type Set<T> = fn(&mut Config, T);

fn yes_no(on: bool) -> String {
    if on { "yes" } else { "no" }.into()
}

fn options(list: &[(&str, &'static str)]) -> Vec<(String, SharedString)> {
    list.iter().map(|(value, label)| (value.to_string(), (*label).into())).collect()
}

impl SettingsView {
    fn new(app: WeakEntity<AppView>, sub_font: &str, page: usize, resume: bool, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut fonts = window.text_system().all_font_names();
        fonts.sort_unstable_by_key(|f| f.to_lowercase());
        fonts.dedup();
        fonts.retain(|f| !f.starts_with('.'));
        if !fonts.iter().any(|f| f == sub_font) {
            fonts.insert(0, sub_font.to_string());
        }
        let (pager, subscription) = Pager::new(page, window, cx);
        Self { app, pager, fonts, servers: Vec::new(), searching: false, searched: false, resume, _subscription: subscription }
    }

    fn show(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.pager.show(page, window, cx);
        cx.notify();
    }

    // ── Saving ───────────────────────────────────────────────────────────────

    fn set(&mut self, change: impl FnOnce(&mut Config), cx: &mut Context<Self>) {
        let _ = self.app.update(cx, |app, cx| {
            change(&mut app.config);
            app.save_config();
            cx.notify();
        });
        cx.notify();
    }

    fn with_player(&self, cx: &mut Context<Self>, f: impl FnOnce(&crate::mpv::Player)) {
        let _ = self.app.update(cx, |app, _| {
            if let Some(p) = &app.player {
                f(p);
            }
        });
    }

    // ── Controls ─────────────────────────────────────────────────────────────

    /// `player`: what else to do on the running player
    fn switch(
        &self,
        id: &'static str,
        on: bool,
        f: &Fluent,
        cx: &mut Context<Self>,
        apply: Set<bool>,
        player: Option<fn(&crate::mpv::Player, bool)>,
    ) -> Div {
        switch(id, on, true, f, cx.listener(move |this, on: &bool, _, cx| {
            let on = *on;
            this.set(|c| apply(c, on), cx);
            if let Some(player) = player {
                this.with_player(cx, |p| player(p, on));
            }
        }))
    }

    #[allow(clippy::too_many_arguments)]
    fn choice(
        &self,
        id: &'static str,
        options: Vec<(String, SharedString)>,
        current: &str,
        f: &Fluent,
        window: &mut Window,
        cx: &mut Context<Self>,
        apply: Set<String>,
        player: fn(&crate::mpv::Player, &str),
    ) -> AnyElement {
        let this = cx.entity().downgrade();
        let selected = options.iter().position(|(v, _)| v.eq_ignore_ascii_case(current));
        let (values, labels): (Vec<String>, Vec<SharedString>) = options.into_iter().unzip();
        choice(id, labels, selected, current.to_string(), true, f, window, cx, move |ix, _, cx| {
            let value = values[ix].clone();
            this.update(cx, |this, cx| {
                this.set(|c| apply(c, value.clone()), cx);
                this.with_player(cx, |p| player(p, &value));
            })
            .ok();
        })
    }

    #[allow(clippy::too_many_arguments)]
    fn stepper(
        &self,
        id: &'static str,
        value: f64,
        text: String,
        (min, max, step): (f64, f64, f64),
        cx: &mut Context<Self>,
        apply: Set<f64>,
        player: Option<fn(&crate::mpv::Player, f64)>,
    ) -> Div {
        let this = cx.entity().downgrade();
        stepper(id, text, (value > min, value < max), move |up, _, cx| {
            // Rounded to the step, so that steps of 0.1 don't drift
            let v = (((value + if up { step } else { -step }) / step).round() * step).clamp(min, max);
            this.update(cx, |this, cx| {
                this.set(|c| apply(c, v), cx);
                if let Some(player) = player {
                    this.with_player(cx, |p| player(p, v));
                }
            })
            .ok();
        })
    }
}

impl Render for SettingsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let f = fluent(cx).clone();
        let cfg = self.app.upgrade().map(|a| a.read(cx).config.clone()).unwrap_or_default();
        let pager = self.pager.clone();
        pager.render(
            NAV,
            None,
            None,
            &f,
            window,
            cx,
            |ix, window, cx| match PAGES[ix] {
                Page::Playback => self.playback_page(&cfg, &f, window, cx),
                Page::Window => self.window_page(&cfg, &f, cx),
                Page::Controls => self.controls_page(&cfg, &f, cx),
                Page::Video => self.video_page(&cfg, &f, window, cx),
                Page::Subtitles => self.subtitles_page(&cfg, &f, window, cx),
                Page::Servers => self.servers_page(&cfg, &f, cx),
                Page::Bookmarks => self.bookmarks_page(&cfg, &f, window, cx),
                Page::Shortcuts => shortcuts::sections(),
                Page::About => about::sections(&f),
            },
            Self::show,
        )
    }
}

// ── Pages ────────────────────────────────────────────────────────────────────

impl SettingsView {
    fn playback_page(&mut self, cfg: &Config, f: &Fluent, window: &mut Window, cx: &mut Context<Self>) -> Vec<Section> {
        vec![Section::new(
            "",
            vec![
                Card::new(glyph(icon::CLOCK), "Remember the position")
                    .about("A video continues where you left off")
                    .keywords("resume playback save")
                    .control(self.switch(
                        "save-pos",
                        cfg.save_position_on_quit,
                        f,
                        cx,
                        |c, on| c.save_position_on_quit = on,
                        Some(|p, on| p.set_save_position_on_quit(on)),
                    )),
                Card::new(glyph(icon::NEXT), "When a video ends")
                    .keywords("repeat loop stop next continuous folder")
                    .control(self.choice(
                        "repeat",
                        options(REPEAT_MODES),
                        &cfg.repeat_mode,
                        f,
                        window,
                        cx,
                        |c, v| c.repeat_mode = v,
                        |p, v| p.set_repeat_mode(v),
                    )),
            ],
        )]
    }

    fn window_page(&mut self, cfg: &Config, f: &Fluent, cx: &mut Context<Self>) -> Vec<Section> {
        let fit = cfg.auto_resize_window;
        let size = format!("{} %", cfg.window_scale);
        let size = if fit {
            self.stepper("window-scale", cfg.window_scale as f64, size, (40., 100., 1.), cx, |c, v| c.window_scale = v as i32, None)
        } else {
            div().px(s(12.)).child(size)
        };
        vec![Section::new(
            "",
            vec![
                Card::new(glyph(icon::PICTURE), "Fit the window to the video")
                    .about("Every time a video is opened")
                    .keywords("auto-resize size")
                    .control(self.switch("auto-resize", fit, f, cx, |c, on| c.auto_resize_window = on, None))
                    .sub(Card::plain("Size").about("Of the screen").keywords("window scale monitor").enabled(fit).control(size)),
                Card::new(glyph(icon::VIDEO), "Move the window by the video")
                    .about("Drag the video with the left button")
                    .keywords("draggable area mouse")
                    .control(self.switch("draggable", cfg.video_area_draggable, f, cx, |c, on| c.video_area_draggable = on, None)),
            ],
        )]
    }

    fn controls_page(&mut self, cfg: &Config, f: &Fluent, cx: &mut Context<Self>) -> Vec<Section> {
        let edge = cfg.edge_to_edge_bars;
        let opacity = format!("{} %", cfg.bar_opacity);
        let bar_opacity = if edge {
            div().px(s(12.)).child(opacity)
        } else {
            self.stepper("bar-opacity", cfg.bar_opacity as f64, opacity, (30., 100., 5.), cx, |c, v| c.bar_opacity = v as i32, None)
        };
        vec![
            Section::new(
                "Bars over the video",
                vec![
                    Card::new(glyph(icon::CLOCK), "Hide after")
                        .about("When the mouse does not move")
                        .keywords("ui auto-hide delay controls seconds")
                        .control(self.stepper(
                            "hide-delay",
                            cfg.ui_auto_hide_delay,
                            format!("{:.1} s", cfg.ui_auto_hide_delay),
                            (0.5, 9., 0.5),
                            cx,
                            |c, v| c.ui_auto_hide_delay = v,
                            None,
                        )),
                    Card::new(glyph(icon::EQUALIZER), "From edge to edge")
                        .about("The bars reach the edges of the window and fade into the video")
                        .keywords("gradient background floating")
                        .control(self.switch("edge", edge, f, cx, |c, on| c.edge_to_edge_bars = on, None))
                        .sub(
                            Card::plain("Opacity of floating bars")
                                .keywords("transparency background")
                                .enabled(!edge)
                                .control(bar_opacity),
                        ),
                    Card::new(glyph(icon::MENU), "Opacity of the menus")
                        .keywords("transparency background popover")
                        .control(self.stepper(
                            "popover-opacity",
                            cfg.popover_opacity as f64,
                            format!("{} %", cfg.popover_opacity),
                            (30., 100., 5.),
                            cx,
                            |c, v| c.popover_opacity = v as i32,
                            None,
                        )),
                ],
            ),
            Section::new(
                "Buttons at the top",
                vec![
                    Card::new(glyph(icon::NETWORK), "DLNA")
                        .about("Videos from media servers on the network")
                        .keywords("show button header")
                        .control(self.switch("show-dlna", cfg.show_dlna_button, f, cx, |c, on| c.show_dlna_button = on, None)),
                    Card::new(glyph(icon::CLOCK), "Recent")
                        .about("Videos played before")
                        .keywords("show button header history")
                        .control(self.switch("show-recent", cfg.show_recent_button, f, cx, |c, on| c.show_recent_button = on, None)),
                ],
            ),
        ]
    }

    fn video_page(&mut self, cfg: &Config, f: &Fluent, window: &mut Window, cx: &mut Context<Self>) -> Vec<Section> {
        vec![Section::new(
            "",
            vec![
                Card::new(glyph(icon::VIDEO), "Hardware decoding")
                    .about("The graphics card decodes the video. Copy or Off helps when the picture is wrong")
                    .keywords("hwdec gpu acceleration d3d11va nvdec")
                    .control(self.choice("hwdec", options(HWDEC), &cfg.hwdec, f, window, cx, |c, v| c.hwdec = v, |p, v| p.set_hwdec(v))),
                Card::new(glyph(icon::PICTURE), "Scaling")
                    .about("How a video smaller than its place is enlarged. Finer filters need a faster graphics card")
                    .keywords("upscaling algorithm filter quality lanczos spline bilinear")
                    .control(self.choice("scale", options(SCALE), &cfg.scale, f, window, cx, |c, v| c.scale = v, |p, v| {
                        p.set_property_string("scale", v)
                    })),
                Card::new(glyph(icon::MENU), "Deinterlace")
                    .about("For recordings from DVD and TV with torn lines")
                    .keywords("interlaced")
                    .control(self.switch(
                        "deinterlace",
                        cfg.deinterlace,
                        f,
                        cx,
                        |c, on| c.deinterlace = on,
                        Some(|p, on| p.set_property_string("deinterlace", &yes_no(on))),
                    )),
                Card::new(glyph(icon::VIEW_ALL), "Aspect ratio")
                    .about("For videos that look stretched")
                    .keywords("proportions width height 16:9 4:3")
                    .control(self.choice("aspect", options(ASPECT), &cfg.video_aspect, f, window, cx, |c, v| c.video_aspect = v, |p, v| {
                        p.set_property_string("video-aspect-override", if v == "-1" { "no" } else { v })
                    })),
            ],
        )]
    }

    fn subtitles_page(&mut self, cfg: &Config, f: &Fluent, window: &mut Window, cx: &mut Context<Self>) -> Vec<Section> {
        let fonts = self.fonts.iter().map(|x| (x.clone(), x.clone().into())).collect();
        vec![
            Section::new(
                "Text",
                vec![
                    Card::new(glyph(icon::EDIT), "Font")
                        .keywords("family typeface sub-font")
                        .control(self.choice("sub-font", fonts, &cfg.sub_font, f, window, cx, |c, v| c.sub_font = v, |p, v| {
                            p.set_property_string("sub-font", v)
                        }))
                        .sub(Card::plain("Bold").control(self.switch(
                            "sub-bold",
                            cfg.sub_bold,
                            f,
                            cx,
                            |c, on| c.sub_bold = on,
                            Some(|p, on| p.set_property_string("sub-bold", &yes_no(on))),
                        )))
                        .sub(Card::plain("Italic").control(self.switch(
                            "sub-italic",
                            cfg.sub_italic,
                            f,
                            cx,
                            |c, on| c.sub_italic = on,
                            Some(|p, on| p.set_property_string("sub-italic", &yes_no(on))),
                        ))),
                    Card::new(glyph(icon::VIEW_ALL), "Size")
                        .keywords("font")
                        .control(self.stepper(
                            "sub-size",
                            cfg.sub_font_size as f64,
                            cfg.sub_font_size.to_string(),
                            (8., 100., 1.),
                            cx,
                            |c, v| c.sub_font_size = v as i32,
                            Some(|p, v| p.set_property_string("sub-font-size", &format!("{v:.0}"))),
                        ))
                        .sub(Card::plain("Scale").about("Also for ASS / SSA subtitles, which have sizes of their own").control(self.stepper(
                            "sub-scale",
                            cfg.sub_scale as f64,
                            format!("{} %", cfg.sub_scale),
                            (50., 200., 5.),
                            cx,
                            |c, v| c.sub_scale = v as i32,
                            Some(|p, v| p.set_property_string("sub-scale", &format!("{:.2}", v / 100.))),
                        ))),
                    Card::new(glyph(icon::CODE), "Encoding")
                        .about("For subtitles that are not UTF-8")
                        .keywords("character codepage charset windows-1250")
                        .control(self.choice(
                            "codepage",
                            options(CODEPAGES),
                            &cfg.sub_codepage,
                            f,
                            window,
                            cx,
                            |c, v| c.sub_codepage = v,
                            |p, v| p.set_property_string("sub-codepage", v),
                        )),
                ],
            ),
            Section::new(
                "Edge and place",
                vec![
                    Card::new(glyph(icon::CLOSED_CAPTION), "Border")
                        .about("What sets the text off from the video")
                        .keywords("outline style box background")
                        .control(self.choice(
                            "border-style",
                            options(BORDER_STYLES),
                            &cfg.sub_border_style,
                            f,
                            window,
                            cx,
                            |c, v| c.sub_border_style = v,
                            |p, v| p.set_property_string("sub-border-style", v),
                        ))
                        .sub(Card::plain("Thickness").keywords("size outline").control(self.stepper(
                            "border-size",
                            cfg.sub_border_size,
                            format!("{:.1}", cfg.sub_border_size),
                            (0., 10., 0.5),
                            cx,
                            |c, v| c.sub_border_size = v,
                            Some(|p, v| p.set_property_string("sub-border-size", &format!("{v:.1}"))),
                        )))
                        .sub(Card::plain("Shadow").keywords("offset").control(self.stepper(
                            "shadow",
                            cfg.sub_shadow_offset,
                            format!("{:.1}", cfg.sub_shadow_offset),
                            (0., 5., 0.1),
                            cx,
                            |c, v| c.sub_shadow_offset = v,
                            Some(|p, v| p.set_property_string("sub-shadow-offset", &format!("{v:.1}"))),
                        ))),
                    Card::new(glyph(icon::UP), "Distance from the bottom").keywords("margin position").control(self.stepper(
                        "margin",
                        cfg.sub_margin_y as f64,
                        cfg.sub_margin_y.to_string(),
                        (0., 100., 1.),
                        cx,
                        |c, v| c.sub_margin_y = v as i32,
                        Some(|p, v| p.set_property_string("sub-margin-y", &format!("{v:.0}"))),
                    )),
                ],
            ),
        ]
    }

    fn servers_page(&mut self, cfg: &Config, f: &Fluent, cx: &mut Context<Self>) -> Vec<Section> {
        let default = cfg.get_dlna_server();
        let current = match &default {
            Some((url, name)) => Card::new(glyph(icon::NETWORK), name.clone()).about(url.clone()),
            None => Card::new(glyph(icon::NETWORK), "None yet").about("Search the network and choose one"),
        };
        let status = if self.searching {
            "Searching…"
        } else if !self.searched {
            "Finds DLNA / UPnP servers, such as a NAS or a TV box"
        } else if self.servers.is_empty() {
            "No servers found"
        } else {
            "Click a server to use it"
        };
        let search = Card::new(glyph(icon::SEARCH), "Search the network").about(status).keywords("dlna upnp discover").control(
            button("dlna-search", "Search").disabled(self.searching).on_click(cx.listener(|this, _, _, cx| this.search_servers(cx))),
        );
        let search = self.servers.iter().fold(search, |card, server| {
            let used = default.as_ref().is_some_and(|(url, _)| *url == server.url);
            let mut row = Card::plain(server.friendly_name.clone()).about(server.url.clone());
            if used {
                row = row.control(glyph(icon::CHECK_MARK).text_color(f.accent));
            } else {
                let server = server.clone();
                row = row.on_click(cx.listener(move |this, _, _, cx| {
                    let server = server.clone();
                    this.set(|c| c.set_dlna_server(server.url, server.friendly_name), cx)
                }));
            }
            card.sub(row)
        });
        vec![Section::new("In the DLNA menu", vec![current.keywords("dlna upnp default server")]), Section::new("Other servers", vec![search])]
    }

    fn search_servers(&mut self, cx: &mut Context<Self>) {
        self.searching = true;
        self.servers.clear();
        let task = cx.background_spawn(async move {
            DlnaClient::new().map_err(|e| e.to_string()).and_then(|c| c.discover_servers(3).map_err(|e| e.to_string()))
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                this.searching = false;
                this.searched = true;
                match result {
                    Ok(servers) => this.servers = servers,
                    Err(e) => app_log!("[dlna] discovery: {e}"),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn bookmarks_page(&mut self, cfg: &Config, f: &Fluent, window: &mut Window, cx: &mut Context<Self>) -> Vec<Section> {
        let name = |path: &String| -> SharedString {
            std::path::Path::new(path).file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or(path.clone()).into()
        };
        let list = ItemList {
            id: "bookmarks",
            rows: cfg.bookmark_folders.iter().map(|path| (name(path), path.clone().into())).collect(),
            ordered: false,
            min_len: 0,
            empty: "No folders yet",
            reveal: None,
        };
        let this = cx.entity().downgrade();
        let list = list.render(f, window, cx, move |change, _, cx| {
            let ListChange::Remove(ix) = change else { return };
            this.update(cx, |this, cx| {
                this.set(
                    |c| {
                        if ix < c.bookmark_folders.len() {
                            c.bookmark_folders.remove(ix);
                        }
                    },
                    cx,
                )
            })
            .ok();
        });
        let add = add_button("add-bookmark").on_click(cx.listener(|_, _, window, cx| {
            let dialog = rfd::AsyncFileDialog::new().set_title("Select Bookmark Folder");
            cx.spawn_in(window, async move |this, cx| {
                if let Some(dir) = dialog.pick_folder().await {
                    let path = dir.path().to_string_lossy().to_string();
                    let _ = this.update(cx, |this, cx| this.set(|c| c.add_bookmark_folder(path), cx));
                }
            })
            .detach();
        }));
        vec![Section::new(
            "",
            vec![
                Card::new(glyph(icon::FOLDER), "Folders with videos")
                    .about("They are in the Open menu")
                    .keywords("bookmarks list directory")
                    .control(add)
                    .full(list),
            ],
        )]
    }
}

// ── In the main window ───────────────────────────────────────────────────────

impl AppView {
    /// `None`: Ctrl+, — opens it, or closes it when it is open
    pub fn open_settings(&mut self, page: Option<Page>, window: &mut Window, cx: &mut Context<Self>) {
        if window.has_active_dialog(cx) {
            return;
        }
        match (&self.settings, page) {
            (Some(_), None) => return self.close_settings(window, cx),
            (Some(settings), Some(page)) => settings.clone().update(cx, |s, cx| s.show(page as usize, window, cx)),
            (None, page) => {
                self.close_popover(cx);
                self.end_drags(cx);
                self.show_controls(cx);
                // The video is out of sight
                let playing = self.has_video && !self.paused;
                if playing {
                    self.toggle_playback(cx);
                }
                self.video.read(cx).video.cover();
                let (app, font) = (cx.weak_entity(), self.config.sub_font.clone());
                let page = page.unwrap_or(Page::Playback) as usize;
                self.settings = Some(cx.new(|cx| SettingsView::new(app, &font, page, playing, window, cx)));
            }
        }
        cx.notify();
    }

    pub fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.take() else { return };
        if settings.read(cx).resume && self.paused {
            self.toggle_playback(cx);
        }
        self.show_controls(cx);
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Esc: first out of a search
    pub fn leave_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(settings) = self.settings.clone() else { return };
        if !settings.update(cx, |s, cx| s.pager.clear_search(window, cx)) {
            self.close_settings(window, cx);
        }
    }

    /// MPVG_PREFS=<page number> (screenshots, testing)
    pub fn open_settings_page(&mut self, page: &str, window: &mut Window, cx: &mut Context<Self>) {
        let number = page.parse::<usize>().ok().filter(|&p| p < PAGES.len());
        self.open_settings(Some(PAGES[number.unwrap_or(0)]), window, cx);
    }
}
