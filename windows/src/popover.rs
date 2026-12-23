//! MPVg popovers: a translucent black bubble with an arrow pointing at its button
//! (Linux: GtkPopover with the MPVg CSS — background `popover_opacity`, 1 px white
//! border, 12 px corners, arrow and body one shape).
//!
//! One popover at a time (`AppView::popover`): a button opens its popover on mouse
//! down and closes it when it is already open; a click anywhere else closes it
//! (the root view's mouse down — the bubble stops its own clicks).

use crate::{AppView, menus};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Pop {
    Open,
    Dlna,
    Recent,
    Menu,
    Audio,
    Subtitle,
    Volume,
}

impl Pop {
    /// Header popovers open downwards, the controls' ones upwards
    pub fn below(self) -> bool {
        matches!(self, Pop::Open | Pop::Dlna | Pop::Recent | Pop::Menu)
    }

    /// Popovers with a search field (focus goes back to the player when they close)
    fn has_input(self) -> bool {
        matches!(self, Pop::Open | Pop::Dlna | Pop::Recent)
    }
}

pub const ARROW_H: f32 = 9.;
const ARROW_W: f32 = 20.;
const RADIUS: f32 = 12.;
/// Gap between the button and the arrow's tip (Linux: offset 5)
const GAP: f32 = 5.;
/// Distance kept from the window's edges
const MARGIN: f32 = 8.;
/// Tallest popover (Linux: ScrolledWindow max-content-height 450)
const MAX_HEIGHT: f32 = 450.;

/// Rounded rectangle with the arrow on top (`below`) or at the bottom, the tip at `tip_x`
fn paint_bubble(window: &mut Window, b: Bounds<Pixels>, below: bool, tip_x: f32, fill: bool, color: Hsla) {
    // The stroke runs through pixel centers
    let inset = if fill { 0. } else { 0.5 };
    let l = f32::from(b.left()) + inset;
    let r = f32::from(b.right()) - inset;
    let (top, bottom) = if below {
        (f32::from(b.top()) + ARROW_H + inset, f32::from(b.bottom()) - inset)
    } else {
        (f32::from(b.top()) + inset, f32::from(b.bottom()) - ARROW_H - inset)
    };
    let rad = RADIUS.min((r - l) / 2.).min((bottom - top) / 2.);
    let half = ARROW_W / 2.;
    let ax = tip_x.clamp(l + rad + half, (r - rad - half).max(l + rad + half));
    let p = |x: f32, y: f32| point(px(x), px(y));
    let mut path = if fill { PathBuilder::fill() } else { PathBuilder::stroke(px(1.)) };
    path.move_to(p(l + rad, top));
    if below {
        path.line_to(p(ax - half, top));
        path.line_to(p(ax, top - ARROW_H));
        path.line_to(p(ax + half, top));
    }
    path.line_to(p(r - rad, top));
    path.curve_to(p(r, top + rad), p(r, top));
    path.line_to(p(r, bottom - rad));
    path.curve_to(p(r - rad, bottom), p(r, bottom));
    if !below {
        path.line_to(p(ax + half, bottom));
        path.line_to(p(ax, bottom + ARROW_H));
        path.line_to(p(ax - half, bottom));
    }
    path.line_to(p(l + rad, bottom));
    path.curve_to(p(l, bottom - rad), p(l, bottom));
    path.line_to(p(l, top + rad));
    path.curve_to(p(l + rad, top), p(l, top));
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// The bubble behind popover content: `tip_x` in window coordinates
pub fn bubble(below: bool, tip_x: Pixels, opacity: f32) -> impl IntoElement {
    let border = (opacity * 0.38).min(0.25);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            paint_bubble(window, bounds, below, f32::from(tip_x), true, hsla(0., 0., 0., opacity));
            paint_bubble(window, bounds, below, f32::from(tip_x), false, hsla(0., 0., 1., border));
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// Content of a bubble at `tip` (the arrow's point): padding for the arrow, clicks
/// and scrolling stay inside. `max_h` limits the body (without the arrow); the content
/// is a flex column whose list part shrinks and scrolls.
pub fn bubble_at(id: &'static str, tip: Point<Pixels>, below: bool, opacity: f32, max_h: Pixels, content: AnyElement) -> AnyElement {
    let body = div()
        .id(id)
        .occlude()
        .relative()
        .when(below, |d| d.pt(px(ARROW_H)))
        .when(!below, |d| d.pb(px(ARROW_H)))
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
        .on_scroll(|_, _, cx| cx.stop_propagation())
        .child(bubble(below, tip.x, opacity))
        .child(
            div()
                .relative()
                .p(px(6.))
                .max_h(max_h)
                .flex()
                .flex_col()
                .text_color(rgb(0xffffff))
                .child(content),
        );
    deferred(
        anchored()
            .position(tip)
            .anchor(if below { Anchor::TopCenter } else { Anchor::BottomCenter })
            .snap_to_window_with_margin(px(MARGIN))
            .child(body),
    )
    .with_priority(1)
    .into_any_element()
}

impl AppView {
    pub fn toggle_popover(&mut self, pop: Pop, window: &mut Window, cx: &mut Context<Self>) {
        if self.popover == Some(pop) {
            self.close_popover(cx);
            return;
        }
        self.close_popover(cx);
        // Switching from a popover with a search field: its "focus back to the player"
        // must not take the focus from the new popover's search field
        if pop.has_input() {
            self.refocus = false;
        }
        self.popover = Some(pop);
        self.show_controls(cx);
        match pop {
            Pop::Open => self.on_open_popover_shown(window, cx),
            Pop::Recent => self.on_recent_popover_shown(window, cx),
            Pop::Dlna => self.on_dlna_popover_shown(window, cx),
            _ => {}
        }
        cx.notify();
    }

    pub fn close_popover(&mut self, cx: &mut Context<Self>) {
        let Some(pop) = self.popover.take() else { return };
        if pop == Pop::Dlna {
            self.dlna.on_closed();
        }
        if pop.has_input() {
            self.refocus = true;
        }
        cx.notify();
    }

    /// A button that opens `pop`: toggles on mouse down, records its bounds (the arrow
    /// points at its center)
    pub fn pop_button(&self, pop: Pop, button: Stateful<Div>, cx: &mut Context<Self>) -> Stateful<Div> {
        let anchors = self.anchors.clone();
        button
            .relative()
            .when(self.popover == Some(pop), |d| d.bg(hsla(0., 0., 1., 0.15)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    this.toggle_popover(pop, window, cx);
                }),
            )
            .child(
                canvas(
                    move |bounds, _, _| {
                        anchors.borrow_mut().insert(pop, bounds);
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
            )
    }

    pub fn render_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let pop = self.popover?;
        if !self.controls_visible {
            return None;
        }
        let anchor = *self.anchors.borrow().get(&pop)?;
        let below = pop.below();
        let content = match pop {
            Pop::Open => self.render_open_popover(window, cx),
            Pop::Recent => self.render_recent_popover(window, cx),
            Pop::Dlna => self.render_dlna_popover(window, cx),
            Pop::Menu => menus::render_menu(cx),
            Pop::Audio => self.render_audio_popover(cx),
            Pop::Subtitle => self.render_subtitle_popover(cx),
            Pop::Volume => self.render_volume_popover(cx),
        };
        let c = anchor.center();
        let tip = if below { point(c.x, anchor.bottom() + px(GAP)) } else { point(c.x, anchor.top() - px(GAP)) };
        let opacity = self.config.popover_opacity.clamp(30, 100) as f32 / 100.;
        // Room between the arrow's tip and the window edge on the popover's side
        let room = if below { window.viewport_size().height - tip.y } else { tip.y };
        let max_h = (room - px(MARGIN + ARROW_H)).min(px(MAX_HEIGHT)).max(px(120.));
        Some(bubble_at("popover", tip, below, opacity, max_h, content))
    }
}
