//! The activity log (SPEC §4.9): every job with its log, result and time, kept
//! 90 days as schema-versioned NDJSON, one file per month.

use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const SCHEMA: u32 = 1;
pub const KEEP_DAYS: i64 = 90;
const MAX_LOG_LINES: usize = 2000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    Ok,
    Failed,
    Cancelled,
    /// Done, but the verification found something left (SPEC §4.1).
    Partial,
}

/// What Activity can undo or roll back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "undo", rename_all = "kebab-case")]
pub enum Undo {
    /// A startup entry switched on/off.
    Startup { id: String, enabled: bool },
    /// A service enabled/disabled or started/stopped; `scope` is "user" or "system".
    Service { unit: String, scope: String, enabled: bool },
    /// Files moved to the Trash: restore them.
    Trash { paths: Vec<PathBuf> },
    /// A Flatpak permission override: reset it.
    Permission { app: String },
    /// A snapshot taken before an update: roll back with the tool.
    Snapshot { tool: String, id: String },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub schema: u32,
    pub id: String,
    /// Unix milliseconds.
    pub started: i64,
    pub finished: i64,
    pub title: String,
    /// "uninstall", "install", "update", "startup", "service", "cleanup", "storage", "permission", "snapshot", "quit".
    pub kind: String,
    pub outcome: Outcome,
    /// The toast line ("Uninstalled Discord. Freed 1.5 GB.").
    pub summary: String,
    #[serde(default)]
    pub log: Vec<String>,
    #[serde(default)]
    pub undo: Option<Undo>,
    #[serde(default)]
    pub undone: bool,
}

impl Entry {
    pub fn new(id: &str, title: &str, kind: &str, started: i64) -> Entry {
        Entry {
            schema: SCHEMA,
            id: id.into(),
            started,
            finished: started,
            title: title.into(),
            kind: kind.into(),
            outcome: Outcome::Ok,
            summary: String::new(),
            log: Vec::new(),
            undo: None,
            undone: false,
        }
    }
}

/// UTC year-month of a Unix-ms time (civil-from-days; no date crate).
pub fn year_month(ms: i64) -> (i64, u32) {
    let days = ms.div_euclid(86_400_000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m)
}

pub struct Log {
    dir: PathBuf,
}

impl Log {
    pub fn new(dir: &Path) -> Log {
        Log { dir: dir.to_path_buf() }
    }

    fn file_for(&self, ms: i64) -> PathBuf {
        let (y, m) = year_month(ms);
        self.dir.join(format!("{y:04}-{m:02}.ndjson"))
    }

    /// Appends one entry (one line, written with a single write call).
    pub fn append(&self, e: &Entry) -> io::Result<()> {
        std::fs::create_dir_all(&self.dir)?;
        let mut e = e.clone();
        if e.log.len() > MAX_LOG_LINES {
            let cut = e.log.len() - MAX_LOG_LINES;
            e.log.drain(..cut);
            e.log.insert(0, format!("… {cut} earlier lines not kept"));
        }
        let mut line = serde_json::to_string(&e).map_err(io::Error::other)?;
        line.push('\n');
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(self.file_for(e.started))?;
        f.write_all(line.as_bytes())
    }

    /// Entries, newest first. Later lines with the same id replace earlier ones
    /// (marking an entry undone appends a new version of it).
    pub fn entries(&self) -> Vec<Entry> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&self.dir)
            .map(|d| d.filter_map(|e| e.ok().map(|e| e.path())).filter(|p| p.extension().is_some_and(|x| x == "ndjson")).collect())
            .unwrap_or_default();
        files.sort();
        let mut out: Vec<Entry> = Vec::new();
        for f in files {
            let Ok(file) = std::fs::File::open(&f) else { continue };
            for line in io::BufReader::new(file).lines().map_while(Result::ok) {
                let Ok(e) = serde_json::from_str::<Entry>(&line) else { continue };
                if e.schema > SCHEMA {
                    continue;
                }
                if let Some(old) = out.iter_mut().find(|x| x.id == e.id) {
                    *old = e;
                } else {
                    out.push(e);
                }
            }
        }
        out.sort_by(|a, b| b.started.cmp(&a.started));
        out
    }

    pub fn mark_undone(&self, id: &str) -> io::Result<()> {
        let Some(mut e) = self.entries().into_iter().find(|e| e.id == id) else {
            return Err(io::Error::new(io::ErrorKind::NotFound, "no such activity"));
        };
        e.undone = true;
        self.append(&e)
    }

    /// Removes month files whose newest possible entry is older than 90 days.
    pub fn prune(&self, now_ms: i64) -> usize {
        let cutoff = now_ms - KEEP_DAYS * 86_400_000;
        let (cy, cm) = year_month(cutoff);
        let mut removed = 0;
        if let Ok(d) = std::fs::read_dir(&self.dir) {
            for e in d.flatten() {
                let name = e.file_name().to_string_lossy().to_string();
                let Some(stem) = name.strip_suffix(".ndjson") else { continue };
                let mut parts = stem.split('-');
                let (Some(y), Some(m)) = (parts.next().and_then(|y| y.parse::<i64>().ok()), parts.next().and_then(|m| m.parse::<u32>().ok())) else {
                    continue;
                };
                if (y, m) < (cy, cm) && std::fs::remove_file(e.path()).is_ok() {
                    removed += 1;
                }
            }
        }
        removed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn months() {
        assert_eq!(year_month(0), (1970, 1));
        assert_eq!(year_month(1_764_979_200_000), (2025, 12)); // 2025-12-06
        assert_eq!(year_month(1_709_164_800_000), (2024, 2)); // 2024-02-29
    }

    #[test]
    fn append_read_undo_prune() {
        let d = crate::files::temp_dir("activity");
        let log = Log::new(&d);
        let now = 1_796_601_600_000; // 2026-12-07
        let mut a = Entry::new("a", "Uninstall Discord", "uninstall", now - 1000);
        a.summary = "Uninstalled Discord. Freed 1.5 GB.".into();
        a.log = (0..2100).map(|i| format!("line {i}")).collect();
        log.append(&a).unwrap();
        let mut b = Entry::new("b", "Turn off Steam at login", "startup", now);
        b.undo = Some(Undo::Startup { id: "steam.desktop".into(), enabled: true });
        log.append(&b).unwrap();
        let old = Entry::new("c", "Old", "update", now - 200 * 86_400_000);
        log.append(&old).unwrap();
        let e = log.entries();
        assert_eq!(e.len(), 3);
        assert_eq!(e[0].id, "b");
        assert_eq!(e[1].log.len(), MAX_LOG_LINES + 1);
        log.mark_undone("b").unwrap();
        let e = log.entries();
        assert_eq!(e.len(), 3);
        assert!(e[0].undone);
        assert_eq!(log.prune(now), 1);
        assert_eq!(log.entries().len(), 2);
    }
}
