---
title: Features
order: 3
since: 1.0.0
---

# Features

## Apps

Control reads every place software comes from on your system and shows each app once, with every source it came
from:

- **Linux:** pacman and the AUR, Flatpak (user and system), Snap, AppImages, Arcade apps, cargo, pipx, npm, and
  launchers you added by hand.
- **Windows:** installed programs, winget, the Microsoft Store, Scoop, Chocolatey, portable apps, Arcade apps, cargo,
  pipx, npm.
- **macOS:** apps in Applications, the Mac App Store, Homebrew formulae and casks, `.pkg` installers, Arcade apps,
  cargo, pipx, npm.

The list shows apps by default; `Ctrl+H` adds command-line tools and system packages. Packages your system needs
(the kernel, the package manager, the desktop, drivers and so on) are protected: they are hidden until then, and
removing one needs its name typed.

**Details** (`Enter`): version, size with its data, when and how it was installed, whether an update is waiting,
whether it is running, starts at login, what it needs and what needs it, its data folders, its files (`Ctrl+F`),
sandbox permissions you can change (Flatpak, Snap), and recent crashes with **Copy for an issue**.

**Uninstall** (`Delete`, `Shift+Backspace` on a Mac keyboard): the review lists what goes, the space it frees and the
exact method (for example `flatpak uninstall --user`). **Also remove its data** (`D`) lists the folders and sizes;
they go to the Trash, never deleted outright. `Tab` marks several apps for one batch, with one password prompt per
kind of source. Afterwards Control checks what actually went and says so.

## Finding and installing apps

The same search box also searches the places you can install from, after what you already have. Each result shows
every source that has it, in your preferred order (**Settings → Sources**); `←` `→` picks one, `Enter` installs. AUR
packages show their whole build script before anything builds, and only the changes when they update.

On Arch, Control never refreshes the package lists without upgrading (`pacman -Sy` alone): if an install needs newer
lists, it offers to update everything first.

## Updates

![The updates page, grouped by source](images/updates.png)

Once a day a small system timer checks for updates and exits; the count shows as a badge in Control (and as a dot on
Arcade Tools' tray icon). **Update all** asks for your password once per kind of source. When the kernel or a
protected package changes, Control takes a snapshot first if your system has a snapshot tool (Snapper, Timeshift,
System Restore or Time Machine local snapshots), and Activity can roll it back.

## Processes

Running apps grouped by app, background services below. CPU, memory, network and disk per app, with graphs of the
last minutes while the window is open. **Quit** asks the app to close the normal way; if it hasn't after a few
seconds, the review offers **Force quit**. The compositor, shell, audio and other system processes can't be quit from
here. Per-app network on Linux needs a small helper with network-capture rights, set up once when you ask for it.

## Startup and services

Everything that starts when you log in (autostart entries, systemd user units, Hyprland `exec-once` lines, read only;
the Run keys, Startup folder and logon tasks on Windows; login items and launch agents on macOS), and system
services. Switch them on or off, start, stop or restart them. Switching off never deletes anything, and Activity can
undo it.

## Storage

Your drives and how full they are, then the biggest folders, a treemap strip and a list you walk with `Enter` and
`Backspace`. `Delete` opens a review that moves the selection to the Trash. Scans stay on one drive unless you ask.

## Cleanup

Package caches, orphaned packages, unused Flatpak runtimes, old Snap revisions, leftovers of apps you removed, broken
launchers and shortcuts, old snapshots and oversized logs. Each item says how big it is and exactly what goes; nothing
is cleaned without the review.

## System info and logs

Processor, graphics, memory, drives, displays, the system and kernel, uptime, temperatures where your system reports
them, battery wear and drive health. **Copy diagnostics** puts it all on the clipboard for a bug report. **Logs** shows
this boot's errors and warnings from the journal, Event Log or unified log, filterable by app, level and text.

## Activity

Every job Control ran, with its full log, result and time, kept for 90 days. **Undo** where it can (startup and
service switches, files restored from the Trash) and **Roll back** for snapshots.

## Settings

Theme, both shortcuts, the daily update check, snapshots before updates, source order, the protected list, process
history, whether Storage crosses into other drives, **Keep ready**, and **Connect with other Arcade apps**.

After you close the window, Control stays ready for a minute, so opening it again right away is nearly instant; then
it exits and uses no memory. **Keep ready** (off by default) keeps it waiting all the time, so every shortcut opens it
in well under a tenth of a second instead of starting from scratch. It costs about 40 MB of memory while it waits.
