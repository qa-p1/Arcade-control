//! macOS parsers: Homebrew's JSON, `mas` text, `pkgutil` plists and lists,
//! app bundles' Info.plist and Sparkle appcasts.

use std::path::PathBuf;

use control_core::model::{Available, Kind, Record, SourceId, Update};

fn arr<'a>(v: &'a serde_json::Value, k: &str) -> &'a [serde_json::Value] {
    v.get(k).and_then(|x| x.as_array()).map(Vec::as_slice).unwrap_or(&[])
}

fn s<'a>(v: &'a serde_json::Value, k: &str) -> &'a str {
    v.get(k).and_then(|x| x.as_str()).unwrap_or("")
}

/// `brew info --json=v2 --installed`.
pub fn brew_info(json: &str) -> Result<Vec<Record>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("brew info: {e}"))?;
    let mut out = Vec::new();
    for f in arr(&v, "formulae") {
        let inst = arr(f, "installed").first().cloned().unwrap_or_default();
        let mut r = Record::new(SourceId::Brew, s(f, "name"), s(f, "name")).with_version(s(&inst, "version")).with_kind(Kind::Cli);
        r.description = s(f, "desc").into();
        r.installed = inst.get("time").and_then(|t| t.as_i64());
        r.scope = Some("user".into());
        if inst.get("installed_on_request").and_then(|b| b.as_bool()) == Some(false) {
            r.extra.insert("dependency".into(), "1".into());
        }
        let deps: Vec<&str> = arr(f, "dependencies").iter().filter_map(|d| d.as_str()).collect();
        if !deps.is_empty() {
            r.extra.insert("depends".into(), deps.join(" "));
        }
        out.push(r);
    }
    for c in arr(&v, "casks") {
        let name = arr(c, "name").first().and_then(|n| n.as_str()).unwrap_or(s(c, "token"));
        let mut r = Record::new(SourceId::Cask, s(c, "token"), name).with_version(s(c, "installed"));
        r.description = s(c, "desc").into();
        r.installed = c.get("installed_time").and_then(|t| t.as_i64());
        r.scope = Some("user".into());
        let mut zap = Vec::new();
        for a in arr(c, "artifacts") {
            if let Some(app) = a.get("app").and_then(|x| x.as_array()).and_then(|x| x.first()).and_then(|x| x.as_str()) {
                r.install_path = Some(PathBuf::from(format!("/Applications/{app}")));
                r.kind = Kind::App;
            }
            for z in a.get("zap").and_then(|x| x.as_array()).map(Vec::as_slice).unwrap_or(&[]) {
                zap.extend(arr(z, "trash").iter().filter_map(|t| t.as_str()).map(String::from));
            }
        }
        if r.install_path.is_none() {
            r.kind = Kind::Cli;
        }
        if !zap.is_empty() {
            r.extra.insert("zap".into(), zap.join("\n"));
        }
        out.push(r);
    }
    Ok(out)
}

/// `brew outdated --json=v2`.
pub fn brew_outdated(json: &str) -> Result<Vec<Update>, String> {
    let v: serde_json::Value = serde_json::from_str(json).map_err(|e| format!("brew outdated: {e}"))?;
    let mut out = Vec::new();
    for (key, src) in [("formulae", SourceId::Brew), ("casks", SourceId::Cask)] {
        for f in arr(&v, key) {
            if f.get("pinned").and_then(|p| p.as_bool()) == Some(true) {
                continue;
            }
            let from = arr(f, "installed_versions").last().and_then(|x| x.as_str()).unwrap_or("");
            out.push(Update {
                source: src,
                id: s(f, "name").into(),
                name: s(f, "name").into(),
                from: from.into(),
                to: s(f, "current_version").into(),
                extra: Default::default(),
            });
        }
    }
    Ok(out)
}

/// `brew search` text: "==> Formulae" / "==> Casks" sections of names.
pub fn brew_search(text: &str) -> Vec<Available> {
    let mut src = SourceId::Brew;
    let mut out = Vec::new();
    for l in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        match l {
            "==> Formulae" => src = SourceId::Brew,
            "==> Casks" => src = SourceId::Cask,
            _ if l.starts_with("==>") || l.starts_with("If you meant") => {}
            _ => {
                let n = l.trim_end_matches(" ✔");
                out.push(Available { source: src, id: n.into(), name: n.into(), ..Default::default() });
            }
        }
    }
    out
}

/// "  904280696  Things 3        (3.22)" → (id, name, version).
fn mas_line(l: &str) -> Option<(String, String, String)> {
    let l = l.trim();
    let (id, rest) = l.split_once(char::is_whitespace)?;
    id.parse::<u64>().ok()?;
    let rest = rest.trim();
    let open = rest.rfind('(')?;
    Some((id.into(), rest[..open].trim().into(), rest[open + 1..].trim_end_matches(')').trim().into()))
}

pub fn mas_list(text: &str) -> Vec<Record> {
    text.lines()
        .filter_map(mas_line)
        .map(|(id, name, ver)| {
            let mut r = Record::new(SourceId::Mas, &id, &name).with_version(ver);
            r.install_path = Some(PathBuf::from(format!("/Applications/{name}.app")));
            r.scope = Some("system".into());
            r
        })
        .collect()
}

/// "904280696 Things 3 (3.22 -> 3.22.1)".
pub fn mas_outdated(text: &str) -> Vec<Update> {
    text.lines()
        .filter_map(mas_line)
        .filter_map(|(id, name, v)| {
            let (from, to) = v.split_once("->")?;
            Some(Update { source: SourceId::Mas, id, name, from: from.trim().into(), to: to.trim().into(), extra: Default::default() })
        })
        .collect()
}

pub fn mas_search(text: &str) -> Vec<Available> {
    text.lines().filter_map(mas_line).map(|(id, name, version)| Available { source: SourceId::Mas, id, name, version, ..Default::default() }).collect()
}

/// `pkgutil --pkg-info-plist`: (version, install location, install time).
pub fn pkg_info(xml: &str) -> Result<(String, String, Option<i64>), String> {
    let v: plist::Value = plist::from_bytes(xml.as_bytes()).map_err(|e| format!("pkgutil: {e}"))?;
    let d = v.as_dictionary().ok_or("pkgutil: not a dictionary")?;
    let get = |k: &str| d.get(k).and_then(|x| x.as_string()).unwrap_or("").to_string();
    let time = d.get("install-time").and_then(|x| x.as_signed_integer().or_else(|| x.as_unsigned_integer().map(|u| u as i64)));
    // `install-location` is relative to `volume` ("usr/local/x" on "/"), as pkgbuild's --install-location leaves it.
    let volume = get("volume");
    let volume = if volume.is_empty() { "/".to_string() } else { volume };
    let loc = get("install-location");
    let loc = format!("{}/{}", volume.trim_end_matches('/'), loc.trim_start_matches('/'));
    let loc = if loc.len() > 1 { loc.trim_end_matches('/').to_string() } else { loc };
    Ok((get("pkg-version"), loc, time))
}

/// `pkgutil --only-files --files <id>` joined to the install location.
pub fn pkg_files(text: &str, location: &str) -> Vec<String> {
    let base = if location.is_empty() { "/" } else { location };
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| format!("{}/{}", base.trim_end_matches('/'), l.trim_start_matches('/'))).collect()
}

/// What a bundle's Info.plist says about it.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct BundleInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub feed: Option<String>,
    pub ui_element: bool,
}

pub fn bundle_info(bytes: &[u8]) -> Result<BundleInfo, String> {
    let v: plist::Value = plist::from_bytes(bytes).map_err(|e| format!("Info.plist: {e}"))?;
    let d = v.as_dictionary().ok_or("Info.plist: not a dictionary")?;
    let get = |k: &str| d.get(k).and_then(|x| x.as_string()).map(str::to_string);
    Ok(BundleInfo {
        id: get("CFBundleIdentifier").unwrap_or_default(),
        name: get("CFBundleDisplayName").or_else(|| get("CFBundleName")).unwrap_or_default(),
        version: get("CFBundleShortVersionString").or_else(|| get("CFBundleVersion")).unwrap_or_default(),
        feed: get("SUFeedURL").filter(|u| u.starts_with("https://")),
        ui_element: d.get("LSUIElement").map(|x| x.as_boolean() == Some(true) || x.as_string() == Some("1")).unwrap_or(false),
    })
}

/// The newest `sparkle:shortVersionString` (or `sparkle:version`) in an appcast.
pub fn sparkle_latest(xml: &str) -> Option<String> {
    let mut best: Option<String> = None;
    for item in xml.split("<item").skip(1) {
        let v = attr_or_tag(item, "sparkle:shortVersionString").or_else(|| attr_or_tag(item, "sparkle:version"));
        if let Some(v) = v {
            if best.as_deref().map(|b| super::version_cmp(&v, b).is_gt()).unwrap_or(true) {
                best = Some(v);
            }
        }
    }
    best
}

fn attr_or_tag(item: &str, key: &str) -> Option<String> {
    if let Some(i) = item.find(&format!("<{key}>")) {
        let rest = &item[i + key.len() + 2..];
        return rest.find('<').map(|e| rest[..e].trim().to_string());
    }
    let i = item.find(&format!("{key}=\""))?;
    let rest = &item[i + key.len() + 2..];
    rest.find('"').map(|e| rest[..e].to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;
    use std::path::Path;

    #[test]
    fn brew() {
        let r = brew_info(&fixture("brew/4.6/info-installed.json")).unwrap();
        assert_eq!(r.len(), 4);
        assert_eq!((r[0].id.as_str(), r[0].version.as_str(), r[0].kind), ("ripgrep", "14.1.1", Kind::Cli));
        assert_eq!(r[1].extra("dependency"), Some("1"));
        assert_eq!(r[2].source, SourceId::Cask);
        assert_eq!(r[2].install_path.as_deref(), Some(Path::new("/Applications/Discord.app")));
        assert!(r[2].extra("zap").unwrap().contains("com.hnc.Discord"));
        let u = brew_outdated(&fixture("brew/4.6/outdated.json")).unwrap();
        assert_eq!(u.len(), 2);
        assert_eq!((u[1].source, u[1].to.as_str()), (SourceId::Cask, "0.0.365"));
        let s = brew_search("==> Formulae\nobsidian-cli\n\n==> Casks\nobsidian ✔\n");
        assert_eq!(s[1].source, SourceId::Cask);
        assert_eq!(s[1].id, "obsidian");
    }

    #[test]
    fn mas() {
        let l = mas_list(&fixture("mas/2.2/list.txt"));
        assert_eq!(l.len(), 2);
        assert_eq!((l[1].name.as_str(), l[1].version.as_str()), ("Microsoft Remote Desktop", "10.9.10"));
        let o = mas_outdated(&fixture("mas/2.2/outdated.txt"));
        assert_eq!((o[0].from.as_str(), o[0].to.as_str()), ("3.22", "3.22.1"));
        assert_eq!(mas_search(&fixture("mas/2.2/search-things.txt")).len(), 2);
    }

    #[test]
    fn pkgutil() {
        let (v, loc, t) = pkg_info(&fixture("pkgutil/info-vendor.plist")).unwrap();
        assert_eq!((v.as_str(), loc.as_str(), t), ("2.3.1", "/", Some(1756000000)));
        let f = pkg_files(&fixture("pkgutil/files-vendor.txt"), &loc);
        assert_eq!(f[3], "/usr/local/bin/vendortool");
        // pkgbuild --install-location /usr/local/arcade-livepkg: pkgutil reports it without the leading slash
        // (recorded on macOS 15 in CI, where the removal then named relative paths).
        let (_, loc, _) = pkg_info(&fixture("pkgutil/info-relative.plist")).unwrap();
        assert_eq!(loc, "/usr/local/arcade-livepkg");
        assert_eq!(pkg_files("bin/arcade-livepkg\n", &loc), vec!["/usr/local/arcade-livepkg/bin/arcade-livepkg"]);
    }

    #[test]
    fn bundles_and_sparkle() {
        let xml = r#"<?xml version="1.0"?><plist version="1.0"><dict><key>CFBundleIdentifier</key><string>com.vendor.Tool</string><key>CFBundleName</key><string>Tool</string><key>CFBundleShortVersionString</key><string>2.0</string><key>SUFeedURL</key><string>https://tool.example/appcast.xml</string></dict></plist>"#;
        let b = bundle_info(xml.as_bytes()).unwrap();
        assert_eq!((b.id.as_str(), b.name.as_str(), b.version.as_str()), ("com.vendor.Tool", "Tool", "2.0"));
        assert_eq!(b.feed.as_deref(), Some("https://tool.example/appcast.xml"));
        let cast = r#"<rss><channel><item><enclosure sparkle:shortVersionString="2.0" /></item><item><sparkle:shortVersionString>2.1.3</sparkle:shortVersionString></item></channel></rss>"#;
        assert_eq!(sparkle_latest(cast).as_deref(), Some("2.1.3"));
    }
}
