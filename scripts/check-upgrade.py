#!/usr/bin/env python3
"""Upgrade path on Linux: install PREVIOUS (an AppImage) in a disposable profile, give it user data (settings, the
Activity log, a protected-list addition), then install NEW over it the way Arcade Tools does (`--install --silent --channel stable --no-launch`)
and check the receipt, the single launcher, the Link manifest and that every piece of user data survived.

Usage (inside Link's isolated runner): python3 ../link/tools/e2e.py run -- python3 scripts/check-upgrade.py PREVIOUS NEW
"""
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


def main():
    if os.environ.get("ARCADE_E2E_INNER") != "1":
        raise SystemExit("Run through Link tools/e2e.py run --")
    previous, new = (Path(p).resolve() for p in sys.argv[1:3])
    with tempfile.TemporaryDirectory(prefix="control-upgrade-") as temporary:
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

        def run(binary, *args):
            r = subprocess.run([str(binary), *args], env=env, capture_output=True, text=True, timeout=120)
            assert r.returncode == 0, (binary.name, args, r.stdout, r.stderr)
            return r.stdout.strip()

        def install(appimage, *args):
            download = root / "arcade/Downloads" / appimage.name
            download.parent.mkdir(parents=True, exist_ok=True)
            shutil.copy2(appimage, download)
            return json.loads(run(download, *args))

        new_version = run(new, "--version").split()[-1]
        # 1.0.0 predates --channel; NEW gets Arcade Tools' exact managed-install arguments.
        first = install(previous, "--install", "--silent", "--no-launch")
        print(f"installed previous {first['version']} at {first['path']}", flush=True)

        settings = root / "config/arcade/control/settings.json"
        data = json.loads(settings.read_text()) if settings.exists() else {"schema": 1}
        data.update(theme="light", keepReady=True)
        data.setdefault("protectedAdd", []).append("my-tool")
        settings.parent.mkdir(parents=True, exist_ok=True)
        settings.write_text(json.dumps(data))
        activity = root / "data/arcade/control/activity"
        activity.mkdir(parents=True, exist_ok=True)
        entry = {"schema": 1, "id": "upgrade-check", "at": "2026-12-01T10:00:00Z", "title": "Removed cowsay", "ok": True}
        (activity / "2026-12-01.ndjson").write_text(json.dumps(entry) + "\n")
        before = {p.relative_to(root): p.read_bytes() for p in (settings, activity / "2026-12-01.ndjson")}

        second = install(new, "--install", "--silent", "--channel", "stable", "--no-launch")
        assert second["channel"] == "stable", second
        assert second["version"] == new_version, second
        assert second["path"] == first["path"], (first["path"], second["path"])
        assert Path(second["path"]).read_bytes() == new.read_bytes()
        launcher = Path(second["integration"]["desktopEntry"])
        entries = list(launcher.parent.glob("*.desktop"))
        assert entries == [launcher] and launcher.name == "dev.arcade.Control.desktop", entries
        assert str(second["path"]) in launcher.read_text()
        manifest = json.loads((root / "arcade/apps/arcade.control.json").read_text())
        assert manifest["executable"] == second["path"], manifest
        after_settings = json.loads(settings.read_text())
        assert after_settings.get("theme") == "light" and after_settings.get("keepReady") is True, after_settings
        assert "my-tool" in json.dumps(after_settings), after_settings
        assert (activity / "2026-12-01.ndjson").read_bytes() == before[(activity / "2026-12-01.ndjson").relative_to(root)]
        status = json.loads(run(Path(second["path"]), "--integration-status"))
        assert all(e["exists"] for e in status["entries"]), status
        print(f"upgrade {first['version']} -> {second['version']}: same path, one launcher, settings and Activity kept")


if __name__ == "__main__":
    main()
