//! DLNA popover (Linux: "DLNA Implementation" in CLAUDE.md): the default server from
//! Settings › Media servers, its folders in one popover (back button and breadcrumb), a
//! recursive search two levels deep (1 s after typing stops). Network requests run
//! on a background thread, so a slow server never blocks the window.

use crate::browse::{POPOVER_MAX_WIDTH, POPOVER_MIN_WIDTH, item_row, list_area, nav_header, search_field};
use crate::menus::{empty_label, separator, white};
use crate::{AppView, app_log};
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use mpvg_core::dlna::{DlnaClient, DlnaItem, DlnaServer};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SEARCH_DEBOUNCE: Duration = Duration::from_millis(1000);
const SEARCH_DEPTH: i32 = 2;

pub struct DlnaState {
    client: Option<Arc<Mutex<DlnaClient>>>,
    pub search: Entity<InputState>,
    /// Folders entered: (object id, title); empty = server root
    nav: Vec<(String, String)>,
    items: Vec<DlnaItem>,
    /// Search mode: results with their folder path
    results: Option<Vec<(DlnaItem, String)>>,
    loading: bool,
    error: Option<String>,
    /// A newer browse / search replaces an older one still running
    generation: u64,
    cancel: Arc<AtomicBool>,
    debounce: Option<Task<()>>,
    connected: Option<String>,
}

impl DlnaState {
    pub fn new(window: &mut Window, cx: &mut Context<AppView>) -> Self {
        let client = match DlnaClient::new() {
            Ok(c) => Some(Arc::new(Mutex::new(c))),
            Err(e) => {
                app_log!("[dlna] client: {e}");
                None
            }
        };
        Self {
            client,
            search: cx.new(|cx| InputState::new(window, cx).placeholder("Search…")),
            nav: Vec::new(),
            items: Vec::new(),
            results: None,
            loading: false,
            error: None,
            generation: 0,
            cancel: Arc::new(AtomicBool::new(false)),
            debounce: None,
            connected: None,
        }
    }

    pub fn subscribe(&self, subs: &mut Vec<Subscription>, window: &mut Window, cx: &mut Context<AppView>) {
        subs.push(cx.subscribe_in(&self.search, window, |this, _, e: &InputEvent, _, cx| {
            if matches!(e, InputEvent::Change) {
                this.on_dlna_search_changed(cx);
            }
        }));
    }

    /// Popover closed: a running search stops
    pub fn on_closed(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.debounce = None;
        self.results = None;
    }

    fn current_id(&self) -> String {
        self.nav.last().map(|(id, _)| id.clone()).unwrap_or_else(|| "0".into())
    }
}

impl AppView {
    pub fn on_dlna_popover_shown(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dlna.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.dlna.results = None;
        self.dlna.error = None;
        let Some((url, name)) = self.config.get_dlna_server() else {
            self.dlna.items.clear();
            self.dlna.connected = None;
            return;
        };
        if self.dlna.connected.as_deref() != Some(url.as_str()) {
            self.dlna.nav.clear();
            self.dlna.items.clear();
            if let Some(client) = &self.dlna.client {
                let server = DlnaServer { friendly_name: name, url: url.clone(), device_type: String::new() };
                if let Err(e) = client.lock().unwrap().connect(server) {
                    self.dlna.error = Some(format!("Cannot connect: {e}"));
                    return;
                }
            }
            self.dlna.connected = Some(url);
        }
        self.dlna_browse(cx);
    }

    /// Read the current folder in the background
    fn dlna_browse(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.dlna.client.clone() else {
            self.dlna.error = Some("DLNA is not available".into());
            return;
        };
        self.dlna.generation += 1;
        let generation = self.dlna.generation;
        let id = self.dlna.current_id();
        self.dlna.loading = true;
        self.dlna.error = None;
        let task = cx.background_spawn(async move { client.lock().unwrap().browse(&id, 0).map_err(|e| e.to_string()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.dlna.generation != generation {
                    return;
                }
                this.dlna.loading = false;
                match result {
                    Ok(items) => this.dlna.items = items,
                    Err(e) => {
                        this.dlna.items.clear();
                        this.dlna.error = Some(e);
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn dlna_enter(&mut self, id: String, title: String, window: &mut Window, cx: &mut Context<Self>) {
        self.dlna.nav.push((id, title));
        self.dlna.results = None;
        self.dlna.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.dlna_browse(cx);
    }

    fn dlna_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.dlna.nav.pop();
        self.dlna.results = None;
        self.dlna.search.update(cx, |s, cx| s.set_value("", window, cx));
        self.dlna_browse(cx);
    }

    /// Search 1 s after the last key; empty text = back to browsing
    fn on_dlna_search_changed(&mut self, cx: &mut Context<Self>) {
        self.dlna.cancel.store(true, Ordering::Relaxed);
        let query = self.dlna.search.read(cx).value().trim().to_string();
        if query.is_empty() {
            self.dlna.debounce = None;
            self.dlna.results = None;
            self.dlna.loading = false;
            cx.notify();
            return;
        }
        self.dlna.debounce = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SEARCH_DEBOUNCE).await;
            let _ = this.update(cx, |this, cx| this.dlna_search(query, cx));
        }));
    }

    fn dlna_search(&mut self, query: String, cx: &mut Context<Self>) {
        let Some(client) = self.dlna.client.clone() else { return };
        let cancel = Arc::new(AtomicBool::new(false));
        self.dlna.cancel = cancel.clone();
        self.dlna.generation += 1;
        let generation = self.dlna.generation;
        let id = self.dlna.current_id();
        self.dlna.loading = true;
        let task = cx.background_spawn(async move {
            client.lock().unwrap().search_recursive(&id, &query, SEARCH_DEPTH, &|| cancel.load(Ordering::Relaxed))
        });
        cx.spawn(async move |this, cx| {
            let results = task.await;
            let _ = this.update(cx, |this, cx| {
                if this.dlna.generation != generation || this.popover != Some(crate::popover::Pop::Dlna) {
                    return;
                }
                this.dlna.loading = false;
                this.dlna.results = Some(results);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn dlna_item_row(&self, i: usize, item: &DlnaItem, path: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let r = item_row(("dlna", i), item.is_container, &item.title, path.filter(|p| !p.is_empty()));
        if item.is_container {
            let (id, title) = (item.id.clone(), item.title.clone());
            r.on_click(cx.listener(move |this, _, window, cx| this.dlna_enter(id.clone(), title.clone(), window, cx)))
                .into_any_element()
        } else if let Some(url) = item.url.clone() {
            // The popover stays open (Linux): the next video is one click away
            let title = item.title.clone();
            r.on_click(cx.listener(move |this, _, window, cx| {
                this.start_playback(url.clone(), Some(title.clone()), window, cx)
            }))
            .into_any_element()
        } else {
            r.opacity(0.5).into_any_element()
        }
    }

    pub fn render_dlna_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let server = self.config.get_dlna_server();
        let header = match &server {
            Some((_, name)) => format!("DLNA: {name}"),
            None => "DLNA".into(),
        };
        let mut rows: Vec<AnyElement> = Vec::new();
        if server.is_none() {
            rows.push(empty_label("No default server configured — choose one in Settings › Media servers").into_any_element());
        } else if let Some(e) = &self.dlna.error {
            rows.push(empty_label(e.clone()).into_any_element());
        } else if self.dlna.loading {
            rows.push(empty_label(if self.dlna.results.is_some() || self.dlna.debounce.is_some() { "Searching…" } else { "Loading…" }).into_any_element());
        } else if let Some(results) = &self.dlna.results {
            if results.is_empty() {
                rows.push(empty_label("No matches").into_any_element());
            }
            let results = results.clone();
            for (i, (item, path)) in results.iter().enumerate() {
                rows.push(self.dlna_item_row(i, item, Some(path), cx));
            }
        } else {
            if self.dlna.items.is_empty() {
                rows.push(empty_label("Empty folder").into_any_element());
            }
            let items = self.dlna.items.clone();
            for (i, item) in items.iter().enumerate() {
                rows.push(self.dlna_item_row(i, item, None, cx));
            }
        }
        let crumbs = (!self.dlna.nav.is_empty())
            .then(|| format!("/ {}", self.dlna.nav.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join(" / ")));
        div()
            .flex()
            .flex_col()
            .min_h_0()
            .min_w(px(POPOVER_MIN_WIDTH))
            .max_w(px(POPOVER_MAX_WIDTH))
            .child(div().px(px(8.)).py(px(6.)).truncate().font_weight(FontWeight::BOLD).text_color(white(0.85)).child(header))
            .when_some(crumbs, |d, crumbs| {
                d.child(nav_header("dlna-back", crumbs, true, cx.listener(|this, _, window, cx| this.dlna_back(window, cx))))
            })
            .when(server.is_some(), |d| d.child(search_field(&self.dlna.search, window, cx)))
            .child(separator())
            .child(list_area("dlna-list", rows))
            .into_any_element()
    }
}
