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
    Show {
        page: Option<String>,
        query: Option<String>,
        path: Option<std::path::PathBuf>,
    },
    Toggle(Popup),
    /// The full window on Installed (tray "Open Arcade Control").
    Open,
    Uninstall(String),
    /// An app was opened from elsewhere (Arcade Find's `search.run`): count the use.
    Used(String),
    /// Another app changed a shortcut (`app.shortcuts.set`, e.g. its "Take it from Control"): reload them.
    ShortcutsChanged,
    /// The settings file was replaced (`app.settings.import`, Tools' restore): show and use the new values.
    SettingsChanged,
    Quit,
    /// Restart (RT-2): close, wait for running jobs, start a successor.
    Restart,
}

/// The extra tray-menu items (Tools renders them under Settings in Control's submenu).
pub const MENU_PROCESSES: &str = "processes";
pub const MENU_UPDATES: &str = "updates";
pub const MENU_STORAGE: &str = "storage";

pub fn menu_items() -> Vec<arcade_link::manifest::MenuItem> {
    use arcade_link::manifest::{MenuItem, MenuKind};
    let item =
        |id: &str, title: &str| MenuItem { id: id.into(), title: title.into(), kind: MenuKind::Action, checked: None, enabled: true, effects: Vec::new() };
    vec![item(MENU_PROCESSES, "Running apps"), item(MENU_UPDATES, "Updates"), item(MENU_STORAGE, "Storage")]
}

/// The window command for a tray-menu item.
pub fn menu_command(id: &str) -> Option<UiCmd> {
    let page = match id {
        MENU_PROCESSES => "processes",
        MENU_UPDATES => "updates",
        MENU_STORAGE => "storage",
        _ => return None,
    };
    Some(UiCmd::Show { page: Some(page.into()), query: None, path: None })
}

/// The optional Link methods a window-capable Control serves (SPEC §4.3): Tools' tray submenu shows Settings,
/// the extras and Restart only for what a peer advertises, and its shortcut editor needs `app.shortcuts.set`.
pub fn methods() -> Vec<String> {
    use arcade_link::wire::method;
    [
        method::APP_SETTINGS,
        method::APP_RESTART,
        method::APP_MENU,
        method::APP_MENU_INVOKE,
        method::APP_SHORTCUTS_SET,
        method::APP_SETTINGS_EXPORT,
        method::APP_SETTINGS_IMPORT,
        method::SEARCH_RUN,
    ]
    .map(String::from)
    .to_vec()
}

pub fn actions() -> Vec<Action> {
    vec![
        Action::new("control.show", "Show apps", "open").accepts(&["text/plain"]).interactive(true),
        Action::new("control.processes", "Show running apps", "open").accepts(&["text/plain"]).interactive(true),
        Action::new("control.uninstall", "Uninstall an app", "uninstall").accepts(&["text/plain"]).interactive(true),
        Action::new("control.storage", "Show folder sizes", "open").accepts(&["folder/reference"]).interactive(true),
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
    // On demand: a peer's interactive action starts a windowless instance that
    // serves Link and opens the window it asks for (the keeper has no endpoint).
    m.launch.background = vec!["--serve".into()];
    // The user's current keys (Tools shows and edits them); ids match docs/user/shortcuts.json. A cleared one is
    // listed with an empty accelerator (SPEC 8.5), so Tools keeps its row and can bind it again.
    let settings = crate::settings();
    let norm = |k: &str| if k.trim().is_empty() { String::new() } else { arcade_link::accelerator::normalize(k).unwrap_or_else(|_| k.trim().into()) };
    for (id, key) in [("apps", &settings.shortcuts.apps), ("processes", &settings.shortcuts.processes)] {
        m.shortcuts.push(arcade_link::manifest::Shortcut { id: id.into(), accelerator: norm(key) });
    }
    m.settings.link_enabled = settings.link_enabled;
    m
}

pub struct ControlHandler {
    pub ui: Option<Mutex<Sender<UiCmd>>>,
    pub wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    /// The window's `--status` answer (its PERF-3 first-frame times go into `app.status`).
    pub status: Option<std::sync::Arc<Mutex<Value>>>,
    /// Queued and running jobs: Tools waits for them before it replaces or restarts Control.
    pub jobs: Option<std::sync::Arc<dyn Fn() -> usize + Send + Sync>>,
}

/// A second start's command line, as a command for the window (RT-1).
pub fn window_command(args: &[String]) -> Result<UiCmd, String> {
    match crate::cli::parse(args) {
        Ok(crate::cli::Cmd::Show { page, query, path }) => Ok(UiCmd::Show { page, query, path }),
        Ok(crate::cli::Cmd::Toggle(p)) => Ok(UiCmd::Toggle(p)),
        Ok(crate::cli::Cmd::Quit) => Ok(UiCmd::Quit),
        Ok(crate::cli::Cmd::Restart) => Ok(UiCmd::Restart),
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

/// How this copy was installed (the manifest's `install`), as Arcade Find decides it.
pub fn install_method() -> arcade_link::receipt::InstallMethod {
    use arcade_link::install::{Environment, Runtime, State};
    use arcade_link::receipt::InstallMethod;
    let detection = Environment::discover().and_then(|e| Runtime::discover().and_then(|r| arcade_link::install::detect(&e, crate::ID, &r)));
    match detection {
        Ok(d) if d.state == State::DevBuild => InstallMethod::Dev,
        Ok(d) => d
            .receipt
            .as_ref()
            .filter(|_| d.state == State::InstalledHere)
            .map_or(if d.is_app_image { InstallMethod::Appimage } else { InstallMethod::Manual }, |r| r.method),
        Err(_) => InstallMethod::Manual,
    }
}

/// The manifest with Link 1.2's additions: the app events (Box Flows), docs and install method.
pub fn document() -> arcade_link::manifest::ManifestDocument {
    use arcade_link::manifest::{Docs, EventInfo, ManifestAdditions, ManifestDocument};
    let event = |id: &str, title: &str| EventInfo { id: id.into(), title: title.into(), gives: Some("application/json".into()) };
    ManifestDocument {
        manifest: manifest(),
        additions: ManifestAdditions {
            events: vec![
                event("app.installed", "An app was installed"),
                event("app.removed", "An app was removed"),
                event("app.updated", "An app was updated"),
                arcade_link::manifest::EventInfo::shortcut_used(crate::NAME),
            ],
            menu: menu_items(),
            docs: Some(Docs { version: crate::VERSION.into() }),
            install: Some(install_method()),
            // Find lists the installed apps from Control's snapshot file, even while Control isn't running.
            search: Some(arcade_link::search::SearchProvider::snapshot("Apps", &["app"])),
            ..Default::default()
        },
    }
}

/// Writes the manifest: at install and on every start (an on-demand app shows as installed without running).
pub fn write_document() -> std::io::Result<bool> {
    arcade_link::manifest::write_document(&arcade_link::Locations::discover(), &document())
}

/// `app.shortcuts.set` (Tools' shortcut editor): saves the key, rebinds, rewrites the manifest.
pub fn set_shortcut(id: &str, accelerator: &str) -> Result<arcade_link::app::ShortcutSetResult, LinkError> {
    let key = if accelerator.trim().is_empty() {
        String::new()
    } else {
        // Invalid keys and unknown ids are `denied` (SPEC §4.3), as every other app answers.
        arcade_link::accelerator::normalize(accelerator).map_err(|e| LinkError::denied(&format!("{accelerator}: {e}")))?
    };
    let path = crate::dirs().settings();
    let mut settings = crate::settings();
    match id {
        "apps" => settings.shortcuts.apps = key,
        "processes" => settings.shortcuts.processes = key,
        _ => return Err(LinkError::denied("unknown shortcut id")),
    }
    control_core::files::save(&path, &settings).map_err(|e| LinkError::internal(e.to_string()))?;
    let _ = write_document();
    // The running tray process re-registers at once; the open window picks the file up on its next settings load.
    crate::resident::set_shortcuts(&settings.shortcuts);
    let applied = crate::timer::install(&crate::timer::Paths::system(), &settings).is_ok();
    let via = match crate::hotkey::mode() {
        crate::hotkey::Mode::Hyprland => arcade_link::app::ShortcutVia::HyprlandRuntime,
        crate::hotkey::Mode::Native | crate::hotkey::Mode::StartMenu => arcade_link::app::ShortcutVia::Native,
        crate::hotkey::Mode::Manual => arcade_link::app::ShortcutVia::Manual,
    };
    let hint =
        (via == arcade_link::app::ShortcutVia::Manual).then(|| format!("Bind it in your desktop's keyboard settings to: {}", crate::hotkey::command(id)));
    Ok(arcade_link::app::ShortcutSetResult { applied: applied && hint.is_none(), via, hint })
}

/// The largest settings handoff Control reads.
const MAX_IMPORT: u64 = 1024 * 1024;

/// `app.settings.export`: the portable settings in a private handoff file.
pub fn export_settings(locations: &arcade_link::Locations) -> Result<Vec<arcade_link::Content>, LinkError> {
    let mut doc = crate::settings().portable();
    doc["app"] = json!(crate::ID);
    doc["version"] = json!(crate::VERSION);
    let text = serde_json::to_string_pretty(&doc).map_err(|e| LinkError::internal(e.to_string()))?;
    let handoff = arcade_link::Handoff::create(locations, crate::ID).map_err(|e| LinkError::unavailable(e.to_string()))?;
    let mut file = handoff.file("arcade-control-settings.json", text.as_bytes()).map_err(|e| LinkError::unavailable(e.to_string()))?;
    file.kind = "file/any".into();
    handoff.keep();
    Ok(vec![file])
}

/// `app.settings.import`: checks the whole document first, keeps a copy of the current settings, then applies it live.
pub fn import_settings(inputs: &[arcade_link::Content]) -> Result<arcade_link::app::ImportResult, LinkError> {
    let [input] = inputs else { return Err(LinkError::denied("import takes one settings file")) };
    let path = std::path::PathBuf::from(input.path.as_deref().ok_or_else(|| LinkError::denied("import takes a settings file"))?);
    let meta = std::fs::metadata(&path).map_err(|e| LinkError::denied(&format!("Couldn't read the settings file: {e}")))?;
    if !meta.is_file() || meta.len() > MAX_IMPORT {
        return Err(LinkError::denied("That isn't an Arcade Control settings file."));
    }
    let bytes = std::fs::read(&path).map_err(|e| LinkError::denied(&format!("Couldn't read the settings file: {e}")))?;
    let doc: Value = serde_json::from_slice(&bytes).map_err(|_| LinkError::denied("That isn't an Arcade Control settings file."))?;
    if doc.get("app").is_some_and(|a| a != crate::ID) {
        return Err(LinkError::denied("Those settings are from another app."));
    }
    let mut settings = crate::settings();
    settings.import(&doc).map_err(|e| LinkError::denied(&e))?;
    for key in [&mut settings.shortcuts.apps, &mut settings.shortcuts.processes] {
        if !key.trim().is_empty() {
            *key = arcade_link::accelerator::normalize(key).map_err(|e| LinkError::denied(&format!("{key}: {e}")))?;
        }
    }
    let dirs = crate::dirs();
    let unavailable = |e: std::io::Error| LinkError::unavailable(e.to_string());
    if dirs.settings().exists() {
        let copy = std::fs::read(dirs.settings()).map_err(unavailable)?;
        control_core::files::write_atomic(&dirs.backups().join("settings-before-import.json"), &copy).map_err(unavailable)?;
    }
    control_core::files::save(&dirs.settings(), &settings).map_err(unavailable)?;
    let _ = write_document();
    crate::resident::set_shortcuts(&settings.shortcuts);
    if let Err(e) = crate::timer::install(&crate::timer::Paths::system(), &settings) {
        eprintln!("arcade-control: {e}");
    }
    Ok(arcade_link::app::ImportResult { imported: true, restart_required: false })
}

impl Handler for ControlHandler {
    fn methods(&self) -> Vec<String> {
        // One-shot mode (`--arcade-invoke`) has no window to open, restart or rebind from.
        if self.ui.is_some() {
            methods()
        } else {
            Vec::new()
        }
    }

    fn settings(&self) -> Result<(), LinkError> {
        self.to_ui(UiCmd::Show { page: Some("settings".into()), query: None, path: None }).map(|_| ())
    }

    fn settings_export(&self) -> Result<Vec<arcade_link::Content>, LinkError> {
        export_settings(&arcade_link::Locations::discover())
    }

    fn settings_import(&self, inputs: &[arcade_link::Content]) -> Result<arcade_link::app::ImportResult, LinkError> {
        let result = import_settings(inputs)?;
        // The window keeps its settings in memory: without this its next save would undo the import.
        let _ = self.to_ui(UiCmd::SettingsChanged);
        Ok(result)
    }

    /// Restart waits for running jobs by itself; a caller that didn't ask to force it is told so instead.
    fn restart_ready(&self, mode: &str) -> Result<(), LinkError> {
        if mode != "force" && self.jobs.as_ref().is_some_and(|f| f() > 0) {
            return Err(LinkError::busy());
        }
        Ok(())
    }

    fn restart(&self, _mode: &str) -> Result<(), LinkError> {
        self.to_ui(UiCmd::Restart).map(|_| ())
    }

    fn menu(&self) -> Result<Vec<arcade_link::manifest::MenuItem>, LinkError> {
        Ok(menu_items())
    }

    fn menu_invoke(&self, id: &str) -> Result<(), LinkError> {
        let c = menu_command(id).ok_or_else(|| LinkError::unsupported("no such menu item"))?;
        self.to_ui(c).map(|_| ())
    }

    fn shortcuts_set(&self, id: &str, accelerator: &str) -> Result<arcade_link::app::ShortcutSetResult, LinkError> {
        let result = set_shortcut(id, accelerator)?;
        // The open window keeps its settings in memory: show the new shortcut there too.
        if let Some(tx) = &self.ui {
            let _ = tx.lock().map(|t| t.send(UiCmd::ShortcutsChanged));
            if let Some(w) = &self.wake {
                w();
            }
        }
        Ok(result)
    }

    /// A row of Control's snapshot picked in Find: the app is looked up again in Control's own index, never taken
    /// from the caller. Uninstall only opens Control's review, which asks first.
    fn search_run(&self, request: &arcade_link::search::SearchRunRequest) -> Result<arcade_link::search::SearchRunReply, LinkError> {
        use control_core::snapshot::{LAUNCH, SHOW, UNINSTALL};
        let apps = crate::store::cached_apps(&crate::dirs(), control_core::settings::current_os());
        let app = apps
            .into_iter()
            .find(|a| a.key == request.item && control_core::snapshot::listed(a))
            .ok_or_else(|| LinkError::not_found("That app isn't installed any more."))?;
        match request.action.as_str() {
            LAUNCH => {
                crate::exec::launch_app(&app)
                    .map_err(|_| LinkError::unavailable(format!("Couldn't open {}. It has no launcher Control knows about.", app.name)))?;
                // Count the use (Find's ranking and Wheel's suggestions follow it); fine if no window is listening.
                if let Some(tx) = &self.ui {
                    let _ = tx.lock().map(|t| t.send(UiCmd::Used(app.key.clone())));
                    if let Some(w) = &self.wake {
                        w();
                    }
                }
                Ok(arcade_link::search::SearchRunReply::Done)
            }
            SHOW => self
                .to_ui(UiCmd::Show { page: Some("apps".into()), query: Some(app.name.clone()), path: None })
                .map(|_| arcade_link::search::SearchRunReply::Done),
            UNINSTALL => self.to_ui(UiCmd::Uninstall(app.key.clone())).map(|_| arcade_link::search::SearchRunReply::Done),
            _ => Err(LinkError::not_found("no such action")),
        }
    }

    fn describe(&self) -> Vec<Action> {
        actions()
    }

    fn invoke(&self, req: InvokeRequest, _: &InvokeContext) -> Result<Reply, LinkError> {
        match req.action.as_str() {
            // Optional `page` option (Box's System Information opens "system").
            "control.show" => {
                let page = req.options.get("page").and_then(Value::as_str).filter(|p| crate::ui::Page::parse(p).is_some()).map(String::from);
                self.to_ui(UiCmd::Show { page, query: text_input(&req), path: None })
            }
            "control.processes" => self.to_ui(UiCmd::Show { page: Some("processes".into()), query: text_input(&req), path: None }),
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
        let window = self.status.as_ref().and_then(|s| s.lock().ok().map(|g| g.clone())).unwrap_or(Value::Null);
        let jobs = self.jobs.as_ref().map_or(0, |f| f());
        json!({
            "onDemand": !crate::resident::active(),
            // SPEC §4.3: how to start Control again after an update, and who draws its tray icon.
            "mode": if window["visible"] == true { "foreground" } else { "background" },
            "tray": crate::resident::tray_state(),
            // An install, update or uninstall is running: replacing Control now would cut it off.
            "busy": jobs > 0,
            "jobs": jobs,
            "firstFrameMs": window["firstFrameMs"],
        })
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
                .map(|q| {
                    q.parse::<u32>().ok() == Some(p.pid)
                        || p.name.to_lowercase().contains(q)
                        || p.exe.as_ref().map(|e| e.to_string_lossy().to_lowercase().contains(q)).unwrap_or(false)
                })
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
        assert_eq!(m.launch.background, vec!["--serve".to_string()]);
    }

    #[test]
    fn a_window_instance_advertises_the_standard_menu_methods() {
        let (tx, rx) = std::sync::mpsc::channel();
        let h = ControlHandler { ui: Some(Mutex::new(tx)), wake: None, status: None, jobs: None };
        let m = h.methods();
        for want in ["app.settings", "app.restart", "app.menu", "app.menu.invoke", "app.shortcuts.set"] {
            assert!(m.iter().any(|x| x == want), "{want}");
        }
        h.settings().unwrap();
        assert_eq!(rx.recv().unwrap(), UiCmd::Show { page: Some("settings".into()), query: None, path: None });
        h.restart("normal").unwrap();
        assert_eq!(rx.recv().unwrap(), UiCmd::Restart);
        for item in h.menu().unwrap() {
            h.menu_invoke(&item.id).unwrap();
            assert!(matches!(rx.recv().unwrap(), UiCmd::Show { page: Some(_), .. }), "{}", item.id);
        }
        assert!(h.menu_invoke("nope").is_err());
        // One-shot mode has no window: nothing optional is advertised.
        assert!(ControlHandler { ui: None, wake: None, status: None, jobs: None }.methods().is_empty());
    }

    #[test]
    fn the_manifest_carries_the_menu() {
        let doc = document();
        let ids: Vec<&str> = doc.additions.menu.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["processes", "updates", "storage"]);
        assert!(doc.additions.menu.iter().all(|m| menu_command(&m.id).is_some()));
    }

    #[test]
    fn restart_and_quit_hand_off_to_the_running_window() {
        assert_eq!(window_command(&["--restart".into()]).unwrap(), UiCmd::Restart);
        assert_eq!(window_command(&["--quit".into()]).unwrap(), UiCmd::Quit);
        assert_eq!(window_command(&["--settings".into()]).unwrap(), UiCmd::Show { page: Some("settings".into()), query: None, path: None });
    }

    #[test]
    fn process_list_shape() {
        let v = process_list(None);
        assert!(v["listedCount"].as_u64().unwrap() > 0);
        assert!(v["processes"][0].get("memoryBytes").is_some());
    }
}
