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

use super::widgets::{self, Row};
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
    pub cleanup: Loader<Vec<Finding>>,
    pub info: Loader<Info>,
    pub storage: StorageView,
    pub entries: Vec<Entry>,
    pub settings: SettingsView,
    pub snap_tool: Loader<Option<control_system::snapshots::Tool>>,
    pub discover: super::discover::DiscoverView,
    pub svc_filter: SvcFilter,
    /// Rows on the Startup page after filtering (set each frame).
    pub startup_len: usize,
}

#[derive(Default)]
pub struct SettingsView {
    pub recorder: arcade_link::design::egui::components::ShortcutRecorder,
    pub protect: String,
}

#[derive(Default)]
pub struct StorageView {
    pub drives: Vec<control_storage::Drive>,
    pub root: Option<PathBuf>,
    pub scan: Option<Scan>,
    pub rel: Vec<String>,
    progress: Arc<Progress>,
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
        let all = self.logs_all;
        self.logs = Loader::default();
        self.logs.start(store.cx.clone(), move |cx| control_system::logs::read(cx, &Query { all_levels: all, older: false, limit: 3000 }));
    }

    pub fn pump(&mut self, store: &mut Store) {
        self.startup.poll();
        self.problems.poll();
        self.logs.poll();
        self.cleanup.poll();
        self.info.poll();
        self.snap_tool.poll();
        self.discover.catalog.poll();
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
            Page::Storage => self.storage.here().map(|n| n.children.len()).unwrap_or(0),
            Page::Cleanup => self.cleanup.value.as_ref().map(Vec::len).unwrap_or(0),
            Page::Logs => self.logs.value.as_ref().and_then(|r| r.as_ref().ok()).map(Vec::len).unwrap_or(0),
            Page::Activity => self.entries.len(),
            _ => 0,
        }
    }

    /// Page-level steps of the Escape ladder; true when one was taken.
    pub fn escape(&mut self, p: Page) -> bool {
        if p == Page::Storage && !self.storage.rel.is_empty() {
            self.storage.rel.pop();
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
        Page::Storage => vec![("↵", "Open"), ("⌫", "Up"), ("⌦", "Trash")],
        Page::Cleanup => vec![("↵", "Review")],
        Page::Logs => vec![("^A", "All levels"), ("^C", "Copy")],
        Page::Activity => vec![("^Z", "Undo")],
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
            if take(ctx, false, false, Key::Enter) {
                if let Some(f) = c.pages.cleanup.value.as_ref().and_then(|v| v.get(sel)) {
                    let plan = f.plan.clone();
                    c.review_plan(Ok(plan));
                }
            }
        }
        Page::Logs => {
            if take(ctx, true, false, Key::A) {
                c.pages.logs_all = !c.pages.logs_all;
                c.pages.load_logs(&c.store);
            }
        }
        Page::Activity => {
            if take(ctx, true, false, Key::Z) {
                if let Some(e) = c.pages.entries.get(sel).cloned() {
                    undo(c, &e);
                }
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

fn title(ui: &mut Ui, kit: &Kit, t: &str, sub: &str) {
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(t).font(arcade_link::design::egui::font(arcade_link::design::text::TITLE_SM)).color(colour(kit.palette.text)));
        ui.label(egui::RichText::new(sub).size(12.5).color(colour(kit.palette.muted)));
    });
    ui.add_space(8.0);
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
                        let r = page::switch(ui, kit, it.enabled, true).on_hover_text(if it.enabled { "On: starts when you log in" } else { "Off" });
                        if r.clicked() {
                            let it = it.clone();
                            act = Some(Box::new(move |c: &mut ControlUi| toggle_item(c, &it)));
                        }
                    }
                });
                if out.row.clicked() && act.is_none() {
                    act = Some(Box::new(move |c: &mut ControlUi| c.sel = i));
                }
                if i == sel {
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
                    page::note(ui, kit, "No services match.");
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
                            let r = page::switch(&mut b, kit, on, !s.locked).on_hover_text(if on { "Starts at boot" } else { "Doesn't start at boot" });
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
                if i == sel {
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

fn storage(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let p = kit.palette;
    if c.pages.storage.drives.is_empty() {
        c.pages.storage.drives = control_storage::drives();
    }
    let mut open = None;
    ui.horizontal_wrapped(|ui| {
        for d in &c.pages.storage.drives {
            let used = d.total.saturating_sub(d.available);
            egui::Frame::new().fill(colour(p.sunken)).corner_radius(10.0).inner_margin(10.0).show(ui, |ui| {
                ui.set_width(200.0);
                let r = ui.add(egui::Label::new(egui::RichText::new(&d.name).strong()).sense(Sense::click()));
                if r.clicked() {
                    open = Some(d.mount.clone());
                }
                ui.label(egui::RichText::new(format!("{} free of {}", fsize(d.available), fsize(d.total))).size(12.0).color(colour(p.muted)));
                let (b, _) = ui.allocate_exact_size(Vec2::new(200.0, 6.0), Sense::hover());
                ui.painter().rect_filled(b, 3.0, colour(p.line));
                let f = if d.total > 0 { used as f32 / d.total as f32 } else { 0.0 };
                ui.painter().rect_filled(
                    Rect::from_min_size(b.min, Vec2::new(b.width() * f, 6.0)),
                    3.0,
                    colour(if f > 0.9 { kit.ink.danger } else { p.accent }),
                );
            });
        }
    });
    if let Some(m) = open {
        c.pages.storage.open(&c.store, m);
        c.sel = 0;
    }
    ui.add_space(8.0);
    let st = &c.pages.storage;
    let mut crumbs = vec![st.root.as_ref().map(|r| r.display().to_string()).unwrap_or_default()];
    crumbs.extend(st.rel.iter().cloned());
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(crumbs.join(" › ")).monospace().size(12.0));
        if st.scanning() {
            ui.spinner();
            ui.label(
                egui::RichText::new(format!("{} files · {}", st.progress.files.load(Ordering::Relaxed), fsize(st.progress.bytes.load(Ordering::Relaxed))))
                    .size(12.0)
                    .color(colour(p.muted)),
            );
        } else if let Some(s) = &st.scan {
            ui.label(egui::RichText::new(format!("Scanned {}", widgets::when(s.at_ms))).size(12.0).color(colour(p.muted)));
        }
    });
    let mut rescan = false;
    ui.horizontal(|ui| {
        if kit.button_state(ui, "Scan again", ButtonKind::Ghost, !st.scanning(), false, true).clicked() {
            rescan = true;
        }
    });
    if rescan {
        c.pages.storage.rescan(c.store.settings.cross_filesystems);
    }
    let st = &c.pages.storage;
    let Some(here) = st.here() else {
        if !st.scanning() {
            kit.empty_state(ui, "folder", "Pick a drive", "Choose a drive above to see what uses its space.", |_| ());
        }
        return;
    };
    // Treemap strip: the largest children as proportional blocks.
    let kids = st.children(&c.query);
    let total = here.size.max(1);
    let (strip, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 34.0), Sense::hover());
    let mut x = strip.left();
    for (i, k) in kids.iter().take(12).enumerate() {
        let w = strip.width() * (k.size as f32 / total as f32);
        if w < 2.0 {
            break;
        }
        let r = Rect::from_min_size(egui::pos2(x, strip.top()), Vec2::new(w - 1.0, strip.height()));
        let col = widgets::tile_colour(&k.name).gamma_multiply(if i == c.sel { 1.0 } else { 0.7 });
        ui.painter().rect_filled(r, 4.0, col);
        if w > 60.0 {
            widgets::text(
                ui,
                r.left_center() + Vec2::new(6.0, 0.0),
                egui::Align2::LEFT_CENTER,
                &widgets::fit(ui, &k.name, 11.5, w - 12.0),
                11.5,
                500,
                egui::Color32::WHITE,
            );
        }
        x += w;
    }
    ui.add_space(6.0);
    let n = kids.len();
    let mut clicked = None;
    let mut into = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 40.0, n, |ui, range| {
        for i in range {
            let k = kids[i];
            let frac = k.size as f32 / total as f32;
            let sub = match (&k.note, k.dir) {
                (Some(n), _) => n.clone(),
                (None, true) => format!("{} files", k.files),
                (None, false) => format!("{} apparent", fsize(k.apparent)),
            };
            let r = widgets::row(
                ui,
                kit,
                &Row {
                    title: &format!("{}{}", k.name, if k.dir { "/" } else { "" }),
                    subtitle: &sub,
                    badge: None,
                    chip: None,
                    right: format!("{} · {:.0}%", fsize(k.size), frac * 100.0),
                    right_prefix: None,
                    running: false,
                    selected: i == c.sel,
                    marked: false,
                    progress: Some(frac),
                },
                40.0,
            );
            if r.clicked() {
                clicked = Some(i);
            }
            if r.double_clicked() && k.dir {
                into = Some(k.name.clone());
            }
        }
    });
    if let Some(i) = clicked {
        c.sel = i;
    }
    if let Some(n) = into {
        c.pages.storage.rel.push(n);
        c.sel = 0;
    }
}

fn cleanup(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let p = kit.palette;
    if c.pages.cleanup.value.is_none() {
        c.pages.cleanup.ensure(c.store.cx.clone(), cleanup_load(&c.store));
    }
    let total: u64 = c.pages.cleanup.value.as_ref().map(|v| v.iter().filter_map(|f| f.size).sum()).unwrap_or(0);
    title(
        ui,
        kit,
        "Cleanup",
        &if c.pages.cleanup.loading() { "Looking…".to_string() } else { format!("{} can be freed. Nothing goes without a review.", fsize(total)) },
    );
    let mut again = false;
    if kit.button_state(ui, "Look again", ButtonKind::Ghost, !c.pages.cleanup.loading(), false, true).clicked() {
        again = true;
    }
    if again {
        c.pages.cleanup.value = None;
        c.pages.cleanup.start(c.store.cx.clone(), cleanup_load(&c.store));
        return;
    }
    let Some(found) = c.pages.cleanup.value.as_ref() else {
        for _ in 0..4 {
            kit.skeleton_row(ui);
        }
        return;
    };
    if found.is_empty() {
        kit.empty_state(ui, "check", "Nothing to clean", "Caches and leftovers are already small.", |_| ());
        return;
    }
    let mut review = None;
    let mut pick = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for (i, f) in found.iter().enumerate() {
            let r = widgets::row(
                ui,
                kit,
                &Row {
                    title: &f.title,
                    subtitle: &f.how,
                    badge: None,
                    chip: None,
                    right: f.size.map(fsize).unwrap_or_else(|| "—".into()),
                    right_prefix: None,
                    running: false,
                    selected: i == c.sel,
                    marked: false,
                    progress: None,
                },
                52.0,
            );
            if r.clicked() {
                pick = Some(i);
            }
            if r.double_clicked() {
                review = Some(f.plan.clone());
            }
            if i == c.sel && !f.items.is_empty() {
                for (n, s) in f.items.iter().take(8) {
                    ui.horizontal(|ui| {
                        ui.add_space(54.0);
                        ui.label(egui::RichText::new(n).monospace().size(11.5).color(colour(p.muted)));
                        if let Some(s) = s {
                            ui.label(egui::RichText::new(fsize(*s)).size(11.5).color(colour(p.faint)));
                        }
                    });
                }
                if f.items.len() > 8 {
                    ui.horizontal(|ui| {
                        ui.add_space(54.0);
                        ui.label(egui::RichText::new(format!("and {} more (all shown in the review)", f.items.len() - 8)).size(11.5).color(colour(p.faint)));
                    });
                }
            }
        }
    });
    if let Some(i) = pick {
        c.sel = i;
    }
    if let Some(p) = review {
        c.review_plan(Ok(p));
    }
}

fn sysinfo(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let p = kit.palette;
    if c.pages.info.value.is_none() {
        c.pages.info.ensure(c.store.cx.clone(), |cx| {
            (control_system::info::sysinfo(cx), control_system::health::batteries(cx), control_system::health::drives(cx), control_system::snapshots::tool(cx))
        });
    }
    let mut copy = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("System info").font(arcade_link::design::egui::font(arcade_link::design::text::TITLE_SM)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if kit.button_state(ui, "Copy diagnostics", ButtonKind::Default, true, false, false).clicked() {
                copy = true;
            }
        });
    });
    if copy {
        let text = control_system::info::diagnostics(&c.store.cx);
        if arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text)).is_ok() {
            c.toasts.push(Toast::copied());
        }
    }
    let Some((info, bats, drives, snap)) = &c.pages.info.value else {
        for _ in 0..5 {
            kit.skeleton_row(ui);
        }
        return;
    };
    let s = |v: &Value, k: &str| v.get(k).map(|x| x.as_str().map(str::to_string).unwrap_or_else(|| x.to_string())).unwrap_or_default();
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        let os = &info["operatingSystem"];
        kit.section_head(ui, "Computer");
        widgets::field(ui, kit, "System", &format!("{} {}", s(os, "name"), s(os, "version")), false);
        widgets::field(ui, kit, "Kernel", &s(os, "kernel"), false);
        widgets::field(
            ui,
            kit,
            "Uptime",
            &arcade_link::design::format::format_duration(info["uptimeSeconds"].as_f64().unwrap_or(0.0), arcade_link::design::format::DurationStyle::Job),
            false,
        );
        let cpu = &info["processor"];
        widgets::field(ui, kit, "Processor", &format!("{} · {} cores", s(cpu, "brand"), s(cpu, "logicalCores")), false);
        let mem = &info["memory"];
        widgets::field(
            ui,
            kit,
            "Memory",
            &format!("{} of {} used", fsize(mem["usedBytes"].as_u64().unwrap_or(0)), fsize(mem["totalBytes"].as_u64().unwrap_or(0))),
            false,
        );
        if let Some(t) = c.procs.last.as_ref().and_then(|s| s.temp) {
            widgets::field(ui, kit, "CPU temperature", &format!("{t:.0} °C"), false);
        } else {
            widgets::field(ui, kit, "CPU temperature", "Not available on this computer", false);
        }
        if let Some(gpus) = info["gpuInventory"].as_array() {
            for g in gpus {
                widgets::field(ui, kit, "Graphics", &s(g, "name"), false);
            }
        }
        if let Some(ds) = info["displayInventory"].as_array() {
            for d in ds {
                widgets::field(ui, kit, "Display", &format!("{} {}", s(d, "name"), s(d, "resolution")), false);
            }
        }
        kit.section_head(ui, "Health");
        for b in bats {
            let h = b.health.map(|h| format!("{h:.0}% of design capacity")).unwrap_or_else(|| "Capacity unknown".into());
            let cy = b.cycles.map(|c| format!(" · {c} cycles")).unwrap_or_default();
            widgets::field(ui, kit, &b.name, &format!("{h}{cy}"), false);
        }
        for d in drives {
            let st = d.status.clone().unwrap_or_else(|| "Health not reported".into());
            let extra = d.temp_c.map(|t| format!(" · {t:.0} °C")).unwrap_or_default();
            widgets::field(ui, kit, &d.model, &format!("{st}{extra}"), false);
        }
        if bats.is_empty() && drives.is_empty() {
            ui.label(egui::RichText::new("No battery or drive health reported.").size(12.5).color(colour(p.muted)));
        }
        widgets::field(ui, kit, "Snapshots", snap.as_ref().map(|t| t.label()).unwrap_or("No snapshot tool found"), false);
        if let Some(l) = info["limitations"].as_array() {
            if !l.is_empty() {
                kit.section_head(ui, "Not available");
                for x in l {
                    ui.label(egui::RichText::new(x.as_str().unwrap_or_default()).size(12.0).color(colour(p.muted)));
                }
            }
        }
    });
}

fn logs(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let p = kit.palette;
    if c.pages.logs.value.is_none() && !c.pages.logs.loading() {
        c.pages.load_logs(&c.store);
    }
    let mut all = c.pages.logs_all;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Logs").font(arcade_link::design::egui::font(arcade_link::design::text::TITLE_SM)));
        ui.label(egui::RichText::new("This boot").size(12.5).color(colour(p.muted)));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            kit.switch(ui, &mut all, "All levels");
        });
    });
    if all != c.pages.logs_all {
        c.pages.logs_all = all;
        c.pages.load_logs(&c.store);
    }
    let lines = match &c.pages.logs.value {
        None => {
            for _ in 0..6 {
                kit.skeleton_row(ui);
            }
            return;
        }
        Some(Err(e)) => {
            kit.notice(ui, &control_core::text::couldnt("read the system log", e, "Check that you can read it, then try again."), Tone::Danger);
            return;
        }
        Some(Ok(l)) => l,
    };
    let min = if c.pages.logs_all { Level::Info } else { Level::Warning };
    let shown = control_system::logs::filter(lines, &c.query, min);
    let n = shown.len();
    let mut pick = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(c.query.is_empty()).show_rows(ui, 22.0, n, |ui, range| {
        for i in range {
            let l = shown[i];
            let col = match l.level {
                Level::Critical | Level::Error => kit.ink.danger,
                Level::Warning => kit.ink.warn,
                Level::Info => p.muted,
            };
            let when = widgets::when(l.at_ms);
            let t = format!("{when:>10}  {:<18} {}", widgets::clip(&l.source, 18), l.message);
            let r = ui.add(
                egui::Label::new(egui::RichText::new(t).monospace().size(11.5).color(colour(if i == c.sel { p.text } else { col })))
                    .truncate()
                    .sense(Sense::click()),
            );
            if r.clicked() {
                pick = Some(i);
            }
        }
    });
    if let Some(i) = pick {
        c.sel = i;
    }
}

fn activity(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let p = kit.palette;
    if c.pages.entries.is_empty() {
        c.pages.entries = control_core::activity::Log::new(&c.store.dirs.activity()).entries();
    }
    title(ui, kit, "Activity", "Everything Control did in the last 90 days");
    if c.pages.entries.is_empty() {
        kit.empty_state(ui, "clock", "Nothing yet", "Installs, removals, updates and changes show here with their full log.", |_| ());
        return;
    }
    let q = c.query.to_lowercase();
    let mut undo_e = None;
    let mut pick = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        for (i, e) in c.pages.entries.iter().enumerate() {
            if !q.is_empty() && !e.title.to_lowercase().contains(&q) {
                continue;
            }
            let (badge, tone) = match e.outcome {
                Outcome::Ok => ("Done", Tone::Ok),
                Outcome::Failed => ("Failed", Tone::Danger),
                Outcome::Cancelled => ("Stopped", Tone::Neutral),
                Outcome::Partial => ("Partly done", Tone::Warn),
            };
            let r = widgets::row(
                ui,
                kit,
                &Row {
                    title: &e.title,
                    subtitle: &e.summary,
                    badge: Some((badge, tone)),
                    chip: None,
                    right: widgets::when(e.finished),
                    right_prefix: None,
                    running: false,
                    selected: i == c.sel,
                    marked: false,
                    progress: None,
                },
                52.0,
            );
            if r.clicked() {
                pick = Some(i);
            }
            if i == c.sel {
                ui.horizontal(|ui| {
                    ui.add_space(54.0);
                    if e.undo.is_some() && !e.undone {
                        let label = if matches!(e.undo, Some(Undo::Snapshot { .. })) { "Roll back" } else { "Undo" };
                        if kit.button_state(ui, label, ButtonKind::Default, true, false, true).clicked() {
                            undo_e = Some(e.clone());
                        }
                    }
                    if e.undone {
                        ui.label(egui::RichText::new("Undone").size(12.0).color(colour(p.muted)));
                    }
                });
                kit.disclosure(ui, ("log", &e.id), "Log", |ui| {
                    for l in e.log.iter().take(400) {
                        ui.label(egui::RichText::new(l).monospace().size(11.0));
                    }
                });
            }
        }
    });
    if let Some(i) = pick {
        c.sel = i;
    }
    if let Some(e) = undo_e {
        undo(c, &e);
    }
}

fn settings(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let p = kit.palette;
    let mut changed = false;
    let mut timer = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
        ui.set_max_width(arcade_link::design::size::SETTINGS_WIDTH);
        let s = &mut c.store.settings;
        kit.section_head(ui, "Appearance");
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
        });
        kit.section_head(ui, "Shortcuts");
        kit.list(ui, |ui| {
            let os = control_core::settings::current_os();
            let d = control_core::settings::Shortcuts::defaults(os);
            let conflict = |a: &str| crate::hotkey::conflict(a);
            let spec = arcade_link::design::egui::components::ShortcutSpec {
                title: "Apps popup",
                description: "Opens Control on your apps",
                default: &d.apps,
                allow_clear: false,
            };
            if c.pages.settings.recorder.row(ui, kit, &spec, &mut s.shortcuts.apps, conflict) {
                changed = true;
                timer = Some(());
            }
            let spec = arcade_link::design::egui::components::ShortcutSpec {
                title: "Processes popup",
                description: "Opens Control on running processes",
                default: &d.processes,
                allow_clear: false,
            };
            if c.pages.settings.recorder.row(ui, kit, &spec, &mut s.shortcuts.processes, conflict) {
                changed = true;
                timer = Some(());
            }
            kit.row(ui, "How the shortcuts work", &crate::hotkey::describe(&s.shortcuts), |_| ());
        });
        kit.section_head(ui, "Software");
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
                        &[(SnapshotPolicy::CoreOnly, "Kernel and core updates"), (SnapshotPolicy::Always, "Every update"), (SnapshotPolicy::Never, "Never")],
                    )
                    .changed()
                {
                    s.snapshots = v;
                    changed = true;
                }
            });
            kit.row(ui, "Recommended source order", "Installs offer sources in this order", |ui| {
                ui.label(
                    egui::RichText::new(s.source_order.iter().take(4).map(|x| x.label()).collect::<Vec<_>>().join(" → ")).size(12.0).color(colour(p.muted)),
                );
            });
            let order = s.source_order.clone();
            for (i, src) in order.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.add_space(12.0);
                    ui.label(egui::RichText::new(format!("{}. {}", i + 1, src.label())).size(12.5));
                    if i > 0 && kit.icon_button(ui, "chevronLeft", "Move up").clicked() {
                        s.source_order.swap(i, i - 1);
                        changed = true;
                    }
                });
            }
        });
        kit.section_head(ui, "Protected packages");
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
        kit.section_head(ui, "Processes and storage");
        kit.list(ui, |ui| {
            if kit
                .switch_row(ui, &mut s.history, "Keep an hour of process history", "A small sampler (about 5 MB) records the last hour, so graphs start full")
                .changed()
            {
                changed = true;
                timer = Some(());
            }
            if kit.switch_row(ui, &mut s.cross_filesystems, "Scan other drives inside a folder", "Storage stays on one drive unless this is on").changed() {
                changed = true;
            }
        });
        kit.section_head(ui, "Advanced");
        kit.list(ui, |ui| {
            if kit
                .switch_row(ui, &mut s.keep_ready, "Keep ready", "Stays in memory after closing so it opens faster. Off by default (uses about 40 MB).")
                .changed()
            {
                changed = true;
                timer = Some(());
            }
            if kit
                .switch_row(ui, &mut s.link_enabled, "Connect with other Arcade apps", "Tools, Box and Find can open Control and read update counts")
                .changed()
            {
                changed = true;
            }
        });
    });
    if changed {
        c.store.save_settings();
    }
    if timer.is_some() {
        let s = c.store.settings.clone();
        let _ = std::thread::Builder::new().name("control-setup".into()).spawn(move || {
            let _ = crate::timer::install(&crate::timer::Paths::system(), &s);
        });
    }
}
