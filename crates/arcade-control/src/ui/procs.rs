//! Processes (SPEC §4.3): grouped by app, sampled once a second while the
//! window shows them (every 5 s otherwise, for the Apps "Running" chip; none
//! when the window is closed), quit and force quit with a review.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver};
use std::sync::Arc;
use std::time::{Duration, Instant};

use arcade_link::design::egui::colour;
use arcade_link::design::egui::components::{Kit, Tone};
use control_core::text::size as fsize;
use control_monitor::{group, Group, GroupKind, Hints, Snapshot};
use eframe::egui::{self, Align2, Key, Pos2, Rect, Sense, Ui, Vec2};

use super::widgets;
use super::{take, ControlUi, Page, Pane, ReviewKind, ReviewState, Shape};
use crate::store::Store;

const HISTORY: usize = 120;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    Cpu,
    Memory,
    Network,
    Name,
}

pub enum RowRef {
    Caption(&'static str),
    Group(usize),
    Proc(usize, u32),
}

#[derive(Default, Clone, Copy)]
pub struct Point {
    pub cpu: f32,
    pub mem: f32,
    pub net: f32,
    pub disk: f32,
}

pub struct ProcsView {
    rx: Option<Receiver<Snapshot>>,
    run: Arc<AtomicBool>,
    rate_ms: Arc<AtomicU64>,
    pub last: Option<Snapshot>,
    fresh: bool,
    pub groups: Vec<Group>,
    hints: Hints,
    hints_gen: u64,
    pub rows: Vec<RowRef>,
    pub expanded: HashSet<String>,
    pub sort: Sort,
    pub hist: HashMap<String, VecDeque<Point>>,
    pub totals: VecDeque<Point>,
    pub first_sample: Option<Duration>,
    started: Option<Instant>,
    pub(crate) query: String,
    /// The history sampler's last hour, applied to the graphs with the first sample.
    prefill: Option<control_monitor::history::Ring>,
}

impl Default for ProcsView {
    fn default() -> Self {
        Self::new()
    }
}

impl ProcsView {
    pub fn new() -> ProcsView {
        ProcsView {
            rx: None,
            run: Arc::new(AtomicBool::new(false)),
            rate_ms: Arc::new(AtomicU64::new(5000)),
            last: None,
            fresh: false,
            groups: Vec::new(),
            hints: Hints::default(),
            hints_gen: u64::MAX,
            rows: Vec::new(),
            expanded: HashSet::new(),
            sort: Sort::Cpu,
            hist: HashMap::new(),
            totals: VecDeque::new(),
            first_sample: None,
            started: None,
            query: String::new(),
            prefill: None,
        }
    }

    /// Starts the sampler if it isn't running, at this interval.
    pub fn set_rate(&mut self, d: Duration) {
        let old = self.rate_ms.swap(d.as_millis() as u64, Ordering::Relaxed);
        if self.rx.is_some() {
            if old > d.as_millis() as u64 {
                // Faster now: the thread picks it up on its next tick (≤ old interval);
                // the processes page wants numbers within 1 s, so nudge it.
                self.run.store(true, Ordering::Relaxed);
            }
            return;
        }
        let (tx, rx) = channel();
        self.rx = Some(rx);
        if self.totals.is_empty() {
            self.prefill = crate::history::load();
        }
        self.run = Arc::new(AtomicBool::new(true));
        self.started = Some(Instant::now());
        let (run, rate) = (self.run.clone(), self.rate_ms.clone());
        let _ = std::thread::Builder::new().name("control-sampler".into()).spawn(move || {
            let mut s = control_monitor::Sampler::new();
            // A baseline, then the first real sample 250 ms later (budget: ≤ 1 s).
            let _ = s.sample();
            std::thread::sleep(Duration::from_millis(250));
            while run.load(Ordering::Relaxed) {
                if tx.send(s.sample()).is_err() {
                    break;
                }
                let until = Instant::now() + Duration::from_millis(rate.load(Ordering::Relaxed));
                while Instant::now() < until && run.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(100).min(until.saturating_duration_since(Instant::now())));
                    if rate.load(Ordering::Relaxed) <= 1000 && Instant::now() + Duration::from_millis(1000) < until {
                        break;
                    }
                }
            }
        });
    }

    pub fn stop(&mut self) {
        self.run.store(false, Ordering::Relaxed);
        self.rx = None;
    }

    pub fn pump(&mut self) {
        let Some(rx) = &self.rx else { return };
        while let Ok(s) = rx.try_recv() {
            if self.first_sample.is_none() {
                self.first_sample = self.started.map(|t| t.elapsed());
            }
            self.last = Some(s);
            self.fresh = true;
        }
    }

    fn rebuild_hints(&mut self, store: &Store) {
        let mut h = Hints::default();
        for a in &store.apps {
            let v = (a.key.clone(), a.name.clone());
            for r in &a.records {
                h.by_id.insert(r.id.to_lowercase(), v.clone());
                if let Some(l) = &r.launcher {
                    if let Some(stem) = std::path::Path::new(l).file_stem() {
                        h.by_id.insert(stem.to_string_lossy().to_lowercase(), v.clone());
                    }
                }
                if let Some(b) = r.extra("bundle-id") {
                    h.by_id.insert(b.to_lowercase(), v.clone());
                }
                h.by_exe.entry(r.id.to_lowercase()).or_insert_with(|| v.clone());
                if let Some(p) = &r.install_path {
                    if p.is_dir() {
                        h.by_dir.push((p.clone(), v.0.clone(), v.1.clone()));
                    } else if let Some(n) = p.file_stem() {
                        h.by_exe.insert(n.to_string_lossy().to_lowercase(), v.clone());
                    }
                }
            }
            h.by_exe.entry(a.name.to_lowercase().replace(' ', "-")).or_insert_with(|| v.clone());
        }
        h.locked = store.protected.processes.iter().map(|p| p.0.clone()).collect();
        self.hints = h;
        self.hints_gen = store.gen;
    }

    /// Re-groups on a new sample or a new apps index; rebuilds rows.
    pub fn refresh(&mut self, store: &Store, q: &str) {
        if self.hints_gen != store.gen {
            self.rebuild_hints(store);
            self.fresh = true;
        }
        let q = q.trim().to_lowercase();
        if !self.fresh && q == self.query {
            return;
        }
        self.query = q.clone();
        if self.fresh {
            if let Some(s) = &self.last {
                self.groups = group(&s.procs, &self.hints);
                if let Some(ring) = self.prefill.take() {
                    let pt = |p: &control_monitor::history::Pt| Point { cpu: p.cpu, mem: p.mem, net: p.net, disk: p.disk };
                    let skip = ring.totals.len().saturating_sub(HISTORY - 1);
                    self.totals = ring.totals.iter().skip(skip).map(pt).collect();
                    let names: HashMap<u32, String> = s.procs.iter().map(|p| (p.pid, p.name.to_lowercase())).collect();
                    for g in &self.groups {
                        let mut mine: Vec<String> = g.pids.iter().filter_map(|pid| names.get(pid).cloned()).collect();
                        mine.sort();
                        mine.dedup();
                        self.hist.insert(g.key.clone(), ring.of(&mine).iter().skip(skip).map(pt).collect());
                    }
                }
                for g in &self.groups {
                    let h = self.hist.entry(g.key.clone()).or_default();
                    h.push_back(Point { cpu: g.cpu, mem: g.mem as f32, net: g.net.unwrap_or(0) as f32, disk: g.disk as f32 });
                    if h.len() > HISTORY {
                        h.pop_front();
                    }
                }
                let live: HashSet<&String> = self.groups.iter().map(|g| &g.key).collect();
                self.hist.retain(|k, _| live.contains(k));
                let net: u64 = self.groups.iter().filter_map(|g| g.net).sum();
                let disk: u64 = self.groups.iter().map(|g| g.disk).sum();
                self.totals.push_back(Point { cpu: s.cpu, mem: s.mem_used as f32, net: net as f32, disk: disk as f32 });
                if self.totals.len() > HISTORY {
                    self.totals.pop_front();
                }
            }
            self.fresh = false;
        }
        let sort = self.sort;
        self.groups.sort_by(|a, b| match sort {
            Sort::Cpu => b.cpu.total_cmp(&a.cpu),
            Sort::Memory => b.mem.cmp(&a.mem),
            Sort::Network => b.net.unwrap_or(0).cmp(&a.net.unwrap_or(0)),
            Sort::Name => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
        });
        let procs: HashMap<u32, &control_monitor::Proc> = self.last.as_ref().map(|s| s.procs.iter().map(|p| (p.pid, p)).collect()).unwrap_or_default();
        let matches = |g: &Group| {
            q.is_empty()
                || g.name.to_lowercase().contains(&q)
                || g.pids.iter().any(|p| p.to_string() == q || procs.get(p).is_some_and(|pr| pr.name.to_lowercase().contains(&q)))
        };
        self.rows.clear();
        for kind in [GroupKind::App, GroupKind::Background] {
            let mut first = true;
            for (i, g) in self.groups.iter().enumerate().filter(|(_, g)| g.kind == kind && matches(g)) {
                if first && kind == GroupKind::Background {
                    self.rows.push(RowRef::Caption("Background"));
                }
                first = false;
                self.rows.push(RowRef::Group(i));
                if self.expanded.contains(&g.key) {
                    for pid in &g.pids {
                        self.rows.push(RowRef::Proc(i, *pid));
                    }
                }
            }
        }
    }

    pub fn running(&self, app_key: &str) -> bool {
        self.groups.iter().any(|g| g.app.as_deref() == Some(app_key))
    }

    pub fn app_mem(&self, app_key: &str) -> Option<u64> {
        let v: Vec<&Group> = self.groups.iter().filter(|g| g.app.as_deref() == Some(app_key)).collect();
        (!v.is_empty()).then(|| v.iter().map(|g| g.mem).sum())
    }

    fn proc(&self, pid: u32) -> Option<&control_monitor::Proc> {
        self.last.as_ref()?.procs.iter().find(|p| p.pid == pid)
    }

    fn selected_group(&self, sel: usize) -> Option<&Group> {
        match self.rows.get(sel)? {
            RowRef::Group(i) | RowRef::Proc(i, _) => self.groups.get(*i),
            RowRef::Caption(_) => None,
        }
    }
}

impl Drop for ProcsView {
    fn drop(&mut self) {
        self.stop();
    }
}

pub fn keys(c: &mut ControlUi, ctx: &egui::Context) {
    let sel = c.sel;
    let g = c.procs.selected_group(sel).cloned();
    let pid = match c.procs.rows.get(sel) {
        Some(RowRef::Proc(_, pid)) => Some(*pid),
        _ => None,
    };
    if let Some(g) = &g {
        let expanded = c.procs.expanded.contains(&g.key);
        if take(ctx, false, false, Key::ArrowRight) && !expanded {
            c.procs.expanded.insert(g.key.clone());
        }
        if take(ctx, false, false, Key::ArrowLeft) && expanded {
            c.procs.expanded.remove(&g.key);
            if pid.is_some() {
                if let Some(i) = c.procs.rows.iter().position(|r| matches!(r, RowRef::Group(i) if c.procs.groups[*i].key == g.key)) {
                    c.sel = i;
                }
            }
        }
        if take(ctx, false, false, Key::Enter) && !c.procs.expanded.remove(&g.key) {
            c.procs.expanded.insert(g.key.clone());
        }
        let force = take(ctx, false, true, Key::Delete);
        if force || take(ctx, false, false, Key::Delete) {
            let (pids, name) = match pid {
                Some(p) => (vec![p], c.procs.proc(p).map(|p| p.name.clone()).unwrap_or_default()),
                None => (g.pids.clone(), g.name.clone()),
            };
            if g.locked {
                c.toast(&format!("{name} is part of the desktop, so Control won't quit it."), Tone::Warn);
            } else {
                c.pane = Pane::Review(Box::new(ReviewState {
                    tag: String::new(),
                    title: format!("{} {name}?", if force { "Force quit" } else { "Quit" }),
                    kind: ReviewKind::Quit { pids, bundle: g.bundle.clone(), force, asked: None },
                    plan: None,
                    data: false,
                    typed: String::new(),
                }));
            }
        }
        if take(ctx, true, false, Key::I) {
            if let Some(app) = &g.app {
                let key = app.clone();
                c.open_popup(crate::cli::Popup::Apps);
                if c.shape == Shape::Popup(crate::cli::Popup::Apps) {
                    if let Some(name) = c.store.apps.iter().find(|a| a.key == key).map(|a| a.name.clone()) {
                        c.set_query(name);
                    }
                }
            } else {
                c.toast("This isn't an installed app Control knows.", Tone::Neutral);
            }
        }
    }
    if take(ctx, true, false, Key::S) {
        c.procs.sort = match c.procs.sort {
            Sort::Cpu => Sort::Memory,
            Sort::Memory => Sort::Network,
            Sort::Network => Sort::Name,
            Sort::Name => Sort::Cpu,
        };
        c.procs.fresh = true;
        c.toast(&format!("Sorted by {:?}", c.procs.sort).to_lowercase().replace("sorted by", "Sorted by"), Tone::Neutral);
    }
}

/// Runs the quit off the UI thread; after 5 s the review offers Force quit.
pub fn quit(c: &mut ControlUi, pids: Vec<u32>, bundle: Option<String>, force: bool) {
    let name = match &c.pane {
        Pane::Review(r) => r.title.trim_end_matches('?').to_string(),
        _ => String::new(),
    };
    let _ = std::thread::Builder::new().name("control-quit".into()).spawn(move || {
        if force {
            let _ = control_monitor::quit::force_quit(&pids);
        } else {
            let _ = control_monitor::quit::quit(&pids, bundle.as_deref());
        }
    });
    if force {
        c.pane = Pane::Live;
        c.toast(&format!("{name}: done."), Tone::Ok);
    }
}

pub fn quit_review(ui: &mut Ui, kit: &Kit, asked: Option<Instant>, force: bool) {
    let p = kit.palette;
    let t = if force {
        "Stops it at once. Unsaved work in it is lost."
    } else {
        "Asks the app to close, the same as closing its window. It can still ask you to save."
    };
    ui.label(egui::RichText::new(t).size(12.5).color(colour(p.muted)));
    if let Some(at) = asked {
        if !force {
            let s = at.elapsed().as_secs();
            if s >= 5 {
                kit.notice(ui, "It's still running. Press Shift+Delete to force quit it.", Tone::Warn);
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new("Waiting for it to close…").color(colour(p.muted)));
                });
                ui.ctx().request_repaint_after(Duration::from_millis(500));
            }
        }
    }
}

fn pct(v: f32) -> String {
    format!("{v:.0}%")
}

fn rate(v: Option<u64>) -> String {
    match v {
        Some(0) => "—".into(),
        Some(b) => format!("{}/s", fsize(b)),
        None => "Set up".into(),
    }
}

/// The header numbers: CPU, memory, GPU, temperature.
pub fn head(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let p = kit.palette;
    let Some(s) = &c.procs.last else {
        ui.add_space(8.0);
        return;
    };
    ui.add_space(10.0);
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        let mut stat = |label: &str, value: String| {
            ui.label(egui::RichText::new(label).size(12.0).color(colour(p.muted)));
            ui.label(egui::RichText::new(value).size(13.0).strong().color(colour(p.text)));
            ui.add_space(14.0);
        };
        stat("CPU", pct(s.cpu));
        stat("Memory", format!("{} of {}", fsize(s.mem_used), fsize(s.mem_total)));
        stat("GPU", s.gpu.map(pct).unwrap_or_else(|| "—".into()));
        stat("Temperature", s.temp.map(|t| format!("{t:.0} °C")).unwrap_or_else(|| "—".into()));
    });
    ui.add_space(6.0);
    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), egui::Stroke::new(1.0, colour(p.line)));
}

pub fn body(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let full = ui.available_rect_before_wrap();
    let wide = c.shape == Shape::Full;
    let list_w = if wide { (full.width() * 0.6).max(420.0) } else { 500.0 };
    let left = Rect::from_min_max(full.min, egui::pos2(full.left() + list_w, full.bottom()));
    let right = Rect::from_min_max(egui::pos2(left.right(), full.top()), full.max);
    ui.painter().vline(left.right(), full.y_range(), egui::Stroke::new(1.0, colour(kit.palette.line)));
    let mut lu = ui.new_child(egui::UiBuilder::new().max_rect(left.shrink2(Vec2::new(6.0, 4.0))));
    list(c, &mut lu, kit, wide);
    let mut ru = ui.new_child(egui::UiBuilder::new().max_rect(right.shrink2(Vec2::new(18.0, 14.0))));
    match &c.pane {
        Pane::Review(_) => super::apps::review_pane(c, &mut ru, kit),
        Pane::Log(id) => {
            let id = *id;
            super::apps::log_pane(c, &mut ru, kit, id)
        }
        _ => details(c, &mut ru, kit),
    }
}

fn list(c: &mut ControlUi, ui: &mut Ui, kit: &Kit, wide: bool) {
    let p = kit.palette;
    if c.procs.last.is_none() {
        ui.add_space(20.0);
        for _ in 0..6 {
            kit.skeleton_row(ui);
        }
        return;
    }
    let net_ready = c.procs.last.as_ref().is_some_and(|s| s.net_ready);
    // Column heads.
    let cols: &[&str] = if wide { &["CPU", "Memory", "Network", "Disk"] } else { &["CPU", "Memory", "Network"] };
    let colw = 72.0;
    let (hr, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
    for (i, h) in cols.iter().rev().enumerate() {
        let x = hr.right() - 10.0 - i as f32 * colw;
        let active = matches!((c.procs.sort, *h), (Sort::Cpu, "CPU") | (Sort::Memory, "Memory") | (Sort::Network, "Network"));
        widgets::text(
            ui,
            Pos2::new(x, hr.center().y),
            Align2::RIGHT_CENTER,
            &format!("{h}{}", if active { " ↓" } else { "" }),
            11.5,
            500,
            colour(if active { kit.ink.accent } else { p.muted }),
        );
    }
    let n = c.procs.rows.len();
    let mut clicked = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 44.0, n, |ui, range| {
        for i in range {
            let selected = i == c.sel;
            let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 44.0), Sense::click());
            match &c.procs.rows[i] {
                RowRef::Caption(t) => {
                    widgets::text(ui, Pos2::new(rect.left() + 12.0, rect.bottom() - 10.0), Align2::LEFT_CENTER, t, 11.5, 500, colour(p.faint));
                    continue;
                }
                RowRef::Group(gi) => {
                    let g = &c.procs.groups[*gi];
                    paint_sel(ui, kit, rect, selected, r.hovered());
                    let tile = Rect::from_min_size(Pos2::new(rect.left() + 12.0, rect.center().y - 14.0), Vec2::splat(28.0));
                    widgets::letter_tile(ui, tile, &g.name, 28.0);
                    let exp = if c.procs.expanded.contains(&g.key) {
                        "▾ "
                    } else if g.pids.len() > 1 {
                        "▸ "
                    } else {
                        ""
                    };
                    widgets::text(
                        ui,
                        Pos2::new(tile.right() + 10.0, rect.center().y - 8.0),
                        Align2::LEFT_CENTER,
                        &format!("{exp}{}", g.name),
                        13.0,
                        500,
                        colour(p.text),
                    );
                    let mut sub = format!("{} process{}", g.pids.len(), if g.pids.len() == 1 { "" } else { "es" });
                    if !g.orphans.is_empty() {
                        sub.push_str(&format!(" · {} left running after the app closed", g.orphans.len()));
                    }
                    if g.locked {
                        sub.push_str(" · locked");
                    }
                    widgets::text(
                        ui,
                        Pos2::new(tile.right() + 10.0, rect.center().y + 9.0),
                        Align2::LEFT_CENTER,
                        &sub,
                        11.5,
                        400,
                        colour(if g.orphans.is_empty() { p.muted } else { kit.ink.warn }),
                    );
                    let mut vals = vec![pct(g.cpu), fsize(g.mem), if net_ready { rate(g.net) } else { rate(None) }];
                    if wide {
                        vals.push(rate(Some(g.disk)));
                    }
                    for (k, v) in vals.iter().rev().enumerate() {
                        widgets::text(
                            ui,
                            Pos2::new(rect.right() - 10.0 - k as f32 * colw, rect.center().y),
                            Align2::RIGHT_CENTER,
                            v,
                            12.5,
                            400,
                            colour(p.text),
                        );
                    }
                }
                RowRef::Proc(_, pid) => {
                    paint_sel(ui, kit, rect, selected, r.hovered());
                    if let Some(pr) = c.procs.proc(*pid) {
                        widgets::text(
                            ui,
                            Pos2::new(rect.left() + 52.0, rect.center().y),
                            Align2::LEFT_CENTER,
                            &format!("{}  ·  {}", pr.name, pr.pid),
                            12.5,
                            400,
                            colour(p.muted),
                        );
                        let mut vals = vec![pct(pr.cpu), fsize(pr.mem), if net_ready { rate(pr.net) } else { "—".into() }];
                        if wide {
                            vals.push(rate(Some(pr.disk)));
                        }
                        for (k, v) in vals.iter().rev().enumerate() {
                            widgets::text(
                                ui,
                                Pos2::new(rect.right() - 10.0 - k as f32 * colw, rect.center().y),
                                Align2::RIGHT_CENTER,
                                v,
                                12.0,
                                400,
                                colour(p.muted),
                            );
                        }
                    }
                }
            }
            if r.clicked() {
                clicked = Some(i);
            }
            if selected {
                r.scroll_to_me(None);
            }
        }
    });
    if let Some(i) = clicked {
        c.sel = i;
    }
}

fn paint_sel(ui: &Ui, kit: &Kit, rect: Rect, selected: bool, hovered: bool) {
    let p = kit.palette;
    if selected {
        ui.painter().rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), arcade_link::design::radius::SM, colour(p.accent_soft));
        ui.painter().rect_filled(Rect::from_min_size(rect.min + Vec2::new(0.0, 6.0), Vec2::new(2.0, rect.height() - 12.0)), 1.0, colour(p.accent));
    } else if hovered {
        ui.painter().rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), arcade_link::design::radius::SM, colour(p.hover));
    }
}

fn details(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let p = kit.palette;
    let Some(g) = c.procs.selected_group(c.sel).cloned() else {
        return;
    };
    let kind = if g.kind == GroupKind::App { "App" } else { "Background" };
    super::apps::head(ui, kit, &g.name, &format!("{kind} · {} processes", g.pids.len()));
    ui.add_space(10.0);
    let hist: Vec<Point> = c.procs.hist.get(&g.key).map(|h| h.iter().copied().collect()).unwrap_or_default();
    let w = (ui.available_width() - 10.0) / 2.0;
    let graphs: [(&str, Box<dyn Fn(&Point) -> f32>, String, u32); 4] = [
        ("CPU", Box::new(|x: &Point| x.cpu), pct(g.cpu), kit.ink.accent),
        ("Memory", Box::new(|x: &Point| x.mem), fsize(g.mem), 0x2563EB),
        ("Network", Box::new(|x: &Point| x.net), rate(g.net), 0x0D9488),
        ("Disk", Box::new(|x: &Point| x.disk), rate(Some(g.disk)), 0x9333EA),
    ];
    for pair in graphs.chunks(2) {
        ui.horizontal(|ui| {
            for (label, f, now, col) in pair {
                ui.vertical(|ui| {
                    ui.set_width(w);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(*label).size(11.5).color(colour(p.muted)));
                        ui.label(egui::RichText::new(now).size(12.0).strong());
                    });
                    let (r, _) = ui.allocate_exact_size(Vec2::new(w, 46.0), Sense::hover());
                    ui.painter().rect_filled(r, 6.0, colour(p.sunken));
                    let vals: Vec<f32> = hist.iter().map(f.as_ref()).collect();
                    widgets::spark(ui, &vals, colour(*col), r.shrink(4.0));
                });
            }
        });
        ui.add_space(6.0);
    }
    ui.label(egui::RichText::new("Last 2 minutes").size(11.0).color(colour(p.faint)));
    ui.add_space(8.0);
    egui::ScrollArea::vertical().id_salt("proc-table").auto_shrink([false, false]).show(ui, |ui| {
        egui::Grid::new("procs").num_columns(4).striped(false).spacing([14.0, 4.0]).show(ui, |ui| {
            for h in ["Process", "PID", "CPU", "Memory"] {
                ui.label(egui::RichText::new(h).size(11.5).color(colour(p.muted)));
            }
            ui.end_row();
            for pid in &g.pids {
                if let Some(pr) = c.procs.proc(*pid) {
                    let orphan = g.orphans.contains(pid);
                    ui.label(egui::RichText::new(&pr.name).size(12.0).color(colour(if orphan { kit.ink.warn } else { p.text })));
                    ui.label(egui::RichText::new(pr.pid.to_string()).size(12.0).monospace());
                    ui.label(egui::RichText::new(pct(pr.cpu)).size(12.0));
                    ui.label(egui::RichText::new(fsize(pr.mem)).size(12.0));
                    ui.end_row();
                }
            }
        });
        if c.procs.last.as_ref().is_some_and(|s| !s.net_ready) {
            ui.add_space(8.0);
            kit.notice(ui, net_note(), Tone::Neutral);
        }
    });
    let _ = Page::Processes;
}

fn net_note() -> &'static str {
    if cfg!(windows) {
        "Per-app network needs the network sampler. Turn it on in Settings → Processes."
    } else {
        "Per-app network isn't available on this system."
    }
}
