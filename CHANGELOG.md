# Changelog

All notable changes are listed here. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and versions follow [Semantic Versioning](https://semver.org/).

## [Unreleased]

### Added

- **Settings backup and restore through Arcade Tools.** Control answers `app.settings.export` and
  `app.settings.import`: the file is checked before anything changes, the settings it replaces are kept in
  `backups/settings-before-import.json`, and shortcuts, timers and the theme apply at once. "Scan other drives" and
  the sound settings are part of it now, and a source order from another system keeps the sources this one has.
- **Search works on every page.** It finds settings by name, filters Cleanup by what was found, and on System info it
  starts an apps search. Each page's search field says what it searches.
- **Names for screen readers.** Rows, buttons, switches, ticks, filters and the sidebar were drawn by hand and said
  nothing; they now say what they are and whether they're on.
- **Click a column to sort Processes** (Ctrl+S still cycles).

### Changed

- **List rows use the room they have.** Descriptions no longer stop halfway to the size column, and Discover's cards
  show two lines instead of one cut short; the note repeated on every card is gone.
- What's new says what changed, not only its title.
- Quit waits for a running install, update or removal to finish; opening Control again calls it off.
- `--install` starts the installed copy when it's done, as the other apps do (`--no-launch` skips it).

### Fixed

- Turning off "Connect with other Arcade apps" took effect only at the next start. It applies at once, and other apps
  are told.
- `app.status` reports the tray, running jobs and whether Control is resident, so Tools can host its tray entry.
- Hidden in the tray, Control's own timers woke it up several times a second. It now waits for something to happen.
  On X11 the library that listens for the global shortcuts still checks 20 times a second.
- Column titles in Processes line up with their numbers, and the key hints are centred in their bar.
- Messages about a failed action keep the app's capitals ("Couldn't uninstall Visual Studio Code").
- Startup and Logs say when the system has no services or no readable log, instead of "No services match".
- A settings file that can't be saved is reported instead of being ignored.

## [1.2.0] - 2026-12-15

### Added

- **Sounds.** A soft sound when a process ends, when a startup item is switched on or off, when storage is cleaned
  and when an uninstall finishes. Refreshes, scans and failures stay silent. Sounds follow your system's sound
  settings and the "Sounds for all Arcade apps" switch in Arcade Tools; Settings has Sounds, Volume and Frequent
  sounds for Control alone. On Windows they show in the Sound control panel under Arcade Control.

## [1.1.0] - 2026-12-15

### Added

- **Real app icons.** Apps show their own icons in the lists, details and running apps: the icon theme on Linux
  (PNG or SVG), the program's icon or the Store package's logo on Windows, the bundle icon on macOS. They are
  extracted once into a small cache and refreshed when an app changes; a letter tile stays where none is found.
- **Aliases.** Give an app a short word in its details ("ff" for Firefox); typing it puts that app first, here and
  in Arcade Find. Cleared in Settings next to what Control learned.
- **Your apps in Arcade Find.** Control keeps a search snapshot of your installed apps (names, icons, aliases and
  how much you use them), so Find lists them even while Control isn't running. Picking one opens it, shows it in
  Control, or opens Control's uninstall review (which still asks first).
- **A welcome card on first run, and What's new once after an update** to a new minor version, above the apps list.
- **First-frame times in `--status` and `app.status`** (`firstFrameMs`: last, p95 and samples of the last 20 shows).
- **`shortcut.used`** goes out on Link each time the Apps or Processes shortcut fires, so Tools can show which
  shortcuts you use.
- **Control learns what you manage.** With nothing typed, the apps you open, update or remove most come first, and
  they break ties when you search. Kept on this computer only and cleared from Settings.
- **Motion spec v2.** The window enters in 160 ms from scale 0.97 and grows into the full app smoothly; keyboard
  changes stay instant and reduced motion (or Hyprland's own animations) turns it off.

### Changed

- **Larger list text.** App and process rows use 15 px titles and 14 px secondary lines (UI-7).
- **Control lives in the tray on Windows and Linux.** Closing the window keeps it running with its shortcuts held;
  quit from the tray menu (Open, Apps, Running apps, Settings, Troubleshooting, Quit). When Arcade Tools hosts tray
  entries, Control's appear in Tools' menu instead of a second icon. "Start at login" (on by default) replaces Keep
  ready there: a Run entry on Windows, an autostart entry on Linux, both starting it with `--background`. Hidden in
  the tray it uses about 10 MB private memory. macOS keeps the on-demand model.
- **Reopening is instant for a minute.** After you close the window Control stays ready for 60 seconds, then exits
  and uses no memory. Keep ready still keeps it waiting all the time.
- **Tools' tray menu for Control matches the other apps** (with Arcade Tools 1.3.0): Settings and Running apps,
  Updates and Storage work even when Control isn't running.

### Fixed

- **Tools and other apps see a shortcut changed in Control's Settings at once.** Control now rewrites its
  manifest when you change a shortcut there (it did only from Tools or at the next start), and a cleared shortcut
  stays listed with no keys, so Tools still offers to set it.
- **"Take it from Control" and "Take it from <App>" finish the job.** Another app taking Control's shortcut now
  clears it (Link refused the empty shortcut it sends), Control registers a shortcut it took again once the other app
  lets go, and an open Settings window shows the change. "How the shortcuts work" no longer starts with "and" when
  one shortcut is empty.
- **A cleared shortcut says so.** Settings explains "No shortcut. Another app took it or it was cleared" on the
  row, and the welcome card no longer starts a line with " opens your apps" when the Apps key is empty.
- **Escape cancels a shortcut you're recording** instead of leaving Settings.
- **The Apps and Processes shortcuts work on Windows.** They relied on Start-menu shortcut keys that were never set,
  so nothing fired. Control now registers them itself and re-registers at once when you change them; a shortcut
  another program holds shows why in Settings.
- **Any shortcut can be picked, with conflicts shown.** The recorder catches Win combinations and chords other apps
  hold, names punctuation keys correctly, and says who already uses a chord: another Arcade app (**Take it from
  <App>**), Windows itself (**Use anyway** when Windows would still allow it) or another program. The two rows no
  longer share one recorder.
- **Popups opened by a shortcut come to the front** with keyboard focus instead of opening behind the current window.
- Starting Control again with no arguments opens the full app instead of the Apps popup.

## [1.0.3] - 2026-12-12

### Fixed

- **Lists no longer jump back to the top while you scroll.** Every page asked for the selected row to be in view on
  every frame, so the once-a-second repaint pulled a mouse-wheel scroll back to the selection (row 0 on a fresh page).
  Lists now follow the selection only when it moves: arrow keys, Page Up/Down, Home/End, a new search or page.
- **Settings is centred and no longer cut off in narrow windows.** The page used the settings *window* width as a
  fixed column, left-aligned, so below about 1000 px the theme picker, shortcut keys, dropdowns and switches ran off
  the right edge. It now uses the Link standard content column (at most 980 px, centred, 32/36/72 padding).

### Changed

- **Settings sections follow the Arcade standard order:** General (theme, Keep ready), Shortcuts, Updates, Protected
  packages, Processes and storage, Connected apps, About. "Advanced" is gone; its two switches moved to General and
  Connected apps. Source order rows line up with the rows above them.

### Dependencies

- `owned_ttf_parser` 0.25.1 was yanked from crates.io; the lockfile moves to 0.25.3, with `ab_glyph` 0.2.33, which
  builds against it.

## [1.0.2] - 2026-12-11

### Fixed

- **No console window on Windows launches.** `arcade-control.exe` now builds with the Windows GUI subsystem and
  attaches safely to a parent console only for CLI commands while preserving redirected stdout/stderr pipes.
- **Registry uninstall strings with quoted paths containing spaces are preserved** when splitting arguments on Windows.
- **Rapid `--toggle` handoffs no longer race on Windows Named Pipes**, and `--show services` opens Startup and services.
- **Windows shortcut settings now verify Start menu shortcuts exist**, report conflicts with reserved Windows shortcuts,
  and reject unsupported `Win` modifier bindings on `.lnk` shortcuts.
- **System info reports physical display resolution, refresh rate, and DPI scale on Windows**, and formats RAM/VRAM in
  binary GiB/MiB.
- **Multi-file Windows Arcade apps report full install-folder sizes** and show distinct per-app letter tiles.
- **Keyboard shortcut badges use native `Ctrl+`/`Shift+`/`Enter`/`Del` notation** on Windows and Linux instead of macOS
  caret symbols.

## [1.0.1] - 2026-12-09

### Fixed
- **Installing Control through Arcade Tools works.** Tools runs a managed install as
  `--install --silent --channel stable --no-launch`, and 1.0.0 refused `--channel` ("unknown arguments", exit 2), so
  Tools could download and verify 1.0.0 but not install it. `--install` now takes Link's whole install contract:
  `--silent`, `--no-launch`, `--channel stable|nightly` (recorded in the install receipt) and `--keep-download`. The
  package checks in CI and Gates install with Tools' exact arguments.

- `serde` 1.0.229 was yanked from crates.io; the lockfile moves to 1.0.230.

### Packages
- Linux AppImage, Windows installer and macOS DMG. Release can now skip macOS (`macos: false`) when GitHub has no
  macOS runners; 1.0.1 did not need it.

## [1.0.0] - 2026-12-09

### Changed (rc.4: every full-app page rebuilt)
- **Updates:** tick the updates you want; pacman updates tick together, so the system is never half-upgraded. Each
  source says how many password prompts it costs. A snapshot card (when snapper, Timeshift, System Restore or Time
  Machine is present) and a "Restart needed" card for kernel, driver, systemd and glibc updates. AUR rows have
  Review diff.
- **Discover:** category chips and app cards from the real Flathub and Arch AppStream catalogs, with Flathub's
  verified check; arrow keys move across the grid.
- **Startup and services:** switches for login items, a services table with status, boot, and Restart/Stop/Start;
  filters for Running, Failed and At boot; failed services first.
- **Storage:** drive tiles, clickable breadcrumbs, a treemap strip and folder rows with size bars.
- **Cleanup:** tick findings and clean them in one review; leftovers of removed apps stay unticked until you look.
- **System info:** hardware cards, live temperatures, fans and power (hwmon on Linux), and a health card.
- **Logs:** a time, level, program and message table; this boot or earlier boots; errors only or everything; a
  program picker. Enter opens the whole line, Escape closes it, Ctrl+C copies it.
- **Activity:** grouped by day, filters for Failed and Can be undone, and each action says what its undo will do.
- **Settings:** page header, source order with up and down, an About section.
- **Processes:** the full app shows live CPU, memory, network and GPU (or disk) cards with two minutes of history.
- **Uninstall review:** sizes aligned with a Frees total; data folders shown as `~/…`; buttons at the bottom.

### Fixed
- System info showed "Uptime 0 s" and an empty processor model (wrong keys).
- Running dots on Installed went stale outside the Processes page.
- The process list's expand marker was a glyph the font lacks; single-process rows no longer expand into a copy.
- Ctrl+Z on Activity could undo a different entry than the one shown while a search was active.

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
