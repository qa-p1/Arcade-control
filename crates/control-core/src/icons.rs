//! Real app icons (PLAN-10x "real icons everywhere"): where an app's icon comes from on each system, and the
//! freedesktop icon-theme lookup for Linux. Pure file-system logic, so it is tested on every runner; decoding,
//! Windows extraction and macOS conversion live in arcade-control. A letter tile stays the fallback whenever this
//! finds nothing.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::model::{App, SourceId};

/// Where an app's icon comes from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Source {
    /// An image file (PNG or SVG) used as it is.
    File(PathBuf),
    /// A freedesktop icon name, looked up in the icon theme (Linux).
    Named(String),
    /// A Windows file whose icon resource is extracted: `DisplayIcon`'s `path,index`, an .exe, an .lnk or an .ico.
    Resource(PathBuf, i32),
    /// A macOS app bundle (its `CFBundleIconFile`).
    Bundle(PathBuf),
}

fn is_image(p: &Path) -> bool {
    p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("png") || e.eq_ignore_ascii_case("svg"))
}

/// `DisplayIcon` / `"C:\x\app.exe",0` / `C:\x\app.ico` as a path and an icon index.
pub fn parse_display_icon(s: &str) -> Option<(PathBuf, i32)> {
    let s = s.trim();
    let (path, index) = match s.rsplit_once(',') {
        Some((p, i)) if i.trim().parse::<i32>().is_ok() => (p, i.trim().parse::<i32>().unwrap_or(0)),
        _ => (s, 0),
    };
    let path = path.trim().trim_matches('"').trim();
    (!path.is_empty()).then(|| (PathBuf::from(path), index))
}

/// The icon source for an app on `os`, from its records (the first record that names one wins).
pub fn source_of(app: &App, os: &str) -> Option<Source> {
    match os {
        "windows" => {
            for r in &app.records {
                if let Some((p, i)) = r.icon.as_deref().and_then(parse_display_icon) {
                    return Some(if is_image(&p) { Source::File(p) } else { Source::Resource(p, i) });
                }
            }
            // Store apps: the list logo their package ships.
            if let Some(logo) = app.records.iter().filter(|r| r.source == SourceId::Store).find_map(|r| r.install_path.as_deref().and_then(appx_logo)) {
                return Some(Source::File(logo));
            }
            app.records.iter().find_map(|r| {
                r.install_path
                    .as_ref()
                    .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("lnk")))
                    .map(|p| Source::Resource(p.clone(), 0))
            })
        }
        "macos" => app.records.iter().find_map(|r| {
            r.install_path
                .as_ref()
                .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("app")))
                .map(|p| Source::Bundle(p.clone()))
        }),
        _ => {
            for r in &app.records {
                let Some(icon) = r.icon.as_deref().map(str::trim).filter(|i| !i.is_empty()) else { continue };
                if icon.starts_with('/') {
                    let p = PathBuf::from(icon);
                    if is_image(&p) {
                        return Some(Source::File(p));
                    }
                    // A path without an extension (or an XPM): try it as a name.
                    if let Some(stem) = p.file_stem().and_then(|s| s.to_str()) {
                        return Some(Source::Named(stem.to_string()));
                    }
                    continue;
                }
                return Some(Source::Named(strip_image_ext(icon).to_string()));
            }
            // A Flatpak without an Icon= line still exports its icon under its app id.
            app.records.iter().find(|r| r.source == SourceId::Flatpak).map(|r| Source::Named(r.id.clone()))
        }
    }
}

/// A Store package's list logo: `Square44x44Logo` of its first app in `AppxManifest.xml` (else the package `Logo`),
/// resolved to the best file on disk. Packages ship qualified variants (`.targetsize-64_altform-unplated.png`,
/// `.scale-200.png`); an unplated target size of at least 64 px wins, then the largest scale.
pub fn appx_logo(install: &Path) -> Option<PathBuf> {
    let manifest = std::fs::read_to_string(install.join("AppxManifest.xml")).ok()?;
    let attr = |name: &str| -> Option<String> {
        let at = manifest.find(&format!("{name}=\""))? + name.len() + 2;
        let end = manifest[at..].find('"')?;
        Some(manifest[at..at + end].to_string())
    };
    let element = |name: &str| -> Option<String> {
        let at = manifest.find(&format!("<{name}>"))? + name.len() + 2;
        let end = manifest[at..].find('<')?;
        Some(manifest[at..at + end].trim().to_string())
    };
    for logical in [attr("Square44x44Logo"), element("Logo")].into_iter().flatten() {
        let rel = PathBuf::from(logical.replace('\\', "/"));
        let (Some(dir), Some(stem)) = (rel.parent(), rel.file_stem().and_then(|s| s.to_str())) else { continue };
        let folder = install.join(dir);
        let exact = folder.join(rel.file_name()?);
        let mut best: Option<((u8, u32), PathBuf)> = None;
        for e in std::fs::read_dir(&folder).ok()?.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            let Some(rest) = lower.strip_prefix(&stem.to_ascii_lowercase()) else { continue };
            if !rest.ends_with(".png") || !(rest.starts_with('.')) {
                continue;
            }
            let num = |key: &str| rest.split(key).nth(1).and_then(|t| t.split(|c: char| !c.is_ascii_digit()).next()).and_then(|n| n.parse::<u32>().ok());
            // Lower rank is better: unplated target sizes >= 64, other target sizes >= 64, scales, then anything.
            let rank = if let Some(t) = num("targetsize-") {
                let unplated = rest.contains("altform-unplated") && !rest.contains("lightunplated");
                if t >= 64 {
                    (if unplated { 0 } else { 1 }, t)
                } else {
                    (4, u32::MAX - t)
                }
            } else if let Some(sc) = num("scale-") {
                (2, u32::MAX - sc)
            } else {
                (3, 0)
            };
            if rest.contains("contrast-") {
                continue;
            }
            if best.as_ref().is_none_or(|(r, _)| rank < *r) {
                best = Some((rank, e.path()));
            }
        }
        if let Some((_, p)) = best {
            return Some(p);
        }
        if exact.is_file() {
            return Some(exact);
        }
    }
    None
}

/// "foo.png" -> "foo" (some .desktop files name the file, which the spec doesn't allow but apps do).
fn strip_image_ext(name: &str) -> &str {
    for ext in [".png", ".svg", ".xpm"] {
        if let Some(s) = name.strip_suffix(ext) {
            return s;
        }
    }
    name
}

/// The folders a Linux icon lookup reads.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Theme {
    /// Icon base folders, in priority order (`~/.icons`, `$XDG_DATA_HOME/icons`, each `$XDG_DATA_DIRS/icons`,
    /// Flatpak exports).
    pub bases: Vec<PathBuf>,
    /// Theme names to try in order: the user's theme, what it inherits, then `hicolor`.
    pub themes: Vec<String>,
    /// Flat folders read last: `/usr/share/pixmaps`, Snap's desktop icons.
    pub pixmaps: Vec<PathBuf>,
}

impl Theme {
    /// The standard folders for `home`, `data_home` and `data_dirs`, with the user's theme from `config_home`.
    pub fn discover(home: &Path, data_home: &Path, data_dirs: &[PathBuf], config_home: &Path) -> Theme {
        let mut bases = vec![home.join(".icons"), data_home.join("icons")];
        for d in data_dirs {
            bases.push(d.join("icons"));
        }
        for extra in [data_home.join("flatpak/exports/share/icons"), PathBuf::from("/var/lib/flatpak/exports/share/icons")] {
            if !bases.contains(&extra) {
                bases.push(extra);
            }
        }
        bases.dedup();
        let mut pixmaps: Vec<PathBuf> = data_dirs.iter().map(|d| d.join("pixmaps")).collect();
        pixmaps.push(PathBuf::from("/var/lib/snapd/desktop/icons"));
        pixmaps.dedup();
        let themes = theme_chain(&bases, user_theme(config_home).as_deref());
        Theme { bases, themes, pixmaps }
    }
}

/// The user's icon theme: GTK 3/4 `settings.ini` (`gtk-icon-theme-name`), else KDE's `kdeglobals` `[Icons] Theme`.
pub fn user_theme(config_home: &Path) -> Option<String> {
    let value = |text: &str, section: &str, key: &str| -> Option<String> {
        let mut in_section = false;
        for line in text.lines() {
            let l = line.trim();
            if l.starts_with('[') {
                in_section = l == section;
                continue;
            }
            if in_section {
                if let Some((k, v)) = l.split_once('=') {
                    if k.trim() == key {
                        let v = v.trim().trim_matches('"').trim();
                        if !v.is_empty() {
                            return Some(v.to_string());
                        }
                    }
                }
            }
        }
        None
    };
    for f in ["gtk-4.0/settings.ini", "gtk-3.0/settings.ini"] {
        if let Ok(t) = std::fs::read_to_string(config_home.join(f)) {
            if let Some(v) = value(&t, "[Settings]", "gtk-icon-theme-name") {
                return Some(v);
            }
        }
    }
    std::fs::read_to_string(config_home.join("kdeglobals")).ok().and_then(|t| value(&t, "[Icons]", "Theme"))
}

/// `user`, then every theme it inherits (from its `index.theme`, breadth first), then `hicolor`. At most 8 themes.
pub fn theme_chain(bases: &[PathBuf], user: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut queue: Vec<String> = user.map(|u| vec![u.to_string()]).unwrap_or_default();
    while let Some(t) = (!queue.is_empty()).then(|| queue.remove(0)) {
        if out.contains(&t) || t.contains('/') || t.contains("..") || out.len() >= 8 {
            continue;
        }
        if let Some(idx) = bases.iter().find_map(|b| std::fs::read_to_string(b.join(&t).join("index.theme")).ok()) {
            for line in idx.lines() {
                if let Some(v) = line.trim().strip_prefix("Inherits=") {
                    queue.extend(v.split(',').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()));
                    break;
                }
            }
        }
        out.push(t);
    }
    out.retain(|t| t != "hicolor");
    out.push("hicolor".into());
    out
}

/// A candidate's rank within one theme: a PNG at least `want` px (smallest first), then an SVG, then a smaller PNG
/// (largest first). Lower is better.
fn rank(size: Option<u32>, svg: bool, want: u32) -> (u8, u32) {
    match (svg, size) {
        (true, _) => (1, 0),
        (false, Some(s)) if s >= want => (0, s),
        (false, Some(s)) => (2, want - s),
        (false, None) => (3, 0),
    }
}

/// The nominal size of a theme folder component: "48x48" -> 48, "48x48@2" -> 96, "48" -> 48 (Breeze's
/// `apps/48`), "scalable" -> None.
fn folder_size(c: &str) -> Option<u32> {
    let (base, mult) = match c.split_once('@') {
        Some((b, m)) => (b, m.trim_end_matches('x').parse::<u32>().unwrap_or(1).max(1)),
        None => (c, 1),
    };
    let n = match base.split_once('x') {
        Some((w, h)) if w == h => w.parse::<u32>().ok(),
        Some(_) => None,
        None => base.parse::<u32>().ok(),
    }?;
    Some(n * mult)
}

/// Finds the best file for each of `names` (icon names without extension). Reads each theme folder once (up to three
/// levels deep, only the `apps` context), keeping just the names asked for, so a large theme costs one directory walk
/// and no memory beyond the answers. Names found nowhere are absent from the result.
pub fn lookup(names: &HashSet<String>, theme: &Theme, want: u32) -> HashMap<String, PathBuf> {
    let mut found: HashMap<String, PathBuf> = HashMap::new();
    if names.is_empty() {
        return found;
    }
    for t in &theme.themes {
        // Best candidate per name in this theme.
        let mut best: HashMap<&str, ((u8, u32), PathBuf)> = HashMap::new();
        for base in &theme.bases {
            let root = base.join(t);
            walk_theme(&root, &mut |path: &Path, size: Option<u32>| {
                let (Some(stem), Some(ext)) = (path.file_stem().and_then(|s| s.to_str()), path.extension().and_then(|e| e.to_str())) else { return };
                let svg = ext.eq_ignore_ascii_case("svg");
                if !svg && !ext.eq_ignore_ascii_case("png") {
                    return;
                }
                let Some(name) = names.get(stem) else { return };
                if found.contains_key(name.as_str()) {
                    return;
                }
                let r = rank(size, svg, want);
                match best.get(name.as_str()) {
                    Some((old, _)) if *old <= r => {}
                    _ => {
                        best.insert(name.as_str(), (r, path.to_path_buf()));
                    }
                }
            });
        }
        for (n, (_, p)) in best {
            found.insert(n.to_string(), p);
        }
        if found.len() == names.len() {
            return found;
        }
    }
    for dir in &theme.pixmaps {
        let Ok(rd) = std::fs::read_dir(dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if !is_image(&p) {
                continue;
            }
            let Some(stem) = p.file_stem().and_then(|s| s.to_str()) else { continue };
            if let Some(name) = names.get(stem) {
                // PNG beats SVG only if nothing was found yet; pixmaps rarely carry both.
                found.entry(name.clone()).or_insert(p);
            }
        }
    }
    found
}

/// Calls `f(file, size)` for every file under `root` inside an `apps` context folder, three levels deep at most
/// (`48x48/apps/x.png`, `apps/48/x.svg`, `scalable/apps/x.svg`).
fn walk_theme(root: &Path, f: &mut dyn FnMut(&Path, Option<u32>)) {
    fn go(dir: &Path, depth: u8, size: Option<u32>, apps: bool, f: &mut dyn FnMut(&Path, Option<u32>)) {
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let Ok(ft) = e.file_type() else { continue };
            let p = e.path();
            // Theme folders are often symlinks (hicolor sizes, Papirus variants): follow them.
            let is_dir = ft.is_dir() || (ft.is_symlink() && p.is_dir());
            if is_dir {
                if depth == 0 {
                    continue;
                }
                let name = e.file_name();
                let n = name.to_string_lossy();
                let s = folder_size(&n).or(size);
                let a = apps || n == "apps";
                // Only folders that are a size, `scalable`, or the apps context lead to app icons.
                if a || folder_size(&n).is_some() || n == "scalable" || n.starts_with("scalable") {
                    go(&p, depth - 1, s, a, f);
                }
            } else if apps {
                f(&p, size);
            }
        }
    }
    go(root, 3, None, false, f);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::temp_dir;
    use crate::model::{Kind, Record};

    fn touch(p: &Path) {
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, b"x").unwrap();
    }

    #[test]
    fn store_logos_pick_the_best_variant() {
        let d = temp_dir("appx");
        std::fs::write(
            d.join("AppxManifest.xml"),
            r#"<Package><Properties><Logo>Assets\StoreLogo.png</Logo></Properties><Applications><Application><uap:VisualElements Square44x44Logo="Assets\AppList.png" /></Application></Applications></Package>"#,
        )
        .unwrap();
        for f in ["AppList.scale-100.png", "AppList.scale-200.png", "AppList.targetsize-48.png", "AppList.targetsize-96_contrast-black.png", "StoreLogo.png"] {
            touch(&d.join("Assets").join(f));
        }
        assert_eq!(appx_logo(&d).unwrap().file_name().unwrap(), "AppList.scale-200.png", "largest scale when no big target size");
        touch(&d.join("Assets/AppList.targetsize-64.png"));
        touch(&d.join("Assets/AppList.targetsize-256_altform-unplated.png"));
        assert_eq!(appx_logo(&d).unwrap().file_name().unwrap(), "AppList.targetsize-256_altform-unplated.png");
        let mut r = Record::new(SourceId::Store, "Pkg_1.0_x64__abc", "Pkg");
        r.install_path = Some(d.clone());
        assert!(matches!(source_of(&app(vec![r]), "windows"), Some(Source::File(_))));
        // Only the package logo: used as it is.
        std::fs::remove_dir_all(d.join("Assets")).unwrap();
        touch(&d.join("Assets/StoreLogo.png"));
        assert_eq!(appx_logo(&d).unwrap().file_name().unwrap(), "StoreLogo.png");
        assert!(appx_logo(&d.join("nowhere")).is_none());
        let _ = std::fs::remove_dir_all(d);
    }

    fn app(records: Vec<Record>) -> App {
        App { key: records[0].key(), name: records[0].name.clone(), description: String::new(), kind: Kind::App, records, protected: false }
    }

    #[test]
    fn display_icon_forms() {
        assert_eq!(parse_display_icon(r#""C:\A\app.exe",0"#), Some((PathBuf::from(r"C:\A\app.exe"), 0)));
        assert_eq!(parse_display_icon(r"C:\A\app.exe,-101"), Some((PathBuf::from(r"C:\A\app.exe"), -101)));
        assert_eq!(parse_display_icon(r"C:\A\icon.ico"), Some((PathBuf::from(r"C:\A\icon.ico"), 0)));
        assert_eq!(parse_display_icon(r"C:\A, B\app.exe"), Some((PathBuf::from(r"C:\A, B\app.exe"), 0)));
        assert_eq!(parse_display_icon("  "), None);
    }

    #[test]
    fn sources_per_system() {
        let mut r = Record::new(SourceId::Pacman, "firefox", "Firefox");
        r.icon = Some("firefox".into());
        assert_eq!(source_of(&app(vec![r.clone()]), "linux"), Some(Source::Named("firefox".into())));
        r.icon = Some("/opt/x/icon.svg".into());
        assert_eq!(source_of(&app(vec![r.clone()]), "linux"), Some(Source::File("/opt/x/icon.svg".into())));
        r.icon = Some("/opt/x/icon.xpm".into());
        assert_eq!(source_of(&app(vec![r.clone()]), "linux"), Some(Source::Named("icon".into())));
        r.icon = Some("code.png".into());
        assert_eq!(source_of(&app(vec![r]), "linux"), Some(Source::Named("code".into())));
        let f = Record::new(SourceId::Flatpak, "org.gnome.Maps", "Maps");
        assert_eq!(source_of(&app(vec![f]), "linux"), Some(Source::Named("org.gnome.Maps".into())));

        let mut w = Record::new(SourceId::Winget, "Mozilla.Firefox", "Firefox");
        w.icon = Some(r#""C:\Program Files\Mozilla Firefox\firefox.exe",0"#.into());
        assert_eq!(source_of(&app(vec![w.clone()]), "windows"), Some(Source::Resource(r"C:\Program Files\Mozilla Firefox\firefox.exe".into(), 0)));
        w.icon = None;
        w.install_path = Some(r"C:\Tools\tool.exe".into());
        assert_eq!(source_of(&app(vec![w.clone()]), "windows"), Some(Source::Resource(r"C:\Tools\tool.exe".into(), 0)));
        w.install_path = Some(r"C:\Tools".into());
        assert_eq!(source_of(&app(vec![w]), "windows"), None, "a folder has no icon: letter tile");

        let mut m = Record::new(SourceId::Bundle, "org.mozilla.firefox", "Firefox");
        m.install_path = Some("/Applications/Firefox.app".into());
        assert_eq!(source_of(&app(vec![m]), "macos"), Some(Source::Bundle("/Applications/Firefox.app".into())));
    }

    #[test]
    fn folder_sizes() {
        assert_eq!(folder_size("48x48"), Some(48));
        assert_eq!(folder_size("48x48@2"), Some(96));
        assert_eq!(folder_size("64"), Some(64));
        assert_eq!(folder_size("scalable"), None);
        assert_eq!(folder_size("apps"), None);
    }

    #[test]
    fn user_theme_from_gtk_then_kde() {
        let d = temp_dir("icons-theme");
        assert_eq!(user_theme(&d), None);
        std::fs::write(d.join("kdeglobals"), "[General]\nTheme=nope\n[Icons]\nTheme=breeze-dark\n").unwrap();
        assert_eq!(user_theme(&d).as_deref(), Some("breeze-dark"));
        touch(&d.join("gtk-3.0/settings.ini"));
        std::fs::write(d.join("gtk-3.0/settings.ini"), "[Settings]\ngtk-theme-name=Adw\ngtk-icon-theme-name = Papirus-Dark\n").unwrap();
        assert_eq!(user_theme(&d).as_deref(), Some("Papirus-Dark"));
    }

    #[test]
    fn theme_order_size_choice_and_pixmaps() {
        let d = temp_dir("icons-lookup");
        let base = d.join("icons");
        // The user's theme inherits Papirus; hicolor is last.
        touch(&base.join("Papirus-Dark/index.theme"));
        std::fs::write(base.join("Papirus-Dark/index.theme"), "[Icon Theme]\nName=Papirus-Dark\nInherits=Papirus,breeze\n").unwrap();
        touch(&base.join("Papirus/64x64/apps/firefox.svg"));
        touch(&base.join("hicolor/48x48/apps/firefox.png"));
        touch(&base.join("hicolor/32x32/apps/gimp.png"));
        touch(&base.join("hicolor/128x128/apps/gimp.png"));
        touch(&base.join("hicolor/256x256/apps/gimp.png"));
        touch(&base.join("hicolor/scalable/apps/gimp.svg"));
        touch(&base.join("hicolor/scalable/apps/inkscape.svg"));
        touch(&base.join("hicolor/16x16/apps/inkscape.png"));
        touch(&base.join("hicolor/48x48/mimetypes/zed.png"));
        touch(&base.join("breeze/apps/48/kate.svg"));
        touch(&d.join("pixmaps/zed.png"));
        let theme = Theme { bases: vec![base.clone()], themes: theme_chain(&[base.clone()], Some("Papirus-Dark")), pixmaps: vec![d.join("pixmaps")] };
        assert_eq!(theme.themes, ["Papirus-Dark", "Papirus", "breeze", "hicolor"]);
        let names: HashSet<String> = ["firefox", "gimp", "inkscape", "kate", "zed", "missing"].map(String::from).into();
        let got = lookup(&names, &theme, 64);
        assert_eq!(got["firefox"], base.join("Papirus/64x64/apps/firefox.svg"), "the user's theme wins over hicolor");
        assert_eq!(got["gimp"], base.join("hicolor/128x128/apps/gimp.png"), "smallest PNG at least the wanted size");
        assert_eq!(got["inkscape"], base.join("hicolor/scalable/apps/inkscape.svg"), "SVG beats a too-small PNG");
        assert_eq!(got["kate"], base.join("breeze/apps/48/kate.svg"));
        assert_eq!(got["zed"], d.join("pixmaps/zed.png"), "only the apps context in themes; pixmaps last");
        assert!(!got.contains_key("missing"));
    }
}
