#!/bin/bash

# MPVg Uninstallation Script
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

echo -e "${BLUE}🗑️  Uninstalling MPVg Player...${NC}"

# Get the original user info when running with sudo
if [[ -n "$SUDO_USER" ]]; then
    ORIGINAL_USER="$SUDO_USER"
    ORIGINAL_HOME=$(getent passwd "$SUDO_USER" | cut -d: -f6)
else
    ORIGINAL_USER="$USER"
    ORIGINAL_HOME="$HOME"
fi

# Define all possible installation locations
GLOBAL_INSTALL_DIR="/usr/local/bin"
GLOBAL_DESKTOP_DIR="/usr/share/applications"
GLOBAL_ICON_DIR="/usr/share/icons/hicolor"

USER_INSTALL_DIR="$ORIGINAL_HOME/.local/bin"
USER_DESKTOP_DIR="$ORIGINAL_HOME/.local/share/applications"
USER_ICON_DIR="$ORIGINAL_HOME/.local/share/icons/hicolor"

CONFIG_DIR="$ORIGINAL_HOME/.config/mpvg"
ROOT_CONFIG_DIR="/root/.config/mpvg"

# Check what's installed where
echo -e "${BLUE}🔍 Scanning for installations...${NC}"

GLOBAL_FOUND=false
USER_FOUND=false

# Check global installation
if [ -f "$GLOBAL_INSTALL_DIR/$APP_NAME" ] || [ -f "$GLOBAL_DESKTOP_DIR/$APP_ID.desktop" ]; then
    GLOBAL_FOUND=true
    echo -e "${YELLOW}📍 Found global installation${NC}"
fi

# Check user installation
if [ -f "$USER_INSTALL_DIR/$APP_NAME" ] || [ -f "$USER_DESKTOP_DIR/$APP_ID.desktop" ]; then
    USER_FOUND=true
    echo -e "${YELLOW}📍 Found user installation${NC}"
fi

if [ "$GLOBAL_FOUND" = false ] && [ "$USER_FOUND" = false ]; then
    echo -e "${YELLOW}⚠️  No installations found${NC}"
    exit 0
fi

# Function to safely remove file
safe_remove() {
    if [ -f "$1" ]; then
        rm "$1"
        echo -e "${GREEN}✅ Removed: $1${NC}"
    fi
}

# Function to safely remove directory
safe_remove_dir() {
    if [ -d "$1" ]; then
        rm -rf "$1"
        echo -e "${GREEN}✅ Removed directory: $1${NC}"
    fi
}

# Function to remove files from specific location
remove_installation() {
    local install_dir="$1"
    local desktop_dir="$2"
    local icon_dir="$3"
    local location_name="$4"

    echo -e "${BLUE}🧹 Removing $location_name installation...${NC}"

    # Remove binary
    safe_remove "$install_dir/$APP_NAME"

    # Remove desktop file
    safe_remove "$desktop_dir/$APP_ID.desktop"

    # Remove icons
    safe_remove "$icon_dir/scalable/apps/$APP_ID.svg"
    safe_remove "$icon_dir/48x48/apps/$APP_ID.png"
    safe_remove "$icon_dir/64x64/apps/$APP_ID.png"
    safe_remove "$icon_dir/128x128/apps/$APP_ID.png"
    safe_remove "$icon_dir/256x256/apps/$APP_ID.png"

    # Update desktop database
    if command -v update-desktop-database &> /dev/null; then
        update-desktop-database "$desktop_dir" 2>/dev/null || true
    fi
    if command -v gtk-update-icon-cache &> /dev/null; then
        gtk-update-icon-cache "$icon_dir" 2>/dev/null || true
    fi
}

# Remove installations
if [ "$GLOBAL_FOUND" = true ]; then
    if [[ $EUID -ne 0 ]]; then
        echo -e "${RED}❌ Global installation found but not running as root${NC}"
        echo -e "${YELLOW}💡 Run with sudo to remove global installation${NC}"
    else
        remove_installation "$GLOBAL_INSTALL_DIR" "$GLOBAL_DESKTOP_DIR" "$GLOBAL_ICON_DIR" "global"
    fi
fi

if [ "$USER_FOUND" = true ]; then
    remove_installation "$USER_INSTALL_DIR" "$USER_DESKTOP_DIR" "$USER_ICON_DIR" "user"
fi

# Ask about config
echo ""
if [[ -d "$CONFIG_DIR" ]]; then
    read -p "$(echo -e ${YELLOW}🗂️  Remove user configuration files? [y/N]: ${NC})" -n 1 -r
    echo
    if [[ $REPLY =~ ^[Yy]$ ]]; then
        echo -e "${BLUE}🗂️  Removing user configuration...${NC}"
        safe_remove_dir "$CONFIG_DIR"
    else
        echo -e "${BLUE}💾 Keeping user configuration: $CONFIG_DIR${NC}"
    fi
fi

if [[ -d "$ROOT_CONFIG_DIR" ]] && [[ $EUID -eq 0 ]]; then
    read -p "$(echo -e ${YELLOW}🗂️  Remove old root config? [y/N]: ${NC})" -n 1 -r
    echo
    if [[ $REPLY =~ ^[Yy]$ ]]; then
        safe_remove_dir "$ROOT_CONFIG_DIR"
    fi
fi

echo ""
echo -e "${GREEN}✅ MPVg Player uninstalled successfully!${NC}"
