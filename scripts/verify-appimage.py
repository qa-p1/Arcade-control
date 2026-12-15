#!/usr/bin/env python3
"""Exercises the real AppImage under a disposable profile: silent install, files and receipt, the daily update
timer, the Link manifest, repair after a move, uninstall (data kept) and uninstall --remove-data (data to Trash).

Usage (inside Link's isolated runner): python3 ../link/tools/e2e.py run -- python3 scripts/verify-appimage.py dist/Arcade-Control-x86_64.AppImage
"""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile

ROOT = Path(__file__).resolve().parent.parent
VERSION = re.search(r'^version = "([^"]+)"', (ROOT / "Cargo.toml").read_text(encoding="utf-8"), re.M).group(1)


def main():
    if os.environ.get("ARCADE_E2E_INNER") != "1":
        raise SystemExit("Run through Link tools/e2e.py run --")
    artifact = Path(sys.argv[1]).resolve()
    with tempfile.TemporaryDirectory(prefix="control-appimage-") as temporary:
        root = Path(temporary)
        env = dict(os.environ)
        for key in ("DISPLAY", "WAYLAND_DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE", "SWAYSOCK", "APPIMAGE", "APPDIR", "ARCADE_DEV_BUILD"):
            env.pop(key, None)
        for key, directory in (("HOME", "home"), ("XDG_CONFIG_HOME", "config"), ("XDG_DATA_HOME", "data"),
                               ("XDG_CACHE_HOME", "cache"), ("XDG_RUNTIME_DIR", "run"), ("ARCADE_HOME", "arcade")):
            env[key] = str(root / directory)
        (root / "run").mkdir(mode=0o700)
        env["DBUS_SESSION_BUS_ADDRESS"] = f"unix:path={root}/no-bus"
        env["APPIMAGE_EXTRACT_AND_RUN"] = "1"
        source = root / "arcade/Downloads/Arcade Control.AppImage"
        source.parent.mkdir(parents=True)
        shutil.copy2(artifact, source)

        def run(binary, *args):
            result = subprocess.run([str(binary), *args], env=env, capture_output=True, text=True, timeout=60)
            assert result.returncode == 0, (args, result.stderr)
            return json.loads(result.stdout) if result.stdout.strip() else None

        assert run(source, "--integration-status")["receipt"] is None
        assert [p.name for p in (root / "arcade").iterdir()] == ["Downloads"], "read-only status created integration"
        # Arcade Tools' exact managed-install arguments (Link SPEC: --install [--silent] [--no-launch] [--channel C]).
        receipt = run(source, "--install", "--silent", "--channel", "stable", "--no-launch")
        installed = Path(receipt["path"])
        assert receipt["method"] == "appimage" and receipt["version"] == VERSION, receipt
        assert receipt["channel"] == "stable", receipt
        assert not source.exists(), "the downloaded file was not removed"
        assert installed.read_bytes() == artifact.read_bytes()
        integ = receipt["integration"]
        assert not integ.get("autostart"), "the installer writes no autostart entry; Control adds its own on first run"
        paths = [installed, Path(integ["desktopEntry"]), Path(integ["cli"]), *map(Path, integ["icons"]),
                 root / "arcade/installs/arcade.control.json"]
        assert all(p.exists() and p.is_relative_to(root) for p in paths), [str(p) for p in paths if not p.exists()]
        assert installed.stat().st_mode & 0o777 == 0o755
        assert paths[-1].stat().st_mode & 0o777 == 0o600
        desktop = Path(integ["desktopEntry"]).read_text()
        for line in ("StartupWMClass=dev.arcade.Control", "Categories=System;", "Keywords=uninstall;"):
            assert line in desktop, line
        timer = root / "config/systemd/user/arcade-control-updates.timer"
        assert timer.exists(), "the daily update check was not set up"
        service = (root / "config/systemd/user/arcade-control-updates.service").read_text()
        assert str(installed) in service, "the update check runs the download, not the installed copy"
        link_manifest = root / "arcade/apps/arcade.control.json"
        written = json.loads(link_manifest.read_text())
        assert written["executable"] == str(installed) and written["install"] == "appimage", written
        events = sorted(e["id"] for e in written["events"])
        assert events == ["app.installed", "app.removed", "app.updated", "shortcut.used"], events
        status = run(installed, "--integration-status")
        assert all(e["exists"] for e in status["entries"])
        manifest = run(installed, "--arcade-manifest")
        assert manifest["id"] == "arcade.control" and manifest["executable"] == str(installed) and manifest["install"] == "appimage"
        print("installed files:", flush=True)
        for p in paths + [timer]:
            print("  " + str(p.relative_to(root)), flush=True)

        moved = root / "Moved Control.AppImage"
        installed.rename(moved)
        Path(integ["desktopEntry"]).unlink()
        repaired = run(moved, "--repair")
        assert repaired["path"] == str(moved)
        assert Path(repaired["integration"]["cli"]).readlink() == moved
        assert str(moved) in Path(repaired["integration"]["desktopEntry"]).read_text()

        # User data survives a plain uninstall.
        settings = root / "config/arcade/control/settings.json"
        settings.parent.mkdir(parents=True, exist_ok=True)
        settings.write_text(json.dumps({"schema": 1, "theme": "dark"}))
        assert run(moved, "--uninstall", "--silent")["uninstalled"]
        assert not moved.exists(), "uninstall did not remove the moved copy"
        assert all(not p.exists() and not p.is_symlink() for p in paths), "uninstall retained integration"
        assert not timer.exists(), "uninstall kept the update timer"
        assert not link_manifest.exists(), "uninstall kept the Arcade Link manifest"
        assert settings.exists(), "uninstall removed settings without --remove-data"

        # --remove-data sends the folders to the Trash, never deletes them.
        shutil.copy2(artifact, source)
        receipt = run(source, "--install", "--silent")
        assert run(Path(receipt["path"]), "--uninstall", "--silent", "--remove-data")["uninstalled"]
        assert not settings.exists(), "--remove-data kept settings"
        trash = root / "data/Trash/files"
        assert trash.exists() and any(trash.iterdir()), "--remove-data did not use the Trash"
        print("AppImage: silent install, files/receipt, timer, manifest, moved repair, uninstall (data kept) and --remove-data (Trash) passed")


if __name__ == "__main__":
    main()
