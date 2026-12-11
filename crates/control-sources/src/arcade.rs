//! Arcade apps (SPEC §1 "Boundaries"): listed from Link install receipts; every
//! change goes to Arcade Tools over Link, or without Tools to the app's own
//! `--uninstall [--remove-data]` (ARCADE_APP CLI-5).

use std::path::PathBuf;

use control_core::model::{Kind, Record, SourceId};
use control_core::plan::{Check, Cmd, Plan, Step};

use crate::{Details, RemoveOpts, ScanCx, Source};

pub struct Arcade;

/// The data folders an Arcade app keeps (`arcade/<name>` in the platform folders).
pub fn data_dirs(cx: &ScanCx, id: &str) -> Vec<(PathBuf, u64)> {
    let name = id.strip_prefix("arcade.").unwrap_or(id);
    let mut v = Vec::new();
    for root in [&cx.config_home, &cx.data_home, &cx.cache_home] {
        let p = root.join("arcade").join(name);
        if p.is_dir() {
            let s = crate::tree_size(&p);
            v.push((p, s));
        }
    }
    v.sort();
    v.dedup_by(|a, b| a.0 == b.0);
    v
}

fn tools_installed(cx: &ScanCx) -> bool {
    cx.link.manifest("arcade.tools").is_file()
}

impl Source for Arcade {
    fn id(&self) -> SourceId {
        SourceId::Arcade
    }
    fn available(&self, cx: &ScanCx) -> bool {
        arcade_link::receipt::Store::new(&cx.link).dir().is_dir()
    }
    fn scan(&self, cx: &ScanCx) -> Result<Vec<Record>, String> {
        let store = arcade_link::receipt::Store::new(&cx.link);
        let catalog = arcade_link::catalog::Catalog::load(&cx.link);
        let mut out = Vec::new();
        let Ok(rd) = std::fs::read_dir(store.dir()) else { return Ok(out) };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_none_or(|x| x != "json") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&p) else { continue };
            let Ok(rc) = arcade_link::receipt::Receipt::from_json(&text) else { continue };
            let mut r = Record::new(SourceId::Arcade, &rc.id, catalog.name(&rc.id)).with_version(&rc.version).with_kind(Kind::App);
            r.description = catalog.tagline(&rc.id);
            r.install_path = Some(rc.path.clone());
            r.size = std::fs::metadata(&rc.path).ok().map(|m| {
                if m.is_dir() {
                    crate::tree_size(&rc.path)
                } else if let Some(dir) = windows_install_dir(&rc.path) {
                    crate::tree_size(dir)
                } else {
                    m.len()
                }
            });
            r.launcher = Some(format!("dev.arcade.{}", capitalise(rc.id.trim_start_matches("arcade."))));
            r.scope = Some("user".into());
            r.extra.insert("channel".into(), rc.channel.clone());
            if let Some(a) = &rc.integration.autostart {
                r.extra.insert("autostart".into(), a.display().to_string());
            }
            r.uninstaller = Some(format!("{} --uninstall", rc.path.display()));
            out.push(r);
        }
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }
    fn details(&self, cx: &ScanCx, rec: &Record) -> Result<Details, String> {
        Ok(Details {
            data: data_dirs(cx, &rec.id),
            fields: vec![(
                "Managed by".into(),
                if tools_installed(cx) { "Arcade Tools".into() } else { "Its own installer (Arcade Tools isn't installed)".into() },
            )],
            ..Default::default()
        })
    }
    fn plan_remove(&self, cx: &ScanCx, recs: &[Record], opts: RemoveOpts) -> Result<Plan, String> {
        let mut plan = Plan::new(if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} Arcade apps", recs.len()) });
        let tools = tools_installed(cx);
        for r in recs {
            if tools {
                plan = plan.step(Step::Link { app: "arcade.tools".into(), action: "tools.uninstall".into(), input: Some(r.id.clone()) });
            } else {
                let exe = r.install_path.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
                let mut cmd = Cmd::new(&exe, &["--uninstall", "--silent"]);
                if opts.data {
                    cmd = cmd.arg("--remove-data");
                }
                plan = plan.step(Step::Run { cmd });
            }
            plan.effects.removes.push((format!("{} {}", r.name, r.version), r.size));
            if opts.data {
                plan.effects.data.extend(data_dirs(cx, &r.id));
            }
        }
        plan.review.method =
            if tools { "Arcade Tools uninstalls it (receipts, tray hosting and rollbacks stay right)".into() } else { "Runs the app's own --uninstall".into() };
        plan.steps.push(Step::Verify { checks: recs.iter().map(|r| Check::Gone { source: SourceId::Arcade, id: r.id.clone() }).collect() });
        plan.rescan = vec![SourceId::Arcade];
        Ok(plan)
    }
}

/// On Windows, Arcade receipts record the `.exe` inside the app's install folder
/// (e.g. `%LOCALAPPDATA%\Programs\Arcade Clipboard\clipboard.exe`); measuring
/// that folder gives the real installed size instead of just the launcher stub.
fn windows_install_dir(path: &std::path::Path) -> Option<&std::path::Path> {
    let is_exe = path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("exe"));
    if !is_exe {
        return None;
    }
    let dir = path.parent()?;
    let grandparent = dir.parent()?.file_name()?.to_str()?;
    let dedicated = grandparent.eq_ignore_ascii_case("Programs")
        || grandparent.eq_ignore_ascii_case("Program Files")
        || grandparent.eq_ignore_ascii_case("Program Files (x86)");
    dedicated.then_some(dir)
}

pub fn capitalise(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}
