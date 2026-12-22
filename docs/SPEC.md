# Arcade Control: spec

What the app is and does. How and in what order it gets built is [PLAN.md](PLAN.md); why each choice was made is
[DECISIONS.md](DECISIONS.md). The interactive mockup of every screen is [design/mockup.html](design/mockup.html)
(open it in a browser; screen numbers below refer to its index).

## 1. Purpose

Arcade Control manages your computer: the software on it, what runs, what starts, what fills the disk and what the
hardware is doing. One keyboard-first app on Linux, Windows and macOS, so no single-purpose utility is needed.

- Link id `arcade.control`; desktop id, window class / Wayland app_id and icon `dev.arcade.Control`; repo
  `qa-p1/Arcade-control`; command `arcade-control`; name "Arcade Control".
- Rust + egui (Link's `design-egui` kit), one binary. Accent: crate orange `#c2410c` light / `#fb923c` dark
  (proposal; must pass `design/generate.py`'s contrast checks before use).
- **On demand.** Nothing runs in the background unless the user turns on a feature that needs it (§9).

### What it replaces

| Area | Linux | Windows | macOS |
|---|---|---|---|
| Software | Shelly, Pamac, Octopi, GNOME Software, KDE Discover, Bauh, Gear Lever, AppImageLauncher, Warehouse, Flatseal, update notifiers | Apps & features, Revo Uninstaller, UniGetUI | AppCleaner, Cakebrew/Applite, MacUpdater |
| Processes | Mission Center, GNOME System Monitor, Resources, btop/htop | Task Manager, Process Explorer, Resource Monitor | Activity Monitor, Stats |
| Startup and services | GNOME Tweaks autostart, SystemdGenie, Stacer | Autoruns, Startup apps, services.msc | Login Items, LaunchControl |
| Storage and cleanup | Baobab, Filelight, ncdu, BleachBit, Stacer, `paccache` | WizTree, WinDirStat, CCleaner, Disk Cleanup | DaisyDisk, GrandPerspective, CleanMyMac, OnyX |
| System and logs | CPU-X, hardinfo, inxi, GNOME Logs | Speccy, Event Viewer | System Information, Console |

**Not in scope:** firmware, OS and driver updates; disk partitioning and formatting; firewall, network, display and
sound settings; backups; kernel management. Ideas beyond this spec go to [BACKLOG.md](../BACKLOG.md).

### Boundaries with the other Arcade apps

- **Tools** owns install, update, repair and uninstall of Arcade apps. Control lists Arcade apps like any app, and
  every change to one goes to Tools over Link (`tools` install/uninstall requests). Without Tools, Control runs the
  app's own `--uninstall [--remove-data]` (ARCADE_APP CLI-5).
- **Box** gives up three tools to Control: Process Finder / Terminate (`arcade.system.process`), System Information
  (`arcade.system.system-info`) and Disk / Folder Size Analyzer (`arcade.files.sizes`). Box keeps their names in its
  search and opens Control over Link; Box Flows that use them call Control's headless actions (§7). Duplicate File
  Finder stays in Box.
- Control announces `app.installed`, `app.removed` and `app.updated` (Link 1.2 app events), so Box Flows can start on
  them.

## 2. Surfaces

One window, three shapes. It never closes on its own (ARCADE_APP UI-1): only Escape on an empty view, its shortcut
again, choosing an action that closes it, or an explicit outside click.

| Surface | Opens with | Size | Mockup |
|---|---|---|---|
| Apps popup | Linux `Super+U`, Windows `Ctrl+Alt+U`, macOS `⌃⌥U` | 880×540, centred on the focused monitor | 1–17 |
| Processes popup | Linux `Super+Shift+U`, Windows `Ctrl+Alt+P`, macOS `⌃⌥P` | 880×540 | 18–21 |
| Full app | `Ctrl+Enter` from either popup (same window grows; same search, selection and pane) | 1180×740, resizable, min 720×520 | 22–32 |

- Popups follow the kit's overlay template (STANDARD.md §7): 44 px search field, 52 px two-line rows, selected row =
  `accent-soft` + 2 px accent bar, 28 px hint bar with key chips. The full app follows the window shell (§6): 212 px
  sidebar, groups "Software" (Installed, Updates, Discover), "System" (Processes, Startup and services, Storage,
  Cleanup, System info, Logs), then Activity and Settings.
- Two panes in every list surface: list left, live details right. Reviews, installs, logs and errors replace the
  right pane; nothing opens a second window.
- Windows defaults differ because Windows reserves `Win+U` (Accessibility) and `Ctrl+Shift+Esc` (Task Manager);
  macOS because `⌘U` is underline everywhere. All shortcuts are rebindable (Settings → Shortcuts).

## 3. Keys

| Where | Key | Does |
|---|---|---|
| Everywhere | typing | Search (focus is always in the search field) |
| | `↑` `↓` `PgUp` `PgDn` `Home` `End` | Move |
| | `Ctrl+Enter` | Grow into the full app / shrink back |
| | `Ctrl+L` | Live log of the running job |
| | `Ctrl+1`…`Ctrl+9` | Full app sections (also grows the window) |
| | `Esc` | One step back (UI-2): review → details, details → list, clear search, clear marks, full → popup, then close |
| Apps | `Enter` | Details (permissions, data, dependencies, problems) · Install (on an available app) · Confirm (in a review) |
| | `Delete` (`Shift+Backspace` on Mac keyboards) | Uninstall review |
| | `Tab` | Mark for a batch |
| | `D` | Include data in an uninstall review |
| | `←` `→` | Pick the source of an available app |
| | `Ctrl+U` / `Ctrl+Shift+U` | Update selected / Update all |
| | `Ctrl+O` | Open the app |
| | `Ctrl+H` | Show command-line tools and system packages |
| Processes | `→` `←` / `Enter` | Expand / collapse an app into its processes |
| | `Delete` / `Shift+Delete` | Quit / Force quit review |
| | `Ctrl+I` | The app's details in Apps |
| | `Ctrl+S` | Sort: CPU, memory, network, name |
| Storage | `Enter` / `Backspace` / `Delete` | Into folder / up / Trash review |

Every key is listed in the shortcut sheet (`docs/user/shortcuts.json`, validated by `arcade-link shortcuts validate`).

## 4. Features

Each feature names its mechanism per OS. "Elevated" means it goes through §6.

### 4.1 Apps: scan, details, uninstall

**Sources.** Each implements one trait (PLAN §2). A source that isn't present on the system is silent.

| OS | Sources |
|---|---|
| Linux | pacman (repo), AUR (foreign packages: `pacman -Qm`), Flatpak (user and system), Snap, AppImage (launcher entries + scan of `~/Applications`, `~/AppImages`, `~/.local/bin`, `~/.local/opt`, `~/Downloads`, `/opt`), Arcade (Link receipts in `<data>/arcade/installs`), cargo, pipx, npm `-g`, manual (user `.desktop` entries not owned by a package; installer-provided `uninstall*` scripts) |
| Windows | Registry uninstall keys (HKLM 64/32-bit, HKCU), winget (COM API `Microsoft.Management.Deployment`), Store/MSIX (`PackageManager` per user), Scoop, Chocolatey, portable apps (Start menu shortcuts to executables with no uninstall entry), Arcade, cargo, pipx, npm |
| macOS | App bundles in `/Applications`, `~/Applications`, `/Applications/Utilities`; Mac App Store (receipt in bundle, `mas` if present), Homebrew formulae and casks (`brew info --json=v2 --installed`), `.pkg` receipts (`pkgutil`), Arcade, cargo, pipx, npm |

**One app, many records.** Records from different sources that are the same app (a cask and its `.app`, a winget
package and its registry entry, a pacman package and its `.desktop`) are merged into one row with every source shown.

**List scope.** Default: apps (things with a launcher, or Flatpak/Snap/AppImage/Arcade/Store/`.app`). `Ctrl+H` adds
command-line tools, libraries, fonts, drivers and system packages. Protected packages (§5) are hidden until then.

**Details pane** (Enter): version, size (installed + data), install date and source, update available, running state
and memory, starts at login, what it depends on and what needs it, data folders with sizes, launchers, files
(`Ctrl+F` for all), its own uninstaller if it has one, permissions (§4.8), recent problems (§4.7).

**Uninstall review** (Delete) replaces the right pane: what goes (with the dependencies that become unneeded), space
freed, the exact method, "quits it first" if running, and "Also remove its data" (off; `D`; exact folders and sizes;
to Trash). Enter confirms. Batch (`Tab` marks, then Delete) groups by source with one elevation for all.

| Source | Removal | Data folders offered |
|---|---|---|
| pacman / AUR | `pacman -Rns` (dry run first with `--print` for the review; elevated) | XDG dirs matching the package and its app id |
| Flatpak | `flatpak uninstall --user` or `--system` (+ `--delete-data`), then `--unused` | `~/.var/app/<id>` |
| Snap | `snap remove [--purge]` (elevated) | `~/snap/<name>` |
| AppImage | Trash the file and its launchers, icons and `.desktop` actions | XDG dirs matching its name |
| Arcade | Tools over Link; else the app's `--uninstall` | the catalog's data folders for that app |
| cargo / pipx / npm | `cargo uninstall` / `pipx uninstall` / `npm uninstall -g` | caches named after it |
| manual | its own `uninstall*` script if present; else Trash its launcher only (files listed, never guessed) | matching XDG dirs |
| Registry entry | `QuietUninstallString` when present, else `UninstallString` (MSI: `msiexec /x {GUID} /qb`); elevated if machine-wide | `%APPDATA%`, `%LOCALAPPDATA%` folders matching publisher/name |
| winget | `winget uninstall` through the COM API | as registry |
| Store / MSIX | `PackageManager.RemovePackageAsync` | package data is removed with it |
| Scoop / Chocolatey | `scoop uninstall [--purge]` / `choco uninstall` (elevated) | — |
| `.app` bundle / App Store | Trash the bundle (elevated if root-owned) | `~/Library/{Application Support,Caches,Preferences,Containers,Group Containers,Saved Application State,Logs}` matching bundle id |
| Homebrew | `brew uninstall [--cask] [--zap]` | cask `zap` stanza |
| `.pkg` | its own uninstaller if the vendor ships one; else remove the files `pkgutil --files` lists (review shows every path), then `pkgutil --forget` (elevated) | as `.app` |

After every removal the source is re-scanned; the review's promise is checked against what is actually gone, and the
toast says so ("Uninstalled Discord. Freed 1.5 GB." or what is left).

### 4.2 Apps: search, install, updates

**One search box.** Installed matches first, then "Available", one row per app with every source that has it.
Recommended source order (Settings): official repo → Flatpak / Store → AUR / community. `←` `→` picks, Enter installs.

| OS | Search and metadata | Install | Updates |
|---|---|---|---|
| Linux | `pacman -Ss` on the current sync db, AUR RPC v5, Flathub/remotes via `flatpak remote-ls` + AppStream, `snap find`, AppStream (`archlinux-appstream-data` when present) for names, icons, categories | pacman `-S` (elevated), AUR (§4.2.1), `flatpak install`, `snap install`, AppImage download + launcher | `checkupdates` (pacman-contrib; never `-Sy` alone), AUR RPC vs `pacman -Qm`, `flatpak remote-ls --updates`, `snap refresh --list`, AppImage update info (zsync / GitHub releases), crates.io / PyPI / npm registry versions |
| Windows | winget COM `FindPackages` (winget + msstore sources), `scoop search`, `choco search` | winget COM `InstallPackageAsync`, `scoop install`, `choco install` (elevated) | winget COM `IsUpdateAvailable`, `scoop status`, `choco outdated`, registry |
| macOS | `formulae.brew.sh` JSON API (cached daily), `mas search` | `brew install [--cask]`, `mas install` | `brew outdated --json=v2`, `mas outdated`, Sparkle appcasts (`SUFeedURL` in Info.plist) for dragged-in apps |

- **Partial upgrades are never done on Arch.** Control never runs `pacman -Sy` without `-u`. An install from a stale
  sync db that 404s offers "Update everything first" (`-Syu`).
- **Updates page:** grouped by source, all ticked; Update all is one elevation per source family; running apps are
  restarted after only if Control quit them; a restart-needed card when the kernel or core packages change.
- **Update check:** once a day by a system timer that runs `arcade-control --check-updates` and exits (systemd user
  timer / Task Scheduler / launchd agent), writes the count to `<cache>/arcade/control/updates.json`. Shown as a badge in
  Control and a dot on Tools' tray icon (Tools reads the count over Link or from the file). No notifications.
- **Snapshots before updates** (on by default when the kernel or a protected package changes, opt-in otherwise):
  Linux `snapper create --type pre/post` (skipped when `snap-pac` already does it) or `timeshift --create`; Windows
  `Checkpoint-Computer` (System Restore; note its one-per-24 h limit); macOS `tmutil localsnapshot`. Activity offers
  "Roll back" where the tool supports it.

#### 4.2.1 AUR

- First install shows the whole PKGBUILD (and `.install` script) in the right pane; updates show only the diff since
  the installed version. Nothing builds until the user confirms.
- Build with the user's helper (paru, then yay) non-interactively after Control's own review, with its sudo command set
  to the platform's elevation (`pkexec`), so the install step asks through polkit. Without a helper: `makepkg -si`
  with `PACMAN_AUTH=(pkexec)`. Builds run as the user, in the background, with the live log.

### 4.3 Processes

- **Grouped by app** (default; flat and tree views in the full app). Background services below apps.
- **Grouping:** Linux: Hyprland `hyprctl clients -j` window pids, systemd scopes/cgroups (`app-*.scope`,
  `app-flatpak-<id>-*.scope`), `/proc/<pid>/root/.flatpak-info`, AppImage mount paths, `.desktop` `Exec`/
  `StartupWMClass` matching, then the process tree. Windows: top-level window owners (`EnumWindows`), process tree,
  executable path → install location. macOS: `NSRunningApplication` bundle ids, bundle path prefixes, process tree.
  Orphans (parent gone, no window, an app's child) are flagged.
- **Columns:** CPU, memory, network, disk; GPU in the full app. Header: total CPU, memory, GPU, temperature.
- **Graphs** start when the window opens (sampling 1 s while visible, none when hidden), unless history is on (§9).
- **Quit** asks the app to close (Linux: `hyprctl dispatch closewindow` / `SIGTERM`; Windows `WM_CLOSE`; macOS
  `NSRunningApplication.terminate`); after 5 s the review offers **Force quit** (`SIGKILL` / `TerminateProcess` /
  `forceTerminate`). Protected processes (compositor, shell, audio, WindowServer, explorer, display manager) can't be
  quit from Control.
- **Per-app network:** Linux needs a helper with `CAP_NET_RAW,CAP_NET_ADMIN`, installed once into
  `/usr/local/libexec/arcade-control/` (elevated, removed by `--uninstall`); Windows uses the ETW kernel network
  provider through the elevated sampler task, set up once; macOS reads `nettop` (unprivileged). Until set up, the
  column offers "Set up".

### 4.4 Startup and services

| | Linux | Windows | macOS |
|---|---|---|---|
| Starts at login | `~/.config/autostart` and `/etc/xdg/autostart` (disable = user `Hidden=true` override), systemd user units, Hyprland `exec-once` / `hl.exec_cmd` at start (read-only, parsed from the config files) | HKCU/HKLM `Run`, Startup folders, logon Scheduled Tasks; on/off through `StartupApproved` like Task Manager | Login items (System Events), `~/Library/LaunchAgents`, `/Library/LaunchAgents`; macOS 13+ background items open System Settings when they can't be changed from outside |
| Services | systemd user + system units over D-Bus (system changes use polkit's own interactive auth) | Service Control Manager (elevated) | `launchctl` user agents; LaunchDaemons elevated |
| Actions | on/off at login or boot, start, stop, restart, see the command and status | same | same |

Arcade apps' own Start at login goes through the app (Link settings), never by editing its entry. Desktop-critical
services are locked (§5). Switching off never deletes anything.

### 4.5 Storage

- Drives with used/total; a treemap strip of the current folder; an ncdu-style list (Enter in, Backspace up, Delete
  Trash review).
- Fast parallel scan, cached; stays on one filesystem unless asked; hard links counted once; btrfs subvolumes and
  APFS clones noted; apparent vs on-disk size. Windows: `FindFirstFileExW` large fetch (MFT reading later, see
  BACKLOG). macOS: `getattrlistbulk`.
- Replaces Box's Folder Size Analyzer (`control.storage` action).

### 4.6 Cleanup

Found, never cleaned without a review. Every item shows size, what exactly goes and how.

| Linux | Windows | macOS |
|---|---|---|
| pacman cache (`paccache -rk2`), AUR helper cache, orphaned packages (`pacman -Qdtq`), unused Flatpak runtimes, Snap disabled revisions, leftovers of removed apps (data folders with no owner), broken launchers, old snapshots, `~/.cache` of removed apps, journal size (`journalctl --vacuum-size`) | leftovers of removed apps (AppData), winget/Scoop/Choco caches, broken shortcuts, orphaned uninstall entries (registry backed up first), Windows temp folders | Homebrew cache (`brew cleanup`), leftovers of removed apps (`~/Library/*` by bundle id), broken login items, user caches of removed apps |

### 4.7 System info and logs

- **Hardware and OS:** CPU, GPU, memory, drives, displays, OS/kernel, uptime; Copy diagnostics. Replaces Box's System
  Information (`control.sysinfo` returns the same structured JSON Box's tool did).
- **Sensors** (live while visible): Linux hwmon/`amdgpu`/NVML; Windows NVML/ADLX for GPUs, CPU temperature only where
  the OS exposes it (no third-party kernel drivers; shown as "Not available on this PC" otherwise); macOS IOKit HID
  sensors.
- **Health:** battery wear and cycles (UPower / `root\wmi` battery classes / `AppleSmartBattery`); drive health
  (udisks2 ATA SMART + NVMe; Windows `Get-PhysicalDisk` health without elevation, reliability counters elevated on
  request; macOS `diskutil` SMART status).
- **Logs:** the journal (`journalctl -o json`), Event Log (Application + System via `EvtQuery`), unified log
  (`log show --style ndjson`). Filtered to this boot and errors/warnings by default; filter by app, service, level,
  text. Each app's recent crashes and errors also show in its details, with "Copy for an issue".

### 4.8 Permissions

In each sandboxed app's details: Flatpak (filesystem, devices, network, sockets, portals, environment; via
`flatpak override --user` with Reset), Snap (`snap connections`, connect/disconnect, elevated), Windows (Store app
capabilities: shown, with a link to the Settings page that changes them), macOS (TCC: shown read-only where readable,
with a link to the Privacy pane). Changes apply on the app's next start, and the pane says so.

### 4.9 Activity

Every job with its full log, result and time; Roll back (snapshots) and Undo (startup/service toggles, Trash restores)
where possible. Kept 90 days in `<data>/arcade/control/activity/` (schema-versioned NDJSON).

## 5. Safety

- **Protected list** (data file, editable in Settings): Linux `base`, `linux*`, `glibc`, `systemd*`, `pacman`, `sudo`,
  the login shell, bootloader, `mkinitcpio`/`dracut`, `mesa`, GPU drivers, display manager, compositor, desktop shell,
  `pipewire*`, NetworkManager, `polkit`, `dbus`, the AUR helper; Windows system components and frameworks (VC++
  runtimes, .NET, WebView2, Edge, drivers); macOS system apps and `/System`. Hidden by default; removing one shows a
  red warning and needs its name typed. Protected services and processes are locked.
- Dry run before every package-manager change; the review shows its result, never a guess.
- Files go to the Trash (`gio trash` / `IFileOperation` with undo / `NSFileManager.trashItem`), never deleted outright.
- Never edits the user's shell, desktop or compositor config. Hyprland binds and window rules are runtime only
  (`hyprctl eval` on Lua configs, `hyprctl keyword` before 0.55), re-applied on config reload.
- Elevation runs only system-owned binaries with an allow-listed operation set (§6). Control never sees passwords.
- No telemetry. Network use: package sources and registries named in §4.2 only.

## 6. Elevation

| OS | How | One prompt per |
|---|---|---|
| Linux | `pkexec` running root-owned system binaries only: the package manager directly, or `/bin/sh -c` with a script Control composed from allow-listed commands with every argument shell-quoted (one prompt for a batch). systemd changes use polkit through D-Bus. Never a user-writable binary as root. | job |
| Windows | `ShellExecuteEx` `runas` of `arcade-control.exe --elevated <plan.json>` from the installed (Program Files or `%LOCALAPPDATA%\Programs`) location; the elevated process validates the plan against the allow-list and runs it | job |
| macOS | `osascript` `do shell script … with administrator privileges` with the same allow-listed script approach (no privileged helper until the app is signed) | job |

## 7. Link

Manifest actions (all `privacy: local`):

| Action | Accepts | Headless | For |
|---|---|---|---|
| `control.show` | `text/plain` (optional query) | no | Open the apps popup, optionally searching |
| `control.processes` | — | no | Open the processes popup |
| `control.uninstall` | `text/plain` (app id or name) | no | Open the uninstall review for an app (never removes without the review) |
| `control.storage` | `file/folder` | no | Open Storage at a folder (Box's folder size entry) |
| `control.sysinfo` | — | yes | Structured system info JSON (Box Flows) |
| `control.process-list` | `text/plain` (optional filter) | yes | Structured process list JSON (Box Flows) |
| `control.updates` | — | yes | Update count and list JSON (Tools' tray dot) |

Events (Link 1.2): `app.installed`, `app.removed`, `app.updated` with `{id, name, source, version}`.
Connected apps page per the kit. Pairs sentences go into the catalog.

## 8. Data and files

All under `arcade/control` in the platform folders (`arcade_link::paths::app_dirs`), every file schema-versioned and
written atomically (FS-1…FS-3):

| File | What |
|---|---|
| `config/settings.json` | Settings, shortcuts, source order, protected-list additions |
| `cache/index-<source>.json` | Last scan per source (the popup opens from these) |
| `cache/updates.json` | Last update check result |
| `cache/storage/` | Folder scan results |
| `data/activity/*.ndjson` | Activity log, 90 days |
| `data/history.bin` | Ring buffer, last hour (only with history on) |
| `logs/` | Rotating app logs (LOG-1) |

## 9. Lifetime and budgets

- **In the tray on Windows and Linux** (C25). Closing the window keeps the process, with its shortcuts held and nothing
  else running; Quit in the tray menu ends it, after any running job. On macOS it is on demand: it exits when the window
  is hidden and no job is running, and jobs keep it alive with no window. Single instance (RT-1): a second start hands
  its command (`--toggle apps|processes`, `--show …`) to the running one.
- **Optional background pieces**, each a separate one-shot or tiny process, off unless stated: the daily update check
  (on), history sampler (off), per-app network helper (off until set up).

| Budget | Target |
|---|---|
| Show latency from shortcut | ≤ 100 ms warm, ≤ 150 ms cold (measured in Stage 1; see PLAN risk R1) |
| First process sample | ≤ 1 s |
| Window open memory (PSS) | ≤ 60 MB apps, ≤ 70 MB processes, ≤ 90 MB full app with Storage |
| Background idle | Windows and Linux: ≤ 12 MB in the tray, no timers of its own. macOS: 0 (no process); with history on ≤ 8 MB |
| Full re-scan of all sources | ≤ 1.5 s on the owner's Linux PC (excluding network searches) |
| Package size | AppImage ≤ 25 MB |
