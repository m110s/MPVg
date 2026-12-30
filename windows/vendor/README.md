# Patched dependency

`gpui_renderer_d3d11` 0.3.0 from crates.io (Apache-2.0, see its `LICENSE-APACHE`) with one
change in `src/directx_renderer.rs`: the DirectComposition target is created with
`topmost = true`, so the interface is drawn **above** child windows of the main window.
mpv renders the video into such a child window (`src/mpv/window.rs`).

`[patch.crates-io]` in `windows/Cargo.toml` puts it in place. When GPUI is updated: copy the new
version of the crate here and repeat the change.
