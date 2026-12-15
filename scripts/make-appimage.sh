#!/usr/bin/env bash
# Empacota o bundle Flutter (app/) + backend Rust (sak-backend) em um AppImage.
# Usa o appimagetool oficial (baixado uma vez para .build/); roda sem FUSE via
# APPIMAGE_EXTRACT_AND_RUN. Requer mksquashfs do squashfs-tools.
set -u

REPO="$(cd "$(dirname "$0")/.." && pwd)"
BUNDLE="$REPO/app/build/linux/x64/release/bundle"
BACKEND="$REPO/src-tauri/target/release/sak-linux"
TOOL="$REPO/.build/appimagetool-x86_64.AppImage"
URL="https://github.com/AppImage/AppImageKit/releases/download/continuous/appimagetool-x86_64.AppImage"
OUT="$REPO/SwitchTools.AppImage"

[ -d "$BUNDLE" ] || { echo "FAIL  appimage: Flutter bundle not built (flutter build linux --release)"; exit 1; }
[ -x "$BACKEND" ] || { echo "FAIL  appimage: backend not built (cargo build --release)"; exit 1; }
command -v mksquashfs >/dev/null 2>&1 || { echo "FAIL  appimage: mksquashfs missing (squashfs-tools package)"; exit 1; }

mkdir -p "$REPO/.build"
if [ ! -f "$TOOL" ]; then
  curl -sL -o "$TOOL" "$URL" || { echo "FAIL  appimage: appimagetool download failed"; exit 1; }
fi
chmod +x "$TOOL"

STAGE="$(mktemp -d)"
cp -a "$BUNDLE/." "$STAGE/"
cp "$BACKEND" "$STAGE/sak-backend"
cp "$REPO/src-tauri/icons/128x128.png" "$STAGE/sak.png"
mkdir -p "$STAGE/usr/share/applications" "$STAGE/usr/share/icons/hicolor/256x256/apps"
cp "$REPO/src-tauri/icons/128x128.png" "$STAGE/usr/share/icons/hicolor/256x256/apps/io.github.LucianoSkx.SwitchTools.png"
cp "$REPO/src-tauri/icons/128x128.png" "$STAGE/usr/share/icons/hicolor/256x256/apps/sak.png"
cat > "$STAGE/io.github.LucianoSkx.SwitchTools.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Switch Tools
Comment=Manage Nintendo Switch XCI/NSP files
Exec=switch_tools
Icon=sak
Terminal=false
Categories=Utility;
StartupWMClass=io.github.LucianoSkx.SwitchTools
EOF
cp "$STAGE/io.github.LucianoSkx.SwitchTools.desktop" \
   "$STAGE/usr/share/applications/io.github.LucianoSkx.SwitchTools.desktop"
cat > "$STAGE/AppRun" <<'EOF'
#!/bin/sh
HERE="$(dirname "$(readlink -f "$0")")"
# Register desktop entry + icon in the host session so KWin matches this
# window (by application-id) to the project icon instead of the default.
APP_ID="io.github.LucianoSkx.SwitchTools"
DESK_DIR="$HOME/.local/share/applications"
ICON_DIR="$HOME/.local/share/icons/hicolor/256x256/apps"
DESK_FILE="$DESK_DIR/$APP_ID.desktop"
# Always rewrite: Exec must follow the AppImage if it moves, and Icon= must be
# absolute — this host's hicolor cache generation fails ("cache was invalid"),
# so bare theme names like "sak" resolve to nothing in the taskbar.
if [ -n "$APPIMAGE" ]; then
  mkdir -p "$DESK_DIR" "$ICON_DIR" 2>/dev/null
  sed -e "s|Exec=switch_tools|Exec=$APPIMAGE|" \
      -e "s|^Icon=sak$|Icon=$ICON_DIR/sak.png|" \
      "$HERE/$APP_ID.desktop" > "$DESK_FILE" 2>/dev/null
  cp "$HERE/sak.png" "$ICON_DIR/$APP_ID.png" 2>/dev/null
  cp "$HERE/sak.png" "$ICON_DIR/sak.png" 2>/dev/null
  gtk-update-icon-cache -f -t "$HOME/.local/share/icons/hicolor" >/dev/null 2>&1
  update-desktop-database "$DESK_DIR" >/dev/null 2>&1
fi
exec "$HERE/switch_tools"
EOF
chmod +x "$STAGE/AppRun" "$STAGE/switch_tools" "$STAGE/sak-backend"

if ARCH=x86_64 APPIMAGE_EXTRACT_AND_RUN=1 "$TOOL" -n "$STAGE" "$OUT" >/dev/null 2>&1; then
  echo "OK    appimage -> SwitchTools.AppImage"
else
  echo "FAIL  appimage: appimagetool (run the command without >/dev/null to see the error)"
  rm -rf "$STAGE"
  exit 1
fi
rm -rf "$STAGE"
