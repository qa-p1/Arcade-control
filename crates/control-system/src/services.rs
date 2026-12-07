//! Services (SPEC §4.4): systemd user + system units (systemctl talks to
//! systemd over D-Bus; system changes go through polkit's own prompt), the
//! Windows Service Control Manager (elevated), launchd agents and daemons.

use control_core::ops::Op;
use control_core::plan::{Cmd, Plan, Step};
use control_core::protected::Protected;
use control_sources::ScanCx;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Service {
    pub id: String,
    pub name: String,
    pub description: String,
    /// "user" or "system".
    pub scope: String,
    pub running: bool,
    pub failed: bool,
    /// Starts at boot/login.
    pub enabled: Option<bool>,
    pub locked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    Start,
    Stop,
    Restart,
    Enable,
    Disable,
}

impl Verb {
    pub fn as_str(self) -> &'static str {
        match self {
            Verb::Start => "start",
            Verb::Stop => "stop",
            Verb::Restart => "restart",
            Verb::Enable => "enable",
            Verb::Disable => "disable",
        }
    }
    pub fn undo(self) -> Option<Verb> {
        match self {
            Verb::Start => Some(Verb::Stop),
            Verb::Stop => Some(Verb::Start),
            Verb::Enable => Some(Verb::Disable),
            Verb::Disable => Some(Verb::Enable),
            Verb::Restart => None,
        }
    }
}

pub fn list(cx: &ScanCx, protected: &Protected) -> Vec<Service> {
    let mut v = match cx.os {
        "linux" => {
            let mut v = systemd(cx, "user").unwrap_or_default();
            v.extend(systemd(cx, "system").unwrap_or_default());
            v
        }
        "windows" => control_sources::windows::ps(cx, "services", PS_SERVICES).map(|j| parse_windows(&j)).unwrap_or_default(),
        _ => launchd(cx),
    };
    for s in &mut v {
        s.locked = protected.service_locked(&s.id);
    }
    v
}

/// `systemctl list-units --output=json` joined with `list-unit-files`.
pub fn parse_systemd(units: &str, files: &str, scope: &str) -> Vec<Service> {
    let u: serde_json::Value = serde_json::from_str(units).unwrap_or_default();
    let f: serde_json::Value = serde_json::from_str(files).unwrap_or_default();
    let state = |unit: &str| f.as_array().into_iter().flatten().find(|x| x["unit_file"] == unit).and_then(|x| x["state"].as_str()).map(String::from);
    let mut out: Vec<Service> = u
        .as_array()
        .into_iter()
        .flatten()
        .filter(|x| x["load"] == "loaded")
        .map(|x| {
            let id = x["unit"].as_str().unwrap_or("").to_string();
            let st = state(&id);
            Service {
                name: id.trim_end_matches(".service").into(),
                description: x["description"].as_str().unwrap_or("").into(),
                scope: scope.into(),
                running: x["active"] == "active",
                failed: x["active"] == "failed",
                enabled: st.as_deref().and_then(|s| match s {
                    "enabled" | "enabled-runtime" => Some(true),
                    "disabled" => Some(false),
                    _ => None,
                }),
                locked: false,
                id,
            }
        })
        .collect();
    // Installed but never loaded (disabled, not running).
    for x in f.as_array().into_iter().flatten() {
        let id = x["unit_file"].as_str().unwrap_or("");
        if x["state"] == "disabled" && !id.contains('@') && !out.iter().any(|s| s.id == id) {
            out.push(Service {
                id: id.into(),
                name: id.trim_end_matches(".service").into(),
                description: String::new(),
                scope: scope.into(),
                running: false,
                failed: false,
                enabled: Some(false),
                locked: false,
            });
        }
    }
    out
}

fn systemd(cx: &ScanCx, scope: &str) -> Result<Vec<Service>, String> {
    let s = format!("--{scope}");
    let units = cx.run_ok("systemctl", &[&s, "list-units", "--type=service", "--all", "--output=json", "--no-pager"])?;
    let files = cx.run_ok("systemctl", &[&s, "list-unit-files", "--type=service", "--output=json", "--no-pager"])?;
    Ok(parse_systemd(&units, &files, scope))
}

pub const PS_SERVICES: &str = r#"$o=Get-Service|Select-Object Name,DisplayName,@{n='Status';e={[int]$_.Status}},@{n='StartType';e={[int]$_.StartType}};ConvertTo-Json -InputObject @($o) -Compress"#;

/// Status: 1 stopped, 4 running. StartType: 2 automatic, 3 manual, 4 disabled.
pub fn parse_windows(json: &str) -> Vec<Service> {
    let v: serde_json::Value = serde_json::from_str(json.trim().trim_start_matches('\u{feff}')).unwrap_or_default();
    v.as_array()
        .into_iter()
        .flatten()
        .map(|x| Service {
            id: x["Name"].as_str().unwrap_or("").into(),
            name: x["DisplayName"].as_str().unwrap_or("").into(),
            description: String::new(),
            scope: "system".into(),
            running: x["Status"] == 4,
            failed: false,
            enabled: match x["StartType"].as_i64() {
                Some(2) => Some(true),
                Some(3) | Some(4) => Some(false),
                _ => None,
            },
            locked: false,
        })
        .collect()
}

/// `launchctl list`: PID, last exit status, label.
pub fn parse_launchctl(text: &str) -> Vec<Service> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let mut f = l.split('\t');
            let pid = f.next()?;
            let status = f.next()?;
            let label = f.next()?.to_string();
            (!label.starts_with("com.apple.")).then(|| Service {
                name: label.rsplit('.').next().unwrap_or(&label).into(),
                description: String::new(),
                scope: "user".into(),
                running: pid != "-",
                failed: pid == "-" && status != "0",
                enabled: None,
                locked: false,
                id: label,
            })
        })
        .collect()
}

fn launchd(cx: &ScanCx) -> Vec<Service> {
    let mut v = cx.run_ok("launchctl", &["list"]).map(|t| parse_launchctl(&t)).unwrap_or_default();
    if let Ok(rd) = std::fs::read_dir(cx.sys("/Library/LaunchDaemons")) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().trim_end_matches(".plist").to_string();
            if !n.starts_with("com.apple.") {
                v.push(Service {
                    name: n.rsplit('.').next().unwrap_or(&n).into(),
                    id: n,
                    description: String::new(),
                    scope: "system".into(),
                    running: false,
                    failed: false,
                    enabled: None,
                    locked: false,
                });
            }
        }
    }
    v
}

pub fn plan(cx: &ScanCx, s: &Service, verb: Verb) -> Result<Plan, String> {
    if s.locked && verb != Verb::Start {
        return Err(format!("{} keeps your desktop working, so Control won't {} it.", s.name, verb.as_str()));
    }
    let title = format!("{} {}", capital(verb.as_str()), s.name);
    let step = match cx.os {
        "linux" => {
            let scope = format!("--{}", s.scope);
            // Enable/disable also start/stop now, like the toggle in the page.
            let mut c = Cmd::new("systemctl", &[&scope, verb.as_str()]);
            if matches!(verb, Verb::Enable | Verb::Disable) {
                c = c.arg("--now");
            }
            Step::Run { cmd: c.arg(&s.id) }
        }
        "windows" => {
            let v = match verb {
                Verb::Enable => "auto",
                Verb::Disable => "disabled",
                v => v.as_str(),
            };
            Step::Elevated { ops: vec![Op::WinService { name: s.id.clone(), verb: v.into() }] }
        }
        _ if s.scope == "user" => {
            let dom = format!("gui/{}", arcade_uid());
            let target = format!("{dom}/{}", s.id);
            Step::Run {
                cmd: match verb {
                    Verb::Start | Verb::Restart => Cmd::new("launchctl", &["kickstart", "-k", &target]),
                    Verb::Stop => Cmd::new("launchctl", &["kill", "SIGTERM", &target]),
                    Verb::Enable => Cmd::new("launchctl", &["enable", &target]),
                    Verb::Disable => Cmd::new("launchctl", &["disable", &target]),
                },
            }
        }
        _ => Step::Elevated {
            ops: vec![Op::LaunchDaemon {
                label: s.id.clone(),
                verb: match verb {
                    Verb::Start => "load",
                    Verb::Stop => "unload",
                    Verb::Restart => "kickstart",
                    Verb::Enable => "enable",
                    Verb::Disable => "disable",
                }
                .into(),
            }],
        },
    };
    let mut p = Plan::new(title).step(step);
    p.review.method = match cx.os {
        "linux" if s.scope == "system" => "systemctl (your system asks for permission)".into(),
        "linux" => "systemctl --user".into(),
        "windows" => "Service Control Manager (asks for permission)".into(),
        _ => "launchctl".into(),
    };
    Ok(p)
}

fn capital(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_uppercase().collect::<String>() + c.as_str()).unwrap_or_default()
}

fn arcade_uid() -> u32 {
    #[cfg(unix)]
    {
        unsafe extern "C" {
            fn getuid() -> u32;
        }
        // SAFETY: getuid has no failure mode.
        unsafe { getuid() }
    }
    #[cfg(not(unix))]
    {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use control_sources::{fixture, http::FakeHttp, temp_root, FakeRunner};
    use std::sync::Arc;

    #[test]
    fn systemd_lists_and_locks() {
        let r = FakeRunner::new()
            .answer("systemctl --user list-units --type=service --all --output=json --no-pager", &fixture("systemd/256/list-units-user.json"))
            .answer("systemctl --user list-unit-files --type=service --output=json --no-pager", &fixture("systemd/256/list-unit-files-user.json"))
            .answer("systemctl --system list-units --type=service --all --output=json --no-pager", &fixture("systemd/256/list-units-system.json"))
            .answer("systemctl --system list-unit-files --type=service --output=json --no-pager", &fixture("systemd/256/list-unit-files-system.json"));
        let cx = ScanCx::test("linux", &temp_root("svc"), Arc::new(r), Arc::new(FakeHttp::default()));
        let v = list(&cx, &Protected::defaults("linux"));
        let docker = v.iter().find(|s| s.id == "docker.service").unwrap();
        assert!(docker.failed && docker.enabled == Some(true));
        assert!(v.iter().any(|s| s.id == "sshd.service" && !s.running), "disabled, never loaded");
        let nm = v.iter().find(|s| s.id == "NetworkManager.service").unwrap();
        assert!(nm.locked);
        assert!(plan(&cx, nm, Verb::Stop).is_err());
        let p = plan(&cx, docker, Verb::Disable).unwrap();
        assert!(matches!(&p.steps[0], Step::Run { cmd } if cmd.args == vec!["--system", "disable", "--now", "docker.service"]));
    }

    #[test]
    fn windows_and_launchd() {
        let w = parse_windows(&fixture("windows/services/Get-Service.json"));
        assert_eq!(w.len(), 5);
        assert!(w[0].running && w[0].enabled == Some(true));
        let m = parse_launchctl(&fixture("launchctl/list.txt"));
        assert_eq!(m.len(), 3);
        assert!(m[2].failed);
        let cx = ScanCx::test("windows", &temp_root("svc-w"), Arc::new(FakeRunner::new()), Arc::new(FakeHttp::default()));
        let p = plan(&cx, &w[2], Verb::Start).unwrap();
        assert_eq!(p.ops(), vec![&Op::WinService { name: "SteamService".into(), verb: "start".into() }]);
    }
}
