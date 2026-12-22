//! Discover: browse apps by category from the AppStream catalogs already on
//! disk (plus well-known apps on every OS), or search every source at once.
//! One card per app with every source that has it, recommended source first.

use std::collections::{BTreeSet, HashMap};

use arcade_link::design::egui::components::{Kit, Tone};
use arcade_link::design::egui::{colour, font_weight};
use arcade_link::design::radius;
use control_core::model::{Available, SourceId};
use control_sources::catalog::{Category, Entry};
use eframe::egui::{self, Align2, Key, Modifiers, Pos2, Rect, Sense, Stroke, StrokeKind, Ui, Vec2};

use super::page::{self, Btn};
use super::pages::Loader;
use super::widgets;
use super::{ControlUi, Pane};

/// Cards shown at once while browsing; typing narrows the rest.
const SHOWN: usize = 120;
const CARD_W: f32 = 264.0;
/// With a line of sources, and without one (no catalog on this system lists any of the cards).
const CARD_H: f32 = 108.0;
const CARD_H_PLAIN: f32 = 80.0;
const GAP: f32 = 12.0;

#[derive(Default)]
pub struct DiscoverView {
    pub catalog: Loader<Vec<Entry>>,
    /// None: the well-known apps ("Popular").
    pub cat: Option<Category>,
    /// The picked source per card, by name.
    picks: HashMap<String, usize>,
    pub cols: usize,
}

/// One card.
pub struct Card {
    pub name: String,
    pub summary: String,
    pub offers: Vec<Available>,
    pub pick: usize,
    pub installed: bool,
    pub verified: bool,
}

fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).collect::<String>().to_lowercase()
}

fn installed_keys(c: &ControlUi) -> BTreeSet<String> {
    c.store.apps.iter().flat_map(|a| a.records.iter().map(|r| norm(&r.id)).chain([norm(&a.name)])).collect()
}

/// The cards for the current view (browse or search), in display order.
pub fn cards(c: &ControlUi) -> Vec<Card> {
    let inst = installed_keys(c);
    let rank = |o: &Available| c.store.settings.source_rank(o.source);
    if !c.query.trim().is_empty() {
        return c
            .apps
            .items
            .iter()
            .filter_map(|i| match i {
                super::apps::Item::Available(gx) => c.apps.avail.get(*gx),
                _ => None,
            })
            .map(|g| Card {
                name: g.name.clone(),
                summary: g.options.first().map(|o| o.description.clone()).unwrap_or_default(),
                offers: g.options.clone(),
                pick: g.pick,
                installed: false,
                verified: false,
            })
            .collect();
    }
    let Some(all) = &c.pages.discover.catalog.value else { return Vec::new() };
    all.iter()
        .filter(|e| match c.pages.discover.cat {
            None => e.rank.is_some(),
            Some(cat) => e.categories.contains(&cat),
        })
        .take(SHOWN)
        .map(|e| {
            let mut offers = e.offers.clone();
            offers.sort_by_key(rank);
            Card {
                name: e.name.clone(),
                summary: e.summary.clone(),
                installed: inst.contains(&norm(&e.name)) || offers.iter().any(|o| inst.contains(&norm(&o.id))),
                pick: c.pages.discover.picks.get(&e.name).copied().unwrap_or(0).min(offers.len().saturating_sub(1)),
                offers,
                verified: e.verified,
            }
        })
        .collect()
}

fn categories(c: &ControlUi) -> Vec<(Category, usize)> {
    let Some(all) = &c.pages.discover.catalog.value else { return Vec::new() };
    Category::ALL.iter().map(|cat| (*cat, all.iter().filter(|e| e.categories.contains(cat)).count())).filter(|(_, n)| *n > 0).collect()
}

fn set_pick(c: &mut ControlUi, card: &Card, pick: usize) {
    if c.query.trim().is_empty() {
        c.pages.discover.picks.insert(card.name.clone(), pick);
    } else if let Some(g) = c.apps.avail.iter_mut().find(|g| g.name == card.name) {
        g.pick = pick;
    }
}

/// Enter on a card: install from the picked source, or search for it when no catalog lists it.
fn activate(c: &mut ControlUi, card: &Card) {
    if card.installed {
        c.toast(&format!("{} is already installed.", card.name), Tone::Neutral);
    } else if let Some(o) = card.offers.get(card.pick) {
        c.review_install(o.clone());
    } else {
        c.set_query(card.name.clone());
        c.sel = 0;
    }
}

/// Keys of the card grid (they replace the list movement on this page).
pub fn keys(c: &mut ControlUi, ctx: &egui::Context) {
    let cards = cards(c);
    let n = cards.len();
    let cols = c.pages.discover.cols.max(1) as isize;
    let mv = |c: &mut ControlUi, d: isize| {
        if n > 0 {
            c.sel = (c.sel as isize + d).clamp(0, n as isize - 1) as usize;
        }
    };
    let alt = |ctx: &egui::Context, k: Key| ctx.input_mut(|i| i.consume_key(Modifiers::ALT, k));
    if let Some(card) = cards.get(c.sel) {
        if alt(ctx, Key::ArrowRight) && card.pick + 1 < card.offers.len() {
            set_pick(c, card, card.pick + 1);
        }
        if alt(ctx, Key::ArrowLeft) && card.pick > 0 {
            set_pick(c, card, card.pick - 1);
        }
    }
    let plain = |ctx: &egui::Context, k: Key| super::take(ctx, false, false, k);
    if plain(ctx, Key::ArrowRight) {
        mv(c, 1);
    }
    if plain(ctx, Key::ArrowLeft) {
        mv(c, -1);
    }
    if plain(ctx, Key::ArrowDown) {
        mv(c, cols);
    }
    if plain(ctx, Key::ArrowUp) {
        mv(c, -cols);
    }
    if plain(ctx, Key::PageDown) {
        mv(c, cols * 3);
    }
    if plain(ctx, Key::PageUp) {
        mv(c, -cols * 3);
    }
    if plain(ctx, Key::Home) {
        mv(c, -(n as isize));
    }
    if plain(ctx, Key::End) {
        mv(c, n as isize);
    }
    let shift_tab = ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, Key::Tab));
    if (plain(ctx, Key::Tab) || shift_tab) && c.query.trim().is_empty() {
        let cats: Vec<Option<Category>> = std::iter::once(None).chain(categories(c).into_iter().map(|(x, _)| Some(x))).collect();
        let at = cats.iter().position(|x| *x == c.pages.discover.cat).unwrap_or(0) as isize;
        let next = (at + if shift_tab { -1 } else { 1 }).rem_euclid(cats.len() as isize) as usize;
        c.pages.discover.cat = cats[next];
        c.sel = 0;
    }
    if plain(ctx, Key::Enter) {
        if let Some(card) = cards.get(c.sel) {
            activate(c, card);
        }
    }
}

pub fn body(c: &mut ControlUi, ui: &mut Ui, kit: &Kit) {
    if let Pane::Review(_) | Pane::Log(_) = c.pane {
        let mut ru = ui.new_child(egui::UiBuilder::new().max_rect(ui.available_rect_before_wrap().shrink2(Vec2::new(24.0, 16.0))));
        if let Pane::Log(id) = c.pane {
            super::apps::log_pane(c, &mut ru, kit, id);
        } else {
            super::apps::review_pane(c, &mut ru, kit);
        }
        return;
    }
    c.pages.discover.catalog.ensure(c.store.cx.clone(), control_sources::catalog::load);
    let p = kit.palette;
    let searching = !c.query.trim().is_empty();
    let cards = cards(c);
    if c.sel >= cards.len() {
        c.sel = cards.len().saturating_sub(1);
    }
    let cats = categories(c);
    let srcs: BTreeSet<SourceId> = c.pages.discover.catalog.value.iter().flatten().flat_map(|e| e.offers.iter().map(|o| o.source)).collect();
    let sub = if searching {
        if c.apps.searching() {
            "Searching every source…".to_string()
        } else {
            format!("{} result{} from every source · installed apps are in Installed", cards.len(), if cards.len() == 1 { "" } else { "s" })
        }
    } else if srcs.is_empty() {
        "Well-known apps · Find looks one up in every source · type to search for anything".to_string()
    } else {
        let names: Vec<&str> = srcs.iter().map(|s| s.label()).collect();
        let total = c.pages.discover.catalog.value.as_ref().map(Vec::len).unwrap_or(0);
        format!("{total} apps from {} · type to search every source", names.join(" and "))
    };
    let mut act: Option<Box<dyn FnOnce(&mut ControlUi)>> = None;
    page::scroll(ui, "discover", |ui| {
        page::head(ui, kit, "Discover", &sub, |_| ());
        if !searching {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::new(8.0, 8.0);
                if page::chip(ui, kit, "Popular", c.pages.discover.cat.is_none()).clicked() {
                    act = Some(Box::new(|c: &mut ControlUi| {
                        c.pages.discover.cat = None;
                        c.sel = 0;
                    }));
                }
                for (cat, n) in &cats {
                    let on = c.pages.discover.cat == Some(*cat);
                    let r = page::chip(ui, kit, cat.label(), on).on_hover_text(format!("{n} apps"));
                    if r.clicked() {
                        let cat = *cat;
                        act = Some(Box::new(move |c: &mut ControlUi| {
                            c.pages.discover.cat = Some(cat);
                            c.sel = 0;
                        }));
                    }
                }
            });
        }
        if c.pages.discover.catalog.loading() && !searching {
            for _ in 0..4 {
                kit.skeleton_row(ui);
            }
            return;
        }
        if cards.is_empty() {
            if searching && c.apps.searching() {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new("Asking every source…").color(colour(p.muted)));
                });
            } else if searching {
                kit.empty_state(ui, "search", "Nothing found", "No source has an app by that name. Check the spelling, or try a shorter word.", |_| ());
            }
            return;
        }
        let w = ui.available_width();
        let cols = (((w + GAP) / (CARD_W + GAP)).floor() as usize).max(1);
        c.pages.discover.cols = cols;
        let cw = (w - GAP * (cols as f32 - 1.0)) / cols as f32;
        let ch = if cards.iter().all(|c| c.offers.is_empty()) { CARD_H_PLAIN } else { CARD_H };
        for (r, row) in cards.chunks(cols).enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for (k, card) in row.iter().enumerate() {
                    let i = r * cols + k;
                    if let Some(a) = card_ui(ui, kit, card, (cw, ch), i == c.sel, c.follow_sel) {
                        let picked = (card.name.clone(), card.offers.clone(), card.pick, card.installed, card.summary.clone());
                        act = Some(match a {
                            CardAct::Select => Box::new(move |c: &mut ControlUi| c.sel = i),
                            CardAct::Pick(n) => Box::new(move |c: &mut ControlUi| {
                                c.sel = i;
                                let card = Card { name: picked.0, summary: picked.4, offers: picked.1, pick: picked.2, installed: picked.3, verified: false };
                                set_pick(c, &card, n);
                            }),
                            CardAct::Go => Box::new(move |c: &mut ControlUi| {
                                c.sel = i;
                                let card = Card { name: picked.0, summary: picked.4, offers: picked.1, pick: picked.2, installed: picked.3, verified: false };
                                activate(c, &card);
                            }),
                        });
                    }
                }
            });
        }
        if !searching {
            let total = c.pages.discover.catalog.value.iter().flatten().filter(|e| c.pages.discover.cat.is_none_or(|x| e.categories.contains(&x))).count();
            if c.pages.discover.cat.is_some() && total > cards.len() {
                ui.label(egui::RichText::new(format!("Showing {} of {total}. Type a name to find the rest.", cards.len())).size(12.0).color(colour(p.faint)));
            }
        }
        if !c.apps.search_errs.is_empty() && searching {
            ui.label(egui::RichText::new(format!("Some sources didn't answer: {}", c.apps.search_errs.join("; "))).size(12.0).color(colour(kit.ink.warn)));
        }
    });
    if let Some(f) = act {
        f(c);
    }
}

enum CardAct {
    Select,
    Pick(usize),
    Go,
}

fn card_ui(ui: &mut Ui, kit: &Kit, card: &Card, (w, h): (f32, f32), selected: bool, follow: bool) -> Option<CardAct> {
    let p = kit.palette;
    let (rect, r) = ui.allocate_exact_size(Vec2::new(w, h), Sense::click());
    if selected && follow {
        r.scroll_to_me(None);
    }
    let (fill, edge) = if selected {
        (colour(p.accent_soft), Stroke::new(1.5, colour(p.accent)))
    } else if r.hovered() {
        (colour(p.hover), Stroke::new(1.0, colour(p.line)))
    } else {
        (colour(p.panel), Stroke::new(1.0, colour(p.line)))
    };
    ui.painter().rect(rect, 10.0, fill, edge, StrokeKind::Inside);
    let tile = Rect::from_min_size(rect.min + Vec2::new(14.0, 14.0), Vec2::splat(40.0));
    widgets::letter_tile(ui, tile, &card.name, 40.0);
    let tx = tile.right() + 12.0;
    let name = format!("{}, {}{}", card.name, card.summary, if card.installed { ", installed" } else { "" });
    widgets::named_on(&r, egui::WidgetType::SelectableLabel, selected, &name);
    let bw = 76.0;
    let name_w = rect.right() - 14.0 - bw - 8.0 - tx;
    let nr = widgets::text(ui, Pos2::new(tx, tile.top() + 9.0), Align2::LEFT_CENTER, &widgets::fit(ui, &card.name, 13.0, name_w), 13.0, 600, colour(p.text));
    if card.verified && nr.right() + 18.0 < tx + name_w {
        kit.paint_icon_sized(ui, "check", Pos2::new(nr.right() + 10.0, nr.center().y), 12.0, colour(kit.ink.accent));
    }
    let summary = if card.summary.is_empty() { "No description" } else { &card.summary };
    let mut job = egui::text::LayoutJob::simple(summary.to_string(), font_weight(12.0, 400), colour(p.muted), name_w);
    job.wrap.max_rows = 2;
    let summary = ui.fonts_mut(|f| f.layout_job(job));
    ui.painter().galley(Pos2::new(tx, tile.top() + 21.0), summary, colour(p.muted));
    let mut out = None;
    // Sources along the bottom: the picked one is filled.
    let mut x = tx;
    let y = rect.bottom() - 22.0;
    for (k, o) in card.offers.iter().enumerate() {
        let label = o.source.label();
        let g = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font_weight(11.5, 500), colour(p.muted)));
        let cw = g.size().x + 24.0;
        if x + cw > rect.right() - 10.0 {
            widgets::text(ui, Pos2::new(x, y), Align2::LEFT_CENTER, &format!("+{}", card.offers.len() - k), 11.5, 500, colour(p.faint));
            break;
        }
        let cr = Rect::from_min_size(Pos2::new(x, y - 10.0), Vec2::new(cw, 20.0));
        let on = k == card.pick;
        let resp = ui.interact(cr, r.id.with(("src", k)), Sense::click());
        let (fg, bg) = if on { (colour(kit.ink.accent), colour(p.accent_soft)) } else { (colour(p.muted), colour(p.sunken)) };
        ui.painter().rect(
            cr,
            radius::PILL,
            if resp.hovered() && !on { colour(p.hover) } else { bg },
            Stroke::new(1.0, colour(if on { p.accent } else { p.line })),
            StrokeKind::Inside,
        );
        ui.painter().circle_filled(Pos2::new(cr.left() + 9.0, cr.center().y), 3.0, widgets::source_colour(o.source));
        ui.painter().text(Pos2::new(cr.left() + 16.0, cr.center().y), Align2::LEFT_CENTER, label, font_weight(11.5, 500), fg);
        let id_hint = if o.id.is_empty() { String::new() } else { format!(" ({})", o.id) };
        if resp.on_hover_text(format!("Install from {label}{id_hint}")).clicked() {
            out = Some(CardAct::Pick(k));
        }
        x += cw + 6.0;
    }
    // The action, top right.
    let br = Rect::from_min_size(Pos2::new(rect.right() - 14.0 - bw, rect.top() + 14.0), Vec2::new(bw, 28.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(br).layout(egui::Layout::right_to_left(egui::Align::Center)));
    if card.installed {
        page::pill(&mut child, kit, "Installed", Tone::Ok);
    } else {
        let label = if card.offers.is_empty() { "Find" } else { "Install" };
        if page::btn(&mut child, kit, label, if selected { Btn::Primary } else { Btn::Default }, None, true, true).clicked() {
            out = Some(CardAct::Go);
        }
    }
    if out.is_none() {
        if r.double_clicked() {
            out = Some(CardAct::Go);
        } else if r.clicked() {
            out = Some(CardAct::Select);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norm_matches_ids_and_names() {
        assert_eq!(norm("OBS Studio"), norm("obs-studio"));
        assert_eq!(norm("org.gimp.GIMP"), "orggimpgimp");
    }
}
