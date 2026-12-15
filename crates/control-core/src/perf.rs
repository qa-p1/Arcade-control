//! PERF-3: how long a show takes from the shortcut to the first painted frame, over the last [`KEEP`] shows. Control
//! is on demand, so the samples live in `cache/first-frames.json` and survive the process; `app.status` and
//! `--status` report `{last, p95, samples}`.

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::files::Versioned;

/// The p95 is over this many shows.
pub const KEEP: usize = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct FirstFrames {
    /// Milliseconds, oldest first.
    #[serde(default)]
    pub ms: VecDeque<u32>,
}

impl Versioned for FirstFrames {
    const SCHEMA: u32 = 1;
}

impl FirstFrames {
    pub fn record(&mut self, ms: u32) {
        self.ms.push_back(ms);
        while self.ms.len() > KEEP {
            self.ms.pop_front();
        }
    }

    pub fn last(&self) -> Option<u32> {
        self.ms.back().copied()
    }

    /// Nearest-rank p95 of the kept samples.
    pub fn p95(&self) -> Option<u32> {
        if self.ms.is_empty() {
            return None;
        }
        let mut v: Vec<u32> = self.ms.iter().copied().collect();
        v.sort_unstable();
        let rank = ((v.len() as f64) * 0.95).ceil() as usize;
        Some(v[rank.clamp(1, v.len()) - 1])
    }

    /// `{last, p95, samples}` (null times before the first show).
    pub fn json(&self) -> serde_json::Value {
        serde_json::json!({"last": self.last(), "p95": self.p95(), "samples": self.ms.len()})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_the_last_twenty_and_reports_p95() {
        let mut f = FirstFrames::default();
        assert_eq!(f.json(), serde_json::json!({"last": null, "p95": null, "samples": 0}));
        for ms in 1..=25 {
            f.record(ms * 10);
        }
        assert_eq!(f.ms.len(), KEEP);
        assert_eq!(f.last(), Some(250));
        // Samples 60..=250: the 19th of 20 sorted.
        assert_eq!(f.p95(), Some(240));
        let mut one = FirstFrames::default();
        one.record(42);
        assert_eq!(one.p95(), Some(42));
        assert_eq!(one.json()["samples"], 1);
    }
}
