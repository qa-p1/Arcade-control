# Arcade Control: the plan

**Goal:** Arcade Control 1.0.0, fully working on Linux, Windows and macOS, as specified in [SPEC.md](SPEC.md) and
shown in [design/mockup.html](design/mockup.html). Decisions and their reasons: [DECISIONS.md](DECISIONS.md).

Status: agreed with the owner on 2026-12-08. The repo `qa-p1/Arcade-control` exists with only a README; nothing is
built yet.

---

## 0. Ground rules for whoever builds this

1. **Read first:** Arcade Link's `ARCADE_APP.md`, `docs/ARCADE_APP_GUIDE.md`, `SPEC.md` and `design/STANDARD.md`; the
   `/new-arcade-app` skill; this repo's `docs/`. Arcade Find is the reference Rust/egui app (hotkeys, Hyprland runtime
   binds, layer-shell fallback, installer, tray-less paths); copy its patterns before inventing new ones.
2. **Repo continuity:** fetch and check branches before work; never overwrite newer work; branch + PR, never push to
   `main`; merge only on all-green heads; commit and push meaningful checkpoints; continue existing PRs.
3. **Never edit the user's persistent config** (shell profiles, Hyprland/Caelestia config, PATH, services) for a
   build or a test. Project-local environments only. Tests that touch services, autostart or packages run in
   containers or VMs, never on the owner's machine.
4. **Behaviour tests first** for every flow; every popup and Escape path gets a desktop test (Link `desktop-e2e.yml`).
5. **Each stage ends at its exit gate.** Nothing is "done" with a red check or an unverified platform. A stage that
   can't verify something on a real desktop writes the exact check into `docs/LOCAL-PROMPTS.md` for the owner.
6. **Pin Arcade Link by tag** (newest `v1.x.y`, currently `v1.2.0`), never by branch.
7. Every program Control starts goes through `arcade_link::process::command` (no console windows on Windows;
   `clippy.toml` from Link rejects `Command::new`).
8. Errors use the kit wording: "Couldn't <verb> <thing>. <Reason>. <What to do>." Raw output behind "Copy details".

## 1. Repository layout

```
Arcade-control/
  Cargo.toml                    workspace
  crates/
    control-core/               model, index cache, planner, job queue, activity log, protected list (no UI, no OS calls)
    control-sources/            one module per software source, behind cfg(target_os)
    control-monitor/            processes, grouping, sampling, sensors, health, network
    control-system/             startup, services, logs, permissions, snapshots
    control-storage/            folder scanner, cache, cleanup finders
    control-elevate/            allow-listed privileged operations per OS
    arcade-control/             the binary: egui UI, Link server, CLI, hotkeys, lifetime
  fixtures/                     recorded command outputs per tool and version (parsers are tested against these)
  packaging/{linux,windows,macos}/
  docs/ SPEC.md PLAN.md DECISIONS.md LOCAL-PROMPTS.md user/ design/mockup.html
```

### Core contracts (sketch; names may change, the split may not)

```rust
pub trait Source: Send + Sync {
    fn id(&self) -> SourceId;                         // "pacman", "flatpak", "winget", "cask", …
    fn available(&self) -> bool;                       // tool present; silent when not
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>>;            // installed
    fn details(&self, rec: &Record) -> Result<Details>;            // files, deps, data dirs, permissions
    fn plan_remove(&self, recs: &[Record], opts: RemoveOpts) -> Result<Plan>;   // dry run, exact effects
    fn plan_install(&self, pkg: &Available) -> Result<Plan>;
    fn updates(&self, cx: &ScanCx) -> Result<Vec<Update>>;
    fn search(&self, q: &str, cx: &ScanCx) -> Result<Vec<Available>>;
}

pub struct Plan { pub steps: Vec<Step>, pub effects: Effects, pub elevation: Elevation, pub review: Review }
pub enum Step { Run(Cmd), Elevated(AllowedOp), Trash(Vec<PathBuf>), Link(LinkCall), Verify(Check) }
```

- `Record` merging (one app, several sources) lives in `control-core`, by app id, `.desktop`/bundle id, install path
  and publisher/name, with tests for each known pairing.
- `JobQueue` runs plans off the UI thread, streams log lines, supports cancel where the tool does, and re-scans the
  touched sources afterwards (`Verify`).
- Parsers never parse human output when a machine format exists (`--json`, `-o json`, COM/WinRT, D-Bus). Where only
  text exists, parse with `LC_ALL=C` and keep a fixture per tool version.

## 2. CI and test matrix

| Layer | Linux | Windows | macOS |
|---|---|---|---|
| Unit + fixtures | ubuntu runner | windows runner | macos runner |
| Live source tests | `archlinux:latest` container (pacman, AUR via a local fake RPC, Flatpak user installs, pipx, npm, cargo); Ubuntu runner for Snap | windows runner (Chocolatey and Scoop present or installed; winget where the runner has it, else the COM layer against fixtures) | macos runner (Homebrew formula and cask installs/removals of tiny packages) |
| Desktop e2e (popups, keys, Escape, grow) | Link's headless Hyprland harness (Tier 1) + sway/X11 (Tier 2) | Link's Windows smoke (installed app, window opens and closes) | Link's macOS smoke |
| Conformance | `arcade-link conformance . --binary dist/…` on every PR | same on the installer output | same on the `.app` |
| Budgets | `tools/fleet/fleet_budget.py` on the AppImage | startup + memory on the runner | startup + memory on the runner |

PR checks under 8 minutes with warm caches (fleet target); live source tests run on `main` and nightly.

## 3. Stages

Each stage: scope → deliverables → exit gate. Linux-first inside every stage is fine, but **a stage is only done when
its features work on all three OSes**, except where a stage says otherwise.

### Stage 0: groundwork (cross-repo)

- Bring Link's `template/` (or `qa-p1/Arcade-template`) into this repo; rename `arcade.template` →
  `arcade.control`, `dev.arcade.Template` → `dev.arcade.Control`, `arcade-template` → `arcade-control`; move to the
  workspace layout of §1; pin Link `v1.2.0`.
- **Link PR:** an **on-demand app profile** in `ARCADE_APP.md` (no tray and no resident instance required: UI-3,
  RT-5's after-hide trim and PERF-1's idle row read "exits when hidden"; RT-1 still applies while running) and the
  matching conformance checks; `arcade.control` in `ids`; Control's peer descriptions; PERF-1 row (idle 0 / 0,
  window-open caps from SPEC §9); the accent in `design/tokens.json` through `generate.py`.
- **Catalog PR (draft until 1.0):** the `arcade.control` entry, pairs sentences, icon, data folders in
  `docs/uninstalling.md`.
- Workflows `ci.yml`, `release.yml`, `promote.yml`, `nightly.yml` calling Link's reusable workflows; packaging for
  all three OSes copied from Find (AppImage; per-user NSIS/Inno installer with the shared `arcade\bin` shim; universal
  DMG).
- **Exit gate:** empty app builds, installs and passes conformance on all three OSes; Link and catalog PRs merged or
  approved.

### Stage 1: the shell

- Window: popup (880×540, centred on the focused monitor) and full (1180×740) as one egui window that grows and
  shrinks in place; kit visuals; light/dark/system.
  - Hyprland: runtime window rules (float, centre, size, no animation on show) via `hyprctl eval`; the window is a
    normal toplevel so the full app tiles/floats like any window. Other Wayland: xdg toplevel, centred where the
    compositor allows. X11/Windows/macOS: borderless popup → decorated window on grow (native decorations per
    STANDARD §6).
- CLI: `--toggle apps|processes`, `--show apps|processes [--query Q]`, `--check-updates`, `--elevated <plan>` (Windows),
  plus the standard set (`--status`, `--version`, `--help`, `--arcade-manifest`, `--settings`, `--quit`,
  `--install`, `--uninstall [--remove-data]`, `--repair`, `--integration-status`).
- Single instance and hand-off (RT-1); crash reports (RT-4); reaped children (RT-3); unpacked AppImage start (RT-7).
- Hotkeys: Hyprland runtime binds (Find's `hotkey.rs` pattern, Lua and legacy); X11/Windows/macOS through
  `global-hotkey`; other Wayland: documented manual bind. Conflict check and the Caelestia note (Settings).
- Lifetime: exit when hidden and idle; jobs keep the process alive; job strip, live log (`Ctrl+L`), notifications
  on completion while hidden.
- `control-elevate` for all three OSes with the allow-list and its tests (SPEC §6).
- Activity log, settings file, index cache with schema versions and migrations.
- **Measure show latency** (R1) on the owner's Linux PC and on CI runners.
- **Exit gate:** both popups open/close/grow by shortcut on all three OSes; Escape paths pass desktop e2e; elevation
  round-trips a harmless allow-listed op on each OS; show latency recorded in `docs/STATUS.md`.

### Stage 2: apps (scan, details, uninstall)

- All sources of SPEC §4.1 with `scan`, `details`, `plan_remove`; record merging; icons (freedesktop icon themes,
  `DisplayIcon`/`SHGetFileInfo`, `NSWorkspace.iconForFile`).
- Apps popup: list, search, details pane, review, data toggle, batch, protected list and typed confirmation, Arcade
  hand-off to Tools, own-uninstaller detection, post-removal verification, errors.
- Leftover data finder per OS (shared with Cleanup).
- **Exit gate:** on each OS, every source lists real installs (live tests) and removes a real test package through
  the UI; Linux is checked on the owner's PC with `LOCAL-PROMPTS.md` prompt A (replaces the TUI).

### Stage 3: apps (search, install, updates)

- `search`, `plan_install`, `updates` for every source; Available section and source picker; Discover page
  (AppStream / winget / brew categories); Updates page; update-check timer per OS and the Tools dot (`control.updates`
  action + Tools PR); snapshots before updates (snap-pac aware); AUR review and builds.
- **Exit gate:** install, update and remove a test app from each source family on each OS; AUR review shows a real
  PKGBUILD and diff; `checkupdates` path proven (no partial upgrade possible); snapshot taken and listed on the owner's
  PC (prompt B).

### Stage 4: processes

- Sampling (sysinfo for the portable part, platform code for grouping, GPU, network); grouping rules of SPEC §4.3 with
  a fixture of real process trees per OS (Electron apps, Flatpak, AppImage, Steam, Store apps, macOS helpers);
  processes popup and full page with graphs; quit and force quit; protected processes; orphan detection.
- Optional history sampler (off by default) per OS; per-app network helper setup per OS.
- Box hand-off: `control.process-list` headless action.
- **Exit gate:** grouping correct for the fixture set on each OS; quit/force quit proven on a test app; memory within
  budget with the processes view open for 10 minutes; the owner's T3 Code orphan case shows (prompt C).

### Stage 5: startup and services

- Every startup location and service manager in SPEC §4.4; toggles, start/stop/restart; read-only Hyprland entries;
  Arcade apps through Link; locked desktop-critical services; Undo in Activity.
- **Exit gate:** in a VM/container per OS, toggling an entry survives a re-login/reboot and Undo restores it; system
  service changes prompt exactly once; nothing in the user's own config files changes (asserted by file hashes).

### Stage 6: storage and cleanup

- Scanner (parallel, one filesystem, hard links once, cache), drives, treemap, list, Trash review; `control.storage`
  for Box. Cleanup finders of SPEC §4.6 with reviews.
- **Exit gate:** scan of a 1 M-file fixture tree within budget on each OS; cleanup of each finder proven in a
  container/VM; results match `du`/Explorer/Finder within 1 %.

### Stage 7: system info, logs, permissions

- Hardware/OS summary, sensors, battery and drive health, Copy diagnostics, `control.sysinfo` (same JSON shape as
  Box's tool); logs page and per-app problems; permissions per SPEC §4.8.
- **Exit gate:** every field present or labelled "Not available on this PC" on each OS (never blank or wrong);
  Flatpak override round-trip with Reset; a crashed test app's report appears in its details.

### Stage 8: fleet integration

- **Box PR:** the three tools become hand-offs to Control (search entries open Control; Flows call
  `control.sysinfo`, `control.process-list`; folder sizes open Storage); without Control installed they show "Install
  Arcade Control" (Tools request). Migration note in Box's CHANGELOG.
- **Tools PR:** catalog entry live, the updates dot, shortcut sheet, install/update/uninstall of Control itself.
- Wheel/Find/browser get Control's actions automatically through cards and offers (no code in them).
- **Exit gate:** ecosystem e2e (`tools/e2e.py`) with Control in the fleet passes; N-1 peers work (LINK-3).

### Stage 9: 1.0.0

- Full desktop suites per OS, budgets, conformance, upgrade from every rc, user guide (`docs/user/`) with screenshots,
  shortcut sheet, THIRD_PARTY_NOTICES, SECURITY.md.
- rc → hidden test channel → owner's real-desktop runs (prompts A–E, including Windows and macOS PCs) → promote byte
  for byte. Catalog entry published.
- **Exit gate:** all MUSTs green; owner's prompts passed on all three OSes.

## 4. Risks

| # | Risk | What we do |
|---|---|---|
| R1 | Cold start of an on-demand egui app (plus AppImage mount) may exceed 100 ms | Measure in Stage 1. If cold show > 150 ms on the owner's PC: point the shortcut at the unpacked copy directly; if still slow, the owner chooses between a "Keep ready" resident mode (its own PERF budget) and accepting the latency. Not decided silently. |
| R2 | Process → app grouping is wrong for Electron helpers, Flatpak's bwrap, AppImage mounts, Steam games | Fixture set of real trees per OS; grouping rules ordered from most to least certain; an "Ungrouped" bucket instead of guessing |
| R3 | Windows uninstallers that insist on their own UI | Prefer `QuietUninstallString` and MSI `/qb`; otherwise run the vendor UI and show "Finish in the uninstaller window"; verify afterwards |
| R4 | macOS `.pkg` receipts don't list everything | Review shows every path from `pkgutil --files`; vendor uninstaller first; what remains is listed, never guessed |
| R5 | AUR helpers differ by version (flags, prompts) | Detect version; fixture-tested flag sets for paru and yay; `makepkg` fallback |
| R6 | Arch partial upgrades | Never `-Sy` without `-u`; `checkupdates` for checks; install from a stale db offers a full upgrade first |
| R7 | Elevated execution being abused | Only system-owned binaries run elevated; allow-list validated in the elevated process; plans are data, not shell typed by the user; tests for refused ops |
| R8 | Windows CPU temperature needs a kernel driver | No third-party drivers (WinRing0 is blocked as vulnerable); label "Not available on this PC" |
| R9 | Hyprland Lua configs make `exec-once` detection fragile | Parse known forms read-only; unknown forms show "Set in your Hyprland config" without details |
| R10 | Scope is large | Stages ship usable increments (Stage 2 alone replaces the TUI); each stage is releasable as a pre-1.0 rc on the test channel |

## 5. The owner's machines (`docs/LOCAL-PROMPTS.md`, written as stages need them)

- **A (Linux, Stage 2):** remove a real AUR app, a Flatpak with data, an AppImage, and AB Download Manager through
  its own uninstaller; Super+U conflict with Caelestia resolved by the owner.
- **B (Linux, Stage 3):** update with a kernel in the set; snapshot shows in Snapper; install Obsidian from Flathub and
  from the AUR (PKGBUILD review).
- **C (Linux, Stage 4–7):** Super+Shift+U with T3 Code's orphan; startup toggles; Storage on `/` and `/mnt/Data`;
  sensors and SMART on both drives.
- **D (Windows PC, Stage 9):** the full suite on Windows 11 (Discord per-user installer, a winget app, a Store app,
  Steam, 3uTools); ask before installing anything.
- **E (Mac, Stage 9):** the full suite on macOS (cask, App Store app, dragged-in app, `.pkg` with vendor uninstaller).

## 6. The prompt (for one Claude Code cloud session with `Arcade-control`, `Arcade-Link`, `Arcade-catalog`, `Arcade-box`, `Arcade-tools` and `Arcade-Find` attached)

> You are building Arcade Control from `qa-p1/Arcade-control/docs/PLAN.md`. Read `docs/SPEC.md`, `docs/DECISIONS.md`,
> `docs/design/mockup.html`, and Arcade Link's `ARCADE_APP.md`, `docs/ARCADE_APP_GUIDE.md`, `SPEC.md` and
> `design/STANDARD.md` first. Work the stages in order and stop at each exit gate until it is green. Follow PLAN §0
> exactly: branch + PR, never push to `main`, merge only on all-green heads, never touch the owner's persistent config,
> tests first, Link pinned by tag. Keep `docs/STATUS.md` current (stage, what's done, what's next, measured budgets)
> and write `docs/LOCAL-PROMPTS.md` entries when a check needs the owner's computer. Don't decide anything the plan
> leaves to the owner (R1 and anything new): stop and ask. Commits as `Claude <noreply@anthropic.com>`, no footers.
