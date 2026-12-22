//! The full app's other pages: Startup and services, Storage, Cleanup,
//! System info, Logs, Activity and Settings (SPEC §4.4–§4.9).

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::Instant;

use arcade_link::design::egui::colour;
use arcade_link::design::egui::components::{ButtonKind, Kit, Toast, Tone};
use control_core::activity::{Entry, Outcome, Undo};
use control_core::model::App;
use control_core::plan::{Plan, Step};
use control_core::settings::SnapshotPolicy;
use control_core::text::size as fsize;
use control_sources::ScanCx;
use control_storage::cleanup::{Finding, Known};
use control_storage::scan::{Node, Opts, Progress, Scan};
use control_system::logs::{Level, Line, Query};
use control_system::services::{Service, Verb};
use control_system::startup::Item;
use eframe::egui::{self, Key, Rect, Sense, Ui, Vec2};
use serde_json::Value;

use super::widgets;
use super::{take, ControlUi, Page, Pane};
use crate::store::Store;

/// A value computed off the UI thread.
pub struct Loader<T> {
    rx: Option<Receiver<T>>,
    pub value: Option<T>,
    pub at: Option<Instant>,
}

impl<T> Default for Loader<T> {
    fn default() -> Self {
        Loader { rx: None, value: None, at: None }
    }
}

impl<T: Send + 'static> Loader<T> {
    pub fn start(&mut self, cx: Arc<ScanCx>, f: impl FnOnce(&ScanCx) -> T + Send + 'static) {
        if self.rx.is_some() {
            return;
        }
        let (tx, rx) = channel();
        self.rx = Some(rx);
        let _ = std::thread::Builder::new().name("control-page".into()).spawn(move || {
            let _ = tx.send(f(&cx));
        });
    }

    pub fn ensure(&mut self, cx: Arc<ScanCx>, f: impl FnOnce(&ScanCx) -> T + Send + 'static) {
        if self.value.is_none() {
            self.start(cx, f);
        }
    }

    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        match rx.try_recv() {
            Ok(v) => {
                self.value = Some(v);
                self.at = Some(Instant::now());
                self.rx = None;
                true
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.rx = None;
                false
            }
            Err(_) => false,
        }
    }

    pub fn loading(&self) -> bool {
        self.rx.is_some()
    }
}

type Info = (Value, Vec<control_system::health::Battery>, Vec<control_system::health::Drive>, Option<control_system::snapshots::Tool>);

#[derive(Default)]
pub struct PagesView {
    pub startup: Loader<(Vec<Item>, Vec<Service>)>,
    pub problems: Loader<Vec<Line>>,
    pub logs: Loader<Result<Vec<Line>, String>>,
    pub logs_all: bool,
    /// Earlier boots too.
    pub logs_older: bool,
    /// Only this program's lines.
    pub logs_source: Option<String>,
    /// The selected line is opened in full.
    pub logs_open: bool,
    /// Rows after filtering (set each frame).
    pub logs_len: usize,
    /// Activity filter: all, failed only, or can be undone.
    pub act_filter: ActFilter,
    pub act_len: usize,
    pub cleanup: Loader<Vec<Finding>>,
    /// Findings the search lets through.
    cleanup_len: usize,
    pub info: Loader<Info>,
    pub storage: StorageView,
    pub entries: Vec<Entry>,
    pub settings: SettingsView,
    pub snap_tool: Loader<Option<control_system::snapshots::Tool>>,
    pub discover: super::discover::DiscoverView,
    pub svc_filter: SvcFilter,
    /// Rows on the Startup page after filtering (set each frame).
    pub startup_len: usize,
    pub storage_len: usize,
    /// Cleanup ticks the user changed, by finding id.
    pub cleanup_ticks: std::collections::BTreeMap<String, bool>,
    pub sensors: Loader<Vec<control_system::sensors::Sensor>>,
}

#[derive(Default)]
pub struct SettingsView {
    /// One recorder per shortcut row, so "Change…" records only that row.
    pub recorder: arcade_link::design::egui::components::ShortcutRecorder,
    pub recorder_processes: arcade_link::design::egui::components::ShortcutRecorder,
    pub protect: String,
}

#[derive(Default)]
pub struct StorageView {
    pub drives: Vec<control_storage::Drive>,
    pub root: Option<PathBuf>,
    pub scan: Option<Scan>,
    pub rel: Vec<String>,
    pub progress: Arc<Progress>,
    rx: Option<Receiver<Scan>>,
    pub started: Option<Instant>,
    cache: PathBuf,
}

impl StorageView {
    pub fn open(&mut self, store: &Store, path: PathBuf) {
        self.cache = store.dirs.storage();
        self.rel.clear();
        self.root = Some(path.clone());
        self.scan = control_storage::scan::load(&self.cache, &path);
        if self.scan.is_none() {
            self.rescan(store.settings.cross_filesystems);
        }
    }

    pub fn rescan(&mut self, cross: bool) {
        let Some(root) = self.root.clone() else { return };
        if let Some(_old) = &self.rx {
            self.progress.cancel.store(true, Ordering::Relaxed);
        }
        let p = Arc::new(Progress::default());
        self.progress = p.clone();
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.started = Some(Instant::now());
        let cache = self.cache.clone();
        let _ = std::thread::Builder::new().name("control-storage".into()).spawn(move || {
            let s = control_storage::scan::scan(&root, Opts { cross_filesystems: cross }, &p);
            if !p.cancel.load(Ordering::Relaxed) {
                let _ = control_storage::scan::save(&cache, &s);
                let _ = tx.send(s);
            }
        });
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.rx {
            if let Ok(s) = rx.try_recv() {
                self.scan = Some(s);
                self.rx = None;
            }
        }
    }

    pub fn scanning(&self) -> bool {
        self.rx.is_some()
    }

    pub fn here(&self) -> Option<&Node> {
        control_storage::scan::find(&self.scan.as_ref()?.tree, &self.rel)
    }

    pub fn path_of(&self, child: &str) -> Option<PathBuf> {
        let mut p = self.scan.as_ref()?.root.clone();
        for r in &self.rel {
            p.push(r);
        }
        p.push(child);
        Some(p)
    }

    /// The current folder's children, filtered and largest first.
    pub fn children(&self, q: &str) -> Vec<&Node> {
        let q = q.trim().to_lowercase();
        let mut v: Vec<&Node> =
            self.here().map(|n| n.children.iter().filter(|c| q.is_empty() || c.name.to_lowercase().contains(&q)).collect()).unwrap_or_default();
        v.sort_by(|a, b| b.size.cmp(&a.size));
        v
    }
}

fn home() -> PathBuf {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// Paths Control won't offer to Trash from Storage.
fn protected_path(store: &Store, p: &Path) -> bool {
    let s = p.to_string_lossy().to_lowercase();
    let sys = [
        "/usr",
        "/bin",
        "/sbin",
        "/lib",
        "/lib64",
        "/etc",
        "/boot",
        "/proc",
        "/sys",
        "/dev",
        "/var/lib/pacman",
        "/system",
        "/library",
        "c:\\windows",
        "c:\\program files",
    ];
    p.parent().is_none()
        || p == home()
        || sys.iter().any(|x| s == *x || s.starts_with(&format!("{x}/")) || s.starts_with(&format!("{x}\\")))
        || store.protected.paths.iter().any(|x| s.starts_with(&x.to_lowercase()))
}

impl PagesView {
    pub fn entered(&mut self, p: Page, store: &Store) {
        let cx = store.cx.clone();
        match p {
            Page::Startup => self.startup.start(cx, startup_load(store)),
            Page::Storage => {
                self.storage.drives = control_storage::drives();
                if self.storage.root.is_none() {
                    self.storage.open(store, home());
                }
            }
            Page::Cleanup => self.cleanup.ensure(cx, cleanup_load(store)),
            Page::SysInfo => self.info.ensure(cx, |cx| {
                (
                    control_system::info::sysinfo(cx),
                    control_system::health::batteries(cx),
                    control_system::health::drives(cx),
                    control_system::snapshots::tool(cx),
                )
            }),
            Page::Logs => self.load_logs(store),
            Page::Activity => self.entries = control_core::activity::Log::new(&store.dirs.activity()).entries(),
            _ => {}
        }
    }

    fn load_logs(&mut self, store: &Store) {
        let (all, older) = (self.logs_all, self.logs_older);
        self.logs = Loader::default();
        self.logs.start(store.cx.clone(), move |cx| control_system::logs::read(cx, &Query { all_levels: all, older, limit: if older { 6000 } else { 3000 } }));
    }

    pub fn pump(&mut self, store: &mut Store) {
        self.startup.poll();
        self.problems.poll();
        self.logs.poll();
        self.cleanup.poll();
        self.info.poll();
        self.snap_tool.poll();
        self.discover.catalog.poll();
        self.sensors.poll();
        self.storage.poll();
        let _ = store;
    }

    pub fn job_done(&mut self, plan: &Plan, store: &Store) {
        let t = plan.title.to_lowercase();
        if t.contains("login") || t.contains("service") || t.contains("start") || t.contains("stop") || t.contains("enable") || t.contains("disable") {
            self.startup.value = None;
            self.startup.start(store.cx.clone(), startup_load(store));
        }
        if t.starts_with("clean") || t.starts_with("uninstall") {
            self.cleanup.value = None;
        }
        if plan.steps.iter().any(|s| matches!(s, Step::Trash { .. })) && self.storage.root.is_some() {
            self.storage.rescan(store.settings.cross_filesystems);
        }
        self.entries = control_core::activity::Log::new(&store.dirs.activity()).entries();
    }

    pub fn len(&self, p: Page) -> usize {
        match p {
            Page::Startup => self.startup_len,
            Page::Storage => self.storage_len,
            Page::Cleanup => self.cleanup_len,
            Page::Logs => self.logs_len,
            Page::Activity => self.act_len,
            _ => 0,
        }
    }

    /// Page-level steps of the Escape ladder; true when one was taken.
    pub fn escape(&mut self, p: Page) -> bool {
        if p == Page::Storage && !self.storage.rel.is_empty() {
            self.storage.rel.pop();
            return true;
        }
        if p == Page::Logs && self.logs_open {
            self.logs_open = false;
            return true;
        }
        false
    }

    pub fn has_own_input(&self, p: Page) -> bool {
        p == Page::Settings
    }

    /// Lines from this boot's errors that name the app (SPEC §4.7).
    pub fn problem_lines(&mut self, app: &App) -> Vec<Line> {
        let Some(lines) = &self.problems.value else { return Vec::new() };
        let mut names: Vec<String> = vec![app.name.to_lowercase()];
        names.extend(app.records.iter().map(|r| r.id.to_lowercase()));
        let refs: Vec<&str> = names.iter().map(String::as_str).collect();
        control_system::logs::for_app(lines, &refs).into_iter().cloned().collect()
    }

    pub fn problems_for(&mut self, app: &App) -> usize {
        self.problem_lines(app).len()
    }

    /// From the startup list, loaded with the first details pane.
    pub fn starts_at_login(&self, app: &App) -> Option<bool> {
        let (items, _) = self.startup.value.as_ref()?;
        let n = app.name.to_lowercase();
        let ids: Vec<String> = app.records.iter().map(|r| r.id.to_lowercase()).collect();
        let hit = items.iter().find(|i| {
            let nm = i.name.to_lowercase();
            nm == n || ids.contains(&nm) || ids.iter().any(|id| i.id.to_lowercase().contains(id.as_str()) && id.len() > 3)
        });
        Some(hit.is_some_and(|i| i.enabled))
    }

    /// Starts the loads the Apps details pane uses.
    pub fn want_for_details(&mut self, store: &Store) {
        self.startup.ensure(store.cx.clone(), startup_load(store));
        self.problems
            .ensure(store.cx.clone(), |cx| control_system::logs::read(cx, &Query { all_levels: false, older: false, limit: 2000 }).unwrap_or_default());
    }
}

fn startup_load(store: &Store) -> impl FnOnce(&ScanCx) -> (Vec<Item>, Vec<Service>) + Send + 'static {
    let protected = store.protected.clone();
    move |cx| (control_system::startup::list(cx), control_system::services::list(cx, &protected))
}

fn cleanup_load(store: &Store) -> impl FnOnce(&ScanCx) -> Vec<Finding> + Send + 'static {
    let mut known = Known::default();
    for a in &store.apps {
        known.installed.push(a.name.to_lowercase());
        for r in &a.records {
            known.installed.push(r.id.to_lowercase());
            if let Some(b) = r.extra("bundle-id") {
                known.installed.push(b.to_lowercase());
            }
        }
    }
    let log = control_core::activity::Log::new(&store.dirs.activity());
    for e in log.entries().into_iter().filter(|e| e.kind == "uninstall" && e.outcome == Outcome::Ok) {
        if let Some(n) = e.title.strip_prefix("Uninstall ") {
            known.removed.push(n.to_lowercase());
        }
    }
    move |cx| {
        let mut v = control_storage::cleanup::find_all(cx, &known);
        v.sort_by(|a, b| b.size.unwrap_or(0).cmp(&a.size.unwrap_or(0)));
        v
    }
}

pub fn hints(p: Page) -> Vec<(&'static str, &'static str)> {
    match p {
        Page::Startup => vec![("Space", "On/off"), ("↵", "Start/stop"), ("^R", "Reload")],
        Page::Storage => vec![("↵", "Open"), ("⌫", "Up"), ("⌦", "Trash"), ("^R", "Scan again")],
        Page::Cleanup => vec![("Space", "Tick"), ("↵", "Review one"), ("^⇧C", "Clean ticked"), ("^R", "Look again")],
        Page::SysInfo => vec![("^C", "Copy diagnostics")],
        Page::Logs => vec![("↵", "Whole line"), ("^A", "Everything / errors"), ("^E", "Earlier boots"), ("^C", "Copy line")],
        Page::Activity => vec![("^Z", "Undo"), ("^C", "Copy log"), ("Tab", "Filter")],
        _ => vec![],
    }
}

pub fn keys(c: &mut ControlUi, ctx: &egui::Context) {
    let sel = c.sel;
    match c.page {
        Page::Startup => {
            if take(ctx, true, false, Key::R) {
                reload_startup(c);
                return;
            }
            if c.pages.startup.value.is_none() {
                return;
            }
            let (items, svcs) = startup_rows(c);
            if take(ctx, false, false, Key::Space) {
                if let Some(i) = items.get(sel) {
                    toggle_item(c, i);
                } else if let Some(s) = svcs.get(sel - items.len()) {
                    if let Some(on) = s.enabled {
                        service(c, s, if on { Verb::Disable } else { Verb::Enable });
                    }
                }
            }
            if take(ctx, false, false, Key::Enter) && sel >= items.len() {
                if let Some(s) = svcs.get(sel - items.len()) {
                    service(c, s, if s.running { Verb::Stop } else { Verb::Start });
                }
            }
        }
        Page::Storage => {
            if take(ctx, true, false, Key::R) {
                c.pages.storage.rescan(c.store.settings.cross_filesystems);
            }
            let kids: Vec<(String, bool, u64)> = c.pages.storage.children(&c.query).iter().map(|n| (n.name.clone(), n.dir, n.size)).collect();
            if take(ctx, false, false, Key::Enter) {
                if let Some((name, true, _)) = kids.get(sel) {
                    c.pages.storage.rel.push(name.clone());
                    c.sel = 0;
                    c.query.clear();
                }
            }
            if c.query.is_empty() && take(ctx, false, false, Key::Backspace) && c.pages.storage.rel.pop().is_some() {
                c.sel = 0;
            }
            if take(ctx, false, false, Key::Delete) {
                if let Some((name, _, size)) = kids.get(sel) {
                    trash_review(c, name, *size);
                }
            }
        }
        Page::Cleanup => {
            if take(ctx, true, false, Key::R) {
                look_again(c);
                return;
            }
            if take(ctx, true, true, Key::C) {
                clean_ticked(c);
                return;
            }
            if take(ctx, false, false, Key::Space) {
                if let Some(f) = cleanup_rows(c).get(sel).copied().and_then(|i| c.pages.cleanup.value.as_ref()?.get(i)) {
                    let on = cleanup_ticked(f, &c.pages.cleanup_ticks);
                    c.pages.cleanup_ticks.insert(f.id.clone(), !on);
                }
            }
            if take(ctx, false, false, Key::Enter) {
                if let Some(f) = cleanup_rows(c).get(sel).copied().and_then(|i| c.pages.cleanup.value.as_ref()?.get(i)) {
                    let plan = f.plan.clone();
                    c.review_plan(Ok(plan));
                }
            }
        }
        Page::SysInfo => {
            if take(ctx, true, false, Key::C) {
                copy_diagnostics(c);
            }
        }
        Page::Logs => {
            if take(ctx, true, false, Key::A) {
                c.pages.logs_all = !c.pages.logs_all;
                c.pages.load_logs(&c.store);
            }
            if take(ctx, true, false, Key::E) {
                c.pages.logs_older = !c.pages.logs_older;
                c.pages.load_logs(&c.store);
            }
            if take(ctx, true, false, Key::C) {
                copy_log_line(c);
            }
            if take(ctx, false, false, Key::Enter) {
                c.pages.logs_open = !c.pages.logs_open;
            }
        }
        Page::Activity => {
            let e = activity_rows(c).get(sel).map(|&i| c.pages.entries[i].clone());
            if take(ctx, true, false, Key::Z) {
                if let Some(e) = &e {
                    undo(c, e);
                }
            }
            if take(ctx, true, false, Key::C) {
                if let Some(e) = &e {
                    copy_activity(c, e);
                }
            }
            if take(ctx, false, false, Key::Tab) {
                c.pages.act_filter = c.pages.act_filter.next();
                c.sel = 0;
            }
        }
        _ => {}
    }
}

fn toggle_item(c: &mut ControlUi, i: &Item) {
    if let Some(why) = &i.locked {
        c.toast(why, Tone::Neutral);
        return;
    }
    match control_system::startup::toggle(&c.store.cx, i, !i.enabled) {
        Ok(p) => {
            c.submit(p);
        }
        Err(e) => c.toast(&control_core::text::couldnt(&format!("change {}", i.name), &e, "Try again."), Tone::Danger),
    }
}

fn service(c: &mut ControlUi, s: &Service, v: Verb) {
    if s.locked {
        c.toast(&format!("{} is needed by the desktop, so Control won't change it.", s.name), Tone::Warn);
        return;
    }
    match control_system::services::plan(&c.store.cx, s, v) {
        Ok(p) => {
            c.submit(p);
        }
        Err(e) => c.toast(&control_core::text::couldnt(&format!("{} {}", v.as_str(), s.name), &e, "Try again."), Tone::Danger),
    }
}

fn trash_review(c: &mut ControlUi, name: &str, size: u64) {
    let Some(path) = c.pages.storage.path_of(name) else { return };
    if protected_path(&c.store, &path) {
        c.toast(&format!("{} is part of the system, so Control won't move it.", path.display()), Tone::Warn);
        return;
    }
    let mut plan = Plan::new(format!("Move {name} to the Trash")).step(Step::Trash { paths: vec![path.clone()] });
    plan.effects.removes = vec![(path.display().to_string(), Some(size))];
    plan.effects.freed = size as i64;
    plan.review.title = format!("Move {name} to the Trash?");
    plan.review.method = "Moves it to the Trash. You can put it back from there.".into();
    c.review_plan(Ok(plan));
}

fn undo(c: &mut ControlUi, e: &Entry) {
    let Some(u) = &e.undo else {
        c.toast("This can't be undone from Control.", Tone::Neutral);
        return;
    };
    if e.undone {
        c.toast("Already undone.", Tone::Neutral);
        return;
    }
    let res: Result<String, String> = match u {
        Undo::Trash { paths } => crate::exec::restore_trashed(paths),
        Undo::Snapshot { tool, id } => {
            let snap = control_system::snapshots::Snap { id: id.clone(), when: String::new(), description: String::new(), ours: true };
            let (text, _) = control_system::snapshots::rollback(&c.store.cx, &snap);
            let _ = tool;
            Err(text)
        }
        Undo::Startup { id, enabled } => match c.pages.startup.value.as_ref().and_then(|(i, _)| i.iter().find(|x| &x.id == id).cloned()) {
            Some(item) => control_system::startup::toggle(&c.store.cx, &item, !enabled).map(|p| {
                c.submit(p);
                "Switching it back".to_string()
            }),
            None => Err("Open Startup and services first, then try again.".into()),
        },
        Undo::Service { unit, enabled, .. } => match c.pages.startup.value.as_ref().and_then(|(_, s)| s.iter().find(|x| &x.id == unit).cloned()) {
            Some(s) => control_system::services::plan(&c.store.cx, &s, if *enabled { Verb::Disable } else { Verb::Enable }).map(|p| {
                c.submit(p);
                "Switching it back".to_string()
            }),
            None => Err("Open Startup and services first, then try again.".into()),
        },
        Undo::Permission { app } => {
            c.submit(Plan::new(format!("Reset permissions of {app}")).step(Step::Run { cmd: control_sources::linux::Flatpak::reset_cmd(app) }));
            Ok("Resetting its permissions".into())
        }
    };
    match res {
        Ok(m) => {
            let _ = control_core::activity::Log::new(&c.store.dirs.activity()).mark_undone(&e.id);
            c.pages.entries = control_core::activity::Log::new(&c.store.dirs.activity()).entries();
            c.toast(&m, Tone::Ok);
        }
        Err(m) => c.toast(&m, Tone::Neutral),
    }
}

pub fn body(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    if matches!(c.pane, Pane::Review(_) | Pane::Log(_)) {
        let full = ui.available_rect_before_wrap();
        let mut ru = ui.new_child(egui::UiBuilder::new().max_rect(full.shrink2(Vec2::new(24.0, 16.0))));
        match c.pane {
            Pane::Log(id) => super::apps::log_pane(c, &mut ru, kit, id),
            _ => super::apps::review_pane(c, &mut ru, kit),
        }
        return;
    }
    let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap()));
    let ui = &mut inner;
    match c.page {
        Page::Startup => startup(c, ui, kit),
        Page::Storage => storage(c, ui, kit),
        Page::Cleanup => cleanup(c, ui, kit),
        Page::SysInfo => sysinfo(c, ui, kit),
        Page::Logs => logs(c, ui, kit),
        Page::Activity => activity(c, ui, kit),
        Page::Settings => settings(c, ui, kit),
        Page::Discover => {}
        _ => {}
    }
}

/// Startup rows after the search and the service filter, in display order.
pub fn startup_rows(c: &ControlUi) -> (Vec<Item>, Vec<Service>) {
    let Some((items, svcs)) = &c.pages.startup.value else { return (Vec::new(), Vec::new()) };
    let q = c.query.trim().to_lowercase();
    let hit = |a: &str, b: &str, d: &str| q.is_empty() || a.to_lowercase().contains(&q) || b.to_lowercase().contains(&q) || d.to_lowercase().contains(&q);
    let items: Vec<Item> = items.iter().filter(|i| hit(&i.name, &i.command, &i.source)).cloned().collect();
    let mut svcs: Vec<Service> = svcs
        .iter()
        .filter(|s| hit(&s.name, &s.id, &s.description))
        .filter(|s| match c.pages.svc_filter {
            SvcFilter::All => true,
            SvcFilter::Running => s.running,
            SvcFilter::Failed => s.failed,
            SvcFilter::AtBoot => s.enabled == Some(true),
        })
        .cloned()
        .collect();
    svcs.sort_by(|a, b| {
        b.failed.cmp(&a.failed).then(a.scope.cmp(&b.scope).reverse()).then_with(|| svc_title(a).to_lowercase().cmp(&svc_title(b).to_lowercase()))
    });
    (items, svcs)
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub enum SvcFilter {
    #[default]
    All,
    Running,
    Failed,
    AtBoot,
}

fn svc_title(s: &Service) -> &str {
    if s.description.is_empty() {
        &s.name
    } else {
        &s.description
    }
}

fn startup(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    use super::page::{self, Btn, Item as PItem, Lead};
    let p = kit.palette;
    if c.pages.startup.value.is_none() {
        c.pages.startup.ensure(c.store.cx.clone(), startup_load(&c.store));
    }
    let loading = c.pages.startup.value.is_none();
    let (all_items, all_svcs) = c.pages.startup.value.clone().unwrap_or_default();
    let (items, svcs) = startup_rows(c);
    c.pages.startup_len = items.len() + svcs.len();
    let on = all_items.iter().filter(|i| i.enabled).count();
    let running = all_svcs.iter().filter(|s| s.running).count();
    let failed = all_svcs.iter().filter(|s| s.failed).count();
    let sub = if loading {
        "Reading what starts with your computer…".to_string()
    } else {
        let mut t = format!("{on} of {} start when you log in · {running} services running", all_items.len());
        if failed > 0 {
            t.push_str(&format!(" · {failed} failed"));
        }
        t
    };
    let mut act: Option<Box<dyn FnOnce(&mut ControlUi)>> = None;
    let sel = c.sel;
    let follow = c.follow_sel;
    page::scroll(ui, "startup", |ui| {
        page::head(ui, kit, "Startup and services", &sub, |ui| {
            if page::btn(ui, kit, "Reload", Btn::Default, Some("⌃R"), !c.pages.startup.loading(), false).clicked() {
                act = Some(Box::new(reload_startup));
            }
        });
        if loading {
            for _ in 0..6 {
                kit.skeleton_row(ui);
            }
            return;
        }
        let note = format!("{on} on · switching one off never deletes anything");
        page::group(ui, kit, Some(("Starts when you log in", &note)), |ui| {
            if items.is_empty() {
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    page::note(ui, kit, if c.query.is_empty() { "Nothing starts when you log in." } else { "Nothing here matches the search." });
                });
                ui.add_space(12.0);
            }
            let n = items.len();
            for (i, it) in items.iter().enumerate() {
                let row = PItem {
                    lead: Lead::Tile(&it.name),
                    sub: vec![(format!("{} · ", it.source), None), (it.command.clone(), Some(colour(p.faint)))],
                    selected: i == sel,
                    last: i + 1 == n,
                    ..PItem::new(&it.name)
                };
                let locked = it.locked.clone();
                let out = page::item(ui, kit, &row, if locked.is_some() { 120.0 } else { 40.0 }, |ui| match &locked {
                    Some(why) => {
                        page::pill(ui, kit, "Read-only", Tone::Neutral).on_hover_text(why);
                    }
                    None => {
                        let r = page::switch(ui, kit, &it.name, it.enabled, true).on_hover_text(if it.enabled { "On: starts when you log in" } else { "Off" });
                        if r.clicked() {
                            let it = it.clone();
                            act = Some(Box::new(move |c: &mut ControlUi| toggle_item(c, &it)));
                        }
                    }
                });
                if out.row.clicked() && act.is_none() {
                    act = Some(Box::new(move |c: &mut ControlUi| c.sel = i));
                }
                if i == sel && follow {
                    out.row.scroll_to_me(None);
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
            let svc_n = |f: SvcFilter| {
                all_svcs
                    .iter()
                    .filter(|s| match f {
                        SvcFilter::All => true,
                        SvcFilter::Running => s.running,
                        SvcFilter::Failed => s.failed,
                        SvcFilter::AtBoot => s.enabled == Some(true),
                    })
                    .count()
            };
            for (f, label) in
                [(SvcFilter::All, "All services"), (SvcFilter::Running, "Running"), (SvcFilter::AtBoot, "Start at boot"), (SvcFilter::Failed, "Failed")]
            {
                let n = svc_n(f);
                if f == SvcFilter::Failed && n == 0 {
                    continue;
                }
                if page::chip(ui, kit, &format!("{label} · {n}"), c.pages.svc_filter == f).clicked() {
                    act = Some(Box::new(move |c: &mut ControlUi| {
                        c.pages.svc_filter = f;
                        c.sel = 0;
                    }));
                }
            }
        });
        let note = if cfg!(windows) {
            "System services ask Windows for permission · ones Windows needs are locked"
        } else {
            "System services ask for your password · ones the desktop needs are locked"
        };
        page::group(ui, kit, Some(("Services", note)), |ui| {
            // Column labels over the trailing controls.
            let (hr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 26.0), Sense::hover());
            let cols = svc_cols(hr.right() - 14.0);
            for (x, t) in cols.iter().zip(["Scope", "Status", "At boot", ""]) {
                widgets::text(ui, egui::pos2((x.0 + x.1) / 2.0, hr.center().y), egui::Align2::CENTER_CENTER, t, 11.5, 500, colour(p.faint));
            }
            widgets::text(ui, egui::pos2(hr.left() + 14.0, hr.center().y), egui::Align2::LEFT_CENTER, "Service", 11.5, 500, colour(p.faint));
            ui.painter().hline(hr.x_range(), hr.bottom() - 0.5, egui::Stroke::new(1.0, colour(p.line)));
            if svcs.is_empty() {
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    let none = if !all_svcs.is_empty() {
                        "No services match."
                    } else if cfg!(target_os = "linux") {
                        "No services to show. Control lists systemd's, and systemd isn't running here."
                    } else {
                        "No services to show."
                    };
                    page::note(ui, kit, none);
                });
                ui.add_space(12.0);
            }
            let n = svcs.len();
            let base = items.len();
            for (k, s) in svcs.iter().enumerate() {
                let i = base + k;
                let dot = if s.failed {
                    colour(kit.ink.danger)
                } else if s.running {
                    colour(kit.ink.ok)
                } else {
                    colour(p.line_strong)
                };
                let row = PItem {
                    lead: Lead::Dot(dot),
                    sub: vec![(s.id.clone(), Some(colour(p.faint)))],
                    mono_sub: true,
                    selected: i == sel,
                    last: k + 1 == n,
                    height: 48.0,
                    ..PItem::new(svc_title(s))
                };
                let out = page::item(ui, kit, &row, SVC_SCOPE + SVC_STATUS + SVC_BOOT + SVC_ACTIONS + 24.0, |ui| {
                    let area = ui.max_rect();
                    let [scope, status, boot, actions] = svc_cols(area.right());
                    let cell = |ui: &mut Ui, x: (f32, f32), layout: egui::Layout| {
                        let r = egui::Rect::from_x_y_ranges(x.0..=x.1, area.y_range());
                        ui.new_child(egui::UiBuilder::new().max_rect(r).layout(layout))
                    };
                    let centred = egui::Layout::left_to_right(egui::Align::Center).with_main_align(egui::Align::Center).with_main_justify(true);
                    let mut a = cell(ui, actions, egui::Layout::right_to_left(egui::Align::Center));
                    a.spacing_mut().item_spacing.x = 6.0;
                    if s.locked {
                        page::pill(&mut a, kit, "Locked", Tone::Neutral).on_hover_text("The desktop needs it, so Control won't change it.");
                    } else {
                        let verbs: &[Verb] = if s.running { &[Verb::Restart, Verb::Stop] } else { &[Verb::Start] };
                        for v in verbs {
                            if page::btn(&mut a, kit, verb_label(*v), Btn::Default, None, true, true).clicked() {
                                let (s, v) = (s.clone(), *v);
                                act = Some(Box::new(move |c: &mut ControlUi| service(c, &s, v)));
                            }
                        }
                    }
                    let mut b = cell(ui, boot, centred);
                    match s.enabled {
                        Some(on) => {
                            let r = page::switch(&mut b, kit, &format!("Start {} at boot", svc_title(s)), on, !s.locked).on_hover_text(if on {
                                "Starts at boot"
                            } else {
                                "Doesn't start at boot"
                            });
                            if r.clicked() {
                                let s = s.clone();
                                act = Some(Box::new(move |c: &mut ControlUi| service(c, &s, if on { Verb::Disable } else { Verb::Enable })));
                            }
                        }
                        None => {
                            b.label(egui::RichText::new("Static").size(12.0).color(colour(p.faint))).on_hover_text("Started by something else when needed");
                        }
                    }
                    let mut st = cell(ui, status, centred);
                    let (t, tone) = match (s.failed, s.running) {
                        (true, _) => ("Failed", Tone::Danger),
                        (_, true) => ("Running", Tone::Ok),
                        _ => ("Stopped", Tone::Neutral),
                    };
                    page::pill(&mut st, kit, t, tone);
                    let mut sc = cell(ui, scope, centred);
                    sc.label(egui::RichText::new(if s.scope == "user" { "Your account" } else { "System" }).size(12.0).color(colour(p.muted)));
                });
                if out.row.clicked() && act.is_none() {
                    act = Some(Box::new(move |c: &mut ControlUi| c.sel = i));
                }
                if i == sel && follow {
                    out.row.scroll_to_me(None);
                }
            }
        });
    });
    if let Some(f) = act {
        f(c);
    }
}

/// The x ranges of the Scope, Status, At boot and actions columns, ending at `right`.
fn svc_cols(right: f32) -> [(f32, f32); 4] {
    let a = (right - SVC_ACTIONS, right);
    let b = (a.0 - 8.0 - SVC_BOOT, a.0 - 8.0);
    let c = (b.0 - 8.0 - SVC_STATUS, b.0 - 8.0);
    let d = (c.0 - 8.0 - SVC_SCOPE, c.0 - 8.0);
    [d, c, b, a]
}

const SVC_SCOPE: f32 = 96.0;
const SVC_STATUS: f32 = 80.0;
const SVC_BOOT: f32 = 60.0;
const SVC_ACTIONS: f32 = 150.0;

fn reload_startup(c: &mut ControlUi) {
    c.pages.startup.value = None;
    c.pages.startup.start(c.store.cx.clone(), startup_load(&c.store));
}

fn verb_label(v: Verb) -> &'static str {
    match v {
        Verb::Start => "Start",
        Verb::Stop => "Stop",
        Verb::Restart => "Restart",
        Verb::Enable => "Start at boot",
        Verb::Disable => "Don't start at boot",
    }
}

/// Rows listed at once in a folder; the rest are summed in one line.
const STORAGE_ROWS: usize = 300;

fn storage(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    use super::page::{self, Btn};
    let p = kit.palette;
    if c.pages.storage.drives.is_empty() {
        c.pages.storage.drives = control_storage::drives();
    }
    let mut act: Option<Box<dyn FnOnce(&mut ControlUi)>> = None;
    let sel = c.sel;
    let follow = c.follow_sel;
    let query = c.query.clone();
    c.pages.storage_len = c.pages.storage.children(&query).len().min(STORAGE_ROWS);
    let st = &c.pages.storage;
    let root = st.root.clone().unwrap_or_default();
    let sub = format!("What fills {}. Enter opens a folder, Backspace goes up, Delete moves it to the Trash.", root.display());
    page::scroll(ui, "storage", |ui| {
        page::head(ui, kit, "Storage", &sub, |ui| {
            if page::btn(ui, kit, if st.scanning() { "Scanning…" } else { "Scan again" }, Btn::Default, Some("⌃R"), !st.scanning(), false).clicked() {
                act = Some(Box::new(|c: &mut ControlUi| c.pages.storage.rescan(c.store.settings.cross_filesystems)));
            }
            if page::btn(ui, kit, "Home folder", Btn::Default, None, true, false).clicked() {
                act = Some(Box::new(|c: &mut ControlUi| {
                    c.pages.storage.open(&c.store, home());
                    c.sel = 0;
                }));
            }
        });
        // Drives: equal tiles; the one being looked at has an accent edge.
        let w = ui.available_width();
        let cols = (((w + 12.0) / (260.0 + 12.0)).floor() as usize).clamp(1, st.drives.len().max(1));
        let tw = (w - 12.0 * (cols as f32 - 1.0)) / cols as f32;
        for row in st.drives.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for d in row {
                    let (rect, r) = ui.allocate_exact_size(Vec2::new(tw, 74.0), Sense::click());
                    let here = root.starts_with(&d.mount)
                        && st.drives.iter().filter(|x| root.starts_with(&x.mount)).map(|x| x.mount.as_os_str().len()).max() == Some(d.mount.as_os_str().len());
                    let edge = if here { egui::Stroke::new(1.5, colour(p.accent)) } else { egui::Stroke::new(1.0, colour(p.line)) };
                    ui.painter().rect(rect, 10.0, colour(if r.hovered() { p.hover } else { p.panel }), edge, egui::StrokeKind::Inside);
                    let used = d.total.saturating_sub(d.available);
                    let f = if d.total > 0 { used as f32 / d.total as f32 } else { 0.0 };
                    let title = format!("{} ({})", d.mount.display(), d.fs);
                    let right = format!("{} of {}", fsize(used), fsize(d.total));
                    let rr = widgets::text(ui, rect.right_top() + Vec2::new(-14.0, 22.0), egui::Align2::RIGHT_CENTER, &right, 12.0, 400, colour(p.muted));
                    let t = widgets::fit(ui, &title, 13.0, rr.left() - rect.left() - 36.0);
                    widgets::text(ui, rect.left_top() + Vec2::new(14.0, 22.0), egui::Align2::LEFT_CENTER, &t, 13.0, 600, colour(p.text));
                    let bar = Rect::from_min_size(rect.left_top() + Vec2::new(14.0, 38.0), Vec2::new(rect.width() - 28.0, 8.0));
                    page::bar(
                        ui,
                        kit,
                        bar,
                        f,
                        colour(if f > 0.9 {
                            kit.ink.danger
                        } else if f > 0.8 {
                            kit.ink.warn
                        } else {
                            p.accent
                        }),
                    );
                    let free = format!("{} free{}", fsize(d.available), if d.removable { " · removable" } else { "" });
                    widgets::text(ui, rect.left_top() + Vec2::new(14.0, 60.0), egui::Align2::LEFT_CENTER, &free, 12.0, 400, colour(p.faint));
                    if r.on_hover_text(format!("Look at {}", d.mount.display())).clicked() {
                        let m = d.mount.clone();
                        act = Some(Box::new(move |c: &mut ControlUi| {
                            c.pages.storage.open(&c.store, m);
                            c.sel = 0;
                        }));
                    }
                }
            });
        }
        // Where we are: clickable crumbs, and the scan's state.
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let base = st.scan.as_ref().map(|s| s.root.display().to_string()).unwrap_or_else(|| root.display().to_string());
            let crumbs: Vec<String> = std::iter::once(base).chain(st.rel.iter().cloned()).collect();
            let n = crumbs.len();
            for (i, cr) in crumbs.iter().enumerate() {
                let last = i + 1 == n;
                let t = egui::RichText::new(cr).size(13.0).color(colour(if last { p.text } else { kit.ink.accent }));
                let t = if last { t.strong() } else { t };
                let r = ui.add(egui::Label::new(t).sense(if last { Sense::hover() } else { Sense::click() }));
                if !last && r.clicked() {
                    act = Some(Box::new(move |c: &mut ControlUi| {
                        c.pages.storage.rel.truncate(i);
                        c.sel = 0;
                    }));
                }
                if !last {
                    ui.label(egui::RichText::new("›").size(13.0).color(colour(p.faint)));
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if st.scanning() {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} files · {} so far",
                            st.progress.files.load(Ordering::Relaxed),
                            fsize(st.progress.bytes.load(Ordering::Relaxed))
                        ))
                        .size(12.0)
                        .color(colour(p.muted)),
                    );
                    ui.spinner();
                } else if let Some(s) = &st.scan {
                    ui.label(egui::RichText::new(format!("Scanned {}", widgets::when(s.at_ms).to_lowercase())).size(12.0).color(colour(p.faint)));
                }
            });
        });
        let Some(here) = st.here() else {
            if st.scanning() {
                for _ in 0..5 {
                    kit.skeleton_row(ui);
                }
            } else {
                kit.empty_state(ui, "folder", "Pick a drive", "Choose a drive above to see what uses its space.", |_| ());
            }
            return;
        };
        let kids = st.children(&query);
        let total = here.size.max(1);
        // Overview strip: the ten largest, then everything else.
        let (strip, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 56.0), Sense::hover());
        let mut x = strip.left();
        let big: Vec<&&Node> = kids.iter().take(10).filter(|k| k.size as f32 / total as f32 > 0.01).collect();
        let rest: u64 = total.saturating_sub(big.iter().map(|k| k.size).sum());
        let n = big.len() + usize::from(rest > 0);
        let gaps = 2.0 * n.saturating_sub(1) as f32;
        for (i, k) in big.iter().enumerate() {
            let wk = (strip.width() - gaps) * (k.size as f32 / total as f32);
            let r = Rect::from_min_size(egui::pos2(x, strip.top()), Vec2::new(wk.max(2.0), strip.height()));
            let cr = egui::CornerRadius { nw: if i == 0 { 9 } else { 0 }, sw: if i == 0 { 9 } else { 0 }, ne: 0, se: 0 };
            let col = widgets::tile_colour(&k.name).gamma_multiply(if kids.get(sel).is_some_and(|s| s.name == k.name) { 1.0 } else { 0.78 });
            ui.painter().rect_filled(r, cr, col);
            if wk > 70.0 {
                widgets::text(
                    ui,
                    r.left_top() + Vec2::new(9.0, 16.0),
                    egui::Align2::LEFT_CENTER,
                    &widgets::fit(ui, &k.name, 12.0, wk - 18.0),
                    12.0,
                    600,
                    egui::Color32::WHITE,
                );
                widgets::text(
                    ui,
                    r.left_top() + Vec2::new(9.0, 34.0),
                    egui::Align2::LEFT_CENTER,
                    &fsize(k.size),
                    11.5,
                    400,
                    egui::Color32::from_white_alpha(225),
                );
            }
            x += wk + 2.0;
        }
        if rest > 0 {
            let r = Rect::from_min_max(egui::pos2(x, strip.top()), strip.max);
            ui.painter().rect_filled(r, egui::CornerRadius { nw: 0, sw: 0, ne: 9, se: 9 }, colour(p.line));
            if r.width() > 70.0 {
                widgets::text(ui, r.left_top() + Vec2::new(9.0, 16.0), egui::Align2::LEFT_CENTER, "Everything else", 12.0, 600, colour(p.muted));
                widgets::text(ui, r.left_top() + Vec2::new(9.0, 34.0), egui::Align2::LEFT_CENTER, &fsize(rest), 11.5, 400, colour(p.muted));
            }
        }
        let note = format!("{} · {} items · {} files", fsize(here.size), here.children.len(), here.files);
        let title = if st.rel.is_empty() { "This folder".to_string() } else { st.rel.last().cloned().unwrap_or_default() };
        page::group(ui, kit, Some((&title, &note)), |ui| {
            if kids.is_empty() {
                ui.add_space(12.0);
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    page::note(ui, kit, if query.is_empty() { "This folder is empty." } else { "Nothing here matches the search." });
                });
                ui.add_space(12.0);
            }
            let max = kids.first().map(|k| k.size).unwrap_or(1).max(1);
            let shown = kids.len().min(STORAGE_ROWS);
            for (i, k) in kids.iter().take(shown).enumerate() {
                let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::click());
                let last = i + 1 == shown && kids.len() <= STORAGE_ROWS;
                let rad = if last { egui::CornerRadius { nw: 0, ne: 0, sw: 10, se: 10 } } else { egui::CornerRadius::ZERO };
                if i == sel {
                    ui.painter().rect_filled(rect, rad, colour(p.accent_soft));
                    ui.painter().rect_filled(Rect::from_min_size(rect.min + Vec2::new(0.0, 5.0), Vec2::new(2.0, rect.height() - 10.0)), 1.0, colour(p.accent));
                    if follow {
                        r.scroll_to_me(None);
                    }
                } else if r.hovered() {
                    ui.painter().rect_filled(rect, rad, colour(p.hover));
                }
                if !last {
                    ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, egui::Stroke::new(1.0, colour(p.line)));
                }
                let cy = rect.center().y;
                kit.paint_icon_sized(
                    ui,
                    if k.dir { "folder" } else { "file" },
                    egui::pos2(rect.left() + 22.0, cy),
                    15.0,
                    colour(if k.dir { kit.ink.accent } else { p.faint }),
                );
                let name_w = 240.0f32.min(rect.width() * 0.32);
                let label = widgets::fit(ui, &k.name, 12.5, name_w);
                widgets::text(ui, egui::pos2(rect.left() + 40.0, cy), egui::Align2::LEFT_CENTER, &label, 12.5, 500, colour(p.text));
                let sz_x = rect.right() - 14.0;
                let pct = format!("{:.0}%", k.size as f32 * 100.0 / total as f32);
                widgets::text(ui, egui::pos2(sz_x, cy), egui::Align2::RIGHT_CENTER, &pct, 12.0, 400, colour(p.faint));
                widgets::text(ui, egui::pos2(sz_x - 44.0, cy), egui::Align2::RIGHT_CENTER, &fsize(k.size), 12.5, 500, colour(p.text));
                let bar_l = rect.left() + 40.0 + name_w + 16.0;
                let bar_r = sz_x - 44.0 - 80.0;
                if bar_r > bar_l + 20.0 {
                    let note = k.note.clone().unwrap_or_default();
                    if note.is_empty() {
                        page::bar(
                            ui,
                            kit,
                            Rect::from_min_max(egui::pos2(bar_l, cy - 4.0), egui::pos2(bar_r, cy + 4.0)),
                            k.size as f32 / max as f32,
                            colour(p.accent),
                        );
                    } else {
                        widgets::text(
                            ui,
                            egui::pos2(bar_l, cy),
                            egui::Align2::LEFT_CENTER,
                            &widgets::fit(ui, &note, 12.0, bar_r - bar_l),
                            12.0,
                            400,
                            colour(p.faint),
                        );
                    }
                }
                if r.double_clicked() && k.dir {
                    let n = k.name.clone();
                    act = Some(Box::new(move |c: &mut ControlUi| {
                        c.pages.storage.rel.push(n);
                        c.sel = 0;
                    }));
                } else if r.clicked() {
                    act = Some(Box::new(move |c: &mut ControlUi| c.sel = i));
                }
            }
            if kids.len() > STORAGE_ROWS {
                let more: u64 = kids.iter().skip(STORAGE_ROWS).map(|k| k.size).sum();
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    page::note(ui, kit, &format!("And {} smaller items ({}). Type to find one.", kids.len() - STORAGE_ROWS, fsize(more)));
                });
                ui.add_space(8.0);
            }
        });
    });
    if let Some(f) = act {
        f(c);
    }
}

/// Whether a finding is ticked: everything is, except data of removed apps,
/// which you tick yourself.
pub fn cleanup_ticked(f: &Finding, overrides: &std::collections::BTreeMap<String, bool>) -> bool {
    overrides.get(&f.id).copied().unwrap_or(!matches!(f.id.as_str(), "leftovers" | "containers"))
}

/// The findings the search matches, as indexes: by name, how they're cleaned, or what's in them.
fn cleanup_rows(c: &ControlUi) -> Vec<usize> {
    let q = c.query.trim().to_lowercase();
    let hit = |s: &str| s.to_lowercase().contains(&q);
    c.pages
        .cleanup
        .value
        .iter()
        .flatten()
        .enumerate()
        .filter(|(_, f)| q.is_empty() || hit(&f.title) || hit(&f.how) || f.items.iter().any(|(name, _)| hit(name)))
        .map(|(i, _)| i)
        .collect()
}

/// One review for every ticked finding.
fn clean_ticked(c: &mut ControlUi) {
    let Some(found) = c.pages.cleanup.value.clone() else { return };
    let picked: Vec<Finding> = found.into_iter().filter(|f| cleanup_ticked(f, &c.pages.cleanup_ticks)).collect();
    if picked.is_empty() {
        c.toast("Nothing is ticked. Space ticks the selected line.", Tone::Neutral);
        return;
    }
    let size: u64 = picked.iter().filter_map(|f| f.size).sum();
    let n = picked.len();
    let mut plan = Plan::combine(format!("Clean up {}", fsize(size)), picked.into_iter().map(|f| f.plan).collect());
    plan.review.title = format!("Clean up {} in {n} place{}?", fsize(size), if n == 1 { "" } else { "s" });
    c.review_plan(Ok(plan));
}

fn cleanup_icon(id: &str) -> &'static str {
    match id {
        "pacman-cache" | "aur-cache" | "brew-cache" => "archive",
        "orphans" | "flatpak-runtimes" | "snap-revisions" => "cube",
        "journal" => "list",
        "broken-launchers" | "broken-shortcuts" => "link",
        "leftovers" | "containers" => "folder",
        _ => "trash",
    }
}

fn cleanup(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    use super::page::{self, Btn, Item as PItem, Lead};
    let p = kit.palette;
    if c.pages.cleanup.value.is_none() {
        c.pages.cleanup.ensure(c.store.cx.clone(), cleanup_load(&c.store));
    }
    let found = c.pages.cleanup.value.clone();
    let loading = c.pages.cleanup.loading();
    let total: u64 = found.iter().flatten().filter_map(|f| f.size).sum();
    let ticked: Vec<&Finding> = found.iter().flatten().filter(|f| cleanup_ticked(f, &c.pages.cleanup_ticks)).collect();
    let ticked_size: u64 = ticked.iter().filter_map(|f| f.size).sum();
    let n_ticked = ticked.len();
    let sub = if loading {
        "Looking for caches, unused packages and leftovers…".to_string()
    } else if found.as_ref().is_some_and(|f| f.is_empty()) {
        "Nothing to clean right now".to_string()
    } else {
        format!("{} can be freed · found, not cleaned: nothing goes until you review it", fsize(total))
    };
    let mut act: Option<Box<dyn FnOnce(&mut ControlUi)>> = None;
    let rows = cleanup_rows(c);
    c.pages.cleanup_len = rows.len();
    if c.sel >= rows.len() {
        c.sel = rows.len().saturating_sub(1);
    }
    let sel = c.sel;
    let follow = c.follow_sel;
    page::scroll(ui, "cleanup", |ui| {
        page::head(ui, kit, "Cleanup", &sub, |ui| {
            let label = if n_ticked == 0 { "Clean ticked".to_string() } else { format!("Clean {} ticked · {}", n_ticked, fsize(ticked_size)) };
            if page::btn(ui, kit, &label, Btn::Primary, Some("⌃⇧C"), n_ticked > 0 && !loading, false).clicked() {
                act = Some(Box::new(clean_ticked));
            }
            if page::btn(ui, kit, "Look again", Btn::Default, Some("⌃R"), !loading, false).clicked() {
                act = Some(Box::new(look_again));
            }
        });
        let Some(found) = &found else {
            for _ in 0..4 {
                kit.skeleton_row(ui);
            }
            return;
        };
        if found.is_empty() {
            kit.empty_state(ui, "check", "Nothing to clean", "Caches, unused packages and leftovers are already small.", |_| ());
            return;
        }
        if rows.is_empty() {
            kit.empty_state(ui, "search", "Nothing matches", "No finding has that name. Clear the search to see them all.", |_| ());
            return;
        }
        let sized: Vec<(&Finding, u64)> = found.iter().filter_map(|f| f.size.filter(|s| *s > 0).map(|s| (f, s))).collect();
        if sized.len() >= 2 {
            let parts: Vec<(f32, egui::Color32)> = sized.iter().map(|(f, s)| (*s as f32, widgets::tile_colour(&f.title))).collect();
            page::meter(ui, &parts, 10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(14.0, 4.0);
                for (f, s) in &sized {
                    page::legend(ui, kit, widgets::tile_colour(&f.title), &format!("{} {}", f.title, fsize(*s)));
                }
            });
        }
        page::group(ui, kit, None, |ui| {
            let n = rows.len();
            for (i, f) in rows.iter().filter_map(|&at| found.get(at)).enumerate() {
                let on = cleanup_ticked(f, &c.pages.cleanup_ticks);
                let count = if f.items.is_empty() { String::new() } else { format!("{} item{}", f.items.len(), if f.items.len() == 1 { "" } else { "s" }) };
                let row = PItem {
                    tick: Some((on, true)),
                    lead: Lead::Icon(cleanup_icon(&f.id), widgets::tile_colour(&f.title)),
                    sub: vec![(f.how.clone(), None)],
                    right: Some(f.size.map(fsize).unwrap_or_else(|| "—".into())),
                    right_sub: (!count.is_empty()).then(|| (count.clone(), colour(p.faint))),
                    selected: i == sel,
                    last: i + 1 == n && i != sel,
                    ..PItem::new(&f.title)
                };
                let out = page::item(ui, kit, &row, 76.0, |ui| {
                    if page::btn(ui, kit, "Review", Btn::Default, None, true, true).clicked() {
                        let plan = f.plan.clone();
                        act = Some(Box::new(move |c: &mut ControlUi| {
                            c.sel = i;
                            c.review_plan(Ok(plan));
                        }));
                    }
                });
                if out.tick.is_some_and(|t| t.clicked()) {
                    let id = f.id.clone();
                    act = Some(Box::new(move |c: &mut ControlUi| {
                        c.pages.cleanup_ticks.insert(id, !on);
                        c.sel = i;
                    }));
                } else if out.row.double_clicked() {
                    let plan = f.plan.clone();
                    act = Some(Box::new(move |c: &mut ControlUi| c.review_plan(Ok(plan))));
                } else if out.row.clicked() && act.is_none() {
                    act = Some(Box::new(move |c: &mut ControlUi| c.sel = i));
                }
                if i == sel && follow {
                    out.row.scroll_to_me(None);
                    // The selected line lists what it found.
                    if !f.items.is_empty() {
                        egui::Frame::new().fill(colour(p.sunken)).inner_margin(egui::Margin { left: 86, right: 14, top: 8, bottom: 8 }).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for (name, size) in f.items.iter().take(8) {
                                ui.horizontal(|ui| {
                                    ui.label(egui::RichText::new(name).monospace().size(11.5).color(colour(p.muted)));
                                    if let Some(s) = size {
                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                            ui.label(egui::RichText::new(fsize(*s)).size(11.5).color(colour(p.faint)));
                                        });
                                    }
                                });
                            }
                            if f.items.len() > 8 {
                                ui.label(
                                    egui::RichText::new(format!("and {} more, all listed in the review", f.items.len() - 8)).size(11.5).color(colour(p.faint)),
                                );
                            }
                        });
                    }
                }
            }
        });
        ui.label(
            egui::RichText::new(if cfg!(windows) {
                "Files go to the Recycle Bin. Package caches and unused packages go through their own tools."
            } else {
                "Files go to the Trash. Package caches and unused packages go through their own tools."
            })
            .size(12.0)
            .color(colour(p.faint)),
        );
    });
    if let Some(f) = act {
        f(c);
    }
}

fn look_again(c: &mut ControlUi) {
    c.pages.cleanup.value = None;
    c.pages.cleanup.start(c.store.cx.clone(), cleanup_load(&c.store));
}

/// "3 h 41 min", "2 days 4 h".
pub fn uptime_text(secs: u64) -> String {
    let (d, h, m) = (secs / 86_400, secs / 3_600 % 24, secs / 60 % 60);
    match (d, h) {
        (0, 0) => format!("{m} min"),
        (0, _) => format!("{h} h {m} min"),
        (1, _) => format!("1 day {h} h"),
        _ => format!("{d} days {h} h"),
    }
}

/// Formats hardware memory (RAM/VRAM) in binary GiB/MiB so 16 GiB RAM shows as
/// "16 GiB" instead of "17.0 GB".
pub fn mem_size(bytes: u64) -> String {
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        let g = b / GIB;
        if (g - g.round()).abs() < 0.05 {
            format!("{:.0} GiB", g.round())
        } else {
            format!("{g:.1} GiB")
        }
    } else if b >= MIB {
        format!("{:.0} MiB", b / MIB)
    } else {
        fsize(bytes)
    }
}

/// The hardware cards: (caption, title, detail).
pub fn hw_cards(info: &Value) -> Vec<(String, String, String)> {
    let s = |v: &Value, k: &str| v.get(k).and_then(|x| x.as_str().map(str::to_string).or_else(|| (!x.is_null()).then(|| x.to_string()))).unwrap_or_default();
    let n = |v: &Value, k: &str| v.get(k).and_then(Value::as_f64);
    let mut out = Vec::new();
    let cpu = &info["processor"];
    let model = s(cpu, "model");
    let mut d = Vec::new();
    match (n(cpu, "physicalCores"), n(cpu, "logicalCores")) {
        (Some(p), Some(l)) if p != l => d.push(format!("{p} cores, {l} threads")),
        (_, Some(l)) => d.push(format!("{l} cores")),
        _ => {}
    }
    if let Some(f) = n(cpu, "reportedFrequencyMhz").filter(|f| *f > 0.0) {
        d.push(format!("{:.1} GHz", f / 1000.0));
    }
    out.push(("Processor".into(), if model.is_empty() { "Not reported".into() } else { model }, d.join(" · ")));
    for g in info["gpuInventory"].as_array().into_iter().flatten() {
        let mut d = Vec::new();
        let drv = s(g, "driver");
        if !drv.is_empty() {
            d.push(format!("Driver {drv}"));
        }
        if let Some(m) = n(g, "memoryBytes").filter(|m| *m > 0.0) {
            d.push(format!("{} video memory", mem_size(m as u64)));
        }
        if let Some(c) = g.get("cores").and_then(|c| c.as_str().map(str::to_string).or_else(|| c.as_u64().map(|x| x.to_string()))) {
            d.push(format!("{c}-core GPU"));
        }
        out.push(("Graphics".into(), s(g, "name"), d.join(" · ")));
    }
    let mem = &info["memory"];
    let total = n(mem, "totalBytes").unwrap_or(0.0) as u64;
    let used = n(mem, "usedBytes").unwrap_or(0.0) as u64;
    let swap = n(mem, "swapTotalBytes").unwrap_or(0.0) as u64;
    let mut d = format!("{} in use", mem_size(used));
    if swap > 0 {
        d.push_str(&format!(" · {} swap", mem_size(swap)));
    }
    out.push(("Memory".into(), mem_size(total), d));
    for disp in info["displayInventory"].as_array().into_iter().flatten() {
        let (w, h) = (n(disp, "width").unwrap_or(0.0), n(disp, "height").unwrap_or(0.0));
        let mut t = if w > 0.0 { format!("{w}×{h}") } else { s(disp, "name") };
        if let Some(hz) = n(disp, "refreshHz").filter(|x| *x > 0.0) {
            t.push_str(&format!(" at {hz:.0} Hz"));
        }
        let mut d = vec![];
        let model = s(disp, "model");
        d.push(if model.is_empty() { s(disp, "name") } else { model });
        if let Some(sc) = n(disp, "scale").filter(|x| (*x - 1.0).abs() > 0.01) {
            d.push(format!("scale {sc}"));
        }
        out.push(("Display".into(), t, d.into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" · ")));
    }
    let os = &info["operatingSystem"];
    let name = [s(os, "name"), s(os, "version")].into_iter().filter(|x| !x.is_empty()).collect::<Vec<_>>().join(" ");
    out.push(("System".into(), name, format!("Kernel {} · {}", s(os, "kernel"), s(os, "architecture"))));
    out
}

fn sysinfo(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    use super::page::{self, Btn, Card};
    let p = kit.palette;
    if c.pages.info.value.is_none() {
        c.pages.info.ensure(c.store.cx.clone(), |cx| {
            (control_system::info::sysinfo(cx), control_system::health::batteries(cx), control_system::health::drives(cx), control_system::snapshots::tool(cx))
        });
    }
    // Sensors refresh every 2 s while this page is open.
    if !c.pages.sensors.loading() && c.pages.sensors.at.is_none_or(|t| t.elapsed() > std::time::Duration::from_secs(2)) {
        c.pages.sensors.start(c.store.cx.clone(), control_system::sensors::read);
    }
    let mut copy = false;
    let info = c.pages.info.value.clone();
    let sub = info
        .as_ref()
        .map(|(i, ..)| {
            let os = &i["operatingSystem"];
            let up = os["uptimeSeconds"].as_u64().map(|u| format!(" · up {}", uptime_text(u))).unwrap_or_default();
            format!("{} · {}{up}", os["hostName"].as_str().unwrap_or("This computer"), os["longVersion"].as_str().unwrap_or(""))
        })
        .unwrap_or_else(|| "Reading your hardware…".into());
    let live = c.procs.last.clone();
    let sensors = c.pages.sensors.value.clone().unwrap_or_default();
    page::scroll(ui, "sysinfo", |ui| {
        page::head(ui, kit, "System info", &sub, |ui| {
            if page::btn(ui, kit, "Copy diagnostics", Btn::Default, Some("⌃C"), true, false)
                .on_hover_text("Copies a plain-text report for a bug report or a forum post")
                .clicked()
            {
                copy = true;
            }
        });
        let Some((info, bats, drives, snap)) = &info else {
            for _ in 0..5 {
                kit.skeleton_row(ui);
            }
            return;
        };
        let cards = hw_cards(info);
        let w = ui.available_width();
        let cols = (((w + 12.0) / (250.0 + 12.0)).floor() as usize).max(1);
        let cw = (w - 12.0 * (cols as f32 - 1.0)) / cols as f32;
        for row in cards.chunks(cols) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                for (cap, title, detail) in row {
                    let (rect, r) = ui.allocate_exact_size(Vec2::new(cw, 78.0), Sense::hover());
                    ui.painter().rect(rect, 10.0, colour(p.panel), egui::Stroke::new(1.0, colour(p.line)), egui::StrokeKind::Inside);
                    widgets::text(ui, rect.left_top() + Vec2::new(14.0, 18.0), egui::Align2::LEFT_CENTER, cap, 12.0, 500, colour(p.faint));
                    let t = widgets::fit(ui, title, 13.5, cw - 28.0);
                    widgets::text(ui, rect.left_top() + Vec2::new(14.0, 39.0), egui::Align2::LEFT_CENTER, &t, 13.5, 600, colour(p.text));
                    let d = widgets::fit(ui, detail, 12.0, cw - 28.0);
                    widgets::text(ui, rect.left_top() + Vec2::new(14.0, 59.0), egui::Align2::LEFT_CENTER, &d, 12.0, 400, colour(p.muted));
                    if t != *title || d != *detail {
                        r.on_hover_text(format!("{title}\n{detail}"));
                    }
                }
            });
        }
        let half = (ui.available_width() - 12.0) / 2.0;
        // Both cards as tall as the taller one (measured last frame).
        let hid = egui::Id::new("sysinfo-card-h");
        let min_h = ui.ctx().data(|d| d.get_temp::<f32>(hid)).unwrap_or(0.0);
        let mut tallest = 0.0f32;
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 12.0;
            let r = ui.allocate_ui_with_layout(Vec2::new(half, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                page::card(ui, kit, Card::Plain, |ui| {
                    ui.set_min_height(min_h);
                    ui.horizontal(|ui| {
                        page::strong(ui, kit, "Sensors");
                        ui.label(egui::RichText::new("live while this page is open").size(12.0).color(colour(p.faint)));
                    });
                    ui.add_space(6.0);
                    let mut rows: Vec<(String, f32, String, egui::Color32)> = Vec::new();
                    if let Some(s) = &live {
                        rows.push(("CPU load".into(), s.cpu / 100.0, format!("{:.0} %", s.cpu), colour(p.accent)));
                        if let Some(g) = s.gpu {
                            rows.push(("GPU load".into(), g / 100.0, format!("{g:.0} %"), widgets::hex(0x16a34a)));
                        }
                        if s.mem_total > 0 {
                            rows.push(("Memory".into(), s.mem_used as f32 / s.mem_total as f32, fsize(s.mem_used), widgets::hex(0x7c3aed)));
                        }
                    }
                    for x in &sensors {
                        let f = x.fraction();
                        let col = match x.kind {
                            control_system::sensors::Kind::Temp if f > 0.85 => colour(kit.ink.danger),
                            control_system::sensors::Kind::Temp if f > 0.7 => colour(kit.ink.warn),
                            control_system::sensors::Kind::Temp => widgets::hex(0x0891b2),
                            control_system::sensors::Kind::Fan => widgets::hex(0x16a34a),
                            control_system::sensors::Kind::Power => widgets::hex(0xd97706),
                        };
                        rows.push((x.label.clone(), f, x.text(), col));
                    }
                    for (label, f, val, col) in &rows {
                        let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
                        widgets::text(
                            ui,
                            egui::pos2(r.left(), r.center().y),
                            egui::Align2::LEFT_CENTER,
                            &widgets::fit(ui, label, 12.5, 120.0),
                            12.5,
                            400,
                            colour(p.muted),
                        );
                        widgets::text(ui, egui::pos2(r.right(), r.center().y), egui::Align2::RIGHT_CENTER, val, 12.5, 500, colour(p.text));
                        page::bar(
                            ui,
                            kit,
                            Rect::from_min_max(egui::pos2(r.left() + 128.0, r.center().y - 4.0), egui::pos2(r.right() - 72.0, r.center().y + 4.0)),
                            *f,
                            *col,
                        );
                    }
                    if sensors.is_empty() {
                        page::note(ui, kit, "This computer doesn't report temperatures, fans or power to Control.");
                    }
                    ui.min_rect().height()
                })
            });
            tallest = tallest.max(r.inner);
            let r = ui.allocate_ui_with_layout(Vec2::new(half, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                page::card(ui, kit, Card::Plain, |ui| {
                    ui.set_min_height(min_h);
                    page::strong(ui, kit, "Health");
                    ui.add_space(6.0);
                    let kv = |ui: &mut Ui, k: &str, v: &str, tone: Option<egui::Color32>| {
                        ui.horizontal_top(|ui| {
                            ui.allocate_ui_with_layout(Vec2::new(96.0, 18.0), egui::Layout::left_to_right(egui::Align::Min), |ui| {
                                ui.set_min_width(96.0);
                                ui.label(egui::RichText::new(k).size(12.5).color(colour(p.faint)));
                            });
                            ui.add(egui::Label::new(egui::RichText::new(v).size(12.5).color(tone.unwrap_or(colour(p.text)))).wrap());
                        });
                    };
                    for b in bats {
                        let mut parts = Vec::new();
                        if let Some(h) = b.health {
                            parts.push(format!("{h:.0}% of design capacity"));
                        }
                        if let Some(cy) = b.cycles {
                            parts.push(format!("{cy} cycles"));
                        }
                        if let Some(ch) = b.charge {
                            parts.push(format!("{ch:.0}% charged"));
                        }
                        let tone = b.health.map(|h| {
                            if h < 60.0 {
                                colour(kit.ink.danger)
                            } else if h < 80.0 {
                                colour(kit.ink.warn)
                            } else {
                                colour(p.text)
                            }
                        });
                        kv(ui, &b.name, &if parts.is_empty() { "Health not reported".into() } else { parts.join(" · ") }, tone);
                    }
                    for (i, d) in drives.iter().enumerate() {
                        let mut parts = vec![d.model.clone()];
                        if let Some(sz) = d.size {
                            parts.push(fsize(sz));
                        }
                        parts.push(d.status.clone().unwrap_or_else(|| "health not reported".into()));
                        if let Some(t) = d.temp_c {
                            parts.push(format!("{t:.0} °C"));
                        }
                        if let Some(h) = d.hours {
                            parts.push(format!("{h} hours on"));
                        }
                        let bad = d.status.as_deref().is_some_and(|s| s != "Good" && !s.is_empty());
                        kv(ui, &format!("Drive {}", i + 1), &parts.join(" · "), bad.then(|| colour(kit.ink.danger)));
                    }
                    if bats.is_empty() && drives.is_empty() {
                        kv(ui, "Battery", "None found", Some(colour(p.muted)));
                        kv(ui, "Drives", "Health not reported here", Some(colour(p.muted)));
                    }
                    kv(ui, "Snapshots", snap.as_ref().map(|t| t.label()).unwrap_or("No snapshot tool found"), None);
                    ui.min_rect().height()
                })
            });
            tallest = tallest.max(r.inner);
        });
        if (tallest - min_h).abs() > 0.5 {
            ui.ctx().data_mut(|d| d.insert_temp(hid, tallest));
            ui.ctx().request_repaint();
        }
        if let Some(l) = info["limitations"].as_array().filter(|l| !l.is_empty()) {
            let t: Vec<&str> = l.iter().filter_map(Value::as_str).collect();
            ui.label(egui::RichText::new(t.join(" ")).size(12.0).color(colour(p.faint)));
        }
    });
    if copy {
        copy_diagnostics(c);
    }
}

fn copy_diagnostics(c: &mut ControlUi) {
    let text = control_system::info::diagnostics(&c.store.cx);
    if arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text)).is_ok() {
        c.toasts.push(Toast::copied());
    } else {
        c.toast("Couldn't reach the clipboard. Try again.", Tone::Warn);
    }
}

/// Lines after the level, program and text filters, oldest first.
pub fn log_rows<'a>(c: &'a ControlUi, lines: &'a [Line]) -> Vec<&'a Line> {
    let min = if c.pages.logs_all { Level::Info } else { Level::Warning };
    control_system::logs::filter(lines, &c.query, min).into_iter().filter(|l| c.pages.logs_source.as_ref().is_none_or(|s| &l.source == s)).collect()
}

fn log_text(l: &Line) -> String {
    format!(
        "{}  {}  {}{}  {}",
        widgets::date(l.at_ms),
        level_label(l.level),
        l.source,
        l.unit.as_ref().map(|u| format!(" ({u})")).unwrap_or_default(),
        l.message
    )
}

/// "14:03:22" today, "9 Oct 14:03" before.
pub fn log_time(ms: i64, now_ms: i64, offset_s: i64) -> String {
    let at = ms.div_euclid(1000) + offset_s;
    let (day, tod) = (at.div_euclid(86_400), at.rem_euclid(86_400));
    let (h, m, sec) = (tod / 3600, tod / 60 % 60, tod % 60);
    if day == (now_ms.div_euclid(1000) + offset_s).div_euclid(86_400) {
        return format!("{h:02}:{m:02}:{sec:02}");
    }
    format!("{} {h:02}:{m:02}", day_month(day))
}

/// "9 Oct" from days since 1970-01-01.
fn day_month(day: i64) -> String {
    let z = day + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let mon = if mp < 10 { mp + 3 } else { mp - 9 };
    const M: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    format!("{d} {}", M[(mon - 1) as usize])
}

/// "Today", "Yesterday" or "9 Oct" for the local day of `ms`.
pub fn day_label(ms: i64, now_ms: i64, offset_s: i64) -> String {
    let day = (ms.div_euclid(1000) + offset_s).div_euclid(86_400);
    match (now_ms.div_euclid(1000) + offset_s).div_euclid(86_400) - day {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => day_month(day),
    }
}

fn level_label(l: Level) -> &'static str {
    match l {
        Level::Critical => "Critical",
        Level::Error => "Error",
        Level::Warning => "Warning",
        Level::Info => "Info",
    }
}

fn copy_log_line(c: &mut ControlUi) {
    let Some(Ok(lines)) = &c.pages.logs.value else { return };
    let Some(l) = log_rows(c, lines).get(c.sel).map(|l| log_text(l)) else { return };
    if arboard::Clipboard::new().and_then(|mut cb| cb.set_text(l)).is_ok() {
        c.toasts.push(Toast::copied());
    }
}

fn logs(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    use super::page::{self, Btn};
    let p = kit.palette;
    if c.pages.logs.value.is_none() && !c.pages.logs.loading() {
        c.pages.load_logs(&c.store);
    }
    let what = match c.store.cx.os {
        "windows" => "Event Viewer's Application and System logs",
        "macos" => "The unified log",
        _ => "The system journal",
    };
    let mut act: Option<Box<dyn FnOnce(&mut ControlUi)>> = None;
    let full = ui.available_rect_before_wrap();
    let mut top = ui.new_child(
        egui::UiBuilder::new().max_rect(Rect::from_min_max(full.min + Vec2::new(page::PAD, 18.0), egui::pos2(full.right() - page::PAD, full.bottom()))),
    );
    let ui = &mut top;
    ui.spacing_mut().item_spacing.y = 14.0;
    let (lines, err) = match &c.pages.logs.value {
        Some(Ok(l)) => (Some(l.clone()), None),
        Some(Err(e)) => (None, Some(e.clone())),
        None => (None, None),
    };
    let total = lines.as_ref().map_or(0, Vec::len);
    let rows: Vec<Line> = lines.as_ref().map(|l| log_rows(c, l).into_iter().cloned().collect()).unwrap_or_default();
    c.pages.logs_len = rows.len();
    if c.sel >= rows.len() && !rows.is_empty() {
        c.sel = rows.len() - 1;
    }
    let errors = rows.iter().filter(|l| l.level <= Level::Error).count();
    let sub = if lines.is_none() && err.is_none() {
        format!("{what}, made readable · reading…")
    } else {
        let count = |n: usize, what: &str| format!("{n} {what}{}", if n == 1 { "" } else { "s" });
        format!("{what}, made readable · {} · {} · each app's problems also show in its details", count(rows.len(), "line"), count(errors, "error"))
    };
    page::head(ui, kit, "Logs", &sub, |ui| {
        if page::btn(ui, kit, "Copy line", Btn::Default, Some("⌃C"), !rows.is_empty(), false).clicked() {
            act = Some(Box::new(copy_log_line));
        }
    });
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 8.0;
        if page::chip(ui, kit, "This boot", !c.pages.logs_older).clicked() && c.pages.logs_older {
            act = Some(Box::new(|c: &mut ControlUi| {
                c.pages.logs_older = false;
                c.pages.load_logs(&c.store);
            }));
        }
        if page::chip(ui, kit, if c.store.cx.os == "linux" { "Earlier boots too" } else { "Last 24 hours" }, c.pages.logs_older).clicked()
            && !c.pages.logs_older
        {
            act = Some(Box::new(|c: &mut ControlUi| {
                c.pages.logs_older = true;
                c.pages.load_logs(&c.store);
            }));
        }
        ui.add_space(8.0);
        if page::chip(ui, kit, "Errors and warnings", !c.pages.logs_all).clicked() && c.pages.logs_all {
            act = Some(Box::new(|c: &mut ControlUi| {
                c.pages.logs_all = false;
                c.pages.load_logs(&c.store);
            }));
        }
        if page::chip(ui, kit, "Everything", c.pages.logs_all).clicked() && !c.pages.logs_all {
            act = Some(Box::new(|c: &mut ControlUi| {
                c.pages.logs_all = true;
                c.pages.load_logs(&c.store);
            }));
        }
        ui.add_space(8.0);
        // Program filter: the busiest ones.
        let mut counts: std::collections::BTreeMap<&str, usize> = Default::default();
        for l in lines.iter().flatten() {
            *counts.entry(l.source.as_str()).or_default() += 1;
        }
        let mut top: Vec<(&str, usize)> = counts.into_iter().collect();
        top.sort_by(|a, b| b.1.cmp(&a.1));
        let mut opts: Vec<(Option<String>, String)> = vec![(None, "All programs".into())];
        opts.extend(top.into_iter().take(40).map(|(s, n)| (Some(s.to_string()), format!("{s} · {n}"))));
        let mut v = c.pages.logs_source.clone();
        let refs: Vec<(Option<String>, &str)> = opts.iter().map(|(k, l)| (k.clone(), l.as_str())).collect();
        if kit.select(ui, "log-source", &mut v, &refs).changed() {
            act = Some(Box::new(move |c: &mut ControlUi| {
                c.pages.logs_source = v;
                c.sel = 0;
            }));
        }
        if c.pages.logs.loading() {
            ui.spinner();
        }
    });
    if let Some(e) = err {
        kit.notice(ui, &control_core::text::couldnt("read the system log", &e, "Check that you can read it, then try again."), Tone::Danger);
    } else if lines.is_none() {
        for _ in 0..6 {
            kit.skeleton_row(ui);
        }
    } else if rows.is_empty() {
        kit.empty_state(
            ui,
            "check",
            "Nothing to show",
            match (total == 0, c.pages.logs_all) {
                (true, true) => "The system log is empty, or your account can't read it.",
                (true, false) => "No errors or warnings. Everything shows the rest.",
                (false, true) => "No lines match.",
                (false, false) => "No errors or warnings match. Everything shows the rest.",
            },
            |_| (),
        );
    } else {
        let area = Rect::from_min_max(ui.cursor().min, egui::pos2(ui.max_rect().right(), full.bottom() - 16.0));
        ui.painter().rect(area, 10.0, colour(p.panel), egui::Stroke::new(1.0, colour(p.line)), egui::StrokeKind::Inside);
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(area.shrink(1.0)));
        inner.spacing_mut().item_spacing.y = 0.0;
        // Column heads.
        let (hr, _) = inner.allocate_exact_size(Vec2::new(inner.available_width(), 28.0), Sense::hover());
        inner.painter().rect_filled(hr, egui::CornerRadius { nw: 9, ne: 9, sw: 0, se: 0 }, colour(p.bg));
        inner.painter().hline(hr.x_range(), hr.bottom() - 0.5, egui::Stroke::new(1.0, colour(p.line)));
        let cols = [14.0, 112.0, 186.0, 376.0];
        for (x, t) in cols.iter().zip(["Time", "Level", "Program", "Message"]) {
            widgets::text(&inner, egui::pos2(hr.left() + x, hr.center().y), egui::Align2::LEFT_CENTER, t, 11.5, 600, colour(p.faint));
        }
        let open = c.pages.logs_open;
        let sel = c.sel;
        let follow = c.follow_sel;
        egui::ScrollArea::vertical().id_salt("logs").auto_shrink([false, false]).show_rows(&mut inner, 30.0, rows.len(), |ui, range| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let off = widgets::local_offset();
            for i in range {
                let l = &rows[i];
                let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 30.0), Sense::click());
                if i == sel {
                    ui.painter().rect_filled(rect, 0.0, colour(p.accent_soft));
                    ui.painter().rect_filled(Rect::from_min_size(rect.min + Vec2::new(0.0, 5.0), Vec2::new(2.0, 20.0)), 1.0, colour(p.accent));
                } else if r.hovered() {
                    ui.painter().rect_filled(rect, 0.0, colour(p.hover));
                }
                ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, egui::Stroke::new(1.0, colour(p.line)));
                let cy = rect.center().y;
                let t = log_time(l.at_ms, crate::now_ms(), off);
                widgets::text(ui, egui::pos2(rect.left() + cols[0], cy), egui::Align2::LEFT_CENTER, &t, 12.0, 400, colour(p.faint));
                let (tone, label) = match l.level {
                    Level::Critical | Level::Error => (Tone::Danger, if l.crash { "Crash" } else { "Error" }),
                    Level::Warning => (Tone::Warn, "Warning"),
                    Level::Info => (Tone::Neutral, "Info"),
                };
                let (fg, bg) = kit.tones(tone);
                let g = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), arcade_link::design::egui::font_weight(11.0, 600), fg));
                let pill = Rect::from_min_size(egui::pos2(rect.left() + cols[1], cy - 9.0), Vec2::new(g.size().x + 12.0, 18.0));
                ui.painter().rect_filled(pill, 5.0, bg);
                ui.painter().galley(pill.center() - g.size() / 2.0, g, fg);
                let src = l
                    .unit
                    .as_ref()
                    .filter(|u| !u.is_empty() && !u.contains(&l.source))
                    .map(|u| format!("{} · {u}", l.source))
                    .unwrap_or_else(|| l.source.clone());
                widgets::text(
                    ui,
                    egui::pos2(rect.left() + cols[2], cy),
                    egui::Align2::LEFT_CENTER,
                    &widgets::fit(ui, &src, 12.5, cols[3] - cols[2] - 12.0),
                    12.5,
                    500,
                    colour(p.text),
                );
                let msg_w = rect.right() - 14.0 - (rect.left() + cols[3]);
                let mut job = egui::text::LayoutJob::single_section(
                    l.message.replace('\n', " "),
                    egui::TextFormat::simple(egui::FontId::monospace(11.5), colour(p.muted)),
                );
                job.wrap = egui::text::TextWrapping { max_width: msg_w.max(40.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
                let g = ui.fonts_mut(|f| f.layout_job(job));
                let cut = g.elided;
                ui.painter().galley(egui::pos2(rect.left() + cols[3], cy - g.size().y / 2.0), g, colour(p.muted));
                if r.double_clicked() {
                    act = Some(Box::new(move |c: &mut ControlUi| {
                        c.sel = i;
                        c.pages.logs_open = true;
                    }));
                } else if r.clicked() {
                    act = Some(Box::new(move |c: &mut ControlUi| {
                        c.sel = i;
                        c.pages.logs_open = false;
                    }));
                }
                if i == sel && open {
                    egui::Frame::new().fill(colour(p.sunken)).inner_margin(egui::Margin { left: 14, right: 14, top: 8, bottom: 10 }).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(egui::RichText::new(widgets::date(l.at_ms)).size(11.5).color(colour(p.faint)));
                        ui.add(egui::Label::new(egui::RichText::new(&l.message).monospace().size(12.0).color(colour(p.text))).wrap().selectable(true));
                    });
                } else if cut {
                    r.on_hover_text("Enter shows the whole line");
                }
                if i == sel && follow {
                    ui.scroll_to_rect(rect, None);
                }
            }
        });
    }
    if let Some(f) = act {
        f(c);
    }
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub enum ActFilter {
    #[default]
    All,
    Failed,
    Undoable,
}

impl ActFilter {
    fn next(self) -> ActFilter {
        match self {
            ActFilter::All => ActFilter::Failed,
            ActFilter::Failed => ActFilter::Undoable,
            ActFilter::Undoable => ActFilter::All,
        }
    }
}

/// Indexes into `entries` after the text and chip filters, newest first.
pub fn activity_filter(entries: &[Entry], q: &str, f: ActFilter) -> Vec<usize> {
    let q = q.to_lowercase();
    entries
        .iter()
        .enumerate()
        .filter(|(_, e)| q.is_empty() || e.title.to_lowercase().contains(&q) || e.summary.to_lowercase().contains(&q))
        .filter(|(_, e)| match f {
            ActFilter::All => true,
            ActFilter::Failed => matches!(e.outcome, Outcome::Failed | Outcome::Partial),
            ActFilter::Undoable => e.undo.is_some() && !e.undone,
        })
        .map(|(i, _)| i)
        .collect()
}

fn activity_rows(c: &ControlUi) -> Vec<usize> {
    activity_filter(&c.pages.entries, &c.query, c.pages.act_filter)
}

fn activity_icon(kind: &str) -> &'static str {
    match kind {
        "install" => "download",
        "uninstall" => "trash",
        "update" => "updates",
        "startup" | "service" => "power",
        "cleanup" => "sparkle",
        "storage" => "folder",
        "permission" => "shield",
        "snapshot" => "archive",
        _ => "clock",
    }
}

fn duration_text(ms: i64) -> Option<String> {
    let s = ms / 1000;
    match s {
        ..=1 => None,
        2..=59 => Some(format!("took {s} s")),
        60..=3599 => Some(format!("took {} min", (s + 30) / 60)),
        _ => Some(format!("took {} h {} min", s / 3600, s / 60 % 60)),
    }
}

fn copy_activity(c: &mut ControlUi, e: &Entry) {
    let text = format!("{}\n{}\n{}\n\n{}", e.title, widgets::date(e.finished), e.summary, e.log.join("\n"));
    if arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text)).is_ok() {
        c.toasts.push(Toast::copied());
    }
}

fn activity(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    use super::page::{self, Btn, Card, Item as PItem, Lead};
    let p = kit.palette;
    if c.pages.entries.is_empty() {
        c.pages.entries = control_core::activity::Log::new(&c.store.dirs.activity()).entries();
    }
    let rows = activity_rows(c);
    c.pages.act_len = rows.len();
    if c.sel >= rows.len() && !rows.is_empty() {
        c.sel = rows.len() - 1;
    }
    let sel_e = rows.get(c.sel).map(|&i| c.pages.entries[i].clone());
    let failed = c.pages.entries.iter().filter(|e| matches!(e.outcome, Outcome::Failed | Outcome::Partial)).count();
    let undoable = c.pages.entries.iter().filter(|e| e.undo.is_some() && !e.undone).count();
    let mut act: Option<Box<dyn FnOnce(&mut ControlUi)>> = None;
    let (now, off) = (crate::now_ms(), widgets::local_offset());
    let follow = c.follow_sel;
    page::scroll(ui, "activity", |ui| {
        let n = c.pages.entries.len();
        let sub = format!("Everything Control changed, kept for 90 days · {n} {}", if n == 1 { "action" } else { "actions" });
        page::head(ui, kit, "Activity", &sub, |ui| {
            let can = sel_e.as_ref().is_some_and(|e| e.undo.is_some() && !e.undone);
            let label = if matches!(sel_e.as_ref().and_then(|e| e.undo.as_ref()), Some(Undo::Snapshot { .. })) { "Roll back" } else { "Undo" };
            if page::btn(ui, kit, label, Btn::Default, Some("⌃Z"), can, false).clicked() {
                let e = sel_e.clone().unwrap();
                act = Some(Box::new(move |c: &mut ControlUi| undo(c, &e)));
            }
            if page::btn(ui, kit, "Copy log", Btn::Default, Some("⌃C"), sel_e.is_some(), false).clicked() {
                let e = sel_e.clone().unwrap();
                act = Some(Box::new(move |c: &mut ControlUi| copy_activity(c, &e)));
            }
        });
        if c.pages.entries.is_empty() {
            kit.empty_state(
                ui,
                "clock",
                "Nothing yet",
                "Installs, removals, updates and changes show here with their full log, and most can be undone.",
                |_| (),
            );
            return;
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            for (f, label) in [
                (ActFilter::All, format!("All · {n}")),
                (ActFilter::Failed, format!("Failed · {failed}")),
                (ActFilter::Undoable, format!("Can be undone · {undoable}")),
            ] {
                if page::chip(ui, kit, &label, c.pages.act_filter == f).clicked() {
                    act = Some(Box::new(move |c: &mut ControlUi| {
                        c.pages.act_filter = f;
                        c.sel = 0;
                    }));
                }
            }
        });
        if rows.is_empty() {
            kit.empty_state(ui, "check", "Nothing here", "No actions match.", |_| ());
            return;
        }
        // One group per local day.
        let mut days: Vec<(String, Vec<(usize, usize)>)> = Vec::new();
        for (pos, &i) in rows.iter().enumerate() {
            let d = day_label(c.pages.entries[i].finished, now, off);
            match days.last_mut() {
                Some((l, v)) if *l == d => v.push((pos, i)),
                _ => days.push((d, vec![(pos, i)])),
            }
        }
        for (day, items) in &days {
            let note = format!("{} {}", items.len(), if items.len() == 1 { "action" } else { "actions" });
            page::group(ui, kit, Some((day, &note)), |ui| {
                for (k, &(pos, i)) in items.iter().enumerate() {
                    let e = &c.pages.entries[i];
                    let last = k + 1 == items.len();
                    let selected = pos == c.sel;
                    let (badge, icon_c) = match e.outcome {
                        _ if e.undone => (Some(("Undone", Tone::Neutral)), colour(p.muted)),
                        Outcome::Ok => (None, colour(p.accent)),
                        Outcome::Failed => (Some(("Failed", Tone::Danger)), colour(kit.ink.danger)),
                        Outcome::Cancelled => (Some(("Stopped", Tone::Neutral)), colour(p.muted)),
                        Outcome::Partial => (Some(("Partly done", Tone::Warn)), colour(kit.ink.warn)),
                    };
                    let mut it = PItem::new(&e.title);
                    it.lead = Lead::Icon(activity_icon(&e.kind), icon_c);
                    it.badge = badge;
                    it.sub = vec![(if e.summary.is_empty() { e.title.clone() } else { e.summary.clone() }, None)];
                    let at = log_time(e.finished, now, off);
                    it.right = Some(at.rsplit(' ').next().unwrap_or(&at)[..5].to_string());
                    it.right_sub = duration_text(e.finished - e.started).map(|d| (d, colour(p.faint)));
                    it.selected = selected;
                    it.last = last && !selected;
                    it.height = 56.0;
                    let out = page::item(ui, kit, &it, 0.0, |_| ());
                    if out.row.clicked() {
                        act = Some(Box::new(move |c: &mut ControlUi| c.sel = pos));
                    }
                    if selected {
                        if follow {
                            ui.scroll_to_rect(out.row.rect, None);
                        }
                        egui::Frame::new().inner_margin(egui::Margin { left: 60, right: 16, top: 4, bottom: 14 }).show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 8.0;
                            match &e.undo {
                                Some(u) if !e.undone => {
                                    let how = match u {
                                        Undo::Trash { paths } => format!(
                                            "Undo puts {} back from the Trash.",
                                            if paths.len() == 1 { "the file".to_string() } else { format!("{} items", paths.len()) }
                                        ),
                                        Undo::Snapshot { tool, .. } => {
                                            format!("Roll back restores the {tool} snapshot taken before this update; a restart finishes it.")
                                        }
                                        Undo::Startup { enabled, .. } => format!("Undo turns it {} again.", if *enabled { "off" } else { "on" }),
                                        Undo::Service { enabled, .. } => {
                                            format!("Undo {} it at boot again.", if *enabled { "stops starting" } else { "starts" })
                                        }
                                        Undo::Permission { .. } => "Undo resets its permissions to what the app asked for.".into(),
                                    };
                                    page::note(ui, kit, &how);
                                }
                                _ if e.undone => page::note(ui, kit, "This was undone."),
                                _ => page::note(ui, kit, "Nothing to undo; the log shows exactly what ran."),
                            }
                            if e.log.is_empty() {
                                return;
                            }
                            page::card(ui, kit, Card::Sunken, |ui| {
                                egui::ScrollArea::vertical().id_salt(("act-log", &e.id)).max_height(220.0).stick_to_bottom(true).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    let start = e.log.len().saturating_sub(400);
                                    if start > 0 {
                                        ui.label(
                                            egui::RichText::new(format!("… {start} earlier lines; Copy log has them all")).size(11.5).color(colour(p.faint)),
                                        );
                                    }
                                    let text = e.log[start..].join("\n");
                                    ui.add(egui::Label::new(egui::RichText::new(text).monospace().size(11.5).color(colour(p.text))).wrap().selectable(true));
                                });
                            });
                        });
                    }
                }
            });
        }
    });
    if let Some(f) = act {
        f(c);
    }
}

/// A section of Settings: its title, and the words a search finds it by.
type Section = (&'static str, &'static str);
const GENERAL: Section = (
    "General",
    "theme light dark system appearance colour start at login tray keep ready background autostart apps you use most first learned history clear aliases",
);
const SHORTCUTS: Section = ("Shortcuts", "apps popup processes popup keyboard hotkey keys change how the shortcuts work");
const UPDATES: Section = (
    "Updates",
    "check for updates daily timer badge snapshots before updates snapper timeshift restore point recommended source order pacman flatpak aur snap",
);
const PROTECTED: Section = ("Protected packages", "add a package hidden name typed remove uninstall safety");
const PROCESSES: Section = ("Processes and storage", "keep an hour of process history sampler graphs scan other drives inside a folder disk filesystems");
const SOUNDS: Section = ("Sounds", "sound volume frequent sounds mute audio");
const CONNECTED: Section = ("Connected apps", "connect with other arcade apps link tools box find");
const ABOUT: Section = ("About", "version updates signed your settings and activity folder path config");
const SECTIONS: [Section; 8] = [GENERAL, SHORTCUTS, UPDATES, PROTECTED, PROCESSES, SOUNDS, CONNECTED, ABOUT];

/// The words typed over Settings. A section shows when it has every one of them, whole or begun.
struct Find(Vec<String>);

impl Find {
    fn new(query: &str) -> Find {
        Find(query.split_whitespace().map(str::to_lowercase).collect())
    }

    fn section(&self, (title, words): &Section) -> bool {
        let title = title.to_lowercase();
        self.0.iter().all(|q| title.split(' ').chain(words.split(' ')).any(|w| w.starts_with(q.as_str())))
    }
}

fn settings(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let mut changed = false;
    let mut timer = None;
    let mut rebind = false;
    let mut link = false;
    let config_dir = c.store.dirs.config.display().to_string();
    let find = Find::new(&c.query);
    super::page::centred(ui, "settings", |ui| {
        kit.page_head(ui, "Settings", "Changes save as you make them");
        if !SECTIONS.iter().any(|x| find.section(x)) {
            kit.empty_state(ui, "search", "No settings match", "Try another word, or clear the search to see them all.", |_| ());
            return;
        }
        let s = &mut c.store.settings;
        if find.section(&GENERAL) {
            kit.section_head(ui, GENERAL.0);
            kit.list(ui, |ui| {
                kit.row(ui, "Theme", "Follows the system unless you choose one", |ui| {
                    let mut t: &'static str = match s.theme.as_str() {
                        "light" => "light",
                        "dark" => "dark",
                        _ => "system",
                    };
                    if kit.segmented(ui, &mut t, &[("system", "System"), ("light", "Light"), ("dark", "Dark")]).changed() {
                        s.theme = t.to_string();
                        crate::theme::apply(ui.ctx(), &s.theme);
                        changed = true;
                    }
                });
                if crate::resident::SUPPORTED {
                    let what = if cfg!(windows) { "Windows" } else { "your desktop" };
                    if kit
                        .switch_row(
                            ui,
                            &mut s.start_at_login,
                            "Start at login",
                            &format!(
                                "Control waits in the tray from when you sign in to {what}, so its shortcuts always work. Closing the window keeps it in the tray; quit from the tray menu."
                            ),
                        )
                        .changed()
                    {
                        changed = true;
                        timer = Some(());
                    }
                } else if kit
                    .switch_row(
                        ui,
                        &mut s.keep_ready,
                        "Keep ready",
                        "Control stays ready for a minute after you close it. This keeps it ready all the time (about 40 MB).",
                    )
                    .changed()
                {
                    changed = true;
                    timer = Some(());
                }
            });
            let mut forget = false;
            let mut forget_aliases = false;
            let learned = !c.store.frecency.is_empty();
            let aliased = !c.store.aliases.is_empty();
            kit.list(ui, |ui| {
                kit.row(ui, "Apps you use most come first", "In the apps popup, before you type. Kept on this computer only.", |ui| {
                    forget = kit.button_state(ui, "Clear", ButtonKind::Ghost, learned, false, true).on_hover_text("Forget which apps you use most").clicked();
                });
                kit.row(ui, "Aliases", "Short words you gave apps (in an app's details). Kept on this computer only.", |ui| {
                    forget_aliases = kit.button_state(ui, "Clear", ButtonKind::Ghost, aliased, false, true).on_hover_text("Remove every alias").clicked();
                });
            });
            if forget {
                c.store.clear_frecency();
                c.toast("Cleared. The apps popup is in A to Z order again.", Tone::Neutral);
            }
            if forget_aliases {
                c.store.clear_aliases();
                c.toast("Aliases cleared.", Tone::Neutral);
            }
        }
        let s = &mut c.store.settings;
        if find.section(&SHORTCUTS) {
            kit.section_head(ui, SHORTCUTS.0);
            kit.list(ui, |ui| {
                let os = control_core::settings::current_os();
                let d = control_core::settings::Shortcuts::defaults(os);
                let current = s.shortcuts.clone();
                // A cleared key (another app took it, SPEC 8.5) says so instead of describing a key that isn't there.
                let cleared = |key: &str| key.trim().is_empty().then(|| CLEARED.to_string());
                let apps_desc = cleared(&s.shortcuts.apps).or_else(|| crate::resident::problem("apps")).unwrap_or_else(|| "Opens Control on your apps".into());
                let spec =
                    arcade_link::design::egui::components::ShortcutSpec { title: "Apps popup", description: &apps_desc, default: &d.apps, allow_clear: false };
                if c.pages.settings.recorder.row_checked(ui, kit, &spec, &mut s.shortcuts.apps, |a| crate::hotkey::conflict("apps", a, &current)) {
                    changed = true;
                    rebind = true;
                    timer = Some(());
                }
                let procs_desc = cleared(&s.shortcuts.processes)
                    .or_else(|| crate::resident::problem("processes"))
                    .unwrap_or_else(|| "Opens Control on running processes".into());
                let spec = arcade_link::design::egui::components::ShortcutSpec {
                    title: "Processes popup",
                    description: &procs_desc,
                    default: &d.processes,
                    allow_clear: false,
                };
                if c.pages
                    .settings
                    .recorder_processes
                    .row_checked(ui, kit, &spec, &mut s.shortcuts.processes, |a| crate::hotkey::conflict("processes", a, &current))
                {
                    changed = true;
                    rebind = true;
                    timer = Some(());
                }
                for taken in [c.pages.settings.recorder.take_overwritten(), c.pages.settings.recorder_processes.take_overwritten()].into_iter().flatten() {
                    release_from_peer(taken);
                }
                kit.row(ui, "How the shortcuts work", &crate::hotkey::describe(&s.shortcuts), |_| ());
            });
        }
        if find.section(&UPDATES) {
            kit.section_head(ui, UPDATES.0);
            kit.list(ui, |ui| {
                if kit
                    .switch_row(
                        ui,
                        &mut s.update_check,
                        "Check for updates daily",
                        "A system timer runs one check a day and exits. Updates show as a badge; no notifications.",
                    )
                    .changed()
                {
                    changed = true;
                    timer = Some(());
                }
                kit.row(ui, "Snapshots before updates", "Uses snapper, Timeshift, System Restore or Time Machine when present", |ui| {
                    let mut v = s.snapshots;
                    if kit
                        .select(
                            ui,
                            "snap-policy",
                            &mut v,
                            &[
                                (SnapshotPolicy::CoreOnly, "Kernel and core updates"),
                                (SnapshotPolicy::Always, "Every update"),
                                (SnapshotPolicy::Never, "Never"),
                            ],
                        )
                        .changed()
                    {
                        s.snapshots = v;
                        changed = true;
                    }
                });
                kit.row(ui, "Recommended source order", "When an app is in more than one place, installs suggest the first one", |_| ());
                let order = s.source_order.clone();
                let n = order.len();
                for (i, src) in order.iter().enumerate() {
                    // Compact rows, lined up with the kit's rows: the divider spans the
                    // list edge to edge and the number sits where row titles start.
                    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
                    let pal = kit.palette;
                    ui.painter().hline(r.x_range().expand(14.0), r.top() + 0.5, egui::Stroke::new(1.0, colour(pal.line)));
                    widgets::text(ui, egui::pos2(r.left(), r.center().y), egui::Align2::LEFT_CENTER, &format!("{}", i + 1), 12.0, 500, colour(pal.faint));
                    widgets::text(ui, egui::pos2(r.left() + 22.0, r.center().y), egui::Align2::LEFT_CENTER, src.label(), 13.0, 500, colour(pal.text));
                    let mut cell =
                        ui.new_child(egui::UiBuilder::new().max_rect(r.shrink2(Vec2::new(0.0, 2.0))).layout(egui::Layout::right_to_left(egui::Align::Center)));
                    cell.spacing_mut().item_spacing.x = 4.0;
                    let ui = &mut cell;
                    {
                        if super::page::btn(ui, kit, "↓", super::page::Btn::Ghost, None, i + 1 < n, true).on_hover_text("Move down").clicked() {
                            s.source_order.swap(i, i + 1);
                            changed = true;
                        }
                        if super::page::btn(ui, kit, "↑", super::page::Btn::Ghost, None, i > 0, true).on_hover_text("Move up").clicked() {
                            s.source_order.swap(i, i - 1);
                            changed = true;
                        }
                    }
                }
            });
        }
        if find.section(&PROTECTED) {
            kit.section_head(ui, PROTECTED.0);
            kit.list(ui, |ui| {
                kit.row(ui, "Add a package", "Protected packages are hidden and need their name typed to remove", |ui| {
                    let r = kit.text_input(ui, &mut c.pages.settings.protect, "Package name", None);
                    if r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) && !c.pages.settings.protect.trim().is_empty() {
                        s.protected_add.push(c.pages.settings.protect.trim().to_string());
                        c.pages.settings.protect.clear();
                        changed = true;
                    }
                });
                let adds = s.protected_add.clone();
                for a in adds {
                    kit.row(ui, &a, "Added by you", |ui| {
                        if kit.button_state(ui, "Remove", ButtonKind::Ghost, true, false, true).clicked() {
                            s.protected_add.retain(|x| x != &a);
                            changed = true;
                        }
                    });
                }
            });
        }
        if find.section(&PROCESSES) {
            kit.section_head(ui, PROCESSES.0);
            kit.list(ui, |ui| {
                if kit
                    .switch_row(
                        ui,
                        &mut s.history,
                        "Keep an hour of process history",
                        "A small sampler (about 5 MB) records the last hour, so graphs start full",
                    )
                    .changed()
                {
                    changed = true;
                    timer = Some(());
                }
                if kit.switch_row(ui, &mut s.cross_filesystems, "Scan other drives inside a folder", "Storage stays on one drive unless this is on").changed() {
                    changed = true;
                }
            });
        }
        if find.section(&SOUNDS) {
            kit.section_head(ui, SOUNDS.0);
            kit.list(ui, |ui| {
                const SAME: &str = "Same as all Arcade apps";
                kit.row(ui, "Sounds", "Turn them on or off for all Arcade apps in Arcade Tools", |ui| {
                    let mut v = s.sound.enabled;
                    if kit.select(ui, "sound-enabled", &mut v, &[(None, SAME), (Some(true), "On"), (Some(false), "Off")]).changed() {
                        s.sound.enabled = v;
                        changed = true;
                    }
                });
                kit.row(ui, "Volume", "Your system volume still applies", |ui| {
                    let mut v = s.sound.volume;
                    if kit
                        .select(ui, "sound-volume", &mut v, &[(None, SAME), (Some(25), "25%"), (Some(50), "50%"), (Some(75), "75%"), (Some(100), "100%")])
                        .changed()
                    {
                        s.sound.volume = v;
                        changed = true;
                    }
                });
                kit.row(ui, "Frequent sounds", "The startup switch sound", |ui| {
                    let mut v = s.sound.frequent;
                    if kit.select(ui, "sound-frequent", &mut v, &[(None, SAME), (Some(true), "On"), (Some(false), "Off")]).changed() {
                        s.sound.frequent = v;
                        changed = true;
                    }
                });
            });
        }
        if find.section(&CONNECTED) {
            kit.section_head(ui, CONNECTED.0);
            kit.list(ui, |ui| {
                if kit
                    .switch_row(ui, &mut s.link_enabled, "Connect with other Arcade apps", "Tools, Box and Find can open Control and read update counts")
                    .changed()
                {
                    changed = true;
                    link = true;
                }
            });
        }
        if find.section(&ABOUT) {
            kit.section_head(ui, ABOUT.0);
            kit.list(ui, |ui| {
                kit.row(ui, &format!("Arcade Control {}", crate::VERSION), "Updates are signed, and checked before they install", |_| ());
                kit.row(ui, "Your settings and activity", &config_dir, |ui| {
                    if kit.button_state(ui, "Copy path", ButtonKind::Ghost, true, false, true).clicked() {
                        ui.ctx().copy_text(config_dir.clone());
                    }
                });
            });
        }
    });
    if changed {
        if let Err(e) = c.store.save_settings() {
            c.toast(&format!("Couldn't save your settings: {e}"), Tone::Danger);
        }
        c.sounds.set(&c.store.settings.sound);
    }
    if link {
        crate::host::settings_changed();
    }
    if rebind {
        crate::resident::set_shortcuts(&c.store.settings.shortcuts);
        // The manifest lists the keys: Tools shows them and other apps check new shortcuts against them.
        let _ = std::thread::Builder::new().name("control-manifest".into()).spawn(|| {
            let _ = crate::link::write_document();
        });
    }
    if timer.is_some() {
        let s = c.store.settings.clone();
        let _ = std::thread::Builder::new().name("control-setup".into()).spawn(move || {
            let _ = crate::timer::install(&crate::timer::Paths::system(), &s);
        });
    }
}

/// "Take it from <App>": the peer gives up its binding (off the UI thread). A peer that isn't running finds the chord
/// held at its next start and says so in its own Settings.
fn release_from_peer(taken: arcade_link::hotkeys::Conflict) {
    if let arcade_link::hotkeys::ConflictKind::Arcade { app_id, shortcut_id, .. } = taken.kind {
        let _ = std::thread::Builder::new().name("control-release".into()).spawn(move || {
            let me = arcade_link::PeerInfo { id: crate::ID.into(), version: crate::VERSION.into() };
            if arcade_link::hotkeys::release_from_peer(&arcade_link::Locations::discover(), &me, &app_id, &shortcut_id) {
                // The save already tried to register the chord while the peer still held it: register it again now.
                crate::resident::set_shortcuts(&crate::settings().shortcuts);
            }
        });
    }
}

/// A shortcut row's description when its key is empty.
const CLEARED: &str = "No shortcut. Another app took it or it was cleared: record one to use it from anywhere.";

#[cfg(test)]
mod log_time_tests {
    use super::{log_time, Find, SECTIONS};

    #[test]
    fn settings_search_finds_a_section_by_its_title_or_a_setting_in_it() {
        let shown = |q: &str| SECTIONS.iter().filter(|x| Find::new(q).section(x)).map(|x| x.0).collect::<Vec<_>>();
        assert_eq!(shown("  ").len(), SECTIONS.len());
        assert_eq!(shown("theme"), ["General"]);
        assert_eq!(shown("Snap"), ["Updates"]);
        assert_eq!(shown("volume"), ["Sounds"]);
        assert_eq!(shown("process hist"), ["Processes and storage"], "every word counts");
        assert!(shown("zebra").is_empty());
    }

    #[test]
    fn today_shows_seconds_earlier_shows_day() {
        // 2025-10-09 14:03:22 UTC.
        let at = 1_760_018_602_000;
        assert_eq!(log_time(at, at + 60_000, 0), "14:03:22");
        assert_eq!(log_time(at, at + 86_400_000, 0), "9 Oct 14:03");
        // UTC+2 moves the clock, and midnight crossings move the day.
        assert_eq!(log_time(at, at, 7200), "16:03:22");
        assert_eq!(log_time(1_735_689_599_000, 1_760_018_602_000, 0), "31 Dec 23:59");
    }

    #[test]
    fn day_labels() {
        let at = 1_760_018_602_000;
        assert_eq!(super::day_label(at, at, 0), "Today");
        assert_eq!(super::day_label(at, at + 86_400_000, 0), "Yesterday");
        assert_eq!(super::day_label(at, at + 3 * 86_400_000, 0), "9 Oct");
    }

    #[test]
    fn activity_filters() {
        use super::{activity_filter, ActFilter};
        use control_core::activity::{Entry, Outcome, Undo};
        let mut a = Entry::new("a", "Uninstall Slack", "uninstall", 0);
        a.undo = Some(Undo::Trash { paths: vec![] });
        let mut b = Entry::new("b", "Install obs-studio-git", "install", 0);
        b.outcome = Outcome::Failed;
        let mut d = Entry::new("d", "Uninstall Zoom", "uninstall", 0);
        d.undo = Some(Undo::Trash { paths: vec![] });
        d.undone = true;
        let all = [a, b, d];
        assert_eq!(activity_filter(&all, "", ActFilter::All), vec![0, 1, 2]);
        assert_eq!(activity_filter(&all, "", ActFilter::Failed), vec![1]);
        assert_eq!(activity_filter(&all, "", ActFilter::Undoable), vec![0]);
        assert_eq!(activity_filter(&all, "zoom", ActFilter::All), vec![2]);
    }
}
