//! Process → app grouping (PLAN R2). Rules from most to least certain:
//! sandbox ids (Flatpak), systemd app scopes, AppImage mounts, macOS bundles,
//! install folders of known apps, windows, then the process tree. Anything
//! no rule claims stays on its own under "Background" instead of a guess.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::sample::Proc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum GroupKind {
    App,
    Background,
}

#[derive(Debug, Clone, Serialize)]
pub struct Group {
    pub key: String,
    pub name: String,
    pub kind: GroupKind,
    /// The installed app this is (its key in the apps index), when known.
    pub app: Option<String>,
    pub pids: Vec<u32>,
    pub cpu: f32,
    pub mem: u64,
    pub disk: u64,
    pub net: Option<u64>,
    pub gpu: Option<f32>,
    pub windows: bool,
    /// Processes left running after their app closed.
    pub orphans: Vec<u32>,
    pub locked: bool,
    /// Bundle id (macOS), for a polite quit.
    pub bundle: Option<String>,
}

/// What the apps index knows, to name groups.
#[derive(Debug, Default, Clone)]
pub struct Hints {
    /// Executable file name (lower-case, no `.exe`) → (app key, display name).
    pub by_exe: HashMap<String, (String, String)>,
    /// Desktop/Flatpak/bundle id → (app key, display name).
    pub by_id: HashMap<String, (String, String)>,
    /// Install folder → (app key, display name) (Windows, AppImage, portable).
    pub by_dir: Vec<(PathBuf, String, String)>,
    /// Process names that can't be quit from Control.
    pub locked: Vec<String>,
}

fn exe_key(p: &Proc) -> String {
    let n = p.exe.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| p.name.clone());
    n.to_ascii_lowercase().trim_end_matches(".exe").to_string()
}

/// systemd's `app-<launcher>-<app id>-<random>.scope` / `app-flatpak-<id>-<n>.scope`
/// / `app-<launcher>-<app id>@<random>.service` → the app id.
pub fn scope_app_id(unit: &str) -> Option<String> {
    let u = unit.strip_prefix("app-")?;
    let body = u.strip_suffix(".scope").or_else(|| u.strip_suffix(".service"))?;
    let body = body.split('@').next()?;
    let (launcher, rest) = body.split_once('-')?;
    if launcher == "flatpak" {
        let id = rest.rsplit_once('-').map(|(a, _)| a).unwrap_or(rest);
        return Some(id.to_string());
    }
    // Drop the random suffix when it is one (hex/digits); keep ids with dashes otherwise.
    let id = match rest.rsplit_once('-') {
        Some((a, b)) if b.chars().all(|c| c.is_ascii_hexdigit()) && !b.is_empty() => a,
        _ => rest,
    };
    // Escaped desktop ids: `\x2d` is '-'.
    let id = id.replace("\\x2d", "-");
    (!id.is_empty() && id != "autostart").then_some(id)
}

/// The outermost `.app` bundle an executable lives in.
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let mut found = None;
    let mut acc = PathBuf::new();
    for c in exe.components() {
        acc.push(c);
        if acc.extension().and_then(|e| e.to_str()) == Some("app") {
            found = Some(acc.clone());
            break;
        }
    }
    found
}

/// Groups processes. `self_pid` (Control itself) is grouped like any app.
pub fn group(procs: &[Proc], hints: &Hints) -> Vec<Group> {
    let by_pid: HashMap<u32, &Proc> = procs.iter().map(|p| (p.pid, p)).collect();
    // key → (name, app key, rule was certain, bundle)
    let mut owner: HashMap<u32, String> = HashMap::new();
    let mut meta: BTreeMap<String, (String, Option<String>, Option<String>)> = BTreeMap::new();
    let mut claim = |pid: u32, key: String, name: String, app: Option<String>, bundle: Option<String>, owner: &mut HashMap<u32, String>| {
        meta.entry(key.clone()).or_insert((name, app, bundle));
        owner.insert(pid, key);
    };
    let named = |id: &str, fallback: &str| -> (String, Option<String>) {
        hints.by_id.get(id).map(|(k, n)| (n.clone(), Some(k.clone()))).unwrap_or_else(|| (fallback.to_string(), None))
    };

    for p in procs {
        // 1. Sandboxes.
        if let Some(id) = &p.flatpak {
            let (n, a) = named(id, id.rsplit('.').next().unwrap_or(id));
            claim(p.pid, format!("flatpak:{id}"), n, a, None, &mut owner);
            continue;
        }
        // 2. systemd app scopes.
        if let Some(id) = p.unit.as_deref().and_then(scope_app_id) {
            let short = id.rsplit('.').next().unwrap_or(&id).to_string();
            let (n, a) = match hints.by_id.get(&id) {
                Some((k, n)) => (n.clone(), Some(k.clone())),
                None => hints.by_exe.get(&exe_key(p)).map(|(k, n)| (n.clone(), Some(k.clone()))).unwrap_or((short, None)),
            };
            claim(p.pid, format!("scope:{id}"), n, a, None, &mut owner);
            continue;
        }
        // 3. AppImage mounts.
        if let Some(img) = &p.appimage {
            let stem = img.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let found = hints.by_dir.iter().find(|(d, _, _)| d == img).map(|(_, k, n)| (n.clone(), Some(k.clone())));
            let (n, a) = found.unwrap_or_else(|| (stem.split(['-', '_']).next().unwrap_or(&stem).to_string(), None));
            claim(p.pid, format!("appimage:{}", img.display()), n, a, None, &mut owner);
            continue;
        }
        let Some(exe) = p.exe.as_deref() else { continue };
        // 4. macOS bundles.
        if let Some(b) = bundle_of(exe) {
            let stem = b.file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
            let found = hints.by_dir.iter().find(|(d, _, _)| *d == b).map(|(_, k, n)| (n.clone(), Some(k.clone())));
            let (n, a) = found.unwrap_or((stem, None));
            claim(p.pid, format!("bundle:{}", b.display()), n, a, p.bundle.clone(), &mut owner);
            continue;
        }
        // 5. Install folders of known apps (longest match).
        if let Some((d, k, n)) =
            hints.by_dir.iter().filter(|(d, _, _)| exe.starts_with(d) && d.components().count() > 2).max_by_key(|(d, _, _)| d.components().count())
        {
            claim(p.pid, format!("dir:{}", d.display()), n.clone(), Some(k.clone()), None, &mut owner);
            continue;
        }
        // 6. Processes with windows, named by the apps index or their executable.
        if p.window {
            let key = exe_key(p);
            let (n, a) = hints.by_exe.get(&key).map(|(k, n)| (n.clone(), Some(k.clone()))).unwrap_or_else(|| (p.name.clone(), None));
            claim(p.pid, format!("exe:{key}"), n, a, None, &mut owner);
        }
    }

    // 7. Process tree: unclaimed children join their nearest claimed ancestor.
    for p in procs {
        if owner.contains_key(&p.pid) {
            continue;
        }
        let mut seen = HashSet::new();
        let mut cur = p.ppid;
        while let Some(pp) = cur {
            if !seen.insert(pp) {
                break;
            }
            if let Some(k) = owner.get(&pp).cloned() {
                owner.insert(p.pid, k);
                break;
            }
            cur = by_pid.get(&pp).and_then(|x| x.ppid);
        }
    }

    let mut groups: BTreeMap<String, Group> = BTreeMap::new();
    for p in procs {
        let (key, name, app, bundle, kind) = match owner.get(&p.pid) {
            Some(k) => {
                let (n, a, b) = meta[k].clone();
                (k.clone(), n, a, b, GroupKind::App)
            }
            None => (format!("pid:{}", p.pid), p.name.clone(), None, None, GroupKind::Background),
        };
        let g = groups.entry(key.clone()).or_insert_with(|| Group {
            key,
            name,
            kind,
            app,
            pids: Vec::new(),
            cpu: 0.0,
            mem: 0,
            disk: 0,
            net: None,
            gpu: None,
            windows: false,
            orphans: Vec::new(),
            locked: false,
            bundle,
        });
        g.pids.push(p.pid);
        g.cpu += p.cpu;
        g.mem += p.mem;
        g.disk += p.disk;
        if let Some(n) = p.net {
            g.net = Some(g.net.unwrap_or(0) + n);
        }
        g.windows |= p.window;
        g.locked |= hints.locked.iter().any(|l| l.eq_ignore_ascii_case(&p.name) || l.eq_ignore_ascii_case(&exe_key(p)));
    }
    // Orphans: an app's processes whose parent is gone (re-parented to init or a
    // subreaper outside the group) while no process in the group has a window.
    for g in groups.values_mut() {
        if g.kind != GroupKind::App || g.windows {
            continue;
        }
        let members: HashSet<u32> = g.pids.iter().copied().collect();
        g.orphans = g
            .pids
            .iter()
            .copied()
            .filter(|pid| {
                let p = by_pid[pid];
                let parent_outside = p.ppid.map(|pp| !members.contains(&pp)).unwrap_or(true);
                parent_outside && p.ppid.map(|pp| pp <= 1 || by_pid.get(&pp).map(|x| x.subreaper).unwrap_or(true)).unwrap_or(true)
            })
            .collect();
    }
    let mut v: Vec<Group> = groups.into_values().collect();
    v.sort_by(|a, b| (a.kind != GroupKind::App).cmp(&(b.kind != GroupKind::App)).then(b.mem.cmp(&a.mem)));
    v
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(pid: u32, ppid: u32, name: &str, exe: &str) -> Proc {
        Proc { pid, ppid: Some(ppid), name: name.into(), exe: Some(exe.into()), ..Default::default() }
    }

    #[test]
    fn scopes() {
        assert_eq!(scope_app_id("app-flatpak-com.discordapp.Discord-12345.scope").as_deref(), Some("com.discordapp.Discord"));
        assert_eq!(scope_app_id("app-Hyprland-zen-browser-3a4b5c.scope").as_deref(), Some("zen-browser"));
        assert_eq!(scope_app_id("app-gnome-org.gnome.Nautilus-4321.scope").as_deref(), Some("org.gnome.Nautilus"));
        assert_eq!(scope_app_id("app-dbus\\x2d:1.2\\x2dorg.freedesktop.portal@0.service"), None, "D-Bus activated services stay in Background");
        assert_eq!(scope_app_id("session-2.scope"), None);
    }

    #[test]
    fn electron_helpers_join_their_app_and_orphans_are_flagged() {
        let mut procs = vec![
            p(1, 0, "systemd", "/usr/lib/systemd/systemd"),
            p(100, 1, "Hyprland", "/usr/bin/Hyprland"),
            p(200, 100, "zen", "/opt/zen-browser-bin/zen"),
            p(201, 200, "zen", "/opt/zen-browser-bin/zen"),
            p(202, 201, "Web Content", "/opt/zen-browser-bin/zen"),
            p(300, 1, "pipewire", "/usr/bin/pipewire"),
            p(400, 1, "syncthing", "/usr/bin/syncthing"),
        ];
        procs[2].window = true;
        procs[1].window = false;
        let mut hints = Hints::default();
        hints.by_exe.insert("zen".into(), ("pacman:zen-browser-bin".into(), "Zen Browser".into()));
        hints.locked = vec!["pipewire".into(), "Hyprland".into()];
        procs.push(Proc {
            unit: Some("app-flatpak-com.spotify.Client-999.scope".into()),
            flatpak: Some("com.spotify.Client".into()),
            ..p(500, 1, "spotify", "/app/extra/spotify")
        });
        let g = group(&procs, &hints);
        let zen = g.iter().find(|g| g.name == "Zen Browser").unwrap();
        assert_eq!(zen.pids, vec![200, 201, 202]);
        assert_eq!(zen.app.as_deref(), Some("pacman:zen-browser-bin"));
        let spotify = g.iter().find(|g| g.key == "flatpak:com.spotify.Client").unwrap();
        assert_eq!(spotify.orphans, vec![500], "no window, parent is init");
        assert!(g.iter().find(|g| g.name == "pipewire").unwrap().locked);
        assert_eq!(g.iter().find(|g| g.name == "syncthing").unwrap().kind, GroupKind::Background);
    }

    #[test]
    fn mac_bundles_and_windows_dirs() {
        let mut a = p(
            10,
            1,
            "Discord Helper (Renderer)",
            "/Applications/Discord.app/Contents/Frameworks/Discord Helper (Renderer).app/Contents/MacOS/Discord Helper (Renderer)",
        );
        a.bundle = Some("com.hnc.Discord".into());
        let b = p(11, 1, "Discord", "/Applications/Discord.app/Contents/MacOS/Discord");
        let c = p(12, 1, "Code.exe", "C:\\Users\\me\\AppData\\Local\\Programs\\Microsoft VS Code\\Code.exe");
        let mut hints = Hints::default();
        hints.by_dir.push((PathBuf::from("C:\\Users\\me\\AppData\\Local\\Programs\\Microsoft VS Code"), "winget:vscode".into(), "Visual Studio Code".into()));
        let g = group(&[a, b, c], &hints);
        let d = g.iter().find(|g| g.name == "Discord").unwrap();
        assert_eq!(d.pids.len(), 2);
        // Path handling is per-OS; on Linux the Windows path is one component.
        if cfg!(windows) {
            assert!(g.iter().any(|g| g.name == "Visual Studio Code"));
        }
    }
}
