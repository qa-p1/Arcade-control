//! pacman, checkupdates, Flatpak, snapd and AUR RPC output.

use std::collections::BTreeMap;

use control_core::model::{Available, SourceId, Update};
use control_core::text::parse_size;
use serde_json::Value;

/// One `pacman -Qi` / `-Si` block.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PacInfo {
    pub name: String,
    pub version: String,
    pub description: String,
    pub url: String,
    pub depends: Vec<String>,
    pub required_by: Vec<String>,
    pub groups: Vec<String>,
    pub size: Option<u64>,
    pub installed: Option<i64>,
    pub explicit: bool,
}

fn list_field(v: &str) -> Vec<String> {
    if v.trim() == "None" {
        return Vec::new();
    }
    v.split_whitespace().map(|s| s.to_string()).collect()
}

/// `pacman -Qi` (all packages, or some) with `LC_ALL=C`.
pub fn pacman_qi(text: &str) -> Vec<PacInfo> {
    let mut out = Vec::new();
    let mut cur: Option<PacInfo> = None;
    let mut last_key = String::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            if let Some(c) = cur.take() {
                out.push(c);
            }
            continue;
        }
        let (key, val) = if line.starts_with(' ') {
            (last_key.clone(), line.trim().to_string())
        } else if let Some((k, v)) = line.split_once(" : ").or_else(|| line.split_once(':')) {
            last_key = k.trim().to_string();
            (last_key.clone(), v.trim().to_string())
        } else {
            continue;
        };
        let c = cur.get_or_insert_with(PacInfo::default);
        match key.as_str() {
            "Name" => c.name = val,
            "Version" => c.version = val,
            "Description" => c.description = val,
            "URL" => c.url = val,
            "Depends On" => c.depends.extend(list_field(&val)),
            "Required By" => c.required_by.extend(list_field(&val)),
            "Groups" => c.groups.extend(list_field(&val)),
            "Installed Size" => c.size = parse_size(&val),
            "Install Date" => c.installed = super::parse_date(&val),
            "Install Reason" => c.explicit = val.starts_with("Explicitly"),
            _ => {}
        }
    }
    if let Some(c) = cur {
        out.push(c);
    }
    out.retain(|p| !p.name.is_empty());
    out
}

/// `pacman -Qm` / `-Qq` style "name version" lines.
pub fn name_version_lines(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?.to_string(), w.next().unwrap_or("").to_string()))
        })
        .collect()
}

/// `pacman -Qo FILE…`: "FILE is owned by PKG VER" → (file, pkg).
pub fn pacman_qo(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let (file, rest) = l.split_once(" is owned by ")?;
            Some((file.trim().to_string(), rest.split_whitespace().next()?.to_string()))
        })
        .collect()
}

/// `pacman -Ss QUERY`.
pub fn pacman_ss(text: &str) -> Vec<Available> {
    let mut out: Vec<Available> = Vec::new();
    for line in text.lines() {
        if line.starts_with("    ") || line.starts_with('\t') {
            if let Some(last) = out.last_mut() {
                last.description = line.trim().to_string();
            }
            continue;
        }
        let mut w = line.split_whitespace();
        let (Some(repo_name), Some(ver)) = (w.next(), w.next()) else { continue };
        let Some((repo, name)) = repo_name.split_once('/') else { continue };
        let mut a = Available { source: SourceId::Pacman, id: name.into(), name: name.into(), version: ver.into(), ..Default::default() };
        a.extra.insert("repo".into(), repo.into());
        if line.contains("[installed") {
            a.extra.insert("installed".into(), "1".into());
        }
        out.push(a);
    }
    out
}

/// `--print-format '%n %v %s'`: (name, version, size).
pub fn pacman_print(text: &str) -> Vec<(String, String, Option<u64>)> {
    text.lines()
        .filter_map(|l| {
            let mut w = l.split_whitespace();
            let n = w.next()?;
            if n.starts_with("::") || n.starts_with("warning") || n.starts_with("error") {
                return None;
            }
            let v = w.next().unwrap_or("").to_string();
            let s = w.next().and_then(|s| s.parse().ok());
            Some((n.to_string(), v, s))
        })
        .collect()
}

/// `checkupdates`: "name old -> new".
pub fn checkupdates(text: &str, source: SourceId) -> Vec<Update> {
    text.lines()
        .filter_map(|l| {
            let w: Vec<&str> = l.split_whitespace().collect();
            if w.len() >= 4 && w[2] == "->" {
                Some(Update { source, id: w[0].into(), name: w[0].into(), from: w[1].into(), to: w[3].into(), extra: BTreeMap::new() })
            } else {
                None
            }
        })
        .collect()
}

/// `flatpak list --columns=application,name,version,branch,installation,origin,size,description`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FlatpakRow {
    pub id: String,
    pub name: String,
    pub version: String,
    pub branch: String,
    pub installation: String,
    pub origin: String,
    pub size: Option<u64>,
    pub description: String,
}

pub fn flatpak_list(text: &str) -> Vec<FlatpakRow> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            if c.len() < 6 {
                return None;
            }
            Some(FlatpakRow {
                id: c[0].trim().into(),
                name: c[1].trim().into(),
                version: c[2].trim().into(),
                branch: c[3].trim().into(),
                installation: c[4].trim().into(),
                origin: c[5].trim().into(),
                size: c.get(6).and_then(|s| parse_size(s)),
                description: c.get(7).map(|s| s.trim().to_string()).unwrap_or_default(),
            })
        })
        .collect()
}

/// `flatpak remote-ls --updates --columns=application,version,branch,origin`.
pub fn flatpak_updates(text: &str, installed: &[FlatpakRow]) -> Vec<Update> {
    text.lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            let id = c.first()?.trim();
            if id.is_empty() {
                return None;
            }
            let inst = installed.iter().find(|r| r.id == id);
            let mut extra = BTreeMap::new();
            if let Some(i) = inst {
                extra.insert("installation".into(), i.installation.clone());
            }
            Some(Update {
                source: SourceId::Flatpak,
                id: id.into(),
                name: inst.map(|i| i.name.clone()).unwrap_or_else(|| id.into()),
                from: inst.map(|i| i.version.clone()).unwrap_or_default(),
                to: c.get(1).map(|s| s.trim().to_string()).unwrap_or_default(),
                extra,
            })
        })
        .collect()
}

/// `flatpak search --columns=name,description,application,version,branch,remotes`.
pub fn flatpak_search(text: &str) -> Vec<Available> {
    text.lines()
        .filter_map(|l| {
            let c: Vec<&str> = l.split('\t').collect();
            if c.len() < 3 || c[2].trim().is_empty() {
                return None;
            }
            let mut a = Available {
                source: SourceId::Flatpak,
                id: c[2].trim().into(),
                name: c[0].trim().into(),
                description: c[1].trim().into(),
                version: c.get(3).map(|s| s.trim().to_string()).unwrap_or_default(),
                ..Default::default()
            };
            if let Some(r) = c.get(5) {
                a.extra.insert("remote".into(), r.split(',').next().unwrap_or("").trim().into());
            }
            Some(a)
        })
        .collect()
}

/// `flatpak info --show-permissions` / `flatpak override --show`: ini groups → key → values.
pub fn flatpak_permissions(text: &str) -> BTreeMap<String, BTreeMap<String, Vec<String>>> {
    let mut out: BTreeMap<String, BTreeMap<String, Vec<String>>> = BTreeMap::new();
    let mut group = String::new();
    for l in text.lines() {
        let l = l.trim();
        if l.starts_with('[') && l.ends_with(']') {
            group = l[1..l.len() - 1].to_string();
            continue;
        }
        if let Some((k, v)) = l.split_once('=') {
            let vals = if group == "Context" { v.split(';').filter(|x| !x.is_empty()).map(String::from).collect() } else { vec![v.to_string()] };
            out.entry(group.clone()).or_default().insert(k.into(), vals);
        }
    }
    out
}

/// snapd `/v2/snaps` → (name, title, version, revision, type, size, summary, publisher, install-date, desktop file).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SnapRow {
    pub name: String,
    pub title: String,
    pub version: String,
    pub revision: String,
    pub kind: String,
    pub size: Option<u64>,
    pub summary: String,
    pub publisher: String,
    pub installed: Option<i64>,
    pub desktop: Option<String>,
    pub confinement: String,
}

fn result(v: &Value) -> Result<&Value, String> {
    if v.get("type").and_then(Value::as_str) == Some("error") {
        return Err(v.pointer("/result/message").and_then(Value::as_str).unwrap_or("snapd error").to_string());
    }
    v.get("result").ok_or_else(|| "no result in snapd answer".to_string())
}

pub fn snap_list(json: &str) -> Result<Vec<SnapRow>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let arr = result(&v)?.as_array().cloned().unwrap_or_default();
    Ok(arr
        .iter()
        .map(|s| {
            let st = |k: &str| s.get(k).and_then(Value::as_str).unwrap_or("").to_string();
            SnapRow {
                name: st("name"),
                title: if st("title").is_empty() { st("name") } else { st("title") },
                version: st("version"),
                revision: st("revision"),
                kind: st("type"),
                size: s.get("installed-size").and_then(Value::as_u64),
                summary: st("summary"),
                publisher: s.pointer("/publisher/display-name").and_then(Value::as_str).unwrap_or("").to_string(),
                installed: s.get("install-date").and_then(Value::as_str).and_then(super::parse_date),
                desktop: s.pointer("/apps/0/desktop-file").and_then(Value::as_str).map(String::from),
                confinement: st("confinement"),
            }
        })
        .collect())
}

/// snapd `/v2/find?select=refresh`.
pub fn snap_refresh(json: &str, installed: &[SnapRow]) -> Result<Vec<Update>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let arr = result(&v)?.as_array().cloned().unwrap_or_default();
    Ok(arr
        .iter()
        .filter_map(|s| {
            let name = s.get("name")?.as_str()?.to_string();
            let from = installed.iter().find(|i| i.name == name).map(|i| i.version.clone()).unwrap_or_default();
            Some(Update {
                source: SourceId::Snap,
                id: name.clone(),
                name: s.get("title").and_then(Value::as_str).unwrap_or(&name).to_string(),
                from,
                to: s.get("version").and_then(Value::as_str).unwrap_or("").to_string(),
                extra: BTreeMap::new(),
            })
        })
        .collect())
}

/// snapd `/v2/find?q=`.
pub fn snap_find(json: &str) -> Result<Vec<Available>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let arr = result(&v)?.as_array().cloned().unwrap_or_default();
    Ok(arr
        .iter()
        .filter_map(|s| {
            let name = s.get("name")?.as_str()?.to_string();
            let mut a = Available {
                source: SourceId::Snap,
                id: name.clone(),
                name: s.get("title").and_then(Value::as_str).filter(|t| !t.is_empty()).unwrap_or(&name).to_string(),
                version: s.get("version").and_then(Value::as_str).unwrap_or("").into(),
                description: s.get("summary").and_then(Value::as_str).unwrap_or("").into(),
                size: s.get("download-size").and_then(Value::as_u64),
                ..Default::default()
            };
            if s.get("confinement").and_then(Value::as_str) == Some("classic") {
                a.extra.insert("classic".into(), "1".into());
            }
            Some(a)
        })
        .collect())
}

/// snapd `/v2/connections?snap=NAME&select=all`: (plug, interface, connected slot).
pub fn snap_connections(json: &str) -> Result<Vec<(String, String, Option<String>)>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let plugs = result(&v)?.get("plugs").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(plugs
        .iter()
        .filter_map(|p| {
            let plug = format!("{}:{}", p.get("snap")?.as_str()?, p.get("plug")?.as_str()?);
            let iface = p.get("interface").and_then(Value::as_str).unwrap_or("").to_string();
            let slot = p.pointer("/connections/0").and_then(|c| Some(format!("{}:{}", c.get("snap")?.as_str()?, c.get("slot")?.as_str()?)));
            Some((plug, iface, slot))
        })
        .collect())
}

/// AUR RPC v5 `info` / `search`.
pub fn aur_results(json: &str) -> Result<Vec<Available>, String> {
    let v: Value = serde_json::from_str(json).map_err(|e| e.to_string())?;
    if v.get("type").and_then(Value::as_str) == Some("error") {
        return Err(v.get("error").and_then(Value::as_str).unwrap_or("AUR error").to_string());
    }
    let arr = v.get("results").and_then(Value::as_array).cloned().unwrap_or_default();
    Ok(arr
        .iter()
        .filter_map(|r| {
            let name = r.get("Name")?.as_str()?.to_string();
            let mut a = Available {
                source: SourceId::Aur,
                id: name.clone(),
                name,
                version: r.get("Version").and_then(Value::as_str).unwrap_or("").into(),
                description: r.get("Description").and_then(Value::as_str).unwrap_or("").into(),
                ..Default::default()
            };
            for (k, key) in [("PackageBase", "base"), ("Maintainer", "maintainer"), ("URL", "url")] {
                if let Some(s) = r.get(k).and_then(Value::as_str) {
                    a.extra.insert(key.into(), s.into());
                }
            }
            if let Some(n) = r.get("NumVotes").and_then(Value::as_u64) {
                a.extra.insert("votes".into(), n.to_string());
            }
            if r.get("OutOfDate").is_some_and(|o| !o.is_null()) {
                a.extra.insert("outOfDate".into(), "1".into());
            }
            if r.get("Maintainer").is_some_and(Value::is_null) {
                a.extra.insert("orphan".into(), "1".into());
            }
            Some(a)
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    #[test]
    fn pacman_qi_fixture() {
        let p = pacman_qi(&fixture("pacman/7.0/Qi.txt"));
        assert_eq!(p.len(), 5);
        let zen = p.iter().find(|x| x.name == "zen-browser-bin").unwrap();
        assert_eq!(zen.version, "1.23.4b-1");
        assert_eq!(zen.depends.len(), 8);
        assert!(zen.explicit);
        assert_eq!(zen.size, Some((212.40f64 * 1024.0 * 1024.0).round() as u64));
        let glibc = p.iter().find(|x| x.name == "glibc").unwrap();
        assert!(!glibc.explicit);
        assert!(glibc.required_by.contains(&"zed".to_string()));
        assert!(glibc.installed.is_some());
        let rg = p.iter().find(|x| x.name == "ripgrep").unwrap();
        assert_eq!(rg.installed, crate::parse::parse_date("Tue Oct  7 09:00:00 2025"));
    }

    #[test]
    fn pacman_small_formats() {
        assert_eq!(name_version_lines(&fixture("pacman/7.0/Qm.txt")), vec![("zen-browser-bin".into(), "1.23.4b-1".into())]);
        let qo = pacman_qo(&fixture("pacman/7.0/Qo-desktop.txt"));
        assert_eq!(qo[1], ("/usr/share/applications/dev.zed.Zed.desktop".into(), "zed".into()));
        let ss = pacman_ss(&fixture("pacman/7.0/Ss-obsidian.txt"));
        assert_eq!(ss.len(), 3);
        assert_eq!(ss[0].id, "obsidian");
        assert!(ss[0].description.starts_with("A powerful"));
        assert_eq!(ss[1].extra.get("installed").map(String::as_str), Some("1"));
        let pr = pacman_print(&fixture("pacman/7.0/Rp-zen.txt"));
        assert_eq!(pr[0], ("zen-browser-bin".into(), "1.23.4b-1".into(), Some(222_717_542)));
        let up = checkupdates(&fixture("checkupdates/output.txt"), SourceId::Pacman);
        assert_eq!(up.len(), 3);
        assert_eq!((up[0].id.as_str(), up[0].to.as_str()), ("linux-cachyos", "6.18.2-1"));
    }

    #[test]
    fn flatpak_fixtures() {
        let l = flatpak_list(&fixture("flatpak/1.16/list-apps.txt"));
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].installation, "user");
        assert_eq!(l[0].size, Some(350_200_000));
        let u = flatpak_updates(&fixture("flatpak/1.16/remote-ls-updates.txt"), &l);
        assert_eq!((u[0].from.as_str(), u[0].to.as_str()), ("0.0.112", "0.0.113"));
        let s = flatpak_search(&fixture("flatpak/1.16/search-obsidian.txt"));
        assert_eq!(s[0].id, "md.obsidian.Obsidian");
        assert_eq!(s[0].extra["remote"], "flathub");
        let p = flatpak_permissions(&fixture("flatpak/1.16/permissions-discord.ini"));
        assert_eq!(p["Context"]["filesystems"], vec!["xdg-download", "xdg-pictures:ro", "xdg-videos:ro"]);
        assert_eq!(p["Session Bus Policy"]["org.freedesktop.Notifications"], vec!["talk"]);
    }

    #[test]
    fn snap_fixtures() {
        let l = snap_list(&fixture("snapd/2.67/snaps.json")).unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].publisher, "Spotify");
        assert_eq!(l[1].kind, "base");
        let u = snap_refresh(&fixture("snapd/2.67/find-refresh.json"), &l).unwrap();
        assert_eq!(u[0].from, "1.2.77.358.g4339a634");
        let c = snap_connections(&fixture("snapd/2.67/connections-spotify.json")).unwrap();
        assert_eq!(c.len(), 3);
        assert_eq!(c[2], ("spotify:camera".into(), "camera".into(), None));
        assert!(snap_list(r#"{"type":"error","result":{"message":"access denied"}}"#).is_err());
    }

    #[test]
    fn aur_fixtures() {
        let i = aur_results(&fixture("aur/v5/info-zen.json")).unwrap();
        assert_eq!(i[0].version, "1.23.5b-1");
        let s = aur_results(&fixture("aur/v5/search-obsidian.json")).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].extra.get("orphan").map(String::as_str), Some("1"));
        assert_eq!(s[1].extra.get("outOfDate").map(String::as_str), Some("1"));
        assert!(aur_results(r#"{"type":"error","error":"Too many package results."}"#).is_err());
    }
}
