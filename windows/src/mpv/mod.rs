//! libmpv video for GPUI (see player.rs and surface.rs)

#[cfg(windows)]
mod d3d11;
mod ffi;
mod gl_context;
mod player;
mod surface;
mod thumbnailer;
#[cfg(windows)]
mod window;

pub use player::{EndFileReason, MpvEvent, Player};
pub use surface::Video;
pub use thumbnailer::{Thumb, Thumbnailer};

/// mpv draws into a window of its own under the interface (Windows, see `window.rs`).
/// `MPVG_VIDEO_BACKEND` picks one of the older ways, through the render API.
pub fn native_window() -> bool {
    cfg!(windows) && std::env::var("MPVG_VIDEO_BACKEND").map_or(true, |v| v.is_empty() || v == "window")
}
