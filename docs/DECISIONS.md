# Decisions

Owner decisions from the planning conversation of 2026-12-08, with the reason where one was given. Newest last.

| # | Decision | Why / note |
|---|---|---|
| 1 | Started as a simple uninstall popup (an fzf TUI on Super+U); grows into a GUI app manager | The TUI's speed was right; it needed to be a proper app |
| 2 | Its own Arcade app, not a part of Tools | Enough features to stand alone |
| 3 | Name: **Arcade Control** (was "Depot" while it was only software) | Covers apps, processes, startup, storage and system |
| 4 | Rust + egui, one binary | Fastest to open, lowest memory; Link's egui kit exists; Find is the reference |
| 5 | Linux, Windows and macOS all in 1.0 | "Everything means everything": no other tool should be needed |
| 6 | Arcade apps are listed; their install/update/uninstall goes to Tools | One owner per job (the one-verb rule) |
| 7 | On demand: nothing resident; a daily update check by a system timer | Keep idle cost at zero |
| 8 | Sources: every one per OS (repos, AUR, Flatpak, Snap, AppImage, dev tools, manual; winget, Store, Scoop, Choco, registry; Homebrew, App Store, bundles, pkg) | "Everything means everything" |
| 9 | Popup: two panes (list + live details, like fzf's preview), centred 880×540, comfortable rows with icon and description | Chosen from mockups |
| 10 | The popup grows into the full app (same window, Ctrl+Enter) | Keeps search and selection |
| 11 | One search box for installed and available apps | Chosen from mockups |
| 12 | Actions on fixed keys with a hint bar | Keyboard first, like the TUI |
| 13 | Uninstall review replaces the right pane | Chosen from mockups |
| 14 | Jobs keep running after the window closes, with a job strip, live log and a notification; Control exits when done | Owner wants to keep multitasking (picked by Claude, accepted) |
| 15 | Core packages hidden by default **and** need their name typed to remove | "Both" |
| 16 | List shows apps by default; Ctrl+H adds CLI tools and system packages | |
| 17 | Updates: badge only (and Tools' tray dot), no notifications | |
| 18 | Leftover data off by default; D includes it; to Trash | |
| 19 | AUR: whole PKGBUILD on first install, diff on updates | Owner delegated technical safety choices to Claude |
| 20 | Task manager, startup, services, storage map, cleanup, system info, logs, permissions, snapshots before updates, per-app network all in | Replace single-purpose utilities (Mission Center and the like) |
| 21 | Processes popup on its own shortcut (Linux Super+Shift+U); just these two popups | |
| 22 | Processes grouped by app by default | Chosen from mockups |
| 23 | Box's Process Finder, System Information and Folder Size Analyzer move to Control; Box keeps hand-off entries; Duplicate Finder stays in Box | Box's process tool is basic; one owner per job |
| 24 | System services included (start/stop/enable), behind the system's password prompt, desktop-critical ones locked | "Everything incl. system" |
| 25 | Flatpak/app permissions live in each app's details | |
| 26 | Cleanup always reviewed before anything goes | |
| 27 | Disk map: ncdu-style list as the main view, treemap strip for the overview | Owner delegated; keyboard first |
| 28 | Logs: per-app in details and a full log page | "Both" |
| 29 | No firmware, OS or driver updates | "Nope" |
| 30 | Process history: off by default, one switch (a ~5 MB sampler) | Owner delegated; keeps the on-demand rule |
| 31 | Snapshots before kernel/core updates by default; opt-in for others | Owner delegated |
| 32 | Shortcuts: Linux Super+U / Super+Shift+U; Windows Ctrl+Alt+U / Ctrl+Alt+P; macOS ⌃⌥U / ⌃⌥P | Win+U, Ctrl+Shift+Esc and ⌘U are taken by the systems. Caelestia's Super+U is removed by the owner; Control never edits config |
| 33 | Accent: crate orange `#c2410c` / `#fb923c` (proposal) | The one hue family the fleet doesn't use; must pass the kit's contrast checks |

## Open (owner)

- **R1 in PLAN §4:** if cold show latency misses the budget, "Keep ready" resident mode vs. accepting the latency.
- **Other Linux families** (apt, dnf, zypper, Nix): not in 1.0 unless the owner says so (BACKLOG).
