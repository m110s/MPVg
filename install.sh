#!/bin/bash
# MPVg — native install (without Flatpak).
#
#   ./install.sh                     system-wide into /usr/local (asks for sudo when needed)
#   ./install.sh --user              for the current user into ~/.local (no sudo)
#   ./install.sh --uninstall         remove the system-wide install
#   ./install.sh --user --uninstall  remove the user install
#   PREFIX=/opt/app ./install.sh     another prefix for the system-wide install
#
# The program is built as the normal user (target/ never becomes root's), only
# copying uses sudo; "sudo ./install.sh" works too. Settings in ~/.config are
# never touched. Copies left in /usr/share by older install scripts are removed
# (only files no package owns).
#
# Shared script: the same body is used by Recast, Flacsmith, gSubtitler,
# MKV Processor, MPVg and Torrenter — only the "Project" block differs.
set -euo pipefail
SELF="$(realpath "$0")"
cd "$(dirname "$SELF")"

# ── Project ─────────────────────────────────────────────────────────────────

NAME="MPVg"
APP_ID="io.github.m110s.MPVg"
BIN="mpvg"                                          # target/release/$BIN
DESKTOP="data/io.github.m110s.MPVg.desktop"
ICON="data/icons/scalable/apps/io.github.m110s.MPVg.svg"
METAINFO="data/io.github.m110s.MPVg.metainfo.xml"  # "" when there is none
EXTRA_ICONS=()     # "source|path under icons/hicolor" — icons loaded from the theme at runtime
OLD_IDS=(rs.mpvg.MPVg)  # earlier app IDs whose installed files are removed
REQUIRES=(ffprobe)                                  # runtime tools (warning only)
# MIME types where the app becomes default only if none is set
DEFAULT_FOR=(video/mp4 video/x-matroska video/webm video/x-msvideo video/quicktime video/x-ms-wmv
             video/ogg video/mpeg video/mp2t video/x-m4v video/x-flv video/3gpp video/3gpp2)
post_install() { :; }                               # project-specific last step

# ── Common part ─────────────────────────────────────────────────────────────

MODE=system
ACTION=install
for arg in "$@"; do
    case "$arg" in
        --user) MODE=user ;;
        --uninstall) ACTION=uninstall ;;
        -h|--help) sed -n '2,8p' "$SELF" | sed 's/^# \{0,1\}//'; exit 0 ;;
        *) echo "Unknown option: $arg (see --help)" >&2; exit 2 ;;
    esac
done

die() { echo "Error: $*" >&2; exit 1; }
note() { echo "  $*"; }

REAL_USER="${SUDO_USER:-$(id -un)}"
REAL_HOME="$(getent passwd "$REAL_USER" | cut -d: -f6)"
SIZES="16 24 32 48 64 128 256 512"
# Where older install scripts put .desktop files and icons (overridable for tests).
LEGACY_SHARE="${LEGACY_SHARE:-/usr/share}"
LEGACY_BIN="${LEGACY_BIN:-/usr/bin}"

# First existing directory on the way to $1 is writable → no sudo needed.
writable() {
    local d="$1"
    while [[ ! -e "$d" ]]; do d="$(dirname "$d")"; done
    [[ -w "$d" ]]
}

if [[ $MODE == user ]]; then
    [[ $EUID -eq 0 ]] && die "--user installs for a normal user; run it without sudo."
    BIN_DIR="$HOME/.local/bin"
    SHARE="${XDG_DATA_HOME:-$HOME/.local/share}"
    SUDO=()
else
    PREFIX="${PREFIX:-/usr/local}"
    BIN_DIR="$PREFIX/bin"
    SHARE="$PREFIX/share"
    if [[ $EUID -eq 0 ]] || writable "$PREFIX"; then SUDO=(); else SUDO=(sudo); fi
fi
APPS="$SHARE/applications"
ICONS="$SHARE/icons/hicolor"
META="$SHARE/metainfo"

# Runs a command as the real user (also under sudo), with that user's cargo.
as_user() {
    if [[ $EUID -eq 0 && -n "${SUDO_USER:-}" ]]; then
        sudo -u "$SUDO_USER" -H env -u SUDO_USER -u SUDO_UID -u SUDO_GID -u SUDO_COMMAND \
            PATH="$REAL_HOME/.cargo/bin:$PATH" "$@"
    else
        "$@"
    fi
}

# File belongs to a distribution package → never removed.
owned_by_package() {
    command -v pacman >/dev/null && pacman -Qqo "$1" >/dev/null 2>&1 && return 0
    command -v dpkg >/dev/null && dpkg -S "$1" >/dev/null 2>&1 && return 0
    command -v rpm >/dev/null && rpm -qf "$1" >/dev/null 2>&1 && return 0
    return 1
}

REMOVED=0
remove_file() {
    local f="$1" sudo=()
    [[ -e "$f" || -L "$f" ]] || return 0
    if owned_by_package "$f"; then
        note "kept $f (belongs to a package)"
        return 0
    fi
    writable "$(dirname "$f")" || [[ $EUID -eq 0 ]] || sudo=(sudo)
    "${sudo[@]}" rm -f "$f"
    note "removed $f"
    REMOVED=$((REMOVED + 1))
}

# All files of one app ID under a share directory (+ optional binary).
remove_app_files() {
    local share="$1" id="$2" bin="${3:-}"
    [[ -n "$bin" ]] && remove_file "$bin"
    remove_file "$share/applications/$id.desktop"
    remove_file "$share/metainfo/$id.metainfo.xml"
    remove_file "$share/metainfo/$id.appdata.xml"
    remove_file "$share/icons/hicolor/scalable/apps/$id.svg"
    remove_file "$share/icons/hicolor/symbolic/apps/$id-symbolic.svg"
    local s
    for s in $SIZES; do remove_file "$share/icons/hicolor/${s}x${s}/apps/$id.png"; done
}

refresh_caches() {
    local share="$1" sudo=()
    writable "$share" || [[ $EUID -eq 0 ]] || sudo=(sudo)
    if [[ -d "$share/applications" ]] && command -v update-desktop-database >/dev/null; then
        "${sudo[@]}" update-desktop-database "$share/applications" 2>/dev/null || true
    fi
    if [[ -d "$share/icons/hicolor" ]] && command -v gtk-update-icon-cache >/dev/null; then
        "${sudo[@]}" gtk-update-icon-cache -f -t "$share/icons/hicolor" 2>/dev/null || true
    fi
}

# Copies from older install scripts and older app IDs.
cleanup_legacy() {
    local id
    if [[ $MODE == system && "$LEGACY_SHARE" != "$SHARE" ]]; then
        remove_app_files "$LEGACY_SHARE" "$APP_ID" "$LEGACY_BIN/$BIN"
        for e in "${EXTRA_ICONS[@]}"; do remove_file "$LEGACY_SHARE/icons/hicolor/${e#*|}"; done
    fi
    for id in "${OLD_IDS[@]}"; do
        remove_app_files "$SHARE" "$id"
        [[ $MODE == system && "$LEGACY_SHARE" != "$SHARE" ]] && remove_app_files "$LEGACY_SHARE" "$id"
    done
    return 0
}

refresh_all() {
    refresh_caches "$SHARE"
    if [[ $MODE == system && "$LEGACY_SHARE" != "$SHARE" ]]; then refresh_caches "$LEGACY_SHARE"; fi
}

# ── Uninstall ───────────────────────────────────────────────────────────────

if [[ $ACTION == uninstall ]]; then
    echo "Removing $NAME ($MODE install)…"
    remove_app_files "$SHARE" "$APP_ID" "$BIN_DIR/$BIN"
    for e in "${EXTRA_ICONS[@]}"; do remove_file "$ICONS/${e#*|}"; done
    cleanup_legacy
    refresh_all
    if [[ $REMOVED -eq 0 ]]; then
        echo "$NAME was not installed ($MODE install, $BIN_DIR)."
    else
        echo "$NAME removed."
    fi
    [[ -d "$REAL_HOME/.config/$BIN" ]] && echo "Settings in $REAL_HOME/.config/$BIN were kept."
    exit 0
fi

# ── Install ─────────────────────────────────────────────────────────────────

[[ $EUID -eq 0 && -z "${SUDO_USER:-}" ]] && \
    die "run as a normal user (the script calls sudo itself) or via sudo, not from a root shell."

for f in "$DESKTOP" "$ICON" ${METAINFO:+"$METAINFO"}; do
    [[ -f "$f" ]] || die "$f is missing."
done
for e in "${EXTRA_ICONS[@]}"; do [[ -f "${e%%|*}" ]] || die "${e%%|*} is missing."; done

missing=()
for tool in "${REQUIRES[@]}"; do command -v "$tool" >/dev/null || missing+=("$tool"); done
if [[ ${#missing[@]} -gt 0 ]]; then
    echo "Warning: $NAME needs ${missing[*]} at runtime — install it with your package manager."
fi

echo "Building $NAME…"
as_user cargo build --release
[[ -x "target/release/$BIN" ]] || die "target/release/$BIN was not built."

TMP="$(mktemp -d)"
trap 'rm -rf "$TMP"' EXIT

# .desktop with the full path in Exec — works even when $BIN_DIR is not in PATH.
sed -E "s|^Exec=$BIN([[:space:]]\|$)|Exec=$BIN_DIR/$BIN\1|" "$DESKTOP" > "$TMP/app.desktop"
if command -v desktop-file-validate >/dev/null; then
    desktop-file-validate "$TMP/app.desktop" || echo "Warning: the .desktop file has problems (see above)."
fi

# PNG sizes for environments that do not read SVG app icons.
if command -v rsvg-convert >/dev/null; then
    for s in $SIZES; do rsvg-convert -w "$s" -h "$s" "$ICON" -o "$TMP/$s.png"; done
fi

echo "Installing into $BIN_DIR and $SHARE…"
"${SUDO[@]}" install -Dm755 "target/release/$BIN" "$BIN_DIR/$BIN"
"${SUDO[@]}" install -Dm644 "$TMP/app.desktop" "$APPS/$APP_ID.desktop"
"${SUDO[@]}" install -Dm644 "$ICON" "$ICONS/scalable/apps/$APP_ID.svg"
for s in $SIZES; do
    if [[ -f "$TMP/$s.png" ]]; then
        "${SUDO[@]}" install -Dm644 "$TMP/$s.png" "$ICONS/${s}x${s}/apps/$APP_ID.png"
    fi
done
if [[ -n "$METAINFO" ]]; then
    "${SUDO[@]}" install -Dm644 "$METAINFO" "$META/$APP_ID.metainfo.xml"
fi
for e in "${EXTRA_ICONS[@]}"; do
    "${SUDO[@]}" install -Dm644 "${e%%|*}" "$ICONS/${e#*|}"
done

cleanup_legacy
refresh_all

# Default-app entries that point to an older app ID move to the current one
# (otherwise links and files keep opening a .desktop file that no longer exists).
if [[ ${#OLD_IDS[@]} -gt 0 ]]; then
    if [[ $EUID -eq 0 ]]; then MIMEAPPS="$REAL_HOME/.config/mimeapps.list"
    else MIMEAPPS="${XDG_CONFIG_HOME:-$HOME/.config}/mimeapps.list"; fi
    for id in "${OLD_IDS[@]}"; do
        if [[ -f "$MIMEAPPS" ]] && grep -qF "$id.desktop" "$MIMEAPPS"; then
            as_user sed -i "s/\(^\|[=;]\)${id//./\\.}\.desktop/\1$APP_ID.desktop/g" "$MIMEAPPS"
            echo "Default-app entries moved from $id to $APP_ID."
        fi
    done
fi

# Default app only for MIME types that have no default yet (never overrides a choice).
if [[ ${#DEFAULT_FOR[@]} -gt 0 ]] && command -v xdg-mime >/dev/null; then
    set_count=0
    for mime in "${DEFAULT_FOR[@]}"; do
        if [[ -z "$(as_user xdg-mime query default "$mime" 2>/dev/null)" ]]; then
            as_user xdg-mime default "$APP_ID.desktop" "$mime" 2>/dev/null && set_count=$((set_count + 1))
        fi
    done
    [[ $set_count -gt 0 ]] && echo "$NAME is now the default for $set_count file type(s) that had no default app."
fi

post_install

# The other kind of install hides or duplicates this one.
if [[ $MODE == system ]]; then
    if [[ -e "$REAL_HOME/.local/share/applications/$APP_ID.desktop" || -e "$REAL_HOME/.local/bin/$BIN" ]]; then
        echo "Note: a user install exists in ~/.local and takes precedence — remove it with: ./install.sh --user --uninstall"
    fi
else
    if [[ -e "/usr/local/share/applications/$APP_ID.desktop" || -e "$LEGACY_SHARE/applications/$APP_ID.desktop" ]]; then
        echo "Note: a system-wide install exists too; this user install takes precedence (remove that one with: ./install.sh --uninstall)."
    fi
    [[ ":$PATH:" == *":$BIN_DIR:"* ]] || echo "Note: $BIN_DIR is not in PATH — the menu entry works, the '$BIN' command needs the full path."
fi

echo "$NAME installed: $BIN_DIR/$BIN"
