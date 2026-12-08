# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

## [1.0.0] - unreleased (release candidates on the test channel)

### Added
- **Apps popup** (Linux `Super+U`, Windows `Ctrl+Alt+U`, macOS `⌃⌥U`): every installed app, from every package
  manager, in one searchable list. Covers pacman, the AUR, Flatpak, Snap, AppImages, pipx, cargo and npm on Linux;
  winget, Scoop, Chocolatey, Store and registry apps on Windows; Homebrew, casks, the Mac App Store and plain
  bundles on macOS. From the list you can see details, uninstall with leftovers sent to the Trash, update, or
  install from a search.
- **Processes popup** (`Super+Shift+U`): what's running, grouped by app, with CPU, memory, disk and network. End or
  force-quit an app with Delete.
- **Full app** (Ctrl+Enter from either popup):
  - Apps, Processes, Startup, Services, Storage (folder sizes and cleanup suggestions), System and Activity pages;
  - an undo log;
  - Settings.
- One administrator prompt per job, for an allow-listed plan you review first (SECURITY.md).
- Works with the other Arcade apps over Arcade Link:
  - Box's Process Finder, System Information and Folder Size tools open Control;
  - Control announces `app.installed`, `app.removed` and `app.updated`.
- "Keep ready" (off by default) keeps a hidden copy so the shortcut shows instantly.
- Snapshots before updates: a snapper pre/post pair, a Timeshift snapshot, a restore point or a Time Machine local
  snapshot, by the snapshot setting (default: only when a core package changes). Skipped when snap-pac takes one.

### Changed (since rc.2)
- "Also remove its data" never deletes data outright: Flatpak, Snap, Scoop and Homebrew cask data goes to the
  Trash or Recycle Bin, and Undo in Activity puts it back.
- Quitting an app whose process has already exited but not yet been reaped no longer waits for it.
- On macOS, the elevated part of a job runs without a prompt when Control already runs as root.

### Fixed (since rc.2, found by the new live tests on real machines)
- Linux: the Snapshots list was always empty: Control asked snapper for `--jsonformat`; the flag is `--jsonout`.
- Windows: Scoop and npm apps couldn't be removed or listed: their launchers are `.cmd` files, which a bare program
  name doesn't find. Programs are now found the way a shell finds them (PATHEXT); PowerShell scripts run in PowerShell.
- Windows: the Startup page listed only shortcuts in the Startup folder; it now lists every file Windows starts there.
- macOS: removing a .pkg installed to a custom location was refused (pkgutil gives the location without its leading
  slash).
- macOS: switching off a LaunchAgent that wasn't loaded yet failed the job.
- Windows: moving files to the Recycle Bin could crash a job when its thread had already used COM another way.
