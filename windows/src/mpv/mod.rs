//! libmpv video for GPUI (see player.rs and surface.rs)

#[cfg(windows)]
mod d3d11;
mod ffi;
mod gl_context;
mod player;
mod surface;
mod thumbnailer;

pub use player::{EndFileReason, MpvEvent, Player};
pub use surface::Video;
pub use thumbnailer::{Thumb, Thumbnailer};
