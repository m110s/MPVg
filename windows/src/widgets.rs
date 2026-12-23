//! Fluent-style building blocks of the dialogs (Preferences, Shortcuts, About).

use crate::fluent::{Fluent, glyph, s};
use gpui_kit::component::menu::PopupMenuItem;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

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

/// Dialog tabs (Preferences) like a WinUI SelectorBar stretched to the full width: icon
/// and text without a background; the selected one has primary text and the pill.
pub fn view_switcher(
    id: impl Into<SharedString>,
    f: &Fluent,
    items: &[(char, &str)],
    selected: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let id: SharedString = id.into();
    let on_select = Rc::new(on_select);
    div()
        .w_full()
        .flex()
        .h(s(40.))
        .gap(s(4.))
        .children(items.iter().enumerate().map(|(ix, (ch, label))| {
            let on_select = on_select.clone();
            let is_sel = ix == selected;
            let color = if is_sel { f.text1 } else { f.text2 };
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
                .rounded(px(4.))
                .cursor_pointer()
                .text_color(color)
                .hover(|st| st.bg(f.subtle_hover))
                .child(glyph(*ch).text_color(color))
                .child(label.to_string())
                .when(is_sel, |d| d.child(selection_pill(f, format!("{id}-pill-{ix}"))))
                .on_click(move |_, window, cx| on_select(ix, window, cx))
        }))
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
