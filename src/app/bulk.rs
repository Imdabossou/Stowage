//! Renaming many files at once.

use super::*;
use crate::rename::{self, Case, Item, Rule};

pub(super) struct Bulk {
    items: Vec<Item>,
    rule: Rule,
    names: Vec<OsString>,
    problems: Vec<Option<&'static str>>,
    fresh: bool,
}

impl Bulk {
    /// Everything selected, in the order it's shown, so the numbers follow the list.
    pub(super) fn new(t: &Tab) -> Bulk {
        let items = t
            .view
            .iter()
            .map(|&i| &t.entries[i])
            .filter(|e| t.selected.contains(&e.rel))
            .map(|e| Item { path: t.dir.join(&e.rel), is_dir: e.is_dir, modified: e.modified })
            .collect();
        let mut b = Bulk { items, rule: Rule::default(), names: vec![], problems: vec![], fresh: true };
        b.update();
        b
    }

    fn update(&mut self) {
        self.names = self.rule.names(&self.items);
        self.problems = rename::problems(&self.job());
    }

    fn job(&self) -> Vec<(PathBuf, OsString)> {
        self.items.iter().map(|i| i.path.clone()).zip(self.names.iter().cloned()).collect()
    }
}

impl App {
    pub(super) fn bulk_dialog(&mut self, ctx: &egui::Context, b: &mut Bulk) -> bool {
        let bad = b.problems.iter().flatten().count();
        let changed = b.items.iter().zip(&b.names).filter(|(i, n)| i.path.file_name() != Some(n)).count();
        let done = modal(ctx, "bulk", 720.0, |ui| {
            let pal = palette(ui);
            ui.heading(format!("Rename {}", count(b.items.len(), "item")));
            let mut edited = false;
            let mut enter = false;
            let label = |ui: &mut egui::Ui, s: &str| {
                let (r, _) = ui.allocate_exact_size(vec2(90.0, 26.0), Sense::hover());
                text(ui.painter(), r.left_center(), 90.0, s, 14.0, pal.text);
            };
            ui.horizontal(|ui| {
                label(ui, "New name");
                let r = ui.add(egui::TextEdit::singleline(&mut b.rule.pattern).id(egui::Id::unique("bulk-pattern")).desired_width(f32::INFINITY));
                if std::mem::take(&mut b.fresh) {
                    r.request_focus();
                }
                edited |= r.changed();
                enter |= r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            });
            ui.horizontal(|ui| {
                label(ui, "Add");
                for (word, tip) in [
                    ("{name}", "The old name"),
                    ("{ext}", "The ending. Without it, the old ending stays where it is"),
                    ("{n}", "A number"),
                    ("{n:3}", "A number, at least three digits long"),
                    ("{date}", "When it was last changed"),
                    ("{time}", "The time it was last changed"),
                    ("{id}", "Eight letters and digits, different for every file"),
                ] {
                    if ui.small_button(word).on_hover_text(tip).clicked() {
                        b.rule.pattern.push_str(word);
                        edited = true;
                    }
                }
            });
            ui.horizontal(|ui| {
                label(ui, "Replace");
                edited |= ui.add(egui::TextEdit::singleline(&mut b.rule.find).hint_text("this").desired_width(180.0)).changed();
                ui.label("with");
                edited |= ui.add(egui::TextEdit::singleline(&mut b.rule.replace).hint_text("nothing").desired_width(180.0)).changed();
            });
            ui.horizontal(|ui| {
                label(ui, "Letters");
                for (c, name) in [(Case::Keep, "As they are"), (Case::Lower, "lower case"), (Case::Upper, "UPPER CASE"), (Case::Title, "Every Word")]
                {
                    edited |= ui.selectable_value(&mut b.rule.case, c, name).changed();
                }
                ui.add_space(12.0);
                ui.label("Count from");
                edited |= ui.add(egui::DragValue::new(&mut b.rule.start)).changed();
            });
            if edited {
                b.update();
            }
            ui.separator();
            let height = (ctx.content_rect().height() - 380.0).clamp(100.0, 340.0);
            let half = ui.available_width() / 2.0 - 12.0;
            egui::ScrollArea::vertical().max_height(height).min_scrolled_height(height).auto_shrink([false, false]).show_rows(
                ui,
                22.0,
                b.items.len(),
                |ui, range| {
                    for i in range {
                        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                        let (y, p) = (r.center().y, ui.painter());
                        let old = listing::display(Path::new(b.items[i].path.file_name().unwrap_or_default()));
                        let new = listing::display(Path::new(&b.names[i]));
                        text(p, pos2(r.left(), y), half - 24.0, &old, 13.0, pal.weak);
                        arrow(p, pos2(r.left() + half - 8.0, y), vec2(1.0, 0.0), pal.weak.gamma_multiply(0.6));
                        let room = if b.problems[i].is_some() { half - 100.0 } else { half };
                        text(p, pos2(r.left() + half + 12.0, y), room, &new, 13.0, if old == new { pal.weak } else { pal.text });
                        if let Some(problem) = b.problems[i] {
                            p.text(pos2(r.right() - 14.0, y), Align2::RIGHT_CENTER, problem, FontId::proportional(12.0), theme::red(ui));
                        }
                    }
                },
            );
            let note = match bad {
                0 if changed == 0 => "Nothing changes yet.".into(),
                0 => format!("{} will be renamed. Undo gives the old names back.", count(changed, "item")),
                _ => format!("{} can't be used. Fix that first, and then all of them are renamed together.", count(bad, "name")),
            };
            ui.weak(note);
            let ok = bad == 0 && changed > 0;
            ui.horizontal(|ui| {
                let go = ui.add_enabled(ok, egui::Button::new("Rename")).clicked();
                if ui.button("Cancel").clicked() { 2 } else { i32::from(ok && (go || enter)) }
            })
            .inner
        });
        if done == Some(1) {
            self.worker.submit(Job::RenameMany(b.job()));
        }
        done == Some(0)
    }
}
