# FAQ

**Does Control run in the background?** No. It starts on its shortcut and exits when you close the window, unless a
job is still running or you turned on Keep ready. The daily update check is a system timer that runs for a moment
and exits.

**Does it send anything anywhere?** No telemetry. It contacts only the package sources and registries it searches
and checks for updates.

**Can it break my system?** Every change is reviewed first, files go to the Trash, packages your system needs are
protected, and on Arch it never does a partial upgrade. Snapshots before kernel and core updates give you a way back
where your system supports them.

**Does it edit my config files?** No. Hyprland binds and window rules are applied at run time and re-applied when you
reload your config; your shell profile, desktop and compositor configuration are never written.
