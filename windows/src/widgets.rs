//! Fluent-style building blocks.

use crate::fluent::{Fluent, s};
use gpui_kit::component::menu::{PopupMenu, PopupMenuItem};
use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

/// Tooltip of an element with an id
pub trait Tip: Sized {
    fn tip(self, text: impl Into<SharedString>) -> Self;
}

impl<E: StatefulInteractiveElement> Tip for E {
    fn tip(self, text: impl Into<SharedString>) -> Self {
        let text: SharedString = text.into();
        self.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(text.clone()).build(window, cx))
    }
}

/// Every notification goes through here: thin accent border (red for errors) and
/// rounded corners. The place stays GPUI Kit's own (top right), clear of the buttons below.
pub fn notify(note: Notification, error: bool, window: &mut Window, cx: &mut App) {
    let f = crate::fluent::fluent(cx);
    let edge = if error { f.critical } else { f.accent };
    let note = note.border_color(edge).rounded(px(8.));
    // Deferred: at startup (file from the command line) the window has no Root yet
    window.defer(cx, move |window, cx| window.push_notification(note, cx));
}

/// Menu item with 14 px text and a taller row, like the menus of Windows 11.
///
/// gpui-component draws item labels with `text_sm` (12.25 px at a 14 px rem) and that
/// cannot be changed from outside, so the label is an element of its own. Behaves like
/// `PopupMenuItem::new`: `.on_click()`, `.disabled()`, `.checked()`.
pub fn menu_item(label: impl Into<SharedString>) -> PopupMenuItem {
    let label: SharedString = label.into();
    let text = label.clone();
    PopupMenuItem::element(move |_, _| {
        div().text_size(s(14.)).py(s(4.)).whitespace_nowrap().child(text.clone())
    })
    .accessibility_label(label)
}

/// Text field with a thin accent border when focused (instead of the thick focus ring
/// of GPUI Kit)
pub fn text_input(
    state: &Entity<gpui_kit::component::input::InputState>,
    f: &Fluent,
    window: &Window,
    cx: &App,
) -> gpui_kit::component::input::Input {
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    gpui_kit::component::input::Input::new(state)
        .focus_bordered(false)
        .when(focused, |i| i.border_color(f.accent))
}

// ── Menus with a shadow (Windows 11) ───────────────────────────────────────────

/// Menu shadow like a Windows 11 flyout (CSS ~ `0 8px 16px`; blur sigma here = half the
/// CSS value). GPUI Kit menus have only a thin 2–3 px shadow; this one goes under it and
/// lifts the menu off the window.
pub fn menu_shadow(f: &Fluent) -> Vec<BoxShadow> {
    let (wide, near) = if f.dark { (0.5, 0.3) } else { (0.2, 0.1) };
    vec![
        BoxShadow::new(px(0.), px(8.), hsla(0., 0., 0., wide)).blur_radius(px(8.)),
        BoxShadow::new(px(0.), px(2.), hsla(0., 0., 0., near)).blur_radius(px(2.)),
    ]
}

/// Menu corner radius (GPUI Kit: `theme.radius`, at most 8 px) — the shadow has to follow the edge
pub fn menu_radius(cx: &App) -> Pixels {
    use gpui_kit::component::ActiveTheme as _;
    cx.theme().radius.min(px(8.))
}

/// Drop-down menu (like `dropdown_menu_with_anchor`) with the [`menu_shadow`] shadow.
/// Same behaviour: the menu is built when opened and closes after a click on an item.
pub fn shadow_dropdown(
    id: impl Into<SharedString>,
    anchor: Anchor,
    trigger: gpui_kit::component::button::Button,
    f: &Fluent,
    window: &mut Window,
    cx: &mut App,
    builder: impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static,
) -> gpui_kit::component::popover::Popover {
    let id: SharedString = id.into();
    let builder = Rc::new(builder);
    let menu_state = window.use_keyed_state(SharedString::from(format!("{id}-menu")), cx, |_, _| None::<Entity<PopupMenu>>);
    gpui_kit::component::popover::Popover::new(id)
        .appearance(false)
        .overlay_closable(false)
        .trigger(trigger)
        .anchor(anchor)
        .rounded(menu_radius(cx))
        .shadow(menu_shadow(f))
        .content(move |_, window, cx| {
            if let Some(menu) = menu_state.read(cx).clone() {
                return menu;
            }
            let builder = builder.clone();
            let menu = PopupMenu::build(window, cx, move |menu, window, cx| builder(menu, window, cx));
            menu.focus_handle(cx).focus(window, cx);
            // Weak: the menu lives in menu_state, a strong reference would make a cycle
            let popover = cx.entity().downgrade();
            let state = menu_state.downgrade();
            window
                .subscribe(&menu, cx, move |_, _: &DismissEvent, window, cx| {
                    if let Some(popover) = popover.upgrade() {
                        popover.update(cx, |p, cx| p.dismiss(window, cx));
                    }
                    let _ = state.update(cx, |s, _| *s = None);
                })
                .detach();
            menu_state.update(cx, |s, _| *s = Some(menu.clone()));
            menu
        })
}
