#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
CRATE_DIR="$ROOT_DIR/crates/pastelite-native-macos"
DIST_DIR="$ROOT_DIR/dist/native-macos"
APP_DIR="$DIST_DIR/PasteLite.app"
DMG_DIR="$DIST_DIR/dmg"
DMG_PATH="$DIST_DIR/PasteLite-native-macos.dmg"
BIN_PATH="$ROOT_DIR/target/release/pastelite-native-macos"
ICON_SOURCE="$CRATE_DIR/resources/icon-pl-glass-frosted.svg"

mkdir -p "$DIST_DIR"

cargo build -p pastelite-native-macos --release

rm -rf "$APP_DIR" "$DMG_DIR" "$DMG_PATH"
mkdir -p "$APP_DIR/Contents/MacOS" "$APP_DIR/Contents/Resources"

cp "$CRATE_DIR/resources/Info.plist" "$APP_DIR/Contents/Info.plist"
cp "$BIN_PATH" "$APP_DIR/Contents/MacOS/PasteLite"
chmod +x "$APP_DIR/Contents/MacOS/PasteLite"

ICONSET_DIR="$(mktemp -d)"
trap 'rm -rf "$ICONSET_DIR"' EXIT

sips -s format png "$ICON_SOURCE" --out "$ICONSET_DIR/icon_1024x1024.png" >/dev/null
sips -z 16 16 "$ICONSET_DIR/icon_1024x1024.png" --out "$ICONSET_DIR/icon_16x16.png" >/dev/null
sips -z 32 32 "$ICONSET_DIR/icon_1024x1024.png" --out "$ICONSET_DIR/icon_16x16@2x.png" >/dev/null
sips -z 32 32 "$ICONSET_DIR/icon_1024x1024.png" --out "$ICONSET_DIR/icon_32x32.png" >/dev/null
sips -z 64 64 "$ICONSET_DIR/icon_1024x1024.png" --out "$ICONSET_DIR/icon_32x32@2x.png" >/dev/null
sips -z 128 128 "$ICONSET_DIR/icon_1024x1024.png" --out "$ICONSET_DIR/icon_128x128.png" >/dev/null
sips -z 256 256 "$ICONSET_DIR/icon_1024x1024.png" --out "$ICONSET_DIR/icon_128x128@2x.png" >/dev/null
sips -z 256 256 "$ICONSET_DIR/icon_1024x1024.png" --out "$ICONSET_DIR/icon_256x256.png" >/dev/null
sips -z 512 512 "$ICONSET_DIR/icon_1024x1024.png" --out "$ICONSET_DIR/icon_256x256@2x.png" >/dev/null
sips -z 512 512 "$ICONSET_DIR/icon_1024x1024.png" --out "$ICONSET_DIR/icon_512x512.png" >/dev/null
cp "$ICONSET_DIR/icon_1024x1024.png" "$ICONSET_DIR/icon_512x512@2x.png"

ICONSET_PACKAGE_DIR="$ICONSET_DIR/PasteLite.iconset"
mkdir -p "$ICONSET_PACKAGE_DIR"
mv "$ICONSET_DIR"/icon_*.png "$ICONSET_PACKAGE_DIR"/
iconutil -c icns "$ICONSET_PACKAGE_DIR" -o "$APP_DIR/Contents/Resources/PasteLite.icns"

mkdir -p "$DMG_DIR"
cp -R "$APP_DIR" "$DMG_DIR/"
ln -s /Applications "$DMG_DIR/Applications"

if command -v hdiutil >/dev/null 2>&1; then
  hdiutil create \
    -volname "PasteLite" \
    -srcfolder "$DMG_DIR" \
    -ov \
    -format UDZO \
    "$DMG_PATH" >/dev/null
  echo "Created $DMG_PATH"
else
  echo "hdiutil not found, skipped dmg creation" >&2
fi

echo "Created $APP_DIR"
