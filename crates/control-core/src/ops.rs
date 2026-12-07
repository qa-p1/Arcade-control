//! The allow-listed privileged operations (SPEC §6, PLAN R7). A plan never
//! carries shell text for elevation: it carries these values. The elevated side
//! (pkexec script, the Windows `--elevated` process, osascript) validates every
//! op again and turns it into argument vectors for system-owned binaries only.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "kebab-case")]
pub enum Op {
    // ---- Linux (pkexec) ----
    /// `pacman -Rns` (or `-Rn` when `cascade_deps` is false).
    PacmanRemove {
        packages: Vec<String>,
        #[serde(default = "yes")]
        cascade_deps: bool,
    },
    /// `pacman -S --needed` from the current sync db (never `-Sy`, SPEC §4.2).
    PacmanInstall {
        packages: Vec<String>,
    },
    /// `pacman -Syu`: the only way the sync db is refreshed.
    PacmanUpgradeAll,
    /// `pacman -U` of packages Control built (AUR, makepkg output in the user's cache).
    PacmanInstallFiles {
        files: Vec<String>,
    },
    /// `paccache -rk<keep>`.
    Paccache {
        keep: u32,
    },
    SnapRemove {
        name: String,
        purge: bool,
    },
    SnapInstall {
        name: String,
        classic: bool,
    },
    SnapRefresh {
        names: Vec<String>,
    },
    SnapConnect {
        plug: String,
        slot: String,
    },
    SnapDisconnect {
        plug: String,
        slot: String,
    },
    SnapRemoveRevision {
        name: String,
        revision: String,
    },
    /// `flatpak --system <verb> -y <refs>`.
    FlatpakSystem {
        verb: String,
        refs: Vec<String>,
        delete_data: bool,
    },
    JournalVacuum {
        size_mb: u64,
    },
    SnapperCreate {
        config: String,
        description: String,
    },
    TimeshiftCreate {
        comment: String,
    },
    /// Installs the per-app network helper (SPEC §4.3) from Control's own copy.
    InstallNetHelper {
        from: String,
    },
    RemoveNetHelper,
    // ---- Windows (`arcade-control.exe --elevated plan.json`) ----
    /// A machine-wide uninstall entry's own command line, read again from the
    /// registry by the elevated process (never taken from the plan).
    RunUninstallEntry {
        key: String,
        quiet: bool,
    },
    MsiUninstall {
        product_code: String,
    },
    WinService {
        name: String,
        verb: String,
    },
    Choco {
        verb: String,
        packages: Vec<String>,
    },
    Checkpoint {
        description: String,
    },
    /// Backs the key up to a .reg file in Control's data folder, then deletes it.
    RegistryRemoveEntry {
        key: String,
        backup: String,
    },
    // ---- macOS (osascript … with administrator privileges) ----
    /// Moves a root-owned bundle to the invoking user's Trash.
    TrashBundle {
        path: String,
        user: String,
    },
    /// Removes the files a `.pkg` receipt lists, then `pkgutil --forget`.
    PkgRemove {
        id: String,
        files: Vec<String>,
    },
    LaunchDaemon {
        label: String,
        verb: String,
    },
    TmutilSnapshot,
}

fn yes() -> bool {
    true
}

/// Why an op was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused(pub String);

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

fn pkg_name(s: &str) -> bool {
    // pacman/snap/choco names: letters, digits and @._+- ; never a leading '-' (an option).
    !s.is_empty() && s.len() <= 128 && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"@._+-".contains(&b))
}

fn flatpak_ref(s: &str) -> bool {
    !s.is_empty() && !s.starts_with('-') && s.len() <= 255 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
}

fn plain_text(s: &str) -> bool {
    s.len() <= 200 && !s.chars().any(|c| c.is_control())
}

fn abs_path(s: &str) -> bool {
    let unixy = s.starts_with('/') && !s.contains("/../") && !s.ends_with("/..");
    let windowsy = s.len() > 3 && s.as_bytes()[1] == b':' && (s.as_bytes()[2] == b'\\' || s.as_bytes()[2] == b'/') && !s.contains("..");
    (unixy || windowsy) && !s.chars().any(|c| c.is_control())
}

fn guid(s: &str) -> bool {
    s.len() == 38 && s.starts_with('{') && s.ends_with('}') && s[1..37].bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
}

fn verb(v: &str, allowed: &[&str]) -> Result<(), Refused> {
    if allowed.contains(&v) {
        Ok(())
    } else {
        Err(Refused(format!("verb {v:?} is not allowed")))
    }
}

fn all(items: &[String], ok: fn(&str) -> bool, what: &str) -> Result<(), Refused> {
    if items.is_empty() {
        return Err(Refused(format!("no {what} given")));
    }
    match items.iter().find(|x| !ok(x)) {
        Some(bad) => Err(Refused(format!("{bad:?} is not a valid {what}"))),
        None => Ok(()),
    }
}

/// Paths a `.pkg` removal may never touch, even if a receipt lists them.
const PKG_NEVER: &[&str] = &["/System", "/usr/bin", "/usr/lib", "/usr/sbin", "/bin", "/sbin", "/private/var/db", "/Library/Apple"];

impl Op {
    /// The OS this op runs on.
    pub fn os(&self) -> &'static str {
        use Op::*;
        match self {
            PacmanRemove { .. }
            | PacmanInstall { .. }
            | PacmanUpgradeAll
            | PacmanInstallFiles { .. }
            | Paccache { .. }
            | SnapRemove { .. }
            | SnapInstall { .. }
            | SnapRefresh { .. }
            | SnapConnect { .. }
            | SnapDisconnect { .. }
            | SnapRemoveRevision { .. }
            | FlatpakSystem { .. }
            | JournalVacuum { .. }
            | SnapperCreate { .. }
            | TimeshiftCreate { .. }
            | InstallNetHelper { .. }
            | RemoveNetHelper => "linux",
            RunUninstallEntry { .. } | MsiUninstall { .. } | WinService { .. } | Choco { .. } | Checkpoint { .. } | RegistryRemoveEntry { .. } => "windows",
            TrashBundle { .. } | PkgRemove { .. } | LaunchDaemon { .. } | TmutilSnapshot => "macos",
        }
    }

    /// Validates every argument. The elevated side calls this again.
    pub fn validate(&self) -> Result<(), Refused> {
        use Op::*;
        match self {
            PacmanRemove { packages, .. } | PacmanInstall { packages } => all(packages, pkg_name, "package name"),
            PacmanUpgradeAll | RemoveNetHelper | TmutilSnapshot => Ok(()),
            PacmanInstallFiles { files } => {
                all(files, abs_path, "package file")?;
                match files.iter().find(|f| !(f.ends_with(".pkg.tar.zst") || f.ends_with(".pkg.tar.xz"))) {
                    Some(f) => Err(Refused(format!("{f:?} is not a package file"))),
                    None => Ok(()),
                }
            }
            Paccache { keep } => {
                if *keep >= 1 && *keep <= 10 {
                    Ok(())
                } else {
                    Err(Refused("paccache keeps 1–10 versions".into()))
                }
            }
            SnapRemove { name, .. } | SnapInstall { name, .. } => all(std::slice::from_ref(name), pkg_name, "snap name"),
            SnapRefresh { names } => all(names, pkg_name, "snap name"),
            SnapConnect { plug, slot } | SnapDisconnect { plug, slot } => {
                let ok = |s: &str| !s.is_empty() && !s.starts_with('-') && s.bytes().all(|b| b.is_ascii_alphanumeric() || b":-_.".contains(&b));
                if ok(plug) && (slot.is_empty() || ok(slot)) {
                    Ok(())
                } else {
                    Err(Refused("invalid snap interface".into()))
                }
            }
            SnapRemoveRevision { name, revision } => {
                all(std::slice::from_ref(name), pkg_name, "snap name")?;
                if !revision.is_empty() && revision.bytes().all(|b| b.is_ascii_digit()) {
                    Ok(())
                } else {
                    Err(Refused("invalid revision".into()))
                }
            }
            FlatpakSystem { verb: v, refs, .. } => {
                verb(v, &["install", "uninstall", "update"])?;
                if v == "update" && refs.is_empty() {
                    return Ok(());
                }
                all(refs, flatpak_ref, "Flatpak ref")
            }
            JournalVacuum { size_mb } => {
                if *size_mb >= 16 {
                    Ok(())
                } else {
                    Err(Refused("the journal keeps at least 16 MB".into()))
                }
            }
            SnapperCreate { config, description } => {
                if pkg_name(config) && plain_text(description) {
                    Ok(())
                } else {
                    Err(Refused("invalid snapper config or description".into()))
                }
            }
            TimeshiftCreate { comment } | Checkpoint { description: comment } => {
                if plain_text(comment) {
                    Ok(())
                } else {
                    Err(Refused("invalid description".into()))
                }
            }
            InstallNetHelper { from } => {
                if abs_path(from) && from.ends_with("arcade-control-net") {
                    Ok(())
                } else {
                    Err(Refused("the helper must be Control's own arcade-control-net".into()))
                }
            }
            RunUninstallEntry { key, .. } => {
                let k = key.to_ascii_uppercase();
                let ok = (k.starts_with("HKLM\\SOFTWARE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\UNINSTALL\\")
                    || k.starts_with("HKLM\\SOFTWARE\\WOW6432NODE\\MICROSOFT\\WINDOWS\\CURRENTVERSION\\UNINSTALL\\"))
                    && !key.chars().any(|c| c.is_control());
                if ok {
                    Ok(())
                } else {
                    Err(Refused("only machine-wide uninstall entries run elevated".into()))
                }
            }
            RegistryRemoveEntry { key, backup } => {
                Op::RunUninstallEntry { key: key.clone(), quiet: true }.validate()?;
                if abs_path(backup) && backup.ends_with(".reg") {
                    Ok(())
                } else {
                    Err(Refused("the backup must be a .reg file".into()))
                }
            }
            MsiUninstall { product_code } => {
                if guid(product_code) {
                    Ok(())
                } else {
                    Err(Refused("invalid MSI product code".into()))
                }
            }
            WinService { name, verb: v } => {
                verb(v, &["start", "stop", "restart", "auto", "manual", "disabled"])?;
                if !name.is_empty() && name.len() <= 256 && name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_-.$@ ".contains(&b)) {
                    Ok(())
                } else {
                    Err(Refused("invalid service name".into()))
                }
            }
            Choco { verb: v, packages } => {
                verb(v, &["install", "uninstall", "upgrade"])?;
                all(packages, pkg_name, "package name")
            }
            TrashBundle { path, user } => {
                let ok = (path.starts_with("/Applications/") || path.starts_with("/Library/")) && path.ends_with(".app") && abs_path(path);
                if ok && pkg_name(user) {
                    Ok(())
                } else {
                    Err(Refused("only .app bundles in /Applications or /Library".into()))
                }
            }
            PkgRemove { id, files } => {
                if !pkg_name(id) {
                    return Err(Refused("invalid receipt id".into()));
                }
                for f in files {
                    if !abs_path(f) || PKG_NEVER.iter().any(|n| f == n || f.starts_with(&format!("{n}/"))) || f == "/" {
                        return Err(Refused(format!("{f:?} may not be removed")));
                    }
                }
                Ok(())
            }
            LaunchDaemon { label, verb: v } => {
                verb(v, &["load", "unload", "kickstart", "enable", "disable"])?;
                if pkg_name(label) && !label.starts_with("com.apple.") {
                    Ok(())
                } else {
                    Err(Refused("invalid or system launch daemon".into()))
                }
            }
        }
    }

    /// One line for the review ("Runs pacman -Rns zen-browser-bin as root").
    pub fn describe(&self) -> String {
        use Op::*;
        match self {
            PacmanRemove { packages, cascade_deps } => format!("pacman -R{} {}", if *cascade_deps { "ns" } else { "n" }, packages.join(" ")),
            PacmanInstall { packages } => format!("pacman -S --needed {}", packages.join(" ")),
            PacmanUpgradeAll => "pacman -Syu (updates everything)".into(),
            PacmanInstallFiles { files } => format!("pacman -U {}", files.join(" ")),
            Paccache { keep } => format!("paccache -rk{keep}"),
            SnapRemove { name, purge } => format!("snap remove{} {name}", if *purge { " --purge" } else { "" }),
            SnapInstall { name, classic } => format!("snap install{} {name}", if *classic { " --classic" } else { "" }),
            SnapRefresh { names } => format!("snap refresh {}", names.join(" ")),
            SnapConnect { plug, slot } => format!("snap connect {plug} {slot}"),
            SnapDisconnect { plug, slot } => format!("snap disconnect {plug} {slot}"),
            SnapRemoveRevision { name, revision } => format!("snap remove {name} --revision={revision}"),
            FlatpakSystem { verb, refs, delete_data } => {
                format!("flatpak {verb} --system{} {}", if *delete_data { " --delete-data" } else { "" }, refs.join(" "))
            }
            JournalVacuum { size_mb } => format!("journalctl --vacuum-size={size_mb}M"),
            SnapperCreate { config, description } => format!("snapper -c {config} create -d \"{description}\""),
            TimeshiftCreate { comment } => format!("timeshift --create --comments \"{comment}\""),
            InstallNetHelper { .. } => "Install the network helper in /usr/local/libexec/arcade-control".into(),
            RemoveNetHelper => "Remove the network helper".into(),
            RunUninstallEntry { key, .. } => format!("Run the uninstaller registered at {key}"),
            MsiUninstall { product_code } => format!("msiexec /x {product_code} /qb"),
            WinService { name, verb } => format!("Service {name}: {verb}"),
            Choco { verb, packages } => format!("choco {verb} -y {}", packages.join(" ")),
            Checkpoint { description } => format!("Create a restore point \"{description}\""),
            RegistryRemoveEntry { key, .. } => format!("Back up and remove {key}"),
            TrashBundle { path, .. } => format!("Move {path} to the Trash"),
            PkgRemove { id, files } => format!("Remove {} files of {id}, then pkgutil --forget {id}", files.len()),
            LaunchDaemon { label, verb } => format!("launchctl {verb} {label}"),
            TmutilSnapshot => "tmutil localsnapshot".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn package_names() {
        assert!(Op::PacmanRemove { packages: vec!["zen-browser-bin".into(), "lib32-glibc".into(), "gtk+3".into()], cascade_deps: true }.validate().is_ok());
        for bad in ["--root=/tmp", "a b", "x;rm", "$(id)", "", "../x"] {
            assert!(Op::PacmanRemove { packages: vec![bad.into()], cascade_deps: true }.validate().is_err(), "{bad}");
        }
        assert!(Op::PacmanInstall { packages: vec![] }.validate().is_err());
    }

    #[test]
    fn files_and_paths() {
        assert!(Op::PacmanInstallFiles { files: vec!["/home/u/.cache/paru/clone/x/x-1-1-x86_64.pkg.tar.zst".into()] }.validate().is_ok());
        assert!(Op::PacmanInstallFiles { files: vec!["/etc/passwd".into()] }.validate().is_err());
        assert!(Op::PacmanInstallFiles { files: vec!["relative.pkg.tar.zst".into()] }.validate().is_err());
        assert!(Op::PkgRemove { id: "com.vendor.pkg".into(), files: vec!["/Applications/X.app".into(), "/Library/X".into()] }.validate().is_ok());
        assert!(Op::PkgRemove { id: "com.vendor.pkg".into(), files: vec!["/usr/bin/ls".into()] }.validate().is_err());
        assert!(Op::PkgRemove { id: "x".into(), files: vec!["/Applications/../System".into()] }.validate().is_err());
        assert!(Op::TrashBundle { path: "/Applications/Zed.app".into(), user: "me".into() }.validate().is_ok());
        assert!(Op::TrashBundle { path: "/System/Applications/Chess.app".into(), user: "me".into() }.validate().is_err());
        assert!(Op::InstallNetHelper { from: "/tmp/evil".into() }.validate().is_err());
    }

    #[test]
    fn windows_ops() {
        assert!(Op::MsiUninstall { product_code: "{771FD6B0-FA20-440A-A002-3B3BAC16DC50}".into() }.validate().is_ok());
        assert!(Op::MsiUninstall { product_code: "{x}".into() }.validate().is_err());
        assert!(Op::RunUninstallEntry { key: "HKLM\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Steam".into(), quiet: true }.validate().is_ok());
        assert!(Op::RunUninstallEntry { key: "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\X".into(), quiet: true }.validate().is_err());
        assert!(Op::WinService { name: "Spooler".into(), verb: "stop".into() }.validate().is_ok());
        assert!(Op::WinService { name: "Spooler".into(), verb: "delete".into() }.validate().is_err());
        assert!(Op::LaunchDaemon { label: "com.apple.something".into(), verb: "unload".into() }.validate().is_err());
    }

    #[test]
    fn serde_shape() {
        let op = Op::SnapRemove { name: "firefox".into(), purge: false };
        let j = serde_json::to_string(&op).unwrap();
        assert_eq!(j, r#"{"op":"snap-remove","name":"firefox","purge":false}"#);
        assert_eq!(serde_json::from_str::<Op>(&j).unwrap(), op);
        assert_eq!(op.os(), "linux");
        assert_eq!(op.describe(), "snap remove firefox");
    }
}
