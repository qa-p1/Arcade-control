# Status

Read this first after a restart. Updated after every merged PR.

## Where 1.0 is

| Area | Linux | Windows | macOS |
|---|---|---|---|
| Apps: scan, merge, details, uninstall review, leftovers to the Trash | done (fixtures, live pacman/pipx/npm/snap) | done (fixtures, live Chocolatey) | done (fixtures, live Homebrew) |
| Apps: search, install, updates, snapshots | done | done | done |
| Processes popup and page | done | done (network: "—", see Open) | done |
| Startup, services | done | done | done |
| Storage and cleanup | done | done | done |
| System, logs | done | done | done |
| Shortcuts | Hyprland runtime binds and keeper; X11 keeper; other Wayland desktops: manual binding shown | Start-menu hotkeys | keeper (Carbon) |
| Packaging | AppImage, verified install/repair/uninstall/upgrade | Inno per-user, verified install/uninstall/upgrade | universal DMG, verified install |
| Desktop e2e (Link Tier 1, headless Hyprland) | tests/desktop/control_desktop.py | n/a | n/a |
| Link conformance | 24 checks, 0 failed (with Link 1.3.0's on-demand profile) | | |

Owner's machines (docs/LOCAL-PROMPTS.md A–E): not run yet. 1.0.0 stays on the test channel until they pass.

## Budgets (CI-like: Xvfb + llvmpipe, 4 cores, demo profile; `scripts/budgets.py`)

| Budget | Target | Measured | |
|---|---|---|---|
| Cold show, apps popup | ≤ 150 ms | median 214–261 ms | misses: R1, see DECISIONS C1 |
| Cold show, processes popup | ≤ 150 ms | median ~219–260 ms | misses: R1 |
| Warm show (Keep ready, opt-in) | ≤ 100 ms | median 61–68 ms, p90 ~70 ms | pass |
| Hidden Keep ready process | ≤ 45 MB PSS | ~42 MB | pass |
| Window PSS, apps popup | ≤ 60 MB | 51.7 MB | pass |
| Window PSS, processes popup | ≤ 70 MB | 52.8 MB | pass |
| Window PSS, full app + Storage | ≤ 90 MB | 53.7 MB | pass |
| Background idle (keeper) | PERF-1 8/12 MB | 4.6 / 6.4 MB | pass |
| History sampler (opt-in) | ≤ 8 MB | 2.7 / 3.1 MB PSS/RSS | pass |
| AppImage size | ≤ 25 MB | 10.3 MB | pass |

Every CI run reprints these in the package job's summary. Gates reprints them for the published rc.

## Merged

- Arcade-Link #100: Link 1.3.0 (Control's id, on-demand profile, PERF-1 row, Control in the ecosystem e2e), tagged
  `v1.3.0` (c8ccb52). Control pins it.
- Arcade-catalog #30: the `arcade.control` entry, icon and uninstall data folders.
- Arcade-box #81 (13857c1): Process Finder, System Information and Folder Size Analyzer hand off to Control
  (DECISIONS C15); Duplicate Finder stays in Box.
- Arcade-tools #90 (db0fa1d): Link 1.3.0, Control in the tray (on demand), the system-updates dot.

## Open PRs

- Arcade-control #2: Arcade Control 1.0
- Arcade-Link #101: `app-checks.yml` ran conformance after deleting `.arcade-link`, which broke the setup action's
  post step (Control's conformance: 24 checks, 0 failed, job red). Fix released as 1.3.1; Control then pins v1.3.1.

## Next

1. Merge Link #101, tag v1.3.1, move Control to it, get #2 green and merge it.
2. Tag v1.0.0-rc.1 and run Gates. Then rc.2, with Gates `previous` set to rc.1 for the upgrade path.

## Open / blocked

- Windows per-app network needs an elevated ETW sampler: not in 1.0. The column shows "—".
- Only the owner can run LOCAL-PROMPTS A–E. Promoting 1.0.0 to stable waits for them.
