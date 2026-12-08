//! Live source tests (PLAN §2): the code the app runs, against the real package tools, on throwaway CI machines and
//! containers only. `ARCADE_CONTROL_LIVE` names `source:package` pairs, e.g. `pacman:cowsay,flatpak:org.example.App`.
//! For each: search finds it, Control's install plan installs it and the scan lists it, Control's removal plan removes
//! it and the scan no longer does. Pairs with `=` (`cargo=ripgrep`) are pre-installed by the workflow (sources whose
//! install Control leaves to their own tools, or apps planted the way their installers leave them) and only the scan
//! and removal run. Unset: nothing runs.
//!
//! A `+data` suffix (`flatpak:io.mpv.Mpv+data`) removes with "Also remove its data": every path the plan names for
//! the data must leave its place for the Trash, and Activity's Undo (the same restore the app calls) must put it back.
//!
//! `ARCADE_CONTROL_LIVE_PROMPTS` names a log the CI's polkit rule writes one `arcade-live-prompt` line to per password
//! prompt: each job may ask at most once (SPEC §6).

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use arcade_control::exec::Exec;
use control_core::jobs::Executor;
use control_core::model::SourceId;
use control_core::plan::{Plan, Step};
use control_sources::{RemoveOpts, ScanCx, Source};

fn source(name: &str) -> Box<dyn Source> {
    let id = SourceId::ALL.into_iter().find(|s| s.as_str() == name).unwrap_or_else(|| panic!("no source {name}"));
    control_sources::all(control_core::settings::current_os()).into_iter().find(|s| s.id() == id).unwrap_or_else(|| panic!("{name} is not a source on this OS"))
}

fn prompts() -> usize {
    std::env::var_os("ARCADE_CONTROL_LIVE_PROMPTS")
        .and_then(|p| std::fs::read_to_string(p).ok())
        .map(|t| t.lines().filter(|l| l.contains("arcade-live-prompt")).count())
        .unwrap_or(0)
}

/// Never a partial upgrade: pacman's `-Sy` only ever comes as `-Syu` (SPEC §6).
fn no_partial_upgrade(plan: &Plan) {
    let text = format!("{plan:?}");
    for (i, _) in text.match_indices("-Sy") {
        assert_eq!(text[i + 3..].chars().next(), Some('u'), "{}: a partial upgrade (-Sy without -u) in {text}", plan.title);
    }
}

fn execute(cx: &Arc<ScanCx>, plan: &Plan) {
    no_partial_upgrade(plan);
    let before = prompts();
    let exec = Exec { cx: cx.clone() };
    let cancel = AtomicBool::new(false);
    for step in &plan.steps {
        let mut out = String::new();
        let r = exec.run(
            step,
            &mut |l| {
                println!("    {l}");
                out.push_str(l);
                out.push('\n');
            },
            &cancel,
        );
        if let Err(e) = r {
            panic!("{}: step failed: {e}\n{out}", plan.title);
        }
    }
    let asked = prompts() - before;
    println!("  password prompts: {asked}");
    assert!(asked <= 1, "{}: {asked} password prompts in one job (SPEC §6: at most one)", plan.title);
    let elevated = plan.steps.iter().any(|s| matches!(s, Step::Elevated { .. }));
    if std::env::var_os("ARCADE_CONTROL_LIVE_PROMPTS").is_some() && elevated && !is_root() {
        assert_eq!(asked, 1, "{}: an elevated job must go through the password prompt", plan.title);
    }
}

fn is_root() -> bool {
    #[cfg(unix)]
    {
        // SAFETY: geteuid has no preconditions.
        extern "C" {
            fn geteuid() -> u32;
        }
        unsafe { geteuid() == 0 }
    }
    #[cfg(not(unix))]
    false
}

fn listed(s: &dyn Source, cx: &ScanCx, package: &str) -> bool {
    s.scan(cx).unwrap_or_else(|e| panic!("{:?} scan: {e}", s.id())).iter().any(|r| r.id == package || r.name.eq_ignore_ascii_case(package))
}

fn trashed(plan: &Plan) -> Vec<PathBuf> {
    plan.steps.iter().filter_map(|s| if let Step::Trash { paths } = s { Some(paths.clone()) } else { None }).flatten().collect()
}

#[test]
fn live_sources() {
    let Ok(spec) = std::env::var("ARCADE_CONTROL_LIVE") else {
        println!("ARCADE_CONTROL_LIVE is not set: skipped (CI only)");
        return;
    };
    let cx = Arc::new(ScanCx::system());
    for pair in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (pair, data) = match pair.strip_suffix("+data") {
            Some(p) => (p, true),
            None => (pair, false),
        };
        let (name, package, preinstalled) = match pair.split_once('=') {
            Some((n, p)) => (n, p, true),
            None => {
                let (n, p) = pair.split_once(':').unwrap_or_else(|| panic!("{pair}: expected source:package"));
                (n, p, false)
            }
        };
        let s = source(name);
        println!("== {name}: {package}{}", if data { " (with its data)" } else { "" });
        assert!(s.available(&cx), "{name} is not available on this machine");
        if !preinstalled {
            assert!(!listed(s.as_ref(), &cx, package), "{package} is already installed; the test needs a clean machine");
            let found = s.search(&cx, package).unwrap_or_else(|e| panic!("{name} search: {e}"));
            let hit = found
                .iter()
                .find(|a| a.id == package || a.name.eq_ignore_ascii_case(package))
                .unwrap_or_else(|| panic!("{name} search for {package} did not find it: {:?}", found.iter().map(|a| &a.id).collect::<Vec<_>>()));
            let plan = s.plan_install(&cx, hit).unwrap_or_else(|e| panic!("{name} install plan: {e}"));
            println!("  install: {}", plan.review.method);
            if s.id() == SourceId::Aur {
                assert!(plan.review.dry_run.contains("pkgname"), "AUR: the review must show the PKGBUILD before anything builds");
                println!("  PKGBUILD review: {} lines", plan.review.dry_run.lines().count());
            }
            execute(&cx, &plan);
        }
        assert!(listed(s.as_ref(), &cx, package), "{name}: {package} is not listed after installing it");
        let rec = s.scan(&cx).unwrap().into_iter().find(|r| r.id == package || r.name.eq_ignore_ascii_case(package)).unwrap();
        let plan = s.plan_remove(&cx, &[rec], RemoveOpts { data }).unwrap_or_else(|e| panic!("{name} removal plan: {e}"));
        assert!(!plan.review.method.is_empty(), "{name}: the review names no method");
        println!("  remove: {}", plan.review.method);
        let data_paths = trashed(&plan);
        if data {
            assert!(!plan.effects.data.is_empty(), "{name}: \"Also remove its data\" found no data for {package}");
            for (p, size) in &plan.effects.data {
                println!("  data: {} ({size} bytes)", p.display());
                assert!(data_paths.contains(p), "{name}: {} is data but the plan doesn't move it to the Trash", p.display());
            }
        }
        execute(&cx, &plan);
        assert!(!listed(s.as_ref(), &cx, package), "{name}: {package} is still listed after removing it");
        for p in &data_paths {
            assert!(!p.exists(), "{name}: {} is still in place after the removal", p.display());
        }
        if data && cfg!(not(target_os = "macos")) {
            // Activity's Undo for the data: the restore the app runs.
            let msg = arcade_control::exec::restore_trashed(&data_paths).unwrap_or_else(|e| panic!("{name}: Undo couldn't restore the data: {e}"));
            println!("  undo: {msg}");
            for p in &data_paths {
                assert!(p.exists(), "{name}: Undo didn't put {} back", p.display());
            }
        }
        println!("  ok");
    }
}
