//! The page with every drive, and how full each one is.

use super::*;

const HEADS: [(&str, f32); 4] = [("Format", 90.0), ("Free", 84.0), ("Size", 84.0), ("Used", 220.0)];

impl App {
    pub(super) fn overview(&mut self, ui: &mut egui::Ui, t: &mut Tab, area: Rect) {
        let pal = palette(ui);
        let (drives, disks, space) = {
            let w = self.watch.lock().unwrap();
            (w.drives.clone(), w.disks.clone(), w.space.clone())
        };
        let mut heads = HEADS.to_vec();
        while heads.len() > 1 && area.width() - heads.iter().map(|h| h.1).sum::<f32>() < 190.0 {
            heads.remove(0);
        }
        let name_w = area.width() - heads.iter().map(|h| h.1).sum::<f32>();
        let y = area.top() + 14.0;
        ui.painter().text(pos2(area.left() + 34.0, y), Align2::LEFT_CENTER, "Name", FontId::proportional(13.0), pal.text);
        let mut x = area.left() + name_w;
        for (h, w) in &heads {
            ui.painter().text(pos2(x + 8.0, y), Align2::LEFT_CENTER, *h, FontId::proportional(13.0), pal.text);
            x += w;
        }
        let spare: Vec<_> = disks.iter().filter(|d| d.mounted.is_none()).collect();
        let total = drives.len() + spare.len();
        t.drive = t.drive.min(total.saturating_sub(1));
        let row = self.config.style.row.max(24.0) + 6.0;
        ui.scope_builder(UiBuilder::new().max_rect(area.with_min_y(area.top() + 30.0)), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                for i in 0..total {
                    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), row), Sense::click());
                    let p = drives.get(i);
                    let name = p.map_or_else(|| spare[i - drives.len()].name.clone(), |p| p.name.clone());
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, i == t.drive, &name));
                    if r.hovered() {
                        ui.painter().rect_filled(rect, 5.0, pal.track.gamma_multiply(0.6));
                    }
                    if i == t.drive {
                        ui.painter().rect_stroke(rect, 5.0, Stroke::new(1.0, pal.accent.gamma_multiply(0.8)), egui::StrokeKind::Inside);
                    }
                    let icon = p.map_or("drive-removable-media drive-harddisk", |p| p.icon);
                    self.icon(ui, icon, pos2(rect.left() + 18.0, rect.center().y), 20.0, if p.is_some() { 1.0 } else { 0.5 }, true);
                    let color = if p.is_some() { pal.text } else { pal.weak };
                    text(ui.painter(), pos2(rect.left() + 34.0, rect.center().y), name_w - 44.0, &name, 14.0, color);
                    let s = p.and_then(|p| space.get(&p.path)).filter(|s| s.total > 0);
                    let mut x = area.left() + name_w + 8.0;
                    for (h, w) in &heads {
                        let cell = match (*h, s) {
                            ("Free", Some(s)) => fmt_size(s.free),
                            ("Size", Some(s)) => fmt_size(s.total),
                            ("Format", Some(s)) => s.format.clone(),
                            ("Used", Some(s)) => {
                                let r = Rect::from_min_size(pos2(x, rect.top() + 5.0), vec2(w - 20.0, row - 10.0));
                                bar(ui.painter(), r, s.used(), &pal);
                                ui.painter().text(
                                    r.center(),
                                    Align2::CENTER_CENTER,
                                    format!("{:.1}%", s.used() * 100.0),
                                    FontId::proportional(12.5),
                                    pal.text,
                                );
                                String::new()
                            }
                            ("Used", None) if p.is_none() => "Not open yet".into(),
                            _ => String::new(),
                        };
                        text(ui.painter(), pos2(x, rect.center().y), w - 12.0, &cell, 13.0, pal.weak);
                        x += w;
                    }
                    if r.clicked() {
                        t.drive = i;
                    }
                    if r.double_clicked() {
                        self.todo.push(Todo::OpenDrive(i));
                    }
                    if r.middle_clicked()
                        && let Some(p) = p
                    {
                        self.todo.push(Todo::OpenTab(p.path.clone()));
                    }
                }
            });
        });
    }

    /// Opens a line of that page, putting the drive in use first if needed.
    pub(super) fn open_drive(&mut self, i: usize) {
        let (path, device) = {
            let w = self.watch.lock().unwrap();
            let spare = i.checked_sub(w.drives.len()).and_then(|n| w.disks.iter().filter(|d| d.mounted.is_none()).nth(n));
            (w.drives.get(i).map(|p| p.path.clone()), spare.map(|d| d.device.clone()))
        };
        if let Some(p) = path {
            self.go(p);
        } else if let Some(d) = device {
            self.todo.push(Todo::Mount(d));
        }
    }
}
