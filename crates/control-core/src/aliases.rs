//! Aliases (PLAN-10x "learn the user"): a short word you give an app ("ff" for Firefox). An exact alias is matched
//! before anything else in the apps search, and Control's search snapshot carries them so Find can match them too.
//! Local only (`data/aliases.json`), never synced.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::files::Versioned;

/// The longest alias kept, in characters.
pub const MAX_LEN: usize = 32;
/// The most aliases one app keeps; the oldest goes first.
pub const MAX_PER_APP: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Aliases {
    /// App key ("<source>:<id>") to its aliases, in the order they were given.
    #[serde(default)]
    pub apps: BTreeMap<String, Vec<String>>,
}

impl Versioned for Aliases {
    const SCHEMA: u32 = 1;
}

/// The stored form: trimmed, lower case, inner whitespace collapsed. None when empty or too long.
pub fn normalize(alias: &str) -> Option<String> {
    let a = alias.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    (!a.is_empty() && a.chars().count() <= MAX_LEN).then_some(a)
}

impl Aliases {
    /// Gives `key` this alias. An alias belongs to one app: giving it to another moves it.
    pub fn assign(&mut self, key: &str, alias: &str) -> Result<String, String> {
        if key.is_empty() {
            return Err("no app".into());
        }
        let a = normalize(alias).ok_or_else(|| format!("An alias is 1 to {MAX_LEN} characters."))?;
        for list in self.apps.values_mut() {
            list.retain(|x| x != &a);
        }
        let list = self.apps.entry(key.to_string()).or_default();
        list.push(a.clone());
        if list.len() > MAX_PER_APP {
            list.remove(0);
        }
        self.apps.retain(|_, l| !l.is_empty());
        Ok(a)
    }

    /// Removes one alias of `key` (or all of them when `alias` is None).
    pub fn remove(&mut self, key: &str, alias: Option<&str>) {
        match alias.and_then(normalize) {
            Some(a) => {
                if let Some(l) = self.apps.get_mut(key) {
                    l.retain(|x| x != &a);
                }
            }
            None => {
                self.apps.remove(key);
            }
        }
        self.apps.retain(|_, l| !l.is_empty());
    }

    pub fn of(&self, key: &str) -> &[String] {
        self.apps.get(key).map(Vec::as_slice).unwrap_or(&[])
    }

    /// The app whose alias is exactly `query` (case and spacing ignored).
    pub fn exact(&self, query: &str) -> Option<&str> {
        let q = normalize(query)?;
        self.apps.iter().find(|(_, l)| l.contains(&q)).map(|(k, _)| k.as_str())
    }

    pub fn clear(&mut self) {
        self.apps.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn assign_normalizes_and_matches_exactly() {
        let mut a = Aliases::default();
        assert_eq!(a.assign("pacman:firefox", "  FF  ").unwrap(), "ff");
        assert_eq!(a.exact("ff"), Some("pacman:firefox"));
        assert_eq!(a.exact(" Ff "), Some("pacman:firefox"));
        assert_eq!(a.exact("f"), None);
        assert_eq!(a.of("pacman:firefox"), ["ff"]);
        assert!(a.assign("pacman:firefox", "   ").is_err());
        assert!(a.assign("pacman:firefox", &"x".repeat(MAX_LEN + 1)).is_err());
        assert!(a.assign("", "x").is_err());
    }

    #[test]
    fn an_alias_belongs_to_one_app() {
        let mut a = Aliases::default();
        a.assign("a", "web").unwrap();
        a.assign("b", "web").unwrap();
        assert_eq!(a.exact("web"), Some("b"));
        assert!(a.of("a").is_empty());
        assert!(!a.apps.contains_key("a"), "empty lists are dropped");
    }

    #[test]
    fn bounded_and_removable() {
        let mut a = Aliases::default();
        for i in 0..(MAX_PER_APP + 2) {
            a.assign("k", &format!("a{i}")).unwrap();
        }
        assert_eq!(a.of("k").len(), MAX_PER_APP);
        assert_eq!(a.of("k")[0], "a2", "the oldest go first");
        a.remove("k", Some("A3"));
        assert!(!a.of("k").contains(&"a3".to_string()));
        a.remove("k", None);
        assert!(a.is_empty());
    }

    #[test]
    fn round_trips_through_its_file() {
        let dir = crate::files::temp_dir("aliases");
        let path = dir.join("aliases.json");
        let mut a = Aliases::default();
        a.assign("flatpak:org.mozilla.firefox", "ff").unwrap();
        crate::files::save(&path, &a).unwrap();
        let back: Aliases = crate::files::load(&path).into_inner();
        assert_eq!(back, a);
        let _ = std::fs::remove_dir_all(dir);
    }
}
