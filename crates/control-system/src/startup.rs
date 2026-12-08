//! What starts at login (SPEC §4.4). Switching off never deletes anything:
//! Linux writes a user `Hidden=true` override (or `systemctl --user disable`),
//! Windows flips `StartupApproved` like Task Manager, macOS `launchctl disable`.
//! Hyprland `exec-once` lines are shown read-only (never edits compositor config).

use std::path::{Path, PathBuf};

use control_core::plan::{Cmd, Plan, Step};
use control_sources::{desktop, ScanCx};
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Origin {
    Autostart { file: PathBuf, system: bool },
    SystemdUser { unit: String },
    Hyprland { config: PathBuf },
    WinRun { hive: String },
    WinFolder,
    WinTask,
    LaunchAgent { plist: PathBuf, system: bool },
    LoginItem,
}

#[derive(Debug, Clone, Serialize)]
pub struct Item {
    pub id: String,
    pub name: String,
    pub command: String,
    pub enabled: bool,
    pub origin: Origin,
    /// Why it can't be switched here, and where to do it instead.
    pub locked: Option<String>,
    /// Where it's from, for the row ("Autostart", "systemd user unit", …).
    pub source: String,
}

pub fn list(cx: &ScanCx) -> Vec<Item> {
    match cx.os {
        "linux" => linux(cx),
        "windows" => windows(cx).unwrap_or_default(),
        _ => macos(cx),
    }
}

fn linux(cx: &ScanCx) -> Vec<Item> {
    let mut out: Vec<Item> = Vec::new();
    let user_dir = cx.config_home.join("autostart");
    let user = desktop::list(&user_dir);
    for sys in desktop::list(&cx.sys("/etc/xdg/autostart")) {
        if user.iter().any(|u| u.id == sys.id) {
            continue;
        }
        let shown = only_shows_in(&sys);
        out.push(Item {
            id: format!("autostart:{}", sys.id),
            name: sys.name.clone(),
            command: sys.exec.clone(),
            enabled: !sys.hidden && shown,
            origin: Origin::Autostart { file: sys.path.clone(), system: true },
            locked: None,
            source: "Autostart (system)".into(),
        });
    }
    for u in user {
        out.push(Item {
            id: format!("autostart:{}", u.id),
            name: u.name.clone(),
            command: u.exec.clone(),
            enabled: !u.hidden && u.fields.get("X-GNOME-Autostart-enabled").map(|v| v != "false").unwrap_or(true),
            origin: Origin::Autostart { file: u.path.clone(), system: false },
            locked: None,
            source: "Autostart".into(),
        });
    }
    // systemd user units enabled for the session.
    if let Ok(o) = cx.run_ok("systemctl", &["--user", "list-unit-files", "--type=service", "--output=json", "--no-pager"]) {
        let v: serde_json::Value = serde_json::from_str(&o).unwrap_or_default();
        for f in v.as_array().into_iter().flatten() {
            let unit = f["unit_file"].as_str().unwrap_or("");
            let state = f["state"].as_str().unwrap_or("");
            if !(state == "enabled" || state == "disabled") || unit.ends_with("@.service") || f["preset"].as_str() == Some("enabled") {
                continue;
            }
            out.push(Item {
                id: format!("systemd-user:{unit}"),
                name: unit.trim_end_matches(".service").into(),
                command: unit.into(),
                enabled: state == "enabled",
                origin: Origin::SystemdUser { unit: unit.into() },
                locked: None,
                source: "systemd user unit".into(),
            });
        }
    }
    for (cfg, cmd) in hyprland_exec_once(&cx.config_home.join("hypr")) {
        out.push(Item {
            id: format!("hyprland:{cmd}"),
            name: desktop::exec_program(&cmd).rsplit('/').next().unwrap_or(&cmd).to_string(),
            command: cmd,
            enabled: true,
            origin: Origin::Hyprland { config: cfg },
            locked: Some("Started by your Hyprland config. Change it there.".into()),
            source: "Hyprland exec-once".into(),
        });
    }
    out
}

fn only_shows_in(e: &desktop::Entry) -> bool {
    let cur = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    let curs: Vec<&str> = cur.split(':').filter(|s| !s.is_empty()).collect();
    if let Some(o) = e.fields.get("OnlyShowIn") {
        return o.split(';').any(|d| curs.contains(&d));
    }
    if let Some(n) = e.fields.get("NotShowIn") {
        return !n.split(';').any(|d| curs.contains(&d));
    }
    true
}

/// `exec-once = cmd` (hyprlang) and `hl.exec_cmd("cmd")` at top level (Lua
/// configs), following `source =` includes. Read-only.
pub fn hyprland_exec_once(dir: &Path) -> Vec<(PathBuf, String)> {
    let mut out = Vec::new();
    let mut queue: Vec<PathBuf> = vec![dir.join("hyprland.conf"), dir.join("hyprland.lua")];
    let mut seen = std::collections::HashSet::new();
    while let Some(f) = queue.pop() {
        if !seen.insert(f.clone()) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(&f) else { continue };
        for l in text.lines().map(str::trim) {
            if l.starts_with('#') || l.starts_with("--") {
                continue;
            }
            if let Some(v) = l.strip_prefix("exec-once").map(str::trim_start).and_then(|r| r.strip_prefix('=')) {
                out.push((f.clone(), v.trim().to_string()));
            } else if let Some(v) = l.strip_prefix("hl.exec_cmd(") {
                let v = v.trim_end_matches(')').trim().trim_matches(|c| c == '"' || c == '\'');
                out.push((f.clone(), v.to_string()));
            } else if let Some(v) = l.strip_prefix("source").map(str::trim_start).and_then(|r| r.strip_prefix('=')) {
                let p = v.trim().replacen('~', &std::env::var("HOME").unwrap_or_default(), 1);
                let p = PathBuf::from(p);
                queue.push(if p.is_absolute() { p } else { dir.join(p) });
            }
        }
    }
    out
}

pub const PS_STARTUP: &str = r#"$o=@();$ap='Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved';foreach($h in @('HKCU','HKLM')){$k="${h}:\Software\Microsoft\Windows\CurrentVersion\Run";if(Test-Path $k){$p=Get-ItemProperty $k;foreach($n in $p.PSObject.Properties.Name|Where-Object{$_ -notlike 'PS*'}){$a=(Get-ItemProperty "${h}:\$ap\Run" -Name $n -ErrorAction SilentlyContinue).$n;$o+=[pscustomobject]@{Kind='run';Hive=$h;Name=$n;Command=$p.$n;Approved=if($a){($a|ForEach-Object{$_.ToString('x2')}) -join ''}else{$null}}}}};$sf=[Environment]::GetFolderPath('Startup');$sh=New-Object -ComObject WScript.Shell;Get-ChildItem $sf -File -ErrorAction SilentlyContinue|Where-Object{$_.Name -ne 'desktop.ini'}|ForEach-Object{$a=(Get-ItemProperty "HKCU:\$ap\StartupFolder" -Name $_.Name -ErrorAction SilentlyContinue).($_.Name);$o+=[pscustomobject]@{Kind='folder';Hive='HKCU';Name=$_.Name;Command=if($_.Extension -eq '.lnk'){$sh.CreateShortcut($_.FullName).TargetPath}else{$_.FullName};Approved=if($a){($a|ForEach-Object{$_.ToString('x2')}) -join ''}else{$null}}};Get-ScheduledTask -ErrorAction SilentlyContinue|Where-Object{$_.Triggers|Where-Object{$_.CimClass.CimClassName -eq 'MSFT_TaskLogonTrigger'}}|Where-Object{$_.TaskPath -notlike '\Microsoft\*'}|ForEach-Object{$o+=[pscustomobject]@{Kind='task';Hive=if($_.Principal.UserId){'HKCU'}else{'HKLM'};Name=$_.TaskPath+$_.TaskName;Command=(($_.Actions|Select-Object -First 1).Execute+' '+($_.Actions|Select-Object -First 1).Arguments).Trim();Approved=[string]$_.State}};ConvertTo-Json -InputObject @($o) -Compress"#;

/// `StartupApproved` values: first byte even = on (02/06), odd = off (03/07). Missing = on.
pub fn approved(hex: Option<&str>) -> bool {
    match hex.and_then(|h| u8::from_str_radix(h.get(0..2)?, 16).ok()) {
        Some(b) => b & 1 == 0,
        None => true,
    }
}

pub fn parse_windows(json: &str) -> Vec<Item> {
    let v: serde_json::Value = serde_json::from_str(json.trim().trim_start_matches('\u{feff}')).unwrap_or_default();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| {
            let kind = x["Kind"].as_str()?;
            let hive = x["Hive"].as_str().unwrap_or("HKCU").to_string();
            let name = x["Name"].as_str()?.to_string();
            let cmd = x["Command"].as_str().unwrap_or("").to_string();
            let (origin, enabled, source, locked) = match kind {
                "run" => (
                    Origin::WinRun { hive: hive.clone() },
                    approved(x["Approved"].as_str()),
                    format!("Run ({hive})"),
                    (hive == "HKLM").then(|| "Set for every user. Switch it in Task Manager → Startup apps.".to_string()),
                ),
                "folder" => (Origin::WinFolder, approved(x["Approved"].as_str()), "Startup folder".into(), None),
                _ => (
                    Origin::WinTask,
                    x["Approved"].as_str() != Some("Disabled"),
                    "Scheduled task at sign-in".into(),
                    (hive == "HKLM").then(|| "Runs for every user. Change it in Task Scheduler.".to_string()),
                ),
            };
            let display = name.trim_end_matches(".lnk").rsplit('\\').next().unwrap_or(&name).to_string();
            Some(Item { id: format!("{kind}:{hive}:{name}"), name: display, command: cmd, enabled, origin, locked, source })
        })
        .collect()
}

fn windows(cx: &ScanCx) -> Result<Vec<Item>, String> {
    Ok(parse_windows(&control_sources::windows::ps(cx, "startup", PS_STARTUP)?))
}

fn macos(cx: &ScanCx) -> Vec<Item> {
    let mut out = Vec::new();
    let disabled = cx.run_ok("launchctl", &["print-disabled", &format!("gui/{}", uid())]).map(|t| parse_disabled(&t)).unwrap_or_default();
    for (dir, system) in [(cx.home.join("Library/LaunchAgents"), false), (cx.sys("/Library/LaunchAgents"), true)] {
        let Ok(rd) = std::fs::read_dir(&dir) else { continue };
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().and_then(|x| x.to_str()) != Some("plist") {
                continue;
            }
            let Ok(v) = plist::Value::from_file(&p) else { continue };
            let d = v.as_dictionary().cloned().unwrap_or_default();
            let label = d.get("Label").and_then(|x| x.as_string()).unwrap_or_default().to_string();
            if label.starts_with("com.apple.") || label.is_empty() {
                continue;
            }
            let args: Vec<String> = d
                .get("ProgramArguments")
                .and_then(|x| x.as_array())
                .map(|a| a.iter().filter_map(|s| s.as_string().map(String::from)).collect())
                .unwrap_or_default();
            let cmd = d.get("Program").and_then(|x| x.as_string()).map(String::from).unwrap_or_else(|| args.join(" "));
            let off = disabled.iter().any(|(l, dis)| *l == label && *dis) || d.get("Disabled").and_then(|x| x.as_boolean()) == Some(true);
            out.push(Item {
                id: format!("launchagent:{label}"),
                name: label.rsplit('.').next().unwrap_or(&label).to_string(),
                command: cmd,
                enabled: !off,
                origin: Origin::LaunchAgent { plist: p.clone(), system },
                locked: system.then(|| "Installed for every user. Change it in System Settings → General → Login Items.".to_string()),
                source: if system { "Launch agent (all users)".into() } else { "Launch agent".into() },
            });
        }
    }
    let script = "tell application \"System Events\" to get the name of every login item";
    if let Ok(t) = cx.run_ok("osascript", &["-e", script]) {
        for n in t.trim().split(", ").filter(|s| !s.is_empty()) {
            out.push(Item {
                id: format!("loginitem:{n}"),
                name: n.into(),
                command: String::new(),
                enabled: true,
                origin: Origin::LoginItem,
                // Login items can only be removed, not switched off; removing isn't "off" (SPEC §4.4).
                locked: Some("Switch it off in System Settings → General → Login Items.".into()),
                source: "Login item".into(),
            });
        }
    }
    out
}

/// `launchctl print-disabled gui/<uid>`: `"label" => disabled|enabled` (older: true/false).
pub fn parse_disabled(text: &str) -> Vec<(String, bool)> {
    text.lines()
        .filter_map(|l| {
            let (k, v) = l.trim().split_once("=>")?;
            let k = k.trim().trim_matches('"').to_string();
            let v = v.trim().trim_end_matches(',');
            Some((k, v == "disabled" || v == "true"))
        })
        .collect()
}

fn uid() -> u32 {
    #[cfg(unix)]
    {
        // SAFETY: getuid has no failure mode.
        unsafe { libc_getuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

#[cfg(unix)]
unsafe extern "C" {
    #[link_name = "getuid"]
    fn libc_getuid() -> u32;
}

/// The plan that switches an item on or off (one job, Undo flips it back).
pub fn toggle(cx: &ScanCx, item: &Item, on: bool) -> Result<Plan, String> {
    if let Some(why) = &item.locked {
        return Err(why.clone());
    }
    let title = format!("{} {} at {}", if on { "Start" } else { "Don't start" }, item.name, if cx.os == "windows" { "sign-in" } else { "login" });
    let mut plan = Plan::new(title);
    plan.review.method = if on { "Switches it back on" } else { "Switches it off; nothing is deleted" }.into();
    let step = match &item.origin {
        Origin::Autostart { file, system } => {
            // A user override with Hidden=true / false; never touches the system file.
            let id = file.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
            let target = cx.config_home.join("autostart").join(&id);
            let base = std::fs::read_to_string(if *system && !target.exists() { file } else { &target }).map_err(|e| e.to_string())?;
            Step::Write { path: target, text: set_hidden(&base, !on) }
        }
        Origin::SystemdUser { unit } => Step::Run { cmd: Cmd::new("systemctl", &["--user", if on { "enable" } else { "disable" }, unit]) },
        Origin::WinRun { .. } => Step::Run { cmd: approved_cmd("Run", &item_name(item), on) },
        Origin::WinFolder => Step::Run { cmd: approved_cmd("StartupFolder", &item_name(item), on) },
        Origin::WinTask => Step::Run { cmd: Cmd::new("schtasks", &["/Change", "/TN", &item_name(item), if on { "/Enable" } else { "/Disable" }]) },
        Origin::LaunchAgent { plist, .. } => {
            let label = item.id.trim_start_matches("launchagent:");
            let dom = format!("gui/{}", uid());
            plan.steps.push(Step::Run { cmd: Cmd::new("launchctl", &[if on { "enable" } else { "disable" }, &format!("{dom}/{label}")]) });
            if on {
                Step::Run { cmd: Cmd::new("launchctl", &["bootstrap", &dom, &plist.display().to_string()]) }
            } else {
                // Not loaded (installed since login, or already stopped): exit 3, nothing to stop.
                Step::Run { cmd: Cmd::new("launchctl", &["bootout", &format!("{dom}/{label}")]).ok_code(3) }
            }
        }
        Origin::Hyprland { .. } | Origin::LoginItem => return Err("Can't be switched here".into()),
    };
    Ok(plan.step(step))
}

fn item_name(item: &Item) -> String {
    item.id.splitn(3, ':').nth(2).unwrap_or("").to_string()
}

fn approved_cmd(sub: &str, name: &str, on: bool) -> Cmd {
    let bytes = if on { "2,0,0,0,0,0,0,0,0,0,0,0" } else { "3,0,0,0,0,0,0,0,0,0,0,0" };
    let script = format!(
        "$k='HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\{sub}';if(-not(Test-Path $k)){{New-Item $k -Force|Out-Null}};Set-ItemProperty -Path $k -Name '{}' -Type Binary -Value ([byte[]]@({bytes}))",
        name.replace('\'', "''")
    );
    Cmd::new("powershell", &["-NoProfile", "-NonInteractive", "-Command", &script])
}

/// Sets `Hidden=` in the `[Desktop Entry]` group.
pub fn set_hidden(text: &str, hidden: bool) -> String {
    let mut out = Vec::new();
    let mut in_main = false;
    let mut done = false;
    for l in text.lines() {
        if l.starts_with('[') {
            if in_main && !done {
                out.push(format!("Hidden={hidden}"));
                done = true;
            }
            in_main = l.trim() == "[Desktop Entry]";
        }
        if in_main && l.starts_with("Hidden=") {
            if !done {
                out.push(format!("Hidden={hidden}"));
                done = true;
            }
            continue;
        }
        out.push(l.to_string());
    }
    if !done {
        out.push(format!("Hidden={hidden}"));
    }
    out.join("\n") + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;
    use control_sources::{fixture, http::FakeHttp, temp_root, FakeRunner};
    use std::sync::Arc;

    #[test]
    fn linux_autostart_systemd_and_hyprland() {
        let root = temp_root("sys-startup");
        let cx = ScanCx::test(
            "linux",
            &root,
            Arc::new(
                FakeRunner::new()
                    .answer("systemctl --user list-unit-files --type=service --output=json --no-pager", &fixture("systemd/256/list-unit-files-user.json")),
            ),
            Arc::new(FakeHttp::default()),
        );
        std::fs::create_dir_all(cx.sys("/etc/xdg/autostart")).unwrap();
        std::fs::write(cx.sys("/etc/xdg/autostart/nm-applet.desktop"), "[Desktop Entry]\nName=Network\nExec=nm-applet\n").unwrap();
        std::fs::create_dir_all(cx.config_home.join("autostart")).unwrap();
        std::fs::write(cx.config_home.join("autostart/discord.desktop"), "[Desktop Entry]\nName=Discord\nExec=discord --start-minimized\nHidden=true\n")
            .unwrap();
        std::fs::create_dir_all(cx.config_home.join("hypr")).unwrap();
        std::fs::write(cx.config_home.join("hypr/hyprland.conf"), "exec-once = waybar\nsource = ./autostart.conf\n").unwrap();
        std::fs::write(cx.config_home.join("hypr/autostart.conf"), "# comment\nexec-once=hypridle\n").unwrap();
        let items = list(&cx);
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert!(names.contains(&"Network") && names.contains(&"Discord") && names.contains(&"syncthing"));
        assert!(!items.iter().find(|i| i.name == "Discord").unwrap().enabled);
        assert!(items.iter().any(|i| i.name == "hypridle" && i.locked.is_some()));
        assert!(!names.contains(&"pipewire"), "preset-enabled units are the system's, not the user's");
        let nm = items.iter().find(|i| i.name == "Network").unwrap();
        let plan = toggle(&cx, nm, false).unwrap();
        let Step::Write { path, text } = &plan.steps[0] else { panic!() };
        assert!(path.ends_with("autostart/nm-applet.desktop") && text.contains("Hidden=true"));
    }

    #[test]
    fn windows_approved() {
        let items = parse_windows(&fixture("windows/startup/startup.json"));
        assert_eq!(items.len(), 5);
        assert!(items[0].enabled && !items[1].enabled);
        assert!(items[2].locked.is_some(), "HKLM needs Task Manager");
        let p = toggle(&ScanCx::test("windows", &temp_root("st-w"), Arc::new(FakeRunner::new()), Arc::new(FakeHttp::default())), &items[1], true).unwrap();
        assert!(matches!(&p.steps[0], Step::Run { cmd } if cmd.args.last().unwrap().contains("'Spotify'") && cmd.args.last().unwrap().contains("@(2,")));
    }

    #[test]
    fn mac_disabled() {
        let d = parse_disabled("disabled services = {\n\t\"com.vendor.updater\" => disabled\n\t\"com.x\" => enabled\n}\n");
        assert_eq!(d, vec![("com.vendor.updater".into(), true), ("com.x".into(), false)]);
        assert_eq!(
            set_hidden("[Desktop Entry]\nName=a\nHidden=false\n[Action x]\nName=b\n", true),
            "[Desktop Entry]\nName=a\nHidden=true\n[Action x]\nName=b\n"
        );
    }
}
