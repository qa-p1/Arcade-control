//! One app, many records (SPEC §4.1). Records that are the same app are joined
//! when they share a merge key: a launcher id, an install path (or one inside
//! another, like a cask's `.app`), or the same normalised name and publisher.
//! Joining uses union-find, so A~B and B~C put all three in one row.

use std::collections::HashMap;
use std::path::Path;

use crate::model::{App, Kind, Record, SourceId};
use crate::protected::Protected;
use crate::text::slug;

/// How specific a source is: the primary record of a merged row is the most
/// specific one that can remove it (a winget package before its registry entry,
/// a cask before its bundle, a package before its loose launcher).
fn rank(s: SourceId) -> u8 {
    match s {
        SourceId::Arcade => 0,
        SourceId::Flatpak | SourceId::Snap | SourceId::Store | SourceId::Mas => 1,
        SourceId::Pacman | SourceId::Aur | SourceId::Winget | SourceId::Cask | SourceId::Brew | SourceId::Scoop | SourceId::Choco => 2,
        SourceId::Cargo | SourceId::Pipx | SourceId::Npm => 3,
        SourceId::AppImage | SourceId::Pkg => 4,
        SourceId::Registry => 5,
        SourceId::Bundle => 6,
        SourceId::Portable | SourceId::Manual => 7,
    }
}

fn keys(r: &Record) -> Vec<String> {
    let mut k = Vec::new();
    if let Some(l) = &r.launcher {
        k.push(format!("launch:{}", l.to_ascii_lowercase().trim_end_matches(".desktop")));
    }
    if let Some(p) = &r.install_path {
        if let Some(b) = bundle_of(p) {
            k.push(format!("path:{}", b.to_ascii_lowercase()));
        } else if !is_shared_root(p) {
            k.push(format!("path:{}", p.to_string_lossy().to_ascii_lowercase().trim_end_matches(['/', '\\'])));
        }
    }
    if let Some(code) = r.extra("productCode") {
        k.push(format!("msi:{}", code.to_ascii_lowercase()));
    }
    if let Some(arp) = r.extra("arpKey") {
        k.push(format!("arp:{}", arp.to_ascii_lowercase()));
    }
    // Name (+ publisher where known) joins installers with their package-manager
    // twin; only for apps, never for libraries that share names across sources.
    if r.kind == Kind::App && !r.name.is_empty() {
        let pubr = r.publisher.as_deref().map(slug).unwrap_or_default();
        let s = slug(&r.name);
        if !s.is_empty() {
            k.push(format!("name:{s}"));
            if !pubr.is_empty() {
                k.push(format!("namepub:{s}:{pubr}"));
            }
        }
    }
    k
}

/// `/Applications/Zed.app/Contents/MacOS/zed` → `/Applications/Zed.app`.
fn bundle_of(p: &Path) -> Option<String> {
    let s = p.to_string_lossy();
    let i = s.find(".app")?;
    let end = i + 4;
    if s.len() == end || s[end..].starts_with('/') {
        Some(s[..end].to_string())
    } else {
        None
    }
}

/// Folders many apps share are never a merge key.
fn is_shared_root(p: &Path) -> bool {
    let s = p.to_string_lossy().to_ascii_lowercase();
    let s = s.trim_end_matches(['/', '\\']);
    matches!(s, "" | "/" | "/usr" | "/usr/bin" | "/opt" | "/applications" | "c:\\program files" | "c:\\program files (x86)")
        || s.ends_with("\\appdata\\local\\programs")
        || s.ends_with("/.local/bin")
}

struct Dsu(Vec<usize>);
impl Dsu {
    fn find(&mut self, x: usize) -> usize {
        let mut r = x;
        while self.0[r] != r {
            r = self.0[r];
        }
        let mut x = x;
        while self.0[x] != r {
            let n = self.0[x];
            self.0[x] = r;
            x = n;
        }
        r
    }
    fn union(&mut self, a: usize, b: usize) {
        let (a, b) = (self.find(a), self.find(b));
        if a != b {
            self.0[b] = a;
        }
    }
}

/// Two records from the same source are only joined by a strong key (never by
/// name alone: two pacman packages with the same pretty name stay two rows).
fn strong(k: &str) -> bool {
    !k.starts_with("name:")
}

/// Merges all scanned records into app rows, sorted by name.
pub fn merge(records: Vec<Record>, protected: &Protected) -> Vec<App> {
    let n = records.len();
    let mut dsu = Dsu((0..n).collect());
    let mut seen: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, r) in records.iter().enumerate() {
        for k in keys(r) {
            seen.entry(k).or_default().push(i);
        }
    }
    for (k, idx) in &seen {
        for w in idx.windows(2) {
            let (a, b) = (w[0], w[1]);
            if records[a].source == records[b].source && !strong(k) {
                continue;
            }
            // A name match alone joins only when each side has one candidate in
            // the other source (no guessing between two "Python" entries).
            if !strong(k) {
                let same_src_a = idx.iter().filter(|&&j| records[j].source == records[a].source).count();
                let same_src_b = idx.iter().filter(|&&j| records[j].source == records[b].source).count();
                if same_src_a > 1 || same_src_b > 1 {
                    continue;
                }
            }
            dsu.union(a, b);
        }
    }
    let mut groups: HashMap<usize, Vec<Record>> = HashMap::new();
    for (i, r) in records.into_iter().enumerate() {
        let root = dsu.find(i);
        groups.entry(root).or_default().push(r);
    }
    let mut apps: Vec<App> = groups
        .into_values()
        .map(|mut recs| {
            recs.sort_by_key(|r| (rank(r.source), r.source));
            let p = &recs[0];
            let name = recs.iter().map(|r| &r.name).find(|n| !n.is_empty()).cloned().unwrap_or_else(|| p.id.clone());
            let description = recs.iter().map(|r| &r.description).find(|d| !d.is_empty()).cloned().unwrap_or_default();
            let kind = recs.iter().map(|r| r.kind).min().unwrap_or_default();
            let is_protected = recs.iter().any(|r| protected.matches(r));
            App { key: p.key(), name, description, kind, records: recs, protected: is_protected }
        })
        .collect();
    apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.key.cmp(&b.key)));
    apps
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn p() -> Protected {
        Protected::defaults("linux")
    }

    #[test]
    fn cask_and_bundle_merge() {
        let mut cask = Record::new(SourceId::Cask, "discord", "Discord");
        cask.install_path = Some(PathBuf::from("/Applications/Discord.app"));
        let mut b = Record::new(SourceId::Bundle, "com.hnc.Discord", "Discord");
        b.install_path = Some(PathBuf::from("/Applications/Discord.app/Contents/MacOS/Discord"));
        b.launcher = Some("com.hnc.Discord".into());
        let apps = merge(vec![b, cask], &p());
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].primary().source, SourceId::Cask);
        assert_eq!(apps[0].sources(), vec![SourceId::Cask, SourceId::Bundle]);
    }

    #[test]
    fn winget_and_registry_merge_by_arp_key() {
        let mut w = Record::new(SourceId::Winget, "Microsoft.VisualStudioCode", "Microsoft Visual Studio Code");
        w.extra.insert("arpKey".into(), "{771FD6B0-FA20-440A-A002-3B3BAC16DC50}_is1".into());
        let mut r = Record::new(SourceId::Registry, "HKCU\\...\\{771FD6B0-FA20-440A-A002-3B3BAC16DC50}_is1", "Microsoft Visual Studio Code (User)");
        r.extra.insert("arpKey".into(), "{771FD6B0-FA20-440A-A002-3B3BAC16DC50}_is1".into());
        let apps = merge(vec![r, w], &p());
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].primary().source, SourceId::Winget);
    }

    #[test]
    fn package_and_launcher_merge_by_desktop_id() {
        let mut pkg = Record::new(SourceId::Pacman, "obs-studio", "OBS Studio");
        pkg.launcher = Some("com.obsproject.Studio.desktop".into());
        let mut man = Record::new(SourceId::Manual, "/usr/share/applications/com.obsproject.Studio.desktop", "OBS Studio");
        man.launcher = Some("com.obsproject.Studio".into());
        let apps = merge(vec![man, pkg], &p());
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].primary().id, "obs-studio");
    }

    #[test]
    fn same_name_different_source_joins_only_when_unique() {
        let a = Record::new(SourceId::Scoop, "python", "Python");
        let b = Record::new(SourceId::Registry, "k1", "Python");
        let c = Record::new(SourceId::Registry, "k2", "Python");
        let apps = merge(vec![a, b, c], &p());
        assert_eq!(apps.len(), 3, "two registry Pythons: no guess");
        let a = Record::new(SourceId::Scoop, "7zip", "7-Zip");
        let b = Record::new(SourceId::Registry, "k1", "7-Zip");
        assert_eq!(merge(vec![a, b], &p()).len(), 1);
    }

    #[test]
    fn same_source_never_merges_by_name() {
        let a = Record::new(SourceId::Pacman, "python", "Python");
        let b = Record::new(SourceId::Pacman, "python-pip", "Python");
        assert_eq!(merge(vec![a, b], &p()).len(), 2);
    }

    #[test]
    fn shared_roots_never_join() {
        let mut a = Record::new(SourceId::Manual, "a", "A");
        a.install_path = Some(PathBuf::from("/opt"));
        let mut b = Record::new(SourceId::AppImage, "b", "B");
        b.install_path = Some(PathBuf::from("/opt/"));
        assert_eq!(merge(vec![a, b], &p()).len(), 2);
    }

    #[test]
    fn transitive_and_sorted() {
        let mut a = Record::new(SourceId::Flatpak, "org.x.Y", "Y");
        a.launcher = Some("org.x.Y".into());
        let mut b = Record::new(SourceId::Manual, "y.desktop", "Y Editor");
        b.launcher = Some("org.x.Y.desktop".into());
        b.install_path = Some(PathBuf::from("/home/u/.local/opt/y"));
        let mut c = Record::new(SourceId::AppImage, "/home/u/.local/opt/y", "Y");
        c.install_path = Some(PathBuf::from("/home/u/.local/opt/y"));
        let z = Record::new(SourceId::Pacman, "a-first", "Alpha");
        let apps = merge(vec![c, b, a, z], &p());
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].name, "Alpha");
        assert_eq!(apps[1].records.len(), 3);
        assert_eq!(apps[1].primary().source, SourceId::Flatpak);
    }

    #[test]
    fn protected_flag() {
        let a = Record::new(SourceId::Pacman, "glibc", "glibc").with_kind(Kind::System);
        let apps = merge(vec![a], &p());
        assert!(apps[0].protected);
    }
}
