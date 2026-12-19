//! The window's own edges and buttons, for when the tabs take the place of the title bar, and
//! the notices that come up over the files.

use super::*;
use egui::ViewportCommand as Command;

/// The height of the tabs, and of the bar below them.
pub(super) const STRIP: f32 = 40.0;
const BUTTON: f32 = 42.0;
/// How long a notice stays.
const STAY: Duration = Duration::from_secs(7);

impl App {
    /// Works out where the window's buttons go, before anything is drawn around them.
    pub(super) fn plan_frame(&mut self, ctx: &egui::Context) {
        let bar = self.config.style.title_bar;
        if self.bar != bar {
            self.bar = bar;
            ctx.send_viewport_cmd(Command::Decorations(bar));
        }
        let all = ctx.content_rect();
        let width = if bar { 0.0 } else { BUTTON * 3.0 };
        self.controls = Rect::from_min_max(pos2(all.right() - width, all.top()), pos2(all.right(), all.top() + STRIP));
    }

    /// Empty parts of the top move the window, like a title bar.
    pub(super) fn grab(&mut self, r: &egui::Response) {
        if self.config.style.title_bar {
            return;
        }
        if r.drag_started_by(egui::PointerButton::Primary) {
            self.ctx.send_viewport_cmd(Command::StartDrag);
            self.handed_over = true;
        }
        if r.double_clicked() {
            let max = self.ctx.input(|i| i.viewport().maximized.unwrap_or(false));
            self.ctx.send_viewport_cmd(Command::Maximized(!max));
        }
    }

    pub(super) fn frame(&mut self, ui: &mut egui::Ui) {
        if self.config.style.title_bar {
            return;
        }
        let (ctx, pal) = (ui.ctx().clone(), palette(ui));
        let max = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        for (i, (g, tip, cmd)) in [
            (Glyph::Minimise, "Minimise", Command::Minimized(true)),
            (if max { Glyph::Restore } else { Glyph::Maximise }, if max { "Restore" } else { "Maximise" }, Command::Maximized(!max)),
            (Glyph::Close, "Close", Command::Close),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = Rect::from_min_size(self.controls.min + vec2(BUTTON * i as f32, 0.0), vec2(BUTTON, STRIP - 1.0));
            let r = ui.interact(rect, egui::Id::unique(("window", i)), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, tip));
            if r.hovered() {
                ui.painter().rect_filled(rect, 0.0, if i == 2 { theme::red(ui) } else { pal.track });
            }
            glyph(ui.painter(), rect.center(), g, if r.hovered() && i == 2 { Color32::WHITE } else { pal.text });
            if r.on_hover_text(tip).clicked() {
                ctx.send_viewport_cmd(cmd);
            }
        }
        if max || ctx.input(|i| i.viewport().fullscreen.unwrap_or(false)) {
            return;
        }
        let all = ctx.content_rect();
        ui.painter().rect_stroke(all, 0.0, Stroke::new(1.0, pal.card_stroke), egui::StrokeKind::Inside);
        // Drawn last, so the edges are on top of whatever reaches them.
        use egui::{CursorIcon as C, ResizeDirection as D};
        let (e, k) = (4.0, 12.0);
        let (l, t, r, b) = (all.left(), all.top(), all.right(), all.bottom());
        for (i, (x0, y0, x1, y1, way, icon)) in [
            (l + k, t, r - k, t + e, D::North, C::ResizeNorth),
            (l + k, b - e, r - k, b, D::South, C::ResizeSouth),
            (l, t + k, l + e, b - k, D::West, C::ResizeWest),
            (r - e, t + k, r, b - k, D::East, C::ResizeEast),
            (l, t, l + k, t + e, D::NorthWest, C::ResizeNorthWest),
            (r - k, t, r, t + e, D::NorthEast, C::ResizeNorthEast),
            (l, b - k, l + k, b, D::SouthWest, C::ResizeSouthWest),
            (r - k, b - k, r, b, D::SouthEast, C::ResizeSouthEast),
        ]
        .into_iter()
        .enumerate()
        {
            let r = ui.interact(Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)), egui::Id::unique(("edge", i)), Sense::drag());
            if r.hovered() {
                ctx.set_cursor_icon(icon);
            }
            if r.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(Command::BeginResize(way));
                self.handed_over = true;
            }
        }
    }

    /// What's going on and what just happened, floating over the bottom so nothing has to move.
    pub(super) fn notices(&mut self, ctx: &egui::Context) {
        if !self.message.0.is_empty() {
            let (text, error) = std::mem::take(&mut self.message);
            self.notice = Some((text, error, Instant::now()));
        }
        let busy = self.worker.busy();
        if let Some((_, false, since)) = &self.notice
            && !busy
        {
            match STAY.checked_sub(since.elapsed()) {
                Some(left) => ctx.request_repaint_after(left),
                None => self.notice = None,
            }
        }
        let begun = !self.begun.is_empty();
        if !busy && !begun && self.notice.is_none() {
            return;
        }
        let width = (ctx.content_rect().width() - 40.0).min(560.0);
        let at = egui::Area::new(egui::Id::unique("notice")).order(egui::Order::Foreground).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -STRIP - 12.0));
        at.show(ctx, |ui| {
            let pal = palette(ui);
            egui::Frame::popup(ui.style()).inner_margin(egui::Margin::symmetric(14, 8)).show(ui, |ui| {
                ui.allocate_ui_with_layout(vec2(width, 28.0), Layout::right_to_left(Align::Center), |ui| {
                    ui.set_min_width(width);
                    if busy {
                        if ui.button("Cancel").clicked() {
                            self.worker.progress.cancel();
                        }
                    } else if self.notice.as_ref().is_some_and(|n| n.1) {
                        if glyph_button(ui, Glyph::Close, "Close", true, false).clicked() {
                            self.notice = None;
                        }
                    } else {
                        let last = self.undo.last().map(|r| r.label.clone());
                        // Only beside the news of the change it would undo.
                        let fits = last.is_some() && self.notice.as_ref().map(|n| &n.0) == last.as_ref();
                        if ui.add_enabled(fits, egui::Button::new("Undo")).clicked() {
                            self.todo.push(Todo::Run(Action::Undo));
                        }
                    }
                    let p = &self.worker.progress;
                    let (done, total) = (p.done.load(Ordering::Relaxed), p.total.load(Ordering::Relaxed));
                    let (message, error) = if begun {
                        (format!("{} … press the next key", keys::show(&self.begun)), false)
                    } else if busy {
                        let mut s = p.label.lock().unwrap().clone();
                        if total > 0 {
                            let (bar_at, _) = ui.allocate_exact_size(vec2(120.0, 6.0), Sense::hover());
                            bar(ui.painter(), bar_at, done as f32 / total as f32, &pal);
                            s.push_str(&format!("   {} of {}", fmt_size(done.min(total)), fmt_size(total)));
                        }
                        (s, false)
                    } else {
                        self.notice.as_ref().map(|n| (n.0.clone(), n.1)).unwrap_or_default()
                    };
                    let color = if error { theme::red(ui) } else { pal.text };
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(&message).color(color)).truncate()).on_hover_text(&message);
                    });
                });
            });
        });
    }
}
