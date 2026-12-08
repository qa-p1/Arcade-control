//! Control's accent (decision 33). Link v1.2.0's tokens don't list
//! `arcade.control` yet, so the kit falls back to the Tools accent; until the
//! Link release that adds it, the same values are patched in here. Once Link
//! knows the id, [`kit`] and [`apply`] use Link's values unchanged.

use arcade_link::design::egui::colour;
use arcade_link::design::egui::components::Kit;
use arcade_link::design::{Theme, ACCENTS};
use eframe::egui::{self, Stroke};

use crate::ID;

/// (accent, accent text, accent soft, ink accent) per theme.
const LIGHT: (u32, u32, u32, u32) = (0xC2410C, 0xFFFFFF, 0xF8E8E2, 0xBD400D);
const DARK: (u32, u32, u32, u32) = (0xFB923C, 0x0B0D10, 0x36271D, 0xFB923C);

fn link_knows() -> bool {
    ACCENTS.iter().any(|a| a.app_id == ID)
}

pub fn kit_for(theme: Theme) -> Kit {
    let mut k = Kit::for_theme(theme, ID);
    if !link_knows() {
        let (a, t, s, i) = if matches!(theme, Theme::Dark) { DARK } else { LIGHT };
        k.palette.accent = a;
        k.palette.accent_text = t;
        k.palette.accent_soft = s;
        k.ink.accent = i;
    }
    k
}

pub fn kit(ui: &egui::Ui) -> Kit {
    kit_for(if ui.visuals().dark_mode { Theme::Dark } else { Theme::Light })
}

pub fn kit_ctx(ctx: &egui::Context) -> Kit {
    kit_for(if ctx.style().visuals.dark_mode { Theme::Dark } else { Theme::Light })
}

/// Link's `apply` plus the accent patch on both styles.
pub fn apply(ctx: &egui::Context, setting: &str) {
    arcade_link::design::egui::apply(ctx, setting, ID);
    // Lists keep their right column clear of the scroll bar.
    ctx.all_styles_mut(|s| {
        s.spacing.scroll = egui::style::ScrollStyle::solid();
        s.spacing.scroll.bar_width = 6.0;
    });
    if link_knows() {
        return;
    }
    for (et, t) in [(egui::Theme::Light, Theme::Light), (egui::Theme::Dark, Theme::Dark)] {
        let k = kit_for(t);
        ctx.style_mut_of(et, |s| {
            let v = &mut s.visuals;
            v.selection.bg_fill = colour(k.palette.accent_soft);
            v.selection.stroke = Stroke::new(1.0, colour(k.palette.accent));
            v.hyperlink_color = colour(k.ink.accent);
            v.text_cursor.stroke = Stroke::new(2.0, colour(k.palette.accent));
            v.widgets.active.bg_stroke = Stroke::new(1.0, colour(k.palette.accent));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WCAG relative luminance contrast.
    fn contrast(a: u32, b: u32) -> f64 {
        let l = |c: u32| {
            let ch = |v: u32| {
                let s = v as f64 / 255.0;
                if s <= 0.03928 {
                    s / 12.92
                } else {
                    ((s + 0.055) / 1.055).powf(2.4)
                }
            };
            0.2126 * ch(c >> 16 & 255) + 0.7152 * ch(c >> 8 & 255) + 0.0722 * ch(c & 255)
        };
        let (x, y) = (l(a), l(b));
        (x.max(y) + 0.05) / (x.min(y) + 0.05)
    }

    #[test]
    fn accent_passes_the_kits_contrast_checks() {
        for t in [Theme::Light, Theme::Dark] {
            let k = kit_for(t);
            let p = k.palette;
            assert!(contrast(p.accent_text, p.accent) >= 4.5, "{t:?} button text");
            assert!(contrast(k.ink.accent, p.panel) >= 4.5, "{t:?} ink on panel");
            assert!(contrast(k.ink.accent, p.accent_soft) >= 4.5, "{t:?} ink on soft");
            assert!(contrast(p.text, p.accent_soft) >= 7.0, "{t:?} text on selection");
        }
    }
}
