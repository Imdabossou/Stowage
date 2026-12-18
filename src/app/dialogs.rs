//! Everything that opens over the window.

use super::*;

impl App {
    pub(super) fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialog.take() else { return };
        let keep = match &mut d {
            Dialog::Name { what, text, fresh } => self.name_dialog(ctx, what, text, fresh),
            Dialog::Clash(job, names) => self.clash_dialog(ctx, job, names),
            Dialog::Drop { files, dest, at, run } => self.drop_dialog(ctx, files, dest, *at, *run),
            Dialog::OpenWith { .. } => self.open_with_dialog(ctx, &mut d),
            Dialog::Palette { .. } => self.palette_dialog(ctx, &mut d),
            Dialog::Settings { recording, note } => self.settings_dialog(ctx, recording, note),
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

    pub(super) fn name_dialog(&mut self, ctx: &egui::Context, what: &Naming, text: &mut String, fresh: &mut bool) -> bool {
        let (title, button) = match what {
            Naming::Rename(_) => ("Rename", "Rename"),
            Naming::Folder(_) => ("New folder", "Create"),
            Naming::File(_) => ("New file", "Create"),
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
                    .filter(|&i| i > 0 && !matches!(what, Naming::Folder(_)))
                    .map_or(text.chars().count(), |i| text[..i].chars().count());
                use egui::text::{CCursor, CCursorRange};
                edit.state.cursor.set_char_range(Some(CCursorRange::two(CCursor::new(0), CCursor::new(end))));
                edit.state.store(ui.ctx(), edit.response.id);
            }
            let enter = edit.response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            // Always takes up the same space, so the buttons stay put.
            ui.add_sized(
                [ui.available_width(), 34.0],
                egui::Label::new(RichText::new(if text.is_empty() { "" } else { problem.as_deref().unwrap_or("") }).small().weak()).wrap(),
            );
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
                    let choices: &[_] = if run { &[("Start it with these", 4)] } else { &[("Copy here", 1), ("Move here", 2)] };
                    for &(l, i) in choices.iter().chain(&[("Cancel", 3)]) {
                        if ui.add(egui::Button::new(l).frame(false)).clicked() {
                            pick = i;
                        }
                    }
                });
            });
        });
        let outside = ctx.input(|i| i.pointer.any_pressed() && i.pointer.interact_pos().is_some_and(|p| !area.response.rect.contains(p)));
        let (items, dest) = (files.to_vec(), dest.to_path_buf());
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
        }
        let Dialog::Palette { query, pick, path, fresh, folder, inside, loading } = d else { return false };
        let typed_path = query.starts_with('/') || query.starts_with('~');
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
            for &a in Action::ALL.iter().filter(|a| **a != Action::Palette) {
                if let Some(s) = score(query, a.label()) {
                    items.push((s + 40, a.label().into(), self.config.keys.text(a), Item::Do(a)));
                }
            }
            let places: Vec<PathBuf> = {
                let w = self.watch.lock().unwrap();
                w.places.iter().chain(&w.drives).map(|p| p.path.clone()).collect()
            };
            let mut seen = std::collections::HashSet::new();
            for p in self.config.recent.iter().chain(&self.config.pins).chain(&places).filter(|p| seen.insert(*p)) {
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
                .hint_text(if *path { "Type a path. Tab completes it." } else { "Type a command, a folder, or a path starting with / or ~" })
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
                        if matches!(item, Item::Go(_)) {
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
            }
            return false;
        }
        !m.should_close()
    }

    pub(super) fn settings_dialog(&mut self, ctx: &egui::Context, recording: &mut Option<Action>, note: &mut String) -> bool {
        if let Some(a) = *recording {
            let press = ctx.input_mut(|i| {
                let at = i.events.iter().position(|e| matches!(e, Event::Key { pressed: true, .. }))?;
                match i.events.remove(at) {
                    Event::Key { key, modifiers, .. } => Some(Shortcut::from_press(key, modifiers)),
                    _ => None,
                }
            });
            if let Some(s) = press {
                *recording = None;
                *note = if s.key == Key::Escape {
                    String::new()
                } else if !s.allowed() {
                    format!("{s} can't be used. Include Ctrl or Alt, or use a function key.")
                } else {
                    match self.config.keys.set(a, s) {
                        Some(old) => format!("{s} now runs \u{201c}{}\u{201d}. \u{201c}{}\u{201d} has no shortcut any more.", a.label(), old.label()),
                        None => format!("{s} now runs \u{201c}{}\u{201d}.", a.label()),
                    }
                };
            }
        }
        modal(ctx, "settings", 520.0, |ui| {
            ui.heading("Settings");
            ui.horizontal(|ui| {
                ui.label("Theme");
                for (label, value) in [("System", ""), ("Light", "light"), ("Dark", "dark")] {
                    if ui.selectable_label(self.config.theme == value, label).clicked() {
                        self.config.theme = value.into();
                        set_theme(ctx, value);
                    }
                }
            });
            let mut hidden = self.config.hidden;
            if ui.checkbox(&mut hidden, "Show hidden files").changed() {
                self.todo.push(Todo::Run(Action::Hidden));
            }
            ui.checkbox(&mut self.config.folder_sizes, "Show how much is in each folder")
                .on_hover_text("Reads everything inside them, which can take a while");
            if ui.button("Open folders with Stowage").on_hover_text("Makes it the default file manager and adds it to the app menu").clicked() {
                *note = "Asking the system…".into();
                self.background(|| {
                    Some(match desktop::become_default() {
                        Ok(()) => Msg::Note("Folders now open with Stowage.".into()),
                        Err(e) => Msg::Problem(format!("The default couldn't be changed: {e}")),
                    })
                });
                note.clear();
            }
            ui.separator();
            ui.horizontal(|ui| {
                ui.strong("Shortcuts");
                ui.weak("Click one, then press the new keys.");
            });
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 330.0).clamp(120.0, 420.0)).auto_shrink([false, false]).show(
                ui,
                |ui| {
                    for &a in Action::ALL {
                        ui.horizontal(|ui| {
                            ui.label(a.label());
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                let rec = *recording == Some(a);
                                let shown = if rec { "Press keys…".into() } else { self.config.keys.text(a) };
                                if ui
                                    .add(
                                        egui::Button::new(if shown.is_empty() { "None".into() } else { shown })
                                            .min_size(vec2(130.0, 0.0))
                                            .selected(rec),
                                    )
                                    .clicked()
                                {
                                    *recording = if rec { None } else { Some(a) };
                                    note.clear();
                                }
                            });
                        });
                    }
                },
            );
            ui.add_sized([ui.available_width(), 34.0], egui::Label::new(RichText::new(&*note).small().weak()).wrap());
            ui.horizontal(|ui| {
                if ui.button("Reset shortcuts").clicked() {
                    self.config.keys.reset();
                    *note = "All shortcuts are back to their defaults.".into();
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.button("Done").clicked()).inner
            })
            .inner
        }) == Some(false)
    }
}
