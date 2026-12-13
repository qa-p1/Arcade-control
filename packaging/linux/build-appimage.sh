#!/usr/bin/env bash
# Builds dist/Arcade-Control-x86_64.AppImage from a release binary (Arcade Find's recipe).
#
#   packaging/linux/build-appimage.sh target/release/arcade-control dist
#
# appimagetool is downloaded once (pinned release, SHA-256 checked) into target/tools; nothing is installed
# system-wide. X11, Wayland and OpenGL libraries are loaded at run time from the system.
set -euo pipefail
BIN=${1:-target/release/arcade-control}
DIST=${2:-dist}
ARCH=x86_64
TOOL_VERSION=1.9.0
TOOL_SHA256=46fdd785094c7f6e545b61afcfb0f3d98d8eab243f644b4b17698c01d06083d1
TOOL=target/tools/appimagetool-$TOOL_VERSION-$ARCH.AppImage

mkdir -p target/tools "$DIST"
DIST=$(realpath "$DIST")
if [[ ! -x "$TOOL" ]]; then
  curl -fsSL -o "$TOOL.part" "https://github.com/AppImage/appimagetool/releases/download/$TOOL_VERSION/appimagetool-$ARCH.AppImage"
  echo "$TOOL_SHA256  $TOOL.part" | sha256sum -c -
  chmod +x "$TOOL.part" && mv "$TOOL.part" "$TOOL"
fi

STAGE=$(mktemp -d)
trap 'rm -rf "$STAGE"' EXIT
APPDIR="$STAGE/Arcade-Control.AppDir"
ICONS="$APPDIR/usr/share/icons/hicolor"
mkdir -p "$APPDIR/usr/bin" "$APPDIR/usr/share/applications" "$ICONS/scalable/apps" "$APPDIR/usr/share/doc/arcade-control"
install -m755 "$BIN" "$APPDIR/usr/bin/arcade-control"
install -m644 packaging/linux/dev.arcade.Control.desktop "$APPDIR/usr/share/applications/dev.arcade.Control.desktop"
cp packaging/linux/dev.arcade.Control.desktop "$APPDIR/dev.arcade.Control.desktop"
cp assets/app-icon/icon.svg "$ICONS/scalable/apps/dev.arcade.Control.svg"
install -Dm644 packaging/linux/dev.arcade.Control-symbolic.svg "$ICONS/symbolic/apps/dev.arcade.Control-symbolic.svg"
for px in 16 32 64 128 256 512; do
  mkdir -p "$ICONS/${px}x${px}/apps"
  cp "assets/app-icon/png/$px.png" "$ICONS/${px}x${px}/apps/dev.arcade.Control.png"
done
cp assets/app-icon/png/256.png "$APPDIR/dev.arcade.Control.png"
cp LICENSE-MIT LICENSE-APACHE THIRD_PARTY_NOTICES.md "$APPDIR/usr/share/doc/arcade-control/"
cp -R docs/user "$APPDIR/usr/share/doc/arcade-control/user"
cat >"$APPDIR/AppRun" <<'RUN'
#!/bin/sh
HERE=$(dirname "$(readlink -f "$0")")
exec "$HERE/usr/bin/arcade-control" "$@"
RUN
chmod +x "$APPDIR/AppRun"
ARCH=$ARCH "$TOOL" --appimage-extract-and-run "$APPDIR" "$DIST/Arcade-Control-$ARCH.AppImage"
echo "built $DIST/Arcade-Control-$ARCH.AppImage"
