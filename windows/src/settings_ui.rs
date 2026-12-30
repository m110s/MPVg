//! Building blocks of the Settings page, as in Windows 11 Settings (WinUI NavigationView and
//! SettingsCard): navigation with search on the left, page title and cards on the right.
//! Nothing here knows what the app does; `settings.rs` has the pages. The same file is in
//! Torrenter, Flacsmith, gSubtitler, MKV Processor and MPVg — change it in all of them.

use crate::fluent::{Fluent, glyph, icon, s};
use crate::widgets::{Tip as _, menu_item, shadow_dropdown, text_input};
use gpui_kit::component::{
    Disableable as _, Sizable as _, TitleBar,
    button::{Button, ButtonVariants as _},
    input::{InputEvent, InputState},
    kbd::Kbd,
    link::Link,
    scroll::ScrollableElement as _,
    switch::Switch,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// From this window width the navigation has labels and the search field; below it is only icons
const WIDE: f32 = 820.;
/// Cards do not get wider than this; in a wider window they stay in the middle, as in Windows Settings
const CONTENT_WIDTH: f32 = 760.;
/// Key context while Settings is open
const CONTEXT: &str = "Settings";
/// Menus with more items than this scroll (fonts)
const LONG_MENU: usize = 14;
const MINUS: char = '\u{E738}';
const GRIPPER: char = '\u{E76F}';

actions!(settings_page, [LeaveSettings, SearchSettings, NextPage, PreviousPage]);

pub fn bind_keys(cx: &mut App) {
    // A focused text field takes Esc and Ctrl+F for itself
    let field = format!("{CONTEXT} > Input");
    for context in [CONTEXT, field.as_str()] {
        cx.bind_keys([
            KeyBinding::new("escape", LeaveSettings, Some(context)),
            KeyBinding::new("ctrl-f", SearchSettings, Some(context)),
            KeyBinding::new("ctrl-pagedown", NextPage, Some(context)),
            KeyBinding::new("ctrl-pageup", PreviousPage, Some(context)),
        ]);
    }
}

fn is_wide(window: &Window) -> bool {
    f32::from(window.viewport_size().width) >= WIDE
}

// ── Cards ────────────────────────────────────────────────────────────────────

/// One option: icon, title, description, its control at the right end. `below`: a wide control
/// under the title. `subs`: options that belong to this one, in the same card.
pub struct Card {
    icon: Option<AnyElement>,
    title: SharedString,
    description: Option<SharedString>,
    error: Option<SharedString>,
    /// More words the search finds it by
    keywords: &'static str,
    control: Option<AnyElement>,
    below: Option<AnyElement>,
    full: Option<AnyElement>,
    subs: Vec<Card>,
    enabled: bool,
    on_click: Option<Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>>,
}

impl Card {
    pub fn new(icon: impl IntoElement, title: impl Into<SharedString>) -> Self {
        Self { icon: Some(icon.into_any_element()), ..Self::plain(title) }
    }

    /// Without an icon: `sub` of another card, or a line of a `compact` section
    pub fn plain(title: impl Into<SharedString>) -> Self {
        Self {
            icon: None,
            title: title.into(),
            description: None,
            error: None,
            keywords: "",
            control: None,
            below: None,
            full: None,
            subs: Vec::new(),
            enabled: true,
            on_click: None,
        }
    }

    pub fn with_icon(mut self, icon: impl IntoElement) -> Self {
        self.icon = Some(icon.into_any_element());
        self
    }

    pub fn about(mut self, text: impl Into<SharedString>) -> Self {
        self.description = Some(text.into());
        self
    }

    pub fn error(mut self, text: Option<String>) -> Self {
        self.error = text.map(Into::into);
        self
    }

    pub fn keywords(mut self, words: &'static str) -> Self {
        self.keywords = words;
        self
    }

    pub fn control(mut self, control: impl IntoElement) -> Self {
        self.control = Some(control.into_any_element());
        self
    }

    pub fn below(mut self, below: impl IntoElement) -> Self {
        self.below = Some(below.into_any_element());
        self
    }

    /// Under the card's own row, from edge to edge (a list)
    pub fn full(mut self, full: impl IntoElement) -> Self {
        self.full = Some(full.into_any_element());
        self
    }

    pub fn sub(mut self, card: Card) -> Self {
        self.subs.push(card);
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    /// The whole row reacts (one of several to choose from)
    pub fn on_click(mut self, on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(on_click));
        self
    }

    /// Every word of the search (lower case) is somewhere in the texts
    fn matches(&self, words: &[String], section: &str) -> bool {
        let mut text = format!("{section} {} {} {}", self.title, self.description.as_deref().unwrap_or_default(), self.keywords);
        for sub in &self.subs {
            text.push_str(&format!(" {} {} {}", sub.title, sub.description.as_deref().unwrap_or_default(), sub.keywords));
        }
        let text = text.to_lowercase();
        words.iter().all(|w| text.contains(w.as_str()))
    }

    fn row(self, f: &Fluent, sub: bool) -> Div {
        // Under the title of the card: padding, icon, gap
        let indent = s(16. + 16. + 16.);
        let hover = f.subtle_hover;
        div()
            .when(!self.enabled, |d| d.opacity(0.5))
            .child(
                div()
                    .id(self.title.clone())
                    .when_some(self.on_click, |d, on_click| d.cursor_pointer().hover(move |d| d.bg(hover)).on_click(on_click))
                    .min_h(s(if sub { 48. } else { 64. }))
                    .py(s(10.))
                    .pr(s(16.))
                    .flex()
                    .items_center()
                    .gap(s(16.))
                    .map(|d| if sub { d.pl(indent) } else { d.pl(s(16.)) })
                    .when_some(self.icon, |d, icon| {
                        d.child(div().flex_none().size(s(16.)).flex().items_center().justify_center().text_color(f.text1).child(icon))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.))
                            .child(div().child(self.title))
                            .when_some(self.description, |d, text| d.child(div().text_xs().text_color(f.text2).child(text)))
                            .when_some(self.error, |d, text| d.child(div().text_xs().text_color(f.critical).child(text))),
                    )
                    .when_some(self.control, |d, control| d.child(div().flex_none().child(control))),
            )
            .when_some(self.below, |d, below| d.child(div().pl(indent).pr(s(16.)).pb(s(16.)).child(below)))
    }

    fn render(mut self, f: &Fluent) -> AnyElement {
        let subs = std::mem::take(&mut self.subs);
        let full = self.full.take();
        surface(f)
            .child(self.row(f, false))
            .children(full.map(|full| div().border_t_1().border_color(f.divider).child(full)))
            .children(subs.into_iter().map(|sub| div().border_t_1().border_color(f.divider).child(sub.row(f, true))))
            .into_any_element()
    }
}

fn surface(f: &Fluent) -> Div {
    div().rounded(px(6.)).border_1().border_color(f.stroke).bg(f.card).overflow_hidden()
}

/// Cards with a heading
pub struct Section {
    title: SharedString,
    cards: Vec<Card>,
    compact: bool,
}

impl Section {
    /// `title` may be empty
    pub fn new(title: impl Into<SharedString>, cards: Vec<Card>) -> Self {
        Self { title: title.into(), cards, compact: false }
    }

    /// Low lines in one card (a list to read, no options)
    pub fn compact(title: impl Into<SharedString>, cards: Vec<Card>) -> Self {
        Self { compact: true, ..Self::new(title, cards) }
    }

    /// Only the cards the search finds; `page` goes in front of the title
    pub fn found(mut self, query: &str, page: &str) -> Option<Self> {
        let words: Vec<String> = query.to_lowercase().split_whitespace().map(str::to_string).collect();
        let place = if self.title.is_empty() { page.to_string() } else { format!("{page} › {}", self.title) };
        self.cards.retain(|c| c.matches(&words, &place));
        self.title = place.into();
        (!self.cards.is_empty()).then_some(self)
    }

    pub fn render(self, f: &Fluent) -> AnyElement {
        let body = if self.compact {
            surface(f)
                .children(self.cards.into_iter().enumerate().map(|(i, card)| {
                    div()
                        .when(i > 0, |d| d.border_t_1().border_color(f.divider))
                        .min_h(s(40.))
                        .px(s(16.))
                        .flex()
                        .items_center()
                        .gap(s(12.))
                        .child(div().flex_1().min_w_0().child(card.title))
                        .when_some(card.control, |d, control| d.child(control))
                }))
                .into_any_element()
        } else {
            div().flex().flex_col().gap(s(4.)).children(self.cards.into_iter().map(|c| c.render(f))).into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(s(8.))
            .when(!self.title.is_empty(), |d| d.child(div().font_weight(FontWeight::SEMIBOLD).child(self.title)))
            .child(body)
            .into_any_element()
    }
}

/// A line above the cards when something concerns the whole page (WinUI InfoBar)
pub fn info_bar(f: &Fluent, text: impl Into<SharedString>, action: Option<AnyElement>) -> AnyElement {
    surface(f)
        .bg(f.attention_bg)
        .min_h(s(48.))
        .px(s(16.))
        .py(s(8.))
        .flex()
        .items_center()
        .gap(s(16.))
        .child(glyph(icon::INFO))
        .child(div().flex_1().min_w_0().child(text.into()))
        .when_some(action, |d, action| d.child(action))
        .into_any_element()
}

// ── Controls ─────────────────────────────────────────────────────────────────

/// Switch with its state in words, as in Windows Settings
pub fn switch(
    id: &'static str,
    on: bool,
    enabled: bool,
    f: &Fluent,
    on_change: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(s(12.))
        .child(div().text_color(f.text1).child(if on { "On" } else { "Off" }))
        .child(Switch::new(id).checked(on).disabled(!enabled).on_click(on_change))
}

/// One of several values: button with an arrow that opens a menu. `current` outside
/// `options` (set in another program) is shown as `other`.
#[allow(clippy::too_many_arguments)]
pub fn choice(
    id: &'static str,
    options: Vec<SharedString>,
    current: Option<usize>,
    other: impl Into<SharedString>,
    enabled: bool,
    f: &Fluent,
    window: &mut Window,
    cx: &mut App,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let label = current.and_then(|ix| options.get(ix).cloned()).unwrap_or(other.into());
    let trigger = Button::new(id).disabled(!enabled).child(
        div()
            .min_w(s(110.))
            .flex()
            .items_center()
            .justify_between()
            .gap(s(12.))
            .text_base()
            .font_weight(FontWeight::NORMAL)
            .child(label)
            .child(crate::fluent::glyph_sized(icon::CHEVRON_DOWN, 10.).text_color(f.text2)),
    );
    let on_select = Rc::new(on_select);
    shadow_dropdown(format!("{id}-menu"), Anchor::TopRight, trigger, f, window, cx, move |mut menu, _, _| {
        menu = menu.min_w(px(150.));
        if options.len() > LONG_MENU {
            menu = menu.max_h(px(420.)).scrollable(true);
        }
        for (ix, label) in options.iter().enumerate() {
            let on_select = on_select.clone();
            menu = menu.item(menu_item(label.clone()).checked(current == Some(ix)).on_click(move |_, window, cx| on_select(ix, window, cx)));
        }
        menu
    })
    .into_any_element()
}

/// Number with − and +. `on_step`: `true` = up
pub fn stepper(
    id: &'static str,
    value: impl Into<SharedString>,
    (down, up): (bool, bool),
    on_step: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Div {
    let on_step = Rc::new(on_step);
    let step = |name: &str, ch: char, enabled: bool, up: bool| {
        let on_step = on_step.clone();
        Button::new(SharedString::from(format!("{id}-{name}")))
            .disabled(!enabled)
            .child(glyph(ch))
            .on_click(move |_, window, cx| on_step(up, window, cx))
    };
    div()
        .flex()
        .items_center()
        .gap(s(4.))
        .child(step("minus", MINUS, down, false))
        .child(div().min_w(s(56.)).px(s(4.)).flex().justify_center().child(value.into()))
        .child(step("plus", icon::ADD, up, true))
}

/// Links under each other at the end of a card
pub fn links(id: &'static str, items: &'static [(&'static str, &'static str)]) -> Div {
    div()
        .flex()
        .flex_col()
        .items_end()
        .gap(s(2.))
        .children(items.iter().enumerate().map(|(i, (name, url))| Link::new((id, i)).href(*url).child(*name)))
}

/// Top of the About page: icon, name, version, what the app is
pub fn about_card(icon: Arc<Image>, name: &'static str, version: &'static str, comments: &'static str, f: &Fluent) -> Card {
    Card::new(div(), "").below(
        div()
            .ml(s(-32.))
            .mt(s(-44.))
            .flex()
            .items_center()
            .gap(s(18.))
            .child(img(icon).size(s(64.)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap(s(2.))
                    .child(div().text_size(s(20.)).font_weight(FontWeight::SEMIBOLD).child(name))
                    .child(div().text_color(f.text2).child(format!("Version {version}")))
                    .child(div().child(comments)),
            ),
    )
}

/// Keys of one action: GPUI notation (`ctrl-shift-a`; several = any of them) or a label (`↑ ↓`)
pub enum Keys {
    Strokes(&'static [&'static str]),
    Label(&'static str),
}

pub type KeySection = (&'static str, &'static [(&'static str, Keys)]);

/// Shortcuts of this page itself, for the list of the app
pub const SETTINGS_KEYS: KeySection = (
    "Settings",
    &[
        ("Search", Keys::Strokes(&["ctrl-f"])),
        ("Next / Previous Page", Keys::Strokes(&["ctrl-pagedown", "ctrl-pageup"])),
        ("Close", Keys::Strokes(&["escape"])),
    ],
);

/// Settings › Keyboard shortcuts
pub fn shortcut_sections(sections: &'static [KeySection]) -> Vec<Section> {
    let keys = |keys: &Keys| {
        let row = div().flex_none().flex().items_center().gap(s(6.));
        match keys {
            Keys::Label(text) => row.child(Kbd::label(*text)),
            Keys::Strokes(strokes) => row.children(strokes.iter().filter_map(|k| Keystroke::parse(k).ok()).map(Kbd::new)),
        }
    };
    sections
        .iter()
        .map(|(title, items)| Section::compact(*title, items.iter().map(|(label, k)| Card::plain(*label).control(keys(k))).collect()))
        .collect()
}

/// Plain button at the end of a card
pub fn button(id: &'static str, label: impl Into<SharedString>) -> Button {
    Button::new(id).label(label).min_w(s(96.)).with_size(gpui_kit::component::Size::Medium)
}

/// “Add” over a list, in the row of its card
pub fn add_button(id: &'static str) -> Button {
    Button::new(id)
        .min_w(s(96.))
        .child(div().flex().items_center().gap(s(8.)).child(crate::fluent::glyph_sized(icon::ADD, 12.)).child("Add"))
}

// ── Lists ────────────────────────────────────────────────────────────────────

#[derive(Clone, Copy)]
pub enum ListChange {
    Move { from: usize, to: usize },
    Remove(usize),
}

/// Rows the user puts in order (drag, or the ⋯ menu; the first one is the default), or
/// just a set of them. For `Card::full`.
pub struct ItemList {
    pub id: &'static str,
    /// Name and what is under it
    pub rows: Vec<(SharedString, SharedString)>,
    pub ordered: bool,
    /// Fewer than this can't stay
    pub min_len: usize,
    /// In place of the rows when there are none
    pub empty: &'static str,
    /// Scroll the page to the last row (just added)
    pub reveal: Option<ScrollHandle>,
}

/// Row being dragged
#[derive(Clone)]
struct DraggedRow {
    list: &'static str,
    from: usize,
    title: SharedString,
}

impl Render for DraggedRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let f = crate::fluent::fluent(cx).clone();
        surface(&f)
            .shadow_md()
            .px(s(12.))
            .py(s(8.))
            .font_family(crate::fluent::ui_font())
            .text_color(f.text1)
            .flex()
            .items_center()
            .gap(s(8.))
            .child(glyph(GRIPPER).text_color(f.text2))
            .child(self.title.clone())
    }
}

impl ItemList {
    pub fn render(
        self,
        f: &Fluent,
        window: &mut Window,
        cx: &mut App,
        on_change: impl Fn(ListChange, &mut Window, &mut App) + 'static,
    ) -> Div {
        let Self { id: list, rows, ordered, min_len, empty, reveal } = self;
        let count = rows.len();
        if count == 0 {
            return div().py(s(14.)).px(s(48.)).text_color(f.text2).child(empty);
        }
        let on_change: Rc<dyn Fn(ListChange, &mut Window, &mut App)> = Rc::new(on_change);
        // A few rows above the last one, so that it is not alone at the edge
        let anchor = reveal.map(ScrollAnchor::for_handle);
        if let Some(anchor) = &anchor {
            anchor.scroll_to(window, cx);
        }
        let anchor_row = count.saturating_sub(6);
        let mut body = div();
        for (ix, (title, detail)) in rows.into_iter().enumerate() {
            let drop_color = f.accent.opacity(0.12);
            let end = if ordered {
                let menu_change = on_change.clone();
                let trigger = Button::new(SharedString::from(format!("{list}-more-{ix}"))).ghost().tooltip("More").child(glyph(icon::MORE));
                shadow_dropdown(format!("{list}-menu-{ix}"), Anchor::TopRight, trigger, f, window, cx, move |menu, _, _| {
                    let item = |label: &'static str, enabled: bool, change: ListChange| {
                        let on_change = menu_change.clone();
                        menu_item(label).disabled(!enabled).on_click(move |_, window, cx| on_change(change, window, cx))
                    };
                    menu.min_w(px(180.))
                        .item(item("Make default", ix > 0, ListChange::Move { from: ix, to: 0 }))
                        .item(item("Move up", ix > 0, ListChange::Move { from: ix, to: ix.saturating_sub(1) }))
                        .item(item("Move down", ix + 1 < count, ListChange::Move { from: ix, to: ix + 1 }))
                        .separator()
                        .item(item("Remove", count > min_len, ListChange::Remove(ix)))
                })
                .into_any_element()
            } else {
                let on_change = on_change.clone();
                Button::new(SharedString::from(format!("{list}-remove-{ix}")))
                    .ghost()
                    .tooltip("Remove")
                    .disabled(count <= min_len)
                    .child(glyph(icon::DELETE))
                    .on_click(move |_, window, cx| on_change(ListChange::Remove(ix), window, cx))
                    .into_any_element()
            };
            let drop_change = on_change.clone();
            body = body.child(
                div()
                    .id(SharedString::from(format!("{list}-row-{ix}")))
                    .when(ix == anchor_row, |d| d.anchor_scroll(anchor.clone()))
                    .when(ix > 0, |d| d.border_t_1().border_color(f.divider))
                    .min_h(s(48.))
                    .pl(s(16.))
                    .pr(s(8.))
                    .py(s(4.))
                    .flex()
                    .items_center()
                    .gap(s(16.))
                    .when(ordered, |d| {
                        d.cursor_grab()
                            .on_drag(DraggedRow { list, from: ix, title: title.clone() }, |row, _, _, cx| {
                                let row = row.clone();
                                cx.new(|_| row)
                            })
                            .drag_over::<DraggedRow>(move |style, _, _, _| style.bg(drop_color))
                            .on_drop(move |row: &DraggedRow, window, cx| {
                                if row.list == list && row.from != ix {
                                    drop_change(ListChange::Move { from: row.from, to: ix }, window, cx);
                                }
                            })
                    })
                    .child(div().flex_none().w(s(16.)).when(ordered, |d| d.child(glyph(GRIPPER).text_color(f.text3))))
                    .child(two_lines(title, detail, f))
                    .when(ordered && ix == 0, |d| d.child(badge("Default", f)))
                    .child(end),
            );
        }
        body
    }
}

fn two_lines(title: SharedString, detail: SharedString, f: &Fluent) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .child(div().truncate().child(title))
        .when(!detail.is_empty(), |d| d.child(div().truncate().text_xs().text_color(f.text2).child(detail)))
}

fn badge(text: &'static str, f: &Fluent) -> Div {
    div()
        .flex_none()
        .px(s(8.))
        .py(px(1.))
        .rounded_full()
        .bg(f.accent.opacity(0.15))
        .text_color(f.accent)
        .text_xs()
        .font_weight(FontWeight::SEMIBOLD)
        .child(text)
}

/// One row of [`add_page`]; `custom`: what the user typed, not from the list
pub struct AddRow {
    pub title: SharedString,
    pub detail: SharedString,
    pub custom: bool,
}

/// Body of the [`Subpage`] for adding to a list: search and what it finds. A click adds.
pub fn add_page(
    search: &Entity<InputState>,
    rows: Vec<AddRow>,
    nothing: impl Into<SharedString>,
    f: &Fluent,
    window: &Window,
    cx: &App,
    on_pick: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Vec<AnyElement> {
    let on_pick = Rc::new(on_pick);
    let field = text_input(search, f, window, cx).cleanable(true).suffix(glyph(icon::SEARCH).text_color(f.text2));
    let found = if rows.is_empty() {
        div().text_color(f.text2).child(nothing.into()).into_any_element()
    } else {
        let hover = f.subtle_hover;
        surface(f)
            .children(rows.into_iter().enumerate().map(|(ix, row)| {
                let on_pick = on_pick.clone();
                div()
                    .id(("add-row", ix))
                    .when(ix > 0, |d| d.border_t_1().border_color(f.divider))
                    .min_h(s(48.))
                    .px(s(16.))
                    .py(s(4.))
                    .flex()
                    .items_center()
                    .gap(s(16.))
                    .cursor_pointer()
                    .hover(move |d| d.bg(hover))
                    .child(two_lines(row.title, row.detail, f))
                    .when(row.custom, |d| d.child(glyph(icon::ADD).text_color(f.accent)))
                    .on_click(move |_, window, cx| on_pick(ix, window, cx))
            }))
            .into_any_element()
    };
    vec![div().max_w(s(420.)).child(field).into_any_element(), found]
}

// ── Pictures (theme, layout) ─────────────────────────────────────────────────

#[derive(Clone, Copy, PartialEq)]
pub enum Picture {
    Light,
    Dark,
    /// Half light, half dark: as Windows is set
    System,
    /// Sidebar with groups of values; colors of the current theme
    SidebarGroups,
    /// Sidebar with tabs
    SidebarTabs,
}

const PICTURE_W: f32 = 132.;
const PICTURE_H: f32 = 78.;

/// Options as small drawings of the window; the selected one has an accent frame
pub fn pictures(
    id: &'static str,
    options: &[(Picture, &'static str)],
    selected: usize,
    f: &Fluent,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let on_select = Rc::new(on_select);
    div().flex().flex_wrap().gap(s(12.)).children(options.iter().enumerate().map(|(ix, (picture, label))| {
        let on_select = on_select.clone();
        let is_sel = ix == selected;
        let hover = f.subtle_hover;
        div()
            .id((id, ix))
            .flex_none()
            .p(s(5.))
            .rounded(px(8.))
            .border_2()
            .border_color(if is_sel { f.accent } else { f.stroke })
            .cursor_pointer()
            .when(!is_sel, |d| d.hover(move |d| d.bg(hover)))
            .on_click(move |_, window, cx| on_select(ix, window, cx))
            .child(draw(*picture, f))
            .child(
                div()
                    .pt(s(6.))
                    .pb(s(2.))
                    .text_center()
                    .text_sm()
                    .when(is_sel, |d| d.font_weight(FontWeight::SEMIBOLD))
                    .child(*label),
            )
    }))
}

fn draw(picture: Picture, f: &Fluent) -> Div {
    let frame = div().relative().w(s(PICTURE_W)).h(s(PICTURE_H)).rounded(px(4.)).overflow_hidden().border_1().border_color(f.stroke);
    match picture {
        Picture::Light => frame.child(small_window(false, false, false)),
        Picture::Dark => frame.child(small_window(true, false, false)),
        Picture::System => frame.child(small_window(false, false, false)).child(
            div()
                .absolute()
                .left(s(PICTURE_W / 2.))
                .top_0()
                .w(s(PICTURE_W / 2.))
                .h_full()
                .overflow_hidden()
                .child(div().absolute().left(s(-PICTURE_W / 2.)).top_0().child(small_window(true, false, false))),
        ),
        Picture::SidebarGroups => frame.child(small_window(f.dark, true, false)),
        Picture::SidebarTabs => frame.child(small_window(f.dark, true, true)),
    }
}

/// The app's window in a few lines: sidebar, list, a button
fn small_window(dark: bool, sidebar: bool, tabs: bool) -> Div {
    let color = |light: u32, night: u32| -> Hsla { rgb(if dark { night } else { light }).into() };
    let (chrome, sheet, line, strong, accent) = (
        color(0xececec, 0x1c1c1c),
        color(0xfcfcfc, 0x2f2f2f),
        color(0xc4c4c4, 0x5e5e5e),
        color(0x7a7a7a, 0xb0b0b0),
        color(0x005fb8, 0x60cdff),
    );
    let bar = |w: f32, color: Hsla| div().flex_none().w(s(w)).h(s(3.)).rounded_full().bg(color);
    let lines = |widths: &[f32]| div().flex().flex_col().gap(s(4.)).children(widths.iter().map(|w| bar(*w, line)));
    let rail_w = if sidebar { 50. } else { 32. };
    let rail = div().flex_none().w(s(rail_w)).h_full().p(s(6.)).flex().flex_col().gap(s(5.));
    let rail = if !sidebar {
        rail.child(bar(20., strong)).child(lines(&[16., 18., 13.]))
    } else if tabs {
        rail.child(div().flex().gap(s(3.)).child(bar(7.25, accent)).children((0..3).map(|_| bar(7.25, line))))
            .child(div().mt(s(1.)).flex_1().rounded(px(3.)).bg(sheet).p(s(5.)).child(lines(&[26., 20., 24., 16., 22.])))
    } else {
        rail.children((0..3).map(|_| div().flex_1().rounded(px(3.)).bg(sheet).p(s(4.)).child(lines(&[16., 26.]))))
    };
    let list_w = PICTURE_W - rail_w - 6. - 14.;
    div().w(s(PICTURE_W)).h(s(PICTURE_H)).bg(chrome).flex().child(rail).child(
        div().flex_1().h_full().pt(s(6.)).pr(s(6.)).child(
            div()
                .size_full()
                .rounded_t(px(4.))
                .bg(sheet)
                .p(s(7.))
                .flex()
                .flex_col()
                .gap(s(6.))
                .child(bar(list_w * 0.6, strong))
                .child(bar(list_w, accent.opacity(0.45)))
                .child(bar(list_w * 0.7, line))
                .child(bar(list_w * 0.85, line))
                .child(div().mt(s(3.)).self_end().w(s(18.)).h(s(8.)).rounded_full().bg(accent)),
        ),
    )
}

// ── The page around them ─────────────────────────────────────────────────────

pub struct NavItem {
    pub icon: char,
    pub label: &'static str,
    /// A line above it
    pub separated: bool,
}

/// A page opened from a card; takes its place until ← or Esc
pub struct Subpage {
    pub title: SharedString,
    pub body: Vec<AnyElement>,
}

/// Which page is open, the search field, scrolling and focus. The app's view holds one and
/// gives it the cards.
#[derive(Clone)]
pub struct Pager {
    pub page: usize,
    pub focus: FocusHandle,
    pub scroll: ScrollHandle,
    search: Entity<InputState>,
}

impl Pager {
    pub fn new<V: 'static>(page: usize, window: &mut Window, cx: &mut Context<V>) -> (Self, Subscription) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let scroll = ScrollHandle::new();
        let to_top = scroll.clone();
        let subscription = cx.subscribe(&search, move |_, _, e: &InputEvent, cx| {
            if matches!(e, InputEvent::Change) {
                to_top.set_offset(point(px(0.), px(0.)));
                cx.notify();
            }
        });
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        (Self { page, focus, scroll, search }, subscription)
    }

    /// `true` when it is another page than before
    pub fn show(&mut self, page: usize, window: &mut Window, cx: &mut App) -> bool {
        self.clear_search(window, cx);
        self.focus.focus(window, cx);
        let changed = self.page != page;
        if changed {
            self.page = page;
            self.scroll.set_offset(point(px(0.), px(0.)));
        }
        changed
    }

    /// `true` when there was something to clear
    pub fn clear_search(&self, window: &mut Window, cx: &mut App) -> bool {
        if self.search.read(cx).value().is_empty() {
            return false;
        }
        self.search.update(cx, |input, cx| input.set_value("", window, cx));
        self.focus.focus(window, cx);
        true
    }

    /// `sections`: the cards of a page. `note`: above the cards of the open page.
    /// `on_show`: click in the navigation, or on ← of the subpage (the same page again).
    #[allow(clippy::too_many_arguments)]
    pub fn render<V: 'static>(
        &self,
        nav: &'static [NavItem],
        subpage: Option<Subpage>,
        note: Option<AnyElement>,
        f: &Fluent,
        window: &mut Window,
        cx: &mut Context<V>,
        mut sections: impl FnMut(usize, &mut Window, &mut Context<V>) -> Vec<Section>,
        on_show: fn(&mut V, usize, &mut Window, &mut Context<V>),
    ) -> Div {
        let query = self.search.read(cx).value().trim().to_string();
        let place = nav[self.page].label;
        // `key`: another one = the page rises into its place (WinUI entrance transition)
        let (key, back, title, body): (String, bool, SharedString, Vec<AnyElement>) = if !query.is_empty() {
            let mut found = Vec::new();
            for (ix, item) in nav.iter().enumerate() {
                let sections = sections(ix, window, cx);
                found.extend(sections.into_iter().filter_map(|s| s.found(&query, item.label)).map(|s| s.render(f)));
            }
            if found.is_empty() {
                found.push(div().text_color(f.text2).child(format!("No settings for “{query}”")).into_any_element());
            }
            ("search".into(), false, "Search results".into(), found)
        } else if let Some(subpage) = subpage {
            (format!("{place}-{}", subpage.title), true, subpage.title, subpage.body)
        } else {
            let sections = sections(self.page, window, cx);
            (place.into(), false, place.into(), note.into_iter().chain(sections.into_iter().map(|s| s.render(f))).collect())
        };
        let mut search = Some(
            text_input(&self.search, f, window, cx)
                .cleanable(true)
                .suffix(glyph(icon::SEARCH).text_color(f.text2))
                .into_any_element(),
        );
        let wide = is_wide(window);
        let selected = query.is_empty().then_some(self.page);
        let page = self.page;
        let (next, previous) = ((self.page + 1) % nav.len(), (self.page + nav.len() - 1) % nav.len());
        let nav = div()
            .id("settings-nav")
            .flex_none()
            .w(s(if wide { 250. } else { 56. }))
            .h_full()
            .overflow_y_scroll()
            .px(s(8.))
            .pt(s(8.))
            .pb(s(8.))
            .flex()
            .flex_col()
            .gap(s(3.))
            .when(wide, |d| d.child(div().px(s(4.)).pb(s(12.)).children(search.take())))
            .children(nav.iter().enumerate().map(|(ix, item)| {
                let is_sel = selected == Some(ix);
                let (hover, pressed) = (f.subtle_hover, f.subtle_pressed);
                div()
                    .flex_none()
                    .when(item.separated, |d| d.mt(s(5.)).pt(s(8.)).border_t_1().border_color(f.divider))
                    .child(
                        div()
                            .id(("settings-page", ix))
                            .relative()
                            .h(s(38.))
                            .px(s(12.))
                            .flex()
                            .items_center()
                            .gap(s(14.))
                            .rounded(px(5.))
                            .cursor_pointer()
                            .when(is_sel, |d| d.bg(pressed))
                            .hover(move |d| d.bg(hover))
                            .when(is_sel, |d| {
                                d.child(
                                    div().absolute().left_0().top_0().bottom_0().flex().items_center().child(
                                        div().w(px(3.)).rounded_full().bg(f.accent).with_animation(
                                            ("settings-pill", ix),
                                            Animation::new(Duration::from_millis(167)).with_easing(ease_out_quint()),
                                            |d, delta| d.h(s(4. + 13. * delta)),
                                        ),
                                    ),
                                )
                            })
                            .child(glyph(item.icon))
                            .when(wide, |d| d.child(div().flex_1().min_w_0().truncate().child(item.label)))
                            .when(!wide, |d| d.tip(item.label))
                            .on_click(cx.listener(move |this, _, window, cx| on_show(this, ix, window, cx))),
                    )
            }));
        let key: SharedString = format!("settings-body-{key}").into();
        let side = s(if wide { 36. } else { 20. });
        let back = back.then(|| {
            Button::new("settings-back")
                .ghost()
                .tooltip("Back (Esc)")
                .child(glyph(icon::BACK))
                .on_click(cx.listener(move |this, _, window, cx| on_show(this, page, window, cx)))
        });
        let page = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .rounded_tl(px(8.))
            .border_t_1()
            .border_l_1()
            .border_color(f.stroke)
            .bg(f.layer)
            .relative()
            .child(
                div()
                    .id(key.clone())
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .w_full()
                            .max_w(s(CONTENT_WIDTH + 72.))
                            .mx_auto()
                            .px(side)
                            .pt(s(26.))
                            .pb(s(32.))
                            .flex()
                            .flex_col()
                            .gap(s(22.))
                            .children(search)
                            .child(
                                div().flex().items_center().gap(s(10.)).children(back).child(
                                    div()
                                        .text_size(s(26.))
                                        .line_height(relative(1.25))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(title),
                                ),
                            )
                            .children(body)
                            .with_animation(
                                key,
                                Animation::new(Duration::from_millis(220)).with_easing(ease_out_quint()),
                                |d, delta| d.opacity(delta).pt(s(26. + 14. * (1. - delta))),
                            ),
                    ),
            )
            .vertical_scrollbar(&self.scroll);
        let field = self.search.clone();
        div()
            .size_full()
            .flex()
            .track_focus(&self.focus)
            .on_action(move |_: &SearchSettings, window, cx| field.update(cx, |input, cx| input.focus(window, cx)))
            .on_action(cx.listener(move |this, _: &NextPage, window, cx| on_show(this, next, window, cx)))
            .on_action(cx.listener(move |this, _: &PreviousPage, window, cx| on_show(this, previous, window, cx)))
            .child(nav)
            .child(page)
    }
}

/// The whole window while Settings is open: title bar with ← and `page` (the app's view).
/// `leave`: Esc — first out of a search or a subpage; `close`: ←, also on the mouse.
pub fn window_page<V: 'static>(
    page: AnyView,
    header_height: f32,
    cx: &mut Context<V>,
    leave: fn(&mut V, &mut Window, &mut Context<V>),
    close: fn(&mut V, &mut Window, &mut Context<V>),
) -> Div {
    div()
        .size_full()
        .flex()
        .flex_col()
        .key_context(CONTEXT)
        .on_action(cx.listener(move |this, _: &LeaveSettings, window, cx| leave(this, window, cx)))
        .on_mouse_down(
            MouseButton::Navigate(NavigationDirection::Back),
            cx.listener(move |this, _, window, cx| close(this, window, cx)),
        )
        .child(
            TitleBar::new().pl_0().bg(transparent_black()).border_b_0().h(s(header_height)).child(
                div()
                    .h_full()
                    .flex()
                    .items_center()
                    .gap(s(6.))
                    .pl(s(8.))
                    .child(
                        // Mouse down: in the Windows title bar the release is taken by the window move loop
                        div()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _, window, cx| {
                                    cx.stop_propagation();
                                    close(this, window, cx);
                                }),
                            )
                            .child(Button::new("close-settings").ghost().tooltip("Back (Esc)").child(glyph(icon::BACK))),
                    )
                    .child(div().text_base().font_weight(FontWeight::BOLD).child("Settings")),
            ),
        )
        .child(div().flex_1().min_h_0().child(page))
}
