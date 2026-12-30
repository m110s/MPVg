# MPVg for Windows

The same player as the GTK/libadwaita version, with a [GPUI Kit](https://gpui-kit.com) UI
and the video in libmpv. Everything that is not UI comes from `../crates/mpvg-core`, which
the Linux version also uses: settings, recent files, bookmarks and folder browsing, the
DLNA client, track labels and the watch-later folder (`%APPDATA%\mpvg`, the same files as
on Linux).

## Install

GitHub Actions builds the app on every push to `windows-gui` / `master`
(Actions › Windows build › Artifacts):

- `MPVg-<version>-<commit>-setup`: installer. It installs for the current user without
  administrator rights (or for all users), adds a Start menu entry, an uninstaller and
  (optional) adds MPVg to "Open with" for video files (never as the default app; choose it
  in Settings › Default apps if you want).
- `MPVg-<version>-<commit>-portable`: the same files as a folder; run `mpvg.exe` from it.

Both carry `bin\libmpv-2.dll` with its license in `licenses\`. Nothing else needs to be
installed. Settings, recent files and playback positions stay after uninstalling.

## Build

Requirements: Rust (MSVC toolchain) and Visual Studio Build Tools with the C++ workload and
the Windows SDK. At run time the app looks for libmpv in `bin\` next to `mpvg.exe`, then
next to it, then on the DLL search path.

```powershell
cd windows
cargo run                 # debug, with a console for the log
cargo build --release     # target\release\mpvg.exe, no console
```

The installer: put `mpvg.exe`, `bin\` and `licenses\` in one folder and run
[Inno Setup 6](https://jrsoftware.org/isinfo.php)
(`iscc /DAppVersion=1.1.4 /DStageDir=<folder> windows\installer\mpvg.iss`), or see
`.github/workflows/windows.yml`. The exe carries the icon and version info (`build.rs`).

This folder is its own Cargo workspace with its own `Cargo.lock`, so the GPUI stack stays
out of the Linux and Flatpak build. It also builds and runs on Linux for development
(libmpv from the system, an offscreen EGL context; the Preferences icons need the Segoe
Fluent Icons font).

### How the video works

mpv draws the video by itself, with its own Direct3D 11 swap chain, into a child window that
lies **under** the interface (`src/mpv/window.rs`). The decoded frame never leaves the GPU, so
4K also plays on weak laptops. The GPUI window is transparent where the video is; the header
bar, the controls, the popovers and the seek bar preview are drawn over it like on Linux. This
needs one small change in GPUI's Direct3D renderer, see `vendor/README.md`.

The older way is kept as a fallback: `MPVG_VIDEO_BACKEND=d3d11|opengl|sw` makes mpv render
through its render API, and each frame is read back and handed to GPUI as an image.

When too many frames come late, mpv's `fast` profile takes over until the app is closed (the
log says so). Seek bar thumbnails come from a second, invisible mpv (as in the GTK version).

## Testing

- `mpvg.exe <video | URL>` plays it; a second start passes the file to the running window.
  A subtitle file passed while a video plays is added to it.
- `MPVG_VIDEO=<file>` plays a file at start, `MPVG_PREFS=0…8` opens Settings on
  that page, `MPVG_MPV_OPTS="key=val;key=val"` passes extra mpv options.
- The log is `%APPDATA%\mpvg\mpvg-windows.log`.

## Status

- [x] Floating header and controls (or edge-to-edge bars), auto-hide with the cursor
- [x] Open (Load, bookmark folders), DLNA (browse, search), Recent; one popover at a time
- [x] Seek bar with chapter marks, hover preview with thumbnails, keyframe seeks while
      dragging and an exact seek on release; time / remaining time
- [x] Audio and subtitle tracks, external subtitles (Load, drag and drop), volume popover,
      mute, statistics, fullscreen
- [x] Window follows the video size (`window_scale` % of the monitor), resume position
      (watch-later), "When video ends" (stop / repeat / next in folder)
- [x] Settings (Ctrl+,): a page of the window with navigation and search, the same options as
      Preferences on Linux in more groups; keyboard shortcuts and About are pages in it
- [x] Screen saver and sleep blocked while playing, single instance
