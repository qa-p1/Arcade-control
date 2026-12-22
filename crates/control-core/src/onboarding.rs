//! The one-card welcome on first run and the What's new card once after a minor update (PLAN-10x move 7).
//!
//! `data/onboarding.json` remembers whether the welcome was dismissed and the last version that ran. A first install
//! sees the welcome, never What's new; an update to a new minor version (1.0.x to 1.1.0) sees What's new once; a
//! patch update sees nothing. A user who ran Control before this file existed is treated as updating, not new.

use serde::{Deserialize, Serialize};

use crate::files::Versioned;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Onboarding {
    /// The welcome card was dismissed (Done or Try it).
    pub welcomed: bool,
    /// The last version whose window opened ("" before any).
    pub last_version: String,
    /// The minor version ("1.1") whose What's new card was dismissed.
    pub whats_new_seen: String,
}

impl Versioned for Onboarding {
    const SCHEMA: u32 = 1;
}

/// Which card a show opens with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Card {
    Welcome,
    WhatsNew,
}

/// "1.1" from "1.1.0-rc.2".
pub fn minor(version: &str) -> String {
    let core = version.split(['-', '+']).next().unwrap_or("");
    core.split('.').take(2).collect::<Vec<_>>().join(".")
}

impl Onboarding {
    /// Settles the state for this version and says which card to show, if any. `used_before` is true when Control
    /// has data from an earlier run (so a missing file means an update from before this file, not a new install).
    pub fn begin(&mut self, version: &str, used_before: bool) -> Option<Card> {
        if self.last_version.is_empty() && used_before && !self.welcomed {
            // Ran before onboarding existed: an update, not a first run.
            self.welcomed = true;
            self.last_version = "0.0.0".into();
        }
        let card = if !self.welcomed {
            Some(Card::Welcome)
        } else if !self.last_version.is_empty() && minor(&self.last_version) != minor(version) && self.whats_new_seen != minor(version) {
            Some(Card::WhatsNew)
        } else {
            None
        };
        // A What's new card stays due until it is dismissed, even across restarts; otherwise this version is seen.
        if card != Some(Card::WhatsNew) {
            self.last_version = version.to_string();
        }
        card
    }

    /// The card was dismissed.
    pub fn dismiss(&mut self, card: Card, version: &str) {
        match card {
            Card::Welcome => self.welcomed = true,
            Card::WhatsNew => self.whats_new_seen = minor(version),
        }
        self.last_version = version.to_string();
    }
}

/// One change for the What's new card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct News {
    /// The bold lead of the changelog item, without its full stop.
    pub title: String,
    /// The first sentence after it ("" when there is none).
    pub text: String,
}

/// Up to three items of `version`'s section in a Keep a Changelog file: the bold lead of each `- **...**` item and
/// the sentence after it, in order, from the Added and Changed lists first.
pub fn whats_new(changelog: &str, version: &str) -> Vec<News> {
    let head = format!("## [{}]", version.split(['-', '+']).next().unwrap_or(version));
    let Some(start) = changelog.find(&head) else { return Vec::new() };
    let body = &changelog[start + head.len()..];
    let body = &body[..body.find("\n## ").unwrap_or(body.len())];
    let mut out = Vec::new();
    for item in body.split("\n- ").skip(1) {
        // The item, its wrapped lines joined, up to the next heading.
        let item = item.split("\n#").next().unwrap_or(item).split_whitespace().collect::<Vec<_>>().join(" ");
        let Some((title, text)) = item.strip_prefix("**").and_then(|r| r.split_once("**")) else { continue };
        let title = title.trim().trim_end_matches('.').trim();
        let text = text.trim();
        let text = text.find(". ").map_or(text, |end| &text[..end + 1]);
        if !title.is_empty() {
            out.push(News { title: title.into(), text: text.into() });
        }
        if out.len() == 3 {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_install_sees_the_welcome_once_and_never_whats_new() {
        let mut o = Onboarding::default();
        assert_eq!(o.begin("1.1.0", false), Some(Card::Welcome));
        assert_eq!(o.begin("1.1.0", true), Some(Card::Welcome), "until dismissed");
        o.dismiss(Card::Welcome, "1.1.0");
        assert_eq!(o.begin("1.1.0", true), None);
        // A patch update: nothing.
        assert_eq!(o.begin("1.1.1", true), None);
        // A minor update: What's new, until dismissed, then never again for 1.2.
        assert_eq!(o.begin("1.2.0", true), Some(Card::WhatsNew));
        assert_eq!(o.begin("1.2.0", true), Some(Card::WhatsNew));
        o.dismiss(Card::WhatsNew, "1.2.0");
        assert_eq!(o.begin("1.2.0", true), None);
        assert_eq!(o.begin("1.2.3", true), None);
    }

    #[test]
    fn a_user_from_before_onboarding_gets_whats_new_not_the_welcome() {
        let mut o = Onboarding::default();
        assert_eq!(o.begin("1.1.0", true), Some(Card::WhatsNew));
        o.dismiss(Card::WhatsNew, "1.1.0");
        assert!(o.welcomed);
        assert_eq!(o.begin("1.1.0", true), None);
    }

    #[test]
    fn minor_versions() {
        assert_eq!(minor("1.1.0-rc.2"), "1.1");
        assert_eq!(minor("1.10.3"), "1.10");
        assert_eq!(minor("2"), "2");
    }

    #[test]
    fn reads_three_bullets_from_the_changelog() {
        let log = "# Changelog\n\n## [Unreleased]\n\n## [1.1.0] - 2026-12-12\n\n### Added\n\n- **Real app icons.** More text\n  over lines.\n- **Learns.** x\n\n### Changed\n\n- **Warm for a minute.** y\n- **Fourth.** z\n\n## [1.0.3] - 2026-12-12\n\n- **Old.** no\n";
        let titles = |v: &str| whats_new(log, v).into_iter().map(|n| n.title).collect::<Vec<_>>();
        assert_eq!(titles("1.1.0-rc.2"), ["Real app icons", "Learns", "Warm for a minute"]);
        assert_eq!(whats_new(log, "1.1.0")[0].text, "More text over lines.");
        assert!(whats_new(log, "9.9.9").is_empty());
        assert_eq!(titles("1.0.3"), ["Old"]);
    }

    #[test]
    fn the_real_changelog_has_bullets_for_this_version() {
        let log = include_str!("../../../CHANGELOG.md");
        let v = env!("CARGO_PKG_VERSION");
        assert!(!whats_new(log, v).is_empty(), "CHANGELOG.md has bold bullets under ## [{v}]");
    }
}
