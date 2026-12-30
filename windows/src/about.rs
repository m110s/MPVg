//! Settings › About (Linux: AdwAboutDialog): icon, name, version, description, developers,
//! license, website, the players MPVg took ideas from. The Windows installer carries
//! libmpv with its license.

use crate::fluent::{Fluent, glyph, icon};
use crate::settings_ui::{Card, Section, about_card, links};

const NAME: &str = "MPVg";
const COMMENTS: &str = "Video player powered by mpv";
const DEVELOPERS: &str = "Milos, Claude.ai";
const COPYRIGHT: &str = "© 2025–2026";
const WEBSITE: &[(&str, &str)] =
    &[("github.com/m110s/MPVg", "https://github.com/m110s/MPVg"), ("Report an issue", "https://github.com/m110s/MPVg/issues")];
const LICENSE: &[(&str, &str)] = &[("GNU GPL v3.0", "https://www.gnu.org/licenses/gpl-3.0.html")];
/// Bundled with the Windows version
const MPV: &[(&str, &str)] = &[("mpv.io (GPL v3)", "https://mpv.io")];
/// Linux: About › "Inspired by"
const INSPIRED_BY: &[(&str, &str)] = &[
    ("Celluloid", "https://celluloid-player.github.io/"),
    ("EcoTubeHQ Player", "https://github.com/ecotubehq/player"),
    ("Cine", "https://github.com/diegopvlk/Cine"),
];

/// Settings › About
pub fn sections(f: &Fluent) -> Vec<Section> {
    vec![
        Section::new(
            "",
            vec![
                about_card(crate::assets::app_icon(), NAME, env!("CARGO_PKG_VERSION"), COMMENTS, f),
                Card::new(glyph(icon::GLOBE), "Website").about("Source code and new versions").control(links("website", WEBSITE)),
                Card::new(glyph(icon::CONTACT), "Developers").about(DEVELOPERS),
                Card::new(glyph(icon::DOCUMENT), "License").about(COPYRIGHT).control(links("license", LICENSE)),
            ],
        ),
        Section::new(
            "Thanks to",
            vec![
                Card::new(glyph(icon::VIDEO), "mpv").about("Plays the videos; comes with MPVg").control(links("mpv", MPV)),
                Card::new(glyph(icon::STAR), "Inspired by").about("Players MPVg took ideas from").control(links("inspired", INSPIRED_BY)),
            ],
        ),
    ]
}
