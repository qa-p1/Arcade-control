//! The window: two popups and the full app in one viewport (SPEC §2), keys
//! (§3), the Escape ladder (UI-2), the jobs strip and toasts.

pub mod apps;
pub mod discover;
pub mod page;
pub mod pages;
pub mod procs;
pub mod widgets;

use std::collections::BTreeSet;
use std::sync::mpsc::Receiver;
use std::sync::Arc;
use std::time::{Duration, Instant};

use arcade_link::design::egui::colour;
use arcade_link::design::egui::components::{ButtonKind, Kit, Toast, Tone};
use arcade_link::design::{radius, size};
use control_core::activity::{self, Entry, Outcome};
use control_core::jobs::{Event as JobEvent, Queue};
use control_core::model::{App, Available, Update};
use control_core::plan::{Check, Plan, Step};
use eframe::egui::{self, Context, Event, Key, Pos2, Rect, Sense, Stroke, Vec2, ViewportCommand};
use serde_json::{json, Value};

use crate::cli::Popup;
use crate::link::UiCmd;
use crate::store::{Msg, Store};
use crate::theme;

pub const POPUP: Vec2 = Vec2::new(880.0, 540.0);
pub const FULL: Vec2 = Vec2::new(1180.0, 740.0);
pub const FULL_MIN: Vec2 = Vec2::new(720.0, 520.0);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Installed,
    Updates,
    Discover,
    Processes,
    Startup,
    Storage,
    Cleanup,
    SysInfo,
    Logs,
    Activity,
    Settings,
}

impl Page {
    pub const ALL: [Page; 11] = [
        Page::Installed,
        Page::Updates,
        Page::Discover,
        Page::Processes,
        Page::Startup,
        Page::Storage,
        Page::Cleanup,
        Page::SysInfo,
        Page::Logs,
        Page::Activity,
        Page::Settings,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Installed => "Installed",
            Page::Updates => "Updates",
            Page::Discover => "Discover",
            Page::Processes => "Processes",
            Page::Startup => "Startup and services",
            Page::Storage => "Storage",
            Page::Cleanup => "Cleanup",
            Page::SysInfo => "System info",
            Page::Logs => "Logs",
            Page::Activity => "Activity",
            Page::Settings => "Settings",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::Installed => "apps",
            Page::Updates => "updates",
            Page::Discover => "sparkle",
            Page::Processes => "engine",
            Page::Startup => "power",
            Page::Storage => "archive",
            Page::Cleanup => "trash",
            Page::SysInfo => "monitor",
            Page::Logs => "list",
            Page::Activity => "clock",
            Page::Settings => "settings",
        }
    }

    pub fn parse(s: &str) -> Option<Page> {
        if s.eq_ignore_ascii_case("services") {
            return Some(Page::Startup);
        }
        Page::ALL.into_iter().find(|p| p.slug().eq_ignore_ascii_case(s))
    }

    pub fn slug(self) -> &'static str {
        match self {
            Page::Installed => "apps",
            Page::Updates => "updates",
            Page::Discover => "discover",
            Page::Processes => "processes",
            Page::Startup => "startup",
            Page::Storage => "storage",
            Page::Cleanup => "cleanup",
            Page::SysInfo => "system",
            Page::Logs => "logs",
            Page::Activity => "activity",
            Page::Settings => "settings",
        }
    }

    /// Which popup a page shrinks back to.
    fn popup(self) -> Popup {
        if self == Page::Processes {
            Popup::Processes
        } else {
            Popup::Apps
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shape {
    Popup(Popup),
    Full,
}

/// What a review is about, so `D` can re-plan with data and Enter knows what to run.
pub enum ReviewKind {
    Remove(Vec<App>),
    Install(Available),
    Update(Vec<Update>),
    /// A ready plan (cleanup, Trash in Storage, services).
    Ready,
    Quit {
        pids: Vec<u32>,
        bundle: Option<String>,
        force: bool,
        asked: Option<Instant>,
    },
}

pub struct ReviewState {
    pub tag: String,
    pub title: String,
    pub kind: ReviewKind,
    pub plan: Option<Result<Plan, String>>,
    pub data: bool,
    pub typed: String,
}

pub enum Pane {
    /// Details of the selection, live (the list has the keys).
    Live,
    /// Enter: the details have the focus (Ctrl+F lists every file).
    Details,
    Review(Box<ReviewState>),
    Log(u64),
}

pub struct JobView {
    pub id: u64,
    pub title: String,
    pub plan: Plan,
    pub fraction: f32,
    pub step: String,
    pub lines: Vec<String>,
    pub result: Option<Result<(), String>>,
    pub started: i64,
    pub ended: Option<Instant>,
}

/// Up to three headlines of this version's CHANGELOG section, for the What's new card.
pub fn whats_new() -> Vec<control_core::onboarding::News> {
    control_core::onboarding::whats_new(include_str!("../../../../CHANGELOG.md"), crate::VERSION)
}

/// Link events (`app.installed`, …) go out through this.
pub type Emit = Arc<dyn Fn(&str, Value) + Send + Sync>;

pub struct ControlUi {
    pub store: Store,
    pub queue: Queue,
    job_events: Receiver<JobEvent>,
    pub jobs: Vec<JobView>,
    /// Control's sounds (Link SPEC §8.8), started on the first one.
    pub sounds: crate::sounds::Player,
    ui_rx: Receiver<UiCmd>,
    pub shape: Shape,
    pub page: Page,
    pub query: String,
    pub sel: usize,
    /// Scroll the selected row into view this frame. True only on the frame the
    /// selection (or the page, shape or search) changed: asking every frame pinned
    /// the list to the selected row, so the once-a-second repaint pulled the user's
    /// mouse-wheel scroll back (to the top, since the selection starts at row 0).
    pub follow_sel: bool,
    /// What `follow_sel` last followed: (page, shape, selected row, search).
    followed: Option<(Page, Shape, usize, String)>,
    pub marks: BTreeSet<String>,
    pub pane: Pane,
    pub show_all: bool,
    pub toasts: Vec<Toast>,
    /// The window should close (Escape at the end of the ladder, a hand-off toggle).
    pub close: bool,
    /// Quit the process after the window closes (Link quit, tray).
    pub quit: bool,
    /// Restart asked (tray, Link, `--restart`): close, let running jobs finish, then start a successor.
    pub restart: bool,
    /// The window was open when Restart was asked, so the successor opens it again.
    pub restart_show: bool,
    pub apps: apps::AppsView,
    pub procs: procs::ProcsView,
    pub pages: pages::PagesView,
    pub activity: activity::Log,
    emit: Option<Emit>,
    resized_to: Option<Shape>,
    pub opened_at: Option<Instant>,
    /// First frame painted after a show (for the R1 measurement).
    pub first_paint: Option<Duration>,
    /// The entrance running now (motion spec v2): the window opening, or Ctrl+Enter growing or shrinking it.
    pub motion: Option<crate::motion::Motion>,
    /// Link W0: one trim once the window has settled after each open.
    pub trimmed: bool,
    /// Hyprland without Lua: placed by runtime dispatch once the window has mapped.
    pub placed: bool,
    /// Windows: the shown window has taken the foreground.
    pub raised: bool,
    /// The pane a review or log returns to on Escape (UI-2: review → details → list).
    back_to_details: bool,
    /// What `--status` reports about the window (the desktop tests read it).
    pub status: std::sync::Arc<std::sync::Mutex<serde_json::Value>>,
    pub ctx: Option<Context>,
    /// App icon textures for this window.
    pub textures: crate::icons::Textures,
    /// PERF-3: shortcut-to-first-frame times of the last shows (kept across runs).
    pub first_frames: control_core::perf::FirstFrames,
    /// The welcome or What's new card showing above the apps list, if any.
    pub card: Option<control_core::onboarding::Card>,
    onboarding: control_core::onboarding::Onboarding,
}

impl ControlUi {
    pub fn new(store: Store, queue: Queue, job_events: Receiver<JobEvent>, ui_rx: Receiver<UiCmd>, emit: Option<Emit>) -> ControlUi {
        let activity = activity::Log::new(&store.dirs.activity());
        let _ = activity.prune(crate::now_ms());
        let first_frames = control_core::files::load(&store.dirs.first_frames()).into_inner();
        let mut onboarding: control_core::onboarding::Onboarding = control_core::files::load(&store.dirs.onboarding()).into_inner();
        let mut card = onboarding.begin(crate::VERSION, store.used_before);
        if card == Some(control_core::onboarding::Card::WhatsNew) && whats_new().is_empty() {
            // Nothing to tell for this version: settle it quietly.
            onboarding.dismiss(control_core::onboarding::Card::WhatsNew, crate::VERSION);
            card = None;
        }
        let _ = control_core::files::save(&store.dirs.onboarding(), &onboarding);
        let sounds = crate::sounds::Player::system(&store.settings.sound);
        ControlUi {
            store,
            queue,
            job_events,
            jobs: Vec::new(),
            sounds,
            ui_rx,
            shape: Shape::Popup(Popup::Apps),
            page: Page::Installed,
            query: String::new(),
            sel: 0,
            follow_sel: true,
            followed: None,
            marks: BTreeSet::new(),
            pane: Pane::Live,
            show_all: false,
            toasts: Vec::new(),
            close: false,
            quit: false,
            restart: false,
            restart_show: false,
            apps: apps::AppsView::default(),
            procs: procs::ProcsView::new(),
            pages: pages::PagesView::default(),
            activity,
            emit,
            resized_to: None,
            opened_at: None,
            first_paint: None,
            motion: None,
            trimmed: false,
            placed: false,
            raised: false,
            back_to_details: false,
            status: Default::default(),
            ctx: None,
            textures: Default::default(),
            first_frames,
            card,
            onboarding,
        }
    }

    /// Closes the welcome or What's new card for good.
    pub fn dismiss_card(&mut self) {
        if let Some(c) = self.card.take() {
            self.onboarding.dismiss(c, crate::VERSION);
            let _ = control_core::files::save(&self.store.dirs.onboarding(), &self.onboarding);
        }
    }

    /// Applies a command from a hand-off or Link. Returns false when the
    /// window should not be (re)opened for it.
    pub fn command(&mut self, c: UiCmd) -> bool {
        match c {
            UiCmd::Quit => {
                self.quit = true;
                self.close = true;
                false
            }
            UiCmd::Used(key) => {
                self.store.used(&key);
                false
            }
            UiCmd::ShortcutsChanged => {
                self.store.settings.shortcuts = crate::settings().shortcuts;
                false
            }
            UiCmd::SettingsChanged => {
                self.store.settings = crate::settings();
                self.sounds.set(&self.store.settings.sound);
                if let Some(ctx) = &self.ctx {
                    crate::theme::apply(ctx, &self.store.settings.theme);
                }
                false
            }
            UiCmd::Restart => {
                self.restart_show |= self.ctx.is_some() && !self.close;
                self.restart = true;
                self.close = true;
                false
            }
            UiCmd::Open => {
                self.shape = Shape::Full;
                self.go(Page::Installed);
                true
            }
            UiCmd::Toggle(p) => {
                if self.ctx.is_some() && self.shape == Shape::Popup(p) {
                    self.close = true;
                    return false;
                }
                self.open_popup(p);
                true
            }
            UiCmd::Show { page, query, path } => {
                match page.as_deref().and_then(Page::parse) {
                    Some(Page::Processes) => self.open_popup(Popup::Processes),
                    Some(Page::Installed) | None => self.open_popup(Popup::Apps),
                    Some(p) => {
                        self.go(p);
                        self.shape = Shape::Full;
                    }
                }
                if let Some(q) = query {
                    self.set_query(q);
                }
                if let Some(path) = path {
                    self.go(Page::Storage);
                    self.shape = Shape::Full;
                    self.pages.storage.open(&self.store, path);
                }
                true
            }
            UiCmd::Uninstall(name) => {
                self.open_popup(Popup::Apps);
                let n = name.to_lowercase();
                let hit =
                    self.store.apps.iter().find(|a| {
                        a.key.eq_ignore_ascii_case(&name) || a.name.to_lowercase() == n || a.records.iter().any(|r| r.id.eq_ignore_ascii_case(&name))
                    });
                match hit.cloned() {
                    Some(app) => {
                        self.set_query(app.name.clone());
                        self.review_remove(vec![app]);
                    }
                    None => {
                        self.set_query(name.clone());
                        self.toast(&format!("Couldn't find {name}. Check the name, then try again."), Tone::Warn);
                    }
                }
                true
            }
        }
    }

    pub fn open_popup(&mut self, p: Popup) {
        self.shape = Shape::Popup(p);
        self.page = if p == Popup::Processes { Page::Processes } else { Page::Installed };
        self.pane = Pane::Live;
        self.close = false;
        self.sel = 0;
        // A fresh show starts on the first row even if it was already selected.
        self.followed = None;
    }

    pub fn go(&mut self, p: Page) {
        if self.page != p {
            self.page = p;
            self.sel = 0;
            self.pane = Pane::Live;
            self.query.clear();
            self.pages.entered(p, &self.store);
        }
    }

    pub fn set_query(&mut self, q: String) {
        self.query = q;
        self.sel = 0;
    }

    pub fn toast(&mut self, msg: &str, tone: Tone) {
        self.toasts.push(Toast::new(msg, tone));
    }

    /// Opens the uninstall review for these apps (SPEC §4.1).
    pub fn review_remove(&mut self, apps: Vec<App>) {
        if apps.is_empty() {
            return;
        }
        for a in &apps {
            self.store.used(&a.key);
        }
        let title = if apps.len() == 1 { format!("Uninstall {}?", apps[0].name) } else { format!("Uninstall {} apps?", apps.len()) };
        let tag = format!("remove-{}", crate::now_ms());
        self.store.plan_remove(&tag, &apps, false);
        self.pane = Pane::Review(Box::new(ReviewState { tag, title, kind: ReviewKind::Remove(apps), plan: None, data: false, typed: String::new() }));
    }

    pub fn review_install(&mut self, a: Available) {
        let tag = format!("install-{}", crate::now_ms());
        let title = format!("Install {}?", a.name);
        self.store.plan_install(&tag, a.clone());
        self.pane = Pane::Review(Box::new(ReviewState { tag, title, kind: ReviewKind::Install(a), plan: None, data: false, typed: String::new() }));
    }

    pub fn review_update(&mut self, ups: Vec<Update>) {
        self.review_update_with(ups, None);
    }

    /// An update review with a snapshot choice for this run only.
    pub fn review_update_with(&mut self, ups: Vec<Update>, policy: Option<control_core::settings::SnapshotPolicy>) {
        if ups.is_empty() {
            return;
        }
        let tag = format!("update-{}", crate::now_ms());
        let title = if ups.len() == 1 { format!("Update {}?", ups[0].name) } else { format!("Update {} apps?", ups.len()) };
        self.store.plan_update(&tag, ups.clone(), policy);
        self.pane = Pane::Review(Box::new(ReviewState { tag, title, kind: ReviewKind::Update(ups), plan: None, data: false, typed: String::new() }));
    }

    /// A review for a plan that's already built.
    pub fn review_plan(&mut self, plan: Result<Plan, String>) {
        let title = plan.as_ref().map(|p| p.review.title.clone()).unwrap_or_else(|_| "Couldn't prepare this".into());
        self.pane =
            Pane::Review(Box::new(ReviewState { tag: String::new(), title, kind: ReviewKind::Ready, plan: Some(plan), data: false, typed: String::new() }));
    }

    /// Enter in a review: run it.
    pub fn confirm(&mut self) {
        let Pane::Review(r) = &mut self.pane else { return };
        if let ReviewKind::Quit { pids, bundle, force, asked } = &mut r.kind {
            let (p, b, f) = (pids.clone(), bundle.clone(), *force);
            *asked = Some(Instant::now());
            procs::quit(self, p, b, f);
            return;
        }
        let Some(Ok(plan)) = &r.plan else { return };
        if let Some(name) = &plan.review.confirm_name {
            if r.typed.trim() != name {
                return;
            }
        }
        let plan = plan.clone();
        self.pane = Pane::Live;
        self.marks.clear();
        self.submit(plan);
    }

    pub fn submit(&mut self, plan: Plan) -> u64 {
        let id = self.queue.submit(plan.clone());
        self.jobs.push(JobView {
            id,
            title: plan.title.clone(),
            plan,
            fraction: 0.0,
            step: "Waiting".into(),
            lines: Vec::new(),
            result: None,
            started: crate::now_ms(),
            ended: None,
        });
        id
    }

    pub fn running_jobs(&self) -> usize {
        self.jobs.iter().filter(|j| j.result.is_none()).count()
    }

    /// Drains job events, background results and hand-offs. Runs with or
    /// without a window.
    pub fn pump(&mut self) -> Vec<UiCmd> {
        while let Ok(e) = self.job_events.try_recv() {
            self.job_event(e);
        }
        for m in self.store.poll() {
            match m {
                Msg::Planned(tag, plan) => {
                    if let Pane::Review(r) = &mut self.pane {
                        if r.tag == tag {
                            r.plan = Some(plan);
                        }
                    }
                }
                Msg::Found(q, found, errs) => self.apps.found(q, found, errs, &self.store),
                Msg::ScanDone => self.verify_finished(),
                _ => {}
            }
        }
        self.procs.pump();
        self.pages.pump(&mut self.store);
        let mut out = Vec::new();
        while let Ok(c) = self.ui_rx.try_recv() {
            out.push(c);
        }
        out
    }

    fn job_event(&mut self, e: JobEvent) {
        match e {
            JobEvent::Queued { .. } => {}
            JobEvent::Started { id } => {
                if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                    j.step = "Starting".into();
                }
            }
            JobEvent::Line { id, text } => {
                if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                    j.lines.push(text);
                    if j.lines.len() > 5000 {
                        j.lines.drain(..1000);
                    }
                }
            }
            JobEvent::Progress { id, fraction, step } => {
                if let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) {
                    j.fraction = fraction;
                    j.step = step;
                }
            }
            JobEvent::Finished { id, result, cancelled } => {
                let Some(j) = self.jobs.iter_mut().find(|j| j.id == id) else { return };
                j.result = Some(result.clone());
                j.ended = Some(Instant::now());
                j.fraction = 1.0;
                let plan = j.plan.clone();
                let mut entry = Entry::new(&format!("job-{}-{id}", j.started), &j.title, kind_of(&plan), j.started);
                entry.finished = crate::now_ms();
                entry.log = j.lines.clone();
                entry.outcome = match (&result, cancelled) {
                    (_, true) => Outcome::Cancelled,
                    (Ok(()), _) => Outcome::Ok,
                    (Err(_), _) => Outcome::Failed,
                };
                entry.undo = undo_of(&plan, &entry.log);
                entry.summary = match &result {
                    Ok(()) => done_message(&plan),
                    Err(e) => e.clone(),
                };
                let _ = self.activity.append(&entry);
                crate::sounds::job_finished(&self.sounds, &plan.title, result.is_ok(), cancelled);
                match (&result, cancelled) {
                    (_, true) => self.toast(&format!("Stopped: {}", plan.title), Tone::Neutral),
                    (Ok(()), _) => self.toast(&entry.summary, Tone::Ok),
                    (Err(e), _) => {
                        self.toast(&control_core::text::couldnt(&lower_first(&plan.title), e, "See the log with Ctrl+L, then try again."), Tone::Danger)
                    }
                }
                if result.is_ok() {
                    self.emit_events(&plan);
                }
                if !plan.rescan.is_empty() {
                    self.store.rescan(&plan.rescan);
                    self.store.details.clear();
                }
                if plan.steps.iter().any(|s| matches!(s, Step::Run { .. } | Step::Elevated { .. })) && kind_of(&plan) != "process" {
                    self.store.check_updates();
                }
                self.pages.job_done(&plan, &self.store);
                notify_if_hidden(self.ctx.is_none(), &entry);
            }
        }
    }

    /// After a re-scan: say what's left if a removal didn't take everything.
    fn verify_finished(&mut self) {
        let mut left = Vec::new();
        for j in self.jobs.iter().filter(|j| j.result == Some(Ok(()))) {
            for s in &j.plan.steps {
                if let Step::Verify { checks } = s {
                    for c in checks {
                        if let Check::Gone { source, id } = c {
                            if self.store.records.get(source).is_some_and(|rs| rs.iter().any(|r| &r.id == id)) {
                                left.push(id.clone());
                            }
                        }
                    }
                }
            }
        }
        if !left.is_empty() {
            self.toast(&format!("Still installed: {}. Its uninstaller may need you to finish it.", left.join(", ")), Tone::Warn);
        }
        // Finished jobs leave the strip after the re-scan.
        self.jobs.retain(|j| j.result.is_none() || j.ended.is_some_and(|t| t.elapsed() < Duration::from_secs(8)));
    }

    fn emit_events(&self, plan: &Plan) {
        let Some(emit) = &self.emit else { return };
        for s in &plan.steps {
            let Step::Verify { checks } = s else { continue };
            for c in checks {
                let (event, source, id, version) = match c {
                    Check::Gone { source, id } => ("app.removed", source, id, None),
                    Check::Present { source, id, version } => {
                        (if plan.effects.installs.is_empty() { "app.updated" } else { "app.installed" }, source, id, version.clone())
                    }
                    Check::PathGone { .. } => continue,
                };
                let name = self
                    .store
                    .apps
                    .iter()
                    .flat_map(|a| a.records.iter())
                    .find(|r| r.source == *source && &r.id == id)
                    .map(|r| r.name.clone())
                    .unwrap_or_else(|| id.clone());
                emit(event, json!({"id": id, "name": name, "source": source.as_str(), "version": version}));
            }
        }
    }

    // ---- keys ------------------------------------------------------------

    fn keys(&mut self, ctx: &Context) {
        // A shortcut recorder that is listening owns every key: Escape cancels it (not Back), and a chord that is
        // also one of Control's own keys (Ctrl+1, Ctrl+Enter) is recorded instead of run.
        if self.pages.settings.recorder.recording || self.pages.settings.recorder_processes.recording {
            return;
        }
        // Typing an alias: Enter adds it, Escape cancels; nothing else takes keys meanwhile.
        if let Some((key, draft)) = self.apps.alias_edit.clone() {
            if take(ctx, false, false, Key::Escape) {
                self.apps.alias_edit = None;
            } else if take(ctx, false, false, Key::Enter) {
                self.apps.alias_edit = None;
                if !draft.trim().is_empty() {
                    match self.store.add_alias(&key, &draft) {
                        Ok(a) => self.toast(&format!("Type {a} to get this app first, here and in Arcade Find."), Tone::Ok),
                        Err(e) => self.toast(&e, Tone::Warn),
                    }
                }
            }
            return;
        }
        if take(ctx, true, false, Key::Enter) {
            self.grow_or_shrink(ctx);
        }
        if take(ctx, true, false, Key::L) {
            if let Some(j) = self.jobs.iter().rev().find(|j| j.result.is_none()).or(self.jobs.last()) {
                self.pane = Pane::Log(j.id);
            }
        }
        for (i, k) in [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9].into_iter().enumerate() {
            if take(ctx, true, false, k) {
                self.go(Page::ALL[i]);
                self.shape = Shape::Full;
            }
        }
        if take(ctx, false, false, Key::Escape) {
            self.escape();
        }
        if let Pane::Review(r) = &mut self.pane {
            // A review has the keys: Enter confirms, D toggles data.
            if take(ctx, false, false, Key::Enter) {
                self.confirm();
                return;
            }
            if r.plan.as_ref().and_then(|p| p.as_ref().ok()).is_some_and(|p| p.review.confirm_name.is_some()) {
                return;
            }
            if take(ctx, false, false, Key::D) {
                if let ReviewKind::Remove(apps) = &r.kind {
                    r.data = !r.data;
                    let (tag, apps, data) = (r.tag.clone(), apps.clone(), r.data);
                    r.plan = None;
                    self.store.plan_remove(&tag, &apps, data);
                }
            }
            // Typing doesn't search behind a review.
            ctx.input_mut(|i| i.events.retain(|e| !matches!(e, Event::Text(_))));
            return;
        }
        if self.page == Page::Discover {
            discover::keys(self, ctx);
            return;
        }
        let n = self.list_len();
        let page_rows = 8;
        let before = self.sel;
        let mut mv = |d: isize| {
            if n > 0 {
                self.sel = (self.sel as isize + d).clamp(0, n as isize - 1) as usize;
            }
        };
        if take(ctx, false, false, Key::ArrowDown) {
            mv(1);
        }
        if take(ctx, false, false, Key::ArrowUp) {
            mv(-1);
        }
        if take(ctx, false, false, Key::PageDown) {
            mv(page_rows);
        }
        if take(ctx, false, false, Key::PageUp) {
            mv(-page_rows);
        }
        if take(ctx, false, false, Key::Home) {
            mv(-(n as isize));
        }
        if take(ctx, false, false, Key::End) {
            mv(n as isize);
        }
        let up = self.sel < before;
        self.skip_captions(up);
        match self.page {
            Page::Installed => apps::keys(self, ctx),
            Page::Updates => apps::update_keys(self, ctx),
            Page::Processes => procs::keys(self, ctx),
            _ => pages::keys(self, ctx),
        }
    }

    /// Caption rows ("Background") are never selected.
    fn skip_captions(&mut self, up: bool) {
        if self.page != Page::Processes {
            return;
        }
        let cap = |rows: &[procs::RowRef], i: usize| matches!(rows.get(i), Some(procs::RowRef::Caption(_)));
        if !cap(&self.procs.rows, self.sel) {
            return;
        }
        let n = self.procs.rows.len();
        if up && self.sel > 0 {
            self.sel -= 1;
        } else if self.sel + 1 < n {
            self.sel += 1;
        } else if self.sel > 0 {
            self.sel -= 1;
        }
    }

    /// The window's state for `--status`.
    pub fn status_json(&self, visible: bool) -> serde_json::Value {
        let shape = match self.shape {
            Shape::Popup(Popup::Apps) => "apps",
            Shape::Popup(Popup::Processes) => "processes",
            Shape::Full => "full",
        };
        let pane = match &self.pane {
            Pane::Live => "live",
            Pane::Details => "details",
            Pane::Review(_) => "review",
            Pane::Log(_) => "log",
        };
        serde_json::json!({
            "visible": visible,
            "shape": shape,
            "page": self.page.slug(),
            "query": self.query,
            "pane": pane,
            "rows": self.list_len(),
            "selected": self.sel,
            "marks": self.marks.len(),
            "jobs": self.running_jobs(),
            "lineOpen": self.page == Page::Logs && self.pages.logs_open,
            "tray": crate::resident::tray_state(),
            "firstFrameMs": self.first_frames.json(),
            "card": self.card.map(|c| match c {
                control_core::onboarding::Card::Welcome => "welcome",
                control_core::onboarding::Card::WhatsNew => "whats-new",
            }),
            "shortcuts": {
                "apps": {"accelerator": self.store.settings.shortcuts.apps, "problem": crate::resident::problem("apps")},
                "processes": {"accelerator": self.store.settings.shortcuts.processes, "problem": crate::resident::problem("processes")},
            },
        })
    }

    fn list_len(&self) -> usize {
        match self.page {
            Page::Installed => self.apps.items.len(),
            Page::Discover => discover::cards(self).len(),
            Page::Updates => apps::ordered(&self.store.updates.updates, &self.query).len(),
            Page::Processes => self.procs.rows.len(),
            _ => self.pages.len(self.page),
        }
    }

    /// One step back (UI-2): review → details, details → list, clear search,
    /// clear marks, full → popup, then close.
    pub fn escape(&mut self) {
        match &self.pane {
            Pane::Review(_) | Pane::Log(_) if self.back_to_details => {
                self.pane = Pane::Details;
                return;
            }
            Pane::Review(_) | Pane::Log(_) | Pane::Details => {
                self.pane = Pane::Live;
                return;
            }
            Pane::Live => {}
        }
        if self.pages.escape(self.page) {
            return;
        }
        if !self.query.is_empty() {
            self.query.clear();
            self.sel = 0;
        } else if !self.marks.is_empty() {
            self.marks.clear();
        } else if self.shape == Shape::Full {
            self.shape = Shape::Popup(self.page.popup());
            self.page = if self.page.popup() == Popup::Processes { Page::Processes } else { Page::Installed };
        } else {
            self.close = true;
        }
    }

    fn grow_or_shrink(&mut self, _ctx: &Context) {
        self.shape = match self.shape {
            Shape::Popup(_) => Shape::Full,
            Shape::Full => {
                let p = self.page.popup();
                self.page = if p == Popup::Processes { Page::Processes } else { Page::Installed };
                Shape::Popup(p)
            }
        };
    }

    fn apply_shape(&mut self, ctx: &Context) {
        if self.resized_to == Some(self.shape) {
            return;
        }
        let (size, resizable) = match self.shape {
            Shape::Popup(_) => (POPUP, false),
            Shape::Full => (FULL, true),
        };
        ctx.send_viewport_cmd(ViewportCommand::Resizable(true));
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        ctx.send_viewport_cmd(ViewportCommand::MinInnerSize(if resizable { FULL_MIN } else { POPUP }));
        if !resizable {
            ctx.send_viewport_cmd(ViewportCommand::MaxInnerSize(POPUP));
        } else {
            ctx.send_viewport_cmd(ViewportCommand::MaxInnerSize(Vec2::splat(f32::INFINITY)));
        }
        ctx.send_viewport_cmd(ViewportCommand::Decorations(resizable));
        ctx.send_viewport_cmd(ViewportCommand::Title(title_of(self.shape).into()));
        if let Some(m) = ctx.input(|i| i.viewport().monitor_size) {
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::new(((m.x - size.x) / 2.0).max(0.0), ((m.y - size.y) / 2.0).max(0.0))));
        }
        self.resized_to = Some(self.shape);
    }

    /// The whole frame.
    pub fn frame(&mut self, ctx: &Context) {
        self.ctx = Some(ctx.clone());
        for c in self.pump() {
            self.command(c);
        }
        if self.resized_to != Some(self.shape) {
            let kind = if self.resized_to.is_none() { crate::motion::Kind::Open } else { crate::motion::Kind::Grow };
            self.motion = crate::motion::Motion::start(kind);
        }
        self.apply_shape(ctx);
        match self.pane {
            Pane::Details => self.back_to_details = true,
            Pane::Live => self.back_to_details = false,
            _ => {}
        }
        // The alias editor belongs to the app it was opened on.
        if let Some((k, _)) = &self.apps.alias_edit {
            let here = self.page == Page::Installed && matches!(self.pane, Pane::Live | Pane::Details);
            if !here || self.apps.selected_app(&self.store, self.sel).is_none_or(|a| &a.key != k) {
                self.apps.alias_edit = None;
            }
        }
        self.keys(ctx);
        let kit = theme::kit_ctx(ctx);
        let visible_procs = self.page == Page::Processes;
        self.procs.set_rate(if visible_procs { Duration::from_secs(1) } else { Duration::from_secs(5) });
        if self.page == Page::Installed || self.page == Page::Discover {
            let learn = self.shape == Shape::Popup(Popup::Apps);
            self.apps.refresh(&mut self.store, &self.query, self.show_all, self.page == Page::Discover, learn);
            if self.sel >= self.apps.items.len() {
                self.sel = self.apps.items.len().saturating_sub(1);
            }
        }
        // Kept current on every page: running dots in Apps and Updates use it.
        let pq = if visible_procs { self.query.clone() } else { self.procs.query.clone() };
        self.procs.refresh(&self.store, &pq);
        if visible_procs {
            if self.sel >= self.procs.rows.len() {
                self.sel = self.procs.rows.len().saturating_sub(1);
            }
            self.skip_captions(false);
        }
        self.follow_sel = !self
            .followed
            .as_ref()
            .is_some_and(|(page, shape, sel, query)| *page == self.page && *shape == self.shape && *sel == self.sel && *query == self.query);
        if self.follow_sel {
            self.followed = Some((self.page, self.shape, self.sel, self.query.clone()));
        }
        match self.shape {
            Shape::Popup(_) => self.popup(ctx, &kit),
            Shape::Full => self.full(ctx, &kit),
        }
        // Over the drawn frame, never before it: the first frame and input don't wait for motion.
        if let Some(m) = self.motion {
            if !m.paint(ctx, crate::motion::background(ctx)) {
                self.motion = None;
            }
        }
        self.toasts.retain(|t| t.show(ctx, &kit));
        if let (Some(at), None) = (self.opened_at, self.first_paint) {
            let took = at.elapsed();
            self.first_paint = Some(took);
            self.first_frames.record(took.as_millis().min(u128::from(u32::MAX)) as u32);
            let (path, ff) = (self.store.dirs.first_frames(), self.first_frames.clone());
            let _ = std::thread::Builder::new().name("control-perf".into()).spawn(move || control_core::files::save(&path, &ff));
            crate::motion::probe();
        }
        if !self.placed && self.first_paint.is_some() {
            self.placed = true;
            let size = if self.shape == Shape::Full { FULL } else { POPUP };
            std::thread::spawn(move || crate::hotkey::place(size.x, size.y));
        }
        // Opened by a shortcut or the tray: take the foreground (Windows would leave it behind the active app). eframe
        // shows the window after its first frame, so try on the following frames for up to two seconds.
        if cfg!(windows) && !self.raised && self.first_paint.is_some() {
            let waited = self.opened_at.map_or(Duration::MAX, |t| t.elapsed());
            self.raised = arcade_link::hotkeys::bring_to_front() || waited > Duration::from_secs(2);
            if std::env::var_os("ARCADE_CONTROL_DEBUG").is_some() && self.raised {
                eprintln!("arcade-control: raised after {} ms", waited.as_millis());
            }
            if !self.raised {
                ctx.request_repaint_after(Duration::from_millis(16));
            }
        }
        if !self.trimmed && self.opened_at.is_some_and(|t| t.elapsed() > Duration::from_secs(2)) {
            self.trimmed = true;
            arcade_link::runtime::trim();
        }
        // Live surfaces: the sampler wakes us; jobs wake us; a slow tick for clocks.
        ctx.request_repaint_after(Duration::from_millis(if self.running_jobs() > 0 { 250 } else { 1000 }));
        let st = self.status_json(!self.close);
        if let Ok(mut g) = self.status.lock() {
            *g = st;
        }
        if self.close {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    fn popup(&mut self, ctx: &Context, kit: &Kit) {
        let p = kit.palette;
        egui::TopBottomPanel::bottom("hints").exact_height(size::HINT_BAR).frame(egui::Frame::new().fill(colour(p.panel))).show(ctx, |ui| {
            let hints = self.hints();
            widgets::hints(ui, kit, &hints);
        });
        if !self.jobs.is_empty() {
            egui::TopBottomPanel::bottom("jobs").frame(egui::Frame::new().fill(colour(p.panel))).show(ctx, |ui| self.jobs_strip(ui, kit));
        }
        egui::TopBottomPanel::top("search")
            .exact_height(size::OVERLAY_SEARCH)
            .frame(egui::Frame::new().fill(colour(p.panel)))
            .show(ctx, |ui| self.search_bar(ui, kit));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(colour(p.panel))).show(ctx, |ui| self.body(ui, kit));
    }

    fn full(&mut self, ctx: &Context, kit: &Kit) {
        let p = kit.palette;
        self.sidebar(ctx, kit);
        egui::TopBottomPanel::bottom("hints").exact_height(size::HINT_BAR).frame(egui::Frame::new().fill(colour(p.panel))).show(ctx, |ui| {
            let hints = self.hints();
            widgets::hints(ui, kit, &hints);
        });
        if !self.jobs.is_empty() {
            egui::TopBottomPanel::bottom("jobs").frame(egui::Frame::new().fill(colour(p.panel))).show(ctx, |ui| self.jobs_strip(ui, kit));
        }
        egui::TopBottomPanel::top("search")
            .exact_height(size::OVERLAY_SEARCH)
            .frame(egui::Frame::new().fill(colour(p.panel)))
            .show(ctx, |ui| self.search_bar(ui, kit));
        egui::CentralPanel::default().frame(egui::Frame::new().fill(colour(p.panel))).show(ctx, |ui| {
            match self.page {
                Page::Installed => apps::installed_head(self, ui, kit),
                Page::Processes => procs::head(self, ui, kit),
                _ => {}
            }
            self.body(ui, kit)
        });
    }

    fn body(&mut self, ui: &mut egui::Ui, kit: &Kit) {
        match self.page {
            Page::Installed => apps::body(self, ui, kit),
            Page::Discover => discover::body(self, ui, kit),
            Page::Updates => apps::updates(self, ui, kit),
            Page::Processes => procs::body(self, ui, kit),
            _ => pages::body(self, ui, kit),
        }
    }

    fn search_bar(&mut self, ui: &mut egui::Ui, kit: &Kit) {
        let hint = match self.page {
            Page::Installed => "Search apps, or find new ones",
            Page::Discover => "Find apps to install",
            Page::Processes => "Search processes",
            Page::Storage => "Filter this folder",
            Page::Logs => "Filter the log",
            Page::Updates => "Search updates",
            Page::Startup => "Search startup items and services",
            Page::Cleanup => "Search what can be cleaned",
            Page::Activity => "Search what Control did",
            Page::Settings => "Search settings",
            // Nothing to filter here: typing starts an apps search.
            Page::SysInfo => "Search apps",
        };
        let mut q = self.query.clone();
        let review = matches!(self.pane, Pane::Review(_));
        let ups = self.store.updates.count;
        let scope = if self.page == Page::Processes {
            "Processes"
        } else if self.show_all {
            "Everything"
        } else {
            "Apps"
        };
        let mut toggle_all = false;
        let mut go_updates = false;
        let mut popup_switch = None;
        let r = widgets::search(ui, kit, &mut q, hint, |ui| {
            if ups > 0 && widgets::pill(ui, kit, &format!("⟳ {ups}"), Tone::Accent).on_hover_text("Updates (Ctrl+2)").clicked() {
                go_updates = true;
            }
            if self.store.scanning > 0 {
                ui.spinner();
            }
            if matches!(self.page, Page::Installed | Page::Processes) {
                let r = widgets::pill_chevron(ui, kit, scope);
                if r.clicked() {
                    if self.page == Page::Processes {
                        popup_switch = Some(Popup::Apps);
                    } else {
                        toggle_all = true;
                    }
                }
                r.on_hover_text(if self.page == Page::Processes { "Switch to apps" } else { "Ctrl+H shows command-line tools and system packages" });
            }
        });
        if !review && !self.pages.has_own_input(self.page) && self.apps.alias_edit.is_none() {
            r.request_focus();
        }
        if q != self.query {
            if self.page == Page::SysInfo {
                self.go(Page::Installed);
            }
            self.set_query(q);
        }
        if toggle_all {
            self.show_all = !self.show_all;
        }
        if go_updates {
            self.go(Page::Updates);
            self.shape = Shape::Full;
        }
        if let Some(p) = popup_switch {
            self.open_popup(p);
        }
    }

    fn hints(&self) -> Vec<(&'static str, &'static str)> {
        if let Pane::Review(r) = &self.pane {
            let mut h = vec![("↵", "Confirm"), ("Esc", "Back")];
            if matches!(r.kind, ReviewKind::Remove(_)) {
                h.insert(1, ("D", "Include data"));
            }
            return h;
        }
        if let Pane::Log(_) = self.pane {
            return vec![("Esc", "Back"), ("^↵", "Full app")];
        }
        let full = if self.shape == Shape::Full { "Popup" } else { "Full app" };
        let mut h: Vec<(&str, &str)> = match self.page {
            Page::Discover => vec![("←→↑↓", "Move"), ("↵", "Install"), ("Alt ←→", "Source"), ("⇥", "Category")],
            Page::Installed => {
                if self.apps.selected_available(self.sel).is_some() {
                    vec![("↵", "Install"), ("←→", "Source")]
                } else {
                    vec![("↵", "Details"), ("⌦", "Uninstall"), ("⇥", "Mark"), ("^U", "Update"), ("^O", "Open")]
                }
            }
            Page::Updates => vec![("Space", "Tick"), ("↵", "Review one"), ("^⇧U", "Update ticked"), ("^R", "Check")],
            Page::Processes => vec![("→←", "Expand"), ("⌦", "Quit"), ("⇧⌦", "Force quit"), ("^I", "App info"), ("^S", "Sort")],
            p => pages::hints(p),
        };
        h.push(("^↵", full));
        h.push(("Esc", if self.shape == Shape::Popup(Popup::Apps) || self.shape == Shape::Popup(Popup::Processes) { "Close" } else { "Back" }));
        h
    }

    fn jobs_strip(&mut self, ui: &mut egui::Ui, kit: &Kit) {
        let p = kit.palette;
        let rect = ui.max_rect();
        ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, colour(p.line)));
        ui.add_space(6.0);
        let shown: Vec<usize> = (0..self.jobs.len()).rev().take(2).collect();
        let more = self.jobs.len().saturating_sub(2);
        let mut cancel = None;
        let mut open_log = None;
        for i in shown.into_iter().rev() {
            let j = &self.jobs[i];
            ui.horizontal(|ui| {
                ui.add_space(12.0);
                let (r, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
                match &j.result {
                    None => {
                        ui.put(r, egui::Spinner::new().size(12.0));
                    }
                    Some(Ok(())) => kit.paint_icon(ui, "check", r.center(), colour(kit.ink.ok)),
                    Some(Err(_)) => kit.paint_icon(ui, "alert", r.center(), colour(kit.ink.danger)),
                }
                let title = egui::RichText::new(&j.title).size(12.5).color(colour(p.text));
                if ui.add(egui::Label::new(title).sense(Sense::click())).clicked() {
                    open_log = Some(j.id);
                }
                let (bar, _) = ui.allocate_exact_size(Vec2::new(160.0, 4.0), Sense::hover());
                ui.painter().rect_filled(bar, 2.0, colour(p.sunken));
                ui.painter().rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * j.fraction.clamp(0.0, 1.0), 4.0)), 2.0, colour(p.accent));
                ui.label(egui::RichText::new(&j.step).size(11.5).color(colour(p.muted)));
                if j.result.is_none() {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add_space(12.0);
                        if kit.button_state(ui, "Stop", ButtonKind::Ghost, true, false, true).clicked() {
                            cancel = Some(j.id);
                        }
                    });
                }
            });
        }
        ui.horizontal(|ui| {
            ui.add_space(40.0);
            let mut s = String::new();
            if more > 0 {
                s.push_str(&format!("+{more} more · "));
            }
            s.push_str(if cfg!(target_os = "macos") { "^L Log · Esc keeps them running" } else { "Ctrl+L Log · Esc keeps them running" });
            ui.label(egui::RichText::new(s).size(11.5).color(colour(p.faint)));
        });
        ui.add_space(4.0);
        if let Some(id) = cancel {
            self.queue.cancel(id);
        }
        if let Some(id) = open_log {
            self.pane = Pane::Log(id);
        }
    }

    /// The window shell sidebar (STANDARD §6) with the mockup's groups.
    fn sidebar(&mut self, ctx: &Context, kit: &Kit) {
        let p = kit.palette;
        let collapsed = ctx.content_rect().width() < size::COLLAPSE_BELOW;
        let width = if collapsed { size::SIDEBAR_COLLAPSED } else { size::SIDEBAR };
        let frame = egui::Frame::new().fill(colour(p.bg)).inner_margin(egui::Margin { left: 12, right: 12, top: 16, bottom: 14 });
        let mut go = None;
        egui::SidePanel::left("control-sidebar").exact_width(width).resizable(false).frame(frame).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let (tile, _) = ui.allocate_exact_size(Vec2::splat(size::TILE_SM), Sense::hover());
                ui.painter().rect_filled(tile, radius::TILE_SM, colour(p.accent));
                kit.paint_icon(ui, "wrench", tile.center(), colour(p.accent_text));
                if !collapsed {
                    ui.label(egui::RichText::new(crate::NAME).font(arcade_link::design::egui::font(arcade_link::design::text::HEADING)).strong());
                }
            });
            ui.add_space(18.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            let groups: [(&str, &[Page]); 3] = [
                ("Software", &[Page::Installed, Page::Updates, Page::Discover]),
                ("System", &[Page::Processes, Page::Startup, Page::Storage, Page::Cleanup, Page::SysInfo, Page::Logs]),
                ("", &[Page::Activity, Page::Settings]),
            ];
            for (g, pages) in groups {
                if !collapsed {
                    if g.is_empty() {
                        ui.add_space(10.0);
                    } else {
                        ui.add_space(8.0);
                        ui.horizontal(|ui| {
                            ui.add_space(10.0);
                            ui.label(egui::RichText::new(g).size(11.5).color(colour(p.faint)));
                        });
                        ui.add_space(2.0);
                    }
                }
                for &pg in pages {
                    let active = pg == self.page;
                    let (rect, r) = ui.allocate_exact_size(Vec2::new(ui.available_width(), size::NAV), Sense::click());
                    if r.clicked() {
                        go = Some(pg);
                    }
                    if active {
                        ui.painter().rect(rect, radius::SM, colour(p.panel), Stroke::new(1.0, colour(p.line)), egui::StrokeKind::Inside);
                    } else if r.hovered() {
                        ui.painter().rect_filled(rect, radius::SM, colour(p.hover));
                    }
                    let fg = if active || r.hovered() { p.text } else { p.muted };
                    let ix = if collapsed { rect.center().x } else { rect.left() + 18.0 };
                    kit.paint_icon(ui, pg.icon(), Pos2::new(ix, rect.center().y), colour(if active { kit.ink.accent } else { fg }));
                    if !collapsed {
                        widgets::text(ui, Pos2::new(rect.left() + 36.0, rect.center().y), egui::Align2::LEFT_CENTER, pg.label(), 13.0, 500, colour(fg));
                        let count = match pg {
                            Page::Updates if self.store.updates.count > 0 => Some(self.store.updates.count),
                            _ => None,
                        };
                        if let Some(c) = count {
                            let g = ui.fonts_mut(|f| f.layout_no_wrap(c.to_string(), arcade_link::design::egui::font_weight(11.5, 600), colour(p.accent_text)));
                            let pill = Rect::from_min_max(
                                Pos2::new(rect.right() - 8.0 - (g.size().x + 12.0).max(18.0), rect.center().y - 9.0),
                                Pos2::new(rect.right() - 8.0, rect.center().y + 9.0),
                            );
                            ui.painter().rect_filled(pill, radius::PILL, colour(p.accent));
                            ui.painter().galley(pill.center() - g.size() * 0.5, g, colour(p.accent_text));
                        }
                    }
                    let name = match pg {
                        Page::Updates if self.store.updates.count > 0 => format!("{}, {} waiting", pg.label(), self.store.updates.count),
                        _ => pg.label().to_string(),
                    };
                    widgets::named_on(&r, egui::WidgetType::SelectableLabel, active, &name);
                    if collapsed {
                        r.on_hover_text(pg.label());
                    }
                }
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        egui::RichText::new(if collapsed { crate::VERSION.to_string() } else { format!("Version {}", crate::VERSION) })
                            .size(11.5)
                            .color(colour(p.muted)),
                    );
                });
            });
        });
        if let Some(pg) = go {
            self.go(pg);
        }
    }
}

/// "Uninstall Discord" in the middle of a sentence: "uninstall Discord" (the app keeps its capital).
fn lower_first(s: &str) -> String {
    let mut c = s.chars();
    c.next().map(|f| f.to_lowercase().chain(c).collect()).unwrap_or_default()
}

fn kind_of(plan: &Plan) -> &'static str {
    let t = plan.title.to_lowercase();
    if t.starts_with("uninstall") || t.starts_with("remove") {
        "uninstall"
    } else if t.starts_with("install") {
        "install"
    } else if t.starts_with("update") {
        "update"
    } else if t.starts_with("clean") {
        "cleanup"
    } else if t.contains("quit") {
        "process"
    } else {
        "change"
    }
}

fn undo_of(plan: &Plan, log: &[String]) -> Option<activity::Undo> {
    for s in &plan.steps {
        if let Step::Trash { paths } = s {
            return Some(activity::Undo::Trash { paths: paths.clone() });
        }
    }
    // A snapshot taken first: Roll back offers it. snapper's number comes from the job's log.
    use control_core::ops::Op;
    plan.ops().into_iter().find_map(|op| match op {
        Op::SnapperCreate { .. } => log
            .iter()
            .find_map(|l| l.strip_prefix("Snapshot ").and_then(|r| r.strip_suffix(" taken (pre)")))
            .map(|n| activity::Undo::Snapshot { tool: "snapper".into(), id: n.trim().to_string() }),
        Op::TimeshiftCreate { .. } => Some(activity::Undo::Snapshot { tool: "timeshift".into(), id: String::new() }),
        Op::Checkpoint { .. } => Some(activity::Undo::Snapshot { tool: "restore-point".into(), id: String::new() }),
        Op::TmutilSnapshot => Some(activity::Undo::Snapshot { tool: "tmutil".into(), id: String::new() }),
        _ => None,
    })
}

/// "Uninstalled Discord. Freed 1.5 GB." (SPEC §4.1).
pub fn done_message(plan: &Plan) -> String {
    let t = &plan.title;
    let past = if let Some(r) = t.strip_prefix("Uninstall ") {
        format!("Uninstalled {r}.")
    } else if let Some(r) = t.strip_prefix("Install ") {
        format!("Installed {r}.")
    } else if let Some(r) = t.strip_prefix("Update ") {
        format!("Updated {r}.")
    } else {
        format!("Done: {t}.")
    };
    if plan.effects.freed > 0 {
        format!("{past} Freed {}.", control_core::text::size(plan.effects.freed as u64))
    } else {
        past
    }
}

/// Decision 14: a notification when a job ends while the window is closed.
fn notify_if_hidden(hidden: bool, e: &Entry) {
    if !hidden {
        return;
    }
    let _ = std::thread::Builder::new().name("control-notify".into()).spawn({
        let (title, body) = (crate::NAME.to_string(), e.summary.clone());
        move || {
            let _ = notify_rust::Notification::new().appname(crate::NAME).summary(&title).body(&body).show();
        }
    });
}

/// The window title per shape. Popups carry their own (Hyprland's runtime window rule floats and sizes them by it).
pub fn title_of(shape: Shape) -> &'static str {
    match shape {
        Shape::Popup(Popup::Apps) => "Arcade Control · Apps",
        Shape::Popup(Popup::Processes) => "Arcade Control · Processes",
        Shape::Full => crate::NAME,
    }
}

/// Removes one key press (Ctrl matches Ctrl or ⌘).
pub fn take(ctx: &Context, ctrl: bool, shift: bool, key: Key) -> bool {
    ctx.input_mut(|i| {
        let mut hit = false;
        i.events.retain(|e| match e {
            Event::Key { key: k, pressed: true, modifiers: m, .. } if !hit && *k == key && (m.ctrl || m.command) == ctrl && m.shift == shift && !m.alt => {
                hit = true;
                false
            }
            _ => true,
        });
        hit
    })
}

/// The eframe app: wraps the state so it survives the window (jobs keep running).
pub struct Window {
    pub slot: std::rc::Rc<std::cell::RefCell<Option<ControlUi>>>,
    pub ui: Option<ControlUi>,
}

impl eframe::App for Window {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if let Some(ui) = &mut self.ui {
            ui.frame(ctx);
        }
    }

    fn clear_color(&self, v: &egui::Visuals) -> [f32; 4] {
        v.panel_fill.to_normalized_gamma_f32()
    }
}

impl Drop for Window {
    fn drop(&mut self) {
        if let Some(mut ui) = self.ui.take() {
            ui.ctx = None;
            ui.resized_to = None;
            ui.procs.stop();
            *self.slot.borrow_mut() = Some(ui);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_title_inside_a_sentence_keeps_the_apps_own_capitals() {
        assert_eq!(lower_first("Uninstall Visual Studio Code"), "uninstall Visual Studio Code");
        assert_eq!(lower_first(""), "");
    }
}
