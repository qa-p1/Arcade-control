//! Elevation (SPEC §6, PLAN R7). Plans carry [`Op`] values, never shell text.
//! Each op becomes argument vectors for system-owned binaries; the elevated
//! side validates the ops again before running anything.
//!
//! - Linux: `pkexec /bin/sh -c <script>`, the script composed here from the
//!   ops' argument vectors with every argument shell-quoted. One prompt per job.
//! - Windows: `ShellExecuteEx runas` of the installed `arcade-control.exe
//!   --elevated <plan.json>`; that process validates and runs the ops.
//! - macOS: `osascript` `do shell script … with administrator privileges`
//!   with the same composed script.

use std::path::{Path, PathBuf};

use control_core::ops::{Op, Refused};
use control_core::text::shell_quote;

pub mod run;

/// The absolute path of a system binary, if it exists and is safe to run as
/// root: owned by root and not writable by group or others (never a
/// user-writable binary as root).
pub fn system_binary(candidates: &[&str]) -> Result<PathBuf, Refused> {
    for c in candidates {
        let p = Path::new(c);
        if p.is_file() {
            return check_owner(p).map(|_| p.to_path_buf());
        }
    }
    Err(Refused(format!("{} isn't installed", candidates.first().copied().unwrap_or("the tool"))))
}

#[cfg(unix)]
pub fn check_owner(p: &Path) -> Result<(), Refused> {
    use std::os::unix::fs::MetadataExt;
    let m = std::fs::metadata(p).map_err(|e| Refused(format!("{}: {e}", p.display())))?;
    if m.uid() != 0 || m.mode() & 0o022 != 0 {
        return Err(Refused(format!("{} is not a root-owned system binary", p.display())));
    }
    Ok(())
}

#[cfg(not(unix))]
pub fn check_owner(_p: &Path) -> Result<(), Refused> {
    Ok(())
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

/// Argument vectors for a Unix op (Linux and macOS). The first element is the
/// program by absolute path. `bin` resolves a program name to its path (tests
/// pass a fake resolver).
pub fn unix_argv(op: &Op, bin: &dyn Fn(&str) -> Result<String, Refused>) -> Result<Vec<Vec<String>>, Refused> {
    op.validate()?;
    use Op::*;
    let one = |mut v: Vec<String>| -> Result<Vec<Vec<String>>, Refused> {
        v[0] = bin(&v[0])?;
        Ok(vec![v])
    };
    match op {
        PacmanRemove { packages, cascade_deps } => {
            let mut v = s(&["pacman", if *cascade_deps { "-Rns" } else { "-Rn" }, "--noconfirm", "--"]);
            v.extend(packages.iter().cloned());
            one(v)
        }
        PacmanInstall { packages } => {
            let mut v = s(&["pacman", "-S", "--needed", "--noconfirm", "--"]);
            v.extend(packages.iter().cloned());
            one(v)
        }
        PacmanUpgradeAll => one(s(&["pacman", "-Syu", "--noconfirm"])),
        PacmanInstallFiles { files } => {
            let mut v = s(&["pacman", "-U", "--noconfirm", "--"]);
            v.extend(files.iter().cloned());
            one(v)
        }
        Paccache { keep } => one(vec!["paccache".into(), format!("-rk{keep}")]),
        SnapRemove { name, purge } => {
            let mut v = s(&["snap", "remove"]);
            if *purge {
                v.push("--purge".into());
            }
            v.push(name.clone());
            one(v)
        }
        SnapInstall { name, classic } => {
            let mut v = s(&["snap", "install"]);
            if *classic {
                v.push("--classic".into());
            }
            v.push(name.clone());
            one(v)
        }
        SnapRefresh { names } => {
            let mut v = s(&["snap", "refresh"]);
            v.extend(names.iter().cloned());
            one(v)
        }
        SnapConnect { plug, slot } => {
            one([vec!["snap".into(), "connect".into(), plug.clone()], if slot.is_empty() { vec![] } else { vec![slot.clone()] }].concat())
        }
        SnapDisconnect { plug, slot } => {
            one([vec!["snap".into(), "disconnect".into(), plug.clone()], if slot.is_empty() { vec![] } else { vec![slot.clone()] }].concat())
        }
        SnapRemoveRevision { name, revision } => one(vec!["snap".into(), "remove".into(), name.clone(), format!("--revision={revision}")]),
        FlatpakSystem { verb, refs, delete_data } => {
            let mut v = vec!["flatpak".into(), verb.clone(), "--system".into(), "-y".into(), "--noninteractive".into()];
            if *delete_data {
                v.push("--delete-data".into());
            }
            v.extend(refs.iter().cloned());
            one(v)
        }
        JournalVacuum { size_mb } => one(vec!["journalctl".into(), format!("--vacuum-size={size_mb}M")]),
        SnapperCreate { config, description } => one(vec![
            "snapper".into(),
            "-c".into(),
            config.clone(),
            "create".into(),
            "-t".into(),
            "single".into(),
            "-c".into(),
            "number".into(),
            "-d".into(),
            description.clone(),
        ]),
        TimeshiftCreate { comment } => one(vec!["timeshift".into(), "--create".into(), "--comments".into(), comment.clone(), "--scripted".into()]),
        TrashBundle { path, user } => {
            let name = Path::new(path).file_name().and_then(|n| n.to_str()).unwrap_or("App.app");
            let home = if cfg!(target_os = "macos") { format!("/Users/{user}") } else { format!("/home/{user}") };
            Ok(vec![
                vec![bin("mv")?, "-n".into(), "--".into(), path.clone(), format!("{home}/.Trash/{name}")],
                vec![bin("chown")?, "-R".into(), user.clone(), format!("{home}/.Trash/{name}")],
            ])
        }
        PkgRemove { id, files } => {
            let mut out = Vec::new();
            if !files.is_empty() {
                let mut rm = vec![bin("rm")?, "-rf".into(), "--".into()];
                rm.extend(files.iter().cloned());
                out.push(rm);
            }
            out.push(vec![bin("pkgutil")?, "--forget".into(), id.clone()]);
            Ok(out)
        }
        LaunchDaemon { label, verb } => {
            let plist = format!("/Library/LaunchDaemons/{label}.plist");
            match verb.as_str() {
                "load" => one(vec!["launchctl".into(), "bootstrap".into(), "system".into(), plist]),
                "unload" => one(vec!["launchctl".into(), "bootout".into(), format!("system/{label}")]),
                "kickstart" => one(vec!["launchctl".into(), "kickstart".into(), "-k".into(), format!("system/{label}")]),
                "enable" => one(vec!["launchctl".into(), "enable".into(), format!("system/{label}")]),
                _ => one(vec!["launchctl".into(), "disable".into(), format!("system/{label}")]),
            }
        }
        TmutilSnapshot => one(s(&["tmutil", "localsnapshot"])),
        RunUninstallEntry { .. } | MsiUninstall { .. } | WinService { .. } | Choco { .. } | Checkpoint { .. } | RegistryRemoveEntry { .. } => {
            Err(Refused("a Windows operation can't run here".into()))
        }
    }
}

/// Where a program lives on this system (absolute, root-owned).
pub fn resolve(name: &str) -> Result<String, Refused> {
    let dirs = ["/usr/bin", "/usr/sbin", "/bin", "/sbin", "/usr/local/bin"];
    let cands: Vec<String> = dirs.iter().map(|d| format!("{d}/{name}")).collect();
    let refs: Vec<&str> = cands.iter().map(String::as_str).collect();
    system_binary(&refs).map(|p| p.to_string_lossy().into_owned())
}

/// The script one elevation runs: `set -e`, then every argv, quoted.
pub fn compose_script(ops: &[Op], bin: &dyn Fn(&str) -> Result<String, Refused>) -> Result<String, Refused> {
    let mut script = String::from("set -e\n");
    for op in ops {
        // snapper: a pre snapshot now and its post when the script ends, whatever happens in between (SPEC §4.2:
        // `snapper create --type pre/post`). Its number goes to the log for Activity's Roll back.
        if let Op::SnapperCreate { config, description } = op {
            op.validate()?;
            let snapper = shell_quote(&bin("snapper")?);
            let (c, d) = (shell_quote(config), shell_quote(description));
            script.push_str(&format!("echo {}\n", shell_quote(&format!("» snapper -c {config} create -t pre -d {description}"))));
            script.push_str(&format!("arcade_pre=$({snapper} -c {c} create -t pre -p -c number -d {d})\n"));
            script.push_str("echo \"Snapshot $arcade_pre taken (pre)\"\n");
            script.push_str(&format!(
                "arcade_post() {{ {snapper} -c {c} create -t post --pre-number \"$arcade_pre\" -c number -d {d} && echo \"Snapshot pair $arcade_pre taken (post)\"; }}\ntrap arcade_post EXIT\n"
            ));
            continue;
        }
        for argv in unix_argv(op, bin)? {
            script.push_str(&format!("echo {}\n", shell_quote(&format!("» {}", argv.join(" ")))));
            let line: Vec<String> = argv.iter().map(|a| shell_quote(a)).collect();
            script.push_str(&line.join(" "));
            script.push('\n');
        }
    }
    Ok(script)
}

/// AppleScript string literal for `do shell script`.
pub fn applescript_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// A Windows op as the elevated process runs it: a program and its arguments.
/// `uninstall_entry` reads the machine-wide entry's command line again in the
/// elevated process (the plan never supplies it).
pub fn windows_argv(op: &Op, uninstall_entry: &dyn Fn(&str, bool) -> Option<String>) -> Result<Vec<Vec<String>>, Refused> {
    op.validate()?;
    use Op::*;
    let sys = std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into());
    let sys32 = format!("{sys}\\System32");
    match op {
        MsiUninstall { product_code } => Ok(vec![vec![format!("{sys32}\\msiexec.exe"), "/x".into(), product_code.clone(), "/qb".into(), "/norestart".into()]]),
        RunUninstallEntry { key, quiet } => {
            let line = uninstall_entry(key, *quiet).ok_or_else(|| Refused(format!("{key} has no uninstall command")))?;
            Ok(vec![split_windows_command(&line)])
        }
        WinService { name, verb } => {
            let sc = format!("{sys32}\\sc.exe");
            Ok(match verb.as_str() {
                "start" => vec![vec![sc, "start".into(), name.clone()]],
                "stop" => vec![vec![sc, "stop".into(), name.clone()]],
                "restart" => vec![vec![sc.clone(), "stop".into(), name.clone()], vec![sc, "start".into(), name.clone()]],
                "auto" => vec![vec![sc, "config".into(), name.clone(), "start=".into(), "auto".into()]],
                "manual" => vec![vec![sc, "config".into(), name.clone(), "start=".into(), "demand".into()]],
                _ => vec![vec![sc, "config".into(), name.clone(), "start=".into(), "disabled".into()]],
            })
        }
        Choco { verb, packages } => {
            let pd = std::env::var("ProgramData").unwrap_or_else(|_| "C:\\ProgramData".into());
            let mut v = vec![format!("{pd}\\chocolatey\\bin\\choco.exe"), verb.clone(), "-y".into(), "--no-progress".into()];
            v.extend(packages.iter().cloned());
            Ok(vec![v])
        }
        Checkpoint { description } => Ok(vec![vec![
            format!("{sys32}\\WindowsPowerShell\\v1.0\\powershell.exe"),
            "-NoProfile".into(),
            "-NonInteractive".into(),
            "-Command".into(),
            format!("Checkpoint-Computer -Description '{}' -RestorePointType MODIFY_SETTINGS", description.replace('\'', "''")),
        ]]),
        RegistryRemoveEntry { key, backup } => Ok(vec![
            vec![format!("{sys32}\\reg.exe"), "export".into(), key.clone(), backup.clone(), "/y".into()],
            vec![format!("{sys32}\\reg.exe"), "delete".into(), key.clone(), "/f".into()],
        ]),
        _ => Err(Refused("not a Windows operation".into())),
    }
}

/// Splits an `UninstallString` into program and arguments the way Windows
/// does for the program part (quoted, or up to the first `.exe`), keeping the
/// rest as separate arguments.
pub fn split_windows_command(line: &str) -> Vec<String> {
    let line = line.trim();
    let (prog, rest) = if let Some(stripped) = line.strip_prefix('"') {
        match stripped.find('"') {
            Some(i) => (stripped[..i].to_string(), stripped[i + 1..].trim().to_string()),
            None => (stripped.to_string(), String::new()),
        }
    } else if let Some(i) = line.to_ascii_lowercase().find(".exe") {
        (line[..i + 4].to_string(), line[i + 4..].trim().to_string())
    } else {
        match line.split_once(' ') {
            Some((a, b)) => (a.to_string(), b.trim().to_string()),
            None => (line.to_string(), String::new()),
        }
    };
    let mut out = vec![prog];
    let mut cur = String::new();
    let mut quoted = false;
    for c in rest.chars() {
        match c {
            '"' => quoted = !quoted,
            ' ' if !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake(name: &str) -> Result<String, Refused> {
        Ok(format!("/usr/bin/{name}"))
    }

    #[test]
    fn script_quotes_everything() {
        let ops = vec![
            Op::PacmanRemove { packages: vec!["zen-browser-bin".into(), "onlyoffice-bin".into()], cascade_deps: true },
            Op::SnapRemove { name: "firefox".into(), purge: true },
        ];
        let s = compose_script(&ops, &fake).unwrap();
        assert!(s.starts_with("set -e\n"));
        assert!(s.contains("/usr/bin/pacman -Rns --noconfirm -- zen-browser-bin onlyoffice-bin\n"));
        assert!(s.contains("/usr/bin/snap remove --purge firefox\n"));
        let s = compose_script(&[Op::SnapperCreate { config: "root".into(), description: "Before update; $(id)".into() }], &fake).unwrap();
        assert!(s.contains("'Before update; $(id)'"), "{s}");
        assert!(!s.contains("Before update; $(id) "), "the description is always quoted: {s}");
        assert!(s.contains("create -t pre -p -c number"), "{s}");
        assert!(s.contains("create -t post --pre-number \"$arcade_pre\""), "{s}");
        assert!(s.contains("trap arcade_post EXIT"), "{s}");
    }

    #[test]
    fn refused_ops_never_compose() {
        let bad = Op::PacmanRemove { packages: vec!["--dbpath=/tmp".into()], cascade_deps: true };
        assert!(compose_script(&[bad], &fake).is_err());
        assert!(compose_script(&[Op::MsiUninstall { product_code: "{00000000-0000-0000-0000-000000000000}".into() }], &fake).is_err());
        let missing = |_: &str| -> Result<String, Refused> { Err(Refused("snap isn't installed".into())) };
        assert!(compose_script(&[Op::SnapRefresh { names: vec!["x".into()] }], &missing).is_err());
    }

    #[test]
    fn never_sy_alone() {
        let ops = [Op::PacmanInstall { packages: vec!["x".into()] }, Op::PacmanUpgradeAll];
        for op in ops {
            for argv in unix_argv(&op, &fake).unwrap() {
                assert!(!argv.iter().any(|a| a == "-Sy" || (a.starts_with("-S") && a.contains('y') && !a.contains('u'))), "{argv:?}");
            }
        }
    }

    #[test]
    fn windows_commands() {
        assert_eq!(split_windows_command("\"C:\\Program Files\\Steam\\uninstall.exe\" /S"), vec!["C:\\Program Files\\Steam\\uninstall.exe", "/S"]);
        assert_eq!(
            split_windows_command("C:\\Users\\me\\AppData\\Local\\Discord\\Update.exe --uninstall -s"),
            vec!["C:\\Users\\me\\AppData\\Local\\Discord\\Update.exe", "--uninstall", "-s"]
        );
        assert_eq!(split_windows_command("MsiExec.exe /X{A}"), vec!["MsiExec.exe", "/X{A}"]);
        let entry = |_: &str, quiet: bool| Some(if quiet { "\"C:\\P\\u.exe\" /S".to_string() } else { "\"C:\\P\\u.exe\"".to_string() });
        let v = windows_argv(&Op::RunUninstallEntry { key: "HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\X".into(), quiet: true }, &entry)
            .unwrap();
        assert_eq!(v, vec![vec!["C:\\P\\u.exe".to_string(), "/S".to_string()]]);
        let v = windows_argv(&Op::WinService { name: "Spooler".into(), verb: "restart".into() }, &entry).unwrap();
        assert_eq!(v.len(), 2);
    }

    #[test]
    fn applescript_escaping() {
        assert_eq!(applescript_string(r#"echo "a\b""#), r#""echo \"a\\b\"""#);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn real_system_binaries() {
        // /bin/sh exists and is root-owned on every Linux runner; /tmp files are not.
        assert!(resolve("sh").is_ok());
        let tmp = std::env::temp_dir().join(format!("ce-fake-{}", std::process::id()));
        std::fs::write(&tmp, "#!/bin/sh\n").unwrap();
        assert!(check_owner(&tmp).is_err() || unsafe { libc::geteuid() } == 0);
        std::fs::remove_file(tmp).ok();
    }
}
