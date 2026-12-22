#!/bin/bash
# Rebuilds Pirot Brain and installs "Pirot Brain.app" (native desktop app) into ~/Applications.
# The old app (and any running instance) is removed first.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
APP_NAME="Pirot Brain"
DEST="$HOME/Applications"
APP="$DEST/$APP_NAME.app"
PORT=7777
VERSION="$(sed -n 's/^version = "\(.*\)"/\1/p' "$ROOT/Cargo.toml" | head -1)"

cd "$ROOT"

echo "▸ stopping the running app"
pkill -f "Pirot Brain.app/Contents/MacOS/pirot$" 2>/dev/null || true  # the window only, not "pirot mcp" processes of open AI sessions
lsof -ti "tcp:$PORT" 2>/dev/null | xargs kill 2>/dev/null || true

echo "▸ removing the old app"
rm -rf "$APP"
rm -rf "$ROOT/dist"
# an old `cargo install` copy would answer `pirot` in the terminal instead of the app
if [ -f "$HOME/.cargo/bin/pirot" ] && [ ! -L "$HOME/.cargo/bin/pirot" ]; then
  echo "▸ removing the old command-line copy (~/.cargo/bin/pirot)"
  cargo uninstall pirot >/dev/null 2>&1 || rm -f "$HOME/.cargo/bin/pirot"
fi

echo "▸ release build"
cargo build --release

echo "▸ creating app bundle"
STAGE="$ROOT/dist/$APP_NAME.app"
mkdir -p "$STAGE/Contents/MacOS"
cp target/release/pirot "$STAGE/Contents/MacOS/pirot"

chmod +x "$STAGE/Contents/MacOS/pirot"

echo "▸ app icon (pixel parrot from ui/bird.js)"
mkdir -p "$STAGE/Contents/Resources"
ICONSET="$ROOT/target/AppIcon.iconset"
rm -rf "$ICONSET"
python3 "$ROOT/scripts/make-icon.py" "$ICONSET" >/dev/null
iconutil -c icns "$ICONSET" -o "$STAGE/Contents/Resources/AppIcon.icns"

cat > "$STAGE/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleName</key><string>Pirot Brain</string>
    <key>CFBundleDisplayName</key><string>Pirot Brain</string>
    <key>CFBundleIdentifier</key><string>com.pirot.brain</string>
    <key>CFBundleVersion</key><string>$VERSION</string>
    <key>CFBundleShortVersionString</key><string>$VERSION</string>
    <key>CFBundlePackageType</key><string>APPL</string>
    <key>CFBundleExecutable</key><string>pirot</string>
    <key>CFBundleIconFile</key><string>AppIcon</string>
    <key>LSMinimumSystemVersion</key><string>11.0</string>
    <key>NSHighResolutionCapable</key><true/>
    <key>LSApplicationCategoryType</key><string>public.app-category.productivity</string>
</dict>
</plist>
PLIST

echo "▸ signing (ad hoc)"
codesign --force --deep --sign - "$STAGE" >/dev/null

echo "▸ installing to $DEST"
mkdir -p "$DEST"
mv "$STAGE" "$APP"
rm -rf "$ROOT/dist"  # one copy only: the installed app
touch "$APP"  # tells Finder and the Dock to pick up the new icon

echo "✓ done: $APP  (double-click to open)"
