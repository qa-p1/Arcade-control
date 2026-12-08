# Status

Read this first after a restart. Updated after every merged PR.

## Where 1.0 is

| Area | Linux | Windows | macOS |
|---|---|---|---|
| Apps: scan, merge, details, uninstall review, leftovers to the Trash | done (fixtures; live pacman, AUR, Flatpak + data, Snap, AppImage, own uninstaller, pipx, npm) | done (fixtures; live Chocolatey, winget, Scoop, per-user and per-machine installers) | done (fixtures; live Homebrew, cask, bundle + data, .pkg) |
| Apps: search, install, updates, snapshots | done | done | done |
| Processes popup and page | done | done (network: "—", see Open) | done |
| Startup, services | done | done | done |
| Storage and cleanup | done | done | done |
| System, logs | done | done | done |
| Shortcuts | Hyprland runtime binds and keeper; X11 keeper; other Wayland desktops: manual binding shown | Start-menu hotkeys | keeper (Carbon) |
| Packaging | AppImage, verified install/repair/uninstall/upgrade | Inno per-user, verified install/uninstall/upgrade | universal DMG, verified install |
| Desktop e2e (Link Tier 1, headless Hyprland) | tests/desktop/control_desktop.py | n/a | n/a |
| Link conformance | 24 checks, 0 failed (with Link 1.3.x's on-demand profile) | | |

### LOCAL-PROMPTS A–E: what CI verifies, and what only a real desktop can

The owner asked Claude to verify everything it can on Linux, as much as possible on Windows and macOS, and then
promote 1.0.0. CI jobs `live-arch`, `live-ubuntu`, `live-windows` and `live-macos` (tests/live_sources.rs,
tests/live_system.rs) run Control's own plans against the real systems, and Gates checks the installed packages.

| Prompt | Verified in CI | Needs the owner's desktop |
|---|---|---|
| A2 shortcut | Hyprland runtime binds and keeper (desktop e2e, headless Hyprland) | clash with Caelestia's own binds |
| A3 removals | pacman, AUR (PKGBUILD review first), Flatpak + data to Trash and Undo, Snap, AppImage + launcher, own uninstaller, pipx, npm; one polkit prompt per job counted | the polkit dialog itself |
| B1 updates + snapshot | snapshot policy wired (unit test), snapper pre/post pair around a real elevated change in one prompt (Ubuntu btrfs loop), snap-pac skip (unit) | a pending kernel update on the owner's Arch |
| B2 install twice | search → install → scan → remove for every source above | Obsidian's own two sources |
| C1 orphans | an app's helper orphaned, grouped as the app with "orphan", quit then force-quit, bystander untouched, protected names refused | T3 Code itself |
| C2 startup | autostart entry off/on, Hyprland exec-once shown locked and untouched, systemd user unit disable/enable | — |
| C3 storage, cleanup | exact sizes of a planted tree, home scan, a removed app's leftovers found, sent to Trash, restored | — |
| C4 sensors | memory, drives, sampler on a VM (no sensors there) | temperatures, fans, SMART |
| C5 budgets | Xvfb + llvmpipe, recorded below | real-GPU numbers |
| D (Windows) | Chocolatey, winget, Scoop, per-user and per-machine installer entries; Run key and Startup folder off/on; processes, storage, cleanup, system; install/uninstall/upgrade of the package | UAC dialog, Store apps, Ctrl+Alt+U on a real desktop |
| E (macOS) | Homebrew, cask, bundle + data, .pkg removal (as root); LaunchAgent off/on, system items locked; processes, storage, cleanup, system; DMG install | osascript dialog, Mac App Store, ⌃⌥U on a real desktop |

DECISIONS C10, C11, C18 and C19 record the choices this needed.

## Budgets

GitHub runner (Xvfb + llvmpipe, 4 cores, demo profile, `scripts/budgets.py`), measured on the **published** files in
Gates. The 1.0.0 column is the promoted rc.3; the local column is this session's container on the same software
renderer.

| Budget | Target | 1.0.0 = rc.3 (Gates) | rc.2 (Gates) | Local | |
|---|---|---|---|---|---|
| Cold show, apps popup | ≤ 150 ms | median 191 ms, p90 204 ms | median 197 ms | 254 ms (rc.4 branch) | misses: R1, C1; profiled in C23 (GL init on llvmpipe) |
| Cold show, processes popup | ≤ 150 ms | median 168 ms, p90 192 ms | median 177 ms | 240 ms (rc.4 branch) | misses: R1, C1 |
| Warm show (Keep ready, opt-in) | ≤ 100 ms | median 86 ms, p90 94 ms | median 106 ms | 54–65 ms | pass (C17) |
| Hidden Keep ready process | ≤ 45 MB PSS | 4.5 MB | 3.1 MB | 41.0 MB | pass (runners reclaim the idle pages) |
| Window PSS, apps popup | ≤ 60 MB | 40.6 MB | 40.4 MB | 50.5 MB | pass |
| Window PSS, processes popup | ≤ 70 MB | 41.4 MB | 41.1 MB | 51.2 MB | pass |
| Window PSS, full app + Storage | ≤ 90 MB | 42.8 MB | 42.6 MB | 52.5 MB | pass |
| Background idle (keeper) | PERF-1 8/12 MB | | | 4.6 / 6.4 MB | pass |
| History sampler (opt-in) | ≤ 8 MB | | | 2.7 / 3.1 MB PSS/RSS | pass |
| AppImage / setup / DMG size | ≤ 25 MB | 10.3 / 7.0 / 15.4 MB | 10.3 MB | | pass |

Every CI run and every Gates run reprints these in the job summary, and a failed measurement fails the step.

## Merged

- Arcade-control #11 (d901c5d), Arcade-Link #103 (208fd6b), Arcade-tools #91 (600ea7c): committed
  `.claude/settings.json` (attribution off) and a `CLAUDE.md` rule: no Claude co-author or session lines in commits,
  merges or PRs, commits under the owner's identity, explicit messages on API merges.
- Arcade-control #10: pin Link v1.3.2. Tagged `v1.0.0-rc.5`, published on the test channel (prerelease, 6 files; the
  macOS jobs waited on runner capacity and passed on re-run). Gates on rc.5 with previous = `v1.0.0-rc.3`: all green.
- Arcade-Link #102 (8285f7b), tagged `v1.3.2`: the desktop e2e's System packages step has a deadline per apt attempt,
  a 20 s request timeout and a mirror fallback. A stalled runner mirror had failed Control's rc.4 release twice in a
  row before any test ran (the `v1.0.0-rc.4` tag exists; nothing was published from it).
- Arcade-control #9 (8a32ed1): every full-app page rebuilt (CHANGELOG "rc.4"), real bugs fixed, DECISIONS C20–C23, new
  e2e checks for the Logs and Discover Escape paths (28/28 passed in CI; the Discover review step needs an install
  offer the demo profile lacks, so it logged a NOTE and did not run).

- Arcade-Link #100: Link 1.3.0 (Control's id, on-demand profile, PERF-1 row, Control in the ecosystem e2e), tagged
  `v1.3.0` (c8ccb52).
- Arcade-catalog #30: the `arcade.control` entry, icon and uninstall data folders.
- Arcade-box #81 (13857c1): Process Finder, System Information and Folder Size Analyzer hand off to Control
  (DECISIONS C15); Duplicate Finder stays in Box.
- Arcade-Link #101 (747145c), tagged `v1.3.1`: `app-checks.yml` deleted `.arcade-link` before conformance, which broke
  the setup action's post step; conformance now runs on a copy. Control pins v1.3.1.
- Arcade-tools #90 (db0fa1d): Link 1.3.0, Control in the tray (on demand), the system-updates dot.

- Arcade-control #8 (53e7190): data to the Trash instead of deleting it (C18), snapshots before updates (C19), live CI
  on real Ubuntu, Arch, Windows and macOS machines, and seven bugs those live tests found (CHANGELOG). Tagged
  `v1.0.0-rc.3`; Gates on rc.3 all green: published files, install, upgrade from rc.2 on Linux and Windows,
  conformance, Hyprland e2e, Tier 2 smoke on mutter, kwin, sway and X11; warm show now inside its budget.
- Arcade-control #7 (705155e): budgets measure reliably and fail loudly. Tagged `v1.0.0-rc.2`; Gates on rc.2: the
  upgrade from rc.1 passed on Linux and Windows (same path, settings, Activity and shortcuts kept), everything else
  green except the e2e race fixed in the open PR.
- Arcade-control #2 (cbaf769): Arcade Control 1.0. Tagged `v1.0.0-rc.1`, published on the test channel (prerelease);
  Gates on rc.1 green on all three OSes (published files, install/repair/uninstall, conformance, Hyprland e2e,
  Tier 2 smoke on mutter, kwin, sway and X11).

## Open PRs

None.

## Next

1. **Owner: give Control the update-signing key, then run Promote with `rc-tag` = `v1.0.0-rc.5`.** Promote ran and
   stopped at its own check: `ARCADE_UPDATE_SIGNING_KEY is missing; nothing is published unsigned`. The fleet's private
   key lives only in the other apps' Actions secrets (Link docs/SIGNING.md: never written to disk), so it can't be
   copied, and only an owner can set a secret. Two ways, both from SIGNING.md:
   - rotate: `arcade-link keygen --secret-to-gh qa-p1/Arcade-control`, commit the printed public key to Tools as the
     *next* key, release Tools, run Promote; later set the same key on the other apps to finish the rotation; or
   - regenerate the fleet key with `--secret-to-gh` for every app repo including `qa-p1/Arcade-control`, and commit
     the new public key to Tools as the current key (stable updates of the other apps then wait for that Tools).
   The rc.5 files are the ones Gates verified; Promote republishes those bytes, no rebuild. The owner's local
   takeover prompt walks through this.
2. The owner's desktop checks in the right-hand column of the LOCAL-PROMPTS table: any failure there becomes a 1.0.x
   fix.

## Open / blocked

- Stable 1.0.0: blocked on the signing key above (owner only).
- Windows per-app network needs an elevated ETW sampler: not in 1.0. The column shows "—".
- The right-hand column of the LOCAL-PROMPTS table needs the owner's machines.
