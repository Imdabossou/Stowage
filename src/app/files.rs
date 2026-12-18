//! A pane: its tabs, path bar and list of files.

use super::*;

impl App {
    pub(super) fn pane(&mut self, ui: &mut egui::Ui, id: u64, rect: Rect) {
        // Taken out while it's drawn, so the rest of the app stays usable.
        let Some(mut pane) = self.panes.remove(&id) else { return };
        let pal = palette(ui);
        let focused = self.focus == id;
        ui.painter().rect(
            rect,
            8.0,
            pal.card,
            Stroke::new(1.0, if focused && !self.panes.is_empty() { pal.accent.gamma_multiply(0.75) } else { pal.card_stroke }),
            egui::StrokeKind::Inside,
        );
        if ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| rect.contains(p)))
            && self.dialog.is_none()
            // On the pane itself, not on a menu above it. A press that closes a menu counts too:
            // the next menu's commands must run on the pane they were opened in.
            && ui.ctx().pointer_interact_pos().and_then(|p| ui.ctx().layer_id_at(p)) == Some(ui.layer_id())
        {
            self.focus = id;
        }
        ui.scope_builder(UiBuilder::new().max_rect(rect.shrink(8.0)).id_salt(("pane", id)), |ui| {
            ui.set_clip_rect(rect.shrink(1.0));
            self.tab_strip(ui, id, &mut pane);
            let t = pane.tab();
            self.path_bar(ui, t);
            self.files(ui, t);
        });
        self.panes.insert(id, pane);
    }

    pub(super) fn tab_strip(&mut self, ui: &mut egui::Ui, id: u64, pane: &mut Pane) {
        let pal = palette(ui);
        let close_allowed = pane.tabs.len() > 1 || !self.panes.is_empty();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let width = ((ui.available_width() - 32.0) / pane.tabs.len() as f32 - 4.0).clamp(36.0, 180.0);
            for i in 0..pane.tabs.len() {
                let t = &pane.tabs[i];
                let (rect, r) = ui.allocate_exact_size(vec2(width, 28.0), Sense::click_and_drag());
                let (active, title) = (i == pane.active, t.title());
                r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, &title));
                if active || r.hovered() {
                    ui.painter().rect_filled(rect, 6.0, if active { pal.track } else { pal.track.gamma_multiply(0.5) });
                }
                if active {
                    let line = Rect::from_min_max(pos2(rect.left() + 8.0, rect.bottom() - 2.0), pos2(rect.right() - 8.0, rect.bottom()));
                    ui.painter().rect_filled(line, 1.0, pal.accent);
                }
                text(ui.painter(), pos2(rect.left() + 10.0, rect.center().y), width - 34.0, &title, 13.5, if active { pal.text } else { pal.weak });
                let x = Rect::from_center_size(pos2(rect.right() - 13.0, rect.center().y), vec2(18.0, 18.0));
                let mut close = r.middle_clicked();
                if close_allowed && width > 60.0 && (active || r.hovered()) {
                    let over = ui.rect_contains_pointer(x);
                    if over {
                        ui.painter().rect_filled(x, 4.0, pal.card_stroke);
                    }
                    let d = 3.5;
                    let s = Stroke::new(1.3, if over { pal.text } else { pal.weak });
                    ui.painter().line_segment([x.center() - vec2(d, d), x.center() + vec2(d, d)], s);
                    ui.painter().line_segment([x.center() + vec2(-d, d), x.center() + vec2(d, -d)], s);
                    close |= over && r.clicked();
                }
                if close {
                    self.todo.push(Todo::CloseTab(id, i));
                } else if r.clicked() {
                    pane.active = i;
                }
                r.dnd_set_drag_payload(Drag::Tab { pane: id, tab: t.id });
                r.on_hover_text(t.dir.display().to_string());
            }
            if ui
                .add(egui::Button::new("+").frame(false).min_size(vec2(26.0, 26.0)))
                .on_hover_text(format!("New tab ({})", self.config.keys.text(Action::NewTab)))
                .clicked()
            {
                self.todo.push(Todo::Run(Action::NewTab));
            }
        });
    }

    pub(super) fn path_bar(&mut self, ui: &mut egui::Ui, t: &mut Tab) {
        let hidden = self.config.hidden;
        ui.horizontal(|ui| {
            for (way, tip, on, a) in [
                (vec2(-1.0, 0.0), "Back", !t.back.is_empty(), Action::Back),
                (vec2(1.0, 0.0), "Forward", !t.forward.is_empty(), Action::Forward),
                (vec2(0.0, -1.0), "Parent folder", t.dir.parent().is_some(), Action::Up),
            ] {
                let b = ui.add_enabled(on, egui::Button::new("").min_size(vec2(28.0, 26.0)));
                b.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, on, tip));
                let pal = palette(ui);
                arrow(ui.painter(), b.rect.center(), way, if on { pal.text } else { pal.weak.gamma_multiply(0.45) });
                if b.on_hover_text(format!("{tip} ({})", self.config.keys.text(a))).clicked() {
                    self.todo.push(Todo::Run(a));
                }
            }
            let box_width = (ui.available_width() * 0.36).clamp(110.0, 240.0);
            let crumbs = ui.available_width() - box_width - 92.0;
            ui.allocate_ui_with_layout(vec2(crumbs.max(40.0), 26.0), Layout::left_to_right(Align::Center), |ui| {
                ui.set_min_width(crumbs.max(40.0));
                self.crumbs(ui, t, crumbs.max(40.0));
            });
            let edit = ui.add(
                egui::TextEdit::singleline(&mut t.query)
                    .id(query_id(t.id))
                    .hint_text(if t.deep { "Search subfolders" } else { "Filter" })
                    .desired_width(box_width - 8.0),
            );
            let deep = ui
                .add(egui::Button::new("Subfolders").selected(t.deep))
                .on_hover_text(format!("Look in every folder below this one ({})", self.config.keys.text(Action::Search)));
            if deep.clicked() {
                t.deep = !t.deep;
            }
            if edit.changed() || deep.clicked() {
                t.query_changed(hidden);
            }
            if deep.clicked() {
                edit.request_focus();
            }
        });
    }

    /// The folder's path as buttons. When space runs out, the first ones go.
    pub(super) fn crumbs(&mut self, ui: &mut egui::Ui, t: &Tab, width: f32) {
        let mut parts: Vec<(String, PathBuf)> =
            t.dir.ancestors().map(|p| (p.file_name().map_or("/".into(), |n| listing::display(Path::new(n))), p.to_path_buf())).collect();
        let font = FontId::proportional(14.0);
        let mut used = 0.0;
        let fits = parts
            .iter()
            .take_while(|(name, _)| {
                used += ui.painter().layout_no_wrap(name.clone(), font.clone(), Color32::WHITE).size().x + 18.0;
                used < width - 20.0
            })
            .count()
            .max(1);
        let cut = parts.len() > fits;
        parts.truncate(fits);
        ui.spacing_mut().item_spacing.x = 2.0;
        ui.spacing_mut().button_padding.x = 3.0;
        if cut {
            ui.label("…");
        }
        for (i, (name, path)) in parts.into_iter().rev().enumerate() {
            if i > 0 {
                ui.weak("›");
            }
            let here = path == t.dir;
            let r = ui.add(egui::Button::new(if here { RichText::new(name).strong() } else { RichText::new(name).weak() }).frame(false).truncate());
            self.drop_rows.push(Target { rect: r.rect, path: path.clone(), run: false });
            if r.clicked() {
                // Clicking the folder you're in lets you type a path instead.
                self.todo.push(if here { Todo::Run(Action::GoTo) } else { Todo::Open(path, true) });
            }
        }
    }

    pub(super) fn files(&mut self, ui: &mut egui::Ui, t: &mut Tab) {
        let pal = palette(ui);
        let full = ui.available_rect_before_wrap();
        let (time_w, size_w) = (if full.width() > 430.0 { 132.0 } else { 0.0 }, if full.width() > 270.0 { 76.0 } else { 0.0 });
        let columns =
            [(Column::Name, "Name", full.width() - time_w - size_w - EDGE), (Column::Size, "Size", size_w), (Column::Modified, "Changed", time_w)];

        // Column headings
        let (head, _) = ui.allocate_exact_size(vec2(full.width(), 24.0), Sense::hover());
        let mut x = head.left();
        for (by, label, w) in columns {
            if w == 0.0 {
                continue;
            }
            let rect = Rect::from_min_size(pos2(x, head.top()), vec2(w, head.height()));
            x += w;
            let r = ui.interact(rect, ui.scope_id().with(label), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
            let on = self.config.sort.by == by && !t.searching();
            let color = if on || r.hovered() { pal.text } else { pal.weak };
            let (at, align) = if by == Column::Name {
                (rect.left_center() + vec2(30.0, 0.0), Align2::LEFT_CENTER)
            } else {
                (rect.right_center(), Align2::RIGHT_CENTER)
            };
            let shown = ui.painter().text(at, align, label, FontId::proportional(12.0), color);
            if on {
                // Beside the label, on its inner side, so the label never moves.
                let c = if by == Column::Name { shown.right_center() + vec2(9.0, 0.0) } else { shown.left_center() - vec2(9.0, 0.0) };
                let d = if self.config.sort.down { 2.0 } else { -2.0 };
                ui.painter().line_segment([c + vec2(-3.5, -d), c + vec2(0.0, d)], Stroke::new(1.4, color));
                ui.painter().line_segment([c + vec2(3.5, -d), c + vec2(0.0, d)], Stroke::new(1.4, color));
            }
            if r.clicked() {
                let s = &mut self.config.sort;
                s.down = if s.by == by { !s.down } else { by != Column::Name };
                s.by = by;
            }
        }
        ui.painter().hline(head.x_range(), head.bottom(), Stroke::new(1.0, pal.card_stroke));

        let list = Rect::from_min_max(pos2(full.left(), head.bottom() + 2.0), pos2(full.right(), full.bottom() - 22.0));
        self.rows(ui, t, list, size_w, time_w);

        // Footer
        let chosen = t.stats();
        let note = if chosen.files > 0 {
            format!("{} selected, {}", count(chosen.count, "item"), fmt_size(chosen.bytes))
        } else if chosen.count > 1 {
            format!("{} selected", count(chosen.count, "folder"))
        } else if let Some((matched, seen, done, capped)) = t.found {
            let shown = if matched > t.view.len() { format!(" (best {} shown)", t.view.len()) } else { String::new() };
            let state = if capped {
                ", stopped at the limit"
            } else if done {
                ""
            } else {
                ", still looking…"
            };
            format!("{}{shown} in {} files and folders{state}", count(matched, "match"), thousands(seen))
        } else {
            let hidden = if self.config.hidden { 0 } else { t.hidden_count };
            let extra = if hidden > 0 { format!(", {} hidden", thousands(hidden)) } else { String::new() };
            format!("{}{extra}", count(t.view.len(), "item"))
        };
        text(ui.painter(), pos2(full.left() + 4.0, full.bottom() - 8.0), full.width() - 8.0, &note, 12.0, pal.weak);
    }

    pub(super) fn rows(&mut self, ui: &mut egui::Ui, t: &mut Tab, list: Rect, size_w: f32, time_w: f32) {
        let pal = palette(ui);
        // The empty space below the rows takes right-clicks too.
        let back = ui.interact(list, ui.scope_id().with("background"), Sense::click());
        if back.clicked() {
            t.deselect();
            t.cursor = None;
        }
        if back.secondary_clicked() {
            t.deselect();
        }
        back.context_menu(|ui| self.folder_menu(ui));
        if t.view.is_empty() {
            let msg = match &t.error {
                Some(e) => e.as_str(),
                None if t.busy() || t.found.is_some_and(|f| !f.2) => "Loading…",
                None if !t.query.is_empty() => "Nothing matches.",
                None => "This folder is empty.",
            };
            ui.painter().text(list.center(), Align2::CENTER_CENTER, msg, FontId::proportional(14.0), pal.weak);
            return;
        }
        ui.scope_builder(UiBuilder::new().max_rect(list).id_salt("list"), |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut area = egui::ScrollArea::vertical().id_salt(("rows", t.id)).auto_shrink([false, false]);
            if std::mem::take(&mut t.reveal)
                && let Some(c) = t.cursor
            {
                let (top, bottom) = (c as f32 * ROW, (c + 1) as f32 * ROW);
                if top < t.scroll {
                    area = area.vertical_scroll_offset(top);
                } else if bottom > t.scroll + list.height() {
                    area = area.vertical_scroll_offset(bottom - list.height());
                }
            } else if t.scroll == 0.0 {
                // A new folder starts at the top, whatever the last one was scrolled to.
                area = area.vertical_scroll_offset(0.0);
            }
            let out = area.show_rows(ui, ROW, t.view.len(), |ui, range| {
                for i in range {
                    self.file_row(ui, t, i, size_w, time_w, &pal);
                }
            });
            // Wheel input arrives inside the scroll area, so read it back for the next frame.
            t.scroll = out.state.clamped_offset().y;
            if t.scroll == 0.0 && ui.input(|i| i.smooth_scroll_delta().y < 0.0) && ui.rect_contains_pointer(list) {
                t.scroll = f32::EPSILON;
            }
        });
    }

    pub(super) fn file_row(&mut self, ui: &mut egui::Ui, t: &mut Tab, i: usize, size_w: f32, time_w: f32, pal: &Palette) {
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::hover());
        let Some(e) = t.row(i).cloned() else { return };
        let r = ui.interact(rect, ui.scope_id().with(("row", i)), Sense::click_and_drag());
        let selected = t.selected.contains(&e.rel);
        let path = t.dir.join(&e.rel);
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::ListBoxOption, true, selected, &e.text));
        let p = ui.painter();
        if selected {
            p.rect_filled(rect, 5.0, pal.accent.gamma_multiply(0.22));
        } else if r.hovered() {
            p.rect_filled(rect, 5.0, pal.track.gamma_multiply(0.6));
        }
        if t.cursor == Some(i) {
            p.rect_stroke(rect, 5.0, Stroke::new(1.0, pal.accent.gamma_multiply(0.6)), egui::StrokeKind::Inside);
        }
        let cut = self.clip.cut && self.clip.files.contains(&path);
        let fade = if cut || e.hidden() { 0.55 } else { 1.0 };
        let y = rect.center().y;
        if e.is_dir {
            folder_icon(p, pos2(rect.left() + 15.0, y), pal.accent.gamma_multiply(fade), e.is_link);
        } else {
            file_icon(p, pos2(rect.left() + 15.0, y), pal.weak.gamma_multiply(fade), e.is_link);
        }
        let name_w = rect.width() - 34.0 - size_w - time_w - EDGE;
        // Search results show the file's name first, then the folder it's in.
        let (name, place) = match e.text.rsplit_once('/') {
            Some((d, n)) => (n, d),
            None => (&*e.text, ""),
        };
        let used = text(p, pos2(rect.left() + 30.0, y), name_w, name, 14.0, pal.text.gamma_multiply(fade));
        let side = if e.broken { "broken link" } else { place };
        if !side.is_empty() && name_w - used > 40.0 {
            text(p, pos2(rect.left() + 40.0 + used, y), name_w - used - 10.0, side, 12.0, pal.weak.gamma_multiply(fade));
        }
        let small = FontId::proportional(12.5);
        if size_w > 0.0 && !e.is_dir && !e.broken {
            p.text(pos2(rect.right() - time_w - EDGE, y), Align2::RIGHT_CENTER, fmt_size(e.size), small.clone(), pal.weak);
        }
        if time_w > 0.0 {
            p.text(pos2(rect.right() - EDGE, y), Align2::RIGHT_CENTER, fmt_time(e.modified), small, pal.weak);
        }
        if e.is_dir || e.exec {
            self.drop_rows.push(Target { rect, path: path.clone(), run: !e.is_dir });
        }

        if r.drag_started_by(egui::PointerButton::Primary) {
            if !selected {
                t.click(i, false, false);
            }
            DragAndDrop::set_payload(ui.ctx(), Drag::Files(t.selection()));
        }
        let m = ui.input(|i| i.modifiers);
        if r.clicked() {
            t.click(i, m.ctrl, m.shift);
        }
        if r.secondary_clicked() && !selected {
            t.click(i, false, false);
        }
        if r.double_clicked() && !m.ctrl && !m.shift {
            self.todo.push(Todo::Open(path.clone(), e.is_dir));
        }
        if r.middle_clicked() && e.is_dir {
            self.todo.push(Todo::OpenTab(path.clone()));
        }
        if r.secondary_clicked() {
            self.read_programs();
        }
        r.context_menu(|ui| {
            ui.set_min_width(210.0);
            if ui.button("Open").clicked() {
                self.todo.push(Todo::Open(path.clone(), e.is_dir));
            }
            if e.is_dir && ui.button("Open in new tab").clicked() {
                self.todo.push(Todo::OpenTab(path.clone()));
            }
            if t.searching()
                && ui.button("Show in its folder").clicked()
                && let Some(d) = path.parent()
            {
                t.go(d.to_path_buf());
                t.want.extend(path.file_name().map(PathBuf::from));
            }
            let (files, kinds) = kinds(&self.programs, t);
            self.program_menus(ui, &files, &kinds);
            ui.separator();
            if ui.add(egui::Button::new("Cut").shortcut_text("Ctrl+X")).clicked() {
                self.todo.push(Todo::Copy(true));
            }
            if ui.add(egui::Button::new("Copy").shortcut_text("Ctrl+C")).clicked() {
                self.todo.push(Todo::Copy(false));
            }
            self.menu(ui, &[Action::CopyOther, Action::MoveOther, Action::CopyPath]);
            ui.separator();
            self.menu(ui, &[Action::Rename, Action::Trash]);
        });
    }

    /// "Open with", and the actions other programs have added.
    fn program_menus(&mut self, ui: &mut egui::Ui, files: &[PathBuf], kinds: &[String]) {
        let Some(first) = kinds.first() else { return };
        ui.menu_button("Open with", |ui| {
            ui.set_min_width(200.0);
            for p in self.programs.for_type(first).into_iter().filter(|p| p.id != "stowage.desktop").take(10) {
                if ui.button(&p.name).clicked() {
                    self.todo.push(Todo::Launch(p.clone(), files.to_vec()));
                }
            }
            ui.separator();
            if ui.add(egui::Button::new("Another program…").shortcut_text(self.config.keys.text(Action::OpenWith))).clicked() {
                self.todo.push(Todo::Run(Action::OpenWith));
            }
        });
        let actions = self.programs.actions(kinds);
        if !actions.is_empty() {
            ui.menu_button("Actions", |ui| {
                ui.set_min_width(200.0);
                for p in actions {
                    if ui.button(&p.name).clicked() {
                        self.todo.push(Todo::Launch(p.clone(), files.to_vec()));
                    }
                }
            });
        }
    }

    pub(super) fn menu(&mut self, ui: &mut egui::Ui, actions: &[Action]) {
        for &a in actions {
            if ui.add(egui::Button::new(a.label()).shortcut_text(self.config.keys.text(a))).clicked() {
                self.todo.push(Todo::Run(a));
            }
        }
    }

    pub(super) fn folder_menu(&mut self, ui: &mut egui::Ui) {
        ui.set_min_width(230.0);
        if ui.add(egui::Button::new("Paste").shortcut_text("Ctrl+V")).clicked() {
            self.todo.push(Todo::Paste);
        }
        self.menu(ui, &[Action::NewFolder, Action::NewFile]);
        ui.separator();
        self.menu(ui, &[Action::SelectAll, Action::Hidden, Action::Refresh]);
        ui.separator();
        self.menu(ui, &[Action::SplitRight, Action::SplitDown, Action::Pin, Action::Terminal]);
    }
}
