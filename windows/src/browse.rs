//! Open and Recent popovers (Linux: items 36 and 22 in CLAUDE.md).
//!
//! Open: Load (file dialog), then the bookmark folders from Preferences › Bookmarks;
//! a click on a folder shows its contents in the same popover (back button and
//! breadcrumb), a click on a video plays it. The search filters the current level.
//! Recent: the last 10 local files with search, a mark for files that are gone,
//! remove per row and Clear All.

use crate::menus::{empty_label, lucide, mpvg_icon, row, separator, white};
use crate::AppView;
use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::component::Sizable as _;
use gpui_kit::component::scroll::{Scrollable, ScrollableElement as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mpvg_core::media::{FolderEntry, list_folder};
use std::path::PathBuf;

/// Open / DLNA width follows the content between these (Linux: POPOVER_MIN/MAX_WIDTH)
pub const POPOVER_MIN_WIDTH: f32 = 220.;
pub const POPOVER_MAX_WIDTH: f32 = 450.;
/// List height limit of the header popovers (Linux: 415 for the whole popover)
pub const LIST_MAX_HEIGHT: f32 = 330.;
const RECENT_WIDTH: f32 = 500.;

pub struct BrowseState {
    pub open_search: Entity<InputState>,
    pub recent_search: Entity<InputState>,
    /// Folders entered from a bookmark (empty = the bookmark list)
    pub nav: Vec<PathBuf>,
    pub entries: Vec<FolderEntry>,
    pub error: Option<String>,
}

impl BrowseState {
    pub fn new(window: &mut Window, cx: &mut Context<AppView>) -> Self {
        Self {
            open_search: cx.new(|cx| InputState::new(window, cx).placeholder("Search…")),
            recent_search: cx.new(|cx| InputState::new(window, cx).placeholder("Search recent files…")),
            nav: Vec::new(),
            entries: Vec::new(),
            error: None,
        }
    }

    /// Typing filters the lists right away
    pub fn subscribe(&self, subs: &mut Vec<Subscription>, window: &mut Window, cx: &mut Context<AppView>) {
        for input in [&self.open_search, &self.recent_search] {
            subs.push(cx.subscribe_in(input, window, |_, _, e: &InputEvent, _, cx| {
                if matches!(e, InputEvent::Change) {
                    cx.notify();
                }
            }));
        }
    }
}

fn query(input: &Entity<InputState>, cx: &App) -> String {
    input.read(cx).value().trim().to_lowercase()
}

/// Search field of a header popover: a thin accent border while focused instead of
/// GPUI Kit's double focus ring (as in Torrenter)
pub fn search_field(input: &Entity<InputState>, window: &Window, cx: &App) -> impl IntoElement {
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    let accent = crate::fluent::fluent(cx).accent;
    div().px(px(4.)).py(px(4.)).child(
        Input::new(input)
            .small()
            .cleanable(true)
            .focus_bordered(false)
            .when(focused, |i| i.border_color(accent))
            .prefix(lucide("search", 14.).text_color(white(0.6))),
    )
}

/// Back button + breadcrumb (ellipsized at the start: the current folder stays visible)
pub fn nav_header(id: &'static str, path: String, can_go_back: bool, on_back: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> impl IntoElement {
    div()
        .flex()
        .items_center()
        .gap(px(4.))
        .px(px(4.))
        .min_h(px(30.))
        .when(can_go_back, |d| {
            d.child(
                div()
                    .id(id)
                    .size(px(28.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(white(0.1)))
                    .child(mpvg_icon("go-back", 16.))
                    .on_click(on_back),
            )
        })
        .child(
            div()
                .flex_1()
                .w(px(1.))
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis_start()
                .font_weight(FontWeight::BOLD)
                .child(path),
        )
}

/// Scrollable list area of the header popovers
pub fn list_area(id: &'static str, rows: Vec<AnyElement>) -> impl IntoElement {
    scroll_list(id, LIST_MAX_HEIGHT).children(rows)
}

/// Vertical list that gives way when the popover is limited by the window height
/// (`bubble_at`'s max height): it shrinks first and scrolls, the rest stays visible.
/// The id also keys the scroll position (Scrollable's default is the call site, which
/// would give every list one shared position).
pub fn scroll_list(id: impl Into<ElementId>, max_h: f32) -> Scrollable<Stateful<Div>> {
    let id = id.into();
    div().id(id.clone()).max_h(px(max_h)).min_h_0().flex_shrink(1.).flex().flex_col().overflow_y_scrollbar().id(id)
}

/// Folder / video row: icon, name (bold, one line), optional dim second line, › for folders
pub fn item_row(id: impl Into<ElementId>, folder: bool, name: &str, detail: Option<&str>) -> Stateful<Div> {
    row(id)
        .child(if folder { lucide("folder", 16.).text_color(white(0.9)) } else { lucide("film", 16.).text_color(hsla(207. / 360., 0.9, 0.7, 1.)) })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .child(div().truncate().font_weight(FontWeight::BOLD).child(name.to_string()))
                .when_some(detail, |d, detail| {
                    d.child(div().overflow_hidden().whitespace_nowrap().text_ellipsis_middle().text_size(px(12.)).text_color(white(0.6)).child(detail.to_string()))
                }),
        )
        .when(folder, |d| d.child(lucide("chevron-right", 14.).text_color(white(0.5))))
}

impl AppView {
    // ── Open ─────────────────────────────────────────────────────────────────

    pub fn on_open_popover_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browse.open_search.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        // Back in a folder that was open: read it again (files may have changed)
        if let Some(dir) = self.browse.nav.last().cloned() {
            self.read_folder(dir);
        }
    }

    fn read_folder(&mut self, dir: PathBuf) {
        match list_folder(&dir) {
            Ok(entries) => {
                self.browse.entries = entries;
                self.browse.error = None;
            }
            Err(e) => {
                self.browse.entries.clear();
                self.browse.error = Some(format!("Cannot read folder: {e}"));
            }
        }
    }

    fn enter_folder(&mut self, dir: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.browse.nav.push(dir.clone());
        self.read_folder(dir);
        self.browse.open_search.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    fn folder_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browse.nav.pop();
        if let Some(dir) = self.browse.nav.last().cloned() {
            self.read_folder(dir);
        }
        self.browse.open_search.update(cx, |s, cx| s.set_value("", window, cx));
        cx.notify();
    }

    pub fn render_open_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let q = query(&self.browse.open_search, cx);
        let mut rows: Vec<AnyElement> = Vec::new();
        if self.browse.nav.is_empty() {
            let bookmarks: Vec<String> = self
                .config
                .bookmark_folders
                .iter()
                .filter(|b| q.is_empty() || b.to_lowercase().contains(&q))
                .cloned()
                .collect();
            if self.config.bookmark_folders.is_empty() {
                rows.push(empty_label("No bookmark folders — add them in Preferences › Bookmarks").into_any_element());
            } else if bookmarks.is_empty() {
                rows.push(empty_label("No matches").into_any_element());
            }
            for (i, folder) in bookmarks.into_iter().enumerate() {
                let path = PathBuf::from(&folder);
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| folder.clone());
                rows.push(
                    item_row(("bookmark", i), true, &name, Some(&folder))
                        .on_click(cx.listener(move |this, _, window, cx| this.enter_folder(path.clone(), window, cx)))
                        .into_any_element(),
                );
            }
        } else if let Some(e) = &self.browse.error {
            rows.push(empty_label(e.clone()).into_any_element());
        } else {
            let entries: Vec<FolderEntry> =
                self.browse.entries.iter().filter(|e| q.is_empty() || e.name.to_lowercase().contains(&q)).cloned().collect();
            if entries.is_empty() {
                rows.push(empty_label(if q.is_empty() { "No videos in this folder" } else { "No matches" }).into_any_element());
            }
            for (i, e) in entries.into_iter().enumerate() {
                let path = e.path.clone();
                let r = item_row(("entry", i), e.is_dir, &e.name, None);
                rows.push(
                    if e.is_dir {
                        r.on_click(cx.listener(move |this, _, window, cx| this.enter_folder(path.clone(), window, cx)))
                    } else {
                        r.on_click(cx.listener(move |this, _, window, cx| {
                            this.start_playback(path.to_string_lossy().to_string(), None, window, cx)
                        }))
                    }
                    .into_any_element(),
                );
            }
        }
        // Breadcrumb: bookmark folder's name, then the folders below it
        let crumbs = self.browse.nav.first().map(|root| {
            let mut parts = vec![root.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| root.display().to_string())];
            for d in self.browse.nav.iter().skip(1) {
                parts.push(d.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
            }
            format!("/ {}", parts.join(" / "))
        });
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w(px(POPOVER_MIN_WIDTH))
            .max_w(px(POPOVER_MAX_WIDTH))
            .child(
                row("open-load")
                    .child(lucide("folder-open", 16.))
                    .child(div().font_weight(FontWeight::BOLD).child("Load"))
                    .on_click(cx.listener(|this, _, window, cx| this.pick_video(window, cx))),
            )
            .child(separator())
            .when_some(crumbs, |d, crumbs| {
                d.child(nav_header("open-back", crumbs, true, cx.listener(|this, _, window, cx| this.folder_back(window, cx))))
            })
            .child(search_field(&self.browse.open_search, window, cx))
            .child(separator())
            .child(list_area("open-list", rows))
            .into_any_element()
    }

    // ── Recent ───────────────────────────────────────────────────────────────

    pub fn on_recent_popover_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.browse.recent_search.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
    }

    pub fn render_recent_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let q = query(&self.browse.recent_search, cx);
        let all = self.config.get_recent_files();
        let files: Vec<_> = all.iter().filter(|f| f.matches_search(&q)).cloned().collect();
        let mut rows: Vec<AnyElement> = Vec::new();
        if all.is_empty() {
            rows.push(empty_label("No recent files").into_any_element());
        } else if files.is_empty() {
            rows.push(empty_label("No matches").into_any_element());
        }
        for (i, f) in files.into_iter().enumerate() {
            let exists = std::path::Path::new(&f.path).exists();
            let (play, remove) = (f.path.clone(), f.path.clone());
            rows.push(
                row(("recent", i))
                    .child(if exists {
                        lucide("film", 16.).text_color(hsla(207. / 360., 0.9, 0.7, 1.))
                    } else {
                        lucide("triangle-alert", 16.).text_color(hsla(40. / 360., 0.95, 0.6, 1.))
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().truncate().font_weight(FontWeight::BOLD).child(f.filename.clone()))
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis_middle()
                                    .text_size(px(12.))
                                    .text_color(white(0.6))
                                    .child(f.folder.clone()),
                            ),
                    )
                    .child(
                        div()
                            .id(("recent-remove", i))
                            .size(px(28.))
                            .flex_none()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(6.))
                            .hover(|s| s.bg(white(0.15)))
                            .child(lucide("trash", 14.))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.config.remove_recent_file(&remove);
                                this.save_config();
                                cx.notify();
                            })),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if std::path::Path::new(&play).exists() {
                            this.start_playback(play.clone(), None, window, cx);
                        } else {
                            this.toast_error("The file no longer exists", window, cx);
                        }
                    }))
                    .into_any_element(),
            );
        }
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .w(px(RECENT_WIDTH))
            .child(search_field(&self.browse.recent_search, window, cx))
            .child(separator())
            .child(list_area("recent-list", rows))
            .when(!all.is_empty(), |d| {
                d.child(separator()).child(
                    row("recent-clear")
                        .justify_center()
                        .child(lucide("trash", 14.))
                        .child(div().font_weight(FontWeight::BOLD).child("Clear All"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.config.clear_recent_files();
                            this.save_config();
                            cx.notify();
                        })),
                )
            })
            .into_any_element()
    }
}
