//! Live system tests (LOCAL-PROMPTS A–E, the parts a throwaway machine can do): Startup, services, processes, storage,
//! cleanup and System info, through the same plans and code the app runs, against the real OS. CI runners and
//! containers only: `ARCADE_CONTROL_LIVE_SYSTEM=1`. Unset: nothing runs.
//!
//! Each check plants what a user's machine would have (an autostart entry, a Run-key value, a LaunchAgent, an app whose
//! helper outlives it, a removed app's data folder), drives Control's plan, checks the system afterwards, and puts
//! things back with the plan the Undo button runs.

use arcade_link::process::command;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arcade_control::exec::Exec;
use control_core::jobs::Executor;
use control_core::plan::{Plan, Step};
use control_core::protected::Protected;
use control_monitor::{group, GroupKind, Hints};
use control_sources::ScanCx;
use control_system::startup::{self, Item, Origin};

fn execute(cx: &Arc<ScanCx>, plan: &Plan) {
    let exec = Exec { cx: cx.clone() };
    let cancel = AtomicBool::new(false);
    for step in &plan.steps {
        let mut out = String::new();
        if let Err(e) = exec.run(
            step,
            &mut |l| {
                out.push_str(l);
                out.push('\n');
            },
            &cancel,
        ) {
            panic!("{}: step failed: {e}\n{out}", plan.title);
        }
    }
}

fn wait_for(what: &str, secs: u64, mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(secs);
    while !f() {
        assert!(Instant::now() < end, "timed out after {secs} s: {what}");
        std::thread::sleep(Duration::from_millis(200));
    }
}

fn pass(what: &str) {
    println!("PASS {what}");
}

#[test]
fn live_system() {
    if std::env::var_os("ARCADE_CONTROL_LIVE_SYSTEM").is_none() {
        println!("ARCADE_CONTROL_LIVE_SYSTEM is not set: skipped (CI only)");
        return;
    }
    let cx = Arc::new(ScanCx::system());
    let work = std::env::temp_dir().join(format!("control-live-{}", std::process::id()));
    std::fs::create_dir_all(&work).unwrap();
    startup_entries(&cx);
    #[cfg(target_os = "linux")]
    user_service(&cx);
    #[cfg(target_os = "linux")]
    snapshots(&cx);
    processes(&work);
    storage(&work);
    cleanup(&cx);
    system(&cx);
    let _ = std::fs::remove_dir_all(&work);
}

// ---------------------------------------------------------------- Snapshots before changes (LOCAL-PROMPTS B4)

/// A real snapper pre/post pair around a real elevated change (a snap install), in the one password prompt.
/// `ARCADE_CONTROL_LIVE_SNAPPER=1` on a runner with a snapper `root` config; elsewhere skipped.
#[cfg(target_os = "linux")]
fn snapshots(cx: &Arc<ScanCx>) {
    use control_core::ops::Op;
    use control_core::settings::SnapshotPolicy;
    use control_system::snapshots::{self, Tool};
    if std::env::var_os("ARCADE_CONTROL_LIVE_SNAPPER").is_none() {
        println!("SKIP snapshots: ARCADE_CONTROL_LIVE_SNAPPER is not set");
        return;
    }
    let tool = snapshots::tool(cx).expect("snapper with a root config is set up on this runner");
    assert!(matches!(tool, Tool::Snapper { .. }), "expected snapper, found {tool:?}");
    let snap = control_sources::all("linux").into_iter().find(|s| s.id() == control_core::model::SourceId::Snap).unwrap();
    let hit = snap.search(cx, "hello-world").unwrap().into_iter().find(|a| a.id == "hello-world").expect("snap search finds hello-world");
    let mut plan = snap.plan_install(cx, &hit).unwrap();
    assert!(snapshots::apply(&mut plan, SnapshotPolicy::Always, Some(&tool), false), "the plan takes a snapshot first");
    assert!(matches!(plan.ops()[0], Op::SnapperCreate { .. }));
    let before = snapshots::list(cx).len();
    let prompts =
        || std::env::var_os("ARCADE_CONTROL_LIVE_PROMPTS").and_then(|p| std::fs::read_to_string(p).ok()).map_or(0, |s| s.matches("arcade-live-prompt").count());
    let asked = prompts();
    let exec = Exec { cx: cx.clone() };
    let cancel = AtomicBool::new(false);
    let mut log = String::new();
    for step in &plan.steps {
        exec.run(
            step,
            &mut |l| {
                log.push_str(l);
                log.push('\n');
            },
            &cancel,
        )
        .unwrap_or_else(|e| panic!("snapshot + install: {e}\n{log}"));
    }
    let pre =
        log.lines().find_map(|l| l.strip_prefix("Snapshot ")?.strip_suffix(" taken (pre)")).unwrap_or_else(|| panic!("no pre snapshot in the log:\n{log}"));
    assert!(log.contains(&format!("Snapshot pair {pre} taken (post)")), "no post snapshot after the change:\n{log}");
    if std::env::var_os("ARCADE_CONTROL_LIVE_PROMPTS").is_some() {
        assert_eq!(prompts() - asked, 1, "the snapshots and the install share one password prompt");
    }
    let after = snapshots::list(cx);
    // Recorded for fixtures/snapper: the output Control parses.
    let o = cx.runner.run("snapper", &["-c", "root", "--jsonout", "list"]).unwrap();
    println!("snapper --jsonout list (exit {}):\n{}{}", o.code, o.stdout, o.stderr);
    assert_eq!(after.len(), before + 2, "a pre/post pair, read {after:#?}");
    assert!(after.iter().any(|s| s.id == pre && s.ours), "the pre snapshot {pre} is listed as Control's: {after:#?}");
    let raw = command("snapper").args(["-c", "root", "list"]).output().unwrap();
    println!("{}", String::from_utf8_lossy(&raw.stdout));
    let rm = snap.scan(cx).unwrap().into_iter().find(|r| r.id == "hello-world").expect("hello-world installed");
    execute(cx, &snap.plan_remove(cx, &[rm], control_sources::RemoveOpts::default()).unwrap());
    pass(&format!("snapper pre/post pair {pre} around a snap install, in one job"));
}

// ---------------------------------------------------------------- Startup (LOCAL-PROMPTS C2, D5, E5)

fn find(cx: &ScanCx, pred: impl Fn(&Item) -> bool) -> Option<Item> {
    startup::list(cx).into_iter().find(|i| pred(i))
}

/// Off, then on again, each through Control's plan; the entry is never deleted.
fn round_trip(cx: &Arc<ScanCx>, what: &str, pred: impl Fn(&Item) -> bool + Copy, file: Option<&Path>) {
    let item = find(cx, pred).unwrap_or_else(|| panic!("{what}: not on the Startup page: {:#?}", startup::list(cx)));
    assert!(item.enabled, "{what}: listed as off before the test switched it off");
    assert!(item.locked.is_none(), "{what}: locked ({:?})", item.locked);
    execute(cx, &startup::toggle(cx, &item, false).unwrap());
    let off = find(cx, pred).unwrap_or_else(|| panic!("{what}: gone from the list after switching it off"));
    assert!(!off.enabled, "{what}: still on after Control switched it off");
    if let Some(f) = file {
        assert!(f.exists(), "{what}: switching off deleted {}", f.display());
    }
    // Undo: the same toggle the other way.
    execute(cx, &startup::toggle(cx, &off, true).unwrap());
    assert!(find(cx, pred).is_some_and(|i| i.enabled), "{what}: not back on after Undo");
    pass(&format!("Startup: {what} off and back on; nothing deleted"));
}

fn startup_entries(cx: &Arc<ScanCx>) {
    match cx.os {
        "linux" => {
            let dir = cx.config_home.join("autostart");
            std::fs::create_dir_all(&dir).unwrap();
            let f = dir.join("arcade-live.desktop");
            std::fs::write(&f, "[Desktop Entry]\nType=Application\nName=Arcade Live\nExec=/usr/bin/true\n").unwrap();
            round_trip(cx, "autostart entry", |i| i.id == "autostart:arcade-live", Some(&f));
            std::fs::remove_file(&f).unwrap();
            // Hyprland exec-once lines are listed read-only; the config is never edited.
            let hypr = cx.config_home.join("hypr");
            let had = hypr.join("hyprland.conf").exists();
            if !had {
                std::fs::create_dir_all(&hypr).unwrap();
                std::fs::write(hypr.join("hyprland.conf"), "exec-once = arcade-live-bar\n").unwrap();
                let it = find(cx, |i| matches!(i.origin, Origin::Hyprland { .. }) && i.command.contains("arcade-live-bar")).expect("exec-once line listed");
                assert!(it.locked.is_some() && startup::toggle(cx, &it, false).is_err(), "exec-once lines must be read-only");
                assert_eq!(std::fs::read_to_string(hypr.join("hyprland.conf")).unwrap(), "exec-once = arcade-live-bar\n");
                std::fs::remove_dir_all(&hypr).unwrap();
                pass("Startup: Hyprland exec-once shown read-only, config untouched");
            }
        }
        "windows" => {
            let ok = command("reg")
                .args([
                    "add",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "ArcadeLiveRun",
                    "/t",
                    "REG_SZ",
                    "/d",
                    r"C:\Windows\System32\cmd.exe /c exit",
                    "/f",
                ])
                .status()
                .unwrap()
                .success();
            assert!(ok, "reg add");
            round_trip(cx, "Run-key entry", |i| i.name.contains("ArcadeLiveRun"), None);
            let _ = command("reg").args(["delete", r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run", "/v", "ArcadeLiveRun", "/f"]).status();
            let folder = PathBuf::from(std::env::var("APPDATA").unwrap()).join(r"Microsoft\Windows\Start Menu\Programs\Startup");
            std::fs::create_dir_all(&folder).unwrap();
            let f = folder.join("ArcadeLiveFolder.cmd");
            std::fs::write(&f, "@exit\r\n").unwrap();
            round_trip(cx, "Startup-folder entry", |i| i.name.contains("ArcadeLiveFolder"), Some(&f));
            std::fs::remove_file(&f).unwrap();
        }
        _ => {
            let dir = cx.home.join("Library/LaunchAgents");
            std::fs::create_dir_all(&dir).unwrap();
            let f = dir.join("dev.arcade.live.plist");
            std::fs::write(
                &f,
                r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>Label</key><string>dev.arcade.live</string>
<key>ProgramArguments</key><array><string>/bin/sleep</string><string>3600</string></array>
<key>RunAtLoad</key><true/></dict></plist>
"#,
            )
            .unwrap();
            round_trip(cx, "LaunchAgent", |i| i.id == "launchagent:dev.arcade.live", Some(&f));
            let uid = String::from_utf8(command("id").arg("-u").output().unwrap().stdout).unwrap();
            let _ = command("launchctl").args(["bootout", &format!("gui/{}/dev.arcade.live", uid.trim())]).status();
            std::fs::remove_file(&f).unwrap();
            // System LaunchDaemons are listed but can't be switched from here.
            if let Some(d) = find(cx, |i| matches!(i.origin, Origin::LaunchAgent { system: true, .. })) {
                assert!(d.locked.is_some() || startup::toggle(cx, &d, !d.enabled).is_ok_and(|p| p.steps.iter().any(|s| matches!(s, Step::Elevated { .. }))));
                pass("Startup: system launch items are locked or ask for permission");
            }
        }
    }
}

// ---------------------------------------------------------------- systemd user unit (LOCAL-PROMPTS C2)

#[cfg(target_os = "linux")]
fn user_service(cx: &Arc<ScanCx>) {
    use control_system::services::{self, Verb};
    let state =
        command("systemctl").args(["--user", "is-system-running"]).output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default();
    if state != "running" && state != "degraded" {
        println!("SKIP systemd user unit: no systemd user manager here");
        return;
    }
    let dir = cx.config_home.join("systemd/user");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("arcade-live.service"),
        "[Unit]\nDescription=Arcade live test\n[Service]\nExecStart=/bin/sleep 600\n[Install]\nWantedBy=default.target\n",
    )
    .unwrap();
    let _ = command("systemctl").args(["--user", "daemon-reload"]).status();
    let enabled =
        || String::from_utf8_lossy(&command("systemctl").args(["--user", "is-enabled", "arcade-live.service"]).output().unwrap().stdout).trim().to_string();
    let svc = || services::list(cx, &Protected::defaults("linux")).into_iter().find(|s| s.id == "arcade-live.service").expect("the user unit is listed");
    execute(cx, &services::plan(cx, &svc(), Verb::Enable).unwrap());
    assert_eq!(enabled(), "enabled");
    execute(cx, &services::plan(cx, &svc(), Verb::Disable).unwrap());
    assert_eq!(enabled(), "disabled");
    std::fs::remove_file(dir.join("arcade-live.service")).unwrap();
    let _ = command("systemctl").args(["--user", "daemon-reload"]).status();
    pass("Services: a systemd user unit enabled and disabled (systemctl --user is-enabled agrees)");
}

// ---------------------------------------------------------------- Processes (LOCAL-PROMPTS C1, D4, E4)

fn exe_copy(work: &Path, name: &str) -> PathBuf {
    let (src, file) =
        if cfg!(windows) { (PathBuf::from(r"C:\Windows\System32\PING.EXE"), format!("{name}.exe")) } else { (PathBuf::from("/bin/sleep"), name.to_string()) };
    let dst = work.join(file);
    std::fs::copy(&src, &dst).unwrap();
    dst
}

fn long_args() -> Vec<&'static str> {
    if cfg!(windows) {
        vec!["-n", "600", "127.0.0.1"]
    } else {
        vec!["600"]
    }
}

fn processes(work: &Path) {
    // Installed in its own folder, as the apps index knows it (`Hints::by_dir`, built from install paths).
    let install = work.join("LiveApp");
    std::fs::create_dir_all(&install).unwrap();
    let app = exe_copy(&install, "arcade-live-app");
    let bystander = exe_copy(work, "arcade-live-bystander");
    // The app's helper, left running after the app itself exited (T3 Code's leftover backend).
    let quoted = app.display().to_string();
    #[cfg(windows)]
    let launcher = {
        // `start "" /b` exactly as typed: Rust would escape the empty title into `"\"\""`, which cmd misreads. The
        // helper gets no handles to this test's output, so it can't hold the CI log open.
        use std::os::windows::process::CommandExt;
        command("cmd")
            .raw_arg(format!("/c start \"\" /b \"{quoted}\" {}", long_args().join(" ")))
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
    };
    #[cfg(not(windows))]
    let launcher = { command("sh").args(["-c", &format!("'{quoted}' {} >/dev/null 2>&1 &", long_args().join(" "))]).status() };
    assert!(launcher.unwrap().success());
    let mut other = command(&bystander).args(long_args()).stdout(std::process::Stdio::null()).spawn().unwrap();

    let mut hints = Hints::default();
    hints.by_dir.push((install.clone(), "live-app".into(), "Arcade Live App".into()));
    let os = control_core::settings::current_os();
    hints.locked = Protected::defaults(os).processes.iter().map(|p| p.0.clone()).collect();
    let mut sampler = control_monitor::sample::Sampler::new();
    let mut groups = Vec::new();
    wait_for("the helper in the process list", 15, || {
        let snap = sampler.sample();
        groups = group(&snap.procs, &hints);
        groups.iter().any(|g| g.app.as_deref() == Some("live-app"))
    });
    let g = groups.iter().find(|g| g.app.as_deref() == Some("live-app")).unwrap().clone();
    assert_eq!(g.kind, GroupKind::App);
    assert_eq!(g.name, "Arcade Live App", "grouped under its app");
    assert!(!g.orphans.is_empty(), "its helper outlived the app and must be flagged as orphaned: {g:#?}");
    pass("Processes: an app's leftover helper is grouped under the app and flagged as orphaned");

    // Ending it touches nothing outside its tree.
    control_monitor::quit::quit(&g.pids, None).unwrap_or_else(|e| panic!("quit: {e}"));
    let gone = g.pids.clone();
    let end = Instant::now() + Duration::from_secs(5);
    while gone.iter().any(|p| control_monitor::quit::alive(*p)) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(200));
    }
    if gone.iter().any(|p| control_monitor::quit::alive(*p)) {
        // After 5 s Control offers force quit.
        control_monitor::quit::force_quit(&gone).unwrap();
        wait_for("force quit", 10, || gone.iter().all(|p| !control_monitor::quit::alive(*p)));
        pass("Processes: quit, then force quit after 5 s, ended the orphan");
    } else {
        pass("Processes: quit ended the orphan");
    }
    assert!(control_monitor::quit::alive(other.id()), "a process outside the app's tree was ended");
    pass("Processes: nothing outside the app's tree was touched");
    let _ = other.kill();
    let _ = other.wait();

    // The desktop's own processes are shown locked.
    let snap = sampler.sample();
    let groups = group(&snap.procs, &hints);
    let must = match os {
        "windows" => vec!["explorer.exe", "csrss.exe", "winlogon.exe"],
        "macos" => vec!["WindowServer", "Finder", "loginwindow"],
        _ => vec!["systemd", "Hyprland", "pipewire"],
    };
    for name in &must {
        assert!(Protected::defaults(os).process_locked(name), "{name} must be protected");
    }
    let seen: Vec<&str> = must.iter().copied().filter(|n| snap.procs.iter().any(|p| p.name.eq_ignore_ascii_case(n))).collect();
    for n in &seen {
        let g = groups.iter().find(|g| g.pids.iter().any(|pid| snap.procs.iter().any(|p| p.pid == *pid && p.name.eq_ignore_ascii_case(n)))).unwrap();
        assert!(g.locked, "{n} is running here and its group must be locked: {g:#?}");
    }
    pass(&format!("Processes: {} protected; running here and shown locked: {:?}", must.join(", "), seen));
}

// ---------------------------------------------------------------- Storage (LOCAL-PROMPTS C3, D6, E6)

fn storage(work: &Path) {
    use control_storage::scan::{find, scan, Opts, Progress};
    let root = work.join("tree");
    std::fs::create_dir_all(root.join("a/b")).unwrap();
    std::fs::create_dir_all(root.join("c")).unwrap();
    std::fs::write(root.join("a/one.bin"), vec![1u8; 300_000]).unwrap();
    std::fs::write(root.join("a/b/two.bin"), vec![2u8; 700_000]).unwrap();
    std::fs::write(root.join("c/three.bin"), vec![3u8; 50_000]).unwrap();
    let t = Instant::now();
    let s = scan(&root, Opts::default(), &Progress::default());
    let took = t.elapsed();
    assert_eq!(s.tree.apparent, 1_050_000, "apparent size of the tree");
    assert_eq!(s.tree.files, 3);
    assert_eq!(find(&s.tree, &["a".into()]).unwrap().apparent, 1_000_000);
    assert_eq!(s.tree.children.first().map(|c| c.name.as_str()), Some("a"), "largest folder first");
    pass(&format!("Storage: a planted tree scanned exactly (1,050,000 bytes, 3 files, largest first) in {took:?}"));
    let home = control_sources::ScanCx::system().home;
    let t = Instant::now();
    let h = scan(&home, Opts::default(), &Progress::default());
    let top: Vec<String> = h.tree.children.iter().take(5).map(|c| format!("{} {}", c.name, control_core::text::size(c.size))).collect();
    pass(&format!(
        "Storage: home folder scanned in {:?}: {} files, {}; largest: {}",
        t.elapsed(),
        h.tree.files,
        control_core::text::size(h.tree.size),
        top.join(", ")
    ));
}

// ---------------------------------------------------------------- Cleanup (LOCAL-PROMPTS C3)

fn cleanup(cx: &Arc<ScanCx>) {
    use control_storage::cleanup::{find_all, Known};
    let base = match cx.os {
        "windows" => PathBuf::from(std::env::var("APPDATA").unwrap()),
        "macos" => cx.home.join("Library/Application Support"),
        _ => cx.config_home.clone(),
    };
    let left = base.join("ArcadeLiveGone");
    std::fs::create_dir_all(&left).unwrap();
    std::fs::write(left.join("settings.json"), vec![b'x'; 4096]).unwrap();
    let known = Known { installed: vec![], removed: vec!["arcadelivegone".into()] };
    let findings = find_all(cx, &known);
    for f in &findings {
        println!("  cleanup suggestion: {} ({}): {}", f.title, f.size.map(control_core::text::size).unwrap_or_default(), f.how);
    }
    let f = findings.iter().find(|f| f.id == "leftovers").expect("the removed app's folder is suggested");
    assert!(f.items.iter().any(|(p, _)| Path::new(p) == left), "{:?}", f.items);
    // Only that folder: run the finding's plan restricted to it, as the review lets the user untick the rest.
    let mut plan = f.plan.clone();
    for s in &mut plan.steps {
        if let Step::Trash { paths } = s {
            paths.retain(|p| p == &left);
        }
    }
    execute(cx, &plan);
    assert!(!left.exists(), "cleanup left {} in place", left.display());
    pass("Cleanup: a removed app's leftover folder found and moved to the Trash");
    if cx.os != "macos" {
        arcade_control::exec::restore_trashed(std::slice::from_ref(&left)).unwrap();
        assert!(left.join("settings.json").exists());
        pass("Cleanup: Undo put it back from the Trash");
    }
    let _ = std::fs::remove_dir_all(&left);
}

// ---------------------------------------------------------------- System (LOCAL-PROMPTS C4, D6, E6)

fn system(cx: &Arc<ScanCx>) {
    let v = control_system::info::sysinfo(cx);
    assert!(v["memory"]["totalBytes"].as_u64().unwrap_or(0) > 0, "{v:#}");
    println!("  system: {}", serde_json::to_string(&v["operatingSystem"]).unwrap());
    println!("  processor: {}", serde_json::to_string(&v["processor"]).unwrap());
    let drives = control_system::health::drives(cx);
    for d in &drives {
        println!("  drive: {} {:?} health {:?}", d.model, d.size.map(control_core::text::size), d.status);
    }
    let mut s = control_monitor::sample::Sampler::new();
    let _ = s.sample();
    std::thread::sleep(Duration::from_millis(500));
    let snap = s.sample();
    println!("  sensors: cpu {:.0}%, temp {:?}, gpu {:?}", snap.cpu, snap.temp, snap.gpu);
    assert!(snap.mem_total > 0 && snap.cores > 0);
    pass(&format!(
        "System: OS, processor and memory read; {} drive(s) listed; temperature {}",
        drives.len(),
        snap.temp.map(|t| format!("{t:.0}°C")).unwrap_or("not exposed here".into())
    ));
}
