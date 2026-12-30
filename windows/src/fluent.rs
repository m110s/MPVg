//! Windows 11 (Fluent) look: color palette, system fonts, Segoe Fluent Icons
//! glyphs and the Mica backdrop. Colors follow the WinUI 3 theme resources.

use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::*;
use std::sync::{OnceLock, RwLock};

/// Segoe Fluent Icons / Segoe MDL2 Assets code points (same in both fonts).
pub mod icon {
    pub const VIDEO: char = '\u{E714}';
    pub const AUDIO: char = '\u{E8D6}';
    pub const SUBTITLE: char = '\u{E7F0}';
    pub const ATTACHMENT: char = '\u{E723}';
    pub const OPEN_FILE: char = '\u{E8E5}';
    pub const FOLDER: char = '\u{E8B7}';
    pub const DOCUMENT: char = '\u{E8A5}';
    pub const INFO: char = '\u{E946}';
    pub const QUEUE: char = '\u{E8FD}';
    pub const PLAY: char = '\u{E768}';
    pub const CANCEL: char = '\u{E711}';
    pub const DELETE: char = '\u{E74D}';
    pub const EDIT: char = '\u{E70F}';
    pub const UNDO: char = '\u{E7A7}';
    pub const STAR: char = '\u{E734}';
    pub const ADD: char = '\u{E710}';
    pub const HOME: char = '\u{E80F}';
    pub const DOWNLOAD: char = '\u{E896}';
    pub const SEARCH: char = '\u{E721}';
    pub const REFRESH: char = '\u{E72C}';
    pub const MORE: char = '\u{E712}';
    pub const MENU: char = '\u{E700}';
    pub const RENAME: char = '\u{E8AC}';
    pub const SETTINGS: char = '\u{E713}';
    pub const UP: char = '\u{E74A}';
    pub const CHEVRON_DOWN: char = '\u{E70D}';
    pub const CHEVRON_UP: char = '\u{E70E}';
    pub const WARNING: char = '\u{E7BA}';
    pub const CHECK_MARK: char = '\u{E73E}';
    pub const CHEVRON_RIGHT: char = '\u{E76C}';
    pub const FOLDER_OPEN: char = '\u{E838}';
    pub const HARD_DRIVE: char = '\u{EDA2}';
    pub const GLOBE: char = '\u{E774}';
    pub const BACK: char = '\u{E72B}';
    /// Drag handle (GripperBarHorizontal)
    pub const GRIPPER: char = '\u{E76F}';
    pub const PAUSE: char = '\u{E769}';
    pub const UPLOAD: char = '\u{E898}';
    pub const FILTER: char = '\u{E71C}';
    pub const SORT: char = '\u{E8CB}';
    pub const LINK: char = '\u{E71B}';
    pub const COPY: char = '\u{E8C8}';
    pub const SYNC: char = '\u{E895}';
    pub const CLOCK: char = '\u{E823}';
    pub const CALENDAR: char = '\u{E787}';
    pub const WIFI: char = '\u{E701}';
    pub const SPEED_MEDIUM: char = '\u{EC49}';
    pub const SPEED_OFF: char = '\u{EC48}';
    pub const VIEW_ALL: char = '\u{E8A9}';
    pub const PEOPLE: char = '\u{E716}';
    pub const STOP: char = '\u{E71A}';
    pub const SAVE: char = '\u{E74E}';
    pub const ERROR: char = '\u{E783}';
    pub const HEALTH: char = '\u{E95E}';
    pub const NETWORK: char = '\u{E968}';
    pub const PICTURE: char = '\u{E91B}';
    pub const ZIP: char = '\u{F012}';
    pub const DISC: char = '\u{E958}';
    pub const LOCK: char = '\u{E72E}';
    pub const LOG: char = '\u{E756}';
    pub const DOCK_LEFT: char = '\u{E90C}';
    pub const STATS: char = '\u{E9D2}';
    pub const PREVIOUS: char = '\u{E892}';
    pub const NEXT: char = '\u{E893}';
    pub const REWIND: char = '\u{EB9E}';
    pub const FAST_FORWARD: char = '\u{EB9D}';
    pub const CHEVRON_LEFT: char = '\u{E76B}';
    pub const VOLUME: char = '\u{E767}';
    pub const EQUALIZER: char = '\u{E9E9}';
    pub const REMOVE: char = '\u{E738}';
    pub const CLOSED_CAPTION: char = '\u{E7F0}';
    pub const FLAG: char = '\u{E7C1}';
    pub const HISTORY: char = '\u{E81C}';
    pub const COLOR: char = '\u{E790}';
    pub const SPEED_HIGH: char = '\u{EC4A}';
    pub const SERVER: char = '\u{E977}';
    pub const KEYBOARD: char = '\u{E765}';
    pub const TRAY: char = '\u{E90E}';
    pub const MOUSE: char = '\u{E962}';
    pub const HIDE: char = '\u{ED1A}';
    pub const TILES: char = '\u{ECA5}';
    pub const MULTI_SELECT: char = '\u{E762}';
    pub const SHUFFLE: char = '\u{E8B1}';
    pub const SWITCH: char = '\u{E8AB}';
    pub const LIGHTBULB: char = '\u{EA80}';
    pub const CONTACT: char = '\u{E77B}';
    pub const CODE: char = '\u{E943}';
}

/// Colors the component theme has no slot for.
#[derive(Clone)]
pub struct Fluent {
    pub dark: bool,
    /// UI scale: text size / 14 px.
    pub scale: f32,
    /// Window chrome (title bar, navigation); transparent over Mica.
    pub chrome: Hsla,
    /// Content layer under the navigation.
    pub layer: Hsla,
    /// Opaque versions of chrome / layer, for panels over content (Mica is translucent)
    pub chrome_solid: Hsla,
    pub layer_solid: Hsla,
    pub card: Hsla,
    pub stroke: Hsla,
    pub divider: Hsla,
    pub subtle_hover: Hsla,
    pub subtle_pressed: Hsla,
    pub text1: Hsla,
    pub text2: Hsla,
    pub text3: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub critical: Hsla,
    pub attention_bg: Hsla,
    /// Success (green) and link/info (blue) text.
    pub success: Hsla,
    pub link: Hsla,
}

impl Global for Fluent {}

pub fn fluent(cx: &App) -> &Fluent {
    cx.global::<Fluent>()
}

fn c(hex: u32) -> Hsla {
    rgb(hex).into()
}

fn ca(hex: u32, alpha: f32) -> Hsla {
    let mut h: Hsla = rgb(hex).into();
    h.a = alpha;
    h
}

fn font_exists(file: &str) -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    std::path::Path::new(&root).join("Fonts").join(file).exists()
}

/// Fonts chosen in Settings; empty = the Windows default.
static CHOSEN_FONTS: RwLock<(String, String)> = RwLock::new((String::new(), String::new()));

/// Set the UI and monospace fonts (empty string = default).
pub fn set_fonts(ui: &str, mono: &str) {
    if let Ok(mut f) = CHOSEN_FONTS.write() {
        *f = (ui.trim().to_string(), mono.trim().to_string());
    }
}

pub fn ui_font() -> SharedString {
    match CHOSEN_FONTS.read() {
        Ok(f) if !f.0.is_empty() => f.0.clone().into(),
        _ => default_ui_font(),
    }
}

pub fn mono_font() -> SharedString {
    match CHOSEN_FONTS.read() {
        Ok(f) if !f.1.is_empty() => f.1.clone().into(),
        _ => default_mono_font(),
    }
}

/// Windows 11 UI font, or Segoe UI on Windows 10.
pub fn default_ui_font() -> SharedString {
    static F: OnceLock<SharedString> = OnceLock::new();
    F.get_or_init(|| {
        if font_exists("SegUIVar.ttf") {
            "Segoe UI Variable Text".into()
        } else {
            "Segoe UI".into()
        }
    })
    .clone()
}

pub fn default_mono_font() -> SharedString {
    static F: OnceLock<SharedString> = OnceLock::new();
    F.get_or_init(|| {
        if font_exists("CascadiaMono.ttf") {
            "Cascadia Mono".into()
        } else {
            "Consolas".into()
        }
    })
    .clone()
}

pub fn icon_font() -> SharedString {
    static F: OnceLock<SharedString> = OnceLock::new();
    F.get_or_init(|| {
        if font_exists("SegoeIcons.ttf") {
            "Segoe Fluent Icons".into()
        } else {
            "Segoe MDL2 Assets".into()
        }
    })
    .clone()
}

/// A size given in px at the default 14 px text size, scaled with the
/// user's text size (rem based).
pub fn s(px_at_14: f32) -> Rems {
    rems(px_at_14 / 14.)
}

/// A Fluent icon glyph, 16 px at the default text size.
pub fn glyph(ch: char) -> Div {
    glyph_sized(ch, 16.)
}

pub fn glyph_sized(ch: char, px_at_14: f32) -> Div {
    div()
        .flex_none()
        .font_family(icon_font())
        .text_size(s(px_at_14))
        .line_height(s(px_at_14))
        .child(ch.to_string())
}

/// Mica needs Windows 11 (build 22000+); skip it over Remote Desktop, where
/// backdrops are not drawn and transparency only costs bandwidth.
pub fn mica_supported() -> bool {
    #[cfg(windows)]
    {
        use winapi::um::winuser::{GetSystemMetrics, SM_REMOTESESSION};
        if unsafe { GetSystemMetrics(SM_REMOTESESSION) } != 0 {
            return false;
        }
        windows_build() >= 22000
    }
    #[cfg(not(windows))]
    {
        false
    }
}

#[cfg(windows)]
fn windows_build() -> u32 {
    use winapi::um::winreg::{HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
    let key: Vec<u16> = "SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\0"
        .encode_utf16()
        .collect();
    let value: Vec<u16> = "CurrentBuildNumber\0".encode_utf16().collect();
    let mut buf = [0u16; 32];
    let mut size = (buf.len() * 2) as u32;
    let rc = unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            key.as_ptr(),
            value.as_ptr(),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buf.as_mut_ptr().cast(),
            &mut size,
        )
    };
    if rc != 0 {
        return 0;
    }
    let len = buf.iter().position(|&ch| ch == 0).unwrap_or(0);
    String::from_utf16_lossy(&buf[..len]).parse().unwrap_or(0)
}

pub fn is_dark(appearance: WindowAppearance) -> bool {
    matches!(
        appearance,
        WindowAppearance::Dark | WindowAppearance::VibrantDark
    )
}

/// Install the Fluent palette into the component theme and as a global.
pub fn apply(dark: bool, mica: bool, font_size: f32, cx: &mut App) {
    let mut f = if dark { dark_palette(mica) } else { light_palette(mica) };
    f.scale = font_size / 14.;

    // Opaque stand-ins for the translucent WinUI fills, for components that
    // expect solid colors.
    let (control, control_hover, control_pressed, control_stroke) = if dark {
        (c(0x2d2d2d), c(0x323232), c(0x272727), c(0x3a3a3a))
    } else {
        (c(0xfbfbfb), c(0xf6f6f6), c(0xf5f5f5), c(0xe5e5e5))
    };
    let (row_hover, row_selected, popover) = if dark {
        (c(0x323232), c(0x383838), c(0x2c2c2c))
    } else {
        (c(0xf5f5f5), c(0xededed), c(0xf9f9f9))
    };
    let (accent, accent_hover, accent_pressed) = if dark {
        (c(0x60cdff), c(0x5abce9), c(0x529fc8))
    } else {
        (c(0x005fb8), c(0x1a6fbf), c(0x3380c6))
    };
    let (critical_hover, critical_pressed) = if dark {
        (c(0xff7a88), c(0xe6808b))
    } else {
        (c(0xb02618), c(0x9c2215))
    };
    let transparent = ca(0x000000, 0.);

    Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, None, cx);
    // Edit in a second step: changing the mode reloads the stock colors.
    Theme::update(cx, |t| {
        t.font_family = ui_font();
        t.mono_font_family = mono_font();
        t.font_size = px(font_size);
        t.radius = px(4.);
        t.radius_lg = px(8.);
        // Windows 11: the scrollbar shows while the pointer is over the area.
        t.scrollbar_mode = gpui_kit::component::scroll::ScrollbarMode::Hover;
        // Notifications top right, just below the floating header (window buttons stay free)
        t.notification.margins.top = px(74.);

        // gpui-kit's Root paints this under the whole window: over Mica it must
        // be clear or the backdrop never shows (the window looked plain white).
        // Surfaces that use it (dialogs) set `f.card` themselves.
        t.background = if mica { transparent } else { f.card };
        t.foreground = f.text1;
        t.muted = control_hover;
        t.muted_foreground = f.text2;
        t.border = f.stroke;
        t.input = control_stroke;
        t.ring = accent;
        t.caret = f.text1;
        t.selection = accent.opacity(0.3);
        t.overlay = ca(0x000000, if dark { 0.5 } else { 0.3 });
        t.window_border = f.stroke;

        t.primary = accent;
        t.primary_hover = accent_hover;
        t.primary_active = accent_pressed;
        t.primary_foreground = f.on_accent;
        t.button_primary = accent;
        t.button_primary_hover = accent_hover;
        t.button_primary_active = accent_pressed;
        t.button_primary_foreground = f.on_accent;
        t.link = accent;
        t.link_hover = accent_hover;
        t.link_active = accent_pressed;

        t.button = control;
        t.button_hover = control_hover;
        t.button_active = control_pressed;
        t.button_foreground = f.text1;
        t.secondary = control;
        t.secondary_hover = control_hover;
        t.secondary_active = control_pressed;
        t.secondary_foreground = f.text1;

        t.danger = f.critical;
        t.danger_hover = critical_hover;
        t.danger_active = critical_pressed;
        t.danger_foreground = c(0xffffff);
        t.button_danger = f.critical;
        t.button_danger_hover = critical_hover;
        t.button_danger_active = critical_pressed;
        t.button_danger_foreground = if dark { c(0x000000) } else { c(0xffffff) };

        t.info = accent;
        t.success = f.success;
        t.green = f.success;
        t.blue = f.link;

        t.accent = row_hover;
        t.accent_foreground = f.text1;
        t.popover = popover;
        t.popover_foreground = f.text1;
        t.colors.list = f.card;
        t.list_hover = row_hover;
        t.list_active = row_selected;
        t.list_active_border = transparent;

        t.table = f.card;
        t.table_even = f.card;
        t.table_head = f.card;
        t.table_head_foreground = f.text2;
        t.table_hover = row_hover;
        t.table_active = row_selected;
        t.table_active_border = transparent;
        t.table_row_border = f.divider;

        t.title_bar = f.chrome;
        t.title_bar_border = transparent;
        t.status_bar = f.layer;
        t.status_bar_border = f.stroke;
    });

    cx.set_global(f);
}

fn light_palette(mica: bool) -> Fluent {
    Fluent {
        dark: false,
        scale: 1.,
        chrome: if mica { ca(0xf3f3f3, 0.) } else { c(0xf3f3f3) },
        layer: if mica { ca(0xffffff, 0.5) } else { c(0xf9f9f9) },
        chrome_solid: c(0xf3f3f3),
        layer_solid: c(0xf9f9f9),
        card: c(0xffffff),
        stroke: c(0xe5e5e5),
        divider: c(0xf0f0f0),
        subtle_hover: ca(0x000000, 0.037),
        subtle_pressed: ca(0x000000, 0.024),
        text1: c(0x1b1b1b),
        text2: c(0x5f5f5f),
        text3: c(0x8b8b8b),
        accent: c(0x005fb8),
        on_accent: c(0xffffff),
        critical: c(0xc42b1c),
        attention_bg: c(0xe8f1fb),
        success: c(0x1a8a3c),
        link: c(0x0055b3),
    }
}

fn dark_palette(mica: bool) -> Fluent {
    Fluent {
        dark: true,
        scale: 1.,
        chrome: if mica { ca(0x202020, 0.) } else { c(0x202020) },
        layer: if mica { ca(0x3a3a3a, 0.3) } else { c(0x272727) },
        chrome_solid: c(0x202020),
        layer_solid: c(0x272727),
        card: c(0x2b2b2b),
        stroke: c(0x1d1d1d),
        divider: c(0x353535),
        subtle_hover: ca(0xffffff, 0.06),
        subtle_pressed: ca(0xffffff, 0.04),
        text1: c(0xffffff),
        text2: c(0xc5c5c5),
        text3: c(0x9d9d9d),
        accent: c(0x60cdff),
        on_accent: c(0x000000),
        critical: c(0xff99a4),
        attention_bg: c(0x1c2b3a),
        success: c(0x6ccb5f),
        link: c(0x60cdff),
    }
}

