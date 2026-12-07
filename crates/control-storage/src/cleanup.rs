//! Cleanup (SPEC §4.6): found, never cleaned without a review. Every finding
//! carries the exact items, sizes and the plan that removes them.

use std::path::{Path, PathBuf};

use control_core::ops::Op;
use control_core::plan::{Cmd, Plan, Step};
use control_core::text::{parse_size, size};
use control_sources::{desktop, ScanCx};
use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    pub id: String,
    pub title: String,
    /// What exactly goes and how ("Runs paccache -rk2: keeps the last 2 versions").
    pub how: String,
    pub size: Option<u64>,
    pub items: Vec<(String, Option<u64>)>,
    pub plan: Plan,
}

/// What Control knows about apps, to tell leftovers from live data.
#[derive(Debug, Default, Clone)]
pub struct Known {
    /// Names, ids and bundle ids of installed apps (lower-case).
    pub installed: Vec<String>,
    /// Apps removed earlier (Activity log, pacman.log), lower-case names/ids.
    pub removed: Vec<String>,
}

pub fn find_all(cx: &ScanCx, known: &Known) -> Vec<Finding> {
    let mut v = match cx.os {
        "linux" => {
            let mut v = Vec::new();
            v.extend(pacman_cache(cx));
            v.extend(aur_caches(cx));
            v.extend(orphans(cx));
            v.extend(flatpak_unused(cx));
            v.extend(snap_disabled(cx));
            v.extend(broken_launchers(cx));
            v.extend(journal(cx));
            v
        }
        "windows" => {
            let mut v = Vec::new();
            v.extend(folder_finding(
                "scoop-cache",
                "Scoop download cache",
                &cx.home.join("scoop/cache"),
                "Moves Scoop's downloaded installers to the Recycle Bin",
            ));
            v.extend(folder_finding(
                "winget-cache",
                "winget download cache",
                &cx.cache_home.join("Temp/WinGet"),
                "Moves winget's downloaded installers to the Recycle Bin",
            ));
            v.extend(folder_finding(
                "choco-cache",
                "Chocolatey download cache",
                &cx.cache_home.join("Temp/chocolatey"),
                "Moves Chocolatey's downloads to the Recycle Bin",
            ));
            v.extend(old_temp(cx));
            v.extend(broken_shortcuts(cx));
            v
        }
        _ => {
            let mut v = Vec::new();
            v.extend(brew_cleanup(cx));
            v.extend(mac_containers(cx, known));
            v
        }
    };
    v.extend(leftovers(cx, known));
    v.retain(|f| !f.items.is_empty());
    v.sort_by(|a, b| b.size.unwrap_or(0).cmp(&a.size.unwrap_or(0)));
    v
}

fn trash_finding(id: &str, title: &str, how: &str, paths: Vec<(PathBuf, u64)>) -> Option<Finding> {
    if paths.is_empty() {
        return None;
    }
    let total: u64 = paths.iter().map(|p| p.1).sum();
    let mut plan = Plan::new(title).step(Step::Trash { paths: paths.iter().map(|p| p.0.clone()).collect() });
    plan.effects.freed = total as i64;
    plan.effects.data = paths.clone();
    plan.review.method = how.into();
    Some(Finding {
        id: id.into(),
        title: title.into(),
        how: how.into(),
        size: Some(total),
        items: paths.into_iter().map(|(p, s)| (p.display().to_string(), Some(s))).collect(),
        plan,
    })
}

fn folder_finding(id: &str, title: &str, dir: &Path, how: &str) -> Option<Finding> {
    let items: Vec<(PathBuf, u64)> =
        std::fs::read_dir(dir).ok()?.flatten().map(|e| (e.path(), control_sources::tree_size(&e.path()))).filter(|x| x.1 > 0).collect();
    trash_finding(id, title, how, items)
}

/// `paccache -dk2` → "==> finished dry run: 34 candidates (disk space saved: 1.21 GiB)".
pub fn parse_paccache(text: &str) -> Option<(u64, u64)> {
    let l = text.lines().find(|l| l.contains("finished dry run"))?;
    let n: u64 = l.split(':').nth(1)?.split_whitespace().next()?.parse().ok()?;
    let s = l.split("saved:").nth(1).map(|x| x.trim().trim_end_matches(')')).and_then(parse_size).unwrap_or(0);
    Some((n, s))
}

fn pacman_cache(cx: &ScanCx) -> Option<Finding> {
    let (n, s) = parse_paccache(&cx.run_ok("paccache", &["-dk2"]).ok()?)?;
    if n == 0 {
        return None;
    }
    let mut plan = Plan::new("Clean the pacman cache").step(Step::Elevated { ops: vec![Op::Paccache { keep: 2 }] });
    plan.effects.freed = s as i64;
    plan.review.method = "paccache -rk2: keeps the 2 newest versions of each package for downgrades".into();
    Some(Finding {
        id: "pacman-cache".into(),
        title: "pacman package cache".into(),
        how: plan.review.method.clone(),
        size: Some(s),
        items: vec![(format!("{n} old package files"), Some(s))],
        plan,
    })
}

fn aur_caches(cx: &ScanCx) -> Option<Finding> {
    let mut items = Vec::new();
    for d in ["paru/clone", "yay", "arcade/control/aur"] {
        let p = cx.cache_home.join(d);
        if let Ok(rd) = std::fs::read_dir(&p) {
            items.extend(rd.flatten().map(|e| (e.path(), control_sources::tree_size(&e.path()))).filter(|x| x.1 > 0));
        }
    }
    trash_finding("aur-cache", "AUR build files", "Moves old AUR build folders to the Trash (they're rebuilt when needed)", items)
}

fn orphans(cx: &ScanCx) -> Option<Finding> {
    let names: Vec<String> = cx.run("pacman", &["-Qdtq"]).ok()?.stdout.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect();
    if names.is_empty() {
        return None;
    }
    let mut plan = Plan::new("Remove orphaned packages").step(Step::Elevated { ops: vec![Op::PacmanRemove { packages: names.clone(), cascade_deps: true }] });
    plan.review.method = "pacman -Rns: packages installed as dependencies that nothing needs any more".into();
    plan.review.dry_run = cx
        .run("pacman", &[&["-Rsp", "--print-format=%n %v %s"][..], &names.iter().map(String::as_str).collect::<Vec<_>>()[..]].concat())
        .map(|o| o.stdout)
        .unwrap_or_default();
    plan.rescan = vec![control_core::model::SourceId::Pacman];
    Some(Finding {
        id: "orphans".into(),
        title: "Orphaned packages".into(),
        how: plan.review.method.clone(),
        size: None,
        items: names.into_iter().map(|n| (n, None)).collect(),
        plan,
    })
}

/// Runtimes no installed app uses (extensions and locales stay).
pub fn unused_runtimes(runtimes_tsv: &str, app_runtimes: &str) -> Vec<(String, String, Option<u64>)> {
    let used: Vec<String> = app_runtimes
        .lines()
        .filter_map(|l| l.split('\t').nth(1))
        .map(|r| {
            let f: Vec<&str> = r.split('/').collect();
            format!("{}//{}", f.first().unwrap_or(&""), f.get(2).unwrap_or(&""))
        })
        .collect();
    let used_sdk: Vec<String> = used.iter().map(|u| u.replace(".Platform//", ".Sdk//")).collect();
    control_sources::parse::linux::flatpak_list(runtimes_tsv)
        .into_iter()
        .filter(|r| {
            !(r.id.ends_with(".Locale")
                || r.id.contains(".GL.")
                || r.id.contains(".GL32.")
                || r.id.contains(".Codecs")
                || r.id.contains("openh264")
                || r.id.contains(".ffmpeg")
                || r.id.contains(".VAAPI")
                || r.id.contains(".Extension")
                || r.id.contains(".Theme")
                || r.id.contains("Gtk3theme"))
        })
        .filter(|r| {
            let k = format!("{}//{}", r.id, r.branch);
            !used.contains(&k) && !used_sdk.contains(&k)
        })
        .map(|r| (format!("{}//{}", r.id, r.branch), r.installation, r.size))
        .collect()
}

fn flatpak_unused(cx: &ScanCx) -> Option<Finding> {
    let rt = cx.run_ok("flatpak", &["list", "--runtime", "--columns=application,name,version,branch,installation,origin,size,description"]).ok()?;
    let apps = cx.run_ok("flatpak", &["list", "--app", "--columns=application,runtime"]).ok()?;
    let unused = unused_runtimes(&rt, &apps);
    if unused.is_empty() {
        return None;
    }
    let mut plan = Plan::new("Remove unused Flatpak runtimes");
    let user: Vec<String> = unused.iter().filter(|u| u.1 == "user").map(|u| u.0.clone()).collect();
    let system: Vec<String> = unused.iter().filter(|u| u.1 != "user").map(|u| u.0.clone()).collect();
    if !user.is_empty() {
        plan = plan.step(Step::Run { cmd: Cmd::new("flatpak", &["uninstall", "--user", "-y", "--noninteractive"]).args(user) });
    }
    if !system.is_empty() {
        plan = plan.step(Step::Elevated { ops: vec![Op::FlatpakSystem { verb: "uninstall".into(), refs: system, delete_data: false }] });
    }
    let total: u64 = unused.iter().filter_map(|u| u.2).sum();
    plan.effects.freed = total as i64;
    plan.review.method = "flatpak uninstall: runtimes no installed app uses".into();
    Some(Finding {
        id: "flatpak-runtimes".into(),
        title: "Unused Flatpak runtimes".into(),
        how: plan.review.method.clone(),
        size: Some(total),
        items: unused.into_iter().map(|u| (u.0, u.2)).collect(),
        plan,
    })
}

fn snap_disabled(cx: &ScanCx) -> Option<Finding> {
    // `snap list --all`: Name Version Rev Tracking Publisher Notes; "disabled" in Notes.
    let text = cx.run_ok("snap", &["list", "--all"]).ok()?;
    let revs: Vec<(String, String)> = text
        .lines()
        .skip(1)
        .filter(|l| l.split_whitespace().last().map(|n| n.split(',').any(|x| x == "disabled")).unwrap_or(false))
        .filter_map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            Some((w.first()?.to_string(), w.get(2)?.to_string()))
        })
        .collect();
    if revs.is_empty() {
        return None;
    }
    let mut plan = Plan::new("Remove old Snap revisions")
        .step(Step::Elevated { ops: revs.iter().map(|(n, r)| Op::SnapRemoveRevision { name: n.clone(), revision: r.clone() }).collect() });
    plan.review.method = "snap remove --revision: disabled revisions kept after updates".into();
    Some(Finding {
        id: "snap-revisions".into(),
        title: "Old Snap revisions".into(),
        how: plan.review.method.clone(),
        size: None,
        items: revs.into_iter().map(|(n, r)| (format!("{n} revision {r}"), None)).collect(),
        plan,
    })
}

fn broken_launchers(cx: &ScanCx) -> Option<Finding> {
    let dir = cx.data_home.join("applications");
    let items: Vec<(PathBuf, u64)> = desktop::list(&dir)
        .into_iter()
        .filter(|e| {
            let prog = desktop::exec_program(&e.exec);
            !prog.is_empty() && !program_exists(cx, &prog)
        })
        .map(|e| (e.path.clone(), std::fs::metadata(&e.path).map(|m| m.len()).unwrap_or(0)))
        .collect();
    trash_finding("broken-launchers", "Broken launchers", "Moves launchers whose program is gone to the Trash", items)
}

fn program_exists(cx: &ScanCx, prog: &str) -> bool {
    if prog.contains('/') {
        let p = if cx.root == Path::new("/") { PathBuf::from(prog) } else { cx.sys(prog) };
        return p.exists();
    }
    cx.runner.exists(prog)
}

/// `journalctl --disk-usage` → "Archived and active journals take up 1.4G in the file system."
pub fn parse_journal_usage(text: &str) -> Option<u64> {
    let w = text.split(" take up ").nth(1)?.split_whitespace().next()?;
    parse_size(w)
}

fn journal(cx: &ScanCx) -> Option<Finding> {
    let used = parse_journal_usage(&cx.run_ok("journalctl", &["--disk-usage"]).ok()?)?;
    let keep = 500 * 1024 * 1024;
    if used <= keep * 2 {
        return None;
    }
    let mut plan = Plan::new("Shrink the system journal").step(Step::Elevated { ops: vec![Op::JournalVacuum { size_mb: 500 }] });
    plan.effects.freed = (used - keep) as i64;
    plan.review.method = "journalctl --vacuum-size=500M: keeps the newest 500 MB of logs".into();
    Some(Finding {
        id: "journal".into(),
        title: "System journal".into(),
        how: plan.review.method.clone(),
        size: Some(used - keep),
        items: vec![(format!("Journal uses {}", size(used)), Some(used))],
        plan,
    })
}

fn old_temp(cx: &ScanCx) -> Option<Finding> {
    let dir = cx.cache_home.join("Temp");
    let week = std::time::SystemTime::now() - std::time::Duration::from_secs(7 * 86400);
    let items: Vec<(PathBuf, u64)> = std::fs::read_dir(&dir)
        .ok()?
        .flatten()
        .filter(|e| !matches!(e.file_name().to_str(), Some("WinGet") | Some("chocolatey")))
        .filter(|e| e.metadata().and_then(|m| m.modified()).map(|t| t < week).unwrap_or(false))
        .map(|e| (e.path(), control_sources::tree_size(&e.path())))
        .collect();
    trash_finding("temp", "Temporary files older than a week", "Moves them to the Recycle Bin (files in use are skipped)", items)
}

fn broken_shortcuts(cx: &ScanCx) -> Option<Finding> {
    let json = control_sources::windows::ps(cx, "lnk", control_sources::windows::PS_LNK).ok()?;
    let v: serde_json::Value = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()?;
    let items: Vec<(PathBuf, u64)> = v
        .as_array()?
        .iter()
        .filter_map(|l| {
            let t = l["Target"].as_str()?;
            let link = l["Link"].as_str()?;
            (t.to_ascii_lowercase().ends_with(".exe") && !Path::new(t).exists() && !link.to_ascii_lowercase().contains("\\programdata\\"))
                .then(|| (PathBuf::from(link), 1))
        })
        .collect();
    trash_finding("broken-shortcuts", "Broken shortcuts", "Moves Start menu shortcuts whose program is gone to the Recycle Bin", items)
}

/// `brew cleanup -n` → "==> This operation would free approximately 1.2GB of disk space."
pub fn parse_brew_cleanup(text: &str) -> Option<u64> {
    let w = text.split("approximately ").nth(1)?.split_whitespace().next()?;
    parse_size(w)
}

fn brew_cleanup(cx: &ScanCx) -> Option<Finding> {
    let out = cx.run_ok("brew", &["cleanup", "-n"]).ok()?;
    let s = parse_brew_cleanup(&out)?;
    let n = out.lines().filter(|l| l.starts_with("Would remove")).count();
    let mut plan = Plan::new("Clean Homebrew's cache").step(Step::Run { cmd: Cmd::new("brew", &["cleanup"]) });
    plan.effects.freed = s as i64;
    plan.review.method = "brew cleanup: old versions and downloads".into();
    Some(Finding {
        id: "brew-cache".into(),
        title: "Homebrew cache".into(),
        how: plan.review.method.clone(),
        size: Some(s),
        items: vec![(format!("{n} old files"), Some(s))],
        plan,
    })
}

/// Sandbox containers of apps that are no longer installed.
fn mac_containers(cx: &ScanCx, known: &Known) -> Option<Finding> {
    let items: Vec<(PathBuf, u64)> = std::fs::read_dir(cx.home.join("Library/Containers"))
        .ok()?
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().to_lowercase();
            !n.starts_with("com.apple.") && n.contains('.') && !known.installed.iter().any(|i| n == *i || n.starts_with(&format!("{i}.")))
        })
        .map(|e| (e.path(), control_sources::tree_size(&e.path())))
        .filter(|x| x.1 > 0)
        .collect();
    trash_finding("containers", "Data of removed App Store and sandboxed apps", "Moves their containers to the Trash", items)
}

/// Data folders named exactly like apps that were removed and aren't installed.
fn leftovers(cx: &ScanCx, known: &Known) -> Option<Finding> {
    let removed: Vec<&str> = known.removed.iter().filter(|r| !known.installed.contains(r)).map(String::as_str).collect();
    let mut items = control_sources::leftovers::find(cx, &removed);
    if cx.os == "linux" {
        // ~/.var/app/<id> for Flatpaks that aren't installed any more.
        if let Ok(rd) = std::fs::read_dir(cx.home.join(".var/app")) {
            for e in rd.flatten() {
                let id = e.file_name().to_string_lossy().to_lowercase();
                if !known.installed.contains(&id) {
                    items.push((e.path(), control_sources::tree_size(&e.path())));
                }
            }
        }
    }
    items.retain(|(p, _)| {
        let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        !known.installed.contains(&n)
    });
    items.sort();
    items.dedup();
    trash_finding("leftovers", "Leftovers of removed apps", "Moves their data folders to the Trash (restore them from there)", items)
}

/// Packages pacman removed earlier, from `/var/log/pacman.log`.
pub fn pacman_removed(log: &str) -> Vec<String> {
    let mut v: Vec<String> =
        log.lines().filter_map(|l| l.split("[ALPM] removed ").nth(1)).filter_map(|r| r.split_whitespace().next()).map(str::to_lowercase).collect();
    v.sort();
    v.dedup();
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use control_sources::{http::FakeHttp, temp_root, FakeRunner};
    use std::sync::Arc;

    #[test]
    fn parsers() {
        assert_eq!(
            parse_paccache("==> no candidate packages found for pruning\n==> finished dry run: 34 candidates (disk space saved: 1.21 GiB)\n"),
            Some((34, (1.21 * 1024.0 * 1024.0 * 1024.0) as u64))
        );
        assert_eq!(parse_journal_usage("Archived and active journals take up 1.4G in the file system."), parse_size("1.4G"));
        assert_eq!(parse_brew_cleanup("Would remove: /x (1MB)\n==> This operation would free approximately 1.2GB of disk space.\n"), parse_size("1.2GB"));
        assert_eq!(pacman_removed("[2025-10-01T10:00:00+0200] [ALPM] removed zen-browser-bin (1.16-1)\n[x] [ALPM] installed a (1)\n"), vec!["zen-browser-bin"]);
        let rt = "org.gnome.Platform\tGNOME\t\t47\tsystem\tflathub\t1.1 GB\tx\norg.gnome.Platform\tGNOME\t\t46\tsystem\tflathub\t1.0 GB\tx\norg.freedesktop.Platform.GL.default\tMesa\t\t25.08\tsystem\tflathub\t400 MB\tx\n";
        let apps = "org.gnome.Loupe\torg.gnome.Platform/x86_64/47\n";
        let u = unused_runtimes(rt, apps);
        assert_eq!(u.len(), 1);
        assert_eq!(u[0].0, "org.gnome.Platform//46");
    }

    #[test]
    fn linux_findings() {
        let root = temp_root("cleanup");
        let r = FakeRunner::new()
            .answer("pacman -Qdtq", "libfoo\n")
            .answer("pacman -Rsp --print-format=%n %v %s libfoo", "libfoo 1.0 1000\n")
            .answer("journalctl --disk-usage", "Archived and active journals take up 2.5G in the file system.");
        let cx = ScanCx::test("linux", &root, Arc::new(r), Arc::new(FakeHttp::default()));
        std::fs::create_dir_all(cx.home.join(".var/app/com.old.App/data")).unwrap();
        std::fs::write(cx.home.join(".var/app/com.old.App/data/x"), b"12345").unwrap();
        std::fs::create_dir_all(cx.home.join(".var/app/com.spotify.Client")).unwrap();
        std::fs::write(cx.home.join(".var/app/com.spotify.Client/x"), b"1").unwrap();
        std::fs::create_dir_all(cx.data_home.join("applications")).unwrap();
        std::fs::write(cx.data_home.join("applications/gone.desktop"), "[Desktop Entry]\nName=Gone\nExec=/opt/gone/gone %U\n").unwrap();
        let known = Known { installed: vec!["com.spotify.client".into()], removed: vec![] };
        let f = find_all(&cx, &known);
        let ids: Vec<&str> = f.iter().map(|f| f.id.as_str()).collect();
        assert!(ids.contains(&"orphans") && ids.contains(&"journal") && ids.contains(&"leftovers") && ids.contains(&"broken-launchers"), "{ids:?}");
        let left = f.iter().find(|f| f.id == "leftovers").unwrap();
        assert_eq!(left.items.len(), 1, "installed Flatpak's data stays");
        assert!(f.iter().all(|f| f.plan.ops().iter().all(|o| o.validate().is_ok())));
    }
}
