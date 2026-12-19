//! Look and feel: neutral greys plus the system accent, or monochrome without one.

use crate::config::{Colours, Style};
use crate::{plasma, system_accent};
use eframe::egui::{self, Color32, CornerRadius, Stroke, Theme};
use std::sync::RwLock;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    pub bg: Color32,
    pub card: Color32,
    pub card_stroke: Color32,
    pub text: Color32,
    pub weak: Color32,
    pub accent: Color32,
    pub track: Color32,
}

pub const DARK: Palette = Palette {
    bg: Color32::from_gray(0x17),
    card: Color32::from_gray(0x20),
    card_stroke: Color32::from_gray(0x30),
    text: Color32::from_gray(0xe8),
    weak: Color32::from_gray(0xa0),
    accent: Color32::from_gray(0xe6),
    track: Color32::from_gray(0x2e),
};

pub const LIGHT: Palette = Palette {
    bg: Color32::from_gray(0xf4),
    card: Color32::WHITE,
    card_stroke: Color32::from_gray(0xe2),
    text: Color32::from_gray(0x22),
    weak: Color32::from_gray(0x68),
    accent: Color32::from_gray(0x1f),
    track: Color32::from_gray(0xeb),
};

/// The light and the dark palette in use.
static NOW: RwLock<[Palette; 2]> = RwLock::new([LIGHT, DARK]);

fn work_out(dark: bool, own: &Colours) -> Palette {
    let mut p = if dark { DARK } else { LIGHT };
    if let Some(s) = plasma::get().filter(|s| s.dark == dark) {
        p = s.palette;
    } else if let Some(c) = system_accent::get() {
        p.accent = system_accent::readable(c, dark);
    }
    let color = |c: Option<[u8; 3]>, usual| c.map_or(usual, |[r, g, b]| Color32::from_rgb(r, g, b));
    p.accent = color(own.accent, p.accent);
    p.bg = color(own.background, p.bg);
    p.card = color(own.panes, p.card);
    p.text = color(own.text, p.text);
    if own.panes.is_some() || own.text.is_some() {
        // The shades in between have to suit whatever was chosen.
        let mix = |t: f32| p.card.lerp_to_gamma(p.text, t);
        (p.card_stroke, p.track, p.weak) = (mix(0.14), mix(0.09), mix(0.62));
    }
    p
}

pub fn palette(ui: &egui::Ui) -> Palette {
    NOW.read().unwrap()[usize::from(ui.visuals().dark_mode)]
}

/// For problems.
pub fn red(ui: &egui::Ui) -> Color32 {
    if let Some(s) = plasma::get().filter(|s| s.dark == ui.visuals().dark_mode) {
        return s.red;
    }
    if ui.visuals().dark_mode { Color32::from_rgb(0xec, 0x64, 0x5e) } else { Color32::from_rgb(0xc0, 0x26, 0x24) }
}

pub fn usual(dark: bool) -> Palette {
    work_out(dark, &Colours::default())
}

pub type Styled = Option<(Style, Option<Color32>, u32)>;

/// Restyles the widgets if the system accent or the settings have changed since the last frame.
pub fn refresh(ctx: &egui::Context, style: &Style, last: &mut Styled) {
    let now = Some((*style, system_accent::get(), plasma::version()));
    if now != *last {
        *last = now;
        apply(ctx, style);
    }
}

fn apply(ctx: &egui::Context, own: &Style) {
    let [light, dark] = [work_out(false, &own.light), work_out(true, &own.dark)];
    *NOW.write().unwrap() = [light, dark];
    ctx.set_zoom_factor(if own.scale.is_finite() { own.scale.clamp(0.5, 3.0) } else { 1.0 });
    ctx.all_styles_mut(|style| {
        let usual = egui::Style::default();
        style.animation_time = if own.animations { usual.animation_time } else { 0.0 };
        style.scroll_animation = if own.animations { usual.scroll_animation } else { egui::style::ScrollAnimation::none() };
        style.interaction.tooltip_delay = if own.tips { usual.interaction.tooltip_delay } else { 1e6 };
        for (ts, font) in style.text_styles.iter_mut() {
            font.size = match ts {
                egui::TextStyle::Heading => 20.0,
                egui::TextStyle::Small => 11.5,
                egui::TextStyle::Monospace => 13.0,
                _ => 14.0,
            };
        }
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.window_margin = egui::Margin::same(16);
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.spacing.interact_size.y = 26.0;
    });
    for (theme, p) in [(Theme::Dark, dark), (Theme::Light, light)] {
        let dark = theme == Theme::Dark;
        ctx.style_mut_of(theme, |style| {
            let v = &mut style.visuals;
            v.panel_fill = p.bg;
            v.window_fill = p.card;
            v.extreme_bg_color = if dark { p.bg.lerp_to_gamma(Color32::BLACK, 0.2) } else { p.card };
            v.faint_bg_color = p.card.lerp_to_gamma(p.bg, 0.5);
            v.override_text_color = Some(p.text);
            v.weak_text_color = Some(p.weak);
            v.hyperlink_color = p.accent;
            v.selection.bg_fill = p.accent.gamma_multiply(if dark { 0.40 } else { 0.22 });
            v.selection.stroke = Stroke::new(1.0, p.text);
            v.window_stroke = Stroke::new(1.0, p.card_stroke);
            v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.card_stroke);
            let r = CornerRadius::same(6);
            for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
                w.corner_radius = r;
            }
            v.widgets.inactive.weak_bg_fill = p.track;
            v.widgets.inactive.bg_fill = p.track;
            v.widgets.inactive.bg_stroke = Stroke::new(1.0, p.card_stroke);
            v.widgets.hovered.weak_bg_fill = p.accent.gamma_multiply(0.25);
            v.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent.gamma_multiply(0.7));
            v.widgets.active.weak_bg_fill = p.accent.gamma_multiply(0.4);
            v.window_corner_radius = CornerRadius::same(10);
            v.menu_corner_radius = CornerRadius::same(8);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn own_colours_replace_the_usual_ones() {
        let own = Colours { panes: Some([0, 0, 0]), text: Some([200, 200, 200]), ..Default::default() };
        let p = work_out(false, &own);
        assert_eq!((p.card, p.text, p.bg), (Color32::BLACK, Color32::from_gray(200), LIGHT.bg));
        assert!(p.weak.r() > 90 && p.track.r() < 40, "{p:?}");
    }
}
