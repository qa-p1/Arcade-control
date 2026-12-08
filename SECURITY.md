# Security policy

## Reporting

Report a vulnerability privately through GitHub's "Report a vulnerability" (Security tab of this repository), not in
a public issue. Expect an answer within a week. Fixes ship as a patch release through the normal rc → promote path. A
release found to be unsafe after it shipped gets the catalog's `bad` flag: Arcade Tools stops offering it and tells
installed copies to roll back.

## What Arcade Control guards, and how

Control installs, updates and removes software, ends processes, changes startup items and services, and cleans up
disk space. These actions need administrator rights, so the main risk is that something other than the user gets
Control to run a command as root or Administrator. Control prevents this by only ever elevating a fixed list of
operations, quoting every argument, and showing the full plan before anything runs.

| Surface | Protection | Tested by |
|---|---|---|
| Elevation | <ul><li>Control never runs itself as root. It elevates one job at a time: every change in one review, behind one prompt.</li><li>**Linux:** `pkexec` runs a root-owned system binary: either the package manager directly, or `/bin/sh -c` with a script built from the allow-listed operations (SPEC §6). Every argument in that script is shell-quoted.</li><li>**macOS:** `osascript … with administrator privileges` runs the same kind of script.</li><li>**Windows:** the installed `arcade-control.exe --elevated <plan.json>` runs through `runas`. The elevated process re-reads the plan and checks it against the same allow-list before running anything.</li><li>A program in a user-writable location never runs as root.</li><li>On Arch, `pacman -Sy` never runs without `-u` (no partial upgrades).</li></ul> | `crates/control-elevate/src/lib.rs` (`script_quotes_everything`, `refused_ops_never_compose`, `never_sy_alone`, `real_system_binaries`) |
| Plans | <ul><li>Package names, ids and paths are validated before they enter a plan. Names that start with `-` or contain shell or path metacharacters are refused.</li><li>The review screen shows every command, exactly as it will run.</li><li>Protected packages (`base`, the kernel, `glibc`, `systemd`, the package manager, `sudo`, and the like; SPEC §5) are hidden until Ctrl+H shows everything. A plan that removes one shows a red warning and needs its name typed.</li><li>Protected processes and services (the compositor, shell, audio, display manager and similar) are locked.</li></ul> | `crates/control-core/src/ops.rs` (`package_names`, `files_and_paths`, `cmd_display_quotes`), `crates/control-core/src/merge.rs` (`protected_flag`) |
| Files removed | <ul><li>Leftover folders, caches and cleanup findings go to the Trash (the Recycle Bin on Windows, the Finder Trash on macOS). Control never deletes them permanently.</li><li>Package-manager removals are undone through the package manager, recorded in the Activity log.</li></ul> | `crates/control-core/src/activity.rs` (`append_read_undo_prune`); moving to the Trash is not covered by a test |
| Programs started | <ul><li>Every program starts through Arcade Link's `process::command`; a clippy rule rejects `Command::new`.</li><li>No shell is ever started with text the user typed. Search queries are passed as separate arguments.</li></ul> | `clippy.toml`; `crates/control-sources` fixture tests |
| Instance channel | <ul><li>A second launch (`--toggle`, `--show`, `--status`) talks to the running window over a local socket, or a named pipe on Windows, in the user's private cache folder.</li><li>It must present a random 256-bit token, kept in a 0600 file. A wrong token is refused.</li></ul> | `crates/arcade-control/src/handoff.rs` (`handoff_roundtrip_and_token`) |
| Link IPC | <ul><li>Uses Arcade Link's sockets: 0600, with a peer UID check and a per-endpoint token.</li><li>Control's actions only open its window on a query or folder, except Uninstall, which opens the review and never removes anything without the user confirming there.</li><li>Turning "Connected apps" off stops all of this.</li></ul> | Link's own tests |
| Network | <ul><li>Control sends HTTPS GET requests only (rustls with Mozilla's CA list, never plain HTTP), and only to the hosts in `ALLOWED_HOSTS`: the AUR RPC, Flathub, formulae.brew.sh, crates.io, PyPI, npm, and GitHub's release API for AppImage update checks (Snap searches go through the local snapd socket). These are used for searches and version lookups.</li><li>The one other request is the HTTPS Sparkle appcast that an installed Mac app names for itself.</li><li>Requests carry the search text or package names and nothing about the machine. Each has a 20 s timeout and one retry.</li><li>Installs and updates are done by the package managers, from their own signed sources.</li><li>The per-app network view only reads the kernel's socket tables.</li></ul> | `crates/control-sources/src/http.rs` (`hosts`); the source fixture tests answer only the URLs they expect (`FakeHttp`) |
| Settings and logs | <ul><li>Settings, the Activity log and caches are written atomically (temporary file, flush, rename) under `arcade/control` in the platform folders.</li><li>Logs hold no package lists or user paths beyond what an action named.</li><li>Nothing is uploaded, and no crash report is sent.</li></ul> | `crates/control-core/src/settings.rs` (`export_import`), `crates/control-core/src/files.rs` (`migrates_with_backup`) |
| Updates of Control itself | <ul><li>Arcade Tools installs and updates Control, and trusts a release only through its signed `manifest.json` (see Arcade Tools' SECURITY.md).</li><li>Control's own update check only asks the package managers what they would update; it never downloads anything.</li></ul> | Arcade Tools' tests |

## Dependencies

`cargo deny check` (advisories, licences, bans, sources) runs in CI. Accepted advisories are listed with a reason in
`deny.toml`. Third-party licences are in `THIRD_PARTY_NOTICES.md`, generated by `scripts/notices.py` and shipped
beside the program. `scripts/notices.py --check-appimage` checks in CI that the Linux AppImage bundles no library
missing from the notices.
