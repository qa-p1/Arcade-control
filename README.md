<p align="center">
  <img src="assets/app-icon/icon.svg" width="112" alt="Arcade Control icon">
</p>

<h1 align="center">Arcade Control</h1>

<p align="center">Apps, processes, startup, storage and system info, one shortcut away.</p>

<p align="center">
  <a href="https://github.com/qa-p1/Arcade-control/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/qa-p1/Arcade-control/ci.yml?branch=main&label=CI" alt="CI status"></a>
</p>

> **A note from the owner:** I build and use these apps on Linux, mostly on Hyprland, and that's where they work perfectly. They're published for Windows and macOS too, but I barely test those. If something doesn't work on your OS, contributions are welcome.

---

Arcade Control puts everything installed on your computer in one place you can reach from the keyboard:
- every app from every package manager;
- what's running;
- what starts at login;
- what fills your disk;
- what your machine is.

Super+U opens your apps, Super+Shift+U opens what's running, and Ctrl+Enter grows either popup into the full app. On
Windows and Linux it lives in the tray (about 10 MB) so its shortcuts always work; closing the window keeps it there
and Quit is in the tray menu. On macOS it runs on demand.

It runs on:
- **Linux** (x86_64; Arch and its AUR, Flatpak, Snap, AppImages; Wayland and X11);
- **Windows** (x64; winget, Store, Scoop, Chocolatey and installed programs);
- **macOS** (universal; Homebrew, casks, the App Store and app bundles).

Windows and macOS are built and tested in CI only, not yet verified on a real desktop.

<p align="center">
  <img src="docs/user/images/apps-popup.png" width="720" alt="The apps popup: a searchable list of installed apps on the left, the selected app's details on the right, key hints along the bottom">
</p>

<p align="center">
  <img src="docs/user/images/full-app.png" width="720" alt="The full app: pages for Apps, Processes, Startup, Services, Storage, System and Activity in a sidebar">
</p>

## Download and install

> **1.0 is in testing.** Release candidates are published as prereleases on the hidden test channel. 1.0.0 goes
> stable after it has been checked on real Linux, Windows and Mac desktops.

Download the file for your system from [Releases](https://github.com/qa-p1/Arcade-control/releases), or install it
from **[Arcade Tools](https://github.com/qa-p1/Arcade-tools) → Apps**, which can also update and remove it.

| Platform | File | How to install |
|---|---|---|
| Linux x86_64 | `Arcade-Control-x86_64.AppImage` | Run it with `--install`. It installs to `~/Applications/Arcade/` and adds a menu entry, an `arcade-control` command in `~/.local/bin` and the daily update check. |
| Windows x64 | `Arcade-Control-<version>-x64-setup.exe` | Run Setup. It installs for your user without admin, and adds Start menu entries whose shortcut keys open the popups. |
| macOS (universal) | `Arcade-Control-<version>-universal.dmg` | Open the dmg and run Arcade Control. It copies itself to `~/Applications`. |

- Scripted installs:
  - Linux: `Arcade-Control-x86_64.AppImage --install --silent [--no-launch]`. Use `--repair` after moving the file.
  - Windows: `/VERYSILENT /SUPPRESSMSGBOXES /NORESTART`.
- Builds are unsigned:
  - On Windows, SmartScreen may warn: choose **More info → Run anyway**.
  - On macOS, right-click the app and choose **Open** the first time.

See [Getting started](docs/user/getting-started.md).

## Features

- **Apps:**
  - Search what you have and what you can get, in one box.
  - Details for every app: size, data folders, what it needs and what needs it, its launchers and logs.
  - **Uninstall** with a review: every command it will run, leftovers sent to the Trash, and one password prompt per job. Your system's core packages are protected.
  - **Install** from the best source for you; on the AUR, the PKGBUILD is shown first.
  - **Updates** for every source, with a snapshot first when the kernel or core packages change.
- **Processes:**
  - What's running, grouped by app, with CPU, memory, disk and network per app.
  - Orphans are found and marked.
  - Quit or force-quit an app.
  - Optional one-hour history.
- **Startup and services:** login items, autostart entries and services. Turn them on or off; the desktop's own pieces are locked.
- **Storage:**
  - A folder size list with a treemap.
  - Cleanup suggestions (package caches, old logs, trash, leftovers), each reviewed before anything goes.
- **System:** hardware, sensors, disks and logs.
- **Activity:** every change Control made, with undo where the package manager allows it.

More in [Features](docs/user/features.md) and the [shortcut sheet](docs/user/shortcuts.md).

## Works with other Arcade apps

Control works on its own. With other Arcade apps installed it connects over
[Arcade Link](https://github.com/qa-p1/Arcade-Link), without needing Arcade Tools:

| App | Together |
|---|---|
| Arcade Tools | Installs, updates and removes Control. Control hands Arcade apps' installs and removals to Tools. |
| Arcade Box | Box's Process Finder, System Information and Folder Size tools open Control. Box Flows can start when Control installs, removes or updates an app. |
| Arcade Find | See how much space a folder from your search takes. |

See [With other apps](docs/user/with-other-apps.md).

## Documentation

- [User guide](docs/user/index.md) and [troubleshooting](docs/user/troubleshooting.md)
- [docs/SPEC.md](docs/SPEC.md): what Control does; [docs/DECISIONS.md](docs/DECISIONS.md): the choices behind it
- [docs/STATUS.md](docs/STATUS.md): where 1.0 is; [CHANGELOG.md](CHANGELOG.md); [SECURITY.md](SECURITY.md)

## Building

```bash
cargo build --release -p arcade-control       # Rust 1.88
python3 scripts/package.py                    # the installer for this OS, into dist/
```

## Licence

MIT or Apache-2.0, at your option. Third-party licences are in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).
