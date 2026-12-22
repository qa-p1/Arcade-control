//! Control's own pieces on top of the Link kit: list rows with letter tiles
//! and source chips, the search bar, the hint bar and small charts.

use arcade_link::design::egui::components::{Kit, Tone};
use arcade_link::design::egui::{colour, font_weight};
use arcade_link::design::{radius, size};
use eframe::egui::{self, Align2, Color32, CornerRadius, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, WidgetType};

/// Tile colours (the mockup's letter tiles), picked by name.
const TILES: [u32; 10] = [0x0E8FA8, 0x7C4DFF, 0x4D7C0F, 0x15803D, 0x7C3AED, 0x9333EA, 0xDB2777, 0x2563EB, 0x4F46E5, 0x0D9488];

pub fn tile_colour(name: &str) -> Color32 {
    let h = name.bytes().fold(7u32, |a, b| a.wrapping_mul(31).wrapping_add(b.to_ascii_lowercase() as u32));
    colour(TILES[(h % TILES.len() as u32) as usize])
}

pub fn letter_tile(ui: &Ui, rect: Rect, name: &str, px: f32) {
    let r = Rect::from_center_size(rect.center(), Vec2::splat(px));
    ui.painter().rect_filled(r, if px > 40.0 { radius::TILE_LG } else { radius::TILE_SM + 1.0 }, tile_colour(name));
    // Distinguish Arcade apps by their own name ("Arcade Clipboard" -> "C") instead of showing "A" for all of them.
    let distinctive = name.strip_prefix("Arcade ").filter(|rest| !rest.is_empty()).unwrap_or(name);
    let letter = distinctive.chars().find(|c| c.is_alphanumeric()).map(|c| c.to_uppercase().to_string()).unwrap_or_else(|| "?".into());
    ui.painter().text(r.center(), Align2::CENTER_CENTER, letter, font_weight(px * 0.42, 600), Color32::WHITE);
}

/// The app's real icon when there is one, else its letter tile.
pub fn app_tile(ui: &Ui, rect: Rect, name: &str, px: f32, icon: Option<egui::TextureId>) {
    match icon {
        Some(id) => {
            let r = Rect::from_center_size(rect.center(), Vec2::splat(px));
            ui.painter().image(id, r, Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)), Color32::WHITE);
        }
        None => letter_tile(ui, rect, name, px),
    }
}

/// Formats compact shortcut notation (`^U`, `⌃⇧U`, `↵`, `⌦`) for the host OS.
pub fn key_label(s: &str) -> String {
    if cfg!(target_os = "macos") {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 8);
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '^' | '⌃' => out.push_str("Ctrl+"),
            '⇧' => out.push_str("Shift+"),
            '⌥' => out.push_str("Alt+"),
            '↵' => out.push_str("Enter"),
            '⌦' => out.push_str("Del"),
            '⌫' => out.push_str("Bksp"),
            '⇥' => out.push_str("Tab"),
            other => {
                out.push(other);
                let _ = chars.peek();
            }
        }
    }
    out
}

pub fn hex(c: u32) -> Color32 {
    colour(c)
}

pub fn text(ui: &Ui, pos: Pos2, align: Align2, s: &str, px: f32, weight: u16, c: Color32) -> Rect {
    ui.painter().text(pos, align, s, font_weight(px, weight), c)
}

/// Truncates to `width` with an ellipsis.
pub fn fit(ui: &Ui, s: &str, px: f32, width: f32) -> String {
    let f = font_weight(px, 400);
    let w = |t: &str| ui.fonts_mut(|fo| fo.layout_no_wrap(t.to_string(), f.clone(), Color32::PLACEHOLDER).size().x);
    if w(s) <= width {
        return s.to_string();
    }
    let mut chars: Vec<char> = s.chars().collect();
    while !chars.is_empty() && w(&(chars.iter().collect::<String>() + "…")) > width {
        chars.pop();
    }
    chars.into_iter().collect::<String>() + "…"
}

/// Tells screen readers what a painted control is. Everything here is drawn by hand, so without this they hear nothing.
pub fn named(r: &Response, kind: WidgetType, name: &str) {
    r.widget_info(|| WidgetInfo::labeled(kind, r.enabled(), name));
}

/// [`named`] for something that is on or off: a list row, a chip, a switch, a tick.
pub fn named_on(r: &Response, kind: WidgetType, on: bool, name: &str) {
    r.widget_info(|| WidgetInfo::selected(kind, r.enabled(), on, name));
}

/// One list row: tile, title (+ badge), subtitle, and up to two right-hand lines.
pub struct Row<'a> {
    pub title: &'a str,
    pub subtitle: &'a str,
    pub badge: Option<(&'a str, Tone)>,
    /// Top right: a coloured dot and a label (the source chip).
    pub chip: Option<(Color32, &'a str)>,
    /// Bottom right: plain text, with an optional coloured prefix ("⟳ 0.0.113 · ").
    pub right: String,
    pub right_prefix: Option<(String, Color32)>,
    pub running: bool,
    pub selected: bool,
    pub marked: bool,
    pub progress: Option<f32>,
    /// The app's real icon (else the letter tile).
    pub icon: Option<egui::TextureId>,
}

pub fn row(ui: &mut Ui, kit: &Kit, r: &Row<'_>, height: f32) -> Response {
    let p = kit.palette;
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::click());
    let painter = ui.painter();
    if r.selected {
        painter.rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), radius::SM, colour(p.accent_soft));
        painter.rect_filled(Rect::from_min_size(rect.min + Vec2::new(0.0, 6.0), Vec2::new(2.0, rect.height() - 12.0)), 1.0, colour(p.accent));
    } else if resp.hovered() {
        painter.rect_filled(rect.shrink2(Vec2::new(0.0, 1.0)), radius::SM, colour(p.hover));
    }
    let left = rect.left() + 12.0;
    let tile = Rect::from_min_size(Pos2::new(left, rect.center().y - 16.0), Vec2::splat(32.0));
    if r.marked {
        painter.rect(tile, radius::TILE_SM + 1.0, colour(p.accent), Stroke::NONE, StrokeKind::Inside);
        painter.text(tile.center(), Align2::CENTER_CENTER, "✓", font_weight(16.0, 600), colour(p.accent_text));
    } else {
        app_tile(ui, tile, r.title, 32.0, r.icon);
    }
    let tx = tile.right() + 10.0;
    // UI-7: list text is at least 14 px (the kit's overlay 15 and overlay-sub 14), secondary lines included.
    let (main_px, sub_px) = (arcade_link::design::text::OVERLAY.size, arcade_link::design::text::OVERLAY_SUB.size);
    // The right column first: each line of text may use all the room its own right-hand part leaves.
    let rx = rect.right() - 10.0;
    let mut top_end = rx;
    if let Some((dot, label)) = r.chip {
        let g = text(ui, Pos2::new(rx, rect.center().y - 10.0), Align2::RIGHT_CENTER, label, sub_px, 500, colour(p.muted));
        ui.painter().circle_filled(Pos2::new(g.left() - 7.0, g.center().y), 3.0, dot);
        top_end = g.left() - 10.0;
    }
    let rr = text(ui, Pos2::new(rx, rect.center().y + 10.0), Align2::RIGHT_CENTER, &r.right, sub_px, 400, colour(p.muted));
    let mut lx = rr.left();
    if r.running {
        ui.painter().circle_filled(Pos2::new(lx - 7.0, rr.center().y), 3.0, colour(p.ok));
        lx -= 12.0;
    }
    if let Some((pre, c)) = &r.right_prefix {
        lx = text(ui, Pos2::new(lx - 2.0, rr.center().y), Align2::RIGHT_CENTER, pre, sub_px, 500, *c).left();
    }
    let badge = r.badge.map(|(b, tone)| {
        let (fg, bg) = kit.tones(tone);
        (ui.fonts_mut(|f| f.layout_no_wrap(b.to_string(), font_weight(11.5, 500), fg)), fg, bg)
    });
    let badge_w = badge.as_ref().map_or(0.0, |(g, ..)| g.size().x + 18.0);
    let title = fit(ui, r.title, main_px, (top_end - 12.0 - badge_w - tx).max(40.0));
    let tr = text(ui, Pos2::new(tx, rect.center().y - 10.0), Align2::LEFT_CENTER, &title, main_px, 500, colour(p.text));
    if let Some((g, fg, bg)) = badge {
        let br = Rect::from_min_size(Pos2::new(tr.right() + 6.0, tr.center().y - 9.0), Vec2::new(g.size().x + 12.0, 18.0));
        ui.painter().rect_filled(br, radius::PILL, bg);
        ui.painter().galley(Pos2::new(br.left() + 6.0, br.center().y - g.size().y / 2.0), g, fg);
    }
    let sub = fit(ui, r.subtitle, sub_px, (lx - 12.0 - tx).max(40.0));
    text(ui, Pos2::new(tx, rect.center().y + 10.0), Align2::LEFT_CENTER, &sub, sub_px, 400, colour(p.muted));
    if let Some(f) = r.progress {
        let bar = Rect::from_min_size(Pos2::new(left, rect.bottom() - 4.0), Vec2::new(rect.width() - 24.0, 3.0));
        ui.painter().rect_filled(bar, 1.5, colour(p.sunken));
        ui.painter().rect_filled(Rect::from_min_size(bar.min, Vec2::new(bar.width() * f.clamp(0.0, 1.0), 3.0)), 1.5, colour(p.accent));
    }
    let mut name = r.title.to_string();
    let update = r.right_prefix.as_ref().map(|(pre, _)| format!("update to {}", pre.trim_matches(|c: char| !c.is_alphanumeric())));
    let extra =
        [r.badge.map(|b| b.0.to_string()), r.chip.map(|c| c.1.to_string()), update, r.running.then(|| "running".into()), r.marked.then(|| "marked".into())];
    for part in extra.into_iter().flatten().chain([r.subtitle.to_string()]).filter(|s| !s.is_empty()) {
        name.push_str(", ");
        name.push_str(&part);
    }
    named_on(&resp, WidgetType::SelectableLabel, r.selected, &name);
    resp
}

/// The hint bar: key chips with labels (UI-2: they say exactly what keys do).
pub fn hints(ui: &mut Ui, kit: &Kit, items: &[(&str, &str)]) {
    let p = kit.palette;
    let rect = ui.available_rect_before_wrap();
    ui.painter().hline(rect.x_range(), rect.top(), Stroke::new(1.0, colour(p.line)));
    ui.allocate_ui_with_layout(rect.size(), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.add_space(12.0);
        for (k, label) in items {
            let formatted = key_label(k);
            kit.key_chip(ui, &formatted);
            ui.label(egui::RichText::new(*label).size(11.5).color(colour(p.muted)));
            ui.add_space(8.0);
        }
    });
}

/// Small pill ("Apps ▾", "⟳ 6").
pub fn pill(ui: &mut Ui, kit: &Kit, label: &str, tone: Tone) -> Response {
    let (fg, bg) = kit.tones(tone);
    let g = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font_weight(12.0, 500), fg));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 18.0, 24.0), Sense::click());
    let fill = if resp.hovered() { colour(kit.palette.hover) } else { bg };
    ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
    ui.painter().galley(Pos2::new(rect.left() + 9.0, rect.center().y - g.size().y / 2.0), g, fg);
    named(&resp, WidgetType::Button, label);
    resp
}

/// The 44 px search row with a magnifier; returns the TextEdit response.
pub fn search(ui: &mut Ui, kit: &Kit, value: &mut String, hint: &str, right: impl FnOnce(&mut Ui)) -> Response {
    let p = kit.palette;
    let mut out = None;
    let h = size::OVERLAY_SEARCH;
    ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), h), egui::Layout::left_to_right(egui::Align::Center), |ui| {
        ui.add_space(14.0);
        let (ir, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
        kit.paint_icon(ui, "search", ir.center(), colour(p.muted));
        ui.add_space(6.0);
        let te = egui::TextEdit::singleline(value)
            .hint_text(egui::RichText::new(hint).color(colour(p.faint)))
            .frame(false)
            .font(font_weight(16.0, 400))
            .desired_width(ui.available_width() - 220.0)
            .text_color(colour(p.text));
        out = Some(ui.add(te));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add_space(12.0);
            right(ui);
        });
    });
    let r = ui.min_rect();
    ui.painter().hline(r.x_range(), r.bottom(), Stroke::new(1.0, colour(p.line)));
    out.expect("search field")
}

/// A sparkline with a soft fill.
pub fn spark(ui: &mut Ui, values: &[f32], c: Color32, rect: Rect) {
    spark_to(ui, values, c, rect, None);
}

/// A sparkline scaled to `max` (or to its own peak).
pub fn spark_to(ui: &mut Ui, values: &[f32], c: Color32, rect: Rect, max: Option<f32>) {
    if values.len() < 2 {
        return;
    }
    let max = max.unwrap_or_else(|| values.iter().cloned().fold(0.0f32, f32::max)).max(1e-6);
    let n = values.len() as f32 - 1.0;
    let pts: Vec<Pos2> = values
        .iter()
        .enumerate()
        .map(|(i, v)| Pos2::new(rect.left() + rect.width() * i as f32 / n, rect.bottom() - rect.height() * (v / max).clamp(0.0, 1.0) * 0.9))
        .collect();
    let mut fill = pts.clone();
    fill.push(Pos2::new(rect.right(), rect.bottom()));
    fill.push(Pos2::new(rect.left(), rect.bottom()));
    ui.painter().add(egui::Shape::convex_polygon(fill, c.gamma_multiply(0.15), Stroke::NONE));
    ui.painter().add(egui::Shape::line(pts, Stroke::new(1.5, c)));
}

/// Label/value grid lines in details panes ("Version  1.6.4").
pub fn field(ui: &mut Ui, kit: &Kit, label: &str, value: &str, mono: bool) {
    let p = kit.palette;
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(Vec2::new(108.0, 20.0), egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.set_min_width(108.0);
            ui.label(egui::RichText::new(label).size(12.5).color(colour(p.muted)));
        });
        let t = egui::RichText::new(value).size(12.5).color(colour(p.text));
        ui.add(egui::Label::new(if mono { t.monospace() } else { t }).wrap());
    });
}

/// A section label in muted small text ("Installed", "Apps").
pub fn caption(ui: &mut Ui, kit: &Kit, s: &str) {
    ui.label(egui::RichText::new(s).size(11.5).color(colour(kit.palette.muted)));
}

pub fn source_colour(s: control_core::model::SourceId) -> Color32 {
    colour(s.colour())
}

/// Cuts to `n` characters with an ellipsis.
pub fn clip(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n.saturating_sub(1)).collect::<String>() + "…"
    }
}

/// The local UTC offset in seconds now.
pub fn local_offset() -> i64 {
    #[cfg(unix)]
    {
        let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as libc::time_t).unwrap_or(0);
        // SAFETY: localtime_r writes only into `tm`.
        unsafe {
            let mut tm: libc::tm = std::mem::zeroed();
            if libc::localtime_r(&t, &mut tm).is_null() {
                return 0;
            }
            tm.tm_gmtoff
        }
    }
    #[cfg(windows)]
    {
        // SAFETY: GetTimeZoneInformation fills the struct it is given.
        unsafe {
            let mut tz: windows_sys::Win32::System::Time::TIME_ZONE_INFORMATION = std::mem::zeroed();
            let r = windows_sys::Win32::System::Time::GetTimeZoneInformation(&mut tz);
            let bias = tz.Bias + if r == 2 { tz.DaylightBias } else { 0 };
            -(bias as i64) * 60
        }
    }
}

/// "5 min ago", "Yesterday 14:05", "12 Oct" in local time.
pub fn when(ms: i64) -> String {
    arcade_link::design::format::format_relative(ms, crate::now_ms(), (local_offset() / 60) as i32)
}

/// A local date and time from Unix milliseconds.
pub fn date(ms: i64) -> String {
    arcade_link::design::format::format_datetime(ms / 1000, local_offset())
}

/// A pill with a chevron ("Apps ⌄"), drawn with the kit icon.
pub fn pill_chevron(ui: &mut Ui, kit: &Kit, label: &str) -> Response {
    let (fg, bg) = kit.tones(Tone::Neutral);
    let g = ui.fonts_mut(|f| f.layout_no_wrap(label.to_string(), font_weight(12.0, 500), fg));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(g.size().x + 34.0, 24.0), Sense::click());
    let fill = if resp.hovered() { colour(kit.palette.hover) } else { bg };
    ui.painter().rect_filled(rect, CornerRadius::same(12), fill);
    ui.painter().galley(Pos2::new(rect.left() + 10.0, rect.center().y - g.size().y / 2.0), g, fg);
    kit.paint_icon_sized(ui, "chevronDown", Pos2::new(rect.right() - 13.0, rect.center().y), 12.0, fg);
    named(&resp, WidgetType::Button, label);
    resp
}
