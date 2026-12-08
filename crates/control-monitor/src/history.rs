//! The optional process history (SPEC §4.3, §9; decision 30): a ring buffer of the last hour, written by the small
//! sampler (`arcade-control --history`, with that setting on) so the Processes graphs start full when the window opens.
//!
//! `history.bin` (little-endian): magic `ACH1`, `u32` step in seconds, `u32` point count `n`, `n` total points, `u16`
//! series count, then per series a `u8` name length, the name (a process name, lower case) and `n` points. A point is
//! four `f32`: CPU %, memory bytes, network and disk bytes per second. Anything else is rejected, never repaired.

use std::collections::{HashMap, VecDeque};

use crate::sample::Snapshot;

const MAGIC: &[u8; 4] = b"ACH1";
/// One hour at the default step.
pub const CAPACITY: usize = 720;
pub const STEP_SECS: u32 = 5;
/// Process names kept per sample (by CPU, then memory), and series kept at most.
const TOP: usize = 24;
const MAX_SERIES: usize = 64;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Pt {
    pub cpu: f32,
    pub mem: f32,
    pub net: f32,
    pub disk: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    pub step: u32,
    pub totals: VecDeque<Pt>,
    /// Process name (lower case) → points aligned with `totals`.
    pub series: HashMap<String, VecDeque<Pt>>,
}

impl Default for Ring {
    fn default() -> Self {
        Ring { step: STEP_SECS, totals: VecDeque::new(), series: HashMap::new() }
    }
}

impl Ring {
    pub fn new() -> Ring {
        Ring::default()
    }

    /// Adds one sample: the totals, and every process summed by name.
    pub fn push(&mut self, s: &Snapshot) {
        let mut by_name: HashMap<String, Pt> = HashMap::new();
        for p in &s.procs {
            let e = by_name.entry(p.name.to_lowercase()).or_default();
            e.cpu += p.cpu;
            e.mem += p.mem as f32;
            e.net += p.net.unwrap_or(0) as f32;
            e.disk += p.disk as f32;
        }
        let total = Pt { cpu: s.cpu, mem: s.mem_used as f32, net: by_name.values().map(|p| p.net).sum(), disk: by_name.values().map(|p| p.disk).sum() };
        let mut top: Vec<(&String, &Pt)> = by_name.iter().collect();
        top.sort_by(|a, b| b.1.cpu.total_cmp(&a.1.cpu).then(b.1.mem.total_cmp(&a.1.mem)));
        let len = self.totals.len();
        for (name, _) in top.into_iter().take(TOP) {
            if !self.series.contains_key(name) && self.series.len() < MAX_SERIES {
                self.series.insert(name.clone(), std::iter::repeat_n(Pt::default(), len).collect());
            }
        }
        self.totals.push_back(total);
        for (name, v) in self.series.iter_mut() {
            v.push_back(by_name.get(name).copied().unwrap_or_default());
        }
        if self.totals.len() > CAPACITY {
            self.totals.pop_front();
            for v in self.series.values_mut() {
                v.pop_front();
            }
        }
        // A series that stayed at zero for the whole hour makes room for new ones.
        self.series.retain(|_, v| v.iter().any(|p| p.cpu > 0.0 || p.mem > 0.0));
    }

    /// The summed series of these process names (zeros where none ran).
    pub fn of(&self, names: &[String]) -> Vec<Pt> {
        let mut out = vec![Pt::default(); self.totals.len()];
        for n in names {
            if let Some(v) = self.series.get(&n.to_lowercase()) {
                for (o, p) in out.iter_mut().zip(v) {
                    o.cpu += p.cpu;
                    o.mem += p.mem;
                    o.net += p.net;
                    o.disk += p.disk;
                }
            }
        }
        out
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut b = Vec::with_capacity(16 + (self.series.len() + 1) * self.totals.len() * 16);
        b.extend_from_slice(MAGIC);
        b.extend_from_slice(&self.step.to_le_bytes());
        b.extend_from_slice(&(self.totals.len() as u32).to_le_bytes());
        let pts = |b: &mut Vec<u8>, v: &VecDeque<Pt>| {
            for p in v {
                for x in [p.cpu, p.mem, p.net, p.disk] {
                    b.extend_from_slice(&x.to_le_bytes());
                }
            }
        };
        pts(&mut b, &self.totals);
        let mut names: Vec<&String> = self.series.keys().filter(|n| n.len() <= 255).collect();
        names.sort();
        b.extend_from_slice(&(names.len() as u16).to_le_bytes());
        for n in names {
            b.push(n.len() as u8);
            b.extend_from_slice(n.as_bytes());
            pts(&mut b, &self.series[n]);
        }
        b
    }

    pub fn decode(b: &[u8]) -> Option<Ring> {
        let mut r = Reader { b, at: 0 };
        if r.take(4)? != MAGIC {
            return None;
        }
        let step = r.u32()?;
        let n = r.u32()? as usize;
        if n > CAPACITY * 4 || step == 0 {
            return None;
        }
        let totals = r.pts(n)?;
        let count = r.u16()? as usize;
        let mut series = HashMap::new();
        for _ in 0..count {
            let len = r.take(1)?[0] as usize;
            let name = std::str::from_utf8(r.take(len)?).ok()?.to_string();
            series.insert(name, r.pts(n)?);
        }
        (r.at == b.len()).then_some(Ring { step, totals, series })
    }
}

struct Reader<'a> {
    b: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> Option<&[u8]> {
        let s = self.b.get(self.at..self.at.checked_add(n)?)?;
        self.at += n;
        Some(s)
    }
    fn u32(&mut self) -> Option<u32> {
        Some(u32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn u16(&mut self) -> Option<u16> {
        Some(u16::from_le_bytes(self.take(2)?.try_into().ok()?))
    }
    fn f32(&mut self) -> Option<f32> {
        Some(f32::from_le_bytes(self.take(4)?.try_into().ok()?))
    }
    fn pts(&mut self, n: usize) -> Option<VecDeque<Pt>> {
        (0..n).map(|_| Some(Pt { cpu: self.f32()?, mem: self.f32()?, net: self.f32()?, disk: self.f32()? })).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sample::Proc;

    fn snap(cpu: f32, procs: &[(&str, f32, u64)]) -> Snapshot {
        Snapshot {
            cpu,
            mem_used: 1000,
            procs: procs.iter().map(|(n, c, m)| Proc { name: n.to_string(), cpu: *c, mem: *m, ..Default::default() }).collect(),
            ..Default::default()
        }
    }

    #[test]
    fn ring_sums_by_name_rolls_and_round_trips() {
        let mut r = Ring::new();
        r.push(&snap(10.0, &[("Firefox", 5.0, 100), ("firefox", 1.0, 50), ("bash", 0.0, 10)]));
        r.push(&snap(20.0, &[("bash", 2.0, 10)]));
        assert_eq!(r.totals.len(), 2);
        assert_eq!(r.series["firefox"].iter().map(|p| p.cpu).collect::<Vec<_>>(), vec![6.0, 0.0]);
        assert_eq!(r.of(&["Firefox".into(), "bash".into()])[1].cpu, 2.0);
        let back = Ring::decode(&r.encode()).unwrap();
        assert_eq!(back, r);
        for _ in 0..CAPACITY + 5 {
            r.push(&snap(1.0, &[("bash", 1.0, 10)]));
        }
        assert_eq!(r.totals.len(), CAPACITY);
        assert!(r.series.values().all(|v| v.len() == CAPACITY));
        assert!(!r.series.contains_key("firefox"), "an hour of zeros drops the series");
    }

    #[test]
    fn rejects_damage() {
        let mut r = Ring::new();
        r.push(&snap(10.0, &[("a", 1.0, 1)]));
        let b = r.encode();
        assert!(Ring::decode(&b[..b.len() - 1]).is_none());
        assert!(Ring::decode(&[b.as_slice(), &[0]].concat()).is_none());
        assert!(Ring::decode(b"XXXX").is_none());
        assert!(Ring::decode(&[]).is_none());
    }
}
