#!/bin/bash

# MPVg Binary Installation Script (no compilation required)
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

echo -e "${BLUE}🚀 Installing MPVg Player (binary distribution)...${NC}"

# Check if binary exists
if [ ! -f "$BINARY_NAME" ]; then
    echo -e "${RED}❌ Binary '$BINARY_NAME' not found in current directory!${NC}"
    echo -e "${YELLOW}💡 Make sure you're running this script from the mpvg-binary directory${NC}"
    exit 1
fi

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
    CONFIG_DIR="$ORIGINAL_HOME/.config/mpvg"
else
    echo -e "${BLUE}📁 Installing for current user${NC}"
    USER_INSTALL=true
    INSTALL_DIR="$HOME/.local/bin"
    DESKTOP_DIR="$HOME/.local/share/applications"
    ICON_DIR="$HOME/.local/share/icons/hicolor"
    CONFIG_DIR="$HOME/.config/mpvg"
fi

# Check runtime dependencies
echo -e "${BLUE}🔍 Checking runtime dependencies...${NC}"

MISSING_DEPS=()

# Check for required libraries
check_lib() {
    if ! ldconfig -p | grep -q "$1"; then
        MISSING_DEPS+=("$2")
    fi
}

check_lib "libgtk-4.so" "libgtk-4-1"
check_lib "libadwaita-1.so" "libadwaita-1-0"
check_lib "libmpv.so" "libmpv2"

if [ ${#MISSING_DEPS[@]} -gt 0 ]; then
    echo -e "${RED}❌ Missing runtime dependencies:${NC}"
    for dep in "${MISSING_DEPS[@]}"; do
        echo -e "   - ${YELLOW}$dep${NC}"
    done
    echo ""
    echo -e "${BLUE}📦 Install them with:${NC}"
    echo -e "${YELLOW}sudo apt install ${MISSING_DEPS[*]}${NC}"
    echo ""
    read -p "Install missing dependencies now? (y/n) " -n 1 -r
    echo
    if [[ $REPLY =~ ^[Yy]$ ]]; then
        sudo apt update
        sudo apt install -y "${MISSING_DEPS[@]}"
        echo -e "${GREEN}✅ Dependencies installed${NC}"
    else
        echo -e "${RED}❌ Installation aborted - install dependencies first${NC}"
        exit 1
    fi
else
    echo -e "${GREEN}✅ All runtime dependencies found${NC}"
fi

# Create directories
echo -e "${BLUE}📂 Creating directories...${NC}"
mkdir -p "$INSTALL_DIR"
mkdir -p "$DESKTOP_DIR"
mkdir -p "$ICON_DIR/scalable/apps"

# Create config directory with proper ownership
if [[ $EUID -eq 0 ]] && [[ -n "$SUDO_USER" ]]; then
    sudo -u "$ORIGINAL_USER" mkdir -p "$CONFIG_DIR"
else
    mkdir -p "$CONFIG_DIR"
fi

# Install binary
echo -e "${BLUE}📦 Installing binary...${NC}"
cp "$BINARY_NAME" "$INSTALL_DIR/$APP_NAME"
chmod +x "$INSTALL_DIR/$APP_NAME"

# Install icon
echo -e "${BLUE}🎨 Installing icon...${NC}"
ICON_FILE=""
if [ -f "icons/mpvg.svg" ]; then
    ICON_FILE="icons/mpvg.svg"
elif [ -f "mpvg.svg" ]; then
    ICON_FILE="mpvg.svg"
fi

if [ -n "$ICON_FILE" ]; then
    cp "$ICON_FILE" "$ICON_DIR/scalable/apps/$APP_ID.svg"
    echo -e "${GREEN}✅ Icon installed${NC}"
else
    echo -e "${YELLOW}⚠️  No icon file found${NC}"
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
MimeType=video/*;audio/*;
Keywords=video;player;media;mpv;movie;film;
StartupNotify=true
EOF

chmod 644 "$DESKTOP_DIR/$APP_ID.desktop"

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

# Register MIME type handlers (user mode only)
if [ "$USER_INSTALL" = true ]; then
    echo -e "${BLUE}🔗 Registering as default video player...${NC}"
    if command -v xdg-mime &> /dev/null; then
        for mime in video/mp4 video/x-matroska video/avi video/quicktime video/webm; do
            xdg-mime default "$APP_ID.desktop" "$mime" 2>/dev/null || true
        done
        echo -e "${GREEN}✅ Registered as video file handler${NC}"
    fi
fi

# Add to PATH if user install
if [ "$USER_INSTALL" = true ]; then
    if [[ ":$PATH:" != *":$HOME/.local/bin:"* ]]; then
        echo -e "${YELLOW}📝 Adding ~/.local/bin to PATH in ~/.bashrc${NC}"
        echo 'export PATH="$HOME/.local/bin:$PATH"' >> "$HOME/.bashrc"
        echo -e "${YELLOW}🔄 Run: source ~/.bashrc (or restart terminal)${NC}"
    fi
fi

# Success message
echo ""
echo -e "${GREEN}✅ MPVg Player installed successfully!${NC}"
echo ""
echo -e "${BLUE}📍 Installation details:${NC}"
echo -e "   Binary: ${YELLOW}$INSTALL_DIR/$APP_NAME${NC}"
echo -e "   Desktop: ${YELLOW}$DESKTOP_DIR/$APP_ID.desktop${NC}"
echo -e "   Icon: ${YELLOW}$ICON_DIR/scalable/apps/$APP_ID.svg${NC}"
echo -e "   Config: ${YELLOW}$CONFIG_DIR${NC}"
echo ""
echo -e "${GREEN}🚀 Launch MPVg from:${NC}"
echo -e "   • Application menu (Activities → MPVg)"
echo -e "   • Command: ${YELLOW}$APP_NAME${NC}"
echo -e "   • Right-click video files → Open With → MPVg"
echo ""
