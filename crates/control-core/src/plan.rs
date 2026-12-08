//! Plans: what a job will do, decided before anything runs, so the review can
//! show the exact effects (SPEC §4.1 "Uninstall review", §5 "Dry run").

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::model::SourceId;
use crate::ops::Op;

/// A program run as the user (through `arcade_link::process::command`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Cmd {
    pub program: String,
    pub args: Vec<String>,
    #[serde(default)]
    pub env: Vec<(String, String)>,
    /// Folder to run in.
    #[serde(default)]
    pub cwd: Option<PathBuf>,
    /// Exit codes besides 0 that still mean done, e.g. `launchctl bootout` of an agent that isn't loaded (3).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ok_codes: Vec<i32>,
}

impl Cmd {
    pub fn new(program: &str, args: &[&str]) -> Cmd {
        Cmd { program: program.into(), args: args.iter().map(|s| s.to_string()).collect(), ..Default::default() }
    }
    pub fn arg(mut self, a: impl Into<String>) -> Cmd {
        self.args.push(a.into());
        self
    }
    pub fn args<I: IntoIterator<Item = S>, S: Into<String>>(mut self, a: I) -> Cmd {
        self.args.extend(a.into_iter().map(Into::into));
        self
    }
    pub fn ok_code(mut self, code: i32) -> Cmd {
        self.ok_codes.push(code);
        self
    }
    pub fn env(mut self, k: &str, v: &str) -> Cmd {
        self.env.push((k.into(), v.into()));
        self
    }
    /// The command as one line for reviews and logs.
    pub fn display(&self) -> String {
        let mut s = self.program.clone();
        for a in &self.args {
            s.push(' ');
            s.push_str(&crate::text::shell_quote(a));
        }
        s
    }
}

/// What must hold after the job (SPEC §4.1: "the review's promise is checked").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "check", rename_all = "kebab-case")]
pub enum Check {
    /// The record is gone from its source after a re-scan.
    Gone { source: SourceId, id: String },
    /// The record is present (installs, updates: at `version` if given).
    Present {
        source: SourceId,
        id: String,
        #[serde(default)]
        version: Option<String>,
    },
    /// The path no longer exists.
    PathGone { path: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "step", rename_all = "kebab-case")]
pub enum Step {
    Run {
        cmd: Cmd,
    },
    /// One elevation for all ops in it (one prompt per job, SPEC §6).
    Elevated {
        ops: Vec<Op>,
    },
    /// Moved to the Trash, never deleted.
    Trash {
        paths: Vec<PathBuf>,
    },
    /// A Link call (Tools install/uninstall requests, an Arcade app's settings).
    Link {
        app: String,
        action: String,
        #[serde(default)]
        input: Option<String>,
    },
    /// Ask an app to quit before removing it.
    Quit {
        pids: Vec<u32>,
        name: String,
    },
    Verify {
        checks: Vec<Check>,
    },
    /// Writes one of the user's own files atomically (an autostart override).
    /// Never used for shell, desktop or compositor config (SPEC §5).
    Write {
        path: PathBuf,
        text: String,
    },
    /// A note the job log shows (e.g. "Finish in the uninstaller window").
    Note {
        text: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Elevation {
    #[default]
    None,
    /// One system prompt for the whole job.
    Once,
}

/// What the review promises.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Effects {
    /// Items that go, with sizes where known: ("zen-browser-bin 1.23.4b", Some(212 MB)).
    pub removes: Vec<(String, Option<u64>)>,
    /// Dependencies that become unneeded and go with it.
    pub also_removes: Vec<(String, Option<u64>)>,
    pub installs: Vec<(String, Option<u64>)>,
    /// Data folders moved to the Trash.
    pub data: Vec<(PathBuf, u64)>,
    /// Bytes freed (negative for installs).
    pub freed: i64,
    /// Apps quit first.
    pub quits: Vec<String>,
}

/// The review pane text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Review {
    pub title: String,
    /// The exact method in words ("pacman -Rns (asks for your password)").
    pub method: String,
    /// Warnings shown in a red card (protected, running, kernel in the set).
    pub warnings: Vec<String>,
    /// For protected items: the name the user must type.
    pub confirm_name: Option<String>,
    /// Raw dry-run output behind "Copy details".
    pub dry_run: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, Default)]
pub struct Plan {
    pub title: String,
    pub steps: Vec<Step>,
    pub effects: Effects,
    pub elevation: Elevation,
    pub review: Review,
    /// Sources to re-scan afterwards.
    pub rescan: Vec<SourceId>,
}

impl Plan {
    pub fn new(title: impl Into<String>) -> Plan {
        let title = title.into();
        Plan { review: Review { title: title.clone(), ..Default::default() }, title, ..Default::default() }
    }

    pub fn step(mut self, s: Step) -> Plan {
        if matches!(s, Step::Elevated { .. }) {
            self.elevation = Elevation::Once;
        }
        self.steps.push(s);
        self
    }

    /// Joins plans of one source family into one job with one elevation
    /// (batch uninstall, Update all; SPEC §4.1).
    pub fn combine(title: impl Into<String>, plans: Vec<Plan>) -> Plan {
        let mut out = Plan::new(title);
        let mut ops: Vec<Op> = Vec::new();
        let mut before = Vec::new();
        let mut after = Vec::new();
        for p in plans {
            out.effects.removes.extend(p.effects.removes);
            out.effects.also_removes.extend(p.effects.also_removes);
            out.effects.installs.extend(p.effects.installs);
            out.effects.data.extend(p.effects.data);
            out.effects.freed += p.effects.freed;
            out.effects.quits.extend(p.effects.quits);
            out.review.warnings.extend(p.review.warnings);
            if out.review.method.is_empty() {
                out.review.method = p.review.method;
            }
            if !p.review.dry_run.is_empty() {
                out.review.dry_run.push_str(&p.review.dry_run);
                out.review.dry_run.push('\n');
            }
            for r in p.rescan {
                if !out.rescan.contains(&r) {
                    out.rescan.push(r);
                }
            }
            for s in p.steps {
                match s {
                    Step::Elevated { ops: o } => ops.extend(o),
                    Step::Quit { .. } => before.push(s),
                    other => after.push(other),
                }
            }
        }
        out.steps.extend(before);
        if !ops.is_empty() {
            out.steps.push(Step::Elevated { ops: merge_ops(ops) });
            out.elevation = Elevation::Once;
        }
        // Verify steps last.
        after.sort_by_key(|s| matches!(s, Step::Verify { .. }));
        out.steps.extend(after);
        out
    }

    pub fn ops(&self) -> Vec<&Op> {
        self.steps
            .iter()
            .flat_map(|s| match s {
                Step::Elevated { ops } => ops.iter().collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .collect()
    }
}

/// `pacman -Rns a` + `pacman -Rns b` → `pacman -Rns a b` (one transaction).
fn merge_ops(ops: Vec<Op>) -> Vec<Op> {
    let mut out: Vec<Op> = Vec::new();
    for op in ops {
        match (out.last_mut(), op) {
            (Some(Op::PacmanRemove { packages: a, cascade_deps: ca }), Op::PacmanRemove { packages: b, cascade_deps: cb }) if *ca == cb => a.extend(b),
            (Some(Op::PacmanInstall { packages: a }), Op::PacmanInstall { packages: b }) => a.extend(b),
            (Some(Op::SnapRefresh { names: a }), Op::SnapRefresh { names: b }) => a.extend(b),
            (_, op) => out.push(op),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combine_batches_into_one_elevation() {
        let a = Plan::new("Uninstall A")
            .step(Step::Quit { pids: vec![1], name: "A".into() })
            .step(Step::Elevated { ops: vec![Op::PacmanRemove { packages: vec!["a".into()], cascade_deps: true }] })
            .step(Step::Verify { checks: vec![Check::Gone { source: SourceId::Pacman, id: "a".into() }] });
        let mut b = Plan::new("Uninstall B").step(Step::Elevated { ops: vec![Op::PacmanRemove { packages: vec!["b".into()], cascade_deps: true }] });
        b.effects.freed = 10;
        b.rescan = vec![SourceId::Pacman];
        let c = Plan::combine("Uninstall 2 apps", vec![a, b]);
        assert_eq!(c.elevation, Elevation::Once);
        assert_eq!(c.ops(), vec![&Op::PacmanRemove { packages: vec!["a".into(), "b".into()], cascade_deps: true }]);
        assert!(matches!(c.steps[0], Step::Quit { .. }));
        assert!(matches!(c.steps.last().unwrap(), Step::Verify { .. }));
        assert_eq!(c.effects.freed, 10);
        assert_eq!(c.rescan, vec![SourceId::Pacman]);
    }

    #[test]
    fn cmd_display_quotes() {
        let c = Cmd::new("flatpak", &["uninstall", "--user", "-y"]).arg("com.discordapp.Discord");
        assert_eq!(c.display(), "flatpak uninstall --user -y com.discordapp.Discord");
        assert_eq!(Cmd::new("sh", &["-c", "a b"]).display(), "sh -c 'a b'");
    }

    #[test]
    fn plan_round_trips() {
        let p = Plan::new("x").step(Step::Trash { paths: vec!["/tmp/a".into()] });
        let j = serde_json::to_string(&p).unwrap();
        assert_eq!(serde_json::from_str::<Plan>(&j).unwrap(), p);
    }
}
