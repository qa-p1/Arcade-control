---
title: FAQ
order: 5
since: 1.0.0
---

# FAQ

**Does Control run in the background?** No. It starts on its shortcut and exits a minute after you close the window
(so reopening it right away is instant), unless a job is still running or you turned on Keep ready. The daily update check is a system timer that runs for a moment
and exits.

**Does it send anything anywhere?** No telemetry. It contacts only the package sources and registries it searches
and checks for updates.

**Can it break my system?** Every change is reviewed first, files go to the Trash, packages your system needs are
protected, and on Arch it never does a partial upgrade. Snapshots before kernel and core updates give you a way back
where your system supports them.

**Does it edit my config files?** No. Hyprland binds and window rules are applied at run time and re-applied when you
reload your config; your shell profile, desktop and compositor configuration are never written.

**Why doesn't Control have its own tray icon?** It runs on demand, so it keeps no icon of its own (Keep ready only
keeps it waiting in memory, out of sight). When
Arcade Tools hosts the Arcade tray icon, Control has the standard submenu there (Open, Settings, Restart, Quit). See
[Works with other Arcade apps](with-other-apps.md).

**Can I use Control without Arcade Tools?** Yes. Control installs, updates its shortcuts and checks for updates on its
own; Tools only adds its tray menu, its shortcut editor and one place to update every Arcade app.
