# Troubleshooting

**The shortcut does nothing.** Open Control from your launcher, go to **Settings → Shortcuts** and check the key
isn't marked as used by your desktop. On GNOME, KDE and other Wayland desktops apart from Hyprland, bind the command
Control shows there (`arcade-control --toggle apps`) in your desktop's keyboard settings. On Windows the shortcut
belongs to the Start-menu entry **Arcade Control Apps**; run the installer again (it repairs it) if you moved it.

**An app is missing.** Its source may not be on the list for your system (see [Features](features.md)), or it is a
command-line tool or system package: press `Ctrl+H`. A source that isn't installed is skipped without a message.

**An uninstall or update asks for a password.** System-wide packages need administrator rights. Control asks your
system to run only the package manager or a short script made of allowed commands, and never sees your password.

**"Couldn't…" messages** say what failed and what to try. The job's full log is in **Activity** (`Ctrl+L` while it
runs); **Copy details** copies it for a bug report.

**Opening takes a moment.** The first open after login starts Control from scratch. **Settings → Keep ready** makes
every later open nearly instant, for about 40 MB of memory.

**Reset everything.** `arcade-control --uninstall --remove-data` removes Control and moves its settings, caches and
activity to the Trash.

**Command-line output in Windows PowerShell.** Control is a Windows GUI application, so PowerShell does not wait for
commands like `arcade-control --version` or `--status` unless you pipe them (for example, `arcade-control --version | Out-String`).
