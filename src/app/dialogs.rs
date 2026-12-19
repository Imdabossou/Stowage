//! Everything that opens over the window.

use super::*;

impl App {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialog.take() else { return };
        let keep = match &mut d {
            Dialog::Name { what, text, fresh } => self.name_dialog(ctx, what, text, fresh),
            Dialog::EmptyTrash => self.empty_dialog(ctx),
            Dialog::Clash(job, names) => self.clash_dialog(ctx, job, names),
            Dialog::Drop { files, dest, at, run } => self.drop_dialog(ctx, files, dest, *at, *run),
            Dialog::OpenWith { .. } => self.open_with_dialog(ctx, &mut d),
            Dialog::Palette { .. } => self.palette_dialog(ctx, &mut d),
            Dialog::Bulk(b) => self.bulk_dialog(ctx, b),
            Dialog::Settings { page, recording, note } => self.settings_dialog(ctx, page, recording, note),
            Dialog::Errors(list) => {
                modal(ctx, "errors", 520.0, |ui| {
                    ui.heading("Some items had a problem");
                    egui::ScrollArea::vertical().max_height(260.0).auto_shrink([false, true]).show(ui, |ui| {
                        for e in list.iter() {
                            ui.label(e);
                        }
                    });
                    ui.add_space(8.0);
                    ui.button("Close").clicked()
                }) == Some(false)
            }
            Dialog::Busy => {
                let pick = modal(ctx, "busy", 420.0, |ui| {
                    ui.heading("Still working");
                    ui.label("Files are still being copied or moved. Items that aren't finished will be left as they were.");
                    ui.add_space(8.0);
                    let mut pick = 0;
                    ui.horizontal(|ui| {
                        if ui.button("Keep going").clicked() {
                            pick = 1;
                        }
                        if ui.button("Stop and quit").clicked() {
                            pick = 2;
                        }
                    });
                    pick
                });
                if pick == Some(2) {
                    self.quitting = true;
                    self.worker.progress.stop_all();
                }
                pick == Some(0)
            }
        };
        if keep {
            // A command run from a dialog may have opened another; that one waits its turn.
            if let Some(newer) = self.dialog.replace(d) {
                self.waiting.push_back(newer);
            }
        }
    }

    fn empty_dialog(&mut self, ctx: &egui::Context) -> bool {
        let done = modal(ctx, "empty", 420.0, |ui| {
            ui.heading("Empty the Trash?");
            ui.label("Everything in it is deleted for good, on every drive. This can't be undone.");
            ui.horizontal(|ui| {
                let yes = ui.button("Delete for good").clicked();
                if yes {
                    self.worker.submit(Job::EmptyTrash);
                }
                yes || ui.button("Cancel").clicked()
            })
            .inner
        });
        done == Some(false)
    }

    pub(super) fn name_dialog(&mut self, ctx: &egui::Context, what: &Naming, text: &mut String, fresh: &mut bool) -> bool {
        let (title, button) = match what {
            Naming::Rename(_) => ("Rename", "Rename"),
            Naming::Folder(_) => ("New folder", "Create"),
            Naming::File(_) => ("New file", "Create"),
            Naming::Layout => ("Save this layout", "Save"),
        };
        let problem = crate::ops::check_name(text.as_ref()).err();
        let done = modal(ctx, "name", 420.0, |ui| {
            ui.heading(title);
            let mut edit = egui::TextEdit::singleline(text).id(egui::Id::unique("name-box")).desired_width(f32::INFINITY).show(ui);
            if std::mem::take(fresh) {
                edit.response.request_focus();
                // Select the name without its extension, ready to be typed over.
                let end = text
                    .rfind('.')
                    .filter(|&i| i > 0 && !matches!(what, Naming::Folder(_) | Naming::Layout))
                    .map_or(text.chars().count(), |i| text[..i].chars().count());
                use egui::text::{CCursor, CCursorRange};
                edit.state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(end))));
                edit.state.store(ui.ctx(), edit.response.id);
            }
            let enter = edit.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            // Always takes up the same space, so the buttons stay put.
            let taken = matches!(what, Naming::Layout) && self.config.layouts.contains_key(text);
            let note = match &problem {
                _ if text.is_empty() => "",
                Some(p) => p,
                None if taken => "This replaces the layout with that name.",
                None => "",
            };
            ui.add_sized([ui.available_width(), 34.0], egui::Label::new(RichText::new(note).small().weak()).wrap());
            ui.horizontal(|ui| {
                let ok = ui.add_enabled(problem.is_none(), egui::Button::new(button)).clicked();
                if ui.button("Cancel").clicked() {
                    return 2;
                }
                i32::from((ok || enter) && problem.is_none())
            })
            .inner
        });
        if done == Some(1) {
            let name = OsString::from(&*text);
            match what {
                // Compared as shown, so a name with unreadable bytes isn't changed by accident.
                Naming::Rename(from) if from.file_name().is_some_and(|n| n.to_string_lossy() == *text) => {}
                Naming::Rename(from) => self.worker.submit(Job::Rename { from: from.clone(), name }),
                Naming::Folder(dir) => self.worker.submit(Job::NewFolder { dir: dir.clone(), name }),
                Naming::Layout => {
                    self.say(format!("Saved the layout \u{201c}{text}\u{201d}."));
                    let now = self.arrangement();
                    self.config.layouts.insert(text.clone(), now);
                }
                Naming::File(dir) => self.worker.submit(Job::NewFile { dir: dir.clone(), name }),
            }
        }
        done == Some(0)
    }

    pub(super) fn clash_dialog(&mut self, ctx: &egui::Context, job: &Job, names: &[String]) -> bool {
        let mut choice = None;
        let open = modal(ctx, "clash", 470.0, |ui| {
            ui.heading("Already there");
            match names {
                [one] => ui.label(format!("The folder already has something called \u{201c}{one}\u{201d}.")),
                _ => ui.label(format!("The folder already has {} of these names:", names.len())),
            };
            if names.len() > 1 {
                for n in names.iter().take(6) {
                    ui.weak(n);
                }
                if names.len() > 6 {
                    ui.weak(format!("and {} more", names.len() - 6));
                }
            }
            ui.add_space(4.0);
            ui.weak("Replace moves the old ones to the Trash first. A folder is replaced as a whole, not merged.");
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                for (label, c) in [("Keep both", Clash::KeepBoth), ("Skip these", Clash::Skip), ("Replace", Clash::Replace)] {
                    if ui.button(label).clicked() {
                        choice = Some(c);
                    }
                }
                ui.button("Cancel").clicked()
            })
            .inner
        });
        if let Some(c) = choice {
            let mut job = job.clone();
            if let Job::Copy { clash, .. } | Job::Move { clash, .. } = &mut job {
                *clash = Some(c);
            }
            self.worker.submit(job);
            return false;
        }
        open == Some(false)
    }

    pub(super) fn drop_dialog(&mut self, ctx: &egui::Context, files: &[PathBuf], dest: &Path, at: Pos2, run: bool) -> bool {
        let mut pick = 0;
        let area = egui::Area::new(egui::Id::unique("drop")).order(egui::Order::Foreground).fixed_pos(at).constrain(true).show(ctx, |ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| {
                ui.set_width(230.0);
                ui.weak(format!("{} to {}", count(files.len(), "item"), listing::display(Path::new(dest.file_name().unwrap_or(dest.as_os_str())))));
                ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                    // On some drives every file counts as a program, so copying next to it has to stay possible.
                    let choices: &[_] = match run {
                        false => &[("Copy here", 1), ("Move here", 2)],
                        true if files.iter().all(|f| f.parent() == dest.parent()) => &[("Start it with these", 4)],
                        true => &[("Start it with these", 4), ("Copy to this folder", 1), ("Move to this folder", 2)],
                    };
                    for &(l, i) in choices.iter().chain(&[("Cancel", 3)]) {
                        if ui.add(egui::Button::new(l).frame(false)).clicked() {
                            pick = i;
                        }
                    }
                });
            });
        });
        let outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p)));
        let folder = dest.parent().filter(|_| run && pick < 3).unwrap_or(dest).to_path_buf();
        let (items, dest) = (files.to_vec(), folder);
        match pick {
            1 => self.worker.submit(Job::Copy { items, dest, clash: None }),
            2 => self.worker.submit(Job::Move { items, dest, clash: None }),
            4 => {
                self.background(move || {
                    let command: Vec<OsString> = std::iter::once(&dest).chain(&items).map(|p| p.clone().into_os_string()).collect();
                    desktop::start(&command, dest.parent(), &[]).err().map(|e| Msg::Problem(format!("{} couldn't be started: {e}", dest.display())))
                });
            }
            _ => {}
        }
        pick == 0 && !outside && !ctx.input(|i| i.key_pressed(Key::Escape))
    }

    fn open_with_dialog(&mut self, ctx: &egui::Context, d: &mut Dialog) -> bool {
        let Dialog::OpenWith { files, kind, query, pick, always, fresh } = d else { return false };
        let usual: Vec<&str> = self.programs.for_type(kind).iter().map(|p| &*p.id).collect();
        let mut found: Vec<(i32, &desktop::Program)> = self
            .programs
            .all
            .iter()
            .filter_map(|p| {
                let place = usual.iter().position(|u| *u == p.id).map_or(0, |i| 2000 - i as i32);
                Some((score(query, &p.name)? + place, p))
            })
            .collect();
        found.sort_by_key(|f| -f.0);
        let (down, up, enter) = ctx.input_mut(|i| {
            let none = egui::Modifiers::NONE;
            (i.consume_key(none, Key::ArrowDown), i.consume_key(none, Key::ArrowUp), i.consume_key(none, Key::Enter))
        });
        *pick = (*pick + usize::from(down)).saturating_sub(usize::from(up)).min(found.len().saturating_sub(1));
        let mut chosen = enter.then_some(*pick);
        let open = modal(ctx, "open-with", 440.0, |ui| {
            let pal = palette(ui);
            ui.heading("Open with");
            let edit = ui.add(egui::TextEdit::singleline(query).hint_text("Find a program").desired_width(f32::INFINITY));
            if std::mem::take(fresh) {
                edit.request_focus();
            }
            if edit.changed() {
                *pick = 0;
            }
            egui::ScrollArea::vertical().max_height(300.0).min_scrolled_height(300.0).auto_shrink([false, false]).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, (_, p)) in found.iter().enumerate() {
                    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
                    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, i == *pick, &p.name));
                    if i == *pick || r.hovered() {
                        ui.painter().rect_filled(rect, 5.0, if i == *pick { pal.accent.gamma_multiply(0.22) } else { pal.track });
                    }
                    if i == *pick && (down || up) {
                        r.scroll_to_me(None);
                    }
                    text(ui.painter(), pos2(rect.left() + 10.0, rect.center().y), rect.width() - 20.0, &p.name, 14.0, pal.text);
                    if r.clicked() {
                        chosen = Some(i);
                    }
                }
            });
            ui.checkbox(always, "Always open this kind of file with it").on_hover_text(&*kind);
            ui.button("Cancel").clicked()
        });
        if let Some((_, p)) = chosen.and_then(|i| found.get(i)) {
            let (p, files, kind, always) = ((*p).clone(), files.clone(), kind.clone(), *always);
            self.background(move || {
                if always && let Err(e) = desktop::set_default(&p.id, &kind) {
                    return Some(Msg::Problem(format!("The default couldn't be changed: {e}")));
                }
                desktop::launch(&p, &files).err().map(Msg::Problem)
            });
            return false;
        }
        open == Some(false)
    }

    pub(super) fn palette_dialog(&mut self, ctx: &egui::Context, d: &mut Dialog) -> bool {
        enum Item {
            Do(Action),
            Go(PathBuf),
            Tab(u64, u64),
            NewTab(PathBuf),
            Layout(String),
            Launch(desktop::Program),
        }
        let Dialog::Palette { query, pick, find, fresh, files, programs, folder, inside, loading } = d else { return false };
        // A whole path typed or pasted after the one that's there replaces it.
        if *find == Find::Path
            && let Some(i) = query.rfind("//").or_else(|| query.rfind("/~/"))
        {
            *query = query[i + 1..].into();
        }
        let typed_path = matches!(find, Find::All | Find::Path) && (query.starts_with('/') || query.starts_with('~'));
        let mut items: Vec<(i32, String, String, Item)> = vec![];
        if typed_path {
            let full = match query.strip_prefix('~') {
                Some(rest) => home().join(rest.trim_start_matches('/')),
                None => PathBuf::from(&*query),
            };
            let (parent, last) = if query.ends_with('/') || *query == "~" {
                (full.clone(), String::new())
            } else {
                (full.parent().unwrap_or(&full).to_path_buf(), full.file_name().unwrap_or_default().to_string_lossy().into_owned())
            };
            if *folder != parent {
                folder.clone_from(&parent);
                inside.clear();
                let c = ctx.clone();
                *loading = Some(listing::load(parent, vec![], move || c.request_repaint()));
            }
            if let Some(l) = loading.as_ref().and_then(|r| r.try_recv().ok()) {
                *loading = None;
                let mut e = l.result.unwrap_or_default();
                listing::sort(&mut e, listing::Sort::default());
                *inside = e.into_iter().filter(|e| e.is_dir).map(|e| folder.join(e.rel)).collect();
            }
            if last.is_empty() {
                items.push((i32::MAX, format!("Go to {}", listing::display(&full)), String::new(), Item::Go(full)));
            }
            for p in inside.iter() {
                let name = listing::display(Path::new(p.file_name().unwrap_or_default()));
                if let Some(s) = score(&last, &name).filter(|_| !name.starts_with('.') || last.starts_with('.')) {
                    items.push((s, name, listing::display(p), Item::Go(p.clone())));
                }
            }
        } else {
            let all = matches!(find, Find::All | Find::Path);
            for (name, p) in programs.iter().filter(|_| all) {
                if let Some(s) = score(query, name) {
                    items.push((s + 30, name.clone(), count(files.len(), "item"), Item::Launch(p.clone())));
                }
            }
            for &a in Action::ALL.iter().filter(|a| all && **a != Action::Palette) {
                let other = self.config.aliases.get(a.id()).map_or("", String::as_str);
                // Typing a command's own short name in full always finds it first.
                let exact = !query.is_empty() && other.eq_ignore_ascii_case(query.trim());
                let best = score(query, a.label()).max(if other.is_empty() { None } else { score(query, other) });
                if let Some(s) = if exact { Some(1 << 20) } else { best } {
                    let name = if other.is_empty() { a.label().into() } else { format!("{} ({other})", a.label()) };
                    items.push((s + 40, name, self.config.keys.text(a), Item::Do(a)));
                }
            }
            if *find == Find::Tabs || (all && !query.is_empty()) {
                let nearly = if all { 20 } else { 100 };
                for (id, t) in self.panes.iter().flat_map(|(id, p)| p.tabs.iter().map(move |t| (*id, t))) {
                    let place = listing::display(&t.dir);
                    if let Some(s) = score(query, &place) {
                        items.push((s + nearly, if all { format!("Tab: {}", t.title()) } else { t.title() }, place, Item::Tab(id, t.id)));
                    }
                }
            }
            if *find == Find::Tabs {
                let mut seen = HashSet::new();
                for d in self.config.closed.iter().rev().filter(|d| seen.insert(*d)) {
                    let place = listing::display(d);
                    if let Some(s) = score(query, &place) {
                        let name = d.file_name().map_or("/".into(), |n| listing::display(Path::new(n)));
                        items.push((s, format!("Closed: {name}"), place, Item::NewTab(d.clone())));
                    }
                }
            }
            for name in self.config.layouts.keys().filter(|_| *find == Find::Layouts || (all && !query.is_empty())) {
                if let Some(s) = score(query, name) {
                    let shown = if all { format!("Layout: {name}") } else { name.clone() };
                    items.push((s + 20, shown, String::new(), Item::Layout(name.clone())));
                }
            }
            let places: Vec<PathBuf> = {
                let w = self.watch.lock().unwrap();
                w.places.iter().chain(&w.drives).map(|p| p.path.clone()).collect()
            };
            let mut seen = std::collections::HashSet::new();
            for p in self.config.recent.iter().chain(&self.config.pins).chain(&places).filter(|p| all && seen.insert(*p)) {
                let shown = listing::display(p);
                if let Some(s) = score(query, &shown) {
                    let name = p.file_name().map_or("/".into(), |n| listing::display(Path::new(n)));
                    items.push((s - if query.is_empty() { 500 } else { 0 }, name, shown, Item::Go(p.clone())));
                }
            }
        }
        if !query.is_empty() {
            items.sort_by_key(|i| -i.0);
        }
        items.truncate(200);

        let (down, up, enter, tab) = ctx.input_mut(|i| {
            let none = egui::Modifiers::NONE;
            (i.consume_key(none, Key::ArrowDown), i.consume_key(none, Key::ArrowUp), i.consume_key(none, Key::Enter), i.consume_key(none, Key::Tab))
        });
        let moved = down || up;
        *pick = (*pick + usize::from(down)).saturating_sub(usize::from(up)).min(items.len().saturating_sub(1));
        if tab && let Some((.., Item::Go(p))) = items.get(*pick) {
            *query = format!("{}/", p.to_string_lossy().trim_end_matches('/'));
            *pick = 0;
            *fresh = true;
        }
        let mut chosen = (enter && !items.is_empty()).then_some(*pick);
        let width = (ctx.content_rect().width() - 40.0).min(620.0);
        let area = egui::Modal::default_area(egui::Id::unique("palette")).anchor(Align2::CENTER_TOP, vec2(0.0, 60.0));
        let m = egui::Modal::new(egui::Id::unique("palette")).area(area).show(ctx, |ui| {
            ui.set_width(width);
            let pal = palette(ui);
            let mut edit = egui::TextEdit::singleline(query)
                .id(egui::Id::unique("palette-box"))
                .hint_text(match find {
                    Find::All => "Type a command, a folder, or a path starting with / or ~",
                    Find::Path => "Type a path. Tab completes it.",
                    Find::Tabs => "Find an open or closed tab",
                    Find::Layouts => "Find a saved layout",
                })
                .desired_width(f32::INFINITY)
                .lock_focus(true)
                .show(ui);
            if std::mem::take(fresh) {
                edit.response.request_focus();
                let end = egui::text::CCursor::new(query.chars().count());
                edit.state.cursor.set_char_range(Some(egui::text::CCursorRange::one(end)));
                edit.state.store(ui.ctx(), edit.response.id);
            }
            if edit.response.changed() {
                *pick = 0;
            }
            ui.add_space(4.0);
            ui.allocate_ui(vec2(width, 380.0), |ui| {
                ui.set_min_height(380.0);
                ui.spacing_mut().item_spacing.y = 0.0;
                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    for (i, (_, name, side, item)) in items.iter().enumerate() {
                        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
                        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, i == *pick, name));
                        if i == *pick || r.hovered() {
                            ui.painter().rect_filled(rect, 5.0, if i == *pick { pal.accent.gamma_multiply(0.22) } else { pal.track });
                        }
                        if i == *pick && moved {
                            r.scroll_to_me(None);
                        }
                        if matches!(item, Item::Go(_) | Item::Tab(..) | Item::NewTab(_)) {
                            folder_icon(ui.painter(), pos2(rect.left() + 15.0, rect.center().y), pal.accent, false);
                        }
                        let used = text(ui.painter(), pos2(rect.left() + 30.0, rect.center().y), width * 0.55, name, 14.0, pal.text);
                        let room = width - used - 60.0;
                        let g = ui.painter().layout_job(clipped(side, 12.0, pal.weak, room));
                        ui.painter().galley(pos2(rect.right() - 10.0 - g.size().x, rect.center().y - g.size().y / 2.0), g, pal.weak);
                        if r.clicked() {
                            chosen = Some(i);
                        }
                    }
                    if items.is_empty() {
                        ui.add_space(12.0);
                        ui.weak(if loading.is_some() { "Loading…" } else { "Nothing matches." });
                    }
                });
            });
        });
        if let Some(i) = chosen {
            match items.swap_remove(i).3 {
                Item::Do(a) => self.run(a, ctx),
                Item::Go(p) => self.go(p),
                Item::Tab(pane, tab) => self.show_tab(pane, tab),
                Item::NewTab(d) => {
                    self.config.closed.retain(|c| *c != d);
                    self.new_tab(d, ctx);
                }
                Item::Layout(name) => self.todo.push(Todo::Layout(name)),
                Item::Launch(p) => self.todo.push(Todo::Launch(p, files.clone())),
            }
            return false;
        }
        !m.should_close()
    }
}
