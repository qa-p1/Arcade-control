//! The process history sampler (`--history`, SPEC §9, decision 30): off by default. While the setting is on, it
//! samples every 5 s with the light sampler, keeps the last hour in `data/history.bin` (written every 30 s), and the
//! Processes graphs start from it. It checks the setting every minute and, once it is off, deletes the file and
//! exits. One sampler per user: a pid file in the cache folder.

use std::path::PathBuf;
use std::time::{Duration, SystemTime};

use control_monitor::history::{Ring, STEP_SECS};

fn pid_file() -> PathBuf {
    crate::dirs().cache.join("history.pid")
}

fn history_on() -> bool {
    let s: control_core::settings::Settings = control_core::files::load(&crate::dirs().settings()).into_inner();
    s.history
}

/// A sampler is running for this user.
pub fn running() -> bool {
    std::fs::read_to_string(pid_file())
        .ok()
        .and_then(|t| t.trim().parse::<u32>().ok())
        .is_some_and(|pid| pid != std::process::id() && control_monitor::quit::alive(pid))
}

/// Starts a detached sampler now (Settings turned history on, or the service manager isn't available).
pub fn spawn(exe: &str) {
    let mut c = arcade_link::process::command(exe);
    c.arg("--history");
    arcade_link::childenv::sanitize(&mut c);
    let _ = arcade_link::runtime::spawn_reaped(&mut c);
}

/// The last hour, for the Processes graphs: only when the sampler wrote it in the last two minutes.
pub fn load() -> Option<Ring> {
    let path = crate::dirs().history();
    let age = std::fs::metadata(&path).ok()?.modified().ok()?.elapsed().ok()?;
    if age > Duration::from_secs(120) {
        return None;
    }
    Ring::decode(&std::fs::read(path).ok()?)
}

/// The sampler's loop. Returns when history is turned off (the file is then deleted) or another sampler runs.
pub fn run() -> Result<(), String> {
    if !history_on() {
        let _ = std::fs::remove_file(crate::dirs().history());
        return Ok(());
    }
    if running() {
        return Ok(());
    }
    let pid = pid_file();
    control_core::files::write_atomic(&pid, std::process::id().to_string().as_bytes()).map_err(|e| e.to_string())?;
    let path = crate::dirs().history();
    // Continue an hour that is still current (a restart), start afresh otherwise.
    let mut ring = std::fs::metadata(&path)
        .ok()
        .and_then(|m| m.modified().ok())
        .filter(|t| SystemTime::now().duration_since(*t).unwrap_or(Duration::MAX) < Duration::from_secs(120))
        .and_then(|_| std::fs::read(&path).ok())
        .and_then(|b| Ring::decode(&b))
        .unwrap_or_default();
    let mut sampler = control_monitor::Sampler::lite();
    let _ = sampler.sample();
    let step = Duration::from_secs(u64::from(STEP_SECS));
    let mut n: u64 = 0;
    loop {
        std::thread::sleep(step);
        ring.push(&sampler.sample());
        n += 1;
        if n % 6 == 0 {
            let _ = control_core::files::write_atomic(&path, &ring.encode());
            arcade_link::runtime::trim();
        }
        if n % 12 == 0 && !history_on() {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(&pid);
            return Ok(());
        }
    }
}
