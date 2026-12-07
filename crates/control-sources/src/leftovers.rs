//! Data folders an app leaves behind (SPEC §4.1 "data folders offered", §4.6
//! leftovers). Matching is by exact names only (the app id, its last
//! component, its slug, its bundle id), never by guesswork on substrings.

use std::path::{Path, PathBuf};

use control_core::text::slug;

use crate::ScanCx;

/// Name variants that may name an app's folders.
pub fn candidates(names: &[&str]) -> Vec<String> {
    let mut v: Vec<String> = Vec::new();
    for n in names {
        let n = n.trim();
        if n.is_empty() {
            continue;
        }
        let mut add = |s: String| {
            if s.len() >= 3 && !v.iter().any(|x| x.eq_ignore_ascii_case(&s)) {
                v.push(s);
            }
        };
        add(n.to_string());
        add(n.to_lowercase());
        add(slug(n));
        let stripped = n.trim_end_matches("-bin").trim_end_matches("-git").trim_end_matches("-appimage");
        add(stripped.to_string());
        if let Some(last) = n.rsplit('.').next() {
            if n.contains('.') {
                add(last.to_string());
                add(last.to_lowercase());
            }
        }
        add(n.replace(' ', ""));
    }
    v
}

/// The folders where apps keep data on this OS.
pub fn roots(cx: &ScanCx) -> Vec<PathBuf> {
    match cx.os {
        "linux" => vec![cx.config_home.clone(), cx.data_home.clone(), cx.cache_home.clone(), cx.home.join(".local/state")],
        "macos" => {
            ["Application Support", "Caches", "Preferences", "Containers", "Group Containers", "Saved Application State", "Logs", "HTTPStorages", "WebKit"]
                .iter()
                .map(|d| cx.home.join("Library").join(d))
                .collect()
        }
        _ => vec![cx.config_home.clone(), cx.data_home.clone()],
    }
}

/// Folders under the data roots named exactly like the app (case-insensitive),
/// with their sizes. On macOS `.plist` preferences and `.savedState` count too.
pub fn find(cx: &ScanCx, names: &[&str]) -> Vec<(PathBuf, u64)> {
    let cands = candidates(names);
    let mut out: Vec<(PathBuf, u64)> = Vec::new();
    for root in roots(cx) {
        let Ok(dir) = std::fs::read_dir(&root) else { continue };
        for e in dir.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let base = name.trim_end_matches(".plist").trim_end_matches(".savedState");
            if cands.iter().any(|c| c.eq_ignore_ascii_case(base)) && !is_shared(&name) {
                let p = e.path();
                let size = crate::tree_size(&p);
                out.push((p, size));
            }
        }
    }
    out.sort();
    out.dedup_by(|a, b| a.0 == b.0);
    out
}

/// Folders that many apps share; never offered as one app's data.
fn is_shared(name: &str) -> bool {
    const SHARED: &[&str] = &[
        "fontconfig",
        "mesa_shader_cache",
        "dconf",
        "pulse",
        "systemd",
        "gtk-3.0",
        "gtk-4.0",
        "icons",
        "applications",
        "mime",
        "Trash",
        "recently-used.xbel",
        "keyrings",
        "flatpak",
        "nvidia",
        "thumbnails",
        "Microsoft",
        "Packages",
        "Temp",
        "Google",
        "Apple",
        "com.apple.",
    ];
    SHARED.iter().any(|s| name.eq_ignore_ascii_case(s) || (s.ends_with('.') && name.starts_with(s)))
}

/// `~/.var/app/<id>` (Flatpak data).
pub fn flatpak_data(cx: &ScanCx, id: &str) -> Option<(PathBuf, u64)> {
    let p = cx.home.join(".var/app").join(id);
    p.is_dir().then(|| {
        let s = crate::tree_size(&p);
        (p, s)
    })
}

pub fn exists(p: &Path) -> bool {
    std::fs::symlink_metadata(p).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{http::FakeHttp, FakeRunner};
    use std::sync::Arc;

    #[test]
    fn candidates_are_exact_variants() {
        let c = candidates(&["zen-browser-bin", "Zen Browser"]);
        assert!(c.contains(&"zen-browser".to_string()));
        assert!(c.contains(&"ZenBrowser".to_string()));
        let c = candidates(&["com.discordapp.Discord"]);
        assert!(c.iter().any(|x| x.eq_ignore_ascii_case("discord")));
        assert!(candidates(&["qt"]).is_empty(), "two-letter names never match");
    }

    #[test]
    fn finds_folders() {
        let root = crate::temp_root("leftovers");
        let cx = ScanCx::test("linux", &root, Arc::new(FakeRunner::new()), Arc::new(FakeHttp::default()));
        std::fs::create_dir_all(cx.config_home.join("zed")).unwrap();
        std::fs::write(cx.config_home.join("zed/settings.json"), "{}").unwrap();
        std::fs::create_dir_all(cx.data_home.join("zed/db")).unwrap();
        std::fs::write(cx.data_home.join("zed/db/x"), vec![0u8; 1000]).unwrap();
        std::fs::create_dir_all(cx.config_home.join("zedit")).unwrap();
        std::fs::create_dir_all(cx.config_home.join("fontconfig")).unwrap();
        let f = find(&cx, &["zed"]);
        assert_eq!(f.len(), 2, "{f:?}");
        assert_eq!(f.iter().map(|x| x.1).sum::<u64>(), 1002);
        assert!(find(&cx, &["fontconfig"]).is_empty());
    }
}
