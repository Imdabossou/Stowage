//! The places on the left.

use super::*;

/// What a line on the left stands for, which decides what its menu offers.
enum Line<'a> {
    Place,
    Pin,
    Lately(bool),
    Drive(Option<&'a str>),
}

pub(super) fn side_id() -> egui::Id {
    egui::Id::unique("places-filter")
}

impl App {
    /// The menu button and the one that hides the places.
    pub(super) fn corner(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing.x = 4.0;
        glyph_menu(ui, Glyph::Menu, "Menu", false, |ui| self.main_menu(ui));
        let tip = format!("{} ({})", Action::Places.label(), self.config.keys.text(Action::Places));
        if !self.config.no_places {
            let gap = ui.available_width() - 30.0;
            ui.add_space(gap.max(0.0));
        }
        if glyph_button(ui, Glyph::Panel, &tip, true, false).clicked() {
            self.todo.push(Todo::Run(Action::Places));
        }
    }

    fn main_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(290.0);
        self.menu(ui, &[Action::Palette, Action::GoTo, Action::FindTab]);
        ui.separator();
        self.menu(ui, &[Action::NewTab, Action::ReopenTab, Action::SplitRight, Action::SplitDown]);
        self.menu(ui, &[Action::Layouts, Action::SaveLayout]);
        ui.separator();
        let last = self.undo.last().map(|r| r.label.clone());
        let undo = egui::Button::new("Undo").shortcut_text(self.config.keys.text(Action::Undo));
        if ui.add_enabled(last.is_some(), undo).on_hover_text(last.unwrap_or_default()).clicked() {
            self.todo.push(Todo::Run(Action::Undo));
        }
        ui.separator();
        self.menu(ui, &[Action::Places, Action::Preview, Action::Hidden, Action::Settings]);
    }

    pub(super) fn sidebar(&mut self, ui: &mut egui::Ui) {
        let pal = palette(ui);
        let (top, r) = ui.allocate_exact_size(vec2(ui.available_width(), STRIP), Sense::click_and_drag());
        self.grab(&r);
        ui.scope_builder(UiBuilder::new().max_rect(top.shrink2(vec2(10.0, 6.0))).layout(Layout::left_to_right(Align::Center)), |ui| self.corner(ui));
        ui.painter().hline(top.x_range(), top.bottom(), Stroke::new(1.0, pal.card_stroke));
        let (find, _) = ui.allocate_exact_size(vec2(ui.available_width(), STRIP), Sense::hover());
        glyph(ui.painter(), find.left_center() + vec2(25.0, 0.0), Glyph::Search, pal.text);
        let mut query = std::mem::take(&mut self.side_query);
        let edit =
            egui::TextEdit::singleline(&mut query).id(side_id()).hint_text("Filter places").align(egui::Align2::LEFT_CENTER).frame(egui::Frame::NONE);
        ui.put(find.with_min_x(find.left() + 40.0).with_max_x(find.right() - 8.0).shrink2(vec2(0.0, 8.0)), edit);
        self.side_query = query;
        ui.painter().hline(find.x_range(), find.bottom(), Stroke::new(1.0, pal.card_stroke));

        let (places, drives, disks, space) = {
            let w = self.watch.lock().unwrap();
            (w.places.clone(), w.drives.clone(), w.disks.clone(), w.space.clone())
        };
        let named = |p: &PathBuf| listing::display(Path::new(p.file_name().unwrap_or(p.as_os_str())));
        let here = self.tab().dir.clone();
        let query = self.side_query.trim().to_lowercase();
        let fits = |name: &str| query.is_empty() || name.to_lowercase().contains(&query);
        egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            let lately = if self.config.forget { vec![] } else { self.config.lately.clone() };
            if !lately.is_empty() && self.section(ui, Glyph::Clock, "Recent", !query.is_empty()) {
                for (p, dir) in lately {
                    let name = if p == Path::new(listing::DRIVES) { "This computer".into() } else { named(&p) };
                    if fits(&name) {
                        let icon = self.icon_names(&p, &name, dir);
                        self.place_row(ui, &name, &p, &icon, Line::Lately(dir), &here, None);
                    }
                }
            }
            if self.section(ui, Glyph::Bookmark(false), "Bookmarks", !query.is_empty()) {
                if self.config.pins.is_empty() && query.is_empty() {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), self.config.style.row), Sense::hover());
                    text(ui.painter(), r.left_center() + vec2(40.0, 0.0), r.width() - 46.0, "None yet", 13.0, pal.weak);
                }
                for p in self.config.pins.clone() {
                    let name = named(&p);
                    if fits(&name) {
                        let icon = self.icon_names(&p, &name, true);
                        self.place_row(ui, &name, &p, &icon, Line::Pin, &here, None);
                    }
                }
            }
            if self.section(ui, Glyph::Drive, "Drives", !query.is_empty()) {
                for p in drives.iter().filter(|p| fits(&p.name)) {
                    let disk = disks.iter().find(|d| d.mounted.as_ref() == Some(&p.path) && p.path != Path::new("/"));
                    let used = space.get(&p.path).filter(|s| s.total > 0);
                    self.place_row(ui, &p.name, &p.path, p.icon, Line::Drive(disk.map(|d| &*d.device)), &here, Some(used));
                }
                for d in disks.iter().filter(|d| d.mounted.is_none() && fits(&d.name)) {
                    self.spare_row(ui, d);
                }
            }
            if self.section(ui, Glyph::Folder, "Places", !query.is_empty()) {
                for p in places.iter().filter(|p| fits(&p.name)) {
                    self.place_row(ui, &p.name, &p.path, p.icon, Line::Place, &here, None);
                }
            }
            ui.add_space(10.0);
        });
    }

    /// A heading that folds. Returns whether what's under it is shown.
    fn section(&mut self, ui: &mut egui::Ui, g: Glyph, title: &str, filtering: bool) -> bool {
        let pal = palette(ui);
        ui.add_space(6.0);
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
        let open = !self.config.folded.contains(title);
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, title));
        if r.clicked() && !self.config.folded.remove(title) {
            self.config.folded.insert(title.into());
        }
        let color = if r.hovered() { pal.text } else { pal.text.gamma_multiply(0.85) };
        glyph(ui.painter(), rect.left_center() + vec2(25.0, 0.0), g, color);
        text(ui.painter(), rect.left_center() + vec2(40.0, 0.0), rect.width() - 70.0, title, 14.0, color);
        glyph(ui.painter(), rect.right_center() - vec2(20.0, 0.0), Glyph::Chevron(if open { DOWN } else { RIGHT }), color);
        // A filter looks everywhere, or it would seem as if there's nothing.
        open || filtering
    }

    /// `space` is for drives: how full it is, once that's known.
    #[allow(clippy::too_many_arguments)]
    fn place_row(
        &mut self,
        ui: &mut egui::Ui,
        name: &str,
        path: &Path,
        icon: &str,
        line: Line<'_>,
        here: &Path,
        space: Option<Option<&listing::Space>>,
    ) {
        let pal = palette(ui);
        let row = self.config.style.row;
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), row + if space.is_some() { 10.0 } else { 0.0 }), Sense::click());
        let on = path == here;
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, name));
        if on || r.hovered() {
            ui.painter().rect_filled(rect.shrink2(vec2(6.0, 0.0)), 6.0, if on { pal.accent.gamma_multiply(0.3) } else { pal.track });
        }
        let y = rect.top() + row / 2.0 + if space.is_some() { 1.0 } else { 0.0 };
        self.icon(ui, icon, pos2(rect.left() + 44.0, rect.center().y), 20.0, 1.0, !matches!(line, Line::Lately(false)));
        let left = rect.left() + 60.0;
        text(ui.painter(), pos2(left, y), rect.right() - left - 12.0, name, 14.0, pal.text);
        if let Some(Some(s)) = space {
            let r = Rect::from_min_max(pos2(left, rect.bottom() - 10.0), pos2((left + 110.0).min(rect.right() - 12.0), rect.bottom() - 5.0));
            bar(ui.painter(), r, s.used(), &pal);
        }
        let dir = !matches!(line, Line::Lately(false));
        if dir && path.is_absolute() {
            self.drop_rows.push(Target { rect: rect.intersect(ui.clip_rect()), path: path.into(), run: false });
        }
        if r.clicked() {
            self.todo.push(Todo::Open(path.into(), dir));
        }
        if r.middle_clicked() && dir {
            self.todo.push(Todo::OpenTab(path.into()));
        }
        let tip = match space.flatten() {
            Some(s) => format!("{}\n{} free of {}", path.display(), fmt_size(s.free), fmt_size(s.total)),
            None if path.is_absolute() => path.display().to_string(),
            None => "Every drive, and how full it is".into(),
        };
        r.on_hover_text(tip).context_menu(|ui| {
            if dir && ui.button("Open in new tab").clicked() {
                self.todo.push(Todo::OpenTab(path.into()));
            }
            match line {
                Line::Pin => {
                    if ui.button("Remove the bookmark").clicked() {
                        self.config.pins.retain(|x| x != path);
                    }
                }
                Line::Lately(_) => {
                    if !dir && ui.button("Show in its folder").clicked() {
                        self.todo.push(Todo::Show(path.into()));
                    }
                    if ui.button("Remove from this list").clicked() {
                        self.config.lately.retain(|x| x.0 != path);
                    }
                }
                Line::Drive(Some(d)) => {
                    if ui.button("Make safe to unplug").clicked() {
                        self.todo.push(Todo::Unmount(d.into(), path.into()));
                    }
                }
                Line::Place if in_trash(path) => self.menu(ui, &[Action::EmptyTrash]),
                Line::Place | Line::Drive(None) => {}
            }
        });
    }

    /// A drive that's plugged in but not in use yet.
    fn spare_row(&mut self, ui: &mut egui::Ui, d: &drives::Drive) {
        let pal = palette(ui);
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), self.config.style.row), Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &d.name));
        if r.hovered() {
            ui.painter().rect_filled(rect.shrink2(vec2(6.0, 0.0)), 6.0, pal.track);
        }
        self.icon(ui, "drive-removable-media drive-harddisk", pos2(rect.left() + 44.0, rect.center().y), 20.0, 0.5, true);
        text(ui.painter(), pos2(rect.left() + 60.0, rect.center().y), rect.width() - 72.0, &d.name, 14.0, pal.weak);
        if r.on_hover_text("Plugged in. Click to open it.").clicked() {
            self.todo.push(Todo::Mount(d.device.clone()));
        }
    }

    /// Names to look for in the icon theme.
    pub(super) fn icon_names(&self, path: &Path, name: &str, dir: bool) -> String {
        if dir {
            let known = self.places.iter().find(|p| p.path == path);
            return known.map_or("folder inode-directory", |p| p.icon).into();
        }
        self.programs.icon(&self.programs.type_of(name, false))
    }

    /// The desktop's icon, or our own where it has none.
    pub(super) fn icon(&mut self, ui: &egui::Ui, names: &str, c: Pos2, side: f32, fade: f32, dir: bool) -> bool {
        if let Some(t) = self.icons.get(names, side * ui.pixels_per_point()) {
            let size = t.size_vec2() * (side / t.size_vec2().max_elem());
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            // On whole pixels, or thin lines would blur.
            let k = ui.pixels_per_point();
            let at = (c - size / 2.0).to_vec2() * k;
            let at = pos2(at.x.round() / k, at.y.round() / k);
            ui.painter().image(t.id(), Rect::from_min_size(at, size), whole, Color32::WHITE.gamma_multiply(fade));
            return true;
        }
        let pal = palette(ui);
        match (dir, side > 30.0) {
            (true, false) => folder_icon(ui.painter(), c, pal.accent.gamma_multiply(fade), false),
            (false, false) => file_icon(ui.painter(), c, pal.weak.gamma_multiply(fade), false),
            _ => {}
        }
        false
    }
}
