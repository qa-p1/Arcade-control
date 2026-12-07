//! Windows: uninstall-key JSON (PowerShell), AppX JSON, winget (PowerShell module
//! JSON or the `winget list` table), Chocolatey `--limit-output`, `scoop status`.

use std::collections::BTreeMap;

use control_core::model::{Available, Kind, Record, SourceId, Update};
use serde_json::Value;

fn s(v: &Value, k: &str) -> Option<String> {
    match v.get(k)? {
        Value::String(x) if !x.trim().is_empty() => Some(x.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn as_array(json: &str) -> Result<Vec<Value>, String> {
    let t = json.trim().trim_start_matches('\u{feff}');
    if t.is_empty() {
        return Ok(Vec::new());
    }
    match serde_json::from_str::<Value>(t).map_err(|e| e.to_string())? {
        Value::Array(a) => Ok(a),
        Value::Null => Ok(Vec::new()),
        o => Ok(vec![o]),
    }
}

/// "20251002" → Unix seconds.
fn yyyymmdd(d: &str) -> Option<i64> {
    if d.len() != 8 || !d.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some(super::days_from_civil(d[0..4].parse().ok()?, d[4..6].parse().ok()?, d[6..8].parse().ok()?) * 86400)
}

/// Uninstall keys (HKLM 64/32-bit and HKCU) → registry records. Updates and
/// hotfixes (ParentKeyName, ReleaseType) are skipped; system components are
/// kept as protected System records.
pub fn registry(json: &str) -> Result<Vec<Record>, String> {
    let mut out = Vec::new();
    for v in as_array(json)? {
        let Some(key) = s(&v, "Key") else { continue };
        let Some(name) = s(&v, "DisplayName") else { continue };
        if s(&v, "ParentKeyName").is_some() || s(&v, "ReleaseType").is_some_and(|r| r.contains("Update") || r.contains("Hotfix")) {
            continue;
        }
        let mut r = Record::new(SourceId::Registry, &key, &name).with_version(s(&v, "DisplayVersion").unwrap_or_default());
        r.publisher = s(&v, "Publisher");
        r.install_path = s(&v, "InstallLocation").map(|p| p.trim_end_matches('\\').into());
        r.installed = s(&v, "InstallDate").and_then(|d| yyyymmdd(&d));
        r.size = v.get("EstimatedSize").and_then(Value::as_u64).map(|kb| kb * 1024);
        r.scope = Some(if key.starts_with("HKCU") { "user" } else { "system" }.into());
        r.icon = s(&v, "DisplayIcon");
        r.uninstaller = s(&v, "QuietUninstallString").or_else(|| s(&v, "UninstallString"));
        let last = key.rsplit('\\').next().unwrap_or("").to_string();
        r.extra.insert("arpKey".into(), last.clone());
        if s(&v, "QuietUninstallString").is_some() {
            r.extra.insert("quiet".into(), "1".into());
        }
        if v.get("WindowsInstaller").and_then(Value::as_u64) == Some(1) && last.starts_with('{') && last.len() == 38 {
            r.extra.insert("productCode".into(), last.clone());
        }
        if v.get("SystemComponent").and_then(Value::as_u64) == Some(1) {
            r.extra.insert("systemComponent".into(), "1".into());
            r.kind = Kind::System;
        }
        r.description = r.publisher.clone().map(|p| format!("By {p}")).unwrap_or_default();
        out.push(r);
    }
    Ok(out)
}

/// "SpotifyAB.SpotifyMusic" → "Spotify Music".
pub fn appx_display(name: &str) -> String {
    let last = name.rsplit('.').next().unwrap_or(name);
    let mut out = String::new();
    let mut prev_lower = false;
    for c in last.chars() {
        if c.is_uppercase() && prev_lower {
            out.push(' ');
        }
        prev_lower = c.is_lowercase() || c.is_ascii_digit();
        out.push(c);
    }
    out
}

/// `Get-AppxPackage` → Store records (frameworks and system apps are System).
pub fn appx(json: &str) -> Result<Vec<Record>, String> {
    let mut out = Vec::new();
    for v in as_array(json)? {
        let Some(name) = s(&v, "Name") else { continue };
        let full = s(&v, "PackageFullName").unwrap_or_else(|| name.clone());
        let mut r = Record::new(SourceId::Store, &full, appx_display(&name)).with_version(s(&v, "Version").unwrap_or_default());
        r.install_path = s(&v, "InstallLocation").map(Into::into);
        r.launcher = s(&v, "PackageFamilyName");
        r.publisher = s(&v, "Publisher");
        r.scope = Some("user".into());
        r.extra.insert("family".into(), s(&v, "PackageFamilyName").unwrap_or_default());
        r.extra.insert("appxName".into(), name.clone());
        let nonremovable = v.get("NonRemovable").and_then(Value::as_bool).unwrap_or(false);
        // SignatureKind: 0 None, 1 Developer, 2 Enterprise, 3 Store, 4 System.
        let sig = v.get("SignatureKind").and_then(Value::as_u64).unwrap_or(3);
        if nonremovable || sig == 4 {
            r.kind = Kind::System;
            r.extra.insert("systemComponent".into(), "1".into());
        }
        r.description = "From the Microsoft Store".into();
        out.push(r);
    }
    Ok(out)
}

/// `Get-WinGetPackage` → (records for packages with a winget source, updates).
pub fn winget_ps(json: &str) -> Result<(Vec<Record>, Vec<Update>), String> {
    let mut recs = Vec::new();
    let mut ups = Vec::new();
    for v in as_array(json)? {
        let (Some(id), Some(name)) = (s(&v, "Id"), s(&v, "Name")) else { continue };
        let Some(src) = s(&v, "Source") else { continue };
        let ver = s(&v, "InstalledVersion").unwrap_or_default();
        let mut r = Record::new(if src == "msstore" { SourceId::Store } else { SourceId::Winget }, &id, &name).with_version(&ver);
        r.extra.insert("wingetSource".into(), src);
        if v.get("IsUpdateAvailable").and_then(Value::as_bool) == Some(true) {
            if let Some(to) = v.get("AvailableVersions").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str) {
                ups.push(Update { source: SourceId::Winget, id: id.clone(), name: name.clone(), from: ver.clone(), to: to.into(), extra: BTreeMap::new() });
            }
        }
        recs.push(r);
    }
    Ok((recs, ups))
}

/// Splits a winget table by the header's column starts (headers are localised,
/// so columns are taken by order: Name, Id, Version, [Available,] Source).
pub fn winget_table(text: &str) -> Vec<Vec<String>> {
    let lines: Vec<&str> = text.lines().map(|l| l.trim_end_matches('\r')).collect();
    let Some(sep) = lines.iter().position(|l| l.trim_start().starts_with("---")) else { return Vec::new() };
    if sep == 0 {
        return Vec::new();
    }
    // winget redraws a progress spinner before the header; keep the last segment.
    let header = lines[sep - 1].rsplit('\r').next().unwrap_or("");
    let hc: Vec<char> = header.chars().collect();
    let mut starts = vec![0usize];
    for i in 1..hc.len() {
        if hc[i - 1] == ' ' && hc[i] != ' ' {
            starts.push(i);
        }
    }
    lines[sep + 1..]
        .iter()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let c: Vec<char> = l.chars().collect();
            starts
                .iter()
                .enumerate()
                .map(|(i, &st)| {
                    let end = starts.get(i + 1).copied().unwrap_or(c.len()).min(c.len());
                    if st >= c.len() {
                        String::new()
                    } else {
                        c[st..end].iter().collect::<String>().trim().to_string()
                    }
                })
                .collect()
        })
        .collect()
}

/// `winget list` → records with a source, and updates (Available column).
pub fn winget_list(text: &str) -> (Vec<Record>, Vec<Update>) {
    let rows = winget_table(text);
    let mut recs = Vec::new();
    let mut ups = Vec::new();
    for r in rows {
        let (name, id, ver) = (r.first().cloned().unwrap_or_default(), r.get(1).cloned().unwrap_or_default(), r.get(2).cloned().unwrap_or_default());
        let (avail, src) = if r.len() >= 5 { (r[3].clone(), r[4].clone()) } else { (String::new(), r.get(3).cloned().unwrap_or_default()) };
        if src.is_empty() || id.is_empty() {
            continue;
        }
        let mut rec = Record::new(if src == "msstore" { SourceId::Store } else { SourceId::Winget }, &id, name.trim_end_matches('…')).with_version(&ver);
        rec.extra.insert("wingetSource".into(), src);
        if !avail.is_empty() {
            ups.push(Update { source: SourceId::Winget, id: id.clone(), name: rec.name.clone(), from: ver, to: avail, extra: BTreeMap::new() });
        }
        recs.push(rec);
    }
    (recs, ups)
}

/// `winget search` table → available packages.
pub fn winget_search(text: &str) -> Vec<Available> {
    winget_table(text)
        .into_iter()
        .filter_map(|r| {
            let src = r.last()?.clone();
            let mut a = Available {
                source: if src == "msstore" { SourceId::Store } else { SourceId::Winget },
                id: r.get(1)?.clone(),
                name: r.first()?.clone(),
                version: r.get(2).cloned().filter(|v| v != "Unknown").unwrap_or_default(),
                ..Default::default()
            };
            a.extra.insert("wingetSource".into(), src);
            Some(a)
        })
        .collect()
}

/// `choco list --limit-output` / `choco outdated --limit-output`.
pub fn choco_pipes(text: &str) -> Vec<Vec<String>> {
    text.lines().filter(|l| l.contains('|')).map(|l| l.trim().split('|').map(String::from).collect()).collect()
}

/// `scoop status` table → updates.
pub fn scoop_status(text: &str) -> Vec<Update> {
    let mut out = Vec::new();
    let mut seen_sep = false;
    for l in text.lines() {
        if l.trim_start().starts_with("----") {
            seen_sep = true;
            continue;
        }
        if !seen_sep || l.trim().is_empty() {
            continue;
        }
        let w: Vec<&str> = l.split_whitespace().collect();
        if w.len() >= 3 {
            out.push(Update { source: SourceId::Scoop, id: w[0].into(), name: w[0].into(), from: w[1].into(), to: w[2].into(), extra: BTreeMap::new() });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixture;

    #[test]
    fn registry_fixture() {
        let r = registry(&fixture("windows/registry/uninstall.json")).unwrap();
        assert_eq!(r.len(), 5, "update and nameless keys skipped");
        let d = &r[0];
        assert_eq!((d.name.as_str(), d.scope.as_deref(), d.size), ("Discord", Some("user"), Some(412_000 * 1024)));
        assert!(d.uninstaller.as_deref().unwrap().ends_with("--uninstall -s"));
        assert_eq!(r[1].extra("productCode"), Some("{23170F69-40C1-2702-2501-000001000000}"));
        assert_eq!(r[2].scope.as_deref(), Some("system"));
        assert_eq!(r[4].kind, Kind::System);
        assert_eq!(r[0].installed, crate::parse::parse_date("2025-10-02"));
    }

    #[test]
    fn appx_fixture() {
        let a = appx(&fixture("windows/appx/store.json")).unwrap();
        assert_eq!(a[0].name, "Spotify Music");
        assert_eq!(a[1].name, "Windows Calculator");
        assert_eq!(a[2].kind, Kind::System);
    }

    #[test]
    fn winget_fixtures() {
        let (recs, ups) = winget_ps(&fixture("winget/1.11/Get-WinGetPackage.json")).unwrap();
        assert_eq!(recs.len(), 3, "ARP-only entries belong to the registry source");
        assert_eq!(ups.len(), 1);
        assert_eq!(ups[0].to, "1.107.1");
        let (recs2, ups2) = winget_list(&fixture("winget/1.11/list.txt"));
        assert_eq!(recs2.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), vec!["Microsoft.VisualStudioCode", "7zip.7zip", "Valve.Steam"]);
        assert_eq!(ups2, ups);
        let s = winget_search(&fixture("winget/1.11/search-obsidian.txt"));
        assert_eq!(s.len(), 2);
        assert_eq!(s[1].source, SourceId::Store);
        assert_eq!(s[1].version, "");
    }

    #[test]
    fn choco_scoop() {
        let l = choco_pipes(&fixture("choco/2.4/list.txt"));
        assert_eq!(l[1], vec!["git", "2.51.0"]);
        let o = choco_pipes(&fixture("choco/2.4/outdated.txt"));
        assert_eq!(o[0][2], "2.51.1");
        let s = scoop_status(&fixture("scoop/0.5/status.txt"));
        assert_eq!((s[0].id.as_str(), s[0].to.as_str()), ("python", "3.13.7"));
    }
}
