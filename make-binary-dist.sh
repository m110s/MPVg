#!/bin/bash

# Create binary distribution package for MPVg
set -e

GREEN='\033[0;32m'
BLUE='\033[0;34m'
YELLOW='\033[1;33m'
NC='\033[0m'

echo -e "${BLUE}📦 Creating MPVg binary distribution...${NC}"

# Build release binary
echo -e "${BLUE}🔨 Building release binary...${NC}"
cargo build --release

# Create distribution directory
DIST_DIR="mpvg-binary"
rm -rf "$DIST_DIR"
mkdir -p "$DIST_DIR/icons"

echo -e "${BLUE}📁 Copying files to $DIST_DIR...${NC}"

# Copy binary
cp target/release/mpvg "$DIST_DIR/"

# Copy install scripts
cp install-binary.sh "$DIST_DIR/install.sh"
chmod +x "$DIST_DIR/install.sh"

cp uninstall.sh "$DIST_DIR/"
chmod +x "$DIST_DIR/uninstall.sh"

# Copy icon
if [ -f "icons/mpvg.svg" ]; then
    cp icons/mpvg.svg "$DIST_DIR/icons/"
fi

# Create README
cat > "$DIST_DIR/README.md" << 'EOF'
# MPVg Video Player - Binary Distribution

Modern video player built with Rust + GTK4 + libmpv.

## Features
- Hardware-accelerated video playback (VAAPI)
- DLNA/UPnP media server browsing
- Resume playback from last position
- Low memory footprint (417MB vs 695MB Celluloid)

## Installation on Ubuntu 24.04

### 1. Install runtime dependencies:
```bash
sudo apt update
sudo apt install libgtk-4-1 libadwaita-1-0 libmpv2
```

### 2. Run installer:
```bash
./install.sh
```

**User install** (recommended):
- Installs to `~/.local/bin/`
- No sudo required

**System install**:
```bash
sudo ./install.sh
```
- Installs to `/usr/local/bin/`
- Available for all users

### 3. Launch
- From application menu: **Activities → MPVg**
- From terminal: `mpvg`
- Right-click video files → **Open With → MPVg**

## Uninstall
```bash
./uninstall.sh        # for user install
sudo ./uninstall.sh   # for system install
```

## System Requirements
- Ubuntu 24.04 LTS (or similar GTK4-based distro)
- GTK 4.14+
- libadwaita 1.x
- libmpv 2.x

## Memory Usage
- **MPVg**: 417MB
- **Celluloid**: 695MB
- **Ecotube**: 728MB

**40% more efficient than competitors!**
EOF

# Get binary size and dependencies info
BINARY_SIZE=$(du -h "$DIST_DIR/mpvg" | cut -f1)

echo ""
echo -e "${GREEN}✅ Binary distribution created: $DIST_DIR/${NC}"
echo -e "${BLUE}📊 Distribution info:${NC}"
echo -e "   Binary size: ${YELLOW}$BINARY_SIZE${NC}"
echo -e "   Files included:"
echo -e "     - mpvg (binary)"
echo -e "     - install.sh"
echo -e "     - uninstall.sh"
echo -e "     - icons/mpvg.svg"
echo -e "     - README.md"
echo ""
echo -e "${BLUE}📦 Create tarball with:${NC}"
echo -e "${YELLOW}tar czf mpvg-binary.tar.gz $DIST_DIR/${NC}"
echo ""
echo -e "${BLUE}💾 Send to your friend:${NC}"
echo -e "   1. ${YELLOW}tar czf mpvg-binary.tar.gz $DIST_DIR/${NC}"
echo -e "   2. Send ${YELLOW}mpvg-binary.tar.gz${NC}"
echo -e "   3. Friend extracts: ${YELLOW}tar xzf mpvg-binary.tar.gz${NC}"
echo -e "   4. Friend runs: ${YELLOW}cd $DIST_DIR && ./install.sh${NC}"
echo ""
