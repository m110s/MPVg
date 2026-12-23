//! What floats over the video: the header bar, the controls bar with the seek bar (and
//! its hover preview), the volume OSD and the welcome page. Floating bars (rounded,
//! `bar_opacity`) or edge-to-edge bars with a gradient (Preferences › Interface).

use crate::menus::{lucide, mpvg_icon, white};
use crate::popover::{Pop, bubble_at};
use crate::{AppView, fluent};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mpvg_core::media::format_time;

const HEADER_H: f32 = 56.;
const CONTROLS_H: f32 = 68.;
/// Seek bar: track and knob (Linux CSS: 16 px white knob, white highlight)
const KNOB: f32 = 16.;
const TRACK_H: f32 = 3.;
/// Pointer → preview arrow tip (Linux: 22 px above the trough, out of the pointer's way)
const PREVIEW_GAP: f32 = 16.;
const THUMB_BOX: (f32, f32) = (256., 144.);
const CHAPTER_CHARS: usize = 28;

fn black(alpha: f32) -> Hsla {
    hsla(0., 0., 0., alpha)
}

/// Header text button (Open ▾ …): 6 px corners, hover 0.1, pressed 0.2
fn header_button(id: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .h(px(34.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .font_weight(FontWeight::BOLD)
        .hover(|s| s.bg(white(0.1)))
        .active(|s| s.bg(white(0.2)))
}

/// Square icon button (header and controls)
fn icon_button(id: &'static str, size: f32) -> Stateful<Div> {
    div()
        .id(id)
        .occlude()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(white(0.15)))
        .active(|s| s.bg(white(0.25)))
}

fn tooltip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView {
    move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text).build(window, cx)
}

impl AppView {
    fn bar_style(&self, d: Stateful<Div>, header: bool) -> Stateful<Div> {
        if self.config.edge_to_edge_bars {
            // Cine-like: gradient from the window edge, no frame
            let (angle, from) = if header { (180., 0.45) } else { (0., 0.55) };
            d.bg(linear_gradient(angle, linear_color_stop(black(from), 0.), linear_color_stop(black(0.), 1.)))
                .px(px(if header { 15. } else { 20. }))
        } else {
            let a = self.config.bar_opacity.clamp(30, 100) as f32 / 100.;
            d.m(px(if header { 12. } else { 20. }))
                .rounded(px(12.))
                .bg(black(a))
                .border_1()
                .border_color(white((a * 0.125).min(0.15)))
                .shadow(vec![BoxShadow::new(px(0.), px(if header { 4. } else { 6. }), black((a * 0.75).min(0.6))).blur_radius(px(10.))])
                .px(px(8.))
        }
    }

    // ── Header ───────────────────────────────────────────────────────────────

    pub fn render_header(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let chevron = || lucide("chevron-down", 14.);
        let open = self.pop_button(Pop::Open, header_button("open").child("Open").child(chevron()), cx);
        let dlna = self
            .config
            .show_dlna_button
            .then(|| self.pop_button(Pop::Dlna, header_button("dlna").child("DLNA").child(chevron()), cx));
        let recent = self
            .config
            .show_recent_button
            .then(|| self.pop_button(Pop::Recent, header_button("recent").child("Recent").child(chevron()), cx));
        let fullscreen = window.is_fullscreen();
        let menu = self.pop_button(
            Pop::Menu,
            icon_button("menu", 36.).child(mpvg_icon("open-menu", 16.)).when(self.popover != Some(Pop::Menu), |d| d.tooltip(tooltip("Main Menu"))),
            cx,
        );
        let bar = div()
            .id("header")
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(HEADER_H))
            .flex()
            .items_center()
            .gap(px(4.))
            .on_hover(cx.listener(|this, hovered: &bool, _, _| this.over_header = *hovered))
            // Clicks on the bar: close the popover, no double-click fullscreen, no video drag
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, window, cx| {
                    this.close_popover(cx);
                    // Windows: the bar is a caption area (WindowControlArea::Drag); the system
                    // moves the window (and maximizes on double-click) only if the press is not
                    // handled here — GPUI swallows WM_NCLBUTTONDOWN when propagation stops
                    if cfg!(windows) {
                        this.header_press = true;
                        return;
                    }
                    cx.stop_propagation();
                    if !window.is_fullscreen() {
                        if e.click_count == 2 {
                            window.zoom_window();
                        } else {
                            window.start_window_move();
                        }
                    }
                }),
            )
            .when(cfg!(windows), |d| d.window_control_area(WindowControlArea::Drag))
            .child(div().flex().items_center().gap(px(2.)).child(open).children(dlna).children(recent))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(12.))
                    .flex()
                    .justify_center()
                    .font_weight(FontWeight::BOLD)
                    .child(div().truncate().child(self.title.clone())),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .child(
                        icon_button("fullscreen", 36.)
                            .child(mpvg_icon(if fullscreen { "fullscreen-exit" } else { "fullscreen" }, 16.))
                            .tooltip(tooltip("Fullscreen (F)"))
                            .on_click(cx.listener(|this, _, window, cx| this.toggle_fullscreen(window, cx))),
                    )
                    .child(
                        icon_button("stats", 36.)
                            .child(mpvg_icon("stats", 16.))
                            .tooltip(tooltip("Statistics (Shift+I)"))
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_stats(cx))),
                    )
                    .child(menu)
                    .when(!fullscreen, |d| d.child(window_buttons(window))),
            );
        self.bar_style(bar, true)
    }

    // ── Controls ─────────────────────────────────────────────────────────────

    pub fn render_controls(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let show_hours = self.duration >= 3600.;
        let shown = self.seek_drag.unwrap_or(self.position);
        let (current, total) = if self.has_video && self.duration > 0. {
            let total = if self.config.time_remaining_mode {
                format!("-{}", format_time(self.duration - shown, show_hours))
            } else {
                format!(" {}", format_time(self.duration, show_hours))
            };
            (format_time(shown, show_hours), total)
        } else {
            ("00:00".to_string(), " 00:00".to_string())
        };
        let time_label = |text: String| {
            div()
                .flex_none()
                .mx(px(8.))
                .font_family(fluent::mono_font())
                .font_weight(FontWeight::BOLD)
                .text_size(px(13.))
                .whitespace_nowrap()
                .child(text)
        };
        let volume_icon = if self.muted || self.volume <= 0. {
            "volume-muted"
        } else if self.volume < 34. {
            "volume-low"
        } else if self.volume < 67. {
            "volume-medium"
        } else {
            "volume-high"
        };
        let audio = self.pop_button(Pop::Audio, icon_button("audio", 36.).child(mpvg_icon("audio", 16.)).when(self.popover != Some(Pop::Audio), |d| d.tooltip(tooltip("Audio Track"))), cx);
        let subtitle = self.pop_button(
            Pop::Subtitle,
            icon_button("subtitle", 36.).child(mpvg_icon("subtitles", 16.)).when(self.popover != Some(Pop::Subtitle), |d| d.tooltip(tooltip("Subtitles"))),
            cx,
        );
        let volume = self.pop_button(
            Pop::Volume,
            icon_button("volume", 36.)
                .child(mpvg_icon(volume_icon, 16.))
                .when(self.popover != Some(Pop::Volume), |d| d.tooltip(tooltip("Volume")))
                .on_mouse_down(
                    MouseButton::Right,
                    cx.listener(|this, _: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        this.toggle_mute(cx);
                    }),
                )
                .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                    cx.stop_propagation();
                    let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                    if dy != 0. {
                        this.change_volume(if dy > 0. { 2. } else { -2. }, cx);
                    }
                })),
            cx,
        );
        let bar = div()
            .id("controls")
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(CONTROLS_H))
            .flex()
            .items_center()
            .gap(px(2.))
            .on_hover(cx.listener(|this, hovered: &bool, _, _| this.over_controls = *hovered))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.close_popover(cx);
                }),
            )
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .child(
                icon_button("seek-back", 36.)
                    .child(mpvg_icon("seek-backward", 16.))
                    .tooltip(tooltip("Back 5 s (←)"))
                    .on_click(cx.listener(|this, _, _, cx| this.seek_relative(-5., cx))),
            )
            .child(
                icon_button("play", 36.)
                    .child(mpvg_icon(if self.paused || !self.has_video { "play" } else { "pause" }, 16.))
                    .tooltip(tooltip("Play / Pause (Space)"))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_playback(cx))),
            )
            .child(
                icon_button("stop", 36.)
                    .child(mpvg_icon("stop", 16.))
                    .tooltip(tooltip("Stop"))
                    .on_click(cx.listener(|this, _, window, cx| this.stop(window, cx))),
            )
            .child(
                icon_button("seek-fwd", 36.)
                    .child(mpvg_icon("seek-forward", 16.))
                    .tooltip(tooltip("Forward 5 s (→)"))
                    .on_click(cx.listener(|this, _, _, cx| this.seek_relative(5., cx))),
            )
            .child(time_label(current).ml(px(16.)))
            .child(self.render_seekbar(cx))
            .child(
                div()
                    .id("total-time")
                    .occlude()
                    .cursor_pointer()
                    .child(time_label(total))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.config.time_remaining_mode = !this.config.time_remaining_mode;
                        this.save_config();
                        cx.notify();
                    })),
            )
            .child(div().w(px(8.)))
            .child(audio)
            .child(subtitle)
            .child(volume);
        self.bar_style(bar, false)
    }

    fn render_seekbar(&mut self, cx: &mut Context<Self>) -> impl IntoElement {
        let enabled = self.has_video && self.duration > 0.;
        let duration = self.duration.max(0.001);
        let fraction = if enabled { (self.seek_drag.unwrap_or(self.position) / duration).clamp(0., 1.) as f32 } else { 0. };
        let marks: Vec<f32> = if enabled {
            self.chapters.iter().filter(|c| c.time > 0. && c.time < duration).map(|c| (c.time / duration) as f32).collect()
        } else {
            Vec::new()
        };
        let edge = self.config.edge_to_edge_bars;
        let bounds = self.seek_bounds.clone();
        div()
            .id("seekbar")
            .occlude()
            .flex_1()
            .min_w(px(60.))
            .h(px(32.))
            .mx(px(8.))
            .relative()
            .when(enabled, |d| d.cursor_pointer())
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.close_popover(cx);
                    if enabled {
                        this.seek_drag_to(e.position.x, cx);
                    }
                }),
            )
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if enabled {
                    this.seek_hover_at(e.position.x, cx);
                }
            }))
            .on_hover(cx.listener(|this, hovered: &bool, _, cx| {
                if !*hovered && this.seek_drag.is_none() {
                    this.seek_hover = None;
                    this.thumbs.reset();
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    move |b, _, _| bounds.set(Some(b)),
                    move |b, _, window, _| {
                        let y = b.center().y;
                        let (l, r) = (b.left() + px(KNOB / 2.), b.right() - px(KNOB / 2.));
                        let x = l + (r - l) * fraction;
                        let track = |from: Pixels, to: Pixels| {
                            Bounds::from_corners(point(from, y - px(TRACK_H / 2.)), point(to, y + px(TRACK_H / 2.)))
                        };
                        window.paint_quad(fill(track(l, r), white(0.2)).corner_radii(px(1.)));
                        if enabled {
                            window.paint_quad(fill(track(l, x), white(1.)).corner_radii(px(1.)));
                        }
                        // Chapter marks above the track (golden, Linux: rgba(255,193,7,.7) 3×8)
                        for m in &marks {
                            let mx = l + (r - l) * *m;
                            let mark = Bounds::from_corners(point(mx - px(1.5), y - px(13.)), point(mx + px(1.5), y - px(5.)));
                            if edge {
                                window.paint_quad(fill(mark.dilate(px(1.)), black(0.5)).corner_radii(px(1.)));
                            }
                            window.paint_quad(fill(mark, hsla(45. / 360., 1., 0.51, 0.7)));
                        }
                        if enabled {
                            let knob = Bounds::centered_at(point(x, y), size(px(KNOB), px(KNOB)));
                            window.paint_quad(fill(knob.dilate(px(1.)), black(0.25)).corner_radii(px(KNOB / 2. + 1.)));
                            window.paint_quad(fill(knob, white(1.)).corner_radii(px(KNOB / 2.)));
                        }
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }

    /// Time under `x` on the seek bar
    fn seek_time_at(&self, x: Pixels) -> Option<(Pixels, f64)> {
        let b = self.seek_bounds.get()?;
        let (l, r) = (b.left() + px(KNOB / 2.), b.right() - px(KNOB / 2.));
        if r <= l || self.duration <= 0. {
            return None;
        }
        let x = x.max(l).min(r);
        Some((x, ((x - l) / (r - l)) as f64 * self.duration))
    }

    fn seek_hover_at(&mut self, x: Pixels, cx: &mut Context<Self>) {
        if let Some((x, t)) = self.seek_time_at(x) {
            self.seek_hover = Some((x, t));
            self.request_thumbnail(t, cx);
            cx.notify();
        }
    }

    /// Knob dragged / bar pressed at `x`: keyframe seek (exact one on release)
    pub fn seek_drag_to(&mut self, x: Pixels, cx: &mut Context<Self>) {
        let Some((hx, t)) = self.seek_time_at(x) else { return };
        self.seek_drag = Some(t);
        self.seek_hover = Some((hx, t));
        self.request_thumbnail(t, cx);
        self.seek_to(t, false, cx);
    }

    /// Hover preview: thumbnail, chapter (for files with titled chapters, " " before the
    /// first one so the bubble keeps its size), time
    pub fn render_seek_preview(&mut self) -> Option<AnyElement> {
        let (x, t) = self.seek_hover?;
        if !self.controls_visible || !self.has_video || self.popover.is_some() {
            return None;
        }
        let bar = self.seek_bounds.get()?;
        let titled = self.chapters.iter().any(|c| c.title.is_some());
        let chapter = mpvg_core::tracks::chapter_at(&self.chapters, t)
            .and_then(|c| c.title.clone())
            .map(|t| crate::menus::ellipsize(&t, CHAPTER_CHARS))
            .unwrap_or_else(|| " ".into());
        let image = self.thumbs.image.clone();
        let content = div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(4.))
            .child(
                div()
                    .w(px(THUMB_BOX.0))
                    .h(px(THUMB_BOX.1))
                    .rounded(px(4.))
                    .overflow_hidden()
                    .bg(black(0.4))
                    .when_some(image, |d, img| d.child(img_element(img))),
            )
            .when(titled, |d| d.child(div().font_weight(FontWeight::BOLD).text_size(px(12.)).child(chapter)))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(12.))
                    .child(format_time(t, self.duration >= 3600.)),
            );
        let tip = point(x, bar.center().y - px(PREVIEW_GAP));
        Some(bubble_at("seek-preview", tip, false, 0.85, px(10000.), content.into_any_element()))
    }

    // ── Volume OSD, welcome page ─────────────────────────────────────────────

    /// "Volume: N%" / "Muted" top right for a second (Linux: volume_osd label)
    pub fn render_volume_osd(&self) -> Option<AnyElement> {
        self.volume_osd?;
        let text = if self.muted || self.volume <= 0. { "Muted".to_string() } else { format!("Volume: {:.0}%", self.volume) };
        Some(
            div()
                .absolute()
                .top(px(90.))
                .right(px(40.))
                .px(px(16.))
                .py(px(8.))
                .rounded(px(10.))
                .bg(black(0.7))
                .font_weight(FontWeight::BOLD)
                .text_size(px(18.))
                .child(text)
                .into_any_element(),
        )
    }

    /// No video: AdwStatusPage "Welcome to MPVg"
    pub fn render_status_page(&self) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(12.))
            .child(img(crate::assets::app_icon()).size(px(128.)).mb(px(12.)))
            .child(div().text_size(px(32.)).font_weight(FontWeight::EXTRA_BOLD).child("Welcome to MPVg"))
            .child(
                div()
                    .text_color(white(0.8))
                    .child(match &self.video_error {
                        Some(e) => format!("Video playback is not available: {e}"),
                        None => "Press Open or drag your video file here.".to_string(),
                    }),
            )
    }
}

/// Thumbnail scaled to fit the preview box
fn img_element(image: std::sync::Arc<RenderImage>) -> impl IntoElement {
    img(ImageSource::Render(image)).size_full().object_fit(ObjectFit::Contain)
}

/// Minimize / maximize / close. Windows: the system handles them (snap layouts on
/// maximize); Linux development build: GPUI calls. Round hover like the GTK version.
fn window_buttons(window: &Window) -> impl IntoElement {
    use gpui_kit::component::{Icon, IconName, Sizable as _};
    let maximized = window.is_maximized();
    let button = |id: &'static str, icon: IconName, area: WindowControlArea| {
        div()
            .id(id)
            .occlude()
            .size(px(36.))
            .flex()
            .items_center()
            .justify_center()
            .group(id)
            .when(cfg!(windows), |d| d.window_control_area(area))
            .when(cfg!(not(windows)), |d| {
                d.on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    match area {
                        WindowControlArea::Min => window.minimize_window(),
                        WindowControlArea::Max => window.zoom_window(),
                        _ => window.remove_window(),
                    }
                })
            })
            .child(
                div()
                    .size(px(24.))
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(white(0.1))
                    .group_hover(id, |s| s.bg(white(0.25)))
                    .child(Icon::new(icon).xsmall().text_color(white(1.))),
            )
    };
    div()
        .flex()
        .items_center()
        .gap(px(6.))
        .ml(px(6.))
        .child(button("win-min", IconName::WindowMinimize, WindowControlArea::Min))
        .child(button(
            "win-max",
            if maximized { IconName::WindowRestore } else { IconName::WindowMaximize },
            WindowControlArea::Max,
        ))
        .child(button("win-close", IconName::WindowClose, WindowControlArea::Close))
}
