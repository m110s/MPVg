<p align="center">
  <img src="data/icons/scalable/apps/io.github.m110s.MPVg.svg" width="128" alt="MPVg icon">
</p>

<h1 align="center">MPVg</h1>

<p align="center">A video player for the GNOME desktop — Rust, GTK4 and libadwaita, with mpv for video.</p>

MPVg plays videos with mpv and keeps the interface out of the way: the controls float over the
video and hide while you watch. Files open from the file manager, from bookmarked folders, from the
recent list or from a DLNA media server on your network. It also runs on Windows 10 / 11, see
[Install (Windows)](#install-windows).

### Two styles for the controls

The default style has **floating bars** — rounded, with adjustable opacity. Turn on
*Preferences › General › Interface › Edge-to-edge bars - full transparency* for the other style:
the bars stretch to the window edges with only a soft gradient behind them, so nothing covers the
picture. *Popover opacity* sets the background of the menus in both styles.

<table>
  <tr>
    <th width="50%">Floating bars (default)</th>
    <th width="50%">Edge-to-edge bars — full transparency</th>
  </tr>
  <tr>
    <td><img src="data/screenshots/main.png" alt="Floating bars"></td>
    <td><img src="data/screenshots/main-edge.png" alt="Edge-to-edge bars"></td>
  </tr>
  <tr>
    <td><img src="data/screenshots/tracks.png" alt="Subtitle menu with floating bars"></td>
    <td><img src="data/screenshots/tracks-edge.png" alt="Subtitle menu with edge-to-edge bars"></td>
  </tr>
  <tr>
    <td colspan="2"><sub><b>Subtitle menu</b> — tracks from the file, external files, and <i>Load</i>.</sub></td>
  </tr>
  <tr>
    <td><img src="data/screenshots/preferences.png" alt="Preferences: subtitle style"><br><sub><b>Preferences › Subtitle</b> — font, size and scale, encoding and style.</sub></td>
    <td><img src="data/screenshots/preferences-edge.png" alt="Preferences: edge-to-edge bars and popover opacity"><br><sub><b>Preferences › General</b> — the edge-to-edge switch and popover opacity.</sub></td>
  </tr>
</table>

## Features

- **mpv playback** through libmpv's render API in a GTK4 window, with hardware decoding (VA-API by
  default) and display-synchronized frames (`video-sync=display-resample`).
- **Floating controls** that hide after a few seconds without mouse movement — rounded bars with
  adjustable opacity, or edge-to-edge bars with a soft gradient.
- **Seek bar** with smooth scrubbing, chapter marks, and a preview on hover: a thumbnail (from a
  second, invisible mpv instance), the chapter name and the time.
- **Audio and subtitle tracks** — menus built from mpv's track list; add subtitle files with
  *Load* or by dropping them on the video.
- **Subtitle style** — font, size, scale (also for ASS/SSA), bold and italic, border, shadow,
  bottom margin and character encoding.
- **Remembers the playback position** of every file (mpv's watch-later), including DLNA streams.
- **Open** — a file picker, plus a browser for your bookmarked folders with search.
- **Recent files** with search.
- **DLNA / UPnP** — browse a media server, search its folders, and play straight from it.
- **At the end of a video**: stop, repeat, or play the next file in the folder.
- **Window size follows the video** — a percentage of the screen you choose, keeping the aspect
  ratio (can be turned off).
- Single window: files opened from the file manager play in the running player. Drag and drop,
  keyboard shortcuts (*Menu › Keyboard Shortcuts*), mpv statistics overlay (`Shift+I`), the screen
  stays on while a video plays.

## Install (Flatpak)

A Flatpak bundle from the [Releases](https://github.com/m110s/MPVg/releases) page. It includes
mpv, FFmpeg and libplacebo; the GNOME 50 runtime comes from [Flathub](https://flathub.org).

1. Flatpak with the Flathub repository — already there on most distributions; if not, see
   [flathub.org/setup](https://flathub.org/setup) or add Flathub with:
   `flatpak remote-add --if-not-exists --user flathub https://dl.flathub.org/repo/flathub.flatpakrepo`
2. Download `mpvg.flatpak` from the [latest release](https://github.com/m110s/MPVg/releases/latest).
3. Install it (the GNOME runtime is downloaded from Flathub the first time):
   `flatpak install --user mpvg.flatpak`
4. Start *MPVg* from the app menu, or with `flatpak run io.github.m110s.MPVg`.

A newer version is installed the same way, over the old one. Remove: `flatpak uninstall --user io.github.m110s.MPVg`

Build the bundle yourself: `./flatpak/build.sh` (add `--install` to install it).

## Install (Windows)

From the [latest release](https://github.com/m110s/MPVg/releases/latest) (Windows 10 / 11, 64-bit):

- `MPVg-<version>-setup.exe` — installer; installs for the current user without administrator
  rights (or for all users) and can add MPVg to "Open with" for video files (never as the
  default app).
- `MPVg-<version>-portable.zip` — the same files as a folder; unpack it and run `mpvg.exe`.

Both include mpv; nothing else needs to be installed. The installer is not signed, so Windows
SmartScreen may warn the first time: *More info › Run anyway*. Settings are stored in
`%APPDATA%\mpvg`. The Windows version has the same features and look (built with GPUI Kit), see
[windows/README.md](windows/README.md).

## Building from source

Requirements: GTK 4.18+, libadwaita 1.8+, libmpv, Rust, and `glib-compile-resources` (GLib).
Optional: `ffprobe` (FFmpeg) — the window opens at the video's size when MPVg is started with a file.

On Arch Linux:

```
sudo pacman -S --needed rust gtk4 libadwaita mpv ffmpeg
```

Run without installing: `cargo run --release` · tests: `cargo test --release` (they need FFmpeg to
generate test media)

Install system-wide into `/usr/local`: `./install.sh` (asks for sudo itself) · for the current user
into `~/.local`: `./install.sh --user` · remove: the same command with `--uninstall`

Settings are stored in `~/.config/mpvg`.

## Status

A personal project, **vibe-coded with [Claude](https://claude.ai)**.

Developed and tested on Arch Linux with GNOME on Wayland and an AMD graphics card. It works for the
author's everyday use; expect rough edges elsewhere.

## Acknowledgements

MPVg builds on the code, ideas and design of other GTK video players:

- **[Celluloid](https://celluloid-player.github.io/)** — the mpv integration (OpenGL render
  context, frame rendering, file loading) is a port of Celluloid's code; also the resume of the
  playback position via mpv's watch-later and the draggable video area.
- **[EcoTubeHQ Player](https://github.com/ecotubehq/player)** — how mpv's event queue is drained,
  the seek bar in seconds, and the idea for this project.
- **[Cine](https://github.com/diegopvlk/Cine)** — the edge-to-edge bars with a gradient.

All three are licensed under the GPL 3.0.

## Credits

The video in the screenshots is *Tears of Steel* (© Blender Foundation — mango.blender.org, CC BY 3.0),
with its official English subtitles.

## License

GPL-3.0-or-later — see [LICENSE](LICENSE).
