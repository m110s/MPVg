//! MPVg logic without UI, shared by the GTK version (Linux) and the GPUI version
//! (`windows/`): settings and recent files (`config`), the DLNA client (`dlna`),
//! folder browsing, "play next in folder", time formatting, watch-later cleanup (`media`).

pub mod config;
pub mod dlna;
pub mod media;
pub mod tracks;
