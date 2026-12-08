#!/usr/bin/env python3
"""Write a demo profile for screenshots and desktop tests (Linux XDG layout).

    demo-home.py <dir>

Creates <dir>/{config,cache,data}/arcade/control with the apps, sizes and
updates the mockup shows. Run Control with HOME=<dir>, XDG_CONFIG_HOME,
XDG_CACHE_HOME and XDG_DATA_HOME pointing inside it, and
ARCADE_CONTROL_NO_SCAN=1 so it opens from this cache and never rescans.
"""
import json
import sys
import time
from pathlib import Path

MB = 1_000_000
now = int(time.time())

APPS = [
    # source, id, name, version, description, size MB, scope
    ("pacman", "zed", "Zed", "0.182.4", "High-performance code editor", 412, None),
    ("flatpak", "com.discordapp.Discord", "Discord", "0.0.112", "Talk, video chat and hang out with friends", 1500, "user"),
    ("pacman", "firefox", "Firefox", "133.0", "Fast, private and safe web browser", 248, None),
    ("aur", "zen-browser-bin", "Zen Browser", "1.23.4b", "A calmer Firefox-based browser", 212, None),
    ("flatpak", "org.gimp.GIMP", "GIMP", "3.0.2", "Create images and edit photographs", 640, "system"),
    ("appimage", "Obsidian-1.8.9.AppImage", "Obsidian", "1.8.9", "Knowledge base on local Markdown files", 128, "user"),
    ("snap", "spotify", "Spotify", "1.2.52", "Music for everyone", 310, None),
    ("pacman", "kitty", "kitty", "0.39.1", "GPU-based terminal emulator", 38, None),
    ("pacman", "vlc", "VLC media player", "3.0.21", "Plays most multimedia files and streams", 92, None),
    ("flatpak", "org.signal.Signal", "Signal", "7.40.0", "Private messenger", 420, "user"),
    ("arcade", "arcade.find", "Arcade Find", "1.4.2", "Find files and folders instantly", 18, "user"),
    ("arcade", "arcade.tools", "Arcade Tools", "2.1.0", "Install and update Arcade apps", 21, "user"),
    ("cargo", "ripgrep", "ripgrep", "14.1.1", "Recursively search folders with a regex", 6, "user"),
    ("pipx", "yt-dlp", "yt-dlp", "2025.1.15", "Download videos from the command line", 24, "user"),
    ("manual", "dev.example.Thing", "Thing Desktop", "2.3", "Installed by its own installer", 160, "user"),
]
CLI = [("pacman", "linux", "linux", "6.12.8", "The Linux kernel and modules", 140, "system")]
UPDATES = [
    ("pacman", "zed", "Zed", "0.182.4", "0.183.0"),
    ("flatpak", "com.discordapp.Discord", "Discord", "0.0.112", "0.0.113"),
    ("pacman", "firefox", "Firefox", "133.0", "133.0.3"),
    ("aur", "zen-browser-bin", "Zen Browser", "1.23.4b", "1.24b"),
    ("snap", "spotify", "Spotify", "1.2.52", "1.2.53"),
    ("pacman", "linux", "linux", "6.12.8", "6.12.9"),
]


def record(src, rid, name, ver, desc, size, scope, kind="app"):
    r = {"source": src, "id": rid, "name": name, "version": ver, "description": desc, "size": size * MB,
         "installed": now - 86400 * (7 + len(name) * 3), "kind": kind, "launcher": f"{rid}.desktop" if kind == "app" else None}
    if scope:
        r["scope"] = scope
    if src == "arcade":
        r["extra"] = {"arcade-id": rid}
    return r


def main(root: Path):
    cache = root / "cache/arcade/control"
    config = root / "config/arcade/control"
    for d in (cache, config, root / "data/arcade/control"):
        d.mkdir(parents=True, exist_ok=True)
    by = {}
    for a in APPS:
        by.setdefault(a[0], []).append(record(*a))
    for a in CLI:
        by.setdefault(a[0], []).append(record(*a, kind="system"))
    for src, recs in by.items():
        (cache / f"index-{src}.json").write_text(json.dumps({"schema": 1, "source": src, "scannedAt": now * 1000, "records": recs}, indent=2))
    ups = [{"source": s, "id": i, "name": n, "from": f, "to": t} for s, i, n, f, t in UPDATES]
    (cache / "updates.json").write_text(json.dumps({"schema": 1, "checkedAt": now * 1000 - 3_600_000, "count": len(ups), "updates": ups, "errors": []}, indent=2))
    (config / "settings.json").write_text(json.dumps({"schema": 1, "theme": "dark", "updateCheck": False, "linkEnabled": False}))


if __name__ == "__main__":
    main(Path(sys.argv[1]))
