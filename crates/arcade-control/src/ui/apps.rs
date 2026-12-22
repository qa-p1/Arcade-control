//! Apps: one list for installed and available apps, the live details pane,
//! the uninstall/install/update reviews (SPEC §4.1, §4.2), Updates and Discover.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use arcade_link::design::egui::colour;
use arcade_link::design::egui::components::{ButtonKind, Kit, Tone};
use control_core::model::{App, Available, Kind, SourceId, Update};
use control_core::plan::{Plan, Step};
use control_core::text::size as fsize;
use eframe::egui::{self, Key, Rect, Sense, Ui, Vec2};

use super::widgets::{self, Row};
use super::{take, ControlUi, Pane, ReviewKind, Shape};
use crate::store::Store;

pub enum Item {
    Installed(usize),
    Available(usize),
}

pub struct AvailGroup {
    pub name: String,
    pub options: Vec<Available>,
    pub pick: usize,
}

#[derive(Default)]
pub struct AppsView {
    pub items: Vec<Item>,
    key: Option<(String, bool, bool, u64, usize, bool)>,
    pub avail: Vec<AvailGroup>,
    found_q: String,
    pending: Option<(String, Instant)>,
    asked: String,
    pub search_errs: Vec<String>,
    detail_for: Option<(String, Instant)>,
    pub show_files: bool,
    /// Updates the user unticked (by `update_key`).
    pub skipped: std::collections::BTreeSet<String>,
    /// This run's snapshot choice on the Updates page; None follows Settings.
    pub snap_once: Option<bool>,
    /// The alias being typed: (app key, text).
    pub alias_edit: Option<(String, String)>,
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

impl AppsView {
    /// `learn`: order by what you use most (the apps popup); the full app's Installed list stays alphabetical.
    pub fn refresh(&mut self, store: &mut Store, q: &str, all: bool, discover: bool, learn: bool) {
        let q = q.trim();
        // Network searches: after 300 ms of no typing, 2+ characters.
        if q.chars().count() >= 2 && q != self.asked {
            match &self.pending {
                Some((p, at)) if p == q => {
                    if at.elapsed() >= Duration::from_millis(300) {
                        self.asked = q.to_string();
                        self.pending = None;
                        store.search(q);
                    }
                }
                _ => self.pending = Some((q.to_string(), Instant::now())),
            }
        } else if q.chars().count() < 2 {
            self.pending = None;
        }
        let key = (q.to_string(), all, discover, store.gen, self.avail.len() + self.found_q.len(), learn);
        if self.key.as_ref() == Some(&key) {
            return;
        }
        self.key = Some(key);
        self.items.clear();
        if !discover {
            let mut hits: Vec<(u32, usize)> = store
                .apps
                .iter()
                .enumerate()
                .filter(|(_, a)| all || (a.kind == Kind::App && !a.protected))
                .filter_map(|(i, a)| {
                    if q.is_empty() {
                        return Some((0, i));
                    }
                    let ids: Vec<&str> = a.records.iter().map(|r| r.id.as_str()).collect();
                    let mut f = vec![a.name.as_str(), a.description.as_str()];
                    f.extend(ids);
                    // Your alias for the app comes first ("ff" -> Firefox).
                    control_core::search::with_aliases(q, store.aliases.of(&a.key), &f).map(|s| (s, i))
                })
                .collect();
            // Best match first; then what you use most (frecency), then by name.
            let now = crate::now_ms();
            let used = |i: usize| if learn { store.frecency.score(&store.apps[i].key, now) } else { 0.0 };
            hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| used(b.1).total_cmp(&used(a.1))).then(a.1.cmp(&b.1)));
            self.items.extend(hits.into_iter().map(|(_, i)| Item::Installed(i)));
        }
        if !q.is_empty() && self.found_q == q {
            let installed: Vec<String> = store.apps.iter().flat_map(|a| a.records.iter().map(|r| norm(&r.id)).chain([norm(&a.name)])).collect();
            for (i, g) in self.avail.iter().enumerate() {
                if !installed.contains(&norm(&g.name)) && !g.options.iter().any(|o| installed.contains(&norm(&o.id))) {
                    self.items.push(Item::Available(i));
                }
            }
        }
    }

    /// Search results grouped into one row per app, sources in the recommended order.
    pub fn found(&mut self, q: String, found: Vec<Available>, errs: Vec<String>, store: &Store) {
        let mut groups: BTreeMap<String, AvailGroup> = BTreeMap::new();
        let mut order = Vec::new();
        for a in found {
            let k = norm(&a.name);
            if !groups.contains_key(&k) {
                order.push(k.clone());
            }
            groups.entry(k).or_insert_with(|| AvailGroup { name: a.name.clone(), options: Vec::new(), pick: 0 }).options.push(a);
        }
        let ql = norm(&q);
        let mut v: Vec<AvailGroup> = order.into_iter().filter_map(|k| groups.remove(&k)).collect();
        for g in &mut v {
            g.options.sort_by_key(|o| store.settings.source_rank(o.source));
        }
        // Exact names first, then by how good the name match is.
        v.sort_by_key(|g| {
            let n = norm(&g.name);
            (n != ql, !n.starts_with(&ql), control_core::search::score(&q, &g.name).map(|s| u32::MAX - s).unwrap_or(u32::MAX))
        });
        v.truncate(60);
        self.avail = v;
        self.found_q = q;
        self.search_errs = errs;
        self.key = None;
    }

    pub fn selected_available(&self, sel: usize) -> Option<&AvailGroup> {
        match self.items.get(sel) {
            Some(Item::Available(i)) => self.avail.get(*i),
            _ => None,
        }
    }

    pub fn selected_app<'a>(&self, store: &'a Store, sel: usize) -> Option<&'a App> {
        match self.items.get(sel) {
            Some(Item::Installed(i)) => store.apps.get(*i),
            _ => None,
        }
    }

    pub fn searching(&self) -> bool {
        self.pending.is_some() || (!self.asked.is_empty() && self.asked != self.found_q)
    }
}

pub fn keys(c: &mut ControlUi, ctx: &egui::Context) {
    let sel = c.sel;
    if take(ctx, true, false, Key::H) {
        c.show_all = !c.show_all;
    }
    if let Some(i) = match c.apps.items.get(sel) {
        Some(super::apps::Item::Available(i)) => Some(*i),
        _ => None,
    } {
        let g = &mut c.apps.avail[i];
        if take(ctx, false, false, Key::ArrowRight) && g.pick + 1 < g.options.len() {
            g.pick += 1;
        }
        if take(ctx, false, false, Key::ArrowLeft) && g.pick > 0 {
            g.pick -= 1;
        }
        if take(ctx, false, false, Key::Enter) {
            let a = g.options[g.pick].clone();
            c.review_install(a);
        }
        return;
    }
    let app = c.apps.selected_app(&c.store, sel).cloned();
    if take(ctx, false, false, Key::Enter) && app.is_some() {
        c.pane = Pane::Details;
        if let Some(a) = &app {
            c.store.used(&a.key);
        }
    }
    if take(ctx, false, false, Key::Tab) {
        if let Some(a) = &app {
            if !c.marks.remove(&a.key) {
                c.marks.insert(a.key.clone());
            }
            let n = c.apps.items.len();
            c.sel = (sel + 1).min(n.saturating_sub(1));
        }
    }
    if take(ctx, false, false, Key::Delete) || take(ctx, false, true, Key::Backspace) {
        let list: Vec<App> =
            if c.marks.is_empty() { app.clone().into_iter().collect() } else { c.store.apps.iter().filter(|a| c.marks.contains(&a.key)).cloned().collect() };
        c.review_remove(list);
    }
    if take(ctx, true, true, Key::U) {
        let ups = c.store.updates.updates.clone();
        c.review_update(ups);
    } else if take(ctx, true, false, Key::U) {
        let ups: Vec<Update> = if c.marks.is_empty() {
            app.as_ref().and_then(|a| c.store.update_for(a).cloned()).into_iter().collect()
        } else {
            c.store.apps.iter().filter(|a| c.marks.contains(&a.key)).filter_map(|a| c.store.update_for(a).cloned()).collect()
        };
        if ups.is_empty() {
            c.toast("No update for this app.", Tone::Neutral);
        }
        c.review_update(ups);
    }
    if take(ctx, true, false, Key::O) {
        if let Some(a) = &app {
            open_app(c, a);
        }
    }
    if take(ctx, true, false, Key::F) && matches!(c.pane, Pane::Details) {
        c.apps.show_files = !c.apps.show_files;
    }
}

/// Your short words for the app: chips with a remove button, and an inline editor (Enter adds, Escape cancels).
fn aliases(c: &mut ControlUi, ui: &mut Ui, kit: &Kit, app: &App) {
    if app.kind != Kind::App {
        return;
    }
    let p = kit.palette;
    let list = c.store.aliases.of(&app.key).to_vec();
    let mut remove = None;
    let mut start = false;
    ui.horizontal_wrapped(|ui| {
        // The same label column as the fields around it.
        ui.allocate_ui_with_layout(Vec2::new(108.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(108.0);
            ui.label(egui::RichText::new("Aliases").size(12.5).color(colour(p.muted)));
        });
        for a in &list {
            if widgets::pill(ui, kit, &format!("{a}  ×"), Tone::Neutral).on_hover_text("Remove this alias").clicked() {
                remove = Some(a.clone());
            }
        }
        match &mut c.apps.alias_edit {
            Some((key, draft)) if key == &app.key => {
                let r = ui.add(egui::TextEdit::singleline(draft).hint_text("A short word, e.g. ff").desired_width(140.0));
                r.request_focus();
            }
            _ => {
                let label = if list.is_empty() { "Add an alias…" } else { "Add…" };
                if kit
                    .button_state(ui, label, ButtonKind::Ghost, true, false, true)
                    .on_hover_text("Type this word in Control or Arcade Find to get this app first")
                    .clicked()
                {
                    start = true;
                }
            }
        }
    });
    if let Some(a) = remove {
        c.store.remove_alias(&app.key, &a);
    }
    if start {
        c.apps.alias_edit = Some((app.key.clone(), String::new()));
    }
}

/// Ctrl+O: the app's launcher (or its bundle/exe).
fn open_app(c: &mut ControlUi, a: &App) {
    match crate::exec::launch_app(a) {
        Ok(()) => {
            c.store.used(&a.key);
            c.close = true
        }
        Err(_) => c.toast(&format!("Couldn't open {}. It has no launcher Control knows about.", a.name), Tone::Warn),
    }
}

/// The full app's Installed head: totals and the source-size stacked bar.
pub fn installed_head(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let p = kit.palette;
    let mut by: BTreeMap<SourceId, (usize, u64)> = BTreeMap::new();
    for a in c.store.apps.iter().filter(|a| c.show_all || (a.kind == Kind::App && !a.protected)) {
        let e = by.entry(a.primary().source).or_default();
        e.0 += 1;
        e.1 += a.size().unwrap_or(0);
    }
    let total: u64 = by.values().map(|v| v.1).sum();
    let count: usize = by.values().map(|v| v.0).sum();
    ui.add_space(12.0);
    ui.horizontal(|ui| {
        ui.add_space(20.0);
        ui.label(egui::RichText::new("Installed").font(arcade_link::design::egui::font(arcade_link::design::text::TITLE_SM)).color(colour(p.text)));
        ui.label(egui::RichText::new(format!("{count} apps · {}", fsize(total))).size(12.5).color(colour(p.muted)));
    });
    ui.add_space(6.0);
    let (r, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 8.0), Sense::hover());
    let bar = Rect::from_min_max(egui::pos2(r.left() + 20.0, r.top()), egui::pos2(r.right() - 20.0, r.bottom()));
    ui.painter().rect_filled(bar, 4.0, colour(p.sunken));
    let mut x = bar.left();
    let mut parts: Vec<(SourceId, (usize, u64))> = by.into_iter().collect();
    parts.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
    for (s, (_, sz)) in &parts {
        if total == 0 {
            break;
        }
        let w = bar.width() * (*sz as f32 / total as f32);
        ui.painter().rect_filled(Rect::from_min_size(egui::pos2(x, bar.top()), Vec2::new(w, bar.height())), 0.0, widgets::source_colour(*s));
        x += w;
    }
    ui.add_space(4.0);
    egui::Frame::new().inner_margin(egui::Margin { left: 20, right: 20, top: 0, bottom: 0 }).show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            for (s, (n, sz)) in parts.iter().take(8) {
                // One allocation per entry, so the wrapped layout moves whole entries to the next line.
                let galley = ui.painter().layout_no_wrap(format!("{} {n} · {}", s.label(), fsize(*sz)), egui::FontId::proportional(11.5), colour(p.muted));
                let (r, _) = ui.allocate_exact_size(Vec2::new(12.0 + galley.size().x, galley.size().y.max(14.0)), Sense::hover());
                ui.painter().circle_filled(egui::pos2(r.left() + 4.0, r.center().y), 3.5, widgets::source_colour(*s));
                ui.painter().galley(egui::pos2(r.left() + 12.0, r.center().y - galley.size().y / 2.0), galley, colour(p.muted));
                ui.add_space(6.0);
            }
        })
    });
    ui.add_space(6.0);
    ui.painter().hline(ui.max_rect().x_range(), ui.cursor().top(), egui::Stroke::new(1.0, colour(p.line)));
}

/// The two panes: list left, details/review right.
pub fn body(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let full = ui.available_rect_before_wrap();
    let list_w = if c.shape == Shape::Full { (full.width() * 0.52).max(380.0) } else { 470.0 };
    let left = Rect::from_min_max(full.min, egui::pos2(full.left() + list_w, full.bottom()));
    let right = Rect::from_min_max(egui::pos2(left.right(), full.top()), full.max);
    ui.painter().vline(left.right(), full.y_range(), egui::Stroke::new(1.0, colour(kit.palette.line)));
    let mut lu = ui.new_child(egui::UiBuilder::new().max_rect(left.shrink2(Vec2::new(6.0, 4.0))));
    list(c, &mut lu, kit);
    let mut ru = ui.new_child(egui::UiBuilder::new().max_rect(right.shrink2(Vec2::new(18.0, 14.0))));
    right_pane(c, &mut ru, kit);
}

/// The one-card welcome on first run, or What's new once after a minor update, above the list while nothing is typed.
fn card(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    use control_core::onboarding::Card;
    let Some(card) = c.card else { return };
    if !c.query.is_empty() {
        return;
    }
    let p = kit.palette;
    let s = &c.store.settings.shortcuts;
    let platform = match control_core::settings::current_os() {
        "windows" => arcade_link::accelerator::Platform::Windows,
        "macos" => arcade_link::accelerator::Platform::Macos,
        _ => arcade_link::accelerator::Platform::Linux,
    };
    let shown = |a: &str| arcade_link::accelerator::display(a, platform).unwrap_or_else(|_| a.to_string());
    // Each line: an optional lead in the text colour, then the rest.
    let plain = |s: &str| (String::new(), s.to_string());
    let (title, lines): (String, Vec<(String, String)>) = match card {
        Card::Welcome => (
            "Welcome to Arcade Control".into(),
            vec![
                plain("Type to find any app you have, or one to install."),
                plain(&shortcuts_line(&shown(&s.apps), &shown(&s.processes))),
                plain(if crate::resident::SUPPORTED {
                    "Closing the window keeps Control in the tray; quit from its menu."
                } else {
                    "Enter shows details; Delete reviews an uninstall before anything changes."
                }),
            ],
        ),
        Card::WhatsNew => (format!("What's new in Control {}", control_core::onboarding::minor(crate::VERSION)), {
            let news = super::whats_new();
            // Two items leave room for what each one is; three are their titles.
            let room = news.len() < 3;
            news.into_iter().map(|n| (n.title, if room { n.text } else { String::new() })).collect()
        }),
    };
    let mut done = false;
    egui::Frame::new().fill(colour(p.sunken)).corner_radius(10).inner_margin(14).outer_margin(egui::Margin { left: 6, right: 6, top: 4, bottom: 8 }).show(
        ui,
        |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(&title).font(arcade_link::design::egui::font(arcade_link::design::text::HEADING)).color(colour(p.text)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    done = kit.button_state(ui, "Got it", ButtonKind::Default, true, false, true).clicked();
                });
            });
            ui.add_space(4.0);
            for (lead, rest) in &lines {
                let mut job = egui::text::LayoutJob::default();
                job.wrap.max_width = ui.available_width() - 18.0;
                let mut add = |s: &str, weight: u16, c: u32| {
                    job.append(s, 0.0, egui::TextFormat::simple(arcade_link::design::egui::font_weight(14.0, weight), colour(c)))
                };
                if !lead.is_empty() {
                    add(lead, 500, p.text);
                    if !rest.is_empty() {
                        add("  ", 400, p.muted);
                    }
                }
                add(rest, 400, p.muted);
                let text = ui.fonts_mut(|f| f.layout_job(job));
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    ui.label(egui::RichText::new("•").size(14.0).color(colour(p.faint)));
                    ui.label(text);
                });
            }
        },
    );
    if done {
        c.dismiss_card();
    }
}

fn list(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let p = kit.palette;
    card(c, ui, kit);
    if c.apps.items.is_empty() {
        ui.add_space(40.0);
        if c.store.apps.is_empty() && c.store.scanning > 0 {
            for _ in 0..6 {
                kit.skeleton_row(ui);
            }
        } else if c.apps.searching() {
            ui.vertical_centered(|ui| {
                ui.spinner();
                ui.label(egui::RichText::new("Searching sources…").color(colour(p.muted)));
            });
        } else {
            let msg = if c.query.is_empty() {
                "Type to find an app to install."
            } else {
                "No apps match. Check the spelling, or press Ctrl+H to include system packages."
            };
            kit.empty_state(ui, "search", "Nothing here", msg, |_| ());
        }
        return;
    }
    let rows = c.apps.items.len();
    let mut clicked = None;
    let mut dbl = None;
    let first_avail = c.apps.items.iter().position(|i| matches!(i, Item::Available(_)));
    egui::ScrollArea::vertical().auto_shrink([false, false]).show_rows(ui, 52.0, rows, |ui, range| {
        for i in range {
            if first_avail == Some(i) {
                widgets::caption(ui, kit, "Available");
            }
            let r = match &c.apps.items[i] {
                Item::Installed(ix) => {
                    let a = &c.store.apps[*ix];
                    let src = a.primary().source;
                    let up = c.store.update_for(a);
                    let running = c.procs.running(&a.key);
                    let badge = if a.protected { Some(("System", Tone::Warn)) } else { None };
                    let extra = if a.records.len() > 1 { format!(" +{}", a.records.len() - 1) } else { String::new() };
                    let chip_label = format!("{}{extra}", src.label());
                    let icon = c.textures.get(ui.ctx(), &c.store.icons, &a.key);
                    widgets::row(
                        ui,
                        kit,
                        &Row {
                            title: &a.name,
                            subtitle: if a.description.is_empty() { a.version() } else { &a.description },
                            badge,
                            chip: Some((widgets::source_colour(src), &chip_label)),
                            right: a.size().map(fsize).unwrap_or_default(),
                            right_prefix: up.map(|u| (format!("⟳ {} · ", u.to), colour(kit.ink.accent))),
                            running,
                            selected: i == c.sel,
                            marked: c.marks.contains(&a.key),
                            progress: None,
                            icon,
                        },
                        52.0,
                    )
                }
                Item::Available(gx) => {
                    let g = &c.apps.avail[*gx];
                    let o = &g.options[g.pick];
                    let icon = None;
                    let label = if g.options.len() > 1 {
                        format!("‹ {} › {}/{}", o.source.label(), g.pick + 1, g.options.len())
                    } else {
                        o.source.label().to_string()
                    };
                    widgets::row(
                        ui,
                        kit,
                        &Row {
                            title: &g.name,
                            subtitle: &o.description,
                            badge: Some(("Available", Tone::Accent)),
                            chip: Some((widgets::source_colour(o.source), &label)),
                            right: if o.version.is_empty() { o.size.map(fsize).unwrap_or_default() } else { o.version.clone() },
                            right_prefix: None,
                            running: false,
                            selected: i == c.sel,
                            marked: false,
                            progress: None,
                            icon,
                        },
                        52.0,
                    )
                }
            };
            if r.clicked() {
                clicked = Some(i);
            }
            if r.double_clicked() {
                dbl = Some(i);
            }
            if i == c.sel && c.follow_sel && c.apps.detail_for.as_ref().is_none_or(|(k, _)| k != &format!("{i}")) {
                r.scroll_to_me(None);
            }
        }
    });
    if let Some(i) = clicked {
        c.sel = i;
        if matches!(c.pane, Pane::Review(_)) {
            c.pane = Pane::Live;
        }
    }
    if dbl.is_some() {
        c.pane = Pane::Details;
        if let Some(key) = c.apps.selected_app(&c.store, c.sel).map(|a| a.key.clone()) {
            c.store.used(&key);
        }
    }
    if !c.apps.search_errs.is_empty() && !c.query.is_empty() {
        ui.label(egui::RichText::new(format!("Some sources didn't answer: {}", c.apps.search_errs.join("; "))).size(11.5).color(colour(kit.ink.warn)));
    }
}

fn right_pane(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    if let Pane::Log(id) = c.pane {
        log_pane(c, ui, kit, id);
        return;
    }
    if matches!(c.pane, Pane::Review(_)) {
        review_pane(c, ui, kit);
        return;
    }
    if let Some(g) = c.apps.selected_available(c.sel) {
        available_pane(ui, kit, g);
        return;
    }
    let Some(app) = c.apps.selected_app(&c.store, c.sel).cloned() else {
        return;
    };
    // Details load after the selection rests for 150 ms.
    let k = app.key.clone();
    match &c.apps.detail_for {
        Some((dk, at)) if dk == &k => {
            if at.elapsed() >= Duration::from_millis(150) {
                c.store.load_details(&app);
            } else {
                ui.ctx().request_repaint_after(Duration::from_millis(160));
            }
        }
        _ => c.apps.detail_for = Some((k, Instant::now())),
    }
    c.pages.want_for_details(&c.store);
    details_pane(c, ui, kit, &app);
}

pub fn head(ui: &mut Ui, kit: &Kit, name: &str, sub: &str, icon: Option<egui::TextureId>) {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(Vec2::splat(44.0), Sense::hover());
        widgets::app_tile(ui, r, name, 44.0, icon);
        ui.vertical(|ui| {
            ui.label(egui::RichText::new(name).font(arcade_link::design::egui::font(arcade_link::design::text::TITLE_SM)).color(colour(kit.palette.text)));
            ui.label(egui::RichText::new(sub).size(12.5).color(colour(kit.palette.muted)));
        });
    });
}

fn available_pane(ui: &mut Ui, kit: &Kit, g: &AvailGroup) {
    let o = &g.options[g.pick];
    head(ui, kit, &g.name, &format!("{} · {}", o.source.label(), o.version), None);
    ui.add_space(10.0);
    if !o.description.is_empty() {
        ui.label(egui::RichText::new(&o.description).size(13.0));
        ui.add_space(8.0);
    }
    widgets::caption(ui, kit, "Sources (← → to pick)");
    for (i, s) in g.options.iter().enumerate() {
        ui.horizontal(|ui| {
            let (d, _) = ui.allocate_exact_size(Vec2::splat(10.0), Sense::hover());
            ui.painter().circle_filled(d.center(), 3.5, widgets::source_colour(s.source));
            let t = format!("{} {}", s.source.label(), s.version);
            let rt = egui::RichText::new(t).size(12.5);
            ui.label(if i == g.pick { rt.strong().color(colour(kit.ink.accent)) } else { rt.color(colour(kit.palette.muted)) });
            if let Some(sz) = s.size {
                ui.label(egui::RichText::new(fsize(sz)).size(12.0).color(colour(kit.palette.faint)));
            }
        });
    }
    ui.add_space(12.0);
    if o.source == SourceId::Aur {
        kit.notice(ui, "AUR packages are built from user-submitted scripts. Enter shows the whole PKGBUILD before anything builds.", Tone::Warn);
    }
}

fn details_pane(c: &mut ControlUi, ui: &mut Ui, kit: &Kit, app: &App) {
    let p = kit.palette;
    let rec = app.primary();
    let sources: Vec<&str> = app.sources().iter().map(|s| s.label()).collect();
    let icon = c.textures.get(ui.ctx(), &c.store.icons, &app.key);
    head(ui, kit, &app.name, &format!("{} · {}", app.version(), sources.join(" + ")), icon);
    ui.add_space(8.0);
    ui.horizontal_wrapped(|ui| {
        if let Some(mem) = c.procs.app_mem(&app.key) {
            kit.badge(ui, &format!("Running · {}", fsize(mem)), Tone::Ok);
        }
        if let Some(u) = c.store.update_for(app) {
            kit.badge(ui, &format!("Update {}", u.to), Tone::Accent);
        }
        if rec.scope.as_deref() == Some("user") {
            kit.badge(ui, "User install", Tone::Neutral);
        }
        if app.protected {
            kit.badge(ui, "System package", Tone::Warn);
        }
        let problems = c.pages.problems_for(app);
        if problems > 0 {
            kit.badge(ui, &format!("{problems} recent problems"), Tone::Danger);
        }
    });
    ui.add_space(8.0);
    let focused = matches!(c.pane, Pane::Details);
    egui::ScrollArea::vertical().id_salt("app-details").auto_shrink([false, false]).show(ui, |ui| {
        if !app.description.is_empty() {
            ui.label(egui::RichText::new(&app.description).size(13.0).color(colour(p.text)));
            ui.add_space(6.0);
        }
        widgets::field(ui, kit, "Version", app.version(), false);
        if let Some(s) = app.size() {
            let data: u64 = match c.store.details.get(&app.key) {
                Some(Ok(d)) => d.data.iter().map(|x| x.1).sum(),
                _ => 0,
            };
            let t = if data > 0 { format!("{} + {} data", fsize(s), fsize(data)) } else { fsize(s) };
            widgets::field(ui, kit, "Size", &t, false);
        }
        if let Some(t) = rec.installed {
            widgets::field(ui, kit, "Installed", &super::widgets::date(t * 1000), false);
        }
        aliases(c, ui, kit, app);
        for r in &app.records {
            let what = match &r.scope {
                Some(s) => format!("{} ({s}) · {}", r.source.label(), r.id),
                None => format!("{} · {}", r.source.label(), r.id),
            };
            widgets::field(ui, kit, "Source", &what, false);
        }
        if let Some(pb) = &rec.publisher {
            widgets::field(ui, kit, "Publisher", pb, false);
        }
        if let Some(s) = c.pages.starts_at_login(app) {
            widgets::field(ui, kit, "Starts at login", if s { "Yes" } else { "No" }, false);
        }
        match c.store.details.get(&app.key).cloned() {
            None => {
                ui.add_space(6.0);
                kit.skeleton_row(ui);
            }
            Some(Err(e)) => {
                kit.notice(ui, &control_core::text::couldnt("read its details", &e, "Press Ctrl+Enter, then Escape, to try again."), Tone::Warn);
            }
            Some(Ok(d)) => {
                // "Installation" repeats the Source line and the chip above.
                for (k, v) in d.fields.iter().filter(|(k, v)| !v.trim().is_empty() && k.as_str() != "Installation") {
                    widgets::field(ui, kit, k, v, false);
                }
                if !d.depends.is_empty() {
                    widgets::field(ui, kit, "Depends on", &d.depends.join(", "), false);
                }
                if !d.required_by.is_empty() {
                    widgets::field(ui, kit, "Needed by", &d.required_by.join(", "), false);
                }
                if !d.data.is_empty() {
                    ui.add_space(6.0);
                    widgets::caption(ui, kit, "Data folders");
                    for (path, sz) in &d.data {
                        ui.horizontal(|ui| {
                            kit.path(ui, &path.display().to_string());
                            ui.label(egui::RichText::new(fsize(*sz)).size(12.0).color(colour(p.muted)));
                        });
                    }
                }
                if !d.launchers.is_empty() {
                    widgets::field(ui, kit, "Launchers", &d.launchers.iter().map(|l| l.display().to_string()).collect::<Vec<_>>().join("\n"), true);
                }
                if let Some(u) = &rec.uninstaller {
                    widgets::field(ui, kit, "Uninstaller", u, true);
                }
                if !d.permissions.is_empty() {
                    ui.add_space(8.0);
                    widgets::caption(ui, kit, "Permissions");
                    let flatpak = rec.source == SourceId::Flatpak;
                    let mut change = None;
                    kit.list(ui, |ui| {
                        for perm in &d.permissions {
                            let mut on = perm.granted;
                            if perm.changeable && flatpak {
                                if kit.switch_row(ui, &mut on, &perm.title, &perm.detail).changed() {
                                    change = Some((perm.id.clone(), on));
                                }
                            } else {
                                kit.row(ui, &perm.title, &perm.detail, |ui| {
                                    kit.badge(ui, if perm.granted { "Allowed" } else { "Off" }, if perm.granted { Tone::Ok } else { Tone::Neutral })
                                });
                            }
                        }
                    });
                    if let Some(n) = &d.permissions_note {
                        ui.label(egui::RichText::new(n).size(12.0).color(colour(p.muted)));
                    }
                    if flatpak {
                        const NEXT: &str = "Changes apply the next time the app starts.";
                        if d.permissions_note.as_deref() != Some(NEXT) {
                            ui.label(egui::RichText::new(NEXT).size(12.0).color(colour(p.muted)));
                        }
                        if kit.button_state(ui, "Reset permissions", ButtonKind::Ghost, true, false, true).clicked() {
                            let plan = Plan::new(format!("Reset permissions of {}", app.name))
                                .step(Step::Run { cmd: control_sources::linux::Flatpak::reset_cmd(&rec.id) });
                            c.submit(plan);
                            c.store.details.remove(&app.key);
                        }
                    }
                    if let Some((perm, on)) = change {
                        if let Some(cmd) = control_sources::linux::Flatpak::permission_cmd(&rec.id, &perm, on) {
                            let plan = Plan::new(format!("{} {} for {}", if on { "Allow" } else { "Block" }, perm, app.name)).step(Step::Run { cmd });
                            c.submit(plan);
                            c.store.details.remove(&app.key);
                        }
                    }
                }
                if focused && !d.files.is_empty() {
                    ui.add_space(6.0);
                    let n = if c.apps.show_files { d.files.len() } else { d.files.len().min(12) };
                    widgets::caption(ui, kit, &format!("Files ({}){}", d.files.len(), if c.apps.show_files { "" } else { " · Ctrl+F for all" }));
                    for f in d.files.iter().take(n) {
                        ui.label(egui::RichText::new(f.display().to_string()).monospace().size(11.5).color(colour(p.muted)));
                    }
                }
            }
        }
        // Recent problems (SPEC §4.7) with "Copy for an issue".
        let lines = c.pages.problem_lines(app);
        if !lines.is_empty() {
            ui.add_space(8.0);
            widgets::caption(ui, kit, "Recent problems");
            for l in lines.iter().take(5) {
                ui.label(egui::RichText::new(&l.message).size(12.0).color(colour(kit.ink.danger)));
            }
            if kit.button_state(ui, "Copy for an issue", ButtonKind::Ghost, true, false, true).clicked() {
                let refs: Vec<&control_system::logs::Line> = lines.iter().collect();
                let text = control_system::logs::for_issue(&app.name, app.version(), control_core::settings::current_os(), &refs);
                if arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text)).is_ok() {
                    c.toasts.push(arcade_link::design::egui::components::Toast::copied());
                }
            }
        }
        if !focused {
            ui.add_space(10.0);
            ui.label(egui::RichText::new("Enter for everything about it · Delete to uninstall").size(11.5).color(colour(p.faint)));
        }
    });
}

/// The review replaces the right pane (decision 13).
pub fn review_pane(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    let p = kit.palette;
    let Pane::Review(r) = &mut c.pane else { return };
    let mut confirm = false;
    let mut cancel = false;
    let mut toggle_data = false;
    ui.label(egui::RichText::new(&r.title).font(arcade_link::design::egui::font(arcade_link::design::text::TITLE_SM)).color(colour(p.text)));
    ui.add_space(6.0);
    if let ReviewKind::Quit { asked, force, .. } = &r.kind {
        super::procs::quit_review(ui, kit, *asked, *force);
        ui.add_space(12.0);
        kit.dialog_actions(ui, |ui| {
            if kit.button(ui, if *force { "Force quit ↵" } else { "Quit ↵" }, ButtonKind::Danger).clicked() {
                confirm = true;
            }
            if kit.button(ui, "Cancel Esc", ButtonKind::Default).clicked() {
                cancel = true;
            }
        });
    } else {
        match &r.plan {
            None => {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new("Checking what this would change (dry run)…").color(colour(p.muted)));
                });
            }
            Some(Err(e)) => {
                kit.notice(ui, &control_core::text::couldnt("prepare this", e, "Check the message, then try again."), Tone::Danger);
            }
            Some(Ok(plan)) => {
                let plan = plan.clone();
                egui::ScrollArea::vertical().id_salt("review").max_height(ui.available_height() - 60.0).show(ui, |ui| {
                    ui.label(egui::RichText::new(&plan.review.method).size(12.5).color(colour(p.muted)));
                    ui.add_space(8.0);
                    for w in &plan.review.warnings {
                        kit.notice(ui, w, Tone::Danger);
                    }
                    let fx = &plan.effects;
                    // name … size, sizes right-aligned, one line each.
                    let line = |ui: &mut Ui, name: &str, size: Option<String>, strong: bool| {
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
                        let size_w = size
                            .as_ref()
                            .map(|s| {
                                widgets::text(
                                    ui,
                                    egui::pos2(rect.right(), rect.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    s,
                                    12.5,
                                    if strong { 600 } else { 400 },
                                    colour(if strong { p.text } else { p.muted }),
                                )
                                .width()
                            })
                            .unwrap_or(0.0);
                        let n = widgets::fit(ui, name, 12.5, rect.width() - size_w - 16.0);
                        widgets::text(ui, rect.left_center(), egui::Align2::LEFT_CENTER, &n, 12.5, if strong { 600 } else { 400 }, colour(p.text));
                    };
                    let list = |ui: &mut Ui, label: &str, items: &[(String, Option<u64>)]| {
                        if items.is_empty() {
                            return;
                        }
                        widgets::caption(ui, kit, label);
                        for (n, s) in items {
                            line(ui, n, s.map(fsize), false);
                        }
                        ui.add_space(4.0);
                    };
                    list(ui, "Removes", &fx.removes);
                    list(ui, "Also removes (no longer needed)", &fx.also_removes);
                    list(ui, "Installs", &fx.installs);
                    if fx.freed != 0 {
                        let y = ui.cursor().top();
                        ui.painter().hline(ui.max_rect().x_range(), y, egui::Stroke::new(1.0, colour(p.line)));
                        ui.add_space(2.0);
                        line(ui, if fx.freed > 0 { "Frees" } else { "Uses" }, Some(fsize(fx.freed.unsigned_abs())), true);
                    }
                    if !fx.quits.is_empty() {
                        widgets::field(ui, kit, "Running", &format!("Quits {} first", fx.quits.join(", ")), false);
                    }
                    if let ReviewKind::Remove(_) = r.kind {
                        ui.add_space(6.0);
                        let mut d = r.data;
                        if kit.checkbox(ui, &mut d, "Also remove its data (D)").changed() {
                            toggle_data = true;
                        }
                        let home = std::env::var("HOME").unwrap_or_default();
                        egui::Frame::new().inner_margin(egui::Margin { left: 26, right: 0, top: 0, bottom: 0 }).show(ui, |ui| {
                            for (path, sz) in &fx.data {
                                let shown = path.display().to_string();
                                let shown = match shown.strip_prefix(&home) {
                                    Some(rest) if !home.is_empty() => format!("~{rest}"),
                                    _ => shown,
                                };
                                line(ui, &shown, Some(fsize(*sz)), false);
                            }
                            let note = match (r.data, fx.data.is_empty()) {
                                (true, _) => "Its data goes to the Trash; Activity can put it back.",
                                (false, true) => "Its settings and caches stay unless you tick this.",
                                (false, false) => "These stay unless you tick this.",
                            };
                            ui.label(egui::RichText::new(note).size(11.5).color(colour(p.faint)));
                        });
                    }
                    // AUR first install: the whole PKGBUILD; updates: the diff (decision 19).
                    if !plan.review.dry_run.is_empty() {
                        ui.add_space(6.0);
                        kit.disclosure(ui, "dry-run", "What the package manager said", |ui| {
                            ui.label(egui::RichText::new(&plan.review.dry_run).monospace().size(11.5));
                        });
                    }
                    for s in &plan.steps {
                        if let Step::Note { text } = s {
                            kit.notice(ui, text, Tone::Neutral);
                        }
                    }
                    if let Some(name) = &plan.review.confirm_name {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(format!("This is part of the system. Type {name} to remove it.")).size(12.5).color(colour(kit.ink.danger)),
                        );
                        let resp = kit.text_input(ui, &mut r.typed, name, None);
                        resp.request_focus();
                    }
                });
                // The buttons sit at the bottom of the pane, where Enter and Esc are expected.
                ui.add_space((ui.available_height() - 44.0).max(10.0));
                let ready = plan.review.confirm_name.as_ref().is_none_or(|n| r.typed.trim() == n);
                let label = if plan.title.starts_with("Uninstall") || plan.title.starts_with("Remove") {
                    "Uninstall ↵"
                } else if plan.title.starts_with("Install") {
                    "Install ↵"
                } else {
                    "Confirm ↵"
                };
                let kind = if plan.effects.freed > 0 || !plan.effects.removes.is_empty() { ButtonKind::Danger } else { ButtonKind::Primary };
                kit.dialog_actions(ui, |ui| {
                    if kit.button_state(ui, label, kind, ready, false, false).clicked() {
                        confirm = true;
                    }
                    if kit.button(ui, "Cancel Esc", ButtonKind::Default).clicked() {
                        cancel = true;
                    }
                    if kit.button_state(ui, "Copy details", ButtonKind::Ghost, true, false, false).clicked() {
                        let steps: Vec<String> = plan.steps.iter().map(control_core::jobs::step_label).collect();
                        let _ = arboard::Clipboard::new()
                            .and_then(|mut cb| cb.set_text(format!("{}\n{}\n\n{}", plan.title, steps.join("\n"), plan.review.dry_run)));
                    }
                });
            }
        }
    }
    if toggle_data {
        if let ReviewKind::Remove(apps) = &r.kind {
            r.data = !r.data;
            let (tag, apps, d) = (r.tag.clone(), apps.clone(), r.data);
            r.plan = None;
            c.store.plan_remove(&tag, &apps, d);
        }
    }
    if confirm {
        c.confirm();
    }
    if cancel {
        c.pane = Pane::Live;
    }
}

pub fn log_pane(c: &mut ControlUi, ui: &mut Ui, kit: &Kit, id: u64) {
    let Some(j) = c.jobs.iter().find(|j| j.id == id) else {
        c.pane = Pane::Live;
        return;
    };
    ui.label(egui::RichText::new(&j.title).font(arcade_link::design::egui::font(arcade_link::design::text::TITLE_SM)));
    ui.label(egui::RichText::new(&j.step).size(12.0).color(colour(kit.palette.muted)));
    ui.add_space(6.0);
    egui::Frame::new().fill(colour(kit.palette.sunken)).corner_radius(8.0).inner_margin(10.0).show(ui, |ui| {
        egui::ScrollArea::vertical().id_salt("job-log").stick_to_bottom(true).auto_shrink([false, false]).show(ui, |ui| {
            for l in &j.lines {
                ui.label(egui::RichText::new(l).monospace().size(11.5));
            }
        });
    });
}

/// Updates page (SPEC §4.2): grouped by source, all ticked, one elevation per family.
/// The key an update is ticked by.
pub fn update_key(u: &Update) -> String {
    format!("{}:{}", u.source.as_str(), u.id)
}

/// Updates that take effect only after a restart: kernels, firmware and
/// microcode, GPU drivers, the init system and the C library.
pub fn needs_restart(os: &str, id: &str) -> bool {
    if os != "linux" {
        return false;
    }
    let id = id.to_lowercase();
    let kernel = id == "linux"
        || (id.starts_with("linux-")
            && !["linux-api-headers", "linux-tools", "linux-docs"].iter().any(|x| id.starts_with(x))
            && !id.ends_with("-headers")
            && !id.ends_with("-docs"));
    kernel || id.starts_with("nvidia") || ["systemd", "glibc", "amd-ucode", "intel-ucode"].contains(&id.as_str())
}

/// Whether updating it asks for a password: Some(true) yes, Some(false) no,
/// None when it depends on how the app was installed.
pub fn asks_password(u: &Update) -> Option<bool> {
    match u.source {
        SourceId::Pacman | SourceId::Aur | SourceId::Snap | SourceId::Choco => Some(true),
        SourceId::Flatpak => Some(u.extra.get("installation").map(String::as_str) == Some("system")),
        SourceId::Winget | SourceId::Cask | SourceId::Registry => None,
        _ => Some(false),
    }
}

/// The ticked updates. pacman updates go together (no partial upgrades), so
/// one unticked pacman row skips them all.
pub fn ticked(ups: &[Update], skipped: &std::collections::BTreeSet<String>) -> Vec<Update> {
    let pacman_off = ups.iter().any(|u| u.source == SourceId::Pacman && skipped.contains(&update_key(u)));
    ups.iter().filter(|u| if u.source == SourceId::Pacman { !pacman_off } else { !skipped.contains(&update_key(u)) }).cloned().collect()
}

/// Ticks or unticks one update (all pacman updates together).
pub fn toggle_tick(ups: &[Update], skipped: &mut std::collections::BTreeSet<String>, u: &Update) {
    let on = ticked(ups, skipped).iter().any(|x| update_key(x) == update_key(u));
    let keys: Vec<String> =
        if u.source == SourceId::Pacman { ups.iter().filter(|x| x.source == SourceId::Pacman).map(update_key).collect() } else { vec![update_key(u)] };
    for k in keys {
        if on {
            skipped.insert(k);
        } else {
            skipped.remove(&k);
        }
    }
}

/// Whether the snapshot card starts ticked for these updates.
fn snapshot_default(c: &ControlUi, ups: &[Update]) -> bool {
    use control_core::settings::SnapshotPolicy;
    match c.store.settings.snapshots {
        SnapshotPolicy::Never => false,
        SnapshotPolicy::Always => true,
        SnapshotPolicy::CoreOnly => ups.iter().any(|u| is_core(c, u)),
    }
}

fn is_core(c: &ControlUi, u: &Update) -> bool {
    needs_restart(c.store.cx.os, &u.id) || c.store.protected.packages.iter().any(|p| p.matches(&u.id))
}

/// Ctrl+Shift+U: review every ticked update, with this run's snapshot choice.
pub fn review_ticked(c: &mut ControlUi) {
    use control_core::settings::SnapshotPolicy;
    let ups = ticked(&c.store.updates.updates, &c.apps.skipped);
    if ups.is_empty() {
        c.toast("Nothing is ticked. Space ticks the selected update.", Tone::Neutral);
        return;
    }
    let tool = c.pages.snap_tool.value.clone().flatten();
    let policy = match (tool, c.apps.snap_once) {
        (Some(_), Some(true)) => Some(SnapshotPolicy::Always),
        (Some(_), Some(false)) => Some(SnapshotPolicy::Never),
        _ => None,
    };
    c.review_update_with(ups, policy);
}

pub fn update_keys(c: &mut ControlUi, ctx: &egui::Context) {
    if take(ctx, true, true, Key::U) {
        review_ticked(c);
    }
    if take(ctx, false, false, Key::Space) {
        let ups = c.store.updates.updates.clone();
        if let Some(u) = ordered(&ups, &c.query).get(c.sel) {
            toggle_tick(&ups, &mut c.apps.skipped, u);
        }
    }
    if take(ctx, true, false, Key::R) {
        c.store.check_updates();
    }
    if take(ctx, false, false, Key::Enter) || take(ctx, true, false, Key::U) {
        if let Some(u) = ordered(&c.store.updates.updates, &c.query).get(c.sel).cloned() {
            c.review_update(vec![u]);
        }
    }
}

/// Updates in the order the page shows them (by source, then name), filtered by the search.
pub fn ordered(ups: &[Update], q: &str) -> Vec<Update> {
    let q = q.trim().to_lowercase();
    let mut v: Vec<Update> = ups.iter().filter(|u| q.is_empty() || u.name.to_lowercase().contains(&q) || u.id.to_lowercase().contains(&q)).cloned().collect();
    v.sort_by(|a, b| a.source.cmp(&b.source).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    v
}

pub fn updates(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    use super::page::{self, Btn, Card, Item, Lead};
    let p = kit.palette;
    if let Pane::Review(_) | Pane::Log(_) = c.pane {
        let mut ru = ui.new_child(egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap().shrink2(Vec2::new(24.0, 16.0))));
        if let Pane::Log(id) = c.pane {
            log_pane(c, &mut ru, kit, id);
        } else {
            review_pane(c, &mut ru, kit);
        }
        return;
    }
    c.pages.snap_tool.ensure(c.store.cx.clone(), control_system::snapshots::tool);
    let all = ordered(&c.store.updates.updates, "");
    let shown: Vec<(usize, Update)> = ordered(&all, &c.query).into_iter().enumerate().collect();
    let on = ticked(&all, &c.apps.skipped);
    let checking = c.store.checking;
    let checked = c.store.updates.checked_at;
    let sources: std::collections::BTreeSet<SourceId> = all.iter().map(|u| u.source).collect();
    let sub = if checking {
        "Checking every source…".to_string()
    } else if all.is_empty() {
        if checked > 0 {
            format!("Checked {}", widgets::when(checked))
        } else {
            "Not checked yet".into()
        }
    } else {
        format!(
            "{} update{} from {} source{} · checked {}",
            all.len(),
            if all.len() == 1 { "" } else { "s" },
            sources.len(),
            if sources.len() == 1 { "" } else { "s" },
            if checked > 0 { widgets::when(checked).to_lowercase() } else { "never".into() }
        )
    };
    let mut act: Option<Box<dyn FnOnce(&mut ControlUi)>> = None;
    let os = c.store.cx.os;
    page::scroll(ui, "updates", |ui| {
        page::head(ui, kit, "Updates", &sub, |ui| {
            let label = if on.len() == all.len() { "Update all".to_string() } else { format!("Update {} ticked", on.len()) };
            if page::btn(ui, kit, &label, Btn::Primary, Some("⌃⇧U"), !on.is_empty() && !checking, false).clicked() {
                act = Some(Box::new(review_ticked));
            }
            if page::btn(ui, kit, if checking { "Checking…" } else { "Check now" }, Btn::Default, Some("⌃R"), !checking, false).clicked() {
                act = Some(Box::new(|c: &mut ControlUi| c.store.check_updates()));
            }
        });
        for (s, e) in &c.store.updates.errors {
            kit.notice(ui, &format!("Couldn't check {}: {e}", s.label()), Tone::Warn);
        }
        if all.is_empty() {
            if !checking {
                kit.empty_state(
                    ui,
                    "check",
                    "Everything is up to date",
                    "Control checks once a day when that's on in Settings. Check now looks again.",
                    |_| (),
                );
            } else {
                for _ in 0..4 {
                    kit.skeleton_row(ui);
                }
            }
            return;
        }
        // This run's snapshot.
        if let Some(Some(tool)) = c.pages.snap_tool.value.clone() {
            let core: Vec<String> = on.iter().filter(|u| is_core(c, u)).map(|u| u.name.clone()).collect();
            let ticked_snap = c.apps.snap_once.unwrap_or_else(|| snapshot_default(c, &on));
            let title = match tool {
                control_system::snapshots::Tool::RestorePoint => "Create a restore point first".to_string(),
                control_system::snapshots::Tool::Tmutil => "Take a local Time Machine snapshot first".to_string(),
                t => format!("Take a {} snapshot first", t.label()),
            };
            let why = if core.is_empty() {
                "Nothing here touches the kernel or core packages, so it's off unless you tick it.".to_string()
            } else {
                format!(
                    "On because {} {} core part of the system. Roll back from Activity if something breaks.",
                    core.join(", "),
                    if core.len() == 1 { "is a" } else { "are" }
                )
            };
            let r = page::card(ui, kit, Card::Sunken, |ui| {
                ui.horizontal(|ui| {
                    let (b, r) = ui.allocate_exact_size(Vec2::new(24.0, 20.0), Sense::click());
                    page::paint_tick(ui, kit, b.left_center() + Vec2::new(8.0, 0.0), ticked_snap, true);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        page::strong(ui, kit, &title);
                        page::note(ui, kit, &why);
                    });
                    r
                })
                .inner
            });
            if r.clicked() {
                act = Some(Box::new(move |c: &mut ControlUi| c.apps.snap_once = Some(!ticked_snap)));
            }
        }
        let restart: Vec<String> = on.iter().filter(|u| needs_restart(os, &u.id)).map(|u| u.name.clone()).collect();
        if !restart.is_empty() {
            page::card(ui, kit, Card::Warn, |ui| {
                page::strong(ui, kit, "Restart needed after this update");
                page::note(ui, kit, &format!("{} takes effect after you restart. Control never restarts for you.", restart.join(", ")));
            });
        }
        let mut groups: Vec<(SourceId, Vec<(usize, Update)>)> = Vec::new();
        for (i, u) in shown {
            match groups.last_mut() {
                Some((s, l)) if *s == u.source => l.push((i, u)),
                _ => groups.push((u.source, vec![(i, u)])),
            }
        }
        for (s, list) in groups {
            let pw: Vec<Option<bool>> = list.iter().map(|(_, u)| asks_password(u)).collect();
            let how = if s == SourceId::Pacman {
                "updated together, so the system is never half-upgraded · one password prompt".to_string()
            } else if s == SourceId::Aur {
                "built from source · you see each diff before it builds · one password prompt".to_string()
            } else if pw.iter().all(|x| *x == Some(false)) {
                "no password needed".to_string()
            } else if pw.contains(&Some(true)) {
                "one password prompt".to_string()
            } else {
                "may ask for permission".to_string()
            };
            let note = format!("{} · {how}", list.len());
            page::group(ui, kit, Some((s.label(), &note)), |ui| {
                let n = list.len();
                for (k, (i, u)) in list.iter().enumerate() {
                    let app = c.store.apps.iter().find(|a| a.records.iter().any(|r| r.source == u.source && r.id == u.id));
                    let running = app.is_some_and(|a| c.procs.running(&a.key));
                    let size = app.and_then(|a| a.size()).map(fsize);
                    let mut sub = vec![(format!("{} → ", u.from), None), (u.to.clone(), Some(colour(kit.ink.accent)))];
                    if !u.id.eq_ignore_ascii_case(&u.name) {
                        sub.push((format!("  ·  {}", u.id), Some(colour(p.faint))));
                    }
                    let is_on = on.iter().any(|x| update_key(x) == update_key(u));
                    let it = Item {
                        tick: Some((is_on, true)),
                        lead: Lead::Tile(&u.name),
                        badge: needs_restart(os, &u.id).then_some(("Restart", Tone::Warn)),
                        sub,
                        right: size,
                        right_sub: running.then(|| ("Running · reopen it after".to_string(), colour(kit.ink.warn))),
                        selected: *i == c.sel,
                        last: k + 1 == n,
                        ..Item::new(&u.name)
                    };
                    let aur = u.source == SourceId::Aur;
                    let out = page::item(ui, kit, &it, if aur { 96.0 } else { 0.0 }, |ui| {
                        if page::btn(ui, kit, "Review diff", Btn::Default, None, true, true).clicked() {
                            let u = u.clone();
                            act = Some(Box::new(move |c: &mut ControlUi| c.review_update(vec![u])));
                        }
                    });
                    if out.tick.is_some_and(|t| t.clicked()) {
                        let (u, i) = (u.clone(), *i);
                        act = Some(Box::new(move |c: &mut ControlUi| {
                            let all = c.store.updates.updates.clone();
                            toggle_tick(&all, &mut c.apps.skipped, &u);
                            c.sel = i;
                        }));
                    } else if out.row.double_clicked() {
                        let u = u.clone();
                        act = Some(Box::new(move |c: &mut ControlUi| c.review_update(vec![u])));
                    } else if out.row.clicked() {
                        let i = *i;
                        act = Some(Box::new(move |c: &mut ControlUi| c.sel = i));
                    }
                    if *i == c.sel && c.follow_sel {
                        out.row.scroll_to_me(None);
                    }
                }
            });
        }
        let foot = match os {
            "windows" => "Apps only: Windows itself and drivers update through Windows Update.",
            "macos" => "Apps only: macOS itself updates through Software Update.",
            _ => "Space ticks or unticks · Enter reviews the selected update alone · nothing installs before you confirm the review.",
        };
        ui.label(egui::RichText::new(foot).size(12.0).color(colour(p.faint)));
    });
    if let Some(f) = act {
        f(c);
    }
}

#[cfg(test)]
mod update_tests {
    use super::*;

    fn up(s: SourceId, id: &str) -> Update {
        Update { source: s, id: id.into(), name: id.into(), from: "1".into(), to: "2".into(), extra: Default::default() }
    }

    #[test]
    fn restart_needed_for_kernels_and_drivers_only() {
        for id in ["linux", "linux-zen", "linux-cachyos", "linux-firmware", "nvidia-open-dkms", "systemd", "glibc", "amd-ucode"] {
            assert!(needs_restart("linux", id), "{id}");
        }
        for id in ["linux-api-headers", "linux-headers", "linux-zen-headers", "firefox", "mesa"] {
            assert!(!needs_restart("linux", id), "{id}");
        }
        assert!(!needs_restart("windows", "linux"));
    }

    #[test]
    fn pacman_updates_tick_together() {
        let ups = vec![
            up(SourceId::Pacman, "linux"),
            up(SourceId::Pacman, "firefox"),
            up(SourceId::Flatpak, "com.discordapp.Discord"),
            up(SourceId::Aur, "zen-browser-bin"),
        ];
        let mut skipped = std::collections::BTreeSet::new();
        assert_eq!(ticked(&ups, &skipped).len(), 4);
        // Unticking one pacman update unticks all of them: no partial upgrades.
        toggle_tick(&ups, &mut skipped, &ups[1]);
        let on: Vec<String> = ticked(&ups, &skipped).iter().map(|u| u.id.clone()).collect();
        assert_eq!(on, ["com.discordapp.Discord", "zen-browser-bin"]);
        toggle_tick(&ups, &mut skipped, &ups[0]);
        assert_eq!(ticked(&ups, &skipped).len(), 4);
        // Others go one by one.
        toggle_tick(&ups, &mut skipped, &ups[2]);
        assert_eq!(ticked(&ups, &skipped).len(), 3);
    }

    #[test]
    fn password_note_by_source() {
        let mut f = up(SourceId::Flatpak, "x");
        assert_eq!(asks_password(&f), Some(false));
        f.extra.insert("installation".into(), "system".into());
        assert_eq!(asks_password(&f), Some(true));
        assert_eq!(asks_password(&up(SourceId::Pacman, "x")), Some(true));
        assert_eq!(asks_password(&up(SourceId::Cargo, "x")), Some(false));
    }

    #[test]
    fn order_and_filter() {
        let ups = vec![up(SourceId::Flatpak, "b"), up(SourceId::Pacman, "z"), up(SourceId::Pacman, "a")];
        let ids: Vec<String> = ordered(&ups, "").iter().map(|u| u.id.clone()).collect();
        assert_eq!(ids, ["a", "z", "b"]);
        assert_eq!(ordered(&ups, "Z").len(), 1);
    }
}

/// The welcome card's shortcut line. A cleared shortcut (another app took it, SPEC 8.5) has no key to name.
fn shortcuts_line(apps: &str, processes: &str) -> String {
    match (apps.is_empty(), processes.is_empty()) {
        (false, false) => format!("{apps} opens your apps and {processes} what's running, from anywhere."),
        (false, true) => format!("{apps} opens your apps from anywhere; pick a key for what's running in Settings."),
        (true, false) => format!("{processes} shows what's running from anywhere; pick a key for your apps in Settings."),
        (true, true) => "Pick keys in Settings to open your apps and what's running from anywhere.".into(),
    }
}

#[cfg(test)]
mod welcome_tests {
    use super::shortcuts_line;

    #[test]
    fn a_cleared_shortcut_is_not_named() {
        assert_eq!(shortcuts_line("Super+U", "Shift+Super+U"), "Super+U opens your apps and Shift+Super+U what's running, from anywhere.");
        assert!(!shortcuts_line("", "Shift+Super+U").starts_with(' '));
        assert!(shortcuts_line("", "Shift+Super+U").contains("pick a key for your apps"));
        assert!(shortcuts_line("Super+U", "").contains("pick a key for what's running"));
        assert!(!shortcuts_line("", "").contains("  "));
    }
}
