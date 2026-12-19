//! The panel on the right: a closer look at what's selected.

use super::*;
use crate::preview::Body;

/// Holding an arrow key shouldn't read every file it passes.
const PAUSE: Duration = Duration::from_millis(70);
/// Room for the details, the same for every file so they don't jump around.
const DETAILS: f32 = 245.0;

impl App {
    pub(super) fn inspector(&mut self, ui: &mut egui::Ui) {
        let pal = palette(ui);
        let hidden = self.config.hidden;
        let t = self.tab();
        if t.drives() {
            ui.heading("This computer");
            ui.weak("Open a drive to see what's on it.");
            return;
        }
        let chosen = t.stats();
        if chosen.count > 1 {
            ui.heading(format!("{} selected", count(chosen.count, "item")));
            ui.weak(format!("{}, {}", count(chosen.files, "file"), fmt_size(chosen.bytes)));
            return;
        }
        let one = (chosen.count == 1)
            .then(|| {
                t.cursor
                    .and_then(|c| t.row(c))
                    .filter(|e| t.selected.contains(&e.rel))
                    .or_else(|| t.entries.iter().find(|e| t.selected.contains(&e.rel)))
            })
            .flatten()
            .cloned();
        let (entry, path) = match one {
            Some(e) => {
                let p = t.dir.join(&e.rel);
                (e, p)
            }
            None => {
                let changed = t.stamps.get(&t.dir).copied().flatten().and_then(|s| s.duration_since(std::time::UNIX_EPOCH).ok());
                let modified = changed.map_or(0, |d| d.as_secs() as i64);
                (Entry { text: t.title(), is_dir: true, modified, ..Default::default() }, t.dir.clone())
            }
        };
        if self.preview.as_ref().is_none_or(|p| p.path != path || p.modified != entry.modified) {
            let same = self.preview_next.as_ref().filter(|(p, m, _)| *p == path && *m == entry.modified);
            let since = same.map_or_else(Instant::now, |n| n.2);
            self.preview_next = Some((path.clone(), entry.modified, since));
            match PAUSE.checked_sub(since.elapsed()) {
                Some(left) => ui.ctx().request_repaint_after(left),
                None => {
                    let (kind, ctx) = (self.programs.type_of(&entry.text, entry.is_dir), self.ctx.clone());
                    self.preview = Some(Preview::start(path.clone(), entry.modified, kind, hidden, move || ctx.request_repaint()));
                }
            }
        }
        if let Some(p) = &mut self.preview {
            p.poll();
        }
        let name = entry.text.rsplit('/').next().unwrap_or(&entry.text).to_string();
        ui.add(egui::Label::new(RichText::new(name).size(16.0).strong()).truncate());
        ui.add_space(4.0);
        // Taken out while it's drawn, so thumbnails can be asked for.
        let preview = self.preview.take();
        let shown = preview.as_ref().filter(|p| p.path == path && p.modified == entry.modified);
        let (room, _) = ui.allocate_exact_size(vec2(ui.available_width(), (ui.available_height() - DETAILS).max(60.0)), Sense::hover());
        ui.painter().rect(room, 8.0, pal.card, Stroke::new(1.0, pal.card_stroke), egui::StrokeKind::Inside);
        // Drawn into the space just taken, so what follows stays below it whatever is shown.
        let mut inside = ui.new_child(UiBuilder::new().max_rect(room.shrink(8.0)).id_salt("body"));
        {
            let ui = &mut inside;
            ui.set_clip_rect(room.shrink(1.0));
            match shown.and_then(|p| p.body.as_ref()) {
                Some(Body::Text(lines, cut)) => {
                    ui.spacing_mut().item_spacing.y = 2.0;
                    let height = ui.text_style_height(&egui::TextStyle::Monospace);
                    egui::ScrollArea::both().id_salt(&path).auto_shrink([false, false]).show_rows(
                        ui,
                        height,
                        lines.len() + usize::from(*cut),
                        |ui, range| {
                            for i in range {
                                let l = lines
                                    .get(i)
                                    .map_or_else(|| RichText::new("Only the beginning is shown.").weak(), |l| RichText::new(l).monospace());
                                ui.add(egui::Label::new(l).extend());
                            }
                        },
                    );
                }
                Some(Body::Folder(list)) if !list.is_empty() => {
                    egui::ScrollArea::vertical().id_salt(&path).auto_shrink([false, false]).show_rows(ui, 22.0, list.len(), |ui, range| {
                        for e in &list[range] {
                            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
                            let c = pos2(r.left() + 10.0, r.center().y);
                            if e.is_dir {
                                folder_icon(ui.painter(), c, pal.accent, e.is_link)
                            } else {
                                file_icon(ui.painter(), c, pal.weak, e.is_link)
                            }
                            text(ui.painter(), pos2(r.left() + 24.0, r.center().y), r.width() - 28.0, &e.text, 13.0, pal.text);
                        }
                    });
                }
                None => {}
                Some(_) => {
                    self.picture(ui, &entry, &path, room.shrink(10.0), 1.0, &pal);
                }
            }
        }
        ui.add_space(8.0);
        egui::ScrollArea::vertical().id_salt("details").auto_shrink([false, false]).show(ui, |ui| {
            let mut rows: Vec<(&str, String)> = vec![];
            if let Some(p) = shown {
                if let Some((files, bytes, done)) = p.sum {
                    rows.push(("Contains", format!("{}, {}{}", count(files, "file"), fmt_size(bytes), if done { "" } else { " so far…" })));
                }
                rows.extend(p.details.iter().cloned());
            }
            ui.spacing_mut().item_spacing.y = 4.0;
            for (name, value) in rows {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(vec2(84.0, 18.0), Sense::hover());
                    text(ui.painter(), pos2(r.left(), r.center().y), 84.0, name, 12.5, pal.weak);
                    ui.add(egui::Label::new(RichText::new(value).size(12.5)).truncate());
                });
            }
        });
        self.preview = preview;
    }
}
