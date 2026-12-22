//! The app's data: the merged apps index (opened from the per-source cache,
//! refreshed in the background), updates, and plans built off the UI thread.

use std::collections::BTreeMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use control_core::cache::{Index, UpdatesFile};
use control_core::files::{self, Dirs};
use control_core::merge::merge;
use control_core::model::{App, Available, Record, SourceId, Update};
use control_core::plan::Plan;
use control_core::protected::Protected;
use control_core::settings::{Settings, SnapshotPolicy};
use control_sources::{Details, RemoveOpts, ScanCx, Source};
use control_system::snapshots::Tool;

/// Results from background work, delivered to the UI thread.
pub enum Msg {
    Scanned(SourceId, Result<Vec<Record>, String>),
    /// The source isn't on this system: its cache is left alone.
    Skipped(SourceId),
    ScanDone,
    Updates(UpdatesFile),
    Details(String, Result<Details, String>),
    Found(String, Vec<Available>, Vec<String>),
    Planned(String, Result<Plan, String>),
    Other(Box<dyn FnOnce(&mut Store) + Send>),
}

pub struct Store {
    pub cx: Arc<ScanCx>,
    pub dirs: Dirs,
    pub settings: Settings,
    pub protected: Protected,
    pub records: BTreeMap<SourceId, Vec<Record>>,
    pub apps: Vec<App>,
    pub updates: UpdatesFile,
    pub scanning: usize,
    /// An update check is running.
    pub checking: bool,
    pub errors: BTreeMap<SourceId, String>,
    pub details: BTreeMap<String, Result<Details, String>>,
    /// Bumped on every merge, so views know to rebuild.
    pub gen: u64,
    /// What you open and manage most: it orders the apps popup when nothing is typed.
    pub frecency: control_core::frecency::Frecency,
    /// Your short words for apps ("ff" for Firefox): matched first in search, and in Find through the snapshot.
    pub aliases: control_core::aliases::Aliases,
    /// App key -> its cached icon (PNG), once resolved off the UI thread.
    pub icons: std::collections::HashMap<String, std::path::PathBuf>,
    /// An icon pass is running (one at a time).
    resolving: bool,
    /// Control had run here before this start (read before anything is written).
    pub used_before: bool,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    wake: Arc<dyn Fn() + Send + Sync>,
}

/// The merged apps from the per-source cache alone (no scan): what `search.run` looks a picked row up in.
pub fn cached_apps(dirs: &Dirs, os: &str) -> Vec<App> {
    let settings: Settings = files::settings_for(dirs, os);
    let mut protected = Protected::defaults(os);
    for p in &settings.protected_add {
        protected.add_package(p);
    }
    protected.packages.retain(|p| !settings.protected_remove.contains(&p.0));
    let mut all = Vec::new();
    for src in sources(os) {
        let idx: Index = files::load(&dirs.index(src.id().as_str())).into_inner();
        all.extend(idx.records);
    }
    merge(all, &protected)
}

pub fn sources(os: &str) -> Vec<Arc<dyn Source>> {
    control_sources::all(os).into_iter().map(Arc::from).collect()
}

impl Store {
    pub fn new(cx: ScanCx, dirs: Dirs, wake: Arc<dyn Fn() + Send + Sync>) -> Store {
        // Before settings_for: a first start on macOS writes its settings file.
        let used_before = dirs.used_before();
        let settings: Settings = files::settings_for(&dirs, cx.os);
        let mut protected = Protected::defaults(cx.os);
        for p in &settings.protected_add {
            protected.add_package(p);
        }
        protected.packages.retain(|p| !settings.protected_remove.contains(&p.0));
        let (tx, rx) = channel();
        let frecency = files::load(&dirs.frecency()).into_inner();
        let aliases = files::load(&dirs.aliases()).into_inner();
        let mut s = Store {
            cx: Arc::new(cx),
            dirs,
            settings,
            protected,
            records: BTreeMap::new(),
            apps: Vec::new(),
            updates: UpdatesFile::default(),
            scanning: 0,
            checking: false,
            errors: BTreeMap::new(),
            details: BTreeMap::new(),
            gen: 0,
            frecency,
            aliases,
            icons: std::collections::HashMap::new(),
            resolving: false,
            used_before,
            tx,
            rx,
            wake,
        };
        s.load_cache();
        // Icons and Find's snapshot from the cache straight away; a scan refreshes both.
        if std::env::var_os("ARCADE_CONTROL_NO_SCAN").is_none() || std::env::var_os("ARCADE_CONTROL_ICONS").is_some() {
            s.resolve_icons();
        }
        s
    }

    /// Opens from the cache: the popup shows the last scan at once.
    pub fn load_cache(&mut self) {
        for src in sources(self.cx.os) {
            let idx: Index = files::load(&self.dirs.index(src.id().as_str())).into_inner();
            if !idx.records.is_empty() {
                self.records.insert(src.id(), idx.records);
            }
        }
        self.updates = files::load(&self.dirs.updates()).into_inner();
        self.remerge();
    }

    pub fn remerge(&mut self) {
        let all: Vec<Record> = self.records.values().flatten().cloned().collect();
        let rank = |s: SourceId| self.settings.source_rank(s);
        let mut apps = merge(all, &self.protected);
        apps.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        let _ = rank;
        self.apps = apps;
        self.gen += 1;
    }

    /// One use of an app (details, open, uninstall or update review). Saved off the UI thread; the list reorders
    /// on its next rebuild, never under the selection.
    pub fn used(&mut self, key: &str) {
        self.frecency.record(key, crate::now_ms());
        self.save_frecency();
        self.publish();
    }

    pub fn clear_frecency(&mut self) {
        self.frecency.clear();
        self.save_frecency();
        self.gen += 1;
        self.publish();
    }

    /// Gives an app an alias (moving it from another app). Returns the stored form.
    pub fn add_alias(&mut self, key: &str, alias: &str) -> Result<String, String> {
        let a = self.aliases.assign(key, alias)?;
        self.aliases_changed();
        Ok(a)
    }

    pub fn remove_alias(&mut self, key: &str, alias: &str) {
        self.aliases.remove(key, Some(alias));
        self.aliases_changed();
    }

    pub fn clear_aliases(&mut self) {
        self.aliases.clear();
        self.aliases_changed();
    }

    fn aliases_changed(&mut self) {
        let _ = files::save(&self.dirs.aliases(), &self.aliases);
        self.gen += 1;
        self.publish();
    }

    /// Resolves app icons off the UI thread (cached files are reused), then rewrites Find's snapshot with them.
    pub fn resolve_icons(&mut self) {
        if self.resolving || self.apps.is_empty() {
            return;
        }
        self.resolving = true;
        let (apps, os, dir) = (self.apps.clone(), self.cx.os, self.dirs.icons());
        self.background(move |_| {
            let icons = crate::icons::resolve(&apps, os, &dir);
            Box::new(move |s: &mut Store| {
                s.resolving = false;
                s.icons = icons;
                s.gen += 1;
                s.publish();
            })
        });
    }

    /// Control's search snapshot for Arcade Find (Link 1.4, `<registry>/../search/arcade.control.json`): the listed apps
    /// with their icons, aliases and how much you use them. Written off the UI thread, only when it changed; removed
    /// while Link is off.
    pub fn publish(&self) {
        let link = self.settings.link_enabled;
        let now = crate::now_ms();
        let items = if link {
            let icon = |a: &App| self.icons.get(&a.key).map(|p| p.to_string_lossy().to_string());
            control_core::snapshot::build(&self.apps, &self.frecency, &self.aliases, now, &icon)
        } else {
            Vec::new()
        };
        if link && items.is_empty() {
            return; // Nothing scanned yet: keep the last snapshot.
        }
        static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _ = std::thread::Builder::new().name("control-snapshot".into()).spawn(move || {
            let _g = WRITING.lock().unwrap_or_else(|e| e.into_inner());
            let loc = arcade_link::Locations::discover();
            if !link {
                let _ = arcade_link::search::remove_snapshot(&loc, crate::ID);
                return;
            }
            let items: Vec<arcade_link::search::SearchItem> =
                items.iter().filter_map(|i| serde_json::to_value(i).ok().and_then(|v| arcade_link::search::SearchItem::parse(&v))).collect();
            let _ = arcade_link::search::write_snapshot(&loc, crate::ID, &items);
        });
    }

    fn save_frecency(&self) {
        let (path, f) = (self.dirs.frecency(), self.frecency.clone());
        // One writer at a time: saves share the temporary file name.
        static SAVING: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _ = std::thread::Builder::new().name("control-frecency".into()).spawn(move || {
            let _g = SAVING.lock().unwrap_or_else(|e| e.into_inner());
            let _ = files::save(&path, &f);
        });
    }

    pub fn sender(&self) -> (Sender<Msg>, Arc<dyn Fn() + Send + Sync>) {
        (self.tx.clone(), self.wake.clone())
    }

    fn spawn(&self, name: &str, f: impl FnOnce(&ScanCx) -> Msg + Send + 'static) {
        let (tx, wake) = self.sender();
        let cx = self.cx.clone();
        let _ = std::thread::Builder::new().name(name.into()).spawn(move || {
            let m = f(&cx);
            let _ = tx.send(m);
            wake();
        });
    }

    /// Re-scans every available source in parallel (one thread each).
    pub fn rescan(&mut self, only: &[SourceId]) {
        let list: Vec<Arc<dyn Source>> = sources(self.cx.os).into_iter().filter(|s| only.is_empty() || only.contains(&s.id())).collect();
        self.scanning += list.len();
        for src in list {
            self.spawn("control-scan", move |cx| {
                if !src.available(cx) {
                    return Msg::Skipped(src.id());
                }
                Msg::Scanned(src.id(), src.scan(cx))
            });
        }
    }

    pub fn check_updates(&mut self) {
        self.checking = true;
        self.spawn("control-updates", |cx| Msg::Updates(check_updates(cx)));
    }

    pub fn load_details(&mut self, app: &App) {
        let key = app.key.clone();
        if self.details.contains_key(&key) {
            return;
        }
        let rec = app.primary().clone();
        self.spawn("control-details", move |cx| {
            let src = sources(cx.os).into_iter().find(|s| s.id() == rec.source);
            Msg::Details(key, src.map(|s| s.details(cx, &rec)).unwrap_or_else(|| Err("unknown source".into())))
        });
    }

    pub fn search(&mut self, q: &str) {
        let q = q.to_string();
        let order = self.settings.source_order.clone();
        self.spawn("control-search", move |cx| {
            let mut found = Vec::new();
            let mut errs = Vec::new();
            let mut list = sources(cx.os);
            list.sort_by_key(|s| order.iter().position(|o| *o == s.id()).unwrap_or(99));
            for s in list.iter().filter(|s| s.available(cx)) {
                match s.search(cx, &q) {
                    Ok(v) => found.extend(v),
                    Err(e) if e.contains("not supported") => {}
                    Err(e) => errs.push(format!("{}: {e}", s.id().label())),
                }
            }
            Msg::Found(q, found, errs)
        });
    }

    /// Builds the removal plan for apps (grouped per source of their primary record).
    pub fn plan_remove(&mut self, tag: &str, apps: &[App], data: bool) {
        let recs: Vec<Record> = apps.iter().map(|a| a.primary().clone()).collect();
        let tag = tag.to_string();
        self.spawn("control-plan", move |cx| Msg::Planned(tag, plan_remove(cx, &recs, data)));
    }

    pub fn plan_install(&mut self, tag: &str, pkg: Available) {
        let tag = tag.to_string();
        self.spawn("control-plan", move |cx| {
            let src = sources(cx.os).into_iter().find(|s| s.id() == pkg.source);
            Msg::Planned(tag, src.map(|s| s.plan_install(cx, &pkg)).unwrap_or_else(|| Err("unknown source".into())))
        });
    }

    pub fn plan_update(&mut self, tag: &str, ups: Vec<Update>, policy: Option<SnapshotPolicy>) {
        let tag = tag.to_string();
        let (policy, protected) = (policy.unwrap_or(self.settings.snapshots), self.protected.clone());
        self.spawn("control-plan", move |cx| Msg::Planned(tag, plan_update(cx, &ups, policy, &protected)));
    }

    /// Runs `f` off the UI thread and applies its result on the UI thread.
    pub fn background(&self, f: impl FnOnce(&ScanCx) -> Box<dyn FnOnce(&mut Store) + Send> + Send + 'static) {
        self.spawn("control-work", move |cx| Msg::Other(f(cx)));
    }

    /// Applies finished background work; returns the messages the UI wants too.
    pub fn poll(&mut self) -> Vec<Msg> {
        let mut out = Vec::new();
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Msg::Scanned(id, r) => {
                    self.scanning = self.scanning.saturating_sub(1);
                    match r {
                        Ok(recs) => {
                            self.errors.remove(&id);
                            let _ = files::save(&self.dirs.index(id.as_str()), &Index { source: Some(id), scanned_at: crate::now_ms(), records: recs.clone() });
                            if recs.is_empty() {
                                self.records.remove(&id);
                            } else {
                                self.records.insert(id, recs);
                            }
                        }
                        Err(e) => {
                            self.errors.insert(id, e);
                        }
                    }
                    self.remerge();
                    if self.scanning == 0 {
                        self.resolve_icons();
                        out.push(Msg::ScanDone);
                    }
                }
                Msg::Skipped(id) => {
                    self.scanning = self.scanning.saturating_sub(1);
                    // Gone from the system since the last scan: drop what it listed.
                    if self.records.remove(&id).is_some() {
                        let _ = std::fs::remove_file(self.dirs.index(id.as_str()));
                        self.remerge();
                    }
                    if self.scanning == 0 {
                        self.resolve_icons();
                        out.push(Msg::ScanDone);
                    }
                }
                Msg::Updates(u) => {
                    let _ = files::save(&self.dirs.updates(), &u);
                    self.updates = u;
                    self.checking = false;
                }
                Msg::Details(k, d) => {
                    self.details.insert(k, d);
                }
                Msg::Other(f) => f(self),
                m => out.push(m),
            }
        }
        out
    }

    pub fn update_for(&self, app: &App) -> Option<&Update> {
        self.updates.updates.iter().find(|u| app.records.iter().any(|r| r.source == u.source && r.id == u.id))
    }

    pub fn save_settings(&self) -> std::io::Result<()> {
        files::save(&self.dirs.settings(), &self.settings)
    }
}

pub fn plan_remove(cx: &ScanCx, recs: &[Record], data: bool) -> Result<Plan, String> {
    let mut by: BTreeMap<SourceId, Vec<Record>> = BTreeMap::new();
    for r in recs {
        by.entry(r.source).or_default().push(r.clone());
    }
    let list = sources(cx.os);
    let mut plans = Vec::new();
    for (sid, rs) in by {
        let s = list.iter().find(|s| s.id() == sid).ok_or("unknown source")?;
        plans.push(s.plan_remove(cx, &rs, RemoveOpts { data })?);
    }
    let title = if recs.len() == 1 { format!("Uninstall {}", recs[0].name) } else { format!("Uninstall {} apps", recs.len()) };
    Ok(Plan::combine(&title, plans))
}

/// The update job; a snapshot comes first when the policy says so (SPEC §4.2: by default when the kernel or a
/// protected package changes). With snap-pac installed, pacman's own hook takes the pre/post pair instead.
pub fn plan_update(cx: &ScanCx, ups: &[Update], policy: SnapshotPolicy, protected: &Protected) -> Result<Plan, String> {
    let mut by: BTreeMap<SourceId, Vec<Update>> = BTreeMap::new();
    for u in ups {
        by.entry(u.source).or_default().push(u.clone());
    }
    let list = sources(cx.os);
    let mut plans = Vec::new();
    for (sid, us) in by {
        let s = list.iter().find(|s| s.id() == sid).ok_or("unknown source")?;
        plans.push(s.plan_update(cx, &us)?);
    }
    let title = if ups.len() == 1 { format!("Update {}", ups[0].name) } else { format!("Update {} apps", ups.len()) };
    let mut plan = Plan::combine(&title, plans);
    let core = ups.iter().any(|u| protected.packages.iter().any(|p| p.matches(&u.id)));
    let tool = control_system::snapshots::tool(cx);
    let pacman = ups.iter().any(|u| matches!(u.source, SourceId::Pacman | SourceId::Aur));
    if matches!(tool, Some(Tool::Snapper { .. })) && pacman && cx.run_ok("pacman", &["-Q", "snap-pac"]).is_ok() {
        plan.review.warnings.push("snap-pac takes a snapper pre/post pair for this update.".into());
    } else {
        control_system::snapshots::apply(&mut plan, policy, tool.as_ref(), core);
    }
    Ok(plan)
}

/// Every source's update check (the daily check and the Updates page).
pub fn check_updates(cx: &ScanCx) -> UpdatesFile {
    let list = sources(cx.os);
    let results: Vec<(SourceId, Result<Vec<Update>, String>)> = std::thread::scope(|sc| {
        let hs: Vec<_> = list
            .iter()
            .filter(|s| s.available(cx))
            .map(|s| {
                let s = s.clone();
                sc.spawn(move || (s.id(), s.updates(cx)))
            })
            .collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut ups = Vec::new();
    let mut errs = Vec::new();
    for (id, r) in results {
        match r {
            Ok(v) => ups.extend(v),
            Err(e) if e.contains("not supported") => {}
            Err(e) => errs.push((id, e)),
        }
    }
    UpdatesFile::new(crate::now_ms(), ups, errs)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use control_core::model::{SourceId, Update};
    use control_core::ops::Op;
    use control_core::protected::Protected;
    use control_core::settings::SnapshotPolicy;
    use control_sources::http::FakeHttp;
    use control_sources::{FakeRunner, ScanCx};

    fn up(id: &str) -> Update {
        Update { source: SourceId::Pacman, id: id.into(), name: id.into(), from: "1".into(), to: "2".into(), extra: Default::default() }
    }

    fn snapper_cx(snap_pac: bool) -> ScanCx {
        let root = control_sources::temp_root("store-snap");
        std::fs::create_dir_all(root.join("etc/snapper/configs")).unwrap();
        std::fs::write(root.join("etc/snapper/configs/root"), "SUBVOLUME=\"/\"\n").unwrap();
        let mut r = FakeRunner::new().has("snapper").has("pacman");
        if snap_pac {
            r = r.answer("pacman -Q snap-pac", "snap-pac 3.0.1-1\n");
        }
        ScanCx::test("linux", &root, Arc::new(r), Arc::new(FakeHttp::default()))
    }

    fn snapshotted(p: &control_core::plan::Plan) -> bool {
        p.ops().iter().any(|o| matches!(o, Op::SnapperCreate { .. }))
    }

    #[test]
    fn updates_take_a_snapshot_first_when_the_policy_says_so() {
        let prot = Protected::defaults("linux");
        let cx = snapper_cx(false);
        let kernel = super::plan_update(&cx, &[up("linux"), up("firefox")], SnapshotPolicy::CoreOnly, &prot).unwrap();
        assert!(snapshotted(&kernel), "kernel in the set: a snapshot first");
        assert!(matches!(kernel.ops()[0], Op::SnapperCreate { .. }), "before anything else");
        assert!(kernel.review.warnings.iter().any(|w| w.contains("snapper")));
        let plain = super::plan_update(&cx, &[up("firefox")], SnapshotPolicy::CoreOnly, &prot).unwrap();
        assert!(!snapshotted(&plain), "no kernel or core package: no snapshot by default");
        assert!(snapshotted(&super::plan_update(&cx, &[up("firefox")], SnapshotPolicy::Always, &prot).unwrap()));
        assert!(!snapshotted(&super::plan_update(&cx, &[up("linux")], SnapshotPolicy::Never, &prot).unwrap()));
        // snap-pac takes its own pre/post pair: none from Control on top.
        let with = super::plan_update(&snapper_cx(true), &[up("linux")], SnapshotPolicy::CoreOnly, &prot).unwrap();
        assert!(!snapshotted(&with));
        assert!(with.review.warnings.iter().any(|w| w.contains("snap-pac")));
    }
}
