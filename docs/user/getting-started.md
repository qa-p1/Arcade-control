---
title: Getting started
order: 2
since: 1.0.0
---

# Getting started

## Install

| System | Download | Then |
|---|---|---|
| Linux | `Arcade-Control-x86_64.AppImage` | Run `./Arcade-Control-x86_64.AppImage --install` once. It copies itself to `~/Applications/Arcade`, adds a launcher and the `arcade-control` command, and sets up the daily update check. |
| Windows | `Arcade-Control-<version>-x64-setup.exe` | Run it. It installs for your account only (no administrator rights), with Start-menu entries whose shortcuts open the popups. |
| macOS | `Arcade-Control-<version>-universal.dmg` | Open it and run Arcade Control from the disk image; it copies itself to Applications. The app isn't signed yet, so macOS asks once whether to open it. |

If you have Arcade Tools, it installs, updates and removes Control like every other Arcade app.

## The two shortcuts

| | Linux | Windows | macOS |
|---|---|---|---|
| Apps popup | `Super+U` | `Ctrl+Alt+U` | `⌃⌥U` |
| Processes popup | `Super+Shift+U` | `Ctrl+Alt+P` | `⌃⌥P` |

Windows keeps `Win+U` for Accessibility and `Ctrl+Shift+Esc` for Task Manager, and `⌘U` means underline on a Mac, so
those systems get different defaults. Change either key in **Settings → Shortcuts**. On Hyprland Control binds the keys
while it is set up, without touching your config; on other Linux desktops it either holds them itself (X11) or shows
the command to bind in your desktop's keyboard settings.

## One window, three shapes

![The apps popup](images/apps-popup.png)

- **Apps popup** (880×540): type to search what you have and what you can get. The right pane shows the selected app.
- **Processes popup**: what is running, grouped by app, with live graphs.
- **Full app** (`Ctrl+Enter` from either popup, or open Arcade Control from your launcher): the same window grows,
  keeping your search and selection, and gets a sidebar with every section. `Ctrl+1`…`Ctrl+9` jump straight to one.

`Esc` always goes one step back: a review back to the details, the details back to the list, then it clears the
search, clears your marks, shrinks the full app back to the popup, and finally closes the window. Nothing closes on
its own, and nothing opens a second window.

## Nothing happens without a review

Uninstalls, installs, updates, quitting apps, switching startup items, moving files to the Trash and cleaning up all
show what exactly will happen first, in the right pane. Enter confirms; `Esc` backs out.

![The uninstall review for Discord](images/uninstall-review.png)
