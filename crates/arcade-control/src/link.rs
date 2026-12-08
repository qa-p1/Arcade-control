//! Arcade Link (SPEC §7): the manifest, window actions handed to the UI, and
//! headless actions (`control.sysinfo`, `control.process-list`,
//! `control.updates`) that also run one-shot through `--arcade-invoke`.

use std::sync::mpsc::Sender;
use std::sync::Mutex;

use arcade_link::server::{Handler, InvokeContext, Reply};
use arcade_link::{Action, InvokeRequest, InvokeResult, LinkError, Manifest};
use serde_json::{json, Value};

use crate::cli::Popup;

/// Window work the Link server hands to the UI thread.
#[derive(Debug, Clone, PartialEq)]
pub enum UiCmd {
    Show { page: Option<String>, query: Option<String>, path: Option<std::path::PathBuf> },
    Toggle(Popup),
    Uninstall(String),
    Quit,
}

pub fn actions() -> Vec<Action> {
    vec![
        Action::new("control.show", "Show apps", "open").accepts(&["text/plain"]).interactive(true),
        Action::new("control.processes", "Show running apps", "open").interactive(true),
        Action::new("control.uninstall", "Uninstall an app", "uninstall").accepts(&["text/plain"]).interactive(true),
        Action::new("control.storage", "Show folder sizes", "open").accepts(&["file/folder"]).interactive(true),
        Action::new("control.sysinfo", "System information", "inspect").produces(&["application/json"]),
        Action::new("control.process-list", "List processes", "inspect").accepts(&["text/plain"]).produces(&["application/json"]),
        Action::new("control.updates", "Available updates", "inspect").produces(&["application/json"]),
    ]
}

pub fn manifest() -> Manifest {
    let mut m = Manifest::new(crate::ID, crate::VERSION, &arcade_link::manifest::current_executable());
    m.name = crate::NAME.into();
    m.actions = actions();
    m.launch.invoke = Some(vec!["--arcade-invoke".into()]);
    let s = control_core::settings::Shortcuts::defaults(control_core::settings::current_os());
    m.shortcuts = vec![
        arcade_link::manifest::Shortcut { id: "control.apps".into(), accelerator: s.apps },
        arcade_link::manifest::Shortcut { id: "control.processes".into(), accelerator: s.processes },
    ];
    m
}

pub struct ControlHandler {
    pub ui: Option<Mutex<Sender<UiCmd>>>,
    pub wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
}

/// A second start's command line, as a command for the window (RT-1).
pub fn window_command(args: &[String]) -> Result<UiCmd, String> {
    match crate::cli::parse(args) {
        Ok(crate::cli::Cmd::Show { page, query, path }) => Ok(UiCmd::Show { page, query, path }),
        Ok(crate::cli::Cmd::Toggle(p)) => Ok(UiCmd::Toggle(p)),
        Ok(crate::cli::Cmd::Quit) => Ok(UiCmd::Quit),
        _ => Err("not a window command".into()),
    }
}

impl ControlHandler {
    fn to_ui(&self, c: UiCmd) -> Result<Reply, LinkError> {
        let Some(tx) = &self.ui else { return Err(LinkError::unavailable("Arcade Control isn't showing a window in this mode")) };
        tx.lock().map_err(|_| LinkError::internal("ui"))?.send(c).map_err(|_| LinkError::unavailable("the window closed"))?;
        if let Some(w) = &self.wake {
            w();
        }
        Ok(Reply::Done(InvokeResult::message("Opened")))
    }
}

fn text_input(req: &InvokeRequest) -> Option<String> {
    req.inputs.iter().find(|c| c.kind.starts_with("text/")).and_then(|c| c.text.clone()).filter(|t| !t.trim().is_empty())
}

fn json_result(v: Value, msg: &str) -> Reply {
    let mut r = InvokeResult::outputs(vec![arcade_link::Content::text("application/json", v.to_string())], msg);
    r.data = Some(v);
    Reply::Done(r)
}

impl Handler for ControlHandler {
    fn describe(&self) -> Vec<Action> {
        actions()
    }

    fn invoke(&self, req: InvokeRequest, _: &InvokeContext) -> Result<Reply, LinkError> {
        match req.action.as_str() {
            "control.show" => self.to_ui(UiCmd::Show { page: None, query: text_input(&req), path: None }),
            "control.processes" => self.to_ui(UiCmd::Show { page: Some("processes".into()), query: None, path: None }),
            "control.uninstall" => self.to_ui(UiCmd::Uninstall(text_input(&req).ok_or_else(|| LinkError::denied("needs an app id or name"))?)),
            "control.storage" => {
                let path = req.inputs.iter().find_map(|c| c.path.clone()).map(std::path::PathBuf::from);
                self.to_ui(UiCmd::Show { page: Some("storage".into()), query: None, path })
            }
            // Hand-off from a second start (RT-1); not advertised.
            "control.toggle" => {
                let p = if text_input(&req).as_deref() == Some("processes") { Popup::Processes } else { Popup::Apps };
                self.to_ui(UiCmd::Toggle(p))
            }
            "control.cli" => {
                let args: Vec<String> = req.options.get("args").and_then(|a| serde_json::from_value(a.clone()).ok()).unwrap_or_default();
                match window_command(&args) {
                    Ok(c) => self.to_ui(c),
                    Err(e) => Err(LinkError::unsupported(&e)),
                }
            }
            "control.sysinfo" => {
                let cx = control_sources::ScanCx::system();
                Ok(json_result(control_system::info::sysinfo(&cx), "System information"))
            }
            "control.process-list" => Ok(json_result(process_list(text_input(&req).as_deref()), "Processes")),
            "control.updates" => {
                let dirs = crate::dirs();
                let mut f: control_core::cache::UpdatesFile = control_core::files::load(&dirs.updates()).into_inner();
                // Older than a day: check now (Tools asks once a day for its dot).
                if crate::now_ms() - f.checked_at > 20 * 3600 * 1000 || req.options.get("refresh").and_then(Value::as_bool) == Some(true) {
                    f = crate::store::check_updates(&control_sources::ScanCx::system());
                    let _ = control_core::files::save(&dirs.updates(), &f);
                }
                let v = json!({
                    "checkedAt": f.checked_at,
                    "count": f.count,
                    "updates": f.updates.iter().map(|u| json!({"id": u.id, "name": u.name, "source": u.source.as_str(), "from": u.from, "to": u.to})).collect::<Vec<_>>(),
                    "errors": f.errors.iter().map(|(s, e)| json!({"source": s.as_str(), "error": e})).collect::<Vec<_>>(),
                });
                Ok(json_result(v, &format!("{} updates", f.count)))
            }
            _ => Err(LinkError::unsupported("no such action")),
        }
    }

    fn activate(&self) -> Result<(), LinkError> {
        self.to_ui(UiCmd::Show { page: None, query: None, path: None }).map(|_| ())
    }

    fn quit(&self) -> Result<(), LinkError> {
        self.to_ui(UiCmd::Quit).map(|_| ())
    }

    fn status(&self) -> Value {
        json!({"onDemand": true})
    }
}

/// The same JSON shape Box's Process Finder returned, now grouped by app too.
pub fn process_list(filter: Option<&str>) -> Value {
    let mut s = control_monitor::Sampler::new();
    let _ = s.sample();
    std::thread::sleep(std::time::Duration::from_millis(250));
    let snap = s.sample();
    let me = std::process::id();
    let q = filter.map(str::to_lowercase);
    let groups = control_monitor::group(&snap.procs, &control_monitor::Hints::default());
    let mut procs: Vec<Value> = snap
        .procs
        .iter()
        .filter(|p| {
            q.as_deref()
                .map(|q| p.name.to_lowercase().contains(q) || p.exe.as_ref().map(|e| e.to_string_lossy().to_lowercase().contains(q)).unwrap_or(false))
                .unwrap_or(true)
        })
        .map(|p| {
            let app = groups.iter().find(|g| g.pids.contains(&p.pid)).filter(|g| g.kind == control_monitor::GroupKind::App).map(|g| g.name.clone());
            json!({
                "pid": p.pid,
                "name": p.name,
                "executable": p.exe,
                "startTime": p.started,
                "cpuPercent": p.cpu,
                "memoryBytes": p.mem,
                "protected": p.pid <= 1 || p.pid == me,
                "app": app,
            })
        })
        .collect();
    procs.sort_by(|a, b| b["memoryBytes"].as_u64().cmp(&a["memoryBytes"].as_u64()));
    let total = procs.len();
    procs.truncate(200);
    json!({
        "query": filter,
        "totalMatches": total,
        "listedCount": procs.len(),
        "truncated": total > procs.len(),
        "processes": procs,
        "limitations": ["Process metrics are a current snapshot; CPU is sampled over 250 ms."],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_has_every_spec_action() {
        let m = manifest();
        let ids: Vec<&str> = m.actions.iter().map(|a| a.id.as_str()).collect();
        for a in ["control.show", "control.processes", "control.uninstall", "control.storage", "control.sysinfo", "control.process-list", "control.updates"] {
            assert!(ids.contains(&a), "{a}");
        }
        assert!(m.actions.iter().all(|a| a.privacy == "local"));
        let v: Value = serde_json::from_str(&m.to_json()).unwrap();
        assert_eq!(v["id"], "arcade.control");
    }

    #[test]
    fn process_list_shape() {
        let v = process_list(None);
        assert!(v["listedCount"].as_u64().unwrap() > 0);
        assert!(v["processes"][0].get("memoryBytes").is_some());
    }
}
