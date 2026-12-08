//! Snapshots before risky jobs and Roll back (SPEC §4.9): snapper or
//! Timeshift (Linux), System Restore (Windows), local Time Machine snapshots
//! (macOS). Taken inside the job's single elevated step, so no extra prompt.

use control_core::ops::Op;
use control_core::plan::{Cmd, Plan, Step};
use control_core::settings::SnapshotPolicy;
use control_sources::ScanCx;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum Tool {
    Snapper { config: String },
    Timeshift,
    RestorePoint,
    Tmutil,
}

impl Tool {
    pub fn label(&self) -> &'static str {
        match self {
            Tool::Snapper { .. } => "snapper",
            Tool::Timeshift => "Timeshift",
            Tool::RestorePoint => "System Restore",
            Tool::Tmutil => "Time Machine local snapshot",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Snap {
    pub id: String,
    pub when: String,
    pub description: String,
    pub ours: bool,
}

pub fn tool(cx: &ScanCx) -> Option<Tool> {
    match cx.os {
        "linux" => {
            if cx.runner.exists("snapper") && cx.sys("/etc/snapper/configs/root").exists() {
                Some(Tool::Snapper { config: "root".into() })
            } else if cx.runner.exists("timeshift") && cx.sys("/etc/timeshift/timeshift.json").exists() {
                Some(Tool::Timeshift)
            } else {
                None
            }
        }
        "windows" => Some(Tool::RestorePoint),
        _ => Some(Tool::Tmutil),
    }
}

/// The op to put first in the job's elevated step, when the policy asks for one.
pub fn op_for(tool: &Tool, title: &str) -> Op {
    let description = format!("arcade-control: before {title}");
    match tool {
        Tool::Snapper { config } => Op::SnapperCreate { config: config.clone(), description },
        Tool::Timeshift => Op::TimeshiftCreate { comment: description },
        Tool::RestorePoint => Op::Checkpoint { description },
        Tool::Tmutil => Op::TmutilSnapshot,
    }
}

/// Adds a snapshot to a plan that changes system packages, per the setting.
/// `core` is true when the plan touches protected (core) packages.
pub fn apply(plan: &mut Plan, policy: SnapshotPolicy, tool: Option<&Tool>, core: bool) -> bool {
    let want = match policy {
        SnapshotPolicy::Never => false,
        SnapshotPolicy::Always => true,
        SnapshotPolicy::CoreOnly => core,
    };
    let Some(tool) = tool.filter(|_| want && !plan.ops().is_empty()) else { return false };
    let op = op_for(tool, &plan.title);
    if let Some(Step::Elevated { ops }) = plan.steps.iter_mut().find(|s| matches!(s, Step::Elevated { .. })) {
        ops.insert(0, op);
        plan.review.warnings.push(format!("A {} is taken first, so you can roll back.", tool.label()));
        true
    } else {
        false
    }
}

pub fn list(cx: &ScanCx) -> Vec<Snap> {
    match tool(cx) {
        Some(Tool::Snapper { config }) => cx.run_ok("snapper", &["-c", &config, "--jsonout", "list"]).map(|j| parse_snapper(&j, &config)).unwrap_or_default(),
        Some(Tool::Timeshift) => Vec::new(), // `timeshift --list` needs root; Roll back opens Timeshift.
        Some(Tool::RestorePoint) => {
            let s = "$o=Get-ComputerRestorePoint -ErrorAction SilentlyContinue|Select-Object SequenceNumber,Description,@{n='When';e={$_.ConvertToDateTime($_.CreationTime).ToString('s')}};ConvertTo-Json -InputObject @($o) -Compress";
            control_sources::windows::ps(cx, "restore-points", s)
                .ok()
                .and_then(|j| serde_json::from_str::<serde_json::Value>(j.trim_start_matches('\u{feff}')).ok())
                .and_then(|v| v.as_array().cloned())
                .unwrap_or_default()
                .iter()
                .map(|r| {
                    let d = r["Description"].as_str().unwrap_or("").to_string();
                    Snap {
                        id: r["SequenceNumber"].to_string(),
                        when: r["When"].as_str().unwrap_or("").into(),
                        ours: d.starts_with("arcade-control"),
                        description: d,
                    }
                })
                .collect()
        }
        Some(Tool::Tmutil) => cx
            .run_ok("tmutil", &["listlocalsnapshots", "/"])
            .map(|t| {
                t.lines()
                    .filter(|l| l.starts_with("com.apple.TimeMachine."))
                    .map(|l| Snap {
                        id: l.into(),
                        when: l.trim_start_matches("com.apple.TimeMachine.").trim_end_matches(".local").into(),
                        description: "Local snapshot".into(),
                        ours: false,
                    })
                    .collect()
            })
            .unwrap_or_default(),
        None => Vec::new(),
    }
}

pub fn parse_snapper(json: &str, config: &str) -> Vec<Snap> {
    let v: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    v[config]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|s| s["number"].as_u64().unwrap_or(0) > 0)
        .map(|s| {
            let d = s["description"].as_str().unwrap_or("").to_string();
            Snap { id: s["number"].to_string(), when: s["date"].as_str().unwrap_or("").into(), ours: d.starts_with("arcade-control"), description: d }
        })
        .collect()
}

/// Roll back: system rollback needs a reboot and the tool's own care, so
/// Control explains the steps and opens the tool rather than reverting live.
pub fn rollback(cx: &ScanCx, snap: &Snap) -> (String, Option<Cmd>) {
    match tool(cx) {
        Some(Tool::Snapper { .. }) => (
            format!(
                "Boot into snapshot {} from your boot menu (or run `snapper rollback {}` and restart). Control doesn't roll back a running system.",
                snap.id, snap.id
            ),
            None,
        ),
        Some(Tool::Timeshift) => ("Timeshift opens; pick the snapshot and Restore.".into(), Some(Cmd::new("timeshift-launcher", &[]))),
        Some(Tool::RestorePoint) => ("System Restore opens; pick the restore point and follow it.".into(), Some(Cmd::new("rstrui.exe", &[]))),
        Some(Tool::Tmutil) => ("Restore from a local snapshot in macOS Recovery → Restore from Time Machine.".into(), None),
        None => ("No snapshot tool is set up.".into(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use control_sources::fixture;

    #[test]
    fn snapper_and_apply() {
        let s = parse_snapper(&fixture("snapper/0.11/list.json"), "root");
        assert_eq!(s.len(), 2);
        assert!(s[1].ours && !s[0].ours);
        // Recorded on Ubuntu 24.04 (snapper 0.10.6) in CI, `snapper -c root --jsonout list` after Control's pre/post pair.
        let r = parse_snapper(&fixture("snapper/0.10.6/list-jsonout.json"), "root");
        assert_eq!(r.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["1", "2"]);
        assert!(r.iter().all(|x| x.ours && x.when.starts_with("2026-12-08 08:55:0")));
        let mut p =
            Plan::new("Uninstall linux-zen").step(Step::Elevated { ops: vec![Op::PacmanRemove { packages: vec!["linux-zen".into()], cascade_deps: true }] });
        let t = Tool::Snapper { config: "root".into() };
        assert!(!apply(&mut p.clone(), SnapshotPolicy::CoreOnly, Some(&t), false));
        assert!(apply(&mut p, SnapshotPolicy::CoreOnly, Some(&t), true));
        assert!(matches!(p.ops()[0], Op::SnapperCreate { .. }));
        assert!(p.ops().iter().all(|o| o.validate().is_ok()));
    }
}
