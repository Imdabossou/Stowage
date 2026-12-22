//! The settings window.

use super::*;
use crate::config::{Colours, Style};
use crate::keys::Presses;

/// Stop waiting for more keys this long after the last press.
const PAUSE: Duration = Duration::from_millis(900);

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Page {
    General,
    Look,
    Commands,
    Layouts,
}

impl App {
    pub(super) fn settings_dialog(
        &mut self,
        ctx: &egui::Context,
        page: &mut Page,
        recording: &mut Option<(Action, Presses, Instant)>,
        note: &mut String,
    ) -> bool {
        self.record(ctx, recording, note);
        let mut leave = false;
        modal(ctx, "settings", 600.0, |ui| {
            ui.horizontal(|ui| {
                ui.heading("Settings");
                ui.add_space(12.0);
                for (p, name) in [(Page::General, "General"), (Page::Look, "Look"), (Page::Commands, "Commands"), (Page::Layouts, "Layouts")] {
                    if ui.selectable_label(*page == p, name).clicked() {
                        *page = p;
                        *recording = None;
                        note.clear();
                    }
                }
            });
            ui.separator();
            // The same size for every page, so the buttons don't move.
            let height = (ctx.content_rect().height() - 200.0).clamp(160.0, 460.0);
            ui.allocate_ui(vec2(ui.available_width(), height), |ui| {
                ui.set_min_height(height);
                egui::ScrollArea::vertical().id_salt(*page as u8).auto_shrink([false, false]).show(ui, |ui| match page {
                    Page::General => self.general_page(ui),
                    Page::Look => self.look_page(ui),
                    Page::Commands => self.commands_page(ui, recording, note),
                    Page::Layouts => leave = self.layouts_page(ui),
                });
            });
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 80.0, 34.0), Sense::hover());
                ui.put(r, |ui: &mut egui::Ui| {
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| ui.add(egui::Label::new(RichText::new(&*note).small().weak()).wrap()))
                        .inner
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| ui.button("Done").clicked()).inner
            })
            .inner
        }) == Some(false)
            && !leave
    }

    fn general_page(&mut self, ui: &mut egui::Ui) {
        let mut hidden = self.config.hidden;
        if ui.checkbox(&mut hidden, "Show hidden files").changed() {
            self.todo.push(Todo::Run(Action::Hidden));
        }
        ui.checkbox(&mut self.config.folder_sizes, "Show how much is in each folder")
            .on_hover_text("Reads everything inside them, which can take a while");
        ui.checkbox(&mut self.config.empty_up, "Double-click an empty spot to open the parent folder");
        ui.checkbox(&mut self.config.past_end, "Let lists scroll past the last item");
        let mut keep = !self.config.forget;
        if ui.checkbox(&mut keep, "Remember visited folders and closed tabs").changed() {
            self.config.forget = !keep;
            if !keep {
                self.config.recent.clear();
                self.config.closed.clear();
                self.config.lately.clear();
            }
        }
        ui.add_space(8.0);
        ui.strong("Use Stowage everywhere");
        ui.weak("Folders open with it, and so does \u{201c}show in folder\u{201d} in browsers and other programs.");
        ui.horizontal(|ui| {
            if ui.button("Make it the default file manager").clicked() {
                self.background(|| {
                    let before = desktop::folder_program();
                    Some(match desktop::become_default() {
                        Ok(()) => Msg::Default(before),
                        Err(e) => Msg::Problem(format!("The default couldn't be changed: {e}")),
                    })
                });
            }
            let before = self.config.before.clone();
            if ui
                .add_enabled(before.is_some(), egui::Button::new("Go back to the old one"))
                .on_hover_text(before.clone().unwrap_or_default())
                .clicked()
                && let Some(b) = before
            {
                self.background(move || {
                    Some(match desktop::give_back(&b) {
                        Ok(()) => Msg::Note("Folders open with your old file manager again.".into()),
                        Err(e) => Msg::Problem(format!("The default couldn't be changed: {e}")),
                    })
                });
            }
        });
    }

    fn look_page(&mut self, ui: &mut egui::Ui) {
        let row = |ui: &mut egui::Ui, name: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(130.0, 26.0), Sense::hover());
                text(ui.painter(), r.left_center(), 130.0, name, 14.0, palette(ui).text);
                add(ui);
            });
        };
        row(ui, "Theme", &mut |ui| {
            for (label, value) in [("System", ""), ("Light", "light"), ("Dark", "dark")] {
                if ui.selectable_label(self.config.theme == value, label).clicked() {
                    self.config.theme = value.into();
                    set_theme(ui.ctx(), value);
                }
            }
        });
        let style = &mut self.config.style;
        row(ui, "Size of everything", &mut |ui| {
            for percent in [80, 90, 100, 110, 125, 150, 175, 200] {
                let scale = percent as f32 / 100.0;
                if ui.selectable_label((style.scale - scale).abs() < 0.01, percent.to_string()).clicked() {
                    style.scale = scale;
                }
            }
            ui.weak("%");
        });
        row(ui, "Line height", &mut |ui| {
            ui.add(egui::Slider::new(&mut style.row, 18.0..=44.0).step_by(1.0));
        });
        ui.checkbox(&mut style.title_bar, "Use the desktop's title bar").on_hover_text("Otherwise the tabs take its place");
        ui.checkbox(&mut style.animations, "Animations");
        ui.checkbox(&mut style.tips, "Show tips when the pointer rests on something");
        ui.separator();
        ui.horizontal(|ui| {
            ui.strong("Colours");
            ui.weak(if plasma::get().is_some() {
                "These follow Plasma unless you choose your own here."
            } else {
                "The accent follows your system unless you choose one here."
            });
        });
        colours(ui, "Light", &mut style.light, false);
        colours(ui, "Dark", &mut style.dark, true);
        ui.add_space(6.0);
        if ui.add_enabled(*style != Style::default(), egui::Button::new("Back to the usual look")).clicked() {
            *style = Style::default();
        }
    }

    fn commands_page(&mut self, ui: &mut egui::Ui, recording: &mut Option<(Action, Presses, Instant)>, note: &mut String) {
        ui.weak("Click a shortcut, then press the new one. It can be several presses in a row, like Ctrl+K Ctrl+S. Backspace removes it.");
        ui.weak("A short name is another way to find a command in the command box.");
        ui.horizontal(|ui| {
            if ui.button("Reset shortcuts").clicked() {
                self.config.keys.reset();
                *note = "All shortcuts are back to their defaults.".into();
            }
        });
        ui.add_space(4.0);
        for &a in Action::ALL {
            ui.horizontal(|ui| {
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width() - 290.0, 26.0), Sense::hover());
                text(ui.painter(), r.left_center(), r.width(), a.label(), 14.0, palette(ui).text);
                let mut other = self.config.aliases.get(a.id()).cloned().unwrap_or_default();
                let edit = egui::TextEdit::singleline(&mut other).id_salt(a.id()).hint_text("None").desired_width(90.0);
                if ui.add(edit).changed() {
                    if other.is_empty() {
                        self.config.aliases.remove(a.id());
                    } else {
                        self.config.aliases.insert(a.id().into(), other);
                    }
                }
                let now = recording.as_ref().filter(|r| r.0 == a);
                let shown = match now {
                    Some((_, p, _)) if p.is_empty() => "Press keys…".into(),
                    Some((_, p, _)) => format!("{}…", keys::show(p)),
                    None => Some(self.config.keys.text(a)).filter(|t| !t.is_empty()).unwrap_or_else(|| "None".into()),
                };
                let button = egui::Button::new(shown).min_size(vec2(160.0, 0.0)).selected(now.is_some()).truncate();
                if ui.add_sized([160.0, 26.0], button).clicked() {
                    *recording = if now.is_some() { None } else { Some((a, vec![], Instant::now())) };
                    note.clear();
                }
            });
        }
    }

    /// Returns whether to close the settings: the box that asks for a name can only open after that.
    fn layouts_page(&mut self, ui: &mut egui::Ui) -> bool {
        ui.weak("A layout is a set of panes and tabs you can come back to. Open one from here or from the command box.");
        let save = ui.button("Save the current one…").clicked();
        if save {
            self.todo.push(Todo::Run(Action::SaveLayout));
        }
        ui.add_space(4.0);
        let mut gone = None;
        for (name, (tree, panes)) in &self.config.layouts {
            ui.horizontal(|ui| {
                if ui.button("Open").clicked() {
                    self.todo.push(Todo::Layout(name.clone()));
                }
                if ui.button("Delete").clicked() {
                    gone = Some(name.clone());
                }
                let tabs = panes.values().map(|p| p.0.len()).sum();
                ui.label(name);
                ui.weak(format!("{}, {}", count(tree.panes().len(), "pane"), count(tabs, "tab")));
            });
        }
        if let Some(name) = gone {
            self.config.layouts.remove(&name);
        }
        if self.config.layouts.is_empty() {
            ui.weak("Nothing saved yet.");
        }
        save
    }

    /// Collects the presses of a new shortcut. A short pause ends it.
    fn record(&mut self, ctx: &egui::Context, recording: &mut Option<(Action, Presses, Instant)>, note: &mut String) {
        let Some((a, presses, last)) = recording else { return };
        let a = *a;
        let mut new = vec![];
        ctx.input_mut(|i| {
            i.events.retain(|e| match e {
                Event::Key { key, pressed: true, repeat: false, modifiers, .. } if !Shortcut::is_modifier(*key) => {
                    new.push(Shortcut::from_press(*key, *modifiers));
                    false
                }
                Event::Key { .. } | Event::Text(_) => false,
                _ => true,
            });
        });
        for s in new {
            let bare = !s.ctrl && !s.alt && !s.shift;
            if s.key == Key::Escape {
                *recording = None;
                return;
            }
            if presses.is_empty() && bare && s.key == Key::Backspace {
                self.config.keys.remove(a);
                *note = format!("\u{201c}{}\u{201d} has no shortcut now.", a.label());
                *recording = None;
                return;
            }
            if presses.is_empty() && !s.allowed() {
                *note = format!("{s} can't come first. Include Ctrl or Alt, or use a function key.");
                *recording = None;
                return;
            }
            presses.push(s);
            *last = Instant::now();
        }
        if presses.is_empty() {
            return;
        }
        if let Some(left) = PAUSE.checked_sub(last.elapsed()).filter(|_| presses.len() < 4) {
            return ctx.request_repaint_after(left);
        }
        let lost = self.config.keys.set(a, presses);
        *note = format!("{} now runs \u{201c}{}\u{201d}.", keys::show(presses), a.label());
        if !lost.is_empty() {
            let names: Vec<_> = lost.iter().map(|o| format!("\u{201c}{}\u{201d}", o.label())).collect();
            note.push_str(&format!(" No shortcut any more: {}.", names.join(", ")));
        }
        *recording = None;
    }
}

fn colours(ui: &mut egui::Ui, name: &str, c: &mut Colours, dark: bool) {
    let usual = theme::usual(dark);
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(60.0, 26.0), Sense::hover());
        text(ui.painter(), r.left_center(), 60.0, name, 14.0, palette(ui).text);
        for (label, own, now) in [
            ("Accent", &mut c.accent, usual.accent),
            ("Window", &mut c.background, usual.bg),
            ("Panes", &mut c.panes, usual.card),
            ("Text", &mut c.text, usual.text),
        ] {
            let mut rgb = own.unwrap_or([now.r(), now.g(), now.b()]);
            if ui.color_edit_button_srgb(&mut rgb).changed() {
                *own = Some(rgb);
            }
            ui.label(label);
        }
        if ui.add_enabled(*c != Colours::default(), egui::Button::new("Reset")).clicked() {
            *c = Colours::default();
        }
    });
}
