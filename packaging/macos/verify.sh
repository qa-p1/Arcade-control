#!/usr/bin/env bash
# Real bundle-copy/receipt path in a temporary HOME on the macOS CI runner.
set -euo pipefail
: "${RUNNER_TEMP:?Run this only in the macOS CI runner}"
IMAGE=$(realpath "$1")
TEST_ROOT=$(mktemp -d)
cleanup() { hdiutil detach "$TEST_ROOT/mount" >/dev/null 2>&1 || true; rm -rf "$TEST_ROOT"; }
trap cleanup EXIT
mkdir -p "$TEST_ROOT/mount" "$TEST_ROOT/download" "$TEST_ROOT/home" "$TEST_ROOT/arcade/.local/bin"
hdiutil attach "$IMAGE" -readonly -nobrowse -mountpoint "$TEST_ROOT/mount" >/dev/null
[[ -L "$TEST_ROOT/mount/Applications" && "$(readlink "$TEST_ROOT/mount/Applications")" == /Applications ]]
export HOME="$TEST_ROOT/home" ARCADE_HOME="$TEST_ROOT/arcade"
export PATH="$ARCADE_HOME/.local/bin:$PATH"
ditto "$TEST_ROOT/mount/Arcade Control.app" "$TEST_ROOT/download/Arcade Control.app"
# Arcade Tools' exact managed-install arguments.
"$TEST_ROOT/download/Arcade Control.app/Contents/MacOS/arcade-control" --install --silent --channel stable --no-launch
APP_BIN="$ARCADE_HOME/Applications/Arcade Control.app/Contents/MacOS/arcade-control"
[[ -x "$APP_BIN" ]] || APP_BIN="$HOME/Applications/Arcade Control.app/Contents/MacOS/arcade-control"
"$APP_BIN" --integration-status > "$TEST_ROOT/status.json"
[[ -f "$HOME/Library/LaunchAgents/dev.arcade.control.updates.plist" ]] || { echo "no update check agent"; exit 1; }
python3 - "$TEST_ROOT/status.json" <<'PY'
import json,sys
s=json.load(open(sys.argv[1]))
assert s['receipt']['method'] == 'macos-bundle'
assert s['receipt']['integration']['cli']
assert all(e['exists'] for e in s['entries'])
PY
"$APP_BIN" --uninstall --silent
[[ ! -f "$HOME/Library/LaunchAgents/dev.arcade.control.updates.plist" ]] || { echo "uninstall kept the update agent"; exit 1; }
python3 - "$TEST_ROOT/status.json" "$ARCADE_HOME" <<'PY'
import json,sys
from pathlib import Path
receipt=json.load(open(sys.argv[1]))['receipt']
paths=[Path(receipt['path']), Path(receipt['integration']['cli']), Path(sys.argv[2])/'installs/arcade.control.json']
for path in paths:
    assert not path.exists() and not path.is_symlink(), f'Uninstall retained {path}'
print('macOS DMG mount, copy, install, receipt, CLI, update agent and uninstall passed (CI only)')
PY
