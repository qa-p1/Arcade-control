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
| 34 | 1.0.1 ships for Linux and Windows only; the macOS DMG waits for a later release (2026-12-09) | GitHub had no macOS runners for hours and the owner said to stop waiting on them. Release, the tag workflow and Gates take `macos: false` for this; push and pull-request CI still run macOS. Mac users stay on 1.0.0 until an rc with a DMG is promoted. **Update:** macOS runners came back before 1.0.1 shipped, so 1.0.1 (rc.3) was built with macOS on and includes the DMG; the switch stays for next time |

## Decided by Claude, owner to confirm

Each was the safest option at the time; change any of them by saying so.

| # | Decision | Why / evidence |
|---|---|---|
| C1 | **R1: "Keep ready" is an opt-in setting, off by default.** Cold show measured on CI-like software rendering (Xvfb + llvmpipe, 4 cores, demo profile) is median 214–261 ms (apps popup) and ~219–260 ms (processes popup); 85–128 ms of that is the first frame. That misses 150 ms. With Keep ready on, a hidden process stays after the first close: warm show is median 61–68 ms (p90 ~70 ms, budget ≤ 100 ms) at ~42 MB hidden PSS (its own budget, ≤ 45 MB). | The rule: measure, and if cold misses 150 ms, implement Keep ready opt-in with its own budget. Real-GPU numbers come from LOCAL-PROMPTS C step 5. |
| C2 | **A shortcut keeper** (`arcade-control --background`) holds the global shortcuts on Hyprland, X11 and macOS: 4.6 MB PSS / 6.4 MB RSS, one thread, no window and no Link endpoint. Windows needs no process (the Start-menu shortcuts carry the hotkeys). PERF-1 gives Control 8/12 MB. | A global shortcut needs something listening. The keeper is the smallest way to do that without editing the user's desktop config (decision 32). |
| C3 | **Hyprland:** binds and the popup window rule are added at runtime: `hyprctl keyword bind`, or `hl.window_rule` via `hyprctl eval` on Lua configs (0.55+), matching class `dev.arcade.Control` and title `Arcade Control · …`. The keeper re-applies them after a config reload. Nothing is written to the config. | Same as Find's runtime-bind pattern; matching the title floats only the popups, not the full app. |
| C4 | **Link on-demand profile:** an app declares `X-Arcade-Lifetime=on-demand` in its desktop entry (and `"lifetime":"on-demand"` in `--status`). Conformance then needs no tray icon and reports UI-3 as not applicable. | A repository check can read a desktop entry without running the app; Link PR #100. |
| C5 | **Link's shared shortcut list** has only the apps popup (`Super+U` / `Ctrl+Alt+U`). The processes popup is in Control's own shortcut sheet and manifest. | One fleet-wide entry per app, as the other apps have. |
| C6 | **Peer descriptions and tagline** ("Apps, processes, startup, storage and system info, one shortcut away.") written by Claude. | Copy, easy to change in Link's `manifest.rs`. |
| C7 | **Accent soft and on-accent colours** come from the kit's formula on #c2410c / #fb923c and pass its contrast checks. | Decision 33 named only the base colours. |
| C8 | **Per-app network on Linux without a helper:** TCP byte counters from `sock_diag`, mapped to processes by socket inode. This needs no privileges for the user's own apps. UDP and other users' processes show "—". macOS uses `nettop`. Windows shows "—" until an elevated ETW sampler exists (open, in STATUS). | No setcap or root helper to install or audit for 1.0. |
| C9 | **macOS: `LSUIElement` is true** (no Dock icon). The full app is reached from the shortcut, Spotlight or `--show`. | An on-demand popup app; the popups must not add a Dock icon each time they open. |
| C10 | **Live tests run on throwaway machines only.** On Linux a normal user runs them (Arch container: pacman, AUR, AppImage, own uninstaller, pipx, npm; Ubuntu runner: Flatpak, Snap, a systemd user unit, snapper). A polkit rule answers pkexec, and a wrapper counts the prompts: every job asks at most once, and an elevated job exactly once. The Windows and macOS runner accounts are administrators; there, the elevated code runs without a prompt, as it does for an already-elevated user. The UAC and osascript prompts themselves are checked by hand in LOCAL-PROMPTS D and E. | CI has no one to type a password; polkit is the real prompt path on Linux, minus the dialog. The elevation scripts themselves are unit-tested. |
| C11 | **What has no live CI test:** the Microsoft Store and the Mac App Store (both need a signed-in account), Steam, real-GPU budgets, and the Caelestia shortcut clash (it needs the owner's desktop). These are covered by fixture-tested parsers and plans, and are in LOCAL-PROMPTS. AUR, Flatpak (with data), Snap, Scoop, winget, installer entries, casks, bundles and .pkg removal now have live tests. | Safety: no installs outside throwaway runners; accounts are the owner's. |
| C12 | **1.0 gates** come from this repo's `gates.yml`, not Link's `app-gates.yml`, which needs a previous stable release (for the upgrade, N-1 and delta jobs). The upgrade path is tested from an earlier rc to the current one, on Linux and Windows. From 1.0.1, `app-gates.yml` applies. | There is no earlier stable Control. |
| C13 | **The user guide has no Processes screenshot.** Under Xvfb in CI, the process list shows the harness's own processes. | It would show the CI machine, not a user's desktop. Add one from the owner's PC. |
| C14 | **Peers start Control with `--serve`.** The manifest's `launch.background` is a windowless instance that serves Link, opens the window a peer asks for, and exits after 20 s if nothing comes. It is not the shortcut keeper, which has no Link endpoint. Written into Link's on-demand profile. | Link's `launch_and_connect` starts `launch.background` for interactive actions. The keeper could not answer them. |
| C15 | **Box hand-off details.** Process Finder opens `control.processes`, passing the search text (an optional `text/plain` input beyond SPEC §7's "—"). System Information opens `control.show` with the option `page: "system"`, so no new action is needed. Folder Size Analyzer opens `control.storage` at the folder. In Flows, `arcade.system.process` and `arcade.system.system-info` call `control.process-list` and `control.sysinfo`. §7 has no headless folder-size action, so `arcade.files.sizes` keeps Box's builtin in Flows. Without Control installed, Box's own tools still run and show PLAN's "Install Arcade Control" offer (a Tools request), so Box users lose nothing before Control is stable (Box PR #81). `control.storage` accepts `folder/reference`: that is Link's kind for a folder, and SPEC §7's `file/folder` is not a Link kind. | Keeps §7's action list. Box Flows keep working with or without Control. |
| C16 | **Catalog:** Control is listed in the `toolbox` category. The entry merges before 1.0.0 is promoted; Tools only offers apps with a stable release, so it shows "No stable release" until then. | The catalog validator needs the entry for Link's fleet and Tools' tests. Tools follows stable only. |
| C17 | **Warm show (Keep ready) is recorded, not reworked, for 1.0.** It meets its ≤ 100 ms budget locally (median 54–65 ms, Xvfb + llvmpipe) but misses by 6–9 ms on GitHub's runners (106 ms on the published rc.2, 109 ms in CI). Most of it is the hidden instance building a new window and GL context on each show. Keeping the window mapped but hidden would be faster, but it changes the window lifecycle on all three OSes. LOCAL-PROMPTS measures it on real hardware; if it misses there, that is the follow-up. Update: the promoted 1.0.0 (rc.3) measured median 86 ms, p90 94 ms in Gates, inside the budget. | A lifecycle change at rc stage risks the Escape ladder and focus behaviour that the e2e tests now pass. The setting is opt-in and off by default. |
| C18 | **Data goes to the Trash, never deleted in place, even where SPEC §4.1's table names a deleting flag.** "Also remove its data" on Flatpak moves `~/.var/app/<id>` to the Trash instead of `--delete-data`. Snap removes without `--purge`: `~/snap/<name>` goes to the Trash, and snapd keeps its automatic snapshot of the rest. Scoop has no `--purge`: persisted data goes to the Recycle Bin. Homebrew has no `--zap`: the cask's zap paths in the home folder go to the Trash. Activity's Undo restores them (live-tested on Linux and Windows). | SPEC's rule "Files go to Trash" and the undo log outrank the table's flags, which delete with no way back. |
| C19 | **Snapshots before changes are wired into updates.** The setting applies (default: core packages only, i.e. the protected list such as `linux*` and `glibc`). Snapper takes a pre/post pair in the same prompt: the post runs even if the update fails, and Activity's Undo names the pre snapshot. Where `snap-pac` is installed, Control takes none, because snap-pac already takes a pair for every pacman transaction. Timeshift, Windows restore points and Time Machine local snapshots take one snapshot first. | SPEC asks for a snapshot before risky changes. Two pairs per update would only clutter the rollback list. |
| C20 | **Updates: pacman updates tick as one.** Unticking one unticks all of them; AUR, Flatpak and the rest tick one by one. | Arch forbids partial upgrades; a ticked subset of repo packages would be one. |
| C21 | **Cleanup: a removed app's leftovers and unused containers start unticked.** Caches, orphans, old revisions and broken launchers start ticked. | Leftovers are someone's data; caches rebuild themselves. Everything still goes to the Trash. |
| C22 | **Discover is built from AppStream** (Flatpak's appstream for each remote, and archlinux-appstream-data when pacman is present) merged by name, plus a short list of well-known apps ranked first. No network call of its own. | AppStream is what GNOME Software and KDE Discover use, it ships with the package tools, and it is offline once fetched. |
| C23 | **Cold show stays a recorded miss on software rendering.** Profiled on rc.4: Control's own work before the window is about 2 ms; creating the GL context on llvmpipe takes 90–120 ms and the first frame 12–30 ms. Turning vsync off changed nothing. Keep ready (C1) is the answer until real-GPU numbers say otherwise. | Nothing left in Control's code to cut; the rest is the renderer. |
| C24 | **Control signs with the fleet's next update-signing key** (minisign key id 77572AEF081320ED, created 2026-12-08 with `arcade-link keygen --secret-to-gh qa-p1/Arcade-control`). Tools 1.2.0 (Arcade-tools #92) trusts it as the next key beside the current one (960D066D55F93A94). The other apps move to it at the next rotation, and the old key leaves Tools one release later. | The fleet's private key exists only as the other apps' Actions secrets and can't be copied (Link docs/SIGNING.md); Rotation is the documented way to give a new repo a key without regenerating every app's secret. |

## Open (owner)

- **R1 in PLAN §4:** measured and handled as C1 above (Keep ready opt-in). The owner confirms, or chooses to accept the latency and drop the setting.
- **Other Linux families** (apt, dnf, zypper, Nix): not in 1.0 unless the owner says so (BACKLOG).
