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
Gates. The 1.0.0 column is rc.5, the rc being promoted; the local column is a cloud container on the same software
renderer. rc.5's Gates runner was slower across every timing (cold and warm both ~35% above rc.3 on unchanged
startup code), so its warm show missed 100 ms there; memory and sizes are unchanged.

| Budget | Target | 1.0.0 = rc.5 (Gates) | rc.3 (Gates) | Local | |
|---|---|---|---|---|---|
| Cold show, apps popup | ≤ 150 ms | median 264 ms, p90 271 ms | median 191 ms, p90 204 ms | 254 ms (rc.4 branch) | misses: R1, C1; profiled in C23 (GL init on llvmpipe) |
| Cold show, processes popup | ≤ 150 ms | median 246 ms, p90 281 ms | median 168 ms, p90 192 ms | 240 ms (rc.4 branch) | misses: R1, C1 |
| Warm show (Keep ready, opt-in) | ≤ 100 ms | median 116 ms, p90 126 ms | median 86 ms, p90 94 ms | 54–65 ms | rc.3 pass (C17); rc.5 miss on a slower runner, real-GPU check in LOCAL-PROMPTS C5 |
| Hidden Keep ready process | ≤ 45 MB PSS | 5.0 MB | 4.5 MB | 41.0 MB | pass (runners reclaim the idle pages) |
| Window PSS, apps popup | ≤ 60 MB | 41.1 MB | 40.6 MB | 50.5 MB | pass |
| Window PSS, processes popup | ≤ 70 MB | 42.0 MB | 41.4 MB | 51.2 MB | pass |
| Window PSS, full app + Storage | ≤ 90 MB | 44.0 MB | 42.8 MB | 52.5 MB | pass |
| Background idle (keeper) | PERF-1 8/12 MB | | | 4.6 / 6.4 MB | pass |
| History sampler (opt-in) | ≤ 8 MB | | | 2.7 / 3.1 MB PSS/RSS | pass |
| AppImage / setup / DMG size | ≤ 25 MB | 10.0 / 6.8 / 15.1 MB | 10.3 / 7.0 / 15.4 MB | | pass |

Every CI run and every Gates run reprints these in the job summary, and a failed measurement fails the step.

## Owner's machines

Arch, Hyprland, Caelestia (2026-12-09):

| Check | Result |
|---|---|
| Tools 1.2.0 (self-updated from 1.1.7) lists Control 1.0.0 as installable, signature verified with the next key | pass |
| Install Control 1.0.0 through Tools | **fail**: Tools runs `--install --silent --channel stable --no-launch`; 1.0.0 refused `--channel` ("unknown arguments", exit 2). Fix: 1.0.1 (this branch). Gates never ran Tools' exact arguments, and Link's conformance runs only `--install --silent --no-launch`. |
| LOCAL-PROMPTS A, B, C | not run yet: they need Control installed through Tools (1.0.1) |

## Released

- **Arcade Control 1.0.0** (2026-12-09): Promote republished the `v1.0.0-rc.5` bytes as stable `v1.0.0`
  (run 48143777732). Not a prerelease; manifest.json and manifest.json.sig present; `minisign -Vm` verifies it with
  the next key 77572AEF081320ED (trusted comment `app=arcade.control version=1.0.0 tag=v1.0.0 channel=stable`) and
  refuses it with the current key; SHA256SUMS checks; AppImage, setup and DMG byte-identical to rc.5.
- **Arcade Tools 1.2.0** (2026-12-09): `v1.2.0-rc.1` → Release (the macOS CI jobs missed runners once, re-run once,
  then green) → Gates with previous = `v1.1.7`, 11/11 green (published files, Linux conformance, package, upgrade,
  maintenance, tray, N-1, self-update, budgets, delta and signature, Windows and macOS smokes, Hyprland e2e, Tier 2
  on mutter, kwin, sway and X11) → Promote. Signed with the current key 960D066D55F93A94 (minisign verified).

## Merged

- **Arcade Control 1.0.1 is the stable release** (2026-12-09), promoted from `v1.0.1-rc.5` (Promote run 48259090144):
  universal DMG, Windows installer, AppImage, signed `manifest.json`. macOS runners were back, so 1.0.1 includes the
  DMG after all. Gates on rc.5, previous = `v1.0.0` (run 48257859672): all 10 jobs green (Hyprland e2e on the one
  allowed re-run: the launcher check failed once and passed on the re-run, as it did on 1.0.0's Gates and #19's CI).
- Arcade-control #19 (a6a0a31): Gates take the last stable release as the upgrade source (an rc must be a
  test-channel prerelease, a stable release must be on the stable channel); `scripts/xvfb-up.sh` waits until Xvfb
  accepts clients instead of a fixed 2 s sleep, which had raced on a slow runner.
- Arcade-control #18 (7ab0501): serde 1.0.229 was yanked (cargo deny stopped `v1.0.1-rc.3`); lockfile to 1.0.230,
  notices regenerated, CHANGELOG and DECISIONS 34 say 1.0.1 ships with macOS. `v1.0.1-rc.4` published, but its Gates
  stopped at "v1.0.0 is not a prerelease" (fixed in #19); `v1.0.1-rc.2` (macOS off) was cancelled once runners
  were back.
- Arcade-control #16 (66009d6): a `macos` switch on tag → Release → CI and Gates (default on), for when GitHub has
  no macOS runners. Not needed for 1.0.1.
- Arcade-control #11, Arcade-Link #103, Arcade-tools #91: committed `.claude/settings.json` (attribution off) and a
  `CLAUDE.md` rule: no Claude co-author or session lines; commits under the owner's identity.

- Arcade-control #15 (38a96fb): 1.0.1, `--install` takes Link's whole install contract (`--channel`,
  `--keep-download`); the package checks install with Tools' exact arguments. All 15 checks green (the macOS jobs
  missed runners once and got them on the re-run). Folded in #14's STATUS (closed).

- Arcade-tools #92 (79aae97, squash): the next update-signing key 77572AEF081320ED beside the current one, and
  version 1.2.0. Green on every check except macOS, which never got a runner (GitHub capacity); the owner said to
  stop waiting on macOS capacity. Tagged `v1.2.0-rc.1` for Tools' Release → Gates → Promote.
- Arcade-control #12 (ac49d49): DECISIONS C24 and this STATUS for rc.5. All 15 checks green.

- Arcade-control #10 (c4bd6be): pin Link v1.3.2. Tagged `v1.0.0-rc.5`; Release published it on the test channel
  (prerelease, all three packages). Gates on rc.5 with previous = rc.3 (run 48120514580): all 10 jobs green
  (published files, Windows installer, Linux AppImage, macOS DMG, conformance, Hyprland e2e, Tier 2 smoke on
  sway, kwin, mutter and X11). main's push CI had one macOS live job cancelled for runner capacity ("not acquired
  by Runner"); the owner said to stop waiting on macOS capacity.
- Signing key (owner's machine, 2026-12-08): `arcade-link keygen --secret-to-gh qa-p1/Arcade-control` (Link v1.3.2)
  set Control's `ARCADE_UPDATE_SIGNING_KEY`; public key `77572AEF081320ED`, DECISIONS C24.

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

- Arcade-control (this branch): failure screenshots in the desktop e2e get artifact-safe names (a colon in
  "Escape: full app → apps popup" made the upload fail), and this STATUS.

## Next

1. Install Control 1.0.1 through Tools 1.2.0 on the owner's machines, then LOCAL-PROMPTS A, B and C on the Arch
   desktop, D on Windows and E on a Mac: any failure becomes a 1.0.x fix.
2. Link: make conformance install with `--channel stable` too, so every app is checked against Tools' exact
   arguments (Link SPEC's `--install [--silent] [--no-launch] [--channel C]`).
3. Finish the rotation: set the new key on the other apps' repos at their next rotation; drop 960D066D55F93A94 from
   Tools one release after that.
4. Dependabot PRs (#3–#6, #17) are untouched; #3 would downgrade arcade-link to v1.2.0 and should be closed.

## Open / blocked

- Windows per-app network needs an elevated ETW sampler: not in 1.0. The column shows "—".
- The right-hand column of the LOCAL-PROMPTS table needs the owner's machines.
