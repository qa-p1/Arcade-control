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
| Link conformance | 24 checks, 0 failed (with Link 1.3.x's on-demand profile) | | |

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
  `v1.3.0` (c8ccb52).
- Arcade-catalog #30: the `arcade.control` entry, icon and uninstall data folders.
- Arcade-box #81 (13857c1): Process Finder, System Information and Folder Size Analyzer hand off to Control
  (DECISIONS C15); Duplicate Finder stays in Box.
- Arcade-Link #101 (747145c), tagged `v1.3.1`: `app-checks.yml` deleted `.arcade-link` before conformance, which broke
  the setup action's post step; conformance now runs on a copy. Control pins v1.3.1.
- Arcade-tools #90 (db0fa1d): Link 1.3.0, Control in the tray (on demand), the system-updates dot.

- Arcade-control #2 (cbaf769): Arcade Control 1.0. Tagged `v1.0.0-rc.1`, published on the test channel (prerelease);
  Gates on rc.1 green on all three OSes (published files, install/repair/uninstall, conformance, Hyprland e2e,
  Tier 2 smoke on mutter, kwin, sway and X11).

## Open PRs

- Arcade-control: budgets.py hardened. On rc.1 its step failed ("timed out") behind `| tee` without pipefail, in CI
  and in Gates, and still showed green. Windows are now matched by the instance's pid, process groups are reaped,
  one unmeasured start comes first, and both steps set pipefail.

## Next

1. Merge the budgets fix, tag v1.0.0-rc.2 from it, run Gates with `previous` = v1.0.0-rc.1 (upgrade path) and read
   the budgets from the published rc.2.

## Open / blocked

- Windows per-app network needs an elevated ETW sampler: not in 1.0. The column shows "—".
- Only the owner can run LOCAL-PROMPTS A–E. Promoting 1.0.0 to stable waits for them.
