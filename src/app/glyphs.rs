//! Our own small symbols for buttons, drawn as lines so they're sharp at every size.

use super::*;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Glyph {
    Menu,
    Panel,
    Search,
    Clock,
    Bookmark(bool),
    Drive,
    Folder,
    File,
    Lock(bool),
    Point(egui::Vec2),
    Chevron(egui::Vec2),
    Plus,
    Close,
    Minimise,
    Maximise,
    Restore,
    Split,
    Lines,
    Filter(bool),
    Dots,
    Branch,
}

pub(super) const DOWN: egui::Vec2 = vec2(0.0, 1.0);
pub(super) const RIGHT: egui::Vec2 = vec2(1.0, 0.0);

pub(super) fn glyph(p: &egui::Painter, c: Pos2, g: Glyph, color: Color32) {
    let s = Stroke::new(1.5, color);
    let at = |x: f32, y: f32| c + vec2(x, y);
    let line = |v: &[(f32, f32)]| {
        p.add(egui::Shape::line(v.iter().map(|&(x, y)| at(x, y)).collect(), s));
    };
    let shape = |v: &[(f32, f32)], fill: Color32| {
        p.add(egui::Shape::convex_polygon(v.iter().map(|&(x, y)| at(x, y)).collect(), fill, s));
    };
    let frame = |x: f32, y: f32, r: f32| p.rect_stroke(Rect::from_center_size(c, vec2(x, y)), r, s, egui::StrokeKind::Middle);
    let none = Color32::TRANSPARENT;
    match g {
        Glyph::Menu => [-5.0, 0.0, 5.0].iter().for_each(|&y| line(&[(-7.0, y), (7.0, y)])),
        Glyph::Panel => {
            frame(16.0, 13.0, 2.0);
            line(&[(-2.5, -6.5), (-2.5, 6.5)]);
        }
        Glyph::Search => {
            p.circle_stroke(at(-1.5, -1.5), 5.0, s);
            line(&[(2.2, 2.2), (6.5, 6.5)]);
        }
        Glyph::Clock => {
            p.circle_stroke(c, 6.5, s);
            line(&[(0.0, -3.5), (0.0, 0.5), (3.0, 2.0)]);
        }
        Glyph::Bookmark(on) => {
            if on {
                // In two halves: the notch makes it a shape that can't be filled in one go.
                for k in [-1.0, 1.0] {
                    let v = [at(0.0, -7.0), at(5.0 * k, -7.0), at(5.0 * k, 7.0), at(0.0, 3.0)];
                    p.add(egui::Shape::convex_polygon(v.into(), color, Stroke::NONE));
                }
            }
            line(&[(-5.0, -7.0), (5.0, -7.0), (5.0, 7.0), (0.0, 3.0), (-5.0, 7.0), (-5.0, -7.7)]);
        }
        Glyph::Drive => {
            frame(15.0, 10.0, 2.5);
            p.circle_filled(at(4.0, 1.5), 1.3, color);
        }
        Glyph::Folder => line(&[(-7.0, 5.5), (-7.0, -5.5), (-2.0, -5.5), (0.0, -3.5), (7.0, -3.5), (7.0, 5.5), (-7.7, 5.5)]),
        Glyph::File => line(&[(-5.0, -7.0), (1.5, -7.0), (5.0, -3.5), (5.0, 7.0), (-5.0, 7.0), (-5.0, -7.7)]),
        Glyph::Lock(on) => {
            p.rect_stroke(Rect::from_center_size(at(0.0, 3.0), vec2(12.0, 8.5)), 1.5, s, egui::StrokeKind::Middle);
            p.circle_filled(at(0.0, 3.0), 1.3, color);
            let end = if on { -1.5 } else { -4.0 };
            line(&[(-3.5, -1.5), (-3.5, -5.0), (-1.8, -7.0), (1.8, -7.0), (3.5, -5.0), (3.5, end)]);
        }
        Glyph::Point(way) => arrow(p, c, way, color),
        Glyph::Chevron(way) => {
            let side = way.rot90() * 4.0;
            p.add(egui::Shape::line(vec![c - way * 2.0 + side, c + way * 2.0, c - way * 2.0 - side], s));
        }
        Glyph::Plus => {
            line(&[(-5.5, 0.0), (5.5, 0.0)]);
            line(&[(0.0, -5.5), (0.0, 5.5)]);
        }
        Glyph::Close => {
            line(&[(-4.5, -4.5), (4.5, 4.5)]);
            line(&[(-4.5, 4.5), (4.5, -4.5)]);
        }
        Glyph::Minimise => line(&[(-5.0, 0.0), (5.0, 0.0)]),
        Glyph::Maximise => drop(frame(10.0, 10.0, 0.5)),
        Glyph::Restore => {
            p.rect_stroke(Rect::from_center_size(at(-1.5, 1.5), vec2(8.0, 8.0)), 0.5, s, egui::StrokeKind::Middle);
            line(&[(-2.5, -5.0), (5.0, -5.0), (5.0, 2.5)]);
        }
        Glyph::Split => {
            frame(15.0, 13.0, 2.0);
            line(&[(0.0, -6.5), (0.0, 6.5)]);
        }
        Glyph::Lines => {
            for y in [-5.0, 0.0, 5.0] {
                p.circle_filled(at(-6.5, y), 1.2, color);
                line(&[(-3.0, y), (7.0, y)]);
            }
        }
        Glyph::Filter(on) => {
            shape(&[(-6.0, -5.0), (6.0, -5.0), (0.0, 2.0)], if on { color } else { none });
            line(&[(0.0, 1.5), (0.0, 6.5)]);
        }
        Glyph::Dots => [-5.0, 0.0, 5.0].iter().for_each(|&y| {
            p.circle_filled(at(0.0, y), 1.5, color);
        }),
        Glyph::Branch => {
            line(&[(-5.5, -7.0), (-5.5, 5.0), (-1.0, 5.0)]);
            line(&[(-5.5, -2.0), (-1.0, -2.0)]);
            for y in [-2.0, 5.0] {
                p.rect_stroke(Rect::from_center_size(at(3.0, y), vec2(7.0, 4.0)), 1.0, s, egui::StrokeKind::Middle);
            }
        }
    }
}

/// A button with only a symbol on it. `on` gives it a background.
pub(super) fn glyph_button(ui: &mut egui::Ui, g: Glyph, tip: &str, enabled: bool, on: bool) -> egui::Response {
    let pal = palette(ui);
    let (rect, r) = ui.allocate_exact_size(vec2(30.0, 28.0), if enabled { Sense::click() } else { Sense::hover() });
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, enabled, on, tip));
    if on || (enabled && r.hovered()) {
        ui.painter().rect_filled(rect, 6.0, if on { pal.accent.gamma_multiply(0.3) } else { pal.track });
    }
    glyph(ui.painter(), rect.center(), g, if enabled { pal.text } else { pal.weak.gamma_multiply(0.5) });
    r.on_hover_text(tip)
}

/// The same, opening a menu. `stay` keeps it open while things in it are clicked.
pub(super) fn glyph_menu(ui: &mut egui::Ui, g: Glyph, tip: &str, stay: bool, add: impl FnOnce(&mut egui::Ui)) {
    use egui::containers::menu::{MenuButton, MenuConfig};
    let close = if stay { egui::PopupCloseBehavior::CloseOnClickOutside } else { egui::PopupCloseBehavior::CloseOnClick };
    let b = egui::Button::new("").frame(false).min_size(vec2(30.0, 28.0));
    let (r, _) = MenuButton::from_button(b).config(MenuConfig::new().close_behavior(close)).ui(ui, add);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
    let pal = palette(ui);
    if r.hovered() {
        ui.painter().rect_filled(r.rect, 6.0, pal.track);
    }
    glyph(ui.painter(), r.rect.center(), g, pal.text);
    r.on_hover_text(tip);
}

pub(super) fn bar(p: &egui::Painter, r: Rect, share: f32, pal: &Palette) {
    p.rect_filled(r.with_max_x(r.left() + r.width() * share.clamp(0.0, 1.0)), 2.0, pal.accent);
    p.rect_stroke(r, 2.0, Stroke::new(1.0, pal.card_stroke), egui::StrokeKind::Inside);
}
