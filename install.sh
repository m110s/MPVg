#!/bin/bash

# MPVg Installation Script
set -e

# Colors for output
RED='\033[0;31m'
GREEN='\033[0;32m'
BLUE='\033[0;34m'
YELLOW='\033[1;33m'
NC='\033[0m' # No Color

# App info
APP_NAME="mpvg"
APP_ID="rs.mpvg.MPVg"
APP_DISPLAY_NAME="MPVg"
BINARY_NAME="mpvg"

echo -e "${BLUE}🚀 Installing MPVg Player...${NC}"

# Get the original user info when running with sudo
if [[ -n "$SUDO_USER" ]]; then
    ORIGINAL_USER="$SUDO_USER"
    ORIGINAL_HOME=$(getent passwd "$SUDO_USER" | cut -d: -f6)
else
    ORIGINAL_USER="$USER"
    ORIGINAL_HOME="$HOME"
fi

# Check if running as root for system installation
if [[ $EUID -eq 0 ]]; then
    echo -e "${YELLOW}⚠️  Running as root - installing system-wide${NC}"
    echo -e "${BLUE}👤 Original user: $ORIGINAL_USER${NC}"
    USER_INSTALL=false
    INSTALL_DIR="/usr/local/bin"
    DESKTOP_DIR="/usr/share/applications"
    ICON_DIR="/usr/share/icons/hicolor"
    # Config goes to original user's home, not root's
    CONFIG_DIR="$ORIGINAL_HOME/.config/mpvg"
else
    echo -e "${BLUE}📁 Installing for current user${NC}"
    USER_INSTALL=true
    INSTALL_DIR="$HOME/.local/bin"
    DESKTOP_DIR="$HOME/.local/share/applications"
    ICON_DIR="$HOME/.local/share/icons/hicolor"
    CONFIG_DIR="$HOME/.config/mpvg"
fi

# Clean up conflicting installation from the other install mode
if [[ $EUID -eq 0 ]]; then
    # System install — remove leftover user install
    USER_DESKTOP="$ORIGINAL_HOME/.local/share/applications/$APP_ID.desktop"
    USER_BINARY="$ORIGINAL_HOME/.local/bin/$APP_NAME"
    if [[ -f "$USER_DESKTOP" ]]; then
        echo -e "${YELLOW}🧹 Removing conflicting user desktop file...${NC}"
        rm -f "$USER_DESKTOP"
        sudo -u "$ORIGINAL_USER" update-desktop-database "$ORIGINAL_HOME/.local/share/applications/" 2>/dev/null || true
    fi
    if [[ -f "$USER_BINARY" ]]; then
        echo -e "${YELLOW}🧹 Removing conflicting user binary...${NC}"
        rm -f "$USER_BINARY"
    fi
else
    # User install — remove leftover system install
    if [[ -f "/usr/share/applications/$APP_ID.desktop" ]]; then
        echo -e "${YELLOW}⚠️  System install detected at /usr/share/applications/$APP_ID.desktop${NC}"
        echo -e "${YELLOW}   Run 'sudo rm /usr/share/applications/$APP_ID.desktop' to avoid conflicts${NC}"
    fi
fi

# Create directories
echo -e "${BLUE}📂 Creating directories...${NC}"
mkdir -p "$INSTALL_DIR"
mkdir -p "$DESKTOP_DIR"
mkdir -p "$ICON_DIR/48x48/apps"
mkdir -p "$ICON_DIR/64x64/apps"
mkdir -p "$ICON_DIR/128x128/apps"
mkdir -p "$ICON_DIR/256x256/apps"
mkdir -p "$ICON_DIR/scalable/apps"

# Create config directory with proper ownership
if [[ $EUID -eq 0 ]] && [[ -n "$SUDO_USER" ]]; then
    # Running as root with sudo - create config dir for original user
    sudo -u "$ORIGINAL_USER" mkdir -p "$CONFIG_DIR"
else
    # Running as normal user
    mkdir -p "$CONFIG_DIR"
fi

# Build the application
echo -e "${BLUE}🔨 Building MPVg...${NC}"
if [[ $EUID -eq 0 ]] && [[ -n "$SUDO_USER" ]]; then
    # Build as original user to avoid permission issues
    echo -e "${BLUE}👤 Building as user: $ORIGINAL_USER${NC}"
    sudo -u "$ORIGINAL_USER" cargo build --release
else
    cargo build --release
fi

if [ ! -f "target/release/$BINARY_NAME" ]; then
    echo -e "${RED}❌ Build failed - binary not found!${NC}"
    exit 1
fi

# Install binary
echo -e "${BLUE}📦 Installing binary...${NC}"
cp "target/release/$BINARY_NAME" "$INSTALL_DIR/$APP_NAME"
chmod +x "$INSTALL_DIR/$APP_NAME"

# Install icons
echo -e "${BLUE}🎨 Installing icons...${NC}"

# Look for icon in the project directory first
ICON_FILE=""
if [ -f "mpvg.svg" ]; then
    ICON_FILE="mpvg.svg"
elif [ -f "mpvg-icon.svg" ]; then
    ICON_FILE="mpvg-icon.svg"
elif [ -f "icons/mpvg.svg" ]; then
    ICON_FILE="icons/mpvg.svg"
elif [ -f "icon.svg" ]; then
    ICON_FILE="icon.svg"
fi

if [ -n "$ICON_FILE" ]; then
    echo -e "${GREEN}📁 Found icon file: $ICON_FILE${NC}"
    # Install SVG (scalable)
    cp "$ICON_FILE" "$ICON_DIR/scalable/apps/$APP_ID.svg"

    # Generate PNG icons if rsvg-convert is available
    if command -v rsvg-convert &> /dev/null; then
        echo -e "${BLUE}📐 Generating PNG icons...${NC}"
        rsvg-convert -w 48 -h 48 "$ICON_FILE" > "$ICON_DIR/48x48/apps/$APP_ID.png"
        rsvg-convert -w 64 -h 64 "$ICON_FILE" > "$ICON_DIR/64x64/apps/$APP_ID.png"
        rsvg-convert -w 128 -h 128 "$ICON_FILE" > "$ICON_DIR/128x128/apps/$APP_ID.png"
        rsvg-convert -w 256 -h 256 "$ICON_FILE" > "$ICON_DIR/256x256/apps/$APP_ID.png"
    else
        echo -e "${YELLOW}⚠️  rsvg-convert not found, only SVG icon installed${NC}"
    fi
else
    echo -e "${YELLOW}⚠️  No icon file found, skipping icon installation${NC}"
fi

# Create .desktop file
echo -e "${BLUE}🖥️  Creating desktop entry...${NC}"
cat > "$DESKTOP_DIR/$APP_ID.desktop" << EOF
[Desktop Entry]
Version=1.0
Type=Application
Name=MPVg
Comment=Modern video player powered by MPV
Icon=$APP_ID
Exec=$INSTALL_DIR/$APP_NAME %U
Terminal=false
Categories=AudioVideo;Video;Player;GTK;
MimeType=video/mp4;video/x-matroska;video/webm;video/vnd.avi;video/avi;video/x-avi;video/x-msvideo;video/msvideo;video/quicktime;video/x-ms-wmv;video/x-ms-wmx;video/ogg;video/x-ogm+ogg;video/x-ogm;video/x-theora;video/x-theora+ogg;video/mpeg;video/x-mpeg2;video/x-mpeg3;video/mp2t;video/x-m4v;video/divx;video/vnd.divx;video/flv;video/x-flv;video/3gp;video/3gpp;video/3gpp2;video/dv;video/x-flic;video/fli;video/mkv;
Keywords=video;player;media;mpv;movie;film;
StartupNotify=true
EOF

# Make desktop file executable
chmod 644 "$DESKTOP_DIR/$APP_ID.desktop"

# Validate desktop file if possible
if command -v desktop-file-validate &> /dev/null; then
    if desktop-file-validate "$DESKTOP_DIR/$APP_ID.desktop"; then
        echo -e "${GREEN}✅ Desktop file validated${NC}"
    else
        echo -e "${RED}❌ Desktop file validation failed${NC}"
    fi
fi

# Update desktop database
echo -e "${BLUE}🔄 Updating desktop database...${NC}"
if [ "$USER_INSTALL" = true ]; then
    if command -v update-desktop-database &> /dev/null; then
        update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true
    fi
    if command -v gtk-update-icon-cache &> /dev/null; then
        gtk-update-icon-cache "$HOME/.local/share/icons/hicolor" 2>/dev/null || true
    fi
else
    if command -v update-desktop-database &> /dev/null; then
        update-desktop-database "/usr/share/applications" 2>/dev/null || true
    fi
    if command -v gtk-update-icon-cache &> /dev/null; then
        gtk-update-icon-cache "/usr/share/icons/hicolor" 2>/dev/null || true
    fi
fi

# Register MIME type handlers
echo -e "${BLUE}🔗 Registering MIME type handlers...${NC}"
if [ "$USER_INSTALL" = true ]; then
    # Register as handler for video files
    if command -v xdg-mime &> /dev/null; then
        for mime in video/mp4 video/x-matroska video/webm video/vnd.avi video/avi video/x-avi video/x-msvideo video/msvideo video/quicktime video/x-ms-wmv video/x-ms-wmx video/ogg video/x-ogm+ogg video/x-ogm video/x-theora video/x-theora+ogg video/mpeg video/x-mpeg2 video/x-mpeg3 video/mp2t video/x-m4v video/divx video/vnd.divx video/flv video/x-flv video/3gp video/3gpp video/3gpp2 video/dv video/mkv; do
            xdg-mime default "$APP_ID.desktop" "$mime" 2>/dev/null || true
        done
        echo -e "${GREEN}✅ Registered as video/audio file handler${NC}"
    fi
else
    echo -e "${YELLOW}⚠️  System-wide MIME handler registration requires user-level setup${NC}"
    echo -e "${YELLOW}   Each user can run: xdg-mime default $APP_ID.desktop video/mp4${NC}"
fi

# Add to PATH if user install and not already there
if [ "$USER_INSTALL" = true ]; then
    if [[ ":$PATH:" != *":$HOME/.local/bin:"* ]]; then
        echo -e "${YELLOW}📝 Adding ~/.local/bin to PATH in ~/.bashrc${NC}"
        echo 'export PATH="$HOME/.local/bin:$PATH"' >> "$HOME/.bashrc"
        echo -e "${YELLOW}🔄 Please run: source ~/.bashrc or restart your terminal${NC}"
    fi
fi

# Success message
echo -e "${GREEN}✅ MPVg Player installed successfully!${NC}"
echo ""
echo -e "${BLUE}📍 Installation details:${NC}"
echo -e "   Binary: ${YELLOW}$INSTALL_DIR/$APP_NAME${NC}"
echo -e "   Desktop: ${YELLOW}$DESKTOP_DIR/$APP_ID.desktop${NC}"
echo -e "   Icons: ${YELLOW}$ICON_DIR/*/apps/$APP_ID.*${NC}"
echo -e "   Config: ${YELLOW}$CONFIG_DIR${NC}"
if [[ $EUID -eq 0 ]] && [[ -n "$SUDO_USER" ]]; then
    echo -e "   ${GREEN}✅ Config will be created in user's home directory${NC}"
fi
echo ""
echo -e "${GREEN}🚀 You can now launch MPVg from:${NC}"
echo -e "   • Application menu"
echo -e "   • Command line: ${YELLOW}$APP_NAME${NC}"
echo -e "   • Activities overview"
echo -e "   • Opening video/audio files (registered handler)"
echo ""
echo -e "${BLUE}💡 To uninstall, run: ./uninstall.sh with same privileges${NC}"
