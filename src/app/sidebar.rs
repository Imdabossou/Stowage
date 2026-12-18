//! The places on the left and the bar along the bottom.

use super::*;

impl App {
    pub(super) fn sidebar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label(RichText::new("stowage").size(19.0).strong().extra_letter_spacing(1.5));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Menu").on_hover_text(format!("Every command, and your folders ({})", self.config.keys.text(Action::Palette))).clicked()
                {
                    self.todo.push(Todo::Run(Action::Palette));
                }
            });
        });
        ui.add_space(8.0);
        let (places, drives, disks) = {
            let w = self.watch.lock().unwrap();
            (w.places.clone(), w.drives.clone(), w.disks.clone())
        };
        let pins: Vec<Place> = self
            .config
            .pins
            .iter()
            .map(|p| Place { name: listing::display(Path::new(p.file_name().unwrap_or(p.as_os_str()))), path: p.clone() })
            .collect();
        let here = self.tab().dir.clone();
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            for (title, list, pinned) in [("PLACES", places, false), ("DRIVES", drives, false), ("PINNED", pins, true)] {
                if list.is_empty() {
                    continue;
                }
                ui.add_space(6.0);
                ui.label(RichText::new(title).small().weak());
                for p in list {
                    let disk = disks.iter().find(|d| d.mounted.as_ref() == Some(&p.path) && p.path != Path::new("/"));
                    self.place_row(ui, &p, p.path == here, pinned, disk.map(|d| &*d.device));
                }
                if title == "DRIVES" {
                    for d in disks.iter().filter(|d| d.mounted.is_none()) {
                        self.spare_row(ui, d);
                    }
                }
            }
        });
    }

    pub(super) fn place_row(&mut self, ui: &mut egui::Ui, p: &Place, here: bool, pinned: bool, device: Option<&str>) {
        let pal = palette(ui);
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), self.config.style.row), Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, here, &p.name));
        if here || r.hovered() {
            ui.painter().rect_filled(rect, 6.0, if here { pal.accent.gamma_multiply(0.22) } else { pal.track });
        }
        folder_icon(ui.painter(), pos2(rect.left() + 16.0, rect.center().y), if here { pal.accent } else { pal.weak }, false);
        text(ui.painter(), pos2(rect.left() + 32.0, rect.center().y), rect.width() - 38.0, &p.name, 14.0, pal.text);
        self.drop_rows.push(Target { rect, path: p.path.clone(), run: false });
        if r.clicked() {
            self.todo.push(Todo::Open(p.path.clone(), true));
        }
        if r.middle_clicked() {
            self.todo.push(Todo::OpenTab(p.path.clone()));
        }
        r.on_hover_text(p.path.display().to_string()).context_menu(|ui| {
            if ui.button("Open in new tab").clicked() {
                self.todo.push(Todo::OpenTab(p.path.clone()));
            }
            if pinned && ui.button("Unpin").clicked() {
                self.config.pins.retain(|x| *x != p.path);
            }
            if let Some(d) = device
                && ui.button("Make safe to unplug").clicked()
            {
                self.todo.push(Todo::Unmount(d.into(), p.path.clone()));
            }
        });
    }

    /// A drive that's plugged in but not in use yet.
    fn spare_row(&mut self, ui: &mut egui::Ui, d: &drives::Drive) {
        let pal = palette(ui);
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), self.config.style.row), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &d.name));
        if r.hovered() {
            ui.painter().rect_filled(rect, 6.0, pal.track);
        }
        folder_icon(ui.painter(), pos2(rect.left() + 16.0, rect.center().y), pal.weak.gamma_multiply(0.5), false);
        text(ui.painter(), pos2(rect.left() + 32.0, rect.center().y), rect.width() - 38.0, &d.name, 14.0, pal.weak);
        if r.on_hover_text("Plugged in. Click to open it.").clicked() {
            self.todo.push(Todo::Mount(d.device.clone()));
        }
    }

    pub(super) fn status(&mut self, ui: &mut egui::Ui) {
        let pal = palette(ui);
        let busy = self.worker.busy();
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Always in the same place, so nothing jumps when work starts or ends.
            if ui.add_enabled(busy, egui::Button::new("Cancel")).clicked() {
                self.worker.progress.cancel();
            }
            if ui
                .add_enabled(!self.undo.is_empty(), egui::Button::new("Undo"))
                .on_hover_text(self.undo.last().map(|r| r.label.clone()).unwrap_or_default())
                .clicked()
            {
                self.todo.push(Todo::Run(Action::Undo));
            }
            let p = &self.worker.progress;
            let (done, total) = (p.done.load(Ordering::Relaxed), p.total.load(Ordering::Relaxed));
            let (rect, _) = ui.allocate_exact_size(vec2(160.0, 6.0), Sense::hover());
            if busy {
                ui.painter().rect_filled(rect, 3.0, pal.track);
                if total > 0 {
                    let share = (done as f32 / total as f32).min(1.0);
                    ui.painter().rect_filled(rect.with_max_x(rect.left() + rect.width() * share), 3.0, pal.accent);
                }
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let (msg, error) = if !self.begun.is_empty() {
                    (format!("{} … press the next key", keys::show(&self.begun)), false)
                } else if busy {
                    let mut s = p.label.lock().unwrap().clone();
                    if total > 0 {
                        s.push_str(&format!("   {} of {}", fmt_size(done.min(total)), fmt_size(total)));
                    }
                    (s, false)
                } else {
                    self.message.clone()
                };
                let red = theme::red(ui);
                ui.add(egui::Label::new(RichText::new(&msg).color(if error { red } else { pal.weak })).truncate());
            });
        });
    }
}
