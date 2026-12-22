//! A pane: its tabs, path bar, list of files and the bar below them.

use super::*;

const SMALL: f32 = 13.0;
/// The least room names get before columns have to go.
const NAME: f32 = 170.0;

/// The columns beside the name, in order, with how wide each one is.
pub(super) type Columns = Vec<(Column, &'static str, f32)>;

impl App {
    pub(super) fn pane(&mut self, ui: &mut egui::Ui, id: u64, rect: Rect) {
        // Taken out while it's drawn, so the rest of the app stays usable.
        let Some(mut pane) = self.panes.remove(&id) else { return };
        let pal = palette(ui);
        let several = !self.panes.is_empty();
        ui.painter().rect_filled(rect, 0.0, pal.card);
        if ui.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| rect.contains(p)))
            && self.dialog.is_none()
            // On the pane itself, not on a menu above it. A press that closes a menu counts too:
            // the next menu's commands must run on the pane they were opened in.
            && ui.ctx().pointer_interact_pos().and_then(|p| ui.ctx().layer_id_at(p)) == Some(ui.layer_id())
        {
            self.focus = id;
        }
        ui.scope_builder(UiBuilder::new().max_rect(rect).id_salt(("pane", id)), |ui| {
            ui.set_clip_rect(rect);
            ui.spacing_mut().item_spacing.y = 0.0;
            let (strip, rest) = (rect.with_max_y(rect.top() + STRIP), rect.with_min_y(rect.top() + STRIP));
            self.tab_strip(ui, id, &mut pane, strip, several && self.focus == id);
            let (bar, rest) = (rest.with_max_y(rest.top() + STRIP), rest.with_min_y(rest.top() + STRIP));
            let t = pane.tab();
            ui.scope_builder(UiBuilder::new().max_rect(bar.shrink2(vec2(8.0, 6.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
                self.path_bar(ui, t);
            });
            let foot = rest.with_min_y(rest.bottom() - STRIP + 2.0);
            self.files(ui, t, Rect::from_min_max(rest.min + vec2(10.0, 0.0), pos2(rest.right() - 8.0, foot.top())));
            ui.painter().hline(foot.x_range(), foot.top(), Stroke::new(1.0, pal.card_stroke));
            ui.scope_builder(UiBuilder::new().max_rect(foot.shrink2(vec2(8.0, 4.0))).layout(Layout::left_to_right(Align::Center)), |ui| {
                self.footer(ui, t);
            });
        });
        let edge = if several && self.focus == id { pal.accent } else { pal.card_stroke };
        if several {
            ui.painter().rect_stroke(rect, 0.0, Stroke::new(1.0, edge), egui::StrokeKind::Inside);
        }
        self.panes.insert(id, pane);
    }

    fn tab_strip(&mut self, ui: &mut egui::Ui, id: u64, pane: &mut Pane, strip: Rect, marked: bool) {
        let pal = palette(ui);
        ui.painter().rect_filled(strip, 0.0, pal.bg);
        let back = ui.interact(strip, ui.scope_id().with("strip"), Sense::click_and_drag());
        self.grab(&back);
        ui.painter().hline(strip.x_range(), strip.bottom() - 0.5, Stroke::new(1.0, pal.card_stroke));
        let mut left = strip.left() + 6.0;
        let first = strip.min.distance(ui.ctx().content_rect().min) < 12.0;
        if self.config.no_places && first {
            let r = Rect::from_min_size(strip.min + vec2(8.0, 6.0), vec2(66.0, 28.0));
            ui.scope_builder(UiBuilder::new().max_rect(r).layout(Layout::left_to_right(Align::Center)), |ui| self.corner(ui));
            left = r.right() + 8.0;
        }
        // The window's own buttons come first.
        let right = if strip.intersects(self.controls) { self.controls.left().min(strip.right()) } else { strip.right() };
        let close_allowed = pane.tabs.len() > 1 || !self.panes.is_empty();
        let width = ((right - left - 40.0) / pane.tabs.len() as f32).clamp(8.0, 200.0);
        for i in 0..pane.tabs.len() {
            let t = &pane.tabs[i];
            let rect = Rect::from_min_max(pos2(left, strip.top() + 5.0), pos2(left + width, strip.bottom()));
            left += width;
            let r = ui.interact(rect, ui.scope_id().with(("tab", t.id)), Sense::click_and_drag());
            let (active, title, locked) = (i == pane.active, t.title(), t.locked);
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, active, &title));
            let top = egui::CornerRadius { nw: 9, ne: 9, sw: 0, se: 0 };
            if active {
                ui.painter().rect(rect, top, pal.card, Stroke::new(1.0, pal.card_stroke), egui::StrokeKind::Inside);
                // Open at the bottom, so it belongs to what's below.
                ui.painter().rect_filled(
                    Rect::from_min_max(pos2(rect.left() + 1.0, rect.bottom() - 2.0), pos2(rect.right() - 1.0, rect.bottom())),
                    0.0,
                    pal.card,
                );
                if marked {
                    ui.painter().hline(rect.x_range().shrink(10.0), rect.top() + 1.0, Stroke::new(2.0, pal.accent));
                }
            } else if r.hovered() {
                ui.painter().rect_filled(rect.shrink2(vec2(2.0, 3.0)), 6.0, pal.track.gamma_multiply(0.7));
            }
            if width < 40.0 && !active {
                ui.painter().vline(rect.right(), rect.shrink(9.0).y_range(), Stroke::new(1.0, pal.card_stroke));
            }
            let y = rect.center().y;
            let mut text_at = rect.left() + 12.0;
            let dir = t.dir.clone();
            let tip = if dir.is_absolute() { dir.display().to_string() } else { title.clone() };
            if width > 70.0 {
                if locked {
                    glyph(ui.painter(), pos2(text_at + 7.0, y), Glyph::Lock(true), pal.text);
                } else {
                    let names = self.icon_names(&dir, "", true);
                    self.icon(ui, &names, pos2(text_at + 8.0, y), 18.0, 1.0, true);
                }
                text_at += 24.0;
            }
            let room = rect.right() - text_at - if width > 60.0 { 28.0 } else { 6.0 };
            // With very many tabs there's only room for their outlines. Pointing at one still names it.
            if room > 12.0 {
                text(ui.painter(), pos2(text_at, y), room, &title, 14.0, if active { pal.text } else { pal.weak });
            }
            let x = Rect::from_center_size(pos2(rect.right() - 16.0, y), vec2(20.0, 20.0));
            let mut close = r.middle_clicked();
            if close_allowed && !locked && width > 60.0 && (active || r.hovered()) {
                let over = ui.rect_contains_pointer(x);
                if over {
                    ui.painter().rect_filled(x, 4.0, pal.track);
                }
                glyph(ui.painter(), x.center(), Glyph::Close, if over || active { pal.text } else { pal.weak });
                close |= over && r.clicked();
            }
            if close {
                self.todo.push(Todo::CloseTab(id, i));
            } else if r.clicked() {
                pane.active = i;
            }
            r.dnd_set_drag_payload(Drag::Tab { pane: id, tab: pane.tabs[i].id });
            r.on_hover_text(tip);
        }
        let plus = Rect::from_min_size(pos2(left + 4.0, strip.top() + 7.0), vec2(30.0, 28.0));
        ui.scope_builder(UiBuilder::new().max_rect(plus), |ui| {
            let tip = format!("New tab ({})", self.config.keys.text(Action::NewTab));
            if glyph_button(ui, Glyph::Plus, &tip, true, false).clicked() {
                self.focus = id;
                self.todo.push(Todo::Run(Action::NewTab));
            }
        });
    }

    fn path_bar(&mut self, ui: &mut egui::Ui, t: &mut Tab) {
        let pal = palette(ui);
        ui.spacing_mut().item_spacing.x = 2.0;
        let roomy = ui.available_width() > 400.0;
        let tip = |a: Action, s: &str| match self.config.keys.text(a) {
            k if k.is_empty() => s.to_string(),
            k => format!("{s} ({k})"),
        };
        let tips = [tip(Action::Back, "Back"), tip(Action::Forward, "Forward"), tip(Action::Up, "Parent folder"), tip(Action::Pin, "Bookmark")];
        for (i, (way, on, a)) in [
            (vec2(-1.0, 0.0), !t.back.is_empty() && !t.locked, Action::Back),
            (vec2(1.0, 0.0), !t.forward.is_empty() && !t.locked, Action::Forward),
            (vec2(0.0, -1.0), !t.drives(), Action::Up),
        ]
        .into_iter()
        .enumerate()
        {
            if glyph_button(ui, Glyph::Point(way), &tips[i], on, false).clicked() {
                self.todo.push(Todo::Run(a));
            }
        }
        let line = |ui: &mut egui::Ui| {
            let (r, _) = ui.allocate_exact_size(vec2(9.0, 22.0), Sense::hover());
            ui.painter().vline(r.center().x, r.y_range(), Stroke::new(1.0, pal.card_stroke));
        };
        if roomy {
            glyph_menu(ui, Glyph::Chevron(DOWN), "Where this tab has been", false, |ui| {
                ui.set_min_width(200.0);
                if t.back.is_empty() {
                    ui.weak("Nowhere else yet");
                }
                for (n, d) in t.back.iter().rev().take(15).enumerate() {
                    let name = if d.is_absolute() { d.display().to_string() } else { "This computer".into() };
                    if ui.add_enabled(!t.locked, egui::Button::new(listing::display(name.as_ref()))).clicked() {
                        self.todo.push(Todo::StepBack(n + 1));
                    }
                }
            });
            line(ui);
            let lock = if t.locked { "Unlock this tab" } else { "Lock this tab here. Folders opened from it get a tab of their own" };
            if glyph_button(ui, Glyph::Lock(t.locked), lock, true, false).clicked() {
                self.todo.push(Todo::Run(Action::LockTab));
            }
            let pinned = self.config.pins.contains(&t.dir);
            if glyph_button(ui, Glyph::Bookmark(pinned), &tips[3], !t.drives(), false).clicked() {
                self.todo.push(Todo::Run(Action::Pin));
            }
            line(ui);
        }
        let crumbs = (ui.available_width() - 34.0).max(40.0);
        ui.allocate_ui_with_layout(vec2(crumbs, 28.0), Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_width(crumbs);
            self.crumbs(ui, t, crumbs);
        });
        glyph_menu(ui, Glyph::Dots, "More for this folder", false, |ui| self.folder_menu(ui));
    }

    fn view_menu(&mut self, ui: &mut egui::Ui, t: &Tab) {
        ui.set_min_width(260.0);
        let old = self.config.look_of(&t.dir);
        let mut look = old;
        ui.horizontal(|ui| {
            for (m, label, a) in [
                (Mode::List, "List", Action::ViewList),
                (Mode::Tree, "Tree", Action::ViewTree),
                (Mode::Columns, "Columns", Action::ViewColumns),
                (Mode::Grid, "Icons", Action::ViewGrid),
            ] {
                ui.selectable_value(&mut look.mode, m, label).on_hover_text(self.config.keys.text(a));
            }
        });
        // Always there, so the rest of the menu doesn't move.
        ui.add_enabled(look.mode == Mode::Grid, egui::Slider::new(&mut look.zoom, 40.0..=400.0).show_value(false).text("Icon size"));
        ui.separator();
        ui.weak("Sort by");
        ui.horizontal(|ui| {
            for (c, label) in [(Column::Name, "Name"), (Column::Size, "Size"), (Column::Modified, "Changed"), (Column::Type, "Type")] {
                ui.selectable_value(&mut look.sort.by, c, label);
            }
        });
        ui.checkbox(&mut look.sort.down, "Last one first");
        ui.separator();
        ui.weak("Group by");
        ui.add_enabled_ui(matches!(look.mode, Mode::List | Mode::Grid), |ui| {
            ui.horizontal(|ui| {
                for (g, label) in [(Group::None, "Nothing"), (Group::Kind, "Kind"), (Group::Date, "Date"), (Group::Size, "Size")] {
                    ui.selectable_value(&mut look.group, g, label);
                }
            });
        });
        ui.separator();
        ui.weak("Use this view for");
        let rule = self.config.rule_for(&t.dir);
        let here = rule.as_deref() == Some(&t.dir);
        let below = rule.as_ref().is_some_and(|r| self.config.rules[r].below);
        let outer = rule.as_ref().filter(|_| !here).map(|r| listing::display(Path::new(r.file_name().unwrap_or(r.as_os_str()))));
        if ui.radio(rule.is_none(), "Every folder without its own").clicked()
            && let Some(r) = &rule
        {
            self.config.rules.remove(r);
            self.config.look = look;
        }
        if let Some(o) = outer {
            let _ = ui.radio(true, format!("\u{201c}{o}\u{201d} and everything inside it"));
        }
        if ui.radio(here && !below, "Just this folder").clicked() {
            self.config.rules.insert(t.dir.clone(), Rule { look, below: false });
        }
        if ui.radio(here && below, "This folder and everything inside it").clicked() {
            self.config.rules.insert(t.dir.clone(), Rule { look, below: true });
        }
        if look != old {
            self.config.change_look(&t.dir, |l| *l = look);
        }
    }

    /// The folder's path as buttons. When space runs out, the first ones go.
    pub(super) fn crumbs(&mut self, ui: &mut egui::Ui, t: &Tab, width: f32) {
        if t.drives() {
            ui.label("This computer");
            return;
        }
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
                let (r, _) = ui.allocate_exact_size(vec2(14.0, 20.0), Sense::hover());
                glyph(ui.painter(), r.center(), Glyph::Chevron(RIGHT), palette(ui).text);
            }
            let here = path == t.dir;
            let r = ui.add(egui::Button::new(RichText::new(name)).frame(false).truncate());
            self.drop_rows.push(Target { rect: r.rect, path: path.clone(), run: false });
            if r.clicked() {
                // Clicking the folder you're in lets you type a path instead.
                self.todo.push(if here { Todo::Run(Action::GoTo) } else { Todo::Open(path, true) });
            }
        }
    }

    fn heading(&self, ui: &mut egui::Ui, t: &mut Tab, head: Rect, columns: &Columns) -> Vec<Todo> {
        let pal = palette(ui);
        let (hidden, sort, mut todo) = (self.config.hidden, t.look.sort, vec![]);
        // Everything, or nothing.
        let check = Rect::from_center_size(head.left_center() + vec2(16.0, 0.0), vec2(16.0, 16.0));
        let r = ui.interact(check.expand(3.0), ui.scope_id().with("all"), Sense::click());
        let n = t.selected.len();
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::CheckBox, true, n > 0, "Select all"));
        let s = Stroke::new(1.3, if n > 0 || r.hovered() { pal.text } else { pal.card_stroke });
        ui.painter().rect_stroke(check, 3.0, s, egui::StrokeKind::Inside);
        let c = check.center();
        if n > 0 && n == t.view.len() {
            ui.painter().add(egui::Shape::line(vec![c + vec2(-4.0, 0.0), c + vec2(-1.0, 3.0), c + vec2(4.5, -3.5)], s));
        } else if n > 0 {
            ui.painter().hline(c.x - 4.0..=c.x + 4.0, c.y, s);
        }
        if r.on_hover_text("Select everything, or nothing").clicked() {
            if n == t.view.len() { t.deselect() } else { t.select_all() }
        }
        let beside: f32 = columns.iter().map(|c| c.2).sum();
        let name = (Column::Name, "Name", head.width() - beside - EDGE);
        let mut x = head.left();
        for &(by, label, w) in std::iter::once(&name).chain(columns) {
            let rect = Rect::from_min_size(pos2(x, head.top()), vec2(w, head.height()));
            x += w;
            let left = if by == Column::Name { 34.0 } else { 10.0 };
            let r = ui.interact(rect.with_min_x(rect.left() + left - 2.0), ui.scope_id().with(label), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, label));
            let on = sort.by == by && !t.searching();
            let color = if on || r.hovered() { pal.text } else { pal.weak };
            let extra = if by == Column::Type { 22.0 } else { 0.0 };
            text(ui.painter(), pos2(rect.left() + left, rect.center().y), w - left - 18.0 - extra, label, SMALL, color);
            if on {
                let way = vec2(0.0, if sort.down { 1.0 } else { -1.0 });
                glyph(ui.painter(), pos2(rect.right() - 10.0 - extra, rect.center().y), Glyph::Chevron(way), pal.text);
            }
            if r.clicked() {
                todo.push(Todo::Sort(by));
            }
            r.on_hover_text(label).context_menu(|ui| {
                ui.weak("Columns");
                for (c, label) in BESIDE {
                    let mut on = !self.config.no_columns.contains(&c);
                    if ui.checkbox(&mut on, label).changed() {
                        todo.push(Todo::Column(c, on));
                    }
                }
            });
            if by == Column::Name {
                continue;
            }
            if by == Column::Type {
                let at = Rect::from_center_size(pos2(rect.right() - 16.0, rect.center().y), vec2(24.0, 24.0));
                ui.scope_builder(UiBuilder::new().max_rect(at).layout(Layout::left_to_right(Align::Center)), |ui| {
                    ui.spacing_mut().button_padding = egui::Vec2::ZERO;
                    let on = !t.skip.is_empty();
                    glyph_menu(ui, Glyph::Filter(on), "Choose which types are shown", true, |ui| self.types_menu(ui, t, hidden));
                });
            }
            // The line between two columns moves.
            let grip = Rect::from_center_size(rect.left_center(), vec2(9.0, head.height()));
            ui.painter().vline(rect.left(), rect.shrink(6.0).y_range(), Stroke::new(1.0, pal.card_stroke));
            let g = ui.interact(grip, ui.scope_id().with((label, "grip")), Sense::drag());
            if g.hovered() || g.dragged() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
            }
            if g.dragged() && g.drag_delta().x != 0.0 {
                todo.push(Todo::Widen(by, w - g.drag_delta().x));
            }
        }
        todo
    }

    fn types_menu(&self, ui: &mut egui::Ui, t: &mut Tab, hidden: bool) {
        ui.set_min_width(220.0);
        let kinds = t.kinds(hidden);
        if ui.add_enabled(!t.skip.is_empty(), egui::Button::new("Show all types")).clicked() {
            for k in t.skip.clone() {
                t.skip(&k, false, hidden);
            }
        }
        ui.separator();
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for (k, name, n) in kinds {
                let label = self.programs.describe(&self.programs.type_of(&name, k == "/"), &k);
                let mut on = !t.skip.contains(&k);
                let ending = if k.is_empty() || k == "/" { String::new() } else { format!(" (.{k})") };
                if ui.checkbox(&mut on, format!("{label}{ending}  {}", thousands(n))).changed() {
                    t.skip(&k, !on, hidden);
                }
            }
        });
    }

    /// The columns there's room for. The least useful ones go first.
    fn columns(&self, width: f32) -> Columns {
        let mut v: Columns = BESIDE
            .iter()
            .filter(|(c, _)| !self.config.no_columns.contains(c))
            .map(|&(c, label)| {
                let usual = match c {
                    Column::Type => 150.0,
                    Column::Modified => 138.0,
                    Column::Size => 84.0,
                    _ => 72.0,
                };
                (c, label, self.config.widths.get(&c).copied().unwrap_or(usual).clamp(44.0, 600.0))
            })
            .collect();
        for c in [Column::Files, Column::Folders, Column::Type, Column::Modified, Column::Size] {
            if width - EDGE - v.iter().map(|c| c.2).sum::<f32>() >= NAME {
                break;
            }
            v.retain(|x| x.0 != c);
        }
        v
    }

    pub(super) fn files(&mut self, ui: &mut egui::Ui, t: &mut Tab, full: Rect) {
        if t.drives() {
            return self.overview(ui, t, full);
        }
        // Views without columns are sorted from the View menu.
        let headed = matches!(t.look.mode, Mode::List | Mode::Tree);
        let columns = if headed { self.columns(full.width()) } else { vec![] };
        t.count = columns.iter().any(|c| matches!(c.0, Column::Folders | Column::Files));
        let head = full.with_max_y(full.top() + if headed { 28.0 } else { 2.0 });
        if headed {
            let todo = self.heading(ui, t, head, &columns);
            for x in todo {
                match x {
                    Todo::Sort(by) => self.config.change_look(&t.dir, |l| {
                        let down = if l.sort.by == by { !l.sort.down } else { !matches!(by, Column::Name | Column::Type) };
                        l.sort = listing::Sort { by, down };
                    }),
                    Todo::Column(c, true) => drop(self.config.no_columns.remove(&c)),
                    Todo::Column(c, false) => drop(self.config.no_columns.insert(c)),
                    Todo::Widen(c, w) => drop(self.config.widths.insert(c, w.clamp(44.0, 600.0).round())),
                    x => self.todo.push(x),
                }
            }
        }
        self.rows(ui, t, full.with_min_y(head.bottom() + 2.0), &columns);
    }

    /// The filter, what's here, and how it's shown.
    fn footer(&mut self, ui: &mut egui::Ui, t: &mut Tab) {
        let pal = palette(ui);
        let hidden = self.config.hidden;
        ui.spacing_mut().item_spacing.x = 4.0;
        let full = ui.available_width();
        let box_width = (full * 0.4).clamp(110.0, 320.0);
        let (icon, _) = ui.allocate_exact_size(vec2(24.0, 28.0), Sense::hover());
        glyph(ui.painter(), icon.center(), Glyph::Search, pal.text);
        let hint = match (t.drives(), t.deep) {
            (true, _) => String::new(),
            (_, true) => "Search subfolders…".into(),
            _ => format!("Filter {}…", count(t.entries.len(), "item")),
        };
        let usable = !t.drives();
        let edit =
            egui::TextEdit::singleline(&mut t.query).id(query_id(t.id)).hint_text(hint).align(egui::Align2::LEFT_CENTER).frame(egui::Frame::NONE);
        let edit = ui.add_enabled_ui(usable, |ui| ui.add(edit.desired_width(box_width - 60.0))).inner;
        let tip = format!("Look in every folder below this one ({})", self.config.keys.text(Action::Search));
        let deep = glyph_button(ui, Glyph::Branch, &tip, !t.drives(), t.deep);
        if deep.clicked() {
            t.deep = !t.deep;
        }
        if edit.changed() || deep.clicked() {
            t.query_changed(hidden);
        }
        if deep.clicked() {
            edit.request_focus();
        }
        let (r, _) = ui.allocate_exact_size(vec2(9.0, 22.0), Sense::hover());
        ui.painter().vline(r.center().x, r.y_range(), Stroke::new(1.0, pal.card_stroke));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if t.drives() {
                return;
            }
            if full > 560.0 {
                let (r, b) = ui.allocate_exact_size(vec2(52.0, 26.0), Sense::hover());
                ui.painter().rect_stroke(r, 4.0, Stroke::new(1.0, pal.card_stroke), egui::StrokeKind::Inside);
                ui.painter().text(r.center(), Align2::CENTER_CENTER, format!("{:.0}%", t.progress * 100.0), FontId::proportional(SMALL), pal.text);
                b.on_hover_text("How far down the list you are");
            }
            let mode = match t.look.mode {
                Mode::List => "List",
                Mode::Tree => "Tree",
                Mode::Columns => "Columns",
                Mode::Grid => "Icons",
            };
            let stay = egui::containers::menu::MenuConfig::new().close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
            // As wide for every view, so nothing beside it moves.
            let wide = full > 420.0;
            let button = egui::Button::new("").frame(false).min_size(vec2(if wide { 92.0 } else { 30.0 }, 28.0));
            let (r, _) = egui::containers::menu::MenuButton::from_button(button).config(stay).ui(ui, |ui| self.view_menu(ui, t));
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "View"));
            if r.hovered() {
                ui.painter().rect_filled(r.rect, 6.0, pal.track);
            }
            glyph(ui.painter(), r.rect.left_center() + vec2(15.0, 0.0), Glyph::Lines, pal.text);
            if wide {
                text(ui.painter(), r.rect.left_center() + vec2(30.0, 0.0), 62.0, mode, 14.0, pal.text);
            }
            r.on_hover_text("How this folder is shown");
            let tip = format!("{} ({})", Action::SplitRight.label(), self.config.keys.text(Action::SplitRight));
            if glyph_button(ui, Glyph::Split, &tip, true, false).clicked() {
                self.todo.push(Todo::Run(Action::SplitRight));
            }
            self.tally(ui, t);
        });
    }

    /// What's selected or found, or else how many folders and files there are.
    fn tally(&self, ui: &mut egui::Ui, t: &Tab) {
        let pal = palette(ui);
        let chosen = t.stats();
        let note = if chosen.files > 0 {
            format!("{} selected, {}", thousands(chosen.count), fmt_size(chosen.bytes))
        } else if chosen.count > 0 {
            format!("{} selected", count(chosen.count, "folder"))
        } else if let Some((matched, seen, done, capped)) = t.found {
            let state = match (capped, done) {
                (true, _) => ", stopped at the limit",
                (_, true) => "",
                _ => ", still looking…",
            };
            let best = if matched > t.view.len() { format!(", best {} shown", thousands(t.view.len())) } else { String::new() };
            format!("{} in {}{best}{state}", count(matched, "match"), thousands(seen))
        } else {
            let room = ui.available_rect_before_wrap();
            let mut x = room.right() - 6.0;
            // "6/9" means that three more are hidden or filtered out.
            let part = |(shown, all): (usize, usize)| if shown == all { thousands(all) } else { format!("{}/{}", thousands(shown), thousands(all)) };
            let [dirs, files] = t.tally();
            for (g, n) in [(Glyph::File, files), (Glyph::Folder, dirs)] {
                let s = ui.painter().layout_no_wrap(part(n), FontId::proportional(14.0), pal.text);
                if x - s.size().x - 30.0 < room.left() {
                    return;
                }
                x -= s.size().x;
                ui.painter().galley(pos2(x, room.center().y - s.size().y / 2.0), s, pal.text);
                glyph(ui.painter(), pos2(x - 14.0, room.center().y), g, pal.text);
                x -= 34.0;
            }
            return;
        };
        ui.add(egui::Label::new(RichText::new(note).size(SMALL).color(pal.text)).truncate());
    }

    pub(super) fn rows(&mut self, ui: &mut egui::Ui, t: &mut Tab, list: Rect, columns: &Columns) {
        let pal = palette(ui);
        // The empty space below the rows takes right-clicks too.
        let back = ui.interact(list, ui.scope_id().with("background"), Sense::click_and_drag());
        if back.clicked() {
            t.deselect();
            t.cursor = None;
        }
        if back.double_clicked() && self.config.empty_up {
            self.todo.push(Todo::Run(Action::Up));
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
        if ui.rect_contains_pointer(list) {
            let by = ui.input(|i| i.zoom_delta());
            if by != 1.0 {
                self.zoom(&t.dir.clone(), by);
            }
        }
        t.fit(list.size(), self.config.style.row.clamp(14.0, 100.0));
        ui.scope_builder(UiBuilder::new().max_rect(list).id_salt("list"), |ui| {
            ui.spacing_mut().item_spacing = egui::Vec2::ZERO;
            ui.style_mut().always_scroll_the_only_direction = true;
            let across = t.grid.across;
            let mut area = egui::ScrollArea::new([across, !across]).id_salt(("rows", t.id, across)).auto_shrink([false, false]);
            if std::mem::take(&mut t.to_top) {
                t.scroll = egui::Vec2::ZERO;
                area = area.scroll_offset(egui::Vec2::ZERO);
            }
            if std::mem::take(&mut t.reveal)
                && let Some(c) = t.cursor
            {
                let cell = t.grid.rect(c);
                // As little as possible, so the list stays put while the cursor is in view.
                let near = |at: f32, from: f32, to: f32, room: f32| at.min(from).max(to - room).max(0.0);
                t.scroll = if across {
                    vec2(near(t.scroll.x, cell.left(), cell.right(), list.width()), 0.0)
                } else {
                    vec2(0.0, near(t.scroll.y, cell.top(), cell.bottom(), list.height()))
                };
                area = area.scroll_offset(t.scroll);
            }
            let out = area.show_viewport(ui, |ui, view| {
                let spare = if self.config.past_end && !across { (list.height() - self.config.style.row).max(0.0) } else { 0.0 };
                ui.set_min_size(t.grid.size + vec2(0.0, spare));
                let origin = ui.max_rect().min.to_vec2();
                for (y, s) in t.grid.heads() {
                    if y < view.bottom() && y + crate::grid::HEAD > view.top() {
                        let at = pos2(list.left() + 6.0, origin.y + y + crate::grid::HEAD - 13.0);
                        let used = text(ui.painter(), at, list.width(), &s.title, 13.0, pal.text);
                        text(ui.painter(), at + vec2(used + 8.0, 0.0), 80.0, &thousands(s.len), 12.0, pal.weak);
                    }
                }
                for i in t.grid.seen(view) {
                    let rect = t.grid.rect(i).translate(origin);
                    self.file_cell(ui, t, i, rect, columns, &pal);
                }
                self.select_band(ui, t, &back, origin, &pal);
            });
            t.scroll = out.state.clamped_offset();
            let (at, over) = if across { (t.scroll.x, out.content_size.x - list.width()) } else { (t.scroll.y, out.content_size.y - list.height()) };
            t.progress = if over > 0.5 { (at / over).clamp(0.0, 1.0) } else { 0.0 };
        });
    }

    /// Dragging from an empty spot selects everything the rectangle touches.
    fn select_band(&mut self, ui: &egui::Ui, t: &mut Tab, back: &egui::Response, origin: egui::Vec2, pal: &Palette) {
        // The release can go unseen, such as when the list was empty for a moment.
        if !ui.input(|i| i.pointer.primary_down() || i.pointer.any_released()) {
            self.band = None;
        }
        let Some(at) = ui.ctx().pointer_interact_pos().map(|p| p - origin) else { return };
        if back.drag_started_by(egui::PointerButton::Primary) {
            let start = ui.input(|i| i.pointer.press_origin()).map_or(at, |p| p - origin);
            let before = if ui.input(|i| i.modifiers.ctrl) { t.selected.clone() } else { HashSet::new() };
            self.band = Some((t.id, start, before));
        }
        let Some((_, start, before)) = self.band.as_ref().filter(|b| b.0 == t.id) else { return };
        let r = Rect::from_two_pos(*start, at);
        t.touch(&t.grid.touched(r), before);
        ui.painter().rect(r.translate(origin), 2.0, pal.accent.gamma_multiply(0.12), Stroke::new(1.0, pal.accent), egui::StrokeKind::Inside);
        if back.drag_stopped() {
            self.band = None;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn file_cell(&mut self, ui: &mut egui::Ui, t: &mut Tab, i: usize, rect: Rect, columns: &Columns, pal: &Palette) {
        let Some(e) = t.row(i).cloned() else { return };
        let tile = t.look.mode == Mode::Grid;
        let rect = if tile { rect.shrink(3.0) } else { rect };
        // By name, or an open menu would move on to another file when the list changes.
        let r = ui.interact(rect, ui.scope_id().with(("row", &e.rel)), Sense::click_and_drag());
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
        let mut arrow_hit = false;
        if tile {
            self.tile(ui, &e, &path, rect, fade, t.look.zoom, pal);
        } else {
            arrow_hit = self.line(ui, t, &e, &r, rect, fade, columns, pal);
        }
        if e.is_dir || e.exec {
            self.drop_rows.push(Target { rect: rect.intersect(ui.clip_rect()), path: path.clone(), run: !e.is_dir });
        }
        if arrow_hit {
            t.toggle(&e.rel, self.config.hidden);
            return;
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
            if t.searching() && ui.button("Show in its folder").clicked() {
                self.todo.push(Todo::Show(path.clone()));
            }
            if in_trash(&t.dir) {
                return self.menu(ui, &[Action::PutBack, Action::CopyPath, Action::EmptyTrash]);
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
            if files.iter().any(|f| archive::stem(&f.to_string_lossy()).is_some()) {
                self.menu(ui, &[Action::LookInside, Action::Extract]);
            }
            self.menu(ui, &[Action::Compress, Action::Rename, Action::Trash]);
        });
    }

    /// One line of a list, tree or set of columns. Returns whether the tree's arrow was clicked.
    #[allow(clippy::too_many_arguments)]
    fn line(&mut self, ui: &egui::Ui, t: &Tab, e: &Entry, r: &egui::Response, rect: Rect, fade: f32, columns: &Columns, pal: &Palette) -> bool {
        let p = ui.painter();
        let y = rect.center().y;
        let plain = t.query.trim().is_empty();
        let (mut left, mut hit) = (rect.left(), false);
        if t.look.mode == Mode::Tree && plain {
            left += (e.rel.components().count().saturating_sub(1) as f32 * 18.0).min(rect.width() * 0.5);
            if e.is_dir {
                let spot = Rect::from_center_size(pos2(left + 9.0, y), vec2(18.0, rect.height()));
                let over = ui.rect_contains_pointer(spot);
                let s = Stroke::new(1.5, if over { pal.text } else { pal.weak });
                let c = spot.center();
                let points = if t.open.contains(&e.rel) {
                    [vec2(-4.0, -2.0), vec2(0.0, 2.0), vec2(4.0, -2.0)]
                } else {
                    [vec2(-2.0, -4.0), vec2(2.0, 0.0), vec2(-2.0, 4.0)]
                };
                p.add(egui::Shape::line(points.map(|v| c + v).into(), s));
                hit = over && r.clicked();
            }
            left += 16.0;
        }
        let names = self.icon_names(&t.dir.join(&e.rel), &e.text, e.is_dir);
        self.icon(ui, &names, pos2(left + 16.0, y), 20.0, fade, e.is_dir);
        if e.is_link {
            link_mark(p, Rect::from_center_size(pos2(left + 16.0, y), vec2(16.0, 15.0)), pal.text);
        }
        let name_w = rect.right() - left - 42.0 - columns.iter().map(|c| c.2).sum::<f32>() - EDGE;
        // Search results show the file's name first, then the folder it's in.
        let (name, place) = match e.text.rsplit_once('/') {
            Some((d, n)) => (n, d),
            None => (&*e.text, ""),
        };
        let used = text(p, pos2(left + 34.0, y), name_w, name, 14.0, pal.text.gamma_multiply(fade));
        let side = if e.broken {
            "broken link"
        } else if t.look.mode == Mode::Tree && plain {
            ""
        } else {
            place
        };
        if !side.is_empty() && name_w - used > 40.0 {
            text(p, pos2(left + 44.0 + used, y), name_w - used - 10.0, side, 12.0, pal.weak.gamma_multiply(fade));
        }
        let mut x = rect.right() - EDGE - columns.iter().map(|c| c.2).sum::<f32>();
        for &(c, _, w) in columns {
            let cell = match c {
                _ if e.broken => String::new(),
                Column::Type => self.programs.describe(&self.programs.type_of(&e.text, e.is_dir), &listing::ending(&e.text)),
                Column::Modified => fmt_time(e.modified),
                Column::Folders | Column::Files if !e.is_dir => String::new(),
                Column::Folders => e.inside.map(|n| thousands(n.0 as usize)).unwrap_or_default(),
                Column::Files => e.inside.map(|n| thousands(n.1 as usize)).unwrap_or_default(),
                Column::Size if !e.is_dir || t.measure && t.sizes.contains_key(&e.rel) => fmt_size(e.size),
                _ => String::new(),
            };
            text(p, pos2(x + 10.0, y), w - 14.0, &cell, SMALL, pal.weak.gamma_multiply(fade));
            if c == Column::Size && t.measure && t.largest > 0 && !cell.is_empty() {
                // How much of the biggest one this is.
                let share = (e.size as f64 / t.largest as f64) as f32 * (w - 20.0);
                let left = x + 10.0;
                p.rect_filled(
                    Rect::from_min_max(pos2(left, rect.bottom() - 3.5), pos2(left + share, rect.bottom() - 1.5)),
                    1.0,
                    pal.accent.gamma_multiply(0.7),
                );
            }
            x += w;
        }
        hit
    }

    /// One item in the grid: its picture or icon, and its name below.
    #[allow(clippy::too_many_arguments)]
    fn tile(&mut self, ui: &egui::Ui, e: &Entry, path: &Path, rect: Rect, fade: f32, zoom: f32, pal: &Palette) {
        let spot = Rect::from_center_size(pos2(rect.center().x, rect.top() + 4.0 + zoom / 2.0), vec2(zoom, zoom));
        let name = e.text.rsplit('/').next().unwrap_or(&e.text);
        self.picture(ui, e, path, spot, fade, pal);
        let mut job = egui::text::LayoutJob::simple(name.into(), FontId::proportional(13.0), pal.text.gamma_multiply(fade), rect.width() - 10.0);
        job.halign = Align::Center;
        job.wrap.max_rows = 2;
        job.wrap.break_anywhere = !name.contains([' ', '-', '_']);
        let g = ui.painter().layout_job(job);
        ui.painter().galley(pos2(rect.center().x, spot.bottom() + 4.0), g, pal.text);
    }

    /// The file's thumbnail, or a large icon while there isn't one.
    pub(super) fn picture(&mut self, ui: &egui::Ui, e: &Entry, path: &Path, spot: Rect, fade: f32, pal: &Palette) -> bool {
        let p = ui.painter();
        let kind = self.programs.type_of(&e.text, e.is_dir);
        if !e.is_dir
            && !e.broken
            && thumbs::possible(&kind)
            && let Thumb::Ready(tex) = self.thumbs.get(path, e.modified, &kind, spot.width().max(spot.height()) * ui.pixels_per_point())
        {
            let size = tex.size_vec2();
            // Never blown up past its real size, which would only look blurred.
            let scale = (spot.width() / size.x).min(spot.height() / size.y).min(1.0 / ui.pixels_per_point()).max((24.0 / size.max_elem()).min(1.0));
            let at = Rect::from_center_size(spot.center(), size * scale);
            p.image(tex.id(), at, Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE.gamma_multiply(fade));
            return true;
        }
        let side = (spot.width().min(spot.height()) * 0.72).min(110.0);
        let side = side.round();
        let names = self.icon_names(path, &e.text, e.is_dir);
        if self.icon(ui, &names, spot.center(), side, fade, e.is_dir) {
            return false;
        }
        if side <= 30.0 {
            return false;
        }
        if e.is_dir {
            folder_large(p, spot.center(), side, pal.accent.gamma_multiply(fade));
        } else {
            file_large(p, spot.center(), side, pal.weak.gamma_multiply(fade), &listing::ending(&e.text));
        }
        false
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
        self.menu(ui, &[Action::SplitRight, Action::SplitDown, Action::LockTab, Action::Pin, Action::Terminal]);
    }
}
