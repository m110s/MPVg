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

    // Mesa prints "WARNING: radv is not a conformant Vulkan implementation, testing use only."
    // whenever a Vulkan device is created on GPUs not (yet) on Khronos' conformance list (e.g.
    // RDNA4 / RX 9060 XT): once for GDK's Vulkan probe, once for the thumbnail mpv (hwdec=auto-copy
    // tries vulkan-copy first — measured faster than vaapi-copy: 15 vs 11 thumbnails/s on 4K HEVC).
    // Purely informational → silenced, unless the user set the variable themselves.
    if std::env::var_os("MESA_VK_IGNORE_CONFORMANCE_WARNING").is_none() {
        std::env::set_var("MESA_VK_IGNORE_CONFORMANCE_WARNING", "1");
    }

    silence_gtk_frame_timing_warnings();

    // Use adapted window - original UI with MpvWrapper engine
    mpv_engine::window_adapted::run()

    // Simple full window (for testing)
    // mpv_engine::full_window::run()

    // Minimal test (for debugging)
    // mpv_engine::minimal_window::run()

    // Original window with old engine (deprecated)
    // window::run()
}

/// GTK 4.23/4.24 bug: its new frame-timing bookkeeping warns when popovers/menus are shown
/// ("gdk_frame_timings_discarded() called on already presented frame", "Duplicate call to
/// gdk_frame_timings_presented() with different values …", "gdk_frame_timings_presented()
/// called on discarded frame"). Reproducible with gtk4-demo and gnome-calculator, not caused by
/// mpvg (GNOME Discourse t/36355). Drops exactly these Gdk warnings; everything else is logged
/// as usual. Must run before the first GLib log message (g_log_set_writer_func).
fn silence_gtk_frame_timing_warnings() {
    use gtk::glib;
    glib::log_set_writer_func(|level, fields| {
        if level == glib::LogLevel::Warning {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str());
            if field("GLIB_DOMAIN") == Some("Gdk")
                && field("MESSAGE").is_some_and(|m| m.contains("gdk_frame_timings_"))
            {
                return glib::LogWriterOutput::Handled;
            }
        }
        glib::log_writer_default(level, fields)
    });
}
