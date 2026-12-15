---
title: Works with other Arcade apps
order: 4
since: 1.0.0
---

# Works with other Arcade apps

Control talks to the other Arcade apps through Arcade Link, on your computer only. Turn it off in **Settings →
Connected apps → Connect with other Arcade apps**; Control then works on its own.

| App | What Control adds or receives |
|---|---|
| Arcade Tools | Installs, updates and removes Control, edits its two shortcuts, shows Control's update count as a dot on its tray icon, and lists Control in its tray menu (see below). Control removes other Arcade apps through Tools when Tools is installed, otherwise through the app's own uninstaller. |
| Arcade Box | Process Finder opens the Processes popup, System Information gets its data from Control, and Folder Size Analyzer opens Storage at the folder. Duplicate Finder stays in Box. Box Flows can start when Control installs, removes or updates an app. |
| Every Arcade app | Can open the uninstall review for an app (nothing is removed without the review), ask for the process list or system information as data, and ask for the update count. |

## In the Arcade tray menu

When Arcade Tools hosts the Arcade tray icon, Control has the same submenu as every other Arcade app:

| Item | What it does |
|---|---|
| **Open Arcade Control** | Opens the apps popup (or brings the window forward). |
| **Settings** | Opens Control on its Settings page. |
| **Running apps**, **Updates**, **Storage** | Open Control on that page. |
| **Restart Arcade Control** | Closes Control, lets a running job finish, and starts it again. |
| **Quit Arcade Control** | Closes Control and stops it waiting in the background. |

On Windows and Linux Control stays in the tray after you close its window, so the submenu is always complete. On
macOS it runs on demand: when it isn't running the submenu shows **Open Arcade Control** only, like Tools shows it
for any app it can start. The same commands work from a
terminal: `arcade-control --settings`, `--restart` and `--quit`.
