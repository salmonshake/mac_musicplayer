#!/usr/bin/env bash
# Builds Maplay.app and signs it ad hoc. Does not install; see scripts/install.sh.
#
#   scripts/bundle.sh            # -> target/dist/Maplay.app (or $CARGO_TARGET_DIR/dist)
set -euo pipefail
cd "$(dirname "$0")/.."

TARGET=${CARGO_TARGET_DIR:-target}
APP="$TARGET/dist/Maplay.app"
VERSION=$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

cargo build --release -p maplay-app

rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources"
cp "$TARGET/release/maplay" "$APP/Contents/MacOS/maplay"
cp app/assets/Maplay.icns "$APP/Contents/Resources/Maplay.icns"

cat > "$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleIdentifier</key><string>io.github.salmonshake.maplay</string>
  <key>CFBundleName</key><string>Maplay</string>
  <key>CFBundleDisplayName</key><string>Maplay</string>
  <key>CFBundleExecutable</key><string>maplay</string>
  <key>CFBundleIconFile</key><string>Maplay</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>14.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.music</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSPrincipalClass</key><string>NSApplication</string>
</dict>
</plist>
PLIST

plutil -lint "$APP/Contents/Info.plist" >/dev/null
# Hardened runtime: no injected libraries (DYLD_* variables), no debugger
# attach, library validation (only system frameworks are linked). Signed ad
# hoc, which is enough for a build made on your own Mac.
codesign --force --options runtime --sign - "$APP"
codesign --verify --deep --strict "$APP"
echo "built $APP ($VERSION)"
