#!/bin/sh
# shot.sh <binary> <out.png> [args…]: run Control on the demo profile under the
# current X display, screenshot the root window after it settles, then close it.
set -e
bin=$1; out=$2; shift 2
home=$(mktemp -d)
python3 "$(dirname "$0")/demo-home.py" "$home"
[ -n "$THEME" ] && sed -i "s/\"theme\": \"dark\"/\"theme\": \"$THEME\"/" "$home/config/arcade/control/settings.json"
HOME=$home XDG_CONFIG_HOME=$home/config XDG_CACHE_HOME=$home/cache XDG_DATA_HOME=$home/data XDG_RUNTIME_DIR=$home/run \
  ARCADE_CONTROL_NO_SCAN=1 ARCADE_CONTROL_TIMING=1 "$bin" "$@" >"$home/log" 2>&1 &
pid=$!
sleep "${WAIT:-6}"
if [ -n "$KEYS" ]; then w=$(xdotool search --sync --name "Arcade Control" | head -1); xdotool windowfocus --sync "$w" 2>/dev/null || true; for k in $KEYS; do case $k in type:*) xdotool type --delay 40 "${k#type:}";; *) xdotool key "$k";; esac; sleep 0.6; done; sleep 1.5; fi
import -window root "$out"
kill $pid 2>/dev/null || true
wait $pid 2>/dev/null || true
grep -v "^ " "$home/log" | uniq -c | tail -${LOGN:-5}
rm -rf "$home"
