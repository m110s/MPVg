//! Fluent-style building blocks of the dialogs (Preferences, Shortcuts, About).

use crate::fluent::{Fluent, glyph, s};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::component::{WindowExt as _, notification::Notification};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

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

/// Card (like Adwaita .card in the Linux version: 12 px corners, 1 px border).
pub fn card(f: &Fluent) -> Div {
    div()
        .rounded(px(12.))
        .border_1()
        .border_color(f.stroke)
        .bg(f.card)
}

/// WinUI: how long the selection pill stretches (ComboBoxItemScaleAnimationDuration)
const PILL_DURATION: std::time::Duration = std::time::Duration::from_millis(167);

/// Accent pill under the selected item (WinUI SelectorBarItemPill): 3 px high, stretches
/// from 4 to 16 px when selected. `key` differs per selection, so the animation starts
/// again when the selection changes.
fn selection_pill(f: &Fluent, key: String) -> impl IntoElement {
    div()
        .absolute()
        .bottom(px(2.))
        .left_0()
        .right_0()
        .flex()
        .justify_center()
        .child(
            div().h(px(3.)).rounded_full().bg(f.accent).with_animation(
                ElementId::Name(key.into()),
                Animation::new(PILL_DURATION).with_easing(ease_out_quint()),
                |d, delta| d.w(s(4. + 12. * delta)),
            ),
        )
}

/// Top of a dialog with pages (Preferences): the title and the tabs as folders on one
/// surface that slowly darkens from the dialog's own color at the top to the line under
/// the tabs, so the strip has no upper edge. The selected tab has the dialog's color, a
/// border on top and the sides and no line below, so it opens into the page; accent pill
/// under its label. For dialogs on `chrome_solid` with `.pt(px(0.))` and no `.title()`,
/// edge to edge (the dialog adds only its ✕).
pub fn dialog_tabs(
    id: impl Into<SharedString>,
    f: &Fluent,
    title: &str,
    items: &[(char, &str)],
    selected: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let id: SharedString = id.into();
    let on_select = Rc::new(on_select);
    let strip = f.chrome_solid.blend(black().opacity(if f.dark { 0.25 } else { 0.055 }));
    // Dark theme: `stroke` is darker than the background and can't be seen
    let line = if f.dark { white().opacity(0.12) } else { black().opacity(0.12) };
    let hover = f.subtle_hover;
    let tabs = div()
        .relative()
        .w_full()
        .h(s(46.))
        .pt(s(6.))
        .px(s(12.))
        .flex()
        // The line under the strip; the selected tab is drawn over it
        .child(div().absolute().left_0().right_0().bottom_0().h(px(1.)).bg(line))
        .children(items.iter().enumerate().map(|(ix, (ch, label))| {
            let on_select = on_select.clone();
            let is_sel = ix == selected;
            div()
                .id(SharedString::from(format!("{id}-{ix}")))
                .relative()
                .flex_1()
                .h_full()
                .px(s(12.))
                .flex()
                .items_center()
                .justify_center()
                .gap(s(8.))
                .rounded_t(px(8.))
                .cursor_pointer()
                .map(|d| {
                    if is_sel {
                        d.bg(f.chrome_solid)
                            .border_t_1()
                            .border_l_1()
                            .border_r_1()
                            .border_color(line)
                            .text_color(f.text1)
                            .font_weight(FontWeight::SEMIBOLD)
                    } else {
                        d.text_color(f.text2).hover(move |st| st.bg(hover).text_color(f.text1))
                    }
                })
                .child(glyph(*ch))
                .child(label.to_string())
                .when(is_sel, |d| d.child(selection_pill(f, format!("{id}-pill-{ix}"))))
                .on_click(move |_, window, cx| on_select(ix, window, cx))
        }));
    div()
        .w_full()
        .flex_none()
        // The dialog's inner corners (radius 8, border 1)
        .rounded_t(px(7.))
        .bg(linear_gradient(180., linear_color_stop(f.chrome_solid, 0.1), linear_color_stop(strip, 1.)))
        .child(dialog_title(title))
        .child(tabs)
}

/// The title of a dialog without `.title()` (see `dialog_tabs`), same place and size as
/// the component's own; edge to edge
pub fn dialog_title(title: &str) -> Div {
    div()
        .px(px(16.))
        .pt(px(16.))
        .pb(px(8.))
        .text_base()
        .line_height(relative(1.25))
        .font_weight(FontWeight::SEMIBOLD)
        .truncate()
        .child(title.to_string())
}

/// Preferences / dialog row height (Adwaita ActionRow)
pub const ROW_HEIGHT: f32 = 55.;

/// Group with a title (and an optional description / suffix), rows in a card
pub fn group(
    f: &Fluent,
    title: &str,
    description: Option<&str>,
    suffix: Option<AnyElement>,
    rows: Vec<AnyElement>,
    in_card: bool,
) -> Div {
    let count = rows.len();
    let header = div()
        .flex()
        .items_end()
        .gap(s(12.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(s(2.))
                .child(div().font_weight(FontWeight::BOLD).child(title.to_string()))
                .when_some(description, |d, text| d.child(div().text_sm().text_color(f.text2).child(text.to_string()))),
        )
        .when_some(suffix, |d, s| d.child(s));
    let body = if in_card {
        card(f)
            .overflow_hidden()
            .children(rows.into_iter().enumerate().map(|(i, r)| {
                div().when(i + 1 < count, |d| d.border_b_1().border_color(f.divider)).child(r)
            }))
            .into_any_element()
    } else {
        div().flex().flex_col().children(rows).into_any_element()
    };
    div().flex().flex_col().gap(s(12.)).child(header).child(body)
}

pub fn row() -> Div {
    div().min_h(s(ROW_HEIGHT)).pl(s(12.)).pr(s(8.)).flex().items_center().gap(s(12.))
}

pub fn row_title(f: &Fluent, title: &str, subtitle: Option<&str>) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .py(s(6.))
        .flex()
        .flex_col()
        .child(div().child(title.to_string()))
        .when_some(subtitle, |d, sub| d.child(div().text_xs().text_color(f.text2).child(sub.to_string())))
}
