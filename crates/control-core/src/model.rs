//! Records (one per source entry), apps (merged records), available packages and updates.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Every software source Control knows (SPEC §4.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum SourceId {
    // Linux
    Pacman,
    Aur,
    Flatpak,
    Snap,
    #[serde(rename = "appimage")]
    AppImage,
    Manual,
    // Windows
    Registry,
    Winget,
    Store,
    Scoop,
    Choco,
    Portable,
    // macOS
    Bundle,
    Mas,
    Brew,
    Cask,
    Pkg,
    // Everywhere
    Arcade,
    Cargo,
    Pipx,
    Npm,
}

impl SourceId {
    pub const ALL: [SourceId; 21] = [
        SourceId::Pacman,
        SourceId::Aur,
        SourceId::Flatpak,
        SourceId::Snap,
        SourceId::AppImage,
        SourceId::Manual,
        SourceId::Registry,
        SourceId::Winget,
        SourceId::Store,
        SourceId::Scoop,
        SourceId::Choco,
        SourceId::Portable,
        SourceId::Bundle,
        SourceId::Mas,
        SourceId::Brew,
        SourceId::Cask,
        SourceId::Pkg,
        SourceId::Arcade,
        SourceId::Cargo,
        SourceId::Pipx,
        SourceId::Npm,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            SourceId::Pacman => "pacman",
            SourceId::Aur => "aur",
            SourceId::Flatpak => "flatpak",
            SourceId::Snap => "snap",
            SourceId::AppImage => "appimage",
            SourceId::Manual => "manual",
            SourceId::Registry => "registry",
            SourceId::Winget => "winget",
            SourceId::Store => "store",
            SourceId::Scoop => "scoop",
            SourceId::Choco => "choco",
            SourceId::Portable => "portable",
            SourceId::Bundle => "bundle",
            SourceId::Mas => "mas",
            SourceId::Brew => "brew",
            SourceId::Cask => "cask",
            SourceId::Pkg => "pkg",
            SourceId::Arcade => "arcade",
            SourceId::Cargo => "cargo",
            SourceId::Pipx => "pipx",
            SourceId::Npm => "npm",
        }
    }

    pub fn parse(s: &str) -> Option<SourceId> {
        SourceId::ALL.into_iter().find(|x| x.as_str() == s)
    }

    /// The label the UI shows (mockup source chips).
    pub fn label(self) -> &'static str {
        match self {
            SourceId::Pacman => "pacman",
            SourceId::Aur => "AUR",
            SourceId::Flatpak => "Flatpak",
            SourceId::Snap => "Snap",
            SourceId::AppImage => "AppImage",
            SourceId::Manual => "Manual",
            SourceId::Registry => "Installer",
            SourceId::Winget => "winget",
            SourceId::Store => "Store",
            SourceId::Scoop => "Scoop",
            SourceId::Choco => "Chocolatey",
            SourceId::Portable => "Portable",
            SourceId::Bundle => "App bundle",
            SourceId::Mas => "App Store",
            SourceId::Brew => "Homebrew",
            SourceId::Cask => "Homebrew cask",
            SourceId::Pkg => "Installer pkg",
            SourceId::Arcade => "Arcade",
            SourceId::Cargo => "cargo",
            SourceId::Pipx => "pipx",
            SourceId::Npm => "npm",
        }
    }

    /// The chip colour (mockup `SRC`).
    pub fn colour(self) -> u32 {
        match self {
            SourceId::Pacman => 0x3b82f6,
            SourceId::Aur => 0x8b5cf6,
            SourceId::Flatpak => 0x0ea5e9,
            SourceId::AppImage => 0xd97706,
            SourceId::Snap => 0xe95420,
            SourceId::Arcade => 0xc2410c,
            SourceId::Cargo => 0xb45309,
            SourceId::Pipx => 0x16a34a,
            SourceId::Npm => 0xdc2626,
            SourceId::Manual => 0x6b7280,
            SourceId::Winget => 0x2563eb,
            SourceId::Store => 0x0ea5e9,
            SourceId::Scoop => 0x16a34a,
            SourceId::Choco => 0x8b5a2b,
            SourceId::Registry => 0x6b7280,
            SourceId::Portable => 0x9ca3af,
            SourceId::Mas => 0x0ea5e9,
            SourceId::Cask => 0xd97706,
            SourceId::Brew => 0xb45309,
            SourceId::Bundle => 0x6b7280,
            SourceId::Pkg => 0x8b5cf6,
        }
    }

    /// The source family used to group one elevation for a batch (SPEC §4.1, §4.2).
    pub fn family(self) -> &'static str {
        match self {
            SourceId::Pacman | SourceId::Aur => "pacman",
            other => other.as_str(),
        }
    }

    /// Sources on this OS, in the default recommended order (official → sandboxed/store → community).
    pub fn for_os(os: &str) -> &'static [SourceId] {
        match os {
            "linux" => &[
                SourceId::Pacman,
                SourceId::Flatpak,
                SourceId::Snap,
                SourceId::Aur,
                SourceId::AppImage,
                SourceId::Arcade,
                SourceId::Cargo,
                SourceId::Pipx,
                SourceId::Npm,
                SourceId::Manual,
            ],
            "windows" => &[
                SourceId::Winget,
                SourceId::Store,
                SourceId::Scoop,
                SourceId::Choco,
                SourceId::Registry,
                SourceId::Portable,
                SourceId::Arcade,
                SourceId::Cargo,
                SourceId::Pipx,
                SourceId::Npm,
            ],
            "macos" => &[
                SourceId::Mas,
                SourceId::Cask,
                SourceId::Brew,
                SourceId::Bundle,
                SourceId::Pkg,
                SourceId::Arcade,
                SourceId::Cargo,
                SourceId::Pipx,
                SourceId::Npm,
            ],
            _ => &[],
        }
    }
}

/// What a record is, for the default list scope (SPEC §4.1 "List scope").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Has a launcher, or is a Flatpak/Snap/AppImage/Arcade/Store/.app.
    #[default]
    App,
    /// Command-line tools.
    Cli,
    /// Libraries, fonts, drivers, system packages.
    System,
}

/// One installed thing as one source sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Record {
    pub source: SourceId,
    /// The source's own id: package name, Flatpak ref id, registry key, bundle id, path.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    /// Installed size in bytes, if the source knows it.
    #[serde(default)]
    pub size: Option<u64>,
    /// Install time, Unix seconds.
    #[serde(default)]
    pub installed: Option<i64>,
    #[serde(default)]
    pub kind: Kind,
    /// Desktop id / Store AUMID / bundle id: what launches it (also a merge key).
    #[serde(default)]
    pub launcher: Option<String>,
    /// The folder or file it lives in (merge key, removal target for some sources).
    #[serde(default)]
    pub install_path: Option<PathBuf>,
    #[serde(default)]
    pub publisher: Option<String>,
    /// "user" or "system".
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    /// The app's own uninstaller (a script, `UninstallString`, a vendor tool).
    #[serde(default)]
    pub uninstaller: Option<String>,
    /// Source-specific extras (Flatpak origin, Arcade app id, registry key path, MSI product code…).
    #[serde(default)]
    pub extra: BTreeMap<String, String>,
}

impl SourceId {
    fn default_source() -> SourceId {
        SourceId::Manual
    }
}

impl Default for SourceId {
    fn default() -> Self {
        SourceId::default_source()
    }
}

impl Record {
    pub fn new(source: SourceId, id: impl Into<String>, name: impl Into<String>) -> Record {
        Record { source, id: id.into(), name: name.into(), ..Default::default() }
    }

    pub fn with_version(mut self, v: impl Into<String>) -> Record {
        self.version = v.into();
        self
    }

    pub fn with_kind(mut self, k: Kind) -> Record {
        self.kind = k;
        self
    }

    pub fn extra(&self, k: &str) -> Option<&str> {
        self.extra.get(k).map(String::as_str)
    }

    /// A stable key for this record across scans: "<source>:<id>".
    pub fn key(&self) -> String {
        format!("{}:{}", self.source.as_str(), self.id)
    }
}

/// One row in the Apps list: records from several sources that are the same app.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct App {
    /// The key of its primary record.
    pub key: String,
    pub name: String,
    pub description: String,
    pub kind: Kind,
    pub records: Vec<Record>,
    /// On the protected list (SPEC §5).
    pub protected: bool,
}

impl App {
    /// The record the actions use: the most specific source that can remove it.
    pub fn primary(&self) -> &Record {
        &self.records[0]
    }

    pub fn sources(&self) -> Vec<SourceId> {
        let mut v: Vec<SourceId> = self.records.iter().map(|r| r.source).collect();
        v.dedup();
        v
    }

    pub fn size(&self) -> Option<u64> {
        self.records.iter().filter_map(|r| r.size).max()
    }

    pub fn version(&self) -> &str {
        &self.primary().version
    }

    pub fn arcade_id(&self) -> Option<&str> {
        self.records.iter().find(|r| r.source == SourceId::Arcade).map(|r| r.id.as_str())
    }
}

/// Something that can be installed (search results, Discover).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Available {
    pub source: SourceId,
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub size: Option<u64>,
    #[serde(default)]
    pub extra: BTreeMap<String, String>,
}

/// An available update for an installed record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Update {
    pub source: SourceId,
    pub id: String,
    pub name: String,
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub extra: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_ids_round_trip() {
        for s in SourceId::ALL {
            assert_eq!(SourceId::parse(s.as_str()), Some(s));
            let j = serde_json::to_string(&s).unwrap();
            assert_eq!(j, format!("\"{}\"", s.as_str()));
        }
        for os in ["linux", "windows", "macos"] {
            assert!(SourceId::for_os(os).contains(&SourceId::Arcade));
        }
    }
}
