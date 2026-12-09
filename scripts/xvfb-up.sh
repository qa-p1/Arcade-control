#!/usr/bin/env bash
# Start Xvfb on $1 (default :99) and return only once it accepts clients, or fail after 30 s.
# A fixed "sleep 2" raced the server on slow runners ("Failed to open connection to X server").
set -eu
display="${1:-:99}"
ready="$(mktemp)"
Xvfb "$display" -screen 0 1920x1080x24 -nolisten tcp -displayfd 3 3>"$ready" &
for _ in $(seq 300); do
  if [ -s "$ready" ]; then echo "Xvfb ready on :$(tr -d '\n' <"$ready")"; exit 0; fi
  kill -0 $! 2>/dev/null || { echo "Xvfb exited before it was ready" >&2; exit 1; }
  sleep 0.1
done
echo "Xvfb not ready after 30 s" >&2
exit 1
