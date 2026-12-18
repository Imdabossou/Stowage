//! The window that shows what's in an archive.

use super::*;
use crate::archive::Item;
use std::collections::BTreeSet;
use std::sync::atomic::AtomicBool;

const LINE: f32 = 24.0;

struct Row {
    path: PathBuf,
    name: String,
    is_dir: bool,
    size: u64,
    modified: i64,
}

pub(super) struct Inside {
    archive: PathBuf,
    items: Vec<Item>,
    loading: Option<mpsc::Receiver<std::io::Result<Vec<Item>>>>,
    problem: Option<String>,
    dir: PathBuf,
    query: String,
    rows: Vec<Row>,
    chosen: BTreeSet<PathBuf>,
    last: usize,
    pub(super) rect: Rect,
    /// Keys go here and not to the pane behind, until a pane is clicked.
    active: bool,
    stop: Arc<AtomicBool>,
}

impl Drop for Inside {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

fn box_id() -> egui::Id {
    egui::Id::unique("archive-box")
}

/// What's directly in `dir`, or everything that matches `query`. Archives may leave out the folders
/// themselves, so those are worked out from what's in them.
fn rows(items: &[Item], dir: &Path, query: &str) -> Vec<Row> {
    let mut found: BTreeMap<PathBuf, Row> = BTreeMap::new();
    let mut scores: Vec<(i32, Row)> = vec![];
    for i in items {
        let row = |path: PathBuf, name: String, is_dir, size, modified| Row { path, name, is_dir, size, modified };
        if !query.is_empty() {
            let name = listing::display(&i.path);
            if let Some(s) = score(query, &name) {
                scores.push((s, row(i.path.clone(), name, i.is_dir, i.size, i.modified)));
            }
            continue;
        }
        let Ok(rest) = i.path.strip_prefix(dir) else { continue };
        let Some(first) = rest.components().next() else { continue };
        let path = dir.join(first);
        let itself = path == i.path;
        let r = found.entry(path.clone()).or_insert_with(|| {
            row(path, listing::display(Path::new(first.as_os_str())), !itself || i.is_dir, 0, if itself { i.modified } else { 0 })
        });
        // A folder shows how much is in it.
        r.size += if i.is_dir { 0 } else { i.size };
        if itself {
            r.modified = i.modified;
        }
    }
    if !query.is_empty() {
        scores.sort_by_key(|s| -s.0);
        scores.truncate(5000);
        return scores.into_iter().map(|s| s.1).collect();
    }
    let mut v: Vec<Row> = found.into_values().collect();
    v.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then_with(|| listing::natural(&a.name, &b.name)));
    v
}

impl Inside {
    pub(super) fn open(archive: PathBuf, ctx: &egui::Context) -> Inside {
        let (tx, rx) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (a, s, c) = (archive.clone(), stop.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(archive::list(&a, &s));
            c.request_repaint();
        });
        Inside {
            archive,
            items: vec![],
            loading: Some(rx),
            problem: None,
            dir: PathBuf::new(),
            query: String::new(),
            rows: vec![],
            chosen: BTreeSet::new(),
            last: 0,
            rect: Rect::NOTHING,
            active: true,
            stop,
        }
    }

    /// Deals with the keys pressed, if this window has the keyboard. The second result is whether to close it.
    pub(super) fn keyboard(&mut self, ctx: &egui::Context) -> (bool, bool) {
        if let Some(p) = ctx.input(|i| i.pointer.any_pressed().then(|| i.pointer.interact_pos()).flatten()) {
            self.active = self.rect.contains(p);
        }
        if !self.active {
            return (false, false);
        }
        if ctx.memory(|m| m.has_focus(box_id())) {
            return (true, false);
        }
        let (close, all, up) = ctx.input(|i| (i.key_pressed(Key::Escape), i.modifiers.ctrl && i.key_pressed(Key::A), i.key_pressed(Key::Backspace)));
        if all {
            self.chosen = self.rows.iter().map(|r| r.path.clone()).collect();
        }
        if up && let Some(d) = self.dir.parent().map(Path::to_path_buf) {
            self.go(d);
        }
        (true, close)
    }

    fn update(&mut self) {
        self.rows = rows(&self.items, &self.dir, self.query.trim());
        self.chosen.clear();
        self.last = 0;
    }

    fn go(&mut self, dir: PathBuf) {
        self.dir = dir;
        self.query.clear();
        self.update();
    }

    fn click(&mut self, i: usize, toggle: bool, range: bool) {
        let path = self.rows[i].path.clone();
        if range {
            let (a, b) = (self.last.min(i), self.last.max(i));
            if !toggle {
                self.chosen.clear();
            }
            self.chosen.extend(self.rows[a..=b].iter().map(|r| r.path.clone()));
            return;
        }
        self.last = i;
        if !toggle {
            self.chosen.clear();
            self.chosen.insert(path);
        } else if !self.chosen.remove(&path) {
            self.chosen.insert(path);
        }
    }
}

impl App {
    pub(super) fn archive_window(&mut self, ctx: &egui::Context) {
        let Some(mut a) = self.inside.take() else { return };
        if let Some(r) = a.loading.as_ref().and_then(|r| r.try_recv().ok()) {
            a.loading = None;
            match r {
                Ok(items) => a.items = items,
                Err(e) => a.problem = Some(format!("This can't be opened: {e}.")),
            }
            a.update();
        }
        let mut open = true;
        let name = listing::display(Path::new(a.archive.file_name().unwrap_or_default()));
        let shown = egui::Window::new(name)
            .id(egui::Id::unique("archive"))
            .open(&mut open)
            .collapsible(false)
            .default_size([560.0, 420.0])
            .default_pos(ctx.content_rect().center() - vec2(290.0, 240.0))
            .min_size([380.0, 240.0])
            .show(ctx, |ui| self.archive_body(ui, &mut a));
        if let Some(r) = shown {
            a.rect = r.response.rect;
        }
        if open {
            self.inside = Some(a);
        }
    }

    fn archive_body(&mut self, ui: &mut egui::Ui, a: &mut Inside) {
        let pal = palette(ui);
        ui.horizontal(|ui| {
            let up = ui.add_enabled(a.dir.parent().is_some() || !a.query.is_empty(), egui::Button::new("").min_size(vec2(28.0, 26.0)));
            arrow(ui.painter(), up.rect.center(), vec2(0.0, -1.0), if up.enabled() { pal.text } else { pal.weak.gamma_multiply(0.45) });
            if up.on_hover_text("Parent folder").clicked() {
                let to = if a.query.is_empty() { a.dir.parent().unwrap_or(Path::new("")).to_path_buf() } else { a.dir.clone() };
                a.go(to);
            }
            let width = ui.available_width() - 190.0;
            let (r, _) = ui.allocate_exact_size(vec2(width.max(40.0), 26.0), Sense::hover());
            let here = if a.dir.as_os_str().is_empty() { "Top of the archive".into() } else { listing::display(&a.dir) };
            text(ui.painter(), r.left_center(), r.width(), &here, 14.0, pal.weak);
            if ui.add(egui::TextEdit::singleline(&mut a.query).id(box_id()).hint_text("Find in the archive").desired_width(170.0)).changed() {
                a.update();
            }
        });
        let room = (ui.available_height() - 40.0).max(80.0);
        let mut go = None;
        let mut click = None;
        ui.allocate_ui(vec2(ui.available_width(), room), |ui| {
            ui.set_min_height(room);
            ui.spacing_mut().item_spacing.y = 0.0;
            if a.rows.is_empty() {
                let msg = match &a.problem {
                    Some(p) => p.as_str(),
                    None if a.loading.is_some() => "Reading…",
                    None if a.query.is_empty() => "There's nothing in it.",
                    None => "Nothing matches.",
                };
                ui.add_space(12.0);
                ui.weak(msg);
                return;
            }
            egui::ScrollArea::vertical().auto_shrink([false, false]).id_salt(&a.dir).show_rows(ui, LINE, a.rows.len(), |ui, range| {
                for i in range {
                    let row = &a.rows[i];
                    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), LINE), Sense::click_and_drag());
                    let on = a.chosen.contains(&row.path);
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, on, &row.name));
                    let p = ui.painter();
                    if on || r.hovered() {
                        p.rect_filled(rect, 5.0, if on { pal.accent.gamma_multiply(0.22) } else { pal.track.gamma_multiply(0.6) });
                    }
                    let (y, right) = (rect.center().y, rect.right() - EDGE);
                    if row.is_dir {
                        folder_icon(p, pos2(rect.left() + 14.0, y), pal.accent, false);
                    } else {
                        file_icon(p, pos2(rect.left() + 14.0, y), pal.weak, false);
                    }
                    text(p, pos2(rect.left() + 30.0, y), rect.width() - 250.0, &row.name, 13.5, pal.text);
                    let small = FontId::proportional(12.0);
                    p.text(pos2(right - 130.0, y), Align2::RIGHT_CENTER, fmt_size(row.size), small.clone(), pal.weak);
                    if row.modified > 0 {
                        p.text(pos2(right, y), Align2::RIGHT_CENTER, fmt_time(row.modified), small, pal.weak);
                    }
                    let m = ui.input(|i| i.modifiers);
                    if r.double_clicked() && row.is_dir {
                        go = Some(row.path.clone());
                    } else if r.clicked() {
                        click = Some((i, m.ctrl, m.shift));
                    }
                    if r.drag_started_by(egui::PointerButton::Primary) {
                        if !on {
                            click = Some((i, false, false));
                        }
                        let picks = if on { a.chosen.iter().cloned().collect() } else { vec![row.path.clone()] };
                        DragAndDrop::set_payload(ui.ctx(), Drag::Packed { archive: a.archive.clone(), picks });
                    }
                }
            });
        });
        if let Some((i, toggle, range)) = click {
            a.click(i, toggle, range);
        }
        if let Some(d) = go {
            a.go(d);
        }
        ui.horizontal(|ui| {
            let some = !a.chosen.is_empty();
            // Always the same width, so it doesn't move when something is selected.
            let label = if some { "Unpack the selected" } else { "Unpack everything" };
            let tip = "Into the folder that's open in the active pane";
            let ready = !a.items.is_empty();
            if ui.add_enabled(ready, egui::Button::new(label).min_size(vec2(170.0, 0.0))).on_hover_text(tip).clicked() {
                let dest = self.tab().dir.clone();
                self.worker.submit(Job::Extract { archive: a.archive.clone(), picks: a.chosen.iter().cloned().collect(), dest });
            }
            ui.weak("Or drag items to a folder.");
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shows_one_folder_at_a_time() {
        let item = |p: &str, is_dir, size| Item { path: p.into(), is_dir, size, modified: 5 };
        let items = [item("b.txt", false, 1), item("d/x/1", false, 10), item("d/y", false, 5), item("e", true, 0)];
        let show = |dir: &str, q: &str| rows(&items, Path::new(dir), q).into_iter().map(|r| (r.name, r.is_dir, r.size)).collect::<Vec<_>>();
        assert_eq!(show("", ""), [("d".into(), true, 15), ("e".into(), true, 0), ("b.txt".into(), false, 1)]);
        assert_eq!(show("d", ""), [("x".into(), true, 10), ("y".into(), false, 5)]);
        assert_eq!(show("d", "b.txt"), [("b.txt".into(), false, 1)]);
    }
}
