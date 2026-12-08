# Local prompts: checks on the owner's machines

Some checks can't run in CI because they need a real desktop, real apps and real hardware. Each prompt below is
self-contained: paste it into Claude Code running on that machine, in a checkout of `qa-p1/Arcade-control`. Every
prompt installs only the release candidate it names, and asks before it installs or removes anything else. The
results go into `docs/STATUS.md` under "Owner's machines". 1.0.0 is promoted to stable only after A–E pass.

Throughout, **RC** means the newest `v1.0.0-rc.N` prerelease on
<https://github.com/qa-p1/Arcade-control/releases>. It is on the hidden test channel, so Arcade Tools won't offer
it.

---

## A. Linux: removing real apps (Stage 2)

```text
You are checking Arcade Control on my Arch/Hyprland (Caelestia) PC. Rules:
- Never edit my shell profiles, Hyprland/Caelestia config, PATH or services.
- Ask me before installing or removing anything, and show me the exact command first.

1. Install the RC:
   - Download Arcade-Control-x86_64.AppImage from the newest v1.0.0-rc.N release of qa-p1/Arcade-control.
   - Check it against SHA256SUMS.txt.
   - Run it with --install.
   - Confirm ~/Applications/Arcade/Arcade-Control.AppImage, the launcher and the `arcade-control` command exist.
2. Press Super+U. If it clashes with a Caelestia binding:
   - tell me which binding it clashes with and what Control's Settings → Shortcuts shows;
   - let me choose: keep Super+U, or pick another shortcut in Control.
   - Record what I chose.
3. With my OK each time, use Control's Uninstall review (Delete on the row, then Enter) to remove:
   a) one AUR app I name;
   b) a Flatpak that has data in ~/.var/app (tick "also remove data"; it must go to the Trash);
   c) an AppImage app I name;
   d) AB Download Manager, through its own uninstaller (Control should offer "Run its uninstaller").
   For each, report:
   - the review's commands, exactly as shown;
   - how many password prompts appeared (it must be one);
   - whether the app is gone from Control's list and from the system;
   - where its data went (it must be the Trash, never deleted);
   - what the Activity page shows, and whether Undo works for the pacman/AUR one.
4. Run `arcade-control --status`. Then write a short PASS/FAIL table for A and add it to docs/STATUS.md under
   "Owner's machines".
```

## B. Linux: updates, snapshots, installs (Stage 3)

```text
Same rules as A (no config edits; ask before installing or removing anything).

1. Wait until an update set includes a kernel (or tell me none is pending, and stop). Open Super+U → Updates:
   - Is "Snapshot before updating" ticked, and does the red kernel warning show?
   - With my OK, run the update.
   - Check that a pre/post pair shows in `snapper list` (or Timeshift) with Control's description.
   - Check that pacman ran `-Syu`, never `-Sy` alone.
2. Install Obsidian twice, with my OK, each time from the search in Super+U:
   - from Flathub, then remove it;
   - from the AUR: Control must show the PKGBUILD review first. Report what it showed.
   Report the commands, the prompts and the final state.
3. Add a PASS/FAIL table for B to docs/STATUS.md.
```

## C. Linux: processes, startup, storage, sensors (Stages 4–7)

```text
Same rules as A.

1. Start T3 Code, then close its window so its helper is orphaned (or tell me how you reproduced an orphan).
   Press Super+Shift+U:
   - Is the orphan grouped under T3 Code and marked?
   - Does Delete end it after the confirmation?
   - Is nothing outside its tree touched?
2. Startup page:
   - Toggle one autostart entry off and back on, and one systemd user unit off and back on.
   - Confirm each change took effect (`systemctl --user is-enabled`, ~/.config/autostart).
   - Confirm Hyprland exec-once lines show as read-only.
3. Storage:
   - Scan / and /mnt/Data. Report the time each took and the five largest folders.
   - Report which cleanup suggestions appear, with their sizes.
   - With my OK, run one cleanup and confirm that what it removed went to the Trash (or through paccache).
4. System page: are CPU/GPU temperatures and fan speeds shown? Is SMART shown for both drives? If SMART needs
   smartctl and it isn't installed, report the message Control shows instead.
5. Run the budget script on this real GPU desktop, and record the numbers next to the CI numbers in docs/STATUS.md:
   python3 scripts/budgets.py ~/Applications/Arcade/Arcade-Control.AppImage
   This needs X11 or XWayland and xdotool. If it can't run, time Super+U by hand.
   Note risk R1: if cold show is over 150 ms here, try Settings → "Keep ready", measure again and report both.
6. Add a PASS/FAIL table for C to docs/STATUS.md.
```

## D. Windows PC: the full suite (Stage 9)

```text
You are checking Arcade Control on my Windows 11 PC. Ask me before installing or removing anything, and show me the
exact command first. Don't change system settings or services beyond what a step names.

1. From the newest v1.0.0-rc.N release of qa-p1/Arcade-control:
   - Download Arcade-Control-<version>-setup.exe and check it against SHA256SUMS.txt.
   - Install it (per user; no UAC prompt is expected).
   - Confirm the Start menu folder holds "Arcade Control Apps" and "Arcade Control Processes", with Ctrl+Alt+U and
     Ctrl+Alt+P.
2. Ctrl+Alt+U:
   - Does the list show my winget, Store, Steam and registry apps, each once, with the right source chips?
   - Does it open in under a second?
3. With my OK, uninstall each of these through the review and report what is shown in each case:
   a) Discord (per-user installer);
   b) one winget app I name;
   c) one Store app I name;
   d) one Steam game I name (Control should hand it to Steam);
   e) 3uTools.
   For each, report:
   - how many UAC prompts appeared (at most one per job);
   - the leftovers offered, and that they went to the Recycle Bin.
4. Ctrl+Alt+P:
   - End a hung or test process.
   - Check that explorer.exe and the shell are locked.
5. Startup page: toggle one Run-key entry and one Startup-folder entry off and on again.
6. Storage: scan C:. System page: check that the CPU, GPU, disks and Windows version look right.
7. Uninstall Control from Settings → Apps. Check:
   - nothing is left in %LOCALAPPDATA%\Programs\Arcade Control;
   - the scheduled task "Arcade Control updates" is gone;
   - %APPDATA%\Arcade\Control is kept.
8. Write a PASS/FAIL table for D and add it to docs/STATUS.md.
```

## E. Mac: the full suite (Stage 9)

```text
You are checking Arcade Control on my Mac. Ask me before installing or removing anything, and show me the exact
command first.

1. From the newest v1.0.0-rc.N release of qa-p1/Arcade-control:
   - Download Arcade-Control-<version>-universal.dmg and check it against SHA256SUMS.txt.
   - Drag Arcade Control into Applications.
   - Because the app isn't signed yet: right-click it → Open once, and report what Gatekeeper said.
   - Run it once, then grant Accessibility when it asks (needed for ⌃⌥U).
2. Press ⌃⌥U:
   - Do the list's apps match /Applications, my casks, App Store apps and `.pkg` installs, each once?
   - Is there no Dock icon (LSUIElement)?
3. With my OK, uninstall each of these and report what the review showed:
   a) one Homebrew cask I name;
   b) one App Store app I name;
   c) an app I dragged in myself;
   d) one `.pkg` app that has a vendor uninstaller (Control should offer it).
   For each, report:
   - the administrator prompts (at most one per job);
   - the leftovers in ~/Library, and that they went to the Trash.
4. ⌃⌥P:
   - End a test process.
   - Check that WindowServer and Finder are locked.
5. Startup page:
   - Toggle one Login Item and one LaunchAgent off and on again.
   - Check that system LaunchDaemons are shown as locked or read-only.
6. Storage: scan the home folder. System page: check the chip, memory, disks and macOS version.
7. Write a PASS/FAIL table for E and add it to docs/STATUS.md.
```
