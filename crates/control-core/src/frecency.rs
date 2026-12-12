//! Frecency (PLAN-10x "learn the user"): the apps you open, manage or uninstall most come first in the apps list
//! when nothing is typed, and break ties when you search. Local only (`data/frecency.json`), bounded, and cleared
//! from Settings.
//!
//! Each app keeps one decayed score: every use adds 1 to the score decayed to now, with a half-life of
//! [`HALF_LIFE_DAYS`], so an app you used ten times last month ranks below one you used three times this week.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::files::Versioned;

/// How fast an old use stops counting.
pub const HALF_LIFE_DAYS: f64 = 14.0;
/// The most apps remembered; the weakest go first.
pub const MAX_APPS: usize = 200;
/// Below this (a single use about two months ago) an app no longer ranks.
const FORGET: f64 = 0.05;
const DAY_MS: f64 = 86_400_000.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct Use {
    /// The decayed score at `at`.
    pub score: f64,
    /// When it was last used, in ms since the epoch.
    pub at: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Frecency {
    #[serde(default)]
    pub apps: BTreeMap<String, Use>,
}

impl Versioned for Frecency {
    const SCHEMA: u32 = 1;
}

fn decay(score: f64, from: i64, to: i64) -> f64 {
    let days = (to - from).max(0) as f64 / DAY_MS;
    score * 0.5f64.powf(days / HALF_LIFE_DAYS)
}

impl Frecency {
    /// One use of `key` at `now`.
    pub fn record(&mut self, key: &str, now: i64) {
        if key.is_empty() {
            return;
        }
        let e = self.apps.entry(key.to_string()).or_default();
        e.score = decay(e.score, e.at, now) + 1.0;
        e.at = now;
        self.prune(now);
    }

    /// The score of `key` at `now` (0 for an app never used).
    pub fn score(&self, key: &str, now: i64) -> f64 {
        self.apps.get(key).map_or(0.0, |u| decay(u.score, u.at, now))
    }

    /// Forgets what no longer counts, then keeps the strongest [`MAX_APPS`].
    fn prune(&mut self, now: i64) {
        self.apps.retain(|_, u| decay(u.score, u.at, now) >= FORGET);
        if self.apps.len() > MAX_APPS {
            let mut v: Vec<(String, f64)> = self.apps.iter().map(|(k, u)| (k.clone(), decay(u.score, u.at, now))).collect();
            v.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            for (k, _) in v.into_iter().skip(MAX_APPS) {
                self.apps.remove(&k);
            }
        }
    }

    pub fn clear(&mut self) {
        self.apps.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }

    /// Orders `items` (index, key) by score, highest first; unused and tied items keep their order.
    pub fn rank(&self, items: &mut [(usize, &str)], now: i64) {
        items.sort_by(|a, b| self.score(b.1, now).total_cmp(&self.score(a.1, now)).then(a.0.cmp(&b.0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 1_765_000_000_000;

    #[test]
    fn recent_use_beats_old_use() {
        let mut f = Frecency::default();
        for i in 0..10 {
            f.record("old", NOW - 40 * DAY_MS as i64 + i);
        }
        for i in 0..3 {
            f.record("new", NOW - DAY_MS as i64 + i);
        }
        assert!(f.score("new", NOW) > f.score("old", NOW));
        assert_eq!(f.score("never", NOW), 0.0);
    }

    #[test]
    fn rank_puts_used_apps_first_and_keeps_order_otherwise() {
        let mut f = Frecency::default();
        f.record("c", NOW - 1000);
        f.record("c", NOW - 500);
        f.record("b", NOW - 100);
        let mut items = vec![(0, "a"), (1, "b"), (2, "c"), (3, "d")];
        f.rank(&mut items, NOW);
        let order: Vec<&str> = items.iter().map(|i| i.1).collect();
        assert_eq!(order, ["c", "b", "a", "d"]);
    }

    #[test]
    fn bounded_and_forgetful() {
        let mut f = Frecency::default();
        for i in 0..(MAX_APPS + 50) {
            f.record(&format!("app{i}"), NOW + i as i64);
        }
        assert_eq!(f.apps.len(), MAX_APPS);
        // The latest stay.
        assert!(f.apps.contains_key(&format!("app{}", MAX_APPS + 49)));
        // A use long ago is forgotten on the next record.
        let mut g = Frecency::default();
        g.record("ancient", NOW - 400 * DAY_MS as i64);
        g.record("today", NOW);
        assert!(!g.apps.contains_key("ancient"));
        g.clear();
        assert!(g.is_empty());
    }

    #[test]
    fn round_trips_through_its_file() {
        let dir = crate::files::temp_dir("frecency");
        let path = dir.join("frecency.json");
        let mut f = Frecency::default();
        f.record("firefox", NOW);
        crate::files::save(&path, &f).unwrap();
        let back: Frecency = crate::files::load(&path).into_inner();
        assert_eq!(back, f);
        let _ = std::fs::remove_dir_all(dir);
    }
}
