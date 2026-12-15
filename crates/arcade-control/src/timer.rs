//! Background pieces (SPEC §9, decision 7): the daily update check by a
//! system timer, the shortcut keeper at login where the desktop needs one,
//! and the process history sampler while that setting is on (decision 30).
//! They are set up by `--install` (or Settings) and removed by
//! `--uninstall`; none runs inside Control's window process.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

pub struct Paths {
    pub home: PathBuf,
    pub config_home: PathBuf,
}

impl Paths {
    pub fn system() -> Paths {
        let cx = control_sources::ScanCx::system();
        Paths { home: cx.home, config_home: cx.config_home }
    }
    fn unit_dir(&self) -> PathBuf {
        self.config_home.join("systemd/user")
    }
    fn autostart(&self) -> PathBuf {
        self.config_home.join("autostart").join(format!("{}.Keeper.desktop", crate::DESKTOP_ID))
    }
    fn agents(&self) -> PathBuf {
        self.home.join("Library/LaunchAgents")
    }
}

const TIMER: &str = "arcade-control-updates";
const HISTORY: &str = "arcade-control-history";
const HISTORY_TASK: &str = "Arcade Control history";

static EXE: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// The installer points the timer at the installed copy (the running one may be the download it removes).
pub fn set_executable(path: &str) {
    let _ = EXE.set(path.to_string());
}

fn exe() -> String {
    EXE.get().cloned().unwrap_or_else(arcade_link::manifest::current_executable)
}

/// A build run from a cargo `target` directory. It never registers login items, timers or scheduled tasks, so trying
/// a development build can't point the system at an executable that `cargo clean` deletes.
fn dev_build() -> bool {
    exe().contains(&format!("{0}target{0}", std::path::MAIN_SEPARATOR))
}

fn run(prog: &str, args: &[&str]) -> Result<(), String> {
    let o = arcade_link::process::command(prog).args(args).output().map_err(|e| format!("{prog}: {e}"))?;
    if o.status.success() {
        Ok(())
    } else {
        Err(format!("{prog}: {}", String::from_utf8_lossy(&o.stderr).trim()))
    }
}

/// The history sampler's login service (Linux systemd user unit, macOS LaunchAgent).
pub fn history_file(p: &Paths, os: &str) -> Option<(PathBuf, String)> {
    let exe = exe();
    match os {
        "linux" => Some((
            p.unit_dir().join(format!("{HISTORY}.service")),
            format!(
                "[Unit]\nDescription=Arcade Control: process history (last hour)\n\n[Service]\nType={}\nExecStart={} --history\nNice=10\nRestart=on-failure\nRestartSec=30\n\n[Install]\nWantedBy=default.target\n",
                // An AppImage hands a resident start to its unpacked copy and exits (RT-7): systemd's "forking".
                if exe.ends_with(".AppImage") { "forking" } else { "simple" },
                crate::hotkey::shell_quote(&exe)
            ),
        )),
        "macos" => Some((
            p.agents().join("dev.arcade.control.history.plist"),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>dev.arcade.control.history</string><key>ProgramArguments</key><array><string>{}</string><string>--history</string></array><key>RunAtLoad</key><true/><key>ProcessType</key><string>Background</string><key>LowPriorityIO</key><true/></dict></plist>\n",
                exe.replace('&', "&amp;").replace('<', "&lt;")
            ),
        )),
        _ => None,
    }
}

/// Starts or stops the history sampler and its login entry to match the setting.
fn apply_history(p: &Paths, os: &str, on: bool) -> Result<(), String> {
    match os {
        "windows" => {
            if on {
                let tr = format!("\"{}\" --history", exe());
                run("schtasks", &["/Create", "/F", "/SC", "ONLOGON", "/RL", "LIMITED", "/TN", HISTORY_TASK, "/TR", &tr])?;
                if !crate::history::running() {
                    crate::history::spawn(&exe());
                }
            } else {
                let _ = run("schtasks", &["/Delete", "/F", "/TN", HISTORY_TASK]);
            }
            Ok(())
        }
        _ => {
            let Some((path, text)) = history_file(p, os) else { return Ok(()) };
            if on {
                control_core::files::write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string())?;
                if os == "linux" {
                    let _ = run("systemctl", &["--user", "daemon-reload"]);
                    if run("systemctl", &["--user", "enable", "--now", &format!("{HISTORY}.service")]).is_err() && !crate::history::running() {
                        crate::history::spawn(&exe());
                    }
                } else {
                    let _ = run("launchctl", &["bootstrap", &format!("gui/{}", unsafe_uid()), &path.display().to_string()]);
                }
            } else {
                if os == "linux" {
                    let _ = run("systemctl", &["--user", "disable", "--now", &format!("{HISTORY}.service")]);
                } else {
                    let _ = run("launchctl", &["bootout", &format!("gui/{}/dev.arcade.control.history", unsafe_uid())]);
                }
                let _ = std::fs::remove_file(&path);
            }
            Ok(())
        }
    }
}

/// Files the Linux and macOS pieces consist of (pure, for tests and review).
pub fn files(p: &Paths, os: &str, keeper: bool) -> Vec<(PathBuf, String)> {
    let exe = exe();
    let q = crate::hotkey::shell_quote(&exe);
    match os {
        "linux" => {
            let mut v = vec![
                (
                    p.unit_dir().join(format!("{TIMER}.service")),
                    format!("[Unit]\nDescription=Arcade Control: check for updates\n\n[Service]\nType=oneshot\nExecStart={q} --check-updates\nNice=10\n"),
                ),
                (p.unit_dir().join(format!("{TIMER}.timer")), "[Unit]\nDescription=Arcade Control: daily update check\n\n[Timer]\nOnCalendar=daily\nRandomizedDelaySec=1h\nPersistent=true\n\n[Install]\nWantedBy=timers.target\n".to_string()),
            ];
            if keeper {
                v.push((
                    p.autostart(),
                    // 1.1.0: the resident tray process (it also holds the shortcuts); the file name is kept so
                    // an upgrade replaces the old keeper entry.
                    format!(
                        "[Desktop Entry]\nType=Application\nName=Arcade Control\nComment=Arcade Control in the tray, with its shortcuts\nExec={q} --background\nIcon={}\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n",
                        crate::DESKTOP_ID
                    ),
                ));
            }
            v
        }
        "macos" => {
            let plist = |label: &str, args: &[&str], extra: &str| {
                let a: String = args.iter().map(|x| format!("<string>{}</string>", x.replace('&', "&amp;").replace('<', "&lt;"))).collect();
                format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>{label}</string><key>ProgramArguments</key><array>{a}</array>{extra}</dict></plist>\n")
            };
            let mut v = vec![(
                p.agents().join("dev.arcade.control.updates.plist"),
                plist(
                    "dev.arcade.control.updates",
                    &[&exe, "--check-updates"],
                    "<key>StartCalendarInterval</key><dict><key>Hour</key><integer>12</integer><key>Minute</key><integer>17</integer></dict>",
                ),
            )];
            if keeper {
                v.push((
                    p.agents().join("dev.arcade.control.keeper.plist"),
                    plist("dev.arcade.control.keeper", &[&exe, "--keeper"], "<key>RunAtLoad</key><true/><key>ProcessType</key><string>Interactive</string>"),
                ));
            }
            v
        }
        _ => Vec::new(),
    }
}

pub fn install(p: &Paths, settings: &control_core::settings::Settings) -> Result<(), String> {
    if dev_build() {
        return Ok(());
    }
    let update_check = settings.update_check;
    let os = control_core::settings::current_os();
    // Linux: the login entry starts Control in the tray (Start at login). macOS: the keeper where hotkeys need one.
    let keeper =
        if os == "linux" { settings.start_at_login } else { matches!(crate::hotkey::mode(), crate::hotkey::Mode::Hyprland | crate::hotkey::Mode::Native) };
    // The sampler stops by itself when the setting is off; this removes or adds its login entry.
    let history = apply_history(p, os, settings.history);
    match os {
        "windows" => {
            if update_check {
                let tr = format!("\"{}\" --check-updates", exe());
                run("schtasks", &["/Create", "/F", "/SC", "DAILY", "/ST", "12:17", "/TN", "Arcade Control updates", "/TR", &tr])?;
            }
            let _ = crate::hotkey::set_start_menu();
            set_run_entry(settings.start_at_login)?;
            history
        }
        _ => {
            if os == "linux" && !keeper {
                let _ = std::fs::remove_file(p.autostart());
            }
            for (path, text) in files(p, os, keeper) {
                if !update_check && path.to_string_lossy().contains("updates") {
                    continue;
                }
                control_core::files::write_atomic(&path, text.as_bytes()).map_err(|e| e.to_string())?;
            }
            if os == "linux" {
                if update_check {
                    let _ = run("systemctl", &["--user", "daemon-reload"]);
                    run("systemctl", &["--user", "enable", "--now", &format!("{TIMER}.timer")])?;
                }
            } else {
                let uid = unsafe_uid();
                for (path, _) in files(p, os, keeper) {
                    let _ = run("launchctl", &["bootstrap", &format!("gui/{uid}"), &path.display().to_string()]);
                }
            }
            history
        }
    }
}

pub fn uninstall(p: &Paths) -> Result<(), String> {
    let os = control_core::settings::current_os();
    let _ = apply_history(p, os, false);
    match os {
        "windows" => {
            let _ = run("schtasks", &["/Delete", "/F", "/TN", "Arcade Control updates"]);
            let _ = set_run_entry(false);
        }
        "linux" => {
            let _ = run("systemctl", &["--user", "disable", "--now", &format!("{TIMER}.timer")]);
        }
        _ => {
            let uid = unsafe_uid();
            for l in ["dev.arcade.control.updates", "dev.arcade.control.keeper"] {
                let _ = run("launchctl", &["bootout", &format!("gui/{uid}/{l}")]);
            }
        }
    }
    for (path, _) in files(p, os, true) {
        let _ = std::fs::remove_file(path);
    }
    if os == "linux" {
        let _ = run("systemctl", &["--user", "daemon-reload"]);
    }
    Ok(())
}

const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
const RUN_VALUE: &str = "Arcade Control";

/// Windows: the per-user Run entry that starts Control in the tray at sign-in.
fn set_run_entry(on: bool) -> Result<(), String> {
    if on {
        let command = format!("\"{}\" --background", exe());
        run("reg", &["add", RUN_KEY, "/v", RUN_VALUE, "/t", "REG_SZ", "/d", &command, "/f"])
    } else {
        // Absent already is fine.
        let _ = run("reg", &["delete", RUN_KEY, "/v", RUN_VALUE, "/f"]);
        Ok(())
    }
}

/// Called by the tray process at start: adds a missing login entry when Start at login is on, so an upgrade from the
/// on-demand versions keeps its shortcuts after the next restart without a reinstall. Development builds (under a
/// cargo `target` directory) never register themselves.
pub fn ensure_login(settings: &control_core::settings::Settings) {
    let exe = exe();
    if !settings.start_at_login || dev_build() {
        return;
    }
    match control_core::settings::current_os() {
        "windows" => {
            let want = format!("\"{exe}\" --background");
            let have = arcade_link::process::command("reg")
                .args(["query", RUN_KEY, "/v", RUN_VALUE])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).contains(&want))
                .unwrap_or(false);
            if !have {
                let _ = set_run_entry(true);
            }
        }
        "linux" => {
            let p = Paths::system();
            if !p.autostart().exists() {
                for (path, text) in files(&p, "linux", true) {
                    if path == p.autostart() {
                        let _ = control_core::files::write_atomic(&path, text.as_bytes());
                    }
                }
            }
        }
        _ => {}
    }
}

pub fn status(p: &Paths) -> Value {
    let os = control_core::settings::current_os();
    let present: Vec<Value> = files(p, os, true).into_iter().chain(history_file(p, os)).map(|(f, _)| json!({"path": f, "present": f.exists()})).collect();
    json!({"app": crate::ID, "version": crate::VERSION, "shortcuts": format!("{:?}", crate::hotkey::mode()), "files": present})
}

fn unsafe_uid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: getuid has no failure mode.
        unsafe { libc::getuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

pub fn remove_data() {
    let d = crate::dirs();
    let paths: Vec<&Path> = [&d.config, &d.cache, &d.data].into_iter().map(PathBuf::as_path).filter(|p| p.exists()).collect();
    let _ = crate::exec::trash_thread(|| trash::delete_all(paths));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn linux_and_mac_files() {
        let p = Paths { home: "/h".into(), config_home: "/h/.config".into() };
        let l = files(&p, "linux", true);
        assert_eq!(l.len(), 3);
        assert!(l[1].1.contains("OnCalendar=daily") && l[0].1.contains("--check-updates"));
        assert!(l[2].0.ends_with("autostart/dev.arcade.Control.Keeper.desktop"));
        let m = files(&p, "macos", false);
        assert_eq!(m.len(), 1);
        assert!(m[0].1.contains("StartCalendarInterval"));
        let (unit, text) = history_file(&p, "linux").unwrap();
        assert!(unit.ends_with("systemd/user/arcade-control-history.service") && text.contains("--history\n"));
        assert!(history_file(&p, "macos").unwrap().1.contains("<string>--history</string>"));
        assert!(history_file(&p, "windows").is_none());
    }
}
