// src/main.rs
use std::alloc::System;

#[global_allocator]
static GLOBAL: System = System;

mod styles;
mod mpv_engine;
mod dlna;
mod config;

fn main() -> gtk::glib::ExitCode {
    // Force OpenGL backend to avoid Vulkan warnings
    std::env::set_var("GSK_RENDERER", "gl");

    // Use adapted window - original UI with MpvWrapper engine
    mpv_engine::window_adapted::run()

    // Simple full window (for testing)
    // mpv_engine::full_window::run()

    // Minimal test (for debugging)
    // mpv_engine::minimal_window::run()

    // Original window with old engine (deprecated)
    // window::run()
}
