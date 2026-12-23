//! Icons: MPVg's own player icons (the same SVGs as the GTK version, under `mpvg/`)
//! and GPUI Kit's Lucide catalog for everything else (`icons/<name>.svg`).

use gpui_kit::{AssetSource, Result, SharedString};
use std::borrow::Cow;

macro_rules! mpvg_icons {
    ($($name:literal),* $(,)?) => {
        const MPVG_ICONS: &[(&str, &[u8])] = &[
            $((concat!("mpvg/", $name, ".svg"),
               include_bytes!(concat!("../../data/icons/scalable/actions/mpvg-", $name, "-symbolic.svg"))),)*
        ];
    };
}

mpvg_icons!(
    "audio", "fullscreen", "fullscreen-exit", "go-back", "open-menu", "pause", "play",
    "seek-backward", "seek-forward", "stats", "stop", "subtitles", "volume-high", "volume-low",
    "volume-medium", "volume-muted",
);

pub const APP_ICON: &[u8] = include_bytes!("../../data/icons/scalable/apps/io.github.m110s.MPVg.svg");

/// The app icon as an image (About, welcome page)
pub fn app_icon() -> std::sync::Arc<gpui_kit::Image> {
    static ICON: std::sync::OnceLock<std::sync::Arc<gpui_kit::Image>> = std::sync::OnceLock::new();
    ICON.get_or_init(|| std::sync::Arc::new(gpui_kit::Image::from_bytes(gpui_kit::ImageFormat::Svg, APP_ICON.to_vec())))
        .clone()
}

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, data)) = MPVG_ICONS.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(data)));
        }
        gpui_kit::assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut out: Vec<SharedString> =
            MPVG_ICONS.iter().filter(|(p, _)| p.starts_with(path)).map(|(p, _)| (*p).into()).collect();
        out.extend(gpui_kit::assets::AllAssets.list(path)?);
        Ok(out)
    }
}
