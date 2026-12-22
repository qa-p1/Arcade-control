//! `config/settings.json` (SPEC §8).

use serde::{Deserialize, Serialize};

use crate::files::Versioned;
use crate::model::SourceId;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Shortcuts {
    pub apps: String,
    pub processes: String,
}

impl Shortcuts {
    /// Decision 32. On macOS, new installs from 1.1.0 use the suite's Option+Command family (PLAN-10x move 8):
    /// Option+Command+U for apps, and Shift+Option+Command+U for processes, mirroring Linux's Shift+Super+U and
    /// leaving Finder's Option+Command+P (Show Path Bar) alone. Super is Command on macOS (Link's accelerators).
    pub fn defaults(os: &str) -> Shortcuts {
        match os {
            "windows" => Shortcuts { apps: "Ctrl+Alt+U".into(), processes: "Ctrl+Alt+P".into() },
            "macos" => Shortcuts { apps: "Alt+Super+U".into(), processes: "Alt+Shift+Super+U".into() },
            _ => Shortcuts { apps: "Super+U".into(), processes: "Shift+Super+U".into() },
        }
    }

    /// macOS defaults before 1.1.0: a Mac that ran Control before keeps them.
    pub fn legacy_macos() -> Shortcuts {
        Shortcuts { apps: "Ctrl+Alt+U".into(), processes: "Ctrl+Alt+P".into() }
    }
}

impl Default for Shortcuts {
    fn default() -> Self {
        Shortcuts::defaults(crate::settings::current_os())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum SnapshotPolicy {
    /// Before updates that change the kernel or a protected package (default, decision 31).
    #[default]
    CoreOnly,
    Always,
    Never,
}

/// Control's own Sounds setting (Arcade Link SPEC §8.8). A missing field follows
/// the setting for all Arcade apps in Arcade Tools.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct SoundSetting {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frequent: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    /// "system", "light" or "dark".
    pub theme: String,
    pub shortcuts: Shortcuts,
    /// Recommended source order for installs (SPEC §4.2).
    pub source_order: Vec<SourceId>,
    /// User additions to the protected list.
    pub protected_add: Vec<String>,
    /// User removals from the shipped protected list (names exactly as shown).
    pub protected_remove: Vec<String>,
    pub snapshots: SnapshotPolicy,
    /// The daily update check (on, decision 7).
    pub update_check: bool,
    /// The one-hour process history sampler (off, decision 30).
    pub history: bool,
    /// Keep the window process ready after hiding (risk R1; off by default). Windows and Linux keep Control in the
    /// tray after its window closes regardless (1.1.0), so this only matters on macOS.
    pub keep_ready: bool,
    /// Start in the tray when you sign in, so the shortcuts work after a restart (Windows and Linux; on by default).
    pub start_at_login: bool,
    /// Link "Connect with other Arcade apps".
    pub link_enabled: bool,
    /// Storage scans cross filesystem boundaries.
    pub cross_filesystems: bool,
    /// Sounds, Volume and Frequent sounds; each follows all Arcade apps until changed.
    pub sound: SoundSetting,
}

impl Default for Settings {
    fn default() -> Self {
        let os = current_os();
        Settings {
            theme: "system".into(),
            shortcuts: Shortcuts::defaults(os),
            source_order: SourceId::for_os(os).to_vec(),
            protected_add: Vec::new(),
            protected_remove: Vec::new(),
            snapshots: SnapshotPolicy::CoreOnly,
            update_check: true,
            history: false,
            keep_ready: false,
            start_at_login: true,
            link_enabled: true,
            cross_filesystems: false,
            sound: SoundSetting::default(),
        }
    }
}

impl Versioned for Settings {
    const SCHEMA: u32 = 1;
}

impl Settings {
    /// Rank of a source for "Available" ordering (lower first).
    pub fn source_rank(&self, s: SourceId) -> usize {
        self.source_order.iter().position(|x| *x == s).unwrap_or(usize::MAX)
    }

    /// Portable fields for `app.settings.export` (no device paths, no history).
    pub fn portable(&self) -> serde_json::Value {
        serde_json::json!({
            "schema": Self::SCHEMA,
            "theme": self.theme,
            "shortcuts": self.shortcuts,
            "sourceOrder": self.source_order,
            "protectedAdd": self.protected_add,
            "protectedRemove": self.protected_remove,
            "snapshots": self.snapshots,
            "updateCheck": self.update_check,
            "crossFilesystems": self.cross_filesystems,
            "sound": self.sound,
        })
    }

    /// Applies an imported portable document, validating it first.
    pub fn import(&mut self, v: &serde_json::Value) -> Result<(), String> {
        if v.get("schema").and_then(|s| s.as_u64()) != Some(Self::SCHEMA as u64) {
            return Err("not an Arcade Control settings export (schema 1)".into());
        }
        let mut next = self.clone();
        if let Some(t) = v.get("theme").and_then(|t| t.as_str()) {
            if !["system", "light", "dark"].contains(&t) {
                return Err(format!("unknown theme {t:?}"));
            }
            next.theme = t.into();
        }
        if let Some(s) = v.get("shortcuts") {
            next.shortcuts = serde_json::from_value(s.clone()).map_err(|e| e.to_string())?;
        }
        if let Some(s) = v.get("sourceOrder") {
            // From another system some sources don't exist here, and some of ours aren't listed: keep the order for
            // the ones both know and put the rest after them.
            let theirs: Vec<SourceId> = serde_json::from_value(s.clone()).map_err(|e| e.to_string())?;
            let ours = SourceId::for_os(current_os());
            let mut order: Vec<SourceId> = Vec::new();
            for s in theirs.into_iter().chain(ours.iter().copied()) {
                if ours.contains(&s) && !order.contains(&s) {
                    order.push(s);
                }
            }
            next.source_order = order;
        }
        for (k, field) in [("protectedAdd", &mut next.protected_add), ("protectedRemove", &mut next.protected_remove)] {
            if let Some(s) = v.get(k) {
                *field = serde_json::from_value(s.clone()).map_err(|e| e.to_string())?;
            }
        }
        if let Some(s) = v.get("snapshots") {
            next.snapshots = serde_json::from_value(s.clone()).map_err(|e| e.to_string())?;
        }
        if let Some(b) = v.get("updateCheck").and_then(|b| b.as_bool()) {
            next.update_check = b;
        }
        if let Some(b) = v.get("crossFilesystems").and_then(|b| b.as_bool()) {
            next.cross_filesystems = b;
        }
        if let Some(s) = v.get("sound") {
            next.sound = serde_json::from_value(s.clone()).map_err(|e| e.to_string())?;
            next.sound.volume = next.sound.volume.map(|v| v.min(100));
        }
        *self = next;
        Ok(())
    }
}

pub fn current_os() -> &'static str {
    if cfg!(target_os = "windows") {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_per_os() {
        assert_eq!(Shortcuts::defaults("linux").apps, "Super+U");
        assert_eq!(Shortcuts::defaults("windows").processes, "Ctrl+Alt+P");
        // macOS: the Option+Command family for new installs; earlier installs keep Ctrl+Alt.
        assert_eq!(Shortcuts::defaults("macos").apps, "Alt+Super+U");
        assert_eq!(Shortcuts::defaults("macos").processes, "Alt+Shift+Super+U");
        assert_eq!(Shortcuts::legacy_macos().apps, "Ctrl+Alt+U");
        let s = Settings::default();
        assert!(s.update_check && !s.history && !s.keep_ready);
        assert!(s.source_rank(SourceId::Arcade) < usize::MAX);
    }

    #[test]
    fn export_import() {
        let mut a = Settings::default();
        a.theme = "dark".into();
        a.protected_add = vec!["my-kernel".into()];
        a.cross_filesystems = true;
        a.sound.volume = Some(25);
        a.source_order.reverse();
        let v = a.portable();
        let mut b = Settings::default();
        b.import(&v).unwrap();
        assert_eq!(b.theme, "dark");
        assert_eq!(b, a, "every portable setting comes back");
        let mut c = Settings::default();
        assert!(c.import(&serde_json::json!({"schema": 1, "theme": "neon"})).is_err());
        assert_eq!(c, Settings::default(), "a failed import changes nothing");
        assert!(c.import(&serde_json::json!({"theme": "dark"})).is_err());
    }

    /// Settings restored from a backup made on another system: its sources don't hide or duplicate ours.
    #[test]
    fn sources_from_another_system() {
        let mut s = Settings::default();
        let ours = SourceId::for_os(current_os()).to_vec();
        let last = *ours.last().unwrap();
        let foreign: Vec<SourceId> = ["linux", "windows", "macos"].iter().flat_map(|os| SourceId::for_os(os).to_vec()).filter(|x| !ours.contains(x)).collect();
        let mut listed = foreign.clone();
        listed.extend([last, last]);
        s.import(&serde_json::json!({"schema": 1, "sourceOrder": listed})).unwrap();
        assert_eq!(s.source_order[0], last);
        assert_eq!(s.source_order.len(), ours.len());
        assert!(ours.iter().all(|o| s.source_order.contains(o)));
    }
}
