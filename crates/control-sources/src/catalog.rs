//! Browsing by category (Discover, PLAN §4): the AppStream catalogs that
//! Flatpak remotes and `archlinux-appstream-data` already keep on disk, plus a
//! short list of well-known apps so every OS has something to browse.
//! Nothing here touches the network.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

use control_core::model::{Available, SourceId};
use quick_xml::events::Event;
use quick_xml::Reader;

use crate::ScanCx;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Category {
    Internet,
    Office,
    Graphics,
    AudioVideo,
    Development,
    Games,
    Education,
    Science,
    Utilities,
    System,
}

impl Category {
    pub const ALL: [Category; 10] = [
        Category::Internet,
        Category::Office,
        Category::Graphics,
        Category::AudioVideo,
        Category::Development,
        Category::Games,
        Category::Education,
        Category::Science,
        Category::Utilities,
        Category::System,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::Internet => "Internet",
            Category::Office => "Office",
            Category::Graphics => "Graphics",
            Category::AudioVideo => "Video and audio",
            Category::Development => "Development",
            Category::Games => "Games",
            Category::Education => "Education",
            Category::Science => "Science",
            Category::Utilities => "Utilities",
            Category::System => "System",
        }
    }

    /// A freedesktop main category (Desktop Menu Specification).
    pub fn from_freedesktop(s: &str) -> Option<Category> {
        Some(match s {
            "Network" => Category::Internet,
            "Office" => Category::Office,
            "Graphics" => Category::Graphics,
            "AudioVideo" | "Audio" | "Video" => Category::AudioVideo,
            "Development" => Category::Development,
            "Game" => Category::Games,
            "Education" => Category::Education,
            "Science" => Category::Science,
            "Utility" => Category::Utilities,
            "System" | "Settings" => Category::System,
            _ => return None,
        })
    }
}

/// One app to browse: every source that has it, recommended order applied later.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub name: String,
    pub summary: String,
    pub categories: Vec<Category>,
    pub offers: Vec<Available>,
    /// Flathub's verified-publisher flag.
    pub verified: bool,
    /// Position in the well-known list (lower shows first).
    pub rank: Option<u16>,
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

/// Parses one AppStream catalog (Flatpak remote or distribution) into entries.
/// Only desktop applications are kept; translated names and summaries are skipped.
pub fn parse_appstream(xml: &str, source: SourceId, remote: &str) -> Vec<Entry> {
    let mut r = Reader::from_str(xml);
    let mut out = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut lang = false;
    let mut cur: Option<Comp> = None;
    let mut text = String::new();
    let mut key = String::new();
    #[derive(Default)]
    struct Comp {
        id: String,
        name: String,
        summary: String,
        pkg: String,
        bundle: String,
        cats: Vec<String>,
        verified: bool,
    }
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let n = String::from_utf8_lossy(e.local_name().as_ref()).to_string();
                let attr = |k: &[u8]| e.attributes().flatten().find(|a| a.key.as_ref() == k).map(|a| String::from_utf8_lossy(&a.value).to_string());
                if n == "component" && stack.len() == 1 {
                    let t = attr(b"type").unwrap_or_default();
                    cur = matches!(t.as_str(), "desktop-application" | "desktop").then(Comp::default);
                }
                lang = attr(b"xml:lang").is_some();
                if n == "value" {
                    key = attr(b"key").unwrap_or_default();
                }
                if n == "bundle" && attr(b"type").as_deref() != Some("flatpak") {
                    lang = true;
                }
                text.clear();
                stack.push(n);
            }
            Ok(Event::Empty(_)) => {}
            Ok(Event::Text(t)) => {
                if let Ok(s) = t.decode() {
                    text.push_str(&s);
                }
            }
            Ok(Event::GeneralRef(g)) => {
                if let Ok(Some(c)) = g.resolve_char_ref() {
                    text.push(c);
                } else {
                    text.push_str(match g.decode().as_deref() {
                        Ok("amp") => "&",
                        Ok("lt") => "<",
                        Ok("gt") => ">",
                        Ok("quot") => "\"",
                        Ok("apos") => "'",
                        _ => "",
                    });
                }
            }
            Ok(Event::End(_)) => {
                let n = stack.pop().unwrap_or_default();
                let depth = stack.len();
                if let Some(c) = cur.as_mut() {
                    let t = text.trim().to_string();
                    match (n.as_str(), depth) {
                        ("id", 2) => c.id = t,
                        ("name", 2) if !lang && c.name.is_empty() => c.name = t,
                        ("summary", 2) if !lang && c.summary.is_empty() => c.summary = t,
                        ("pkgname", 2) => c.pkg = t,
                        ("bundle", 2) if !lang => c.bundle = t,
                        ("category", 3) => c.cats.push(t),
                        ("value", _) if key == "flathub::verification::verified" => c.verified = t == "true",
                        _ => {}
                    }
                }
                lang = false;
                text.clear();
                if n == "component" && depth == 1 {
                    if let Some(c) = cur.take() {
                        let id = match source {
                            SourceId::Flatpak => {
                                c.bundle.split('/').nth(1).map(str::to_string).unwrap_or_else(|| c.id.trim_end_matches(".desktop").to_string())
                            }
                            _ => c.pkg.clone(),
                        };
                        if id.is_empty() || c.name.is_empty() {
                            continue;
                        }
                        let mut cats: Vec<Category> = c.cats.iter().filter_map(|x| Category::from_freedesktop(x)).collect();
                        cats.sort();
                        cats.dedup();
                        let mut extra = BTreeMap::new();
                        if source == SourceId::Flatpak {
                            extra.insert("remote".to_string(), remote.to_string());
                        }
                        out.push(Entry {
                            name: c.name.clone(),
                            summary: c.summary.clone(),
                            categories: cats,
                            offers: vec![Available { source, id, name: c.name, version: String::new(), description: c.summary, size: None, extra }],
                            verified: c.verified,
                            rank: None,
                        });
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// Well-known apps: (name, summary, category, where it exists: l=Linux, w=Windows, m=macOS).
pub const WELL_KNOWN: &[(&str, &str, Category, &str)] = &[
    ("Firefox", "Web browser from Mozilla", Category::Internet, "lwm"),
    ("Google Chrome", "Web browser from Google", Category::Internet, "lwm"),
    ("Brave", "Web browser that blocks ads and trackers", Category::Internet, "lwm"),
    ("Thunderbird", "Email, calendar and contacts", Category::Internet, "lwm"),
    ("Discord", "Voice, video and text chat", Category::Internet, "lwm"),
    ("Telegram Desktop", "Messaging app", Category::Internet, "lwm"),
    ("Signal Desktop", "Private messaging", Category::Internet, "lwm"),
    ("Slack", "Team chat", Category::Internet, "lwm"),
    ("Zoom", "Video meetings", Category::Internet, "lwm"),
    ("qBittorrent", "BitTorrent client", Category::Internet, "lwm"),
    ("VLC", "Plays almost any video or audio file", Category::AudioVideo, "lwm"),
    ("OBS Studio", "Screen recording and live streaming", Category::AudioVideo, "lwm"),
    ("Spotify", "Music streaming", Category::AudioVideo, "lwm"),
    ("Audacity", "Audio recording and editing", Category::AudioVideo, "lwm"),
    ("Kdenlive", "Video editor", Category::AudioVideo, "lwm"),
    ("HandBrake", "Video converter", Category::AudioVideo, "lwm"),
    ("mpv", "Minimal video player", Category::AudioVideo, "lwm"),
    ("GIMP", "Image editor", Category::Graphics, "lwm"),
    ("Inkscape", "Vector graphics editor", Category::Graphics, "lwm"),
    ("Krita", "Digital painting", Category::Graphics, "lwm"),
    ("Blender", "3D creation suite", Category::Graphics, "lwm"),
    ("darktable", "Photo workflow and raw developer", Category::Graphics, "lwm"),
    ("LibreOffice", "Office suite: documents, spreadsheets, slides", Category::Office, "lwm"),
    ("ONLYOFFICE", "Office suite compatible with Microsoft formats", Category::Office, "lwm"),
    ("Obsidian", "Notes in Markdown files", Category::Office, "lwm"),
    ("Joplin", "Notes and to-dos", Category::Office, "lwm"),
    ("Zotero", "Collects and cites research sources", Category::Office, "lwm"),
    ("Visual Studio Code", "Code editor from Microsoft", Category::Development, "lwm"),
    ("Zed", "Fast collaborative code editor", Category::Development, "lwm"),
    ("GitHub Desktop", "Git with a window", Category::Development, "wm"),
    ("Android Studio", "Android app development", Category::Development, "lwm"),
    ("Steam", "Games store and launcher", Category::Games, "lwm"),
    ("Lutris", "Games launcher for every store", Category::Games, "l"),
    ("Heroic Games Launcher", "Epic, GOG and Amazon games", Category::Games, "lwm"),
    ("RetroArch", "Emulators in one frontend", Category::Games, "lwm"),
    ("Prism Launcher", "Minecraft instances", Category::Games, "lwm"),
    ("Anki", "Flash cards that adapt to you", Category::Education, "lwm"),
    ("GeoGebra", "Interactive maths", Category::Education, "lwm"),
    ("Stellarium", "Planetarium", Category::Science, "lwm"),
    ("QGIS", "Maps and geographic data", Category::Science, "lwm"),
    ("KeePassXC", "Password manager", Category::Utilities, "lwm"),
    ("Bitwarden", "Password manager that syncs", Category::Utilities, "lwm"),
    ("7-Zip", "File archiver", Category::Utilities, "w"),
    ("Flameshot", "Screenshots with annotations", Category::Utilities, "lw"),
    ("Syncthing", "Syncs folders between your devices", Category::Utilities, "lwm"),
    ("PowerToys", "Windows power-user tools", Category::System, "w"),
    ("Everything", "Finds files by name instantly", Category::System, "w"),
    ("Rectangle", "Window snapping with keys", Category::System, "m"),
];

fn os_letter(os: &str) -> char {
    match os {
        "windows" => 'w',
        "macos" => 'm',
        _ => 'l',
    }
}

/// Merges catalog entries by name, ranks well-known apps first, and adds the
/// well-known apps the catalogs don't list (with no offers: Discover searches for them).
pub fn merge(os: &str, lists: Vec<Vec<Entry>>) -> Vec<Entry> {
    let mut by: BTreeMap<String, Entry> = BTreeMap::new();
    for e in lists.into_iter().flatten() {
        match by.get_mut(&norm(&e.name)) {
            Some(x) => {
                for o in e.offers {
                    if !x.offers.iter().any(|y| y.source == o.source && y.id == o.id) {
                        x.offers.push(o);
                    }
                }
                x.verified |= e.verified;
                for c in e.categories {
                    if !x.categories.contains(&c) {
                        x.categories.push(c);
                    }
                }
                if x.summary.is_empty() {
                    x.summary = e.summary;
                }
            }
            None => {
                by.insert(norm(&e.name), e);
            }
        }
    }
    let letter = os_letter(os);
    for (i, (name, summary, cat, oses)) in WELL_KNOWN.iter().enumerate() {
        if !oses.contains(letter) {
            continue;
        }
        let k = norm(name);
        let hit = by
            .iter()
            .find(|(n, e)| **n == k || e.offers.iter().any(|o| norm(&o.id) == k || o.id.rsplit('.').next().is_some_and(|last| norm(last) == k)))
            .map(|(n, _)| n.clone());
        if let Some(h) = hit {
            if let Some(e) = by.get_mut(&h) {
                e.name = name.to_string();
                e.rank = Some(i as u16);
                if !e.categories.contains(cat) {
                    e.categories.push(*cat);
                }
            }
            continue;
        }
        let e = by.entry(k).or_insert_with(|| Entry {
            name: name.to_string(),
            summary: summary.to_string(),
            categories: vec![*cat],
            offers: Vec::new(),
            verified: false,
            rank: None,
        });
        e.rank = Some(i as u16);
        if !e.categories.contains(cat) {
            e.categories.push(*cat);
        }
    }
    let mut v: Vec<Entry> = by.into_values().collect();
    v.sort_by(|a, b| {
        a.rank
            .unwrap_or(u16::MAX)
            .cmp(&b.rank.unwrap_or(u16::MAX))
            .then(b.verified.cmp(&a.verified))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    v
}

fn read_maybe_gz(p: &Path) -> Option<String> {
    let bytes = std::fs::read(p).ok()?;
    if p.extension().is_some_and(|e| e == "gz") {
        let mut s = String::new();
        flate2::read::GzDecoder::new(&bytes[..]).read_to_string(&mut s).ok()?;
        Some(s)
    } else {
        String::from_utf8(bytes).ok()
    }
}

/// `<dir>/<remote>/<arch>/active/appstream.xml[.gz]` for each Flatpak remote.
fn flatpak_catalogs(dir: &Path) -> Vec<(String, PathBuf)> {
    let arch = std::env::consts::ARCH;
    let Ok(rd) = std::fs::read_dir(dir) else { return Vec::new() };
    let mut out = Vec::new();
    for r in rd.flatten() {
        let remote = r.file_name().to_string_lossy().to_string();
        let active = r.path().join(arch).join("active");
        for f in ["appstream.xml.gz", "appstream.xml"] {
            let p = active.join(f);
            if p.is_file() {
                out.push((remote.clone(), p));
                break;
            }
        }
    }
    out
}

/// Everything to browse on this computer.
pub fn load(cx: &ScanCx) -> Vec<Entry> {
    let mut lists = Vec::new();
    if cx.os == "linux" {
        let mut seen = std::collections::BTreeSet::new();
        for dir in [cx.data_home.join("flatpak/appstream"), cx.sys("/var/lib/flatpak/appstream")] {
            for (remote, p) in flatpak_catalogs(&dir) {
                if !seen.insert(remote.clone()) {
                    continue;
                }
                if let Some(x) = read_maybe_gz(&p) {
                    lists.push(parse_appstream(&x, SourceId::Flatpak, &remote));
                }
            }
        }
        if cx.runner.exists("pacman") {
            for dir in ["/usr/share/swcatalog/xml", "/usr/share/app-info/xmls"] {
                let Ok(rd) = std::fs::read_dir(cx.sys(dir)) else { continue };
                for f in rd.flatten() {
                    if let Some(x) = read_maybe_gz(&f.path()) {
                        lists.push(parse_appstream(&x, SourceId::Pacman, ""));
                    }
                }
            }
        }
    }
    merge(cx.os, lists)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    #[test]
    fn flathub_catalog() {
        let v = parse_appstream(&fixture("appstream/flathub-x86_64.xml"), SourceId::Flatpak, "flathub");
        let names: Vec<&str> = v.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Firefox", "GNU Image Manipulation Program", "OBS Studio", "VLC", "Discord", "Protontricks"]);
        // Runtimes aren't apps.
        assert!(!v.iter().any(|e| e.offers[0].id.starts_with("org.freedesktop.Platform")));
        let ff = v.iter().find(|e| e.name == "Firefox").unwrap();
        assert_eq!(ff.summary, "Fast, Private & Safe Web Browser");
        assert_eq!(ff.categories, vec![Category::Internet]);
        assert!(ff.verified);
        assert_eq!(ff.offers[0].id, "org.mozilla.firefox");
        assert_eq!(ff.offers[0].extra.get("remote").map(String::as_str), Some("flathub"));
        let gimp = v.iter().find(|e| e.offers[0].id == "org.gimp.GIMP").unwrap();
        assert_eq!(gimp.categories, vec![Category::Graphics]);
    }

    #[test]
    fn translations_skipped() {
        // Verbatim from Flathub's appstream.xml (2026-12).
        let x = r#"<?xml version="1.0" encoding="UTF-8"?>
<components version="0.8" origin="flatpak">
  <component type="desktop-application">
    <id>ai.jan.Jan</id>
    <name>Jan</name>
    <summary>Private offline AI assistant</summary>
    <summary xml:lang="pl">Prywatny asystent SI działający bez dostępu do sieci</summary>
    <project_license>Apache-2.0</project_license>
    <developer>
      <name>Menlo Research Pte. Ltd.</name>
    </developer>
    <bundle type="flatpak" runtime="org.gnome.Platform/x86_64/51" sdk="org.gnome.Sdk/x86_64/51">app/ai.jan.Jan/x86_64/stable</bundle>
  </component>
</components>"#;
        let v = parse_appstream(x, SourceId::Flatpak, "flathub");
        assert_eq!(v.len(), 1);
        assert_eq!((v[0].name.as_str(), v[0].summary.as_str(), v[0].offers[0].id.as_str()), ("Jan", "Private offline AI assistant", "ai.jan.Jan"));
    }

    #[test]
    fn arch_catalog() {
        let v = parse_appstream(&fixture("appstream/arch-extra-20261017.xml"), SourceId::Pacman, "");
        let gimp = v.iter().find(|e| e.offers[0].id == "gimp").expect("gimp");
        assert_eq!(gimp.name, "GNU Image Manipulation Program");
        assert!(gimp.categories.contains(&Category::Graphics));
        assert!(v.iter().any(|e| e.offers[0].id == "obs-studio"));
        assert!(v.iter().all(|e| !e.name.is_empty() && !e.offers[0].id.is_empty()));
    }

    #[test]
    fn merged_by_name_and_ranked() {
        let fh = parse_appstream(&fixture("appstream/flathub-x86_64.xml"), SourceId::Flatpak, "flathub");
        let arch = parse_appstream(&fixture("appstream/arch-extra-20261017.xml"), SourceId::Pacman, "");
        let v = merge("linux", vec![fh, arch]);
        assert_eq!(v[0].name, "Firefox");
        let ff = &v[0];
        assert!(ff.offers.iter().any(|o| o.source == SourceId::Flatpak) && ff.offers.iter().any(|o| o.source == SourceId::Pacman), "{:?}", ff.offers);
        // A well-known app is found by its package id and shown by its short name.
        let gimp = v.iter().find(|e| e.name == "GIMP").expect("GIMP");
        assert_eq!(gimp.offers.len(), 2);
        assert_eq!(v.iter().filter(|e| e.name.contains("Image Manipulation")).count(), 0);
        // Well-known apps the catalogs lack are still listed, to be searched for.
        assert!(v.iter().any(|e| e.name == "Brave" && e.offers.is_empty()));
        // Windows-only ones aren't on Linux.
        assert!(!v.iter().any(|e| e.name == "PowerToys"));
        let w = merge("windows", Vec::new());
        assert!(w.iter().any(|e| e.name == "PowerToys") && !w.iter().any(|e| e.name == "Lutris"));
    }
}
