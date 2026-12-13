//! Runs plan steps for the job queue: commands through
//! `arcade_link::process::command`, one elevation per job, Trash (never
//! delete), Link calls, polite quits, verification by re-scan.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use control_core::jobs::Executor;
use control_core::plan::{Check, Step};
use control_sources::ScanCx;

/// Opens an app the way its system does: its launcher (a .desktop id, a shortcut, an executable), else its bundle or
/// install path. The apps popup (Ctrl+O) and Arcade Find's `search.run` share it.
pub fn launch_app(a: &control_core::model::App) -> std::io::Result<()> {
    // Windows: an installed executable we know (an Arcade app's receipt) starts directly.
    if cfg!(windows) {
        if let Some(exe) =
            a.records.iter().filter_map(|r| r.install_path.as_ref()).find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) && p.is_file())
        {
            return open::that_detached(exe);
        }
    }
    match a.records.iter().find_map(|r| r.launcher.clone().filter(|l| !l.is_empty())) {
        // A .desktop file, or a desktop id (Flatpak app id, Snap's `<snap>_<app>`, an Arcade app's id) on Linux.
        Some(l) if l.ends_with(".desktop") || (cfg!(target_os = "linux") && !l.contains('/')) => {
            // "/usr/share/applications/firefox.desktop" -> "firefox"; a bare id ("org.mozilla.firefox") as it is.
            let id = if l.ends_with(".desktop") {
                std::path::Path::new(&l).file_stem().map(|s| s.to_string_lossy().to_string()).unwrap_or_default()
            } else {
                l.clone()
            };
            let spawn = |program: &str, args: &[&str]| {
                let mut c = arcade_link::process::command(program);
                c.args(args);
                arcade_link::childenv::sanitize(&mut c);
                arcade_link::runtime::spawn_reaped(&mut c).map(drop)
            };
            let file = l.ends_with(".desktop").then_some(l.as_str());
            spawn("gtk-launch", &[&id]).or_else(|e| file.map_or(Err(e), |f| spawn("gio", &["launch", f]).or_else(|_| open::that_detached(f))))
        }
        // A Store package family name: Explorer starts its app from the Apps folder (`<family>!<app id>`). Only a
        // registered id goes there; Explorer opens a folder window for anything else.
        Some(l) if cfg!(windows) && !l.contains(['\\', '/']) && !l.to_ascii_lowercase().ends_with(".exe") => {
            let aumid = if l.contains('!') {
                l.clone()
            } else {
                // The first app's Id from the package manifest ("App" for most).
                let id = a
                    .records
                    .iter()
                    .filter(|r| r.source == control_core::model::SourceId::Store)
                    .find_map(|r| r.install_path.as_deref().and_then(appx_app_id))
                    .ok_or_else(|| std::io::Error::other("no launcher"))?;
                format!("{l}!{id}")
            };
            let mut c = arcade_link::process::command("explorer.exe");
            c.arg(format!("shell:AppsFolder\\{aumid}"));
            arcade_link::childenv::sanitize(&mut c);
            arcade_link::runtime::spawn_reaped(&mut c).map(drop)
        }
        Some(l) => open::that_detached(&l),
        None => match a.records.iter().find_map(|r| r.install_path.clone()) {
            Some(p) => open::that_detached(p),
            None => Err(std::io::Error::other("no launcher")),
        },
    }
}

/// The `Id` of the first `<Application>` in a Store package's manifest.
fn appx_app_id(install: &std::path::Path) -> Option<String> {
    let m = std::fs::read_to_string(install.join("AppxManifest.xml")).ok()?;
    let at = m.find("<Application ")?;
    let rest = &m[at..];
    let id = rest.find(" Id=\"")? + 5;
    let end = rest[id..].find('"')?;
    Some(rest[id..id + end].to_string()).filter(|s| !s.is_empty())
}

pub struct Exec {
    pub cx: Arc<ScanCx>,
}

impl Executor for Exec {
    fn run(&self, step: &Step, log: &mut dyn FnMut(&str), cancel: &AtomicBool) -> Result<(), String> {
        match step {
            Step::Run { cmd } => {
                log(&format!("$ {}", cmd.display()));
                let mut c = control_sources::program(&cmd.program);
                c.args(&cmd.args);
                for (k, v) in &cmd.env {
                    c.env(k, v);
                }
                if let Some(d) = &cmd.cwd {
                    c.current_dir(d);
                }
                match control_elevate::run::stream(c, log, cancel)? {
                    0 => Ok(()),
                    code if cmd.ok_codes.contains(&code) => Ok(()),
                    code => Err(format!("{} exited with {code}", cmd.program)),
                }
            }
            Step::Elevated { ops } => control_elevate::run::elevated(ops, log, cancel),
            Step::Trash { paths } => {
                let existing: Vec<_> = paths.iter().filter(|p| std::fs::symlink_metadata(p).is_ok()).collect();
                for p in &existing {
                    log(&format!("Moving {} to the Trash", p.display()));
                }
                if existing.is_empty() {
                    return Ok(());
                }
                trash_thread(|| trash::delete_all(existing)).map_err(|e| format!("Couldn't move to the Trash: {e}"))
            }
            Step::Write { path, text } => {
                log(&format!("Writing {}", path.display()));
                control_core::files::write_atomic(path, text.as_bytes()).map_err(|e| e.to_string())
            }
            Step::Link { app, action, input } => {
                log(&format!("Asking {app}: {action}"));
                link_call(app, action, input.as_deref(), cancel)
            }
            Step::Quit { pids, name } => {
                log(&format!("Asking {name} to quit"));
                let _ = control_monitor::quit::quit(pids, None);
                for _ in 0..50 {
                    if pids.iter().all(|p| !control_monitor::quit::alive(*p)) || cancel.load(Ordering::SeqCst) {
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(format!("{name} is still running. Quit it, or use Force quit in Processes, then try again."))
            }
            Step::Verify { checks } => verify(&self.cx, checks, log),
            Step::Note { text } => {
                log(text);
                Ok(())
            }
        }
    }
}

fn link_call(app: &str, action: &str, input: Option<&str>, cancel: &AtomicBool) -> Result<(), String> {
    let loc = arcade_link::Locations::discover();
    let me = arcade_link::PeerInfo { id: crate::ID.into(), version: crate::VERSION.into() };
    let mut c = arcade_link::Client::connect(&loc, app, &me).map_err(|e| e.to_string())?;
    let req = arcade_link::InvokeRequest {
        action: action.into(),
        inputs: input.map(|i| vec![arcade_link::Content::text("text/plain", i)]).unwrap_or_default(),
        ..Default::default()
    };
    c.invoke(&req, &mut |_| {}, Some(cancel)).map(|_| ()).map_err(|e| e.to_string())
}

fn verify(cx: &ScanCx, checks: &[Check], log: &mut dyn FnMut(&str)) -> Result<(), String> {
    let mut left = Vec::new();
    for c in checks {
        match c {
            Check::PathGone { path } => {
                if std::fs::symlink_metadata(path).is_ok() {
                    left.push(path.display().to_string());
                }
            }
            Check::Gone { source, id } | Check::Present { source, id, .. } => {
                let Some(src) = crate::store::sources(cx.os).into_iter().find(|s| s.id() == *source) else { continue };
                let present = src.scan(cx).map(|v| v.iter().any(|r| &r.id == id)).unwrap_or(false);
                let want_present = matches!(c, Check::Present { .. });
                if present != want_present {
                    left.push(id.clone());
                }
            }
        }
    }
    if left.is_empty() {
        log("Checked: done.");
        Ok(())
    } else {
        Err(format!("Still there after the job: {}", left.join(", ")))
    }
}

/// Runs a Trash call on a thread of its own. On Windows the `trash` crate starts COM single-threaded on the calling
/// thread and panics if that thread already uses COM another way (sysinfo starts it multithreaded); a fresh thread
/// always starts clean.
pub fn trash_thread<T: Send>(f: impl FnOnce() -> T + Send) -> T {
    std::thread::scope(|s| s.spawn(f).join().unwrap_or_else(|p| std::panic::resume_unwind(p)))
}

/// Puts Trashed items back (Linux, Windows); macOS's Trash has no API for it.
pub fn restore_trashed(paths: &[std::path::PathBuf]) -> Result<String, String> {
    #[cfg(any(windows, all(unix, not(target_os = "macos"))))]
    {
        trash_thread(|| {
            let items: Vec<trash::TrashItem> =
                trash::os_limited::list().map_err(|e| e.to_string())?.into_iter().filter(|i| paths.contains(&i.original_path())).collect();
            if items.is_empty() {
                return Err("Those items aren't in the Trash any more.".into());
            }
            let n = items.len();
            trash::os_limited::restore_all(items).map_err(|e| format!("Couldn't put them back: {e}"))?;
            Ok(format!("Put back {n} item{}.", if n == 1 { "" } else { "s" }))
        })
    }
    #[cfg(target_os = "macos")]
    {
        let _ = paths;
        Err("Open the Trash in Finder and choose Put Back.".into())
    }
}
