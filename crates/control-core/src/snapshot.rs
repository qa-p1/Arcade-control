//! Control's search snapshot (Arcade Link 1.4 search provider, `mode: "snapshot"`): the installed apps as
//! SearchItems in `<registry>/../search/arcade.control.json`, so Arcade Find can list them while Control isn't
//! running, and Arcade Wheel can read `score` to suggest slots. Only app names, sources and icons: nothing private.
//!
//! Building is pure (this module); writing happens off the UI thread in arcade-control, and only when the items
//! changed ([`Snapshot::same_items`]).

use serde::{Deserialize, Serialize};

use crate::aliases::Aliases;
use crate::frecency::Frecency;
use crate::model::{App, Kind, SourceId};

pub const SCHEMA: u32 = 1;
/// Link's limits for one snapshot file.
pub const MAX_ITEMS: usize = 2000;
pub const MAX_BYTES: usize = 512 * 1024;

/// The action ids Control answers in `search.run`.
pub const LAUNCH: &str = "launch";
pub const SHOW: &str = "show";
pub const UNINSTALL: &str = "uninstall";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SearchAction {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub default: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub effects: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchItem {
    pub id: String,
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subtitle: Option<String>,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub merge_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub score: Option<u8>,
    pub actions: Vec<SearchAction>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub schema: u32,
    pub app: String,
    pub written_at: String,
    pub items: Vec<SearchItem>,
}

impl Snapshot {
    /// The same items as `other` (when it was written doesn't count).
    pub fn same_items(&self, other: &Snapshot) -> bool {
        self.schema == other.schema && self.app == other.app && self.items == other.items
    }
}

/// The actions every app row offers, Launch first (Enter).
pub fn actions(can_launch: bool) -> Vec<SearchAction> {
    let mut v = Vec::new();
    if can_launch {
        v.push(SearchAction { id: LAUNCH.into(), title: "Open".into(), default: true, effects: vec!["launch-apps".into()] });
    }
    v.push(SearchAction { id: SHOW.into(), title: "Show in Control".into(), default: !can_launch, effects: vec!["opens-ui".into()] });
    // Never uninstalls by itself: it opens Control's own review, which asks first.
    v.push(SearchAction { id: UNINSTALL.into(), title: "Uninstall…".into(), default: false, effects: vec!["opens-ui".into()] });
    v
}

/// The cross-app identity: the desktop id on Linux, the bundle id on macOS, else the install id.
pub fn merge_key(app: &App) -> String {
    let p = app.primary();
    let launcher = app.records.iter().find_map(|r| r.launcher.as_deref()).filter(|l| !l.is_empty());
    let bundle = app.records.iter().find_map(|r| r.extra("bundleId")).filter(|b| !b.is_empty());
    let id = match (bundle, launcher) {
        (Some(b), _) => b.to_string(),
        (None, Some(l)) if !l.contains('/') && !l.contains('\\') => l.trim_end_matches(".desktop").to_string(),
        _ => p.key(),
    };
    format!("app:{id}")
}

/// The search word for a source family ("Flatpak", "winget"), for the subtitle.
pub fn subtitle(app: &App) -> String {
    let labels: Vec<&str> = app.sources().iter().map(|s| s.label()).collect();
    labels.join(" + ")
}

/// Frecency scores mapped onto 0-100: the most used app is 100, the others relative to it (an unused app gets 0).
pub fn score(frecency: &Frecency, key: &str, best: f64, now: i64) -> u8 {
    if best <= 0.0 {
        return 0;
    }
    ((frecency.score(key, now) / best) * 100.0).round().clamp(0.0, 100.0) as u8
}

/// What the snapshot needs from one app, and whether it can be launched (has a launcher or a bundle).
pub fn listed(app: &App) -> bool {
    app.kind == Kind::App && !app.protected
}

fn can_launch(app: &App) -> bool {
    app.records.iter().any(|r| r.launcher.as_deref().is_some_and(|l| !l.is_empty()) || matches!(r.source, SourceId::Bundle | SourceId::Mas))
}

/// Builds the items: listed apps only (no CLI tools or system packages), most used first, then by name, within
/// Link's item and size limits. `icon` gives an icon file for an app when one is known.
pub fn build(apps: &[App], frecency: &Frecency, aliases: &Aliases, now: i64, icon: &dyn Fn(&App) -> Option<String>) -> Vec<SearchItem> {
    let shown: Vec<&App> = apps.iter().filter(|a| listed(a)).collect();
    let best = shown.iter().map(|a| frecency.score(&a.key, now)).fold(0.0f64, f64::max);
    let mut items: Vec<SearchItem> = shown
        .iter()
        .map(|a| {
            let mut keywords: Vec<String> = Vec::new();
            for r in &a.records {
                if r.id != a.name && !r.id.contains('/') && !r.id.contains('\\') && !keywords.contains(&r.id) {
                    keywords.push(r.id.clone());
                }
            }
            keywords.truncate(4);
            SearchItem {
                id: a.key.clone(),
                title: a.name.clone(),
                subtitle: Some(subtitle(a)).filter(|s| !s.is_empty()),
                kind: "app".into(),
                icon: icon(a),
                keywords,
                aliases: aliases.of(&a.key).to_vec(),
                merge_key: Some(merge_key(a)),
                score: Some(score(frecency, &a.key, best, now)),
                actions: actions(can_launch(a)),
            }
        })
        .collect();
    items.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.title.to_lowercase().cmp(&b.title.to_lowercase())).then_with(|| a.id.cmp(&b.id)));
    items.truncate(MAX_ITEMS);
    // Under the size limit: drop the least used first.
    while !items.is_empty() && serde_json::to_vec(&items).map_or(0, |v| v.len()) > MAX_BYTES - 256 {
        let n = items.len();
        items.truncate(n - n.div_ceil(10));
    }
    items
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Record;

    const NOW: i64 = 1_765_000_000_000;

    fn app(source: SourceId, id: &str, name: &str, launcher: Option<&str>) -> App {
        let mut r = Record::new(source, id, name);
        r.launcher = launcher.map(String::from);
        App { key: r.key(), name: name.into(), description: String::new(), kind: Kind::App, records: vec![r], protected: false }
    }

    #[test]
    fn items_carry_identity_score_aliases_and_actions() {
        let apps = vec![
            app(SourceId::Flatpak, "org.mozilla.firefox", "Firefox", Some("org.mozilla.firefox")),
            app(SourceId::Pacman, "obs-studio", "OBS Studio", Some("com.obsproject.Studio.desktop")),
            app(SourceId::Manual, "/opt/tool/tool.desktop", "Tool", None),
        ];
        let mut f = Frecency::default();
        f.record("flatpak:org.mozilla.firefox", NOW);
        f.record("flatpak:org.mozilla.firefox", NOW);
        f.record("pacman:obs-studio", NOW);
        let mut al = Aliases::default();
        al.assign("flatpak:org.mozilla.firefox", "ff").unwrap();
        let items = build(&apps, &f, &al, NOW, &|a: &App| (a.name == "Firefox").then(|| "/icons/firefox.svg".to_string()));
        assert_eq!(items.len(), 3);
        let ff = &items[0];
        assert_eq!(ff.id, "flatpak:org.mozilla.firefox");
        assert_eq!(ff.score, Some(100));
        assert_eq!(ff.merge_key.as_deref(), Some("app:org.mozilla.firefox"));
        assert_eq!(ff.subtitle.as_deref(), Some("Flatpak"));
        assert_eq!(ff.aliases, ["ff"]);
        assert_eq!(ff.icon.as_deref(), Some("/icons/firefox.svg"));
        assert_eq!(ff.keywords, ["org.mozilla.firefox"]);
        let ids: Vec<&str> = ff.actions.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, [LAUNCH, SHOW, UNINSTALL]);
        assert!(ff.actions[0].default && ff.actions[0].effects == ["launch-apps"]);
        assert!(ff.actions[2].effects == ["opens-ui"], "uninstall only opens Control's review");
        assert_eq!(items[1].title, "OBS Studio");
        assert_eq!(items[1].score, Some(50));
        assert_eq!(items[1].merge_key.as_deref(), Some("app:com.obsproject.Studio"));
        // No launcher: Show in Control is the default and the merge key is Control's own.
        let tool = &items[2];
        assert_eq!(tool.score, Some(0));
        assert_eq!(tool.merge_key.as_deref(), Some("app:manual:/opt/tool/tool.desktop"));
        assert!(tool.keywords.is_empty(), "paths are not keywords");
        assert_eq!(tool.actions[0].id, SHOW);
        assert!(tool.actions[0].default);
        // The wire shape: camelCase, absent fields left out.
        let v = serde_json::to_value(&items[0]).unwrap();
        assert_eq!(v["mergeKey"], "app:org.mozilla.firefox");
        assert_eq!(v["kind"], "app");
        assert!(v["actions"][1].get("default").is_none());
    }

    #[test]
    fn cli_tools_and_system_packages_stay_out() {
        let mut cli = app(SourceId::Pacman, "ripgrep", "ripgrep", None);
        cli.kind = Kind::Cli;
        let mut sys = app(SourceId::Pacman, "linux", "linux", None);
        sys.protected = true;
        let items = build(&[cli, sys], &Frecency::default(), &Aliases::default(), NOW, &|_| None);
        assert!(items.is_empty());
    }

    #[test]
    fn bundles_merge_by_bundle_id_and_launch() {
        let mut a = app(SourceId::Bundle, "/Applications/Zed.app", "Zed", Some("/Applications/Zed.app"));
        a.records[0].extra.insert("bundleId".into(), "dev.zed.Zed".into());
        let items = build(&[a], &Frecency::default(), &Aliases::default(), NOW, &|_| None);
        assert_eq!(items[0].merge_key.as_deref(), Some("app:dev.zed.Zed"));
        assert_eq!(items[0].actions[0].id, LAUNCH);
    }

    #[test]
    fn stays_within_link_limits() {
        let apps: Vec<App> =
            (0..2600).map(|i| app(SourceId::Flatpak, &format!("org.example.App{i}"), &format!("App {i} {}", "x".repeat(200)), Some("x"))).collect();
        let items = build(&apps, &Frecency::default(), &Aliases::default(), NOW, &|_| None);
        assert!(items.len() <= MAX_ITEMS);
        assert!(serde_json::to_vec(&items).unwrap().len() <= MAX_BYTES);
        assert!(!items.is_empty());
    }

    #[test]
    fn change_detection_ignores_the_time() {
        let items = build(&[app(SourceId::Snap, "x", "X", Some("x_x"))], &Frecency::default(), &Aliases::default(), NOW, &|_| None);
        let a = Snapshot { schema: SCHEMA, app: "arcade.control".into(), written_at: "1".into(), items: items.clone() };
        let b = Snapshot { written_at: "2".into(), ..a.clone() };
        assert!(a.same_items(&b));
        let c = Snapshot { items: Vec::new(), ..a.clone() };
        assert!(!a.same_items(&c));
    }
}
