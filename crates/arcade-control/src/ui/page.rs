//! Building blocks of the full app's pages: a page head with actions, bordered
//! groups with a header band, rows inside groups (tick, tile, two lines, a
//! right-hand column and trailing controls), buttons with key chips,
//! switches, cards and bars. Everything is painted with the Link kit's palette.

use arcade_link::design::egui::colour;
use arcade_link::design::egui::components::{Kit, Tone};
use arcade_link::design::egui::font_weight;
use arcade_link::design::radius;
use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetType};

use super::widgets;

/// Horizontal padding of a page.
pub const PAD: f32 = 24.0;
/// Row padding inside a group.
const ROW_PAD: f32 = 14.0;

/// Runs `body` in a vertical scroll area with the page's margins.
pub fn scroll(ui: &mut Ui, id: &str, body: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
        egui::Frame::new().inner_margin(egui::Margin { left: PAD as i8, right: PAD as i8, top: 18, bottom: 20 }).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 14.0;
            body(ui);
        });
    });
}

/// Template A's content column (Link standard §6): at most the kit's content
/// width, centred in the page, with 32 px above, 36 px sides and 72 px below.
/// It is never wider than the page, so a narrow window wraps rows instead of
/// cutting their controls off.
pub fn centred(ui: &mut Ui, id: &str, body: impl FnOnce(&mut Ui)) {
    egui::ScrollArea::vertical().id_salt(id).auto_shrink([false, false]).show(ui, |ui| {
        let full = ui.available_width();
        let width = (full.min(arcade_link::design::size::CONTENT_MAX) - 72.0).max(0.0);
        ui.add_space(32.0);
        ui.horizontal_top(|ui| {
            ui.add_space(((full - width) / 2.0 - ui.spacing().item_spacing.x).max(0.0));
            ui.vertical(|ui| {
                ui.set_width(width);
                body(ui);
            });
        });
        ui.add_space(72.0);
    });
}

/// The page title (21 px), a muted line under it and actions on the right.
pub fn head(ui: &mut Ui, kit: &Kit, title: &str, sub: &str, actions: impl FnOnce(&mut Ui)) {
    let p = kit.palette;
    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            ui.label(egui::RichText::new(title).font(font_weight(21.0, 600)).color(colour(p.text)));
            if !sub.is_empty() {
                ui.label(egui::RichText::new(sub).size(12.5).color(colour(p.muted)));
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            ui.spacing_mut().item_spacing.x = 8.0;
            actions(ui);
        });
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Btn {
    Default,
    Primary,
    Danger,
    Ghost,
}

/// A 32 px (28 px small) button with an optional key chip inside it.
pub fn btn(ui: &mut Ui, kit: &Kit, label: &str, kind: Btn, key: Option<&str>, enabled: bool, small: bool) -> Response {
    let p = kit.palette;
    let (fill, fg, edge) = match kind {
        Btn::Primary => (p.accent, p.accent_text, None),
        Btn::Danger => (p.danger, 0xffffff, None),
        Btn::Default => (p.panel, p.text, Some(p.line_strong)),
        Btn::Ghost => (p.panel, p.text, None),
    };
    let fg = if enabled { colour(fg) } else { colour(fg).gamma_multiply(0.55) };
    let tg = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font_weight(12.5, 500), fg));
    let kg = key.map(|k| {
        let formatted = super::widgets::key_label(k);
        ui.fonts_mut(|f| f.layout_no_wrap(formatted, font_weight(11.0, 500), fg))
    });
    let kw = kg.as_ref().map(|g| (g.size().x + 10.0).max(18.0) + 8.0).unwrap_or(0.0);
    let h = if small { 28.0 } else { 32.0 };
    let sense = if enabled { Sense::click() } else { Sense::hover() };
    let (rect, r) = ui.allocate_exact_size(Vec2::new(tg.size().x + 24.0 + kw, h), sense);
    let mut f = colour(fill);
    if !enabled {
        f = f.gamma_multiply(if kind == Btn::Default || kind == Btn::Ghost { 1.0 } else { 0.55 });
    } else if r.hovered() {
        f = if matches!(kind, Btn::Default | Btn::Ghost) { colour(p.hover) } else { f.gamma_multiply(0.9) };
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let stroke = edge.map(|e| Stroke::new(1.0, colour(e))).unwrap_or(Stroke::NONE);
    ui.painter().rect(rect, radius::SM, f, stroke, StrokeKind::Inside);
    let tx = rect.left() + 12.0;
    ui.painter().galley(Pos2::new(tx, rect.center().y - tg.size().y / 2.0), tg.clone(), fg);
    if let Some(g) = kg {
        let kr = Rect::from_min_size(Pos2::new(tx + tg.size().x + 8.0, rect.center().y - 9.0), Vec2::new((g.size().x + 10.0).max(18.0), 18.0));
        ui.painter().rect_stroke(kr, 4.0, Stroke::new(1.0, fg.gamma_multiply(0.7)), StrokeKind::Inside);
        ui.painter().galley(kr.center() - g.size() / 2.0, g, fg);
    }
    if r.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), radius::SM + 2.0, Stroke::new(2.0, colour(p.accent)), StrokeKind::Outside);
    }
    let name = match label {
        "↑" => "Move up",
        "↓" => "Move down",
        other => other,
    };
    widgets::named(&r, WidgetType::Button, name);
    r
}

/// A 32×18 switch, `name`d for screen readers. Returns the response; the caller flips its value on click.
pub fn switch(ui: &mut Ui, kit: &Kit, name: &str, on: bool, enabled: bool) -> Response {
    let (rect, r) = ui.allocate_exact_size(Vec2::new(32.0, 18.0), if enabled { Sense::click() } else { Sense::hover() });
    paint_switch(ui, kit, rect, on, enabled);
    if enabled && r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    widgets::named_on(&r, WidgetType::Checkbox, on, name);
    r
}

pub fn paint_switch(ui: &Ui, kit: &Kit, rect: Rect, on: bool, enabled: bool) {
    let p = kit.palette;
    let track = if on { colour(p.accent) } else { colour(p.line_strong) };
    let track = if enabled { track } else { track.gamma_multiply(0.5) };
    ui.painter().rect_filled(rect, CornerRadius::same(9), track);
    let x = if on { rect.right() - 9.0 } else { rect.left() + 9.0 };
    ui.painter().circle_filled(Pos2::new(x, rect.center().y), 7.0, colour(p.knob));
}

/// A 16 px tick box painted at `rect`'s centre.
pub fn paint_tick(ui: &Ui, kit: &Kit, center: Pos2, on: bool, enabled: bool) {
    let p = kit.palette;
    let b = Rect::from_center_size(center, Vec2::splat(16.0));
    let (fill, edge) = match (on, enabled) {
        (true, true) => (p.accent, p.accent),
        (true, false) => (p.line_strong, p.line_strong),
        (false, true) => (p.panel, p.muted),
        (false, false) => (p.sunken, p.line_strong),
    };
    ui.painter().rect(b, 5.0, colour(fill), Stroke::new(1.5, colour(edge)), StrokeKind::Inside);
    if on {
        kit.paint_icon_sized(ui, "check", b.center(), 12.0, colour(if enabled { p.accent_text } else { p.panel }));
    }
}

/// A bordered group with an optional header band (title left, note right).
pub fn group<R>(ui: &mut Ui, kit: &Kit, title: Option<(&str, &str)>, body: impl FnOnce(&mut Ui) -> R) -> R {
    let p = kit.palette;
    egui::Frame::new()
        .fill(colour(p.panel))
        .stroke(Stroke::new(1.0, colour(p.line)))
        .corner_radius(10.0)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            if let Some((t, note)) = title {
                let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
                ui.painter().rect_filled(rect, CornerRadius { nw: 10, ne: 10, sw: 0, se: 0 }, colour(p.bg));
                ui.painter().hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, colour(p.line)));
                let tr = widgets::text(ui, Pos2::new(rect.left() + ROW_PAD, rect.center().y), Align2::LEFT_CENTER, t, 13.0, 600, colour(p.text));
                let room = rect.right() - ROW_PAD - tr.right() - 16.0;
                let note = widgets::fit(ui, note, 12.0, room);
                widgets::text(ui, Pos2::new(rect.right() - ROW_PAD, rect.center().y), Align2::RIGHT_CENTER, &note, 12.0, 500, colour(p.faint));
            }
            body(ui)
        })
        .inner
}

/// The left-hand mark of a row.
pub enum Lead<'a> {
    None,
    /// A letter tile from the name.
    Tile(&'a str),
    /// A kit icon on a soft tile of this colour.
    Icon(&'a str, Color32),
    /// A status dot of this colour.
    Dot(Color32),
}

/// One row inside a group.
pub struct Item<'a> {
    /// A tick box at the far left: Some((ticked, can change)).
    pub tick: Option<(bool, bool)>,
    pub lead: Lead<'a>,
    pub title: &'a str,
    pub badge: Option<(&'a str, Tone)>,
    /// The second line, in segments; a coloured segment is drawn in that colour.
    pub sub: Vec<(String, Option<Color32>)>,
    /// Right column: a strong top line and a muted line under it.
    pub right: Option<String>,
    pub right_sub: Option<(String, Color32)>,
    pub selected: bool,
    pub last: bool,
    pub height: f32,
    pub mono_sub: bool,
}

impl<'a> Item<'a> {
    pub fn new(title: &'a str) -> Item<'a> {
        Item {
            tick: None,
            lead: Lead::None,
            title,
            badge: None,
            sub: Vec::new(),
            right: None,
            right_sub: None,
            selected: false,
            last: false,
            height: 52.0,
            mono_sub: false,
        }
    }
}

pub struct ItemOut {
    pub row: Response,
    pub tick: Option<Response>,
}

/// Paints a row and runs `trailing` right-aligned in a child area `trailing_w` wide.
pub fn item(ui: &mut Ui, kit: &Kit, it: &Item<'_>, trailing_w: f32, trailing: impl FnOnce(&mut Ui)) -> ItemOut {
    let p = kit.palette;
    let (rect, row) = ui.allocate_exact_size(Vec2::new(ui.available_width(), it.height), Sense::click());
    let painter = ui.painter().clone();
    if it.selected {
        painter.rect_filled(rect, if it.last { CornerRadius { nw: 0, ne: 0, sw: 10, se: 10 } } else { CornerRadius::ZERO }, colour(p.accent_soft));
        painter.rect_filled(Rect::from_min_size(rect.min + Vec2::new(0.0, 6.0), Vec2::new(2.0, rect.height() - 12.0)), 1.0, colour(p.accent));
    } else if row.hovered() {
        painter.rect_filled(rect, if it.last { CornerRadius { nw: 0, ne: 0, sw: 10, se: 10 } } else { CornerRadius::ZERO }, colour(p.hover));
    }
    if !it.last {
        painter.hline(rect.x_range(), rect.bottom() - 0.5, Stroke::new(1.0, colour(p.line)));
    }
    let mut x = rect.left() + ROW_PAD;
    let cy = rect.center().y;
    let mut tick = None;
    if let Some((on, can)) = it.tick {
        let tr = Rect::from_min_size(Pos2::new(x - 6.0, cy - 14.0), Vec2::splat(28.0));
        paint_tick(ui, kit, Pos2::new(x + 8.0, cy), on, can);
        let r = ui.interact(tr, row.id.with("tick"), if can { Sense::click() } else { Sense::hover() });
        widgets::named_on(&r, WidgetType::Checkbox, on, it.title);
        tick = Some(r);
        x += 28.0;
    }
    match it.lead {
        Lead::None => {}
        Lead::Tile(n) => {
            widgets::letter_tile(ui, Rect::from_min_size(Pos2::new(x, cy - 16.0), Vec2::splat(32.0)), n, 32.0);
            x += 44.0;
        }
        Lead::Icon(name, c) => {
            let t = Rect::from_min_size(Pos2::new(x, cy - 16.0), Vec2::splat(32.0));
            painter.rect_filled(t, radius::TILE_SM + 1.0, c.gamma_multiply(0.14));
            kit.paint_icon(ui, name, t.center(), c);
            x += 44.0;
        }
        Lead::Dot(c) => {
            painter.circle_filled(Pos2::new(x + 4.0, cy), 4.0, c);
            x += 18.0;
        }
    }
    // Right column.
    let tw = if trailing_w > 0.0 { trailing_w + 12.0 } else { 0.0 };
    let rx = rect.right() - ROW_PAD - tw;
    let mut right_left = rx;
    let two = !it.sub.is_empty();
    if let Some(r) = &it.right {
        let y = if it.right_sub.is_some() { cy - 9.0 } else { cy };
        let g = widgets::text(ui, Pos2::new(rx, y), Align2::RIGHT_CENTER, r, 12.5, 500, colour(p.text));
        right_left = right_left.min(g.left());
    }
    if let Some((s, c)) = &it.right_sub {
        let g = widgets::text(ui, Pos2::new(rx, cy + 9.0), Align2::RIGHT_CENTER, s, 12.0, 400, *c);
        right_left = right_left.min(g.left());
    }
    let text_w = (right_left - x - 16.0).max(40.0);
    let ty = if two { cy - 9.0 } else { cy };
    let title = widgets::fit(ui, it.title, 13.0, text_w);
    let tr = widgets::text(ui, Pos2::new(x, ty), Align2::LEFT_CENTER, &title, 13.0, 500, colour(p.text));
    if let Some((b, tone)) = it.badge {
        let (fg, bg) = kit.tones(tone);
        let g = ui.fonts_mut(|f| f.layout_no_wrap(b.to_string(), font_weight(11.0, 500), fg));
        let br = Rect::from_min_size(Pos2::new(tr.right() + 8.0, tr.center().y - 9.0), Vec2::new(g.size().x + 12.0, 18.0));
        painter.rect_filled(br, radius::PILL, bg);
        painter.galley(Pos2::new(br.left() + 6.0, br.center().y - g.size().y / 2.0), g, fg);
    }
    if two {
        let mut sx = x;
        let limit = x + text_w;
        for (s, c) in &it.sub {
            if sx >= limit {
                break;
            }
            let s = widgets::fit(ui, s, 12.0, limit - sx);
            let font = if it.mono_sub { egui::FontId::monospace(11.5) } else { font_weight(12.0, 400) };
            let g = ui.fonts_mut(|f| f.layout_no_wrap(s, font, c.unwrap_or(colour(p.muted))));
            let w = g.size().x;
            painter.galley(Pos2::new(sx, cy + 9.0 - g.size().y / 2.0), g, c.unwrap_or(colour(p.muted)));
            sx += w;
        }
    }
    if trailing_w > 0.0 {
        let tr = Rect::from_min_max(Pos2::new(rect.right() - ROW_PAD - trailing_w, rect.top()), Pos2::new(rect.right() - ROW_PAD, rect.bottom()));
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(tr).layout(egui::Layout::right_to_left(egui::Align::Center)));
        child.spacing_mut().item_spacing.x = 8.0;
        trailing(&mut child);
    }
    let name: String = [it.title.to_string(), it.sub.iter().map(|s| s.0.as_str()).collect(), it.right.clone().unwrap_or_default()]
        .into_iter()
        .chain(it.badge.map(|b| b.0.to_string()))
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(", ");
    widgets::named_on(&row, WidgetType::SelectableLabel, it.selected, &name);
    ItemOut { row, tick }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Card {
    Plain,
    Sunken,
    Warn,
    Danger,
}

/// A card: plain (bordered), sunken, or a warning/danger tint.
pub fn card<R>(ui: &mut Ui, kit: &Kit, kind: Card, body: impl FnOnce(&mut Ui) -> R) -> R {
    let p = kit.palette;
    let (fill, edge) = match kind {
        Card::Plain => (p.panel, Some(p.line)),
        Card::Sunken => (p.sunken, None),
        Card::Warn => (p.warn_soft, None),
        Card::Danger => (p.danger_soft, None),
    };
    egui::Frame::new()
        .fill(colour(fill))
        .stroke(edge.map(|e| Stroke::new(1.0, colour(e))).unwrap_or(Stroke::NONE))
        .corner_radius(10.0)
        .inner_margin(egui::Margin { left: 14, right: 14, top: 11, bottom: 11 })
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 3.0;
            body(ui)
        })
        .inner
}

/// Bold 13 px text.
pub fn strong(ui: &mut Ui, kit: &Kit, s: &str) {
    ui.label(egui::RichText::new(s).font(font_weight(13.0, 600)).color(colour(kit.palette.text)));
}

/// Muted 12 px wrapping text.
pub fn note(ui: &mut Ui, kit: &Kit, s: &str) {
    ui.add(egui::Label::new(egui::RichText::new(s).size(12.0).color(colour(kit.palette.muted))).wrap());
}

/// A thin bar `frac` full.
pub fn bar(ui: &Ui, kit: &Kit, rect: Rect, frac: f32, c: Color32) {
    let r = rect.height() / 2.0;
    ui.painter().rect_filled(rect, r, colour(kit.palette.line));
    let f = frac.clamp(0.0, 1.0);
    if f > 0.0 {
        ui.painter().rect_filled(Rect::from_min_size(rect.min, Vec2::new((rect.width() * f).max(rect.height()), rect.height())), r, c);
    }
}

/// A segmented meter: each part's share of the width, 2 px apart.
pub fn meter(ui: &mut Ui, parts: &[(f32, Color32)], h: f32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    let total: f32 = parts.iter().map(|x| x.0.max(0.0)).sum();
    if total <= 0.0 {
        return;
    }
    let gaps = 2.0 * (parts.len().saturating_sub(1)) as f32;
    let mut x = rect.left();
    let n = parts.len();
    for (i, (v, c)) in parts.iter().enumerate() {
        let w = (rect.width() - gaps) * (v.max(0.0) / total);
        let cr = CornerRadius {
            nw: if i == 0 { 5 } else { 0 },
            sw: if i == 0 { 5 } else { 0 },
            ne: if i + 1 == n { 5 } else { 0 },
            se: if i + 1 == n { 5 } else { 0 },
        };
        ui.painter().rect_filled(Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(w.max(1.0), h)), cr, *c);
        x += w + 2.0;
    }
}

/// A legend entry: a small coloured square and text.
pub fn legend(ui: &mut Ui, kit: &Kit, c: Color32, s: &str) {
    let g = ui.fonts_mut(|f| f.layout_no_wrap(s.to_string(), font_weight(12.0, 400), colour(kit.palette.muted)));
    let (r, _) = ui.allocate_exact_size(Vec2::new(14.0 + g.size().x, 18.0), Sense::hover());
    ui.painter().rect_filled(Rect::from_center_size(Pos2::new(r.left() + 4.0, r.center().y), Vec2::splat(8.0)), 2.0, c);
    ui.painter().galley(Pos2::new(r.left() + 14.0, r.center().y - g.size().y / 2.0), g, colour(kit.palette.muted));
}

/// A filter chip: accent when on.
pub fn chip(ui: &mut Ui, kit: &Kit, label: &str, on: bool) -> Response {
    let p = kit.palette;
    let (fg, bg, edge) = if on { (p.accent, p.accent_soft, None) } else { (p.muted, p.sunken, Some(p.line)) };
    let g = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font_weight(12.0, 500), colour(fg)));
    let (rect, r) = ui.allocate_exact_size(Vec2::new(g.size().x + 22.0, 28.0), Sense::click());
    let fill = if r.hovered() && !on { colour(p.hover) } else { colour(bg) };
    ui.painter().rect(rect, CornerRadius::same(14), fill, edge.map(|e| Stroke::new(1.0, colour(e))).unwrap_or(Stroke::NONE), StrokeKind::Inside);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, colour(fg));
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    widgets::named_on(&r, WidgetType::SelectableLabel, on, label);
    r
}

/// A small status pill ("Running", "Locked").
pub fn pill(ui: &mut Ui, kit: &Kit, label: &str, tone: Tone) -> Response {
    let (fg, bg) = kit.tones(tone);
    let g = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font_weight(11.5, 500), fg));
    let (rect, r) = ui.allocate_exact_size(Vec2::new(g.size().x + 14.0, 20.0), Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(10), bg);
    ui.painter().galley(rect.center() - g.size() / 2.0, g, fg);
    widgets::named(&r, WidgetType::Label, label);
    r
}

/// A clickable underlined text link.
pub fn link(ui: &mut Ui, kit: &Kit, s: &str) -> Response {
    let r = ui.add(egui::Label::new(egui::RichText::new(s).size(12.0).underline().color(colour(kit.ink.accent))).sense(Sense::click()));
    if r.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    r
}
