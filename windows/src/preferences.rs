//! Preferences (Ctrl+, or the main menu; Linux: AdwPreferencesDialog).
//!
//! Same pages and rows as on Linux: General, Video, Subtitle, DLNA, Bookmarks. Every
//! change is saved to config.json right away; mpv options go to the running player
//! too. Left out: Video Sync (the Windows renderer times frames by the audio clock).

use crate::fluent::{Fluent, fluent, glyph, glyph_sized, icon, s};
use crate::widgets::{dialog_tabs, group, menu_item, row, row_title};
use crate::{AppView, app_log};
use gpui_kit::component::{
    Disableable as _, Sizable as _, WindowExt as _,
    button::{Button, ButtonVariants as _},
    menu::DropdownMenu as _,
    scroll::ScrollableElement as _,
    switch::Switch,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mpvg_core::config::Config;
use mpvg_core::dlna::{DlnaClient, DlnaServer};
use std::rc::Rc;

const PAGES: [(char, &str); 5] = [
    (icon::SETTINGS, "General"),
    (icon::VIDEO, "Video"),
    (icon::CLOSED_CAPTION, "Subtitle"),
    (icon::NETWORK, "DLNA"),
    (icon::STAR, "Bookmarks"),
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

pub struct PreferencesView {
    app: WeakEntity<AppView>,
    page: usize,
    fonts: Vec<String>,
    page_scroll: ScrollHandle,
    servers: Vec<DlnaServer>,
    selected_server: Option<usize>,
    searching: bool,
    searched: bool,
}

impl PreferencesView {
    pub fn new(app: WeakEntity<AppView>, window: &mut Window, _cx: &mut Context<Self>) -> Self {
        let mut fonts = window.text_system().all_font_names();
        fonts.sort_unstable_by_key(|f| f.to_lowercase());
        fonts.dedup();
        fonts.retain(|f| !f.starts_with('.'));
        Self {
            app,
            page: 0,
            fonts,
            page_scroll: ScrollHandle::new(),
            servers: Vec::new(),
            selected_server: None,
            searching: false,
            searched: false,
        }
    }

    fn config(&self, cx: &App) -> Config {
        self.app.upgrade().map(|a| a.read(cx).config.clone()).unwrap_or_default()
    }

    // ── Saving ───────────────────────────────────────────────────────────────

    /// Change the settings, save them; `after` runs on the app (CSS-like changes, mpv)
    fn set(&mut self, change: impl FnOnce(&mut Config), cx: &mut Context<Self>) {
        let _ = self.app.update(cx, |app, cx| {
            change(&mut app.config);
            app.save_config();
            cx.notify();
        });
        cx.notify();
    }

    /// Save and set the mpv property on the running player
    fn set_mpv(&mut self, change: impl FnOnce(&mut Config), prop: &'static str, value: String, cx: &mut Context<Self>) {
        self.set(change, cx);
        let _ = self.app.update(cx, |app, _| {
            if let Some(p) = &app.player {
                p.set_property_string(prop, &value);
            }
        });
    }

    fn with_player(&self, cx: &mut Context<Self>, f: impl FnOnce(&crate::mpv::Player, &Config)) {
        let _ = self.app.update(cx, |app, _| {
            if let Some(p) = &app.player {
                f(p, &app.config);
            }
        });
    }
}

impl Render for PreferencesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let f = fluent(cx).clone();
        let height = (f32::from(window.viewport_size().height) - 106.).max(364.);
        let this = cx.entity().downgrade();
        let cfg = self.config(cx);
        let page = match self.page {
            0 => self.general_page(&cfg, &f, cx),
            1 => self.video_page(&cfg, &f, cx),
            2 => self.subtitle_page(&cfg, &f, cx),
            3 => self.dlna_page(&cfg, &f, cx),
            _ => self.bookmarks_page(&cfg, &f, cx),
        };
        div()
            .h(px(height))
            .w_full()
            .font_family(crate::fluent::ui_font())
            .flex()
            .flex_col()
            .child(div().mx(px(-16.)).pb(s(16.)).child(dialog_tabs("prefs-pages", &f, "Preferences", &PAGES, self.page, move |ix, _, cx| {
                this.update(cx, |this, cx| {
                    if this.page != ix {
                        this.page = ix;
                        this.page_scroll.set_offset(point(px(0.), px(0.)));
                    }
                    cx.notify();
                })
                .ok();
            })))
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .mr(s(-12.))
                    .child(
                        div()
                            .id(("prefs-page", self.page))
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.page_scroll)
                            .child(div().flex().flex_col().gap(s(24.)).pb(s(12.)).pr(s(12.)).children(page)),
                    )
                    .vertical_scrollbar(&self.page_scroll),
            )
    }
}

// ── Pages ────────────────────────────────────────────────────────────────────

impl PreferencesView {
    fn general_page(&mut self, cfg: &Config, f: &Fluent, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let playback = group(
            f,
            "Playback",
            None,
            None,
            vec![
                self.switch_row("save-pos", "Remember playback position", "Resume videos where you left off", cfg.save_position_on_quit, f, cx, |this, on, cx| {
                    this.set(|c| c.save_position_on_quit = on, cx);
                    this.with_player(cx, |p, _| p.set_save_position_on_quit(on));
                }),
                self.combo_row("repeat", "When video ends", "Stop, repeat the video or play the next one in its folder", REPEAT_MODES, &cfg.repeat_mode, f, cx, |this, v, cx| {
                    let mode = v.clone();
                    this.set(move |c| c.repeat_mode = mode, cx);
                    this.with_player(cx, |p, _| p.set_repeat_mode(&v));
                }),
            ],
            true,
        );
        let edge = cfg.edge_to_edge_bars;
        let interface = group(
            f,
            "Interface",
            None,
            None,
            vec![
                self.switch_row("draggable", "Make video area draggable", "Drag the video to move the window", cfg.video_area_draggable, f, cx, |this, on, cx| {
                    this.set(|c| c.video_area_draggable = on, cx)
                }),
                self.switch_row("show-dlna", "Show DLNA button", "DLNA media servers in the header bar", cfg.show_dlna_button, f, cx, |this, on, cx| {
                    this.set(|c| c.show_dlna_button = on, cx)
                }),
                self.switch_row("show-recent", "Show Recent button", "Recently played files in the header bar", cfg.show_recent_button, f, cx, |this, on, cx| {
                    this.set(|c| c.show_recent_button = on, cx)
                }),
                self.stepper_row("hide-delay", "UI auto-hide delay", "Seconds without mouse movement before the controls hide", cfg.ui_auto_hide_delay, (0.5, 9., 0.5), 1, false, f, cx, |this, v, cx| {
                    this.set(|c| c.ui_auto_hide_delay = v, cx)
                }),
                self.stepper_row("bar-opacity", "Bar opacity", "Background of the floating bars (%)", cfg.bar_opacity as f64, (30., 100., 5.), 0, edge, f, cx, |this, v, cx| {
                    this.set(|c| c.bar_opacity = v as i32, cx)
                }),
                self.switch_row("edge", "Edge-to-edge bars", "Bars reach the window edges, with a gradient instead of a background", edge, f, cx, |this, on, cx| {
                    this.set(|c| c.edge_to_edge_bars = on, cx)
                }),
                self.stepper_row("popover-opacity", "Popover opacity", "Background of the menus (%)", cfg.popover_opacity as f64, (30., 100., 5.), 0, false, f, cx, |this, v, cx| {
                    this.set(|c| c.popover_opacity = v as i32, cx)
                }),
            ],
            true,
        );
        let window_group = group(
            f,
            "Window",
            None,
            None,
            vec![
                self.switch_row("auto-resize", "Auto-resize window", "Resize the window to the video on every file", cfg.auto_resize_window, f, cx, |this, on, cx| {
                    this.set(|c| c.auto_resize_window = on, cx)
                }),
                self.stepper_row("window-scale", "Window scale", "Window size as a percentage of the monitor", cfg.window_scale as f64, (40., 100., 1.), 0, false, f, cx, |this, v, cx| {
                    this.set(|c| c.window_scale = v as i32, cx)
                }),
            ],
            true,
        );
        vec![playback.into_any_element(), interface.into_any_element(), window_group.into_any_element()]
    }

    fn video_page(&mut self, cfg: &Config, f: &Fluent, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let decoding = group(
            f,
            "Decoding",
            Some("Video decoding and GPU acceleration"),
            None,
            vec![self.combo_row("hwdec", "Hardware Decoding", "GPU video decoding (hwdec)", HWDEC, &cfg.hwdec, f, cx, |this, v, cx| {
                let c = v.clone();
                this.set(move |s| s.hwdec = c, cx);
                this.with_player(cx, |p, _| p.set_hwdec(&v));
            })],
            true,
        );
        let quality = group(
            f,
            "Picture",
            None,
            None,
            vec![
                self.combo_row("scale", "Upscaling", "Filter used to scale the video (scale)", SCALE, &cfg.scale, f, cx, |this, v, cx| {
                    let c = v.clone();
                    this.set_mpv(move |s| s.scale = c, "scale", v, cx)
                }),
                self.switch_row("deinterlace", "Deinterlace", "For interlaced DVD / TV recordings", cfg.deinterlace, f, cx, |this, on, cx| {
                    this.set_mpv(|c| c.deinterlace = on, "deinterlace", if on { "yes" } else { "no" }.into(), cx)
                }),
                self.combo_row("aspect", "Aspect Ratio", "Override for wrongly encoded videos", ASPECT, &cfg.video_aspect, f, cx, |this, v, cx| {
                    let c = v.clone();
                    let value = if v == "-1" { "no".to_string() } else { v };
                    this.set_mpv(move |s| s.video_aspect = c, "video-aspect-override", value, cx)
                }),
            ],
            true,
        );
        vec![decoding.into_any_element(), quality.into_any_element()]
    }

    fn subtitle_page(&mut self, cfg: &Config, f: &Fluent, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let font = group(
            f,
            "Font",
            None,
            None,
            vec![
                self.font_row(&cfg.sub_font, f, cx),
                self.stepper_row("sub-size", "Font Size", "Text subtitles (SRT, VTT)", cfg.sub_font_size as f64, (8., 100., 1.), 0, false, f, cx, |this, v, cx| {
                    this.set_mpv(|c| c.sub_font_size = v as i32, "sub-font-size", format!("{v:.0}"), cx)
                }),
                self.stepper_row("sub-scale", "Scale (%)", "All subtitles, ASS styles too", cfg.sub_scale as f64, (50., 200., 5.), 0, false, f, cx, |this, v, cx| {
                    this.set_mpv(|c| c.sub_scale = v as i32, "sub-scale", format!("{:.2}", v / 100.), cx)
                }),
                self.switch_row("sub-bold", "Bold", "Force bold text", cfg.sub_bold, f, cx, |this, on, cx| {
                    this.set_mpv(|c| c.sub_bold = on, "sub-bold", if on { "yes" } else { "no" }.into(), cx)
                }),
                self.switch_row("sub-italic", "Italic", "Force italic text", cfg.sub_italic, f, cx, |this, on, cx| {
                    this.set_mpv(|c| c.sub_italic = on, "sub-italic", if on { "yes" } else { "no" }.into(), cx)
                }),
            ],
            true,
        );
        let encoding = group(
            f,
            "Encoding",
            None,
            None,
            vec![self.combo_row("codepage", "Character Encoding", "For subtitles that are not UTF-8", CODEPAGES, &cfg.sub_codepage, f, cx, |this, v, cx| {
                let c = v.clone();
                this.set_mpv(move |s| s.sub_codepage = c, "sub-codepage", v, cx)
            })],
            true,
        );
        let style = group(
            f,
            "Style",
            None,
            None,
            vec![
                self.combo_row("border-style", "Border Style", "Outline, or a box behind the text", BORDER_STYLES, &cfg.sub_border_style, f, cx, |this, v, cx| {
                    let c = v.clone();
                    this.set_mpv(move |s| s.sub_border_style = c, "sub-border-style", v, cx)
                }),
                self.stepper_row("border-size", "Border Size", "Outline thickness", cfg.sub_border_size, (0., 10., 0.5), 1, false, f, cx, |this, v, cx| {
                    this.set_mpv(|c| c.sub_border_size = v, "sub-border-size", format!("{v:.1}"), cx)
                }),
                self.stepper_row("shadow", "Shadow Offset", "Shadow distance", cfg.sub_shadow_offset, (0., 5., 0.1), 1, false, f, cx, |this, v, cx| {
                    this.set_mpv(|c| c.sub_shadow_offset = v, "sub-shadow-offset", format!("{v:.1}"), cx)
                }),
                self.stepper_row("margin", "Bottom Margin", "Distance from the bottom edge", cfg.sub_margin_y as f64, (0., 100., 1.), 0, false, f, cx, |this, v, cx| {
                    this.set_mpv(|c| c.sub_margin_y = v as i32, "sub-margin-y", format!("{v:.0}"), cx)
                }),
            ],
            true,
        );
        vec![font.into_any_element(), encoding.into_any_element(), style.into_any_element()]
    }

    fn dlna_page(&mut self, cfg: &Config, f: &Fluent, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let default = match cfg.get_dlna_server() {
            Some((url, name)) => row().child(glyph(icon::NETWORK)).child(row_title(f, &name, Some(&url))),
            None => row().child(row_title(f, "No default server", Some("Search the network and add one"))),
        };
        let default = group(f, "Default Server", Some("Configure DLNA/UPnP media server connection"), None, vec![default.into_any_element()], true);
        let mut rows: Vec<AnyElement> = Vec::new();
        if self.servers.is_empty() {
            let text = if self.searching {
                "Searching…"
            } else if self.searched {
                "No DLNA servers found on network"
            } else {
                "Click Search DLNA to discover servers"
            };
            rows.push(row().child(row_title(f, text, None)).into_any_element());
        }
        for (i, server) in self.servers.iter().enumerate() {
            let selected = self.selected_server == Some(i);
            rows.push(
                row()
                    .id(("server", i))
                    .cursor_pointer()
                    .when(selected, |d| d.bg(f.subtle_pressed))
                    .hover(|d| d.bg(f.subtle_hover))
                    .child(glyph(icon::NETWORK))
                    .child(row_title(f, &server.friendly_name, Some(&server.url)))
                    .when(selected, |d| d.child(glyph(icon::CHECK_MARK).text_color(f.accent)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.selected_server = Some(i);
                        cx.notify();
                    }))
                    .into_any_element(),
            );
        }
        let available = group(f, "Available Servers", None, None, rows, true);
        let buttons = div()
            .flex()
            .justify_between()
            .child(
                Button::new("dlna-search")
                    .label(if self.searching { "Searching…" } else { "Search DLNA" })
                    .disabled(self.searching)
                    .on_click(cx.listener(|this, _, _, cx| this.search_servers(cx))),
            )
            .child(
                Button::new("dlna-default")
                    .primary()
                    .label("Add to Default")
                    .disabled(self.selected_server.is_none())
                    .on_click(cx.listener(|this, _, _, cx| {
                        let Some(server) = this.selected_server.and_then(|i| this.servers.get(i)).cloned() else { return };
                        this.set(move |c| c.set_dlna_server(server.url, server.friendly_name), cx);
                    })),
            );
        vec![default.into_any_element(), available.into_any_element(), buttons.into_any_element()]
    }

    fn search_servers(&mut self, cx: &mut Context<Self>) {
        self.searching = true;
        self.servers.clear();
        self.selected_server = None;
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

    fn bookmarks_page(&mut self, cfg: &Config, f: &Fluent, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut rows: Vec<AnyElement> = Vec::new();
        if cfg.bookmark_folders.is_empty() {
            rows.push(row().child(row_title(f, "No bookmark folders", Some("They appear in the Open menu"))).into_any_element());
        }
        for (i, folder) in cfg.bookmark_folders.iter().enumerate() {
            let remove = folder.clone();
            rows.push(
                row()
                    .child(glyph(icon::FOLDER))
                    .child(div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().text_ellipsis_middle().child(folder.clone()))
                    .child(
                        Button::new(("remove-bookmark", i))
                            .ghost()
                            .small()
                            .child(glyph(icon::DELETE))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let path = remove.clone();
                                this.set(move |c| c.remove_bookmark_folder(&path), cx)
                            })),
                    )
                    .into_any_element(),
            );
        }
        let list = group(f, "Bookmark Folders", Some("Folders listed in the Open menu"), None, rows, true);
        let add = div().flex().child(
            Button::new("add-bookmark")
                .label("Add Folder")
                .on_click(cx.listener(|_, _, window, cx| {
                    let dialog = rfd::AsyncFileDialog::new().set_title("Select Bookmark Folder");
                    cx.spawn_in(window, async move |this, cx| {
                        if let Some(dir) = dialog.pick_folder().await {
                            let path = dir.path().to_string_lossy().to_string();
                            let _ = this.update(cx, |this, cx| this.set(move |c| c.add_bookmark_folder(path), cx));
                        }
                    })
                    .detach();
                })),
        );
        vec![list.into_any_element(), add.into_any_element()]
    }

    // ── Rows ─────────────────────────────────────────────────────────────────

    #[allow(clippy::too_many_arguments)]
    fn switch_row(
        &self,
        id: &'static str,
        title: &str,
        subtitle: &str,
        on: bool,
        f: &Fluent,
        cx: &mut Context<Self>,
        apply: fn(&mut Self, bool, &mut Context<Self>),
    ) -> AnyElement {
        row()
            .child(row_title(f, title, Some(subtitle)))
            .child(Switch::new(id).checked(on).on_click(cx.listener(move |this, on: &bool, _, cx| apply(this, *on, cx))))
            .into_any_element()
    }

    /// Number with − / + (Linux: AdwSpinRow)
    #[allow(clippy::too_many_arguments)]
    fn stepper_row(
        &self,
        id: &'static str,
        title: &str,
        subtitle: &str,
        value: f64,
        (min, max, step): (f64, f64, f64),
        digits: usize,
        disabled: bool,
        f: &Fluent,
        cx: &mut Context<Self>,
        apply: fn(&mut Self, f64, &mut Context<Self>),
    ) -> AnyElement {
        let change = move |delta: f64| {
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                // Round to the step so 0.1 steps don't drift
                let v = (((value + delta) / step).round() * step).clamp(min, max);
                apply(this, v, cx)
            }
        };
        row()
            .when(disabled, |d| d.opacity(0.5))
            .child(row_title(f, title, Some(subtitle)))
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(s(4.))
                    .child(
                        Button::new(SharedString::from(format!("{id}-minus")))
                            .ghost()
                            .small()
                            .disabled(disabled || value <= min)
                            .child(glyph(icon::REMOVE))
                            .on_click(cx.listener(change(-step))),
                    )
                    .child(div().w(s(56.)).flex().justify_center().child(format!("{value:.digits$}")))
                    .child(
                        Button::new(SharedString::from(format!("{id}-plus")))
                            .ghost()
                            .small()
                            .disabled(disabled || value >= max)
                            .child(glyph(icon::ADD))
                            .on_click(cx.listener(change(step))),
                    ),
            )
            .into_any_element()
    }

    /// Choice from a fixed list (Adwaita ComboRow)
    #[allow(clippy::too_many_arguments)]
    fn combo_row(
        &self,
        id: &'static str,
        title: &str,
        subtitle: &str,
        options: &'static [(&'static str, &'static str)],
        current: &str,
        f: &Fluent,
        cx: &mut Context<Self>,
        on_pick: fn(&mut Self, String, &mut Context<Self>),
    ) -> AnyElement {
        let options = options.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect();
        self.dynamic_combo_row(id, title, subtitle, options, current, f, cx, on_pick)
    }

    #[allow(clippy::too_many_arguments)]
    fn dynamic_combo_row(
        &self,
        id: &'static str,
        title: &str,
        subtitle: &str,
        options: Vec<(String, String)>,
        current: &str,
        f: &Fluent,
        cx: &mut Context<Self>,
        on_pick: fn(&mut Self, String, &mut Context<Self>),
    ) -> AnyElement {
        let view = cx.weak_entity();
        let current = current.to_string();
        let label = options
            .iter()
            .find(|(v, _)| v.eq_ignore_ascii_case(&current))
            .map(|(_, l)| l.clone())
            .unwrap_or_else(|| current.clone());
        let options = Rc::new(options);
        row()
            .child(row_title(f, title, Some(subtitle)))
            .child(
                Button::new(id)
                    .ghost()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(s(8.))
                            .text_base()
                            .font_weight(FontWeight::NORMAL)
                            .child(label)
                            .child(glyph_sized(icon::CHEVRON_DOWN, 10.)),
                    )
                    .dropdown_menu_with_anchor(Anchor::TopRight, move |mut menu, _, _| {
                        menu = menu.min_w(px(220.)).max_h(px(420.)).scrollable(true);
                        for (value, label) in options.iter() {
                            let view = view.clone();
                            let value = value.clone();
                            menu = menu.item(menu_item(label.clone()).checked(value.eq_ignore_ascii_case(&current)).on_click(
                                move |_, _, cx| {
                                    let value = value.clone();
                                    view.update(cx, |this, cx| on_pick(this, value, cx)).ok();
                                },
                            ));
                        }
                        menu
                    }),
            )
            .into_any_element()
    }

    fn font_row(&self, current: &str, f: &Fluent, cx: &mut Context<Self>) -> AnyElement {
        let mut fonts = self.fonts.clone();
        if !fonts.iter().any(|x| x == current) {
            fonts.insert(0, current.to_string());
        }
        let options = fonts.into_iter().map(|x| (x.clone(), x)).collect();
        self.dynamic_combo_row("sub-font", "Font", "Font family for subtitles (sub-font)", options, current, f, cx, |this, v, cx| {
            let c = v.clone();
            this.set_mpv(move |s| s.sub_font = c, "sub-font", v, cx)
        })
    }
}

impl AppView {
    /// Preferences dialog. `MPVG_PREFS` (testing) = index of the first page
    pub fn open_preferences(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popover(cx);
        let app = cx.entity().downgrade();
        let page = std::env::var("MPVG_PREFS").ok().and_then(|p| p.parse::<usize>().ok()).filter(|p| *p < PAGES.len());
        let view = cx.new(|cx| {
            let mut view = PreferencesView::new(app, window, cx);
            view.page = page.unwrap_or(0);
            view
        });
        window.open_dialog(cx, move |dialog, _, cx| {
            dialog
                .bg(fluent(cx).chrome_solid)
                // The title is drawn by `dialog_tabs`, on the same surface as the tabs
                .pt(px(0.))
                .w(px(740.))
                .on_ok(|_, _, _| false)
                .content({
                    let view = view.clone();
                    move |content, _, _| content.child(view.clone())
                })
        });
    }
}
