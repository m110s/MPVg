//! Contents of the small popovers: audio and subtitle tracks, volume, the main menu —
//! and the row / separator / label pieces the list popovers share.

use crate::AppView;
use crate::browse::scroll_list;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mpvg_core::tracks::track_label;

/// Row hover / pressed (Linux: listbox rows and track rows in popovers)
pub const HOVER: f32 = 0.1;
pub const PRESSED: f32 = 0.15;
/// Track names are ellipsized at this many characters (Linux: 26)
const TRACK_CHARS: usize = 26;
/// Track lists scroll when the popover reaches its height limit (`bubble_at`)
const TRACKS_MAX_HEIGHT: f32 = 450.;

pub fn white(alpha: f32) -> Hsla {
    hsla(0., 0., 1., alpha)
}

/// Icon from the embedded MPVg set (`data/icons/…/mpvg-<name>-symbolic.svg`)
pub fn mpvg_icon(name: &str, size: f32) -> Svg {
    svg().path(SharedString::from(format!("mpvg/{name}.svg"))).size(px(size)).flex_none().text_color(white(1.))
}

/// Lucide icon from GPUI Kit's assets
pub fn lucide(name: &str, size: f32) -> Svg {
    svg().path(SharedString::from(format!("icons/{name}.svg"))).size(px(size)).flex_none().text_color(white(1.))
}

pub fn separator() -> Div {
    div().h(px(1.)).mx(px(6.)).my(px(4.)).bg(white(0.1))
}

/// Clickable popover row
pub fn row(id: impl Into<ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(8.))
        .py(px(6.))
        .rounded(px(6.))
        .cursor_pointer()
        .hover(|s| s.bg(white(HOVER)))
        .active(|s| s.bg(white(PRESSED)))
}

/// Dim placeholder ("No audio tracks", "No recent files")
pub fn empty_label(text: impl Into<SharedString>) -> Div {
    div().px(px(12.)).py(px(10.)).text_color(white(0.55)).child(text.into())
}

pub fn ellipsize(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        text.to_string()
    } else {
        let cut: String = text.chars().take(max.saturating_sub(1)).collect();
        format!("{}…", cut.trim_end())
    }
}

/// Radio indicator of a track row (Linux: CheckButton in a group)
fn radio(selected: bool) -> Div {
    div()
        .size(px(16.))
        .flex_none()
        .rounded_full()
        .border_1()
        .border_color(white(if selected { 0.9 } else { 0.35 }))
        .bg(if selected { white(0.9) } else { hsla(0., 0., 0., 0.3) })
        .flex()
        .items_center()
        .justify_center()
        .when(selected, |d| d.child(div().size(px(6.)).rounded_full().bg(hsla(0., 0., 0., 0.85))))
}

/// Whole row clickable: radio + bold label (ellipsized, full name as tooltip)
fn track_row(id: impl Into<ElementId>, label: String, tooltip: Option<String>, selected: bool) -> Stateful<Div> {
    let shown = ellipsize(&label, TRACK_CHARS);
    let tip = tooltip.or_else(|| (shown != label).then(|| label.clone()));
    row(id)
        .child(radio(selected))
        .child(div().font_weight(FontWeight::BOLD).whitespace_nowrap().child(shown))
        .when_some(tip, |d, tip| d.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
}

impl AppView {
    pub fn render_audio_popover(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.has_video || self.audio_tracks.is_empty() {
            return empty_label("No audio tracks").into_any_element();
        }
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w(px(160.))
            .child(scroll_list("audio-tracks", TRACKS_MAX_HEIGHT).children(self.audio_tracks.iter().map(|t| {
                let id = t.id;
                track_row(("audio", id as u64), track_label(t), t.external_filename.clone(), t.selected)
                    .on_click(cx.listener(move |this, _, _, cx| this.select_audio_track(id, cx)))
            })))
            .into_any_element()
    }

    pub fn render_subtitle_popover(&mut self, cx: &mut Context<Self>) -> AnyElement {
        if !self.has_video {
            return empty_label("No subtitle tracks").into_any_element();
        }
        let none_selected = !self.sub_tracks.iter().any(|t| t.selected);
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w(px(160.))
            .child(
                track_row("sub-off", "Disabled".into(), None, none_selected)
                    .on_click(cx.listener(|this, _, _, cx| this.select_subtitle_track(0, cx))),
            )
            .child(separator())
            .child(
                row("sub-load")
                    .child(lucide("folder-open", 16.))
                    .child(div().font_weight(FontWeight::BOLD).child("Load"))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_popover(cx);
                        this.pick_subtitle(window, cx)
                    })),
            )
            .when(!self.sub_tracks.is_empty(), |d| d.child(separator()))
            .child(scroll_list("sub-tracks", TRACKS_MAX_HEIGHT).children(self.sub_tracks.iter().map(|t| {
                let id = t.id;
                track_row(("sub", id as u64), track_label(t), t.external_filename.clone(), t.selected)
                    .on_click(cx.listener(move |this, _, _, cx| this.select_subtitle_track(id, cx)))
            })))
            .into_any_element()
    }

    /// Percentage, vertical slider, mute button (Linux: Nov 2026 volume popover)
    pub fn render_volume_popover(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let fraction = (self.volume / 100.).clamp(0., 1.) as f32;
        let bounds = self.volume_bounds.clone();
        let slider = div()
            .id("volume-slider")
            .w(px(36.))
            .h(px(140.))
            .relative()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.volume_drag = true;
                    this.volume_from_y(e.position.y, cx);
                }),
            )
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _, cx| {
                cx.stop_propagation();
                let dy = f32::from(e.delta.pixel_delta(px(20.)).y);
                if dy != 0. {
                    this.change_volume(if dy > 0. { 2. } else { -2. }, cx);
                }
            }))
            .child(
                canvas(
                    move |b, _, _| bounds.set(Some(b)),
                    move |b, _, window, _| {
                        // Track 4 px wide, white part from the bottom, 16 px knob
                        let cx_ = b.center().x;
                        let (top, bottom) = (b.top() + px(8.), b.bottom() - px(8.));
                        let len = bottom - top;
                        let knob_y = bottom - len * fraction;
                        window.paint_quad(fill(Bounds::from_corners(point(cx_ - px(2.), top), point(cx_ + px(2.), bottom)), white(0.2)).corner_radii(px(2.)));
                        window.paint_quad(fill(Bounds::from_corners(point(cx_ - px(2.), knob_y), point(cx_ + px(2.), bottom)), white(1.)).corner_radii(px(2.)));
                        let knob = Bounds::centered_at(point(cx_, knob_y), size(px(16.), px(16.)));
                        window.paint_quad(fill(knob, white(1.)).corner_radii(px(8.)));
                    },
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            );
        let mute_icon = if self.muted { "volume-muted" } else { "volume-high" };
        div()
            .flex()
            .flex_col()
            .items_center()
            .gap(px(6.))
            .px(px(4.))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .font_family(crate::fluent::mono_font())
                    .child(format!("{:.0}%", self.volume)),
            )
            .child(slider)
            .child(
                row("mute")
                    .justify_center()
                    .when(self.muted, |d| d.bg(white(0.15)))
                    .child(mpvg_icon(mute_icon, 16.))
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_mute(cx))),
            )
            .into_any_element()
    }

    fn volume_from_y(&mut self, y: Pixels, cx: &mut Context<Self>) {
        let Some(b) = self.volume_bounds.get() else { return };
        let (top, bottom) = (b.top() + px(8.), b.bottom() - px(8.));
        let f = ((bottom - y) / (bottom - top)).clamp(0., 1.);
        self.set_volume(f as f64 * 100., cx);
    }

    /// Left button held, mouse moved (anywhere in the window): seek / volume drags
    pub fn on_drag_move(&mut self, position: Point<Pixels>, pressed: bool, cx: &mut Context<Self>) {
        if !pressed {
            self.end_drags(cx);
            return;
        }
        if self.volume_drag {
            self.volume_from_y(position.y, cx);
        }
        if self.seek_drag.is_some() {
            self.seek_drag_to(position.x, cx);
        }
    }

    /// Mouse moves anywhere in the window (also over the bars and popovers, which hide
    /// the root view from the pointer): activity for auto-hide, and while the seek bar
    /// or the volume slider is dragged, the drag (even outside the slider) and its end
    pub fn pointer_capture(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let this = cx.entity().downgrade();
        let dragging = self.seek_drag.is_some() || self.volume_drag;
        canvas(
            |_, _, _| {},
            move |_, _, window, _| {
                let t = this.clone();
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase != DispatchPhase::Capture {
                        return;
                    }
                    let _ = t.update(cx, |this, cx| {
                        this.on_mouse_activity(e.position, cx);
                        if this.seek_drag.is_some() || this.volume_drag {
                            this.on_drag_move(e.position, e.pressed_button == Some(MouseButton::Left), cx);
                        }
                    });
                });
                if dragging {
                    let t = this.clone();
                    window.on_mouse_event(move |e: &MouseUpEvent, phase, _, cx| {
                        if phase == DispatchPhase::Capture && e.button == MouseButton::Left {
                            let _ = t.update(cx, |this, cx| this.end_drags(cx));
                        }
                    });
                }
            },
        )
        .absolute()
        .size_0()
    }

    pub fn end_drags(&mut self, cx: &mut Context<Self>) {
        self.volume_drag = false;
        if let Some(t) = self.seek_drag.take() {
            // Release: one exact seek to where the knob is
            self.seek_to(t, true, cx);
        }
    }
}

/// Hamburger menu: Shortcuts, Settings, About
pub fn render_menu(cx: &mut Context<AppView>) -> AnyElement {
    use crate::settings::Page;
    let item = |id: &'static str, label: &'static str, action: fn(&mut AppView, &mut Window, &mut Context<AppView>)| {
        row(id)
            .min_w(px(180.))
            .child(div().font_weight(FontWeight::BOLD).child(label))
            .on_click(cx.listener(move |this, _, window, cx| {
                this.close_popover(cx);
                action(this, window, cx);
            }))
    };
    div()
        .flex()
        .flex_col()
        .child(item("menu-shortcuts", "Keyboard Shortcuts", |this, w, cx| this.open_settings(Some(Page::Shortcuts), w, cx)))
        .child(separator())
        .child(item("menu-settings", "Settings", |this, w, cx| this.open_settings(None, w, cx)))
        .child(item("menu-about", "About MPVg", |this, w, cx| this.open_settings(Some(Page::About), w, cx)))
        .into_any_element()
}
