//! Live source tests (PLAN §2): the code the app runs, against the real package tools, on throwaway CI machines and
//! containers only. `ARCADE_CONTROL_LIVE` names `source:package` pairs, e.g. `pacman:cowsay,flatpak:org.example.App`.
//! For each: search finds it, Control's install plan installs it and the scan lists it, Control's removal plan removes
//! it and the scan no longer does. Pairs with `=` (`cargo=ripgrep`) are pre-installed by the workflow (sources whose
//! install Control leaves to their own tools) and only the scan and removal run. Unset: nothing runs.

use std::sync::atomic::AtomicBool;
use std::sync::Arc;

use arcade_control::exec::Exec;
use control_core::jobs::Executor;
use control_core::model::SourceId;
use control_core::plan::Plan;
use control_sources::{RemoveOpts, ScanCx, Source};

fn source(name: &str) -> Box<dyn Source> {
    let id = SourceId::ALL.into_iter().find(|s| s.as_str() == name).unwrap_or_else(|| panic!("no source {name}"));
    control_sources::all(control_core::settings::current_os()).into_iter().find(|s| s.id() == id).unwrap_or_else(|| panic!("{name} is not a source on this OS"))
}

fn execute(cx: &Arc<ScanCx>, plan: &Plan) {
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
}

fn listed(s: &dyn Source, cx: &ScanCx, package: &str) -> bool {
    s.scan(cx).unwrap_or_else(|e| panic!("{:?} scan: {e}", s.id())).iter().any(|r| r.id == package || r.name.eq_ignore_ascii_case(package))
}

#[test]
fn live_sources() {
    let Ok(spec) = std::env::var("ARCADE_CONTROL_LIVE") else {
        println!("ARCADE_CONTROL_LIVE is not set: skipped (CI only)");
        return;
    };
    let cx = Arc::new(ScanCx::system());
    for pair in spec.split(',').map(str::trim).filter(|p| !p.is_empty()) {
        let (name, package, preinstalled) = match pair.split_once('=') {
            Some((n, p)) => (n, p, true),
            None => {
                let (n, p) = pair.split_once(':').unwrap_or_else(|| panic!("{pair}: expected source:package"));
                (n, p, false)
            }
        };
        let s = source(name);
        println!("== {name}: {package}");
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
            execute(&cx, &plan);
        }
        assert!(listed(s.as_ref(), &cx, package), "{name}: {package} is not listed after installing it");
        let rec = s.scan(&cx).unwrap().into_iter().find(|r| r.id == package || r.name.eq_ignore_ascii_case(package)).unwrap();
        let plan = s.plan_remove(&cx, &[rec], RemoveOpts { data: false }).unwrap_or_else(|e| panic!("{name} removal plan: {e}"));
        assert!(!plan.review.method.is_empty(), "{name}: the review names no method");
        println!("  remove: {}", plan.review.method);
        execute(&cx, &plan);
        assert!(!listed(s.as_ref(), &cx, package), "{name}: {package} is still listed after removing it");
        println!("  ok");
    }
}
