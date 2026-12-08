#!/usr/bin/env bash
# Builds dist/Arcade Control.app and dist/Arcade-Control-<version>-<arch>.dmg (macOS only).
#
#   packaging/macos/build-app.sh target/release/arcade-control 1.0.0 universal dist
#
# The bundle is not signed or notarized; Gatekeeper asks on first open. LSUIElement: the shortcut keeper runs
# from the same bundle and must not put an icon in the Dock (DECISIONS: decided by Claude, owner to confirm).
set -euo pipefail
BIN=$1
VERSION=$2
ARCH=${3:-$(uname -m)}
DIST=${4:-dist}
APP="$DIST/Arcade Control.app"
rm -rf "$APP"
mkdir -p "$APP/Contents/MacOS" "$APP/Contents/Resources/docs"
install -m755 "$BIN" "$APP/Contents/MacOS/arcade-control"
cp assets/app-icon/macos/icon.icns "$APP/Contents/Resources/arcade-control.icns"
cp LICENSE-MIT LICENSE-APACHE THIRD_PARTY_NOTICES.md "$APP/Contents/Resources/"
cp -R docs/user "$APP/Contents/Resources/docs/user"
cat >"$APP/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleName</key><string>Arcade Control</string>
  <key>CFBundleDisplayName</key><string>Arcade Control</string>
  <key>CFBundleIdentifier</key><string>dev.arcade.Control</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleExecutable</key><string>arcade-control</string>
  <key>CFBundleIconFile</key><string>arcade-control</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>LSMinimumSystemVersion</key><string>11.0</string>
  <key>LSUIElement</key><true/>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSAppleEventsUsageDescription</key><string>Arcade Control asks an app to quit the way its own Quit menu does.</string>
</dict>
</plist>
PLIST
DMG_STAGE=$(mktemp -d)
trap 'rm -rf "$DMG_STAGE"' EXIT
cp -R "$APP" "$DMG_STAGE/"
ln -s /Applications "$DMG_STAGE/Applications"
hdiutil create -volname "Arcade Control" -srcfolder "$DMG_STAGE" -ov -format UDZO "$DIST/Arcade-Control-$VERSION-$ARCH.dmg"
echo "built $DIST/Arcade-Control-$VERSION-$ARCH.dmg"
