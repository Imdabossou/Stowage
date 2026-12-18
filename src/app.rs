//! The window: places on the left, panes with tabs, the command box and the dialogs.

use crate::config::{self, Config, SavedPanes};
use crate::keys::{Action, Shortcut};
use crate::layout::{Node, Zone};
use crate::listing::{self, Column, Place, Watch, fmt_size, fmt_time};
use crate::ops::{Clash, Job, Outcome, Record, Worker};
use crate::search::score;
use crate::tab::Tab;
use crate::theme::{self, Palette, palette};
use eframe::egui::{
    self, Align, Align2, Color32, DragAndDrop, Event, FontId, Key, Layout, Pos2, Rect, RichText, Sense, Stroke, UiBuilder, pos2, vec2,
};
use std::collections::{BTreeMap, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

const ROW: f32 = 25.0;
/// Room right of the last column, so the scroll bar doesn't cover it.
const EDGE: f32 = 12.0;

pub fn run(folders: Vec<PathBuf>, theme: Option<String>, size: [f32; 2]) -> eframe::Result {
    let mut viewport =
        egui::ViewportBuilder::default().with_title("Stowage").with_app_id("stowage").with_inner_size(size).with_min_inner_size([640.0, 400.0]);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/stowage.png")) {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Glow, ..Default::default() };
    eframe::run_native("Stowage", options, Box::new(move |cc| Ok(Box::new(App::new(cc, folders, theme)))))
}

struct Pane {
    tabs: Vec<Tab>,
    active: usize,
}

impl Pane {
    fn tab(&mut self) -> &mut Tab {
        &mut self.tabs[self.active]
    }
}

/// What's being dragged with the mouse.
enum Drag {
    Files(Vec<PathBuf>),
    Tab { pane: u64, tab: u64 },
}

enum Naming {
    Rename(PathBuf),
    Folder(PathBuf),
    File(PathBuf),
}

enum Dialog {
    Name {
        what: Naming,
        text: String,
        fresh: bool,
    },
    Clash(Job, Vec<String>),
    Drop {
        files: Vec<PathBuf>,
        dest: PathBuf,
        at: Pos2,
    },
    Palette {
        query: String,
        pick: usize,
        path: bool,
        fresh: bool,
        folder: PathBuf,
        inside: Vec<PathBuf>,
        loading: Option<mpsc::Receiver<listing::Loaded>>,
    },
    Settings {
        recording: Option<Action>,
        note: String,
    },
    Errors(Vec<String>),
    Busy,
}

#[derive(Default)]
struct Clipboard {
    files: Vec<PathBuf>,
    cut: bool,
    /// What we put on the system clipboard. If it's since changed, another app copied something.
    text: String,
}

/// Work that has to wait until the pane being drawn is back in place.
enum Todo {
    Run(Action),
    Open(PathBuf, bool),
    OpenTab(PathBuf),
    CloseTab(u64, usize),
    Copy(bool),
    Paste,
}

pub struct App {
    config: Config,
    saved: String,
    /// When to save, set as soon as something differs from the file.
    save_at: Option<Instant>,
    panes: BTreeMap<u64, Pane>,
    focus: u64,
    tree: Node,
    next: u64,
    worker: Worker,
    undo: Vec<Record>,
    watch: Arc<Mutex<Watch>>,
    dialog: Option<Dialog>,
    waiting: VecDeque<Dialog>,
    clip: Clipboard,
    message: (String, bool),
    notes: (mpsc::Sender<String>, mpsc::Receiver<String>),
    todo: Vec<Todo>,
    drop_rows: Vec<(Rect, PathBuf)>,
    last_accent: Option<Color32>,
    may_save: bool,
    /// The saved layout, kept as it is because this window was opened for particular folders.
    session: Option<(Option<Node>, SavedPanes)>,
    fonts: Option<mpsc::Receiver<egui::FontDefinitions>>,
    fonts_asked: bool,
    quitting: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, folders: Vec<PathBuf>, theme_flag: Option<String>) -> App {
        let ctx = &cc.egui_ctx;
        crate::system_accent::start(ctx);
        theme::apply(ctx);
        let config::Read { mut config, problem, may_save } = config::load();
        set_theme(ctx, theme_flag.as_deref().unwrap_or(&config.theme));
        let wake = |ctx: &egui::Context| {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        let home = home();
        let mut app = App {
            saved: String::new(),
            save_at: None,
            panes: BTreeMap::new(),
            focus: 0,
            tree: Node::Pane(0),
            next: 1,
            worker: Worker::start(wake(ctx)),
            undo: vec![],
            watch: listing::watch(wake(ctx)),
            dialog: None,
            waiting: VecDeque::new(),
            clip: Clipboard::default(),
            message: (problem.clone().unwrap_or_default(), problem.is_some()),
            may_save,
            session: None,
            notes: mpsc::channel(),
            todo: vec![],
            drop_rows: vec![],
            last_accent: None,
            fonts: None,
            fonts_asked: false,
            quitting: false,
            config: Config::default(),
        };
        if !folders.is_empty() && config.layout.is_some() {
            app.session = Some((config.layout.clone(), config.panes.clone()));
        }
        // Reopen the last session, but only if the layout and the tabs agree with each other.
        let session = config.layout.take().filter(|n| {
            let mut ids = n.panes();
            ids.sort_unstable();
            folders.is_empty() && ids.iter().eq(config.panes.keys()) && config.panes.values().all(|(tabs, _)| !tabs.is_empty())
        });
        if let Some(tree) = session {
            for (id, (dirs, active)) in std::mem::take(&mut config.panes) {
                let tabs: Vec<_> = dirs.into_iter().map(|d| Tab::new(app.id(), d, ctx)).collect();
                app.panes.insert(id, Pane { active: active.min(tabs.len() - 1), tabs });
                app.next = app.next.max(id + 1);
            }
            app.focus = tree.panes()[0];
            app.tree = tree;
        } else {
            let dirs = if folders.is_empty() { vec![home] } else { folders };
            let tabs = dirs.into_iter().map(|d| Tab::new(app.id(), d, ctx)).collect();
            app.panes.insert(0, Pane { tabs, active: 0 });
        }
        app.config = config;
        app
    }

    fn id(&mut self) -> u64 {
        self.next += 1;
        self.next
    }

    fn tab(&mut self) -> &mut Tab {
        self.panes.get_mut(&self.focus).unwrap().tab()
    }

    fn say(&mut self, text: impl Into<String>) {
        self.message = (text.into(), false);
    }

    fn ask(&mut self, d: Dialog) {
        if self.dialog.is_none() {
            self.dialog = Some(d);
        } else {
            self.waiting.push_back(d);
        }
    }

    // ---- Background results -------------------------------------------------------------

    fn poll(&mut self, ctx: &egui::Context) {
        let (hidden, sort) = (self.config.hidden, self.config.sort);
        while let Ok(out) = self.worker.done.try_recv() {
            self.finished(out);
        }
        while let Ok(n) = self.notes.1.try_recv() {
            self.message = (n, true);
        }
        let mut dirs = vec![];
        {
            let w = self.watch.lock().unwrap();
            for p in self.panes.values_mut() {
                for t in &mut p.tabs {
                    t.poll(hidden, sort);
                }
                let t = p.tab();
                dirs.push(t.dir.clone());
                if !t.busy() && !t.searching() && w.stamps.get(&t.dir).is_some_and(|s| *s != t.stamp && t.answered != Some(*s)) {
                    t.answered = w.stamps.get(&t.dir).copied();
                    t.reload(hidden);
                }
            }
        }
        dirs.sort_unstable();
        dirs.dedup();
        let mut w = self.watch.lock().unwrap();
        if w.dirs != dirs {
            w.dirs = dirs;
        }
        drop(w);
        if self.worker.busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        if self.dialog.is_none() {
            self.dialog = self.waiting.pop_front();
        }
        self.find_fonts(ctx);
        self.autosave(ctx);
    }

    /// The settings and open tabs as they'd be saved now.
    fn snapshot(&mut self) -> Option<String> {
        (self.config.layout, self.config.panes) = self.session.clone().unwrap_or_else(|| {
            let panes = self.panes.iter().map(|(id, p)| (*id, (p.tabs.iter().map(|t| t.dir.clone()).collect(), p.active)));
            (Some(self.tree.clone()), panes.collect())
        });
        // A folder name that isn't valid Unicode can't be written, so save everything else.
        serde_json::to_string_pretty(&self.config).ok().or_else(|| {
            self.config.panes.clear();
            self.config.layout = None;
            self.config.recent.retain(|p| p.to_str().is_some());
            self.config.pins.retain(|p| p.to_str().is_some());
            serde_json::to_string_pretty(&self.config).ok()
        })
    }

    /// Saves a second after a change, and asks to be woken for it: an idle window draws nothing.
    fn autosave(&mut self, ctx: &egui::Context) {
        const DELAY: Duration = Duration::from_secs(1);
        if !self.may_save || self.snapshot().is_none_or(|now| now == self.saved) {
            self.save_at = None;
            return;
        }
        let at = *self.save_at.get_or_insert_with(|| Instant::now() + DELAY);
        match at.checked_duration_since(Instant::now()) {
            Some(left) if !left.is_zero() => ctx.request_repaint_after(left),
            _ => self.save(),
        }
    }

    fn save(&mut self) {
        self.save_at = None;
        if let Some(json) = self.snapshot().filter(|j| self.may_save && *j != self.saved) {
            if let Err(e) = config::save(&json) {
                self.message = (format!("Your settings couldn't be saved: {e}"), true);
            }
            self.saved = json;
        }
    }

    fn finished(&mut self, out: Outcome) {
        if let Some((job, names)) = out.clashes {
            return self.ask(Dialog::Clash(job, names));
        }
        if let Some(r) = out.record {
            // What couldn't be undone goes below the next one, so it doesn't block the rest.
            let at = if out.undo && !out.cancelled { self.undo.len().saturating_sub(1) } else { self.undo.len() };
            self.undo.insert(at, r);
            if self.undo.len() > 100 {
                self.undo.remove(0);
            }
        }
        let hidden = self.config.hidden;
        for p in self.panes.values_mut() {
            let t = p.tab();
            // The worker reports real paths, so compare names within this folder only.
            let real = std::path::absolute(&t.dir).unwrap_or_else(|_| t.dir.clone());
            t.want = out.created.iter().filter(|c| c.parent() == Some(&real)).filter_map(|c| c.file_name().map(PathBuf::from)).collect();
            t.reload(hidden);
        }
        match out.errors.len() {
            0 if out.cancelled => self.say("Cancelled. Anything already finished can be undone."),
            0 => self.say(out.label),
            1 => self.message = (out.errors.into_iter().next().unwrap(), true),
            n => {
                self.message = (format!("{n} items had a problem."), true);
                self.ask(Dialog::Errors(out.errors));
            }
        }
    }

    /// egui's own fonts cover Latin, Greek and Cyrillic. For anything else, borrow the system's.
    fn find_fonts(&mut self, ctx: &egui::Context) {
        if let Some(f) = self.fonts.as_ref().and_then(|r| r.try_recv().ok()) {
            ctx.set_fonts(f);
            self.fonts = None;
        }
        if !self.fonts_asked && self.panes.values().any(|p| p.tabs[p.active].foreign) {
            self.fonts_asked = true;
            let (tx, rx) = mpsc::channel();
            let ctx = ctx.clone();
            std::thread::spawn(move || {
                let mut fonts = egui::FontDefinitions::default();
                for lang in ["ja", "ko", "zh-cn", "ar", "he", "hi", "th"] {
                    let Ok(o) = std::process::Command::new("fc-match").args(["-f", "%{file}|%{index}|%{lang}", &format!(":lang={lang}")]).output()
                    else {
                        return;
                    };
                    let o = String::from_utf8_lossy(&o.stdout).into_owned();
                    let mut p = o.splitn(3, '|');
                    let (Some(file), Some(index), Some(langs)) = (p.next(), p.next(), p.next()) else { continue };
                    // fc-match always answers with something, even if it can't write the language.
                    let key = format!("{file}#{index}");
                    if !langs.split('|').any(|l| l == lang) || fonts.font_data.contains_key(&key) {
                        continue;
                    }
                    let Ok(data) = std::fs::read(file) else { continue };
                    let mut data = egui::FontData::from_owned(data);
                    data.index = index.parse::<u32>().unwrap_or(0) & 0xffff;
                    fonts.font_data.insert(key.clone(), Arc::new(data));
                    for family in fonts.families.values_mut() {
                        family.push(key.clone());
                    }
                }
                let _ = tx.send(fonts);
                ctx.request_repaint();
            });
            self.fonts = Some(rx);
        }
    }

    // ---- Commands -----------------------------------------------------------------------

    fn go(&mut self, dir: PathBuf) {
        self.config.recent.retain(|r| *r != dir);
        self.config.recent.insert(0, dir.clone());
        self.config.recent.truncate(60);
        self.tab().go(dir);
    }

    fn open(&mut self, path: PathBuf, is_dir: bool) {
        if is_dir {
            return self.go(path);
        }
        self.say(format!("Opening {}", listing::display(Path::new(path.file_name().unwrap_or_default()))));
        let tx = self.notes.0.clone();
        std::thread::spawn(move || {
            if let Err(e) = opener::open(&path) {
                let _ = tx.send(format!("{} couldn't be opened: {e}", path.display()));
            }
        });
    }

    fn open_cursor(&mut self) {
        let t = self.tab();
        if let Some(e) = t.cursor.and_then(|c| t.row(c)) {
            let (p, d) = (t.dir.join(&e.rel), e.is_dir);
            self.open(p, d);
        }
    }

    fn new_tab(&mut self, dir: PathBuf, ctx: &egui::Context) {
        let t = Tab::new(self.id(), dir, ctx);
        let p = self.panes.get_mut(&self.focus).unwrap();
        p.active += 1;
        p.tabs.insert(p.active, t);
    }

    fn close_tab(&mut self, pane: u64, i: usize) {
        let only = self.panes.len() == 1;
        let Some(p) = self.panes.get_mut(&pane) else { return };
        if i >= p.tabs.len() || (p.tabs.len() == 1 && only) {
            return;
        }
        p.tabs.remove(i);
        if p.active > i || p.active == p.tabs.len() {
            p.active = p.active.saturating_sub(1);
        }
        if p.tabs.is_empty() {
            self.drop_pane(pane);
        }
    }

    fn drop_pane(&mut self, pane: u64) {
        self.panes.remove(&pane);
        self.tree.remove(pane);
        if self.focus == pane {
            self.focus = self.tree.panes()[0];
        }
    }

    fn split(&mut self, zone: Zone, ctx: &egui::Context) {
        let dir = self.tab().dir.clone();
        let (pane, tab) = (self.id(), self.id());
        self.tree.split(self.focus, pane, zone);
        self.panes.insert(pane, Pane { tabs: vec![Tab::new(tab, dir, ctx)], active: 0 });
        self.focus = pane;
    }

    fn next_pane(&self) -> u64 {
        let all = self.tree.panes();
        all[(all.iter().position(|p| *p == self.focus).unwrap_or(0) + 1) % all.len()]
    }

    fn focus_box(&mut self, ctx: &egui::Context, deep: bool) {
        let hidden = self.config.hidden;
        let t = self.tab();
        if t.deep != deep {
            t.deep = deep;
            t.query_changed(hidden);
        }
        let id = t.id;
        ctx.memory_mut(|m| m.request_focus(query_id(id)));
    }

    fn run(&mut self, a: Action, ctx: &egui::Context) {
        let (hidden, sort) = (self.config.hidden, self.config.sort);
        let dir = self.tab().dir.clone();
        match a {
            Action::Palette | Action::GoTo => {
                let path = a == Action::GoTo;
                let mut query = if path { dir.to_string_lossy().into_owned() } else { String::new() };
                if path && !query.ends_with('/') {
                    query.push('/');
                }
                self.ask(Dialog::Palette { query, pick: 0, path, fresh: true, folder: PathBuf::new(), inside: vec![], loading: None });
            }
            Action::Filter => self.focus_box(ctx, false),
            Action::Search => self.focus_box(ctx, true),
            Action::Back => self.tab().step(true),
            Action::Forward => self.tab().step(false),
            Action::Up => self.tab().up(),
            Action::Home => self.go(home()),
            Action::Refresh => self.tab().reload(hidden),
            Action::NewTab => self.new_tab(dir, ctx),
            Action::CloseTab => {
                let i = self.panes[&self.focus].active;
                self.close_tab(self.focus, i);
            }
            Action::NextTab | Action::PrevTab => {
                let p = self.panes.get_mut(&self.focus).unwrap();
                let n = p.tabs.len();
                p.active = (p.active + if a == Action::NextTab { 1 } else { n - 1 }) % n;
            }
            Action::SplitRight => self.split(Zone::Right, ctx),
            Action::SplitDown => self.split(Zone::Bottom, ctx),
            Action::NextPane => self.focus = self.next_pane(),
            Action::NewFolder => self.ask(Dialog::Name { what: Naming::Folder(dir), text: "New folder".into(), fresh: true }),
            Action::NewFile => self.ask(Dialog::Name { what: Naming::File(dir), text: "New file.txt".into(), fresh: true }),
            Action::Rename => match &self.tab().selection()[..] {
                [one] => {
                    let text = one.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    self.ask(Dialog::Name { what: Naming::Rename(one.clone()), text, fresh: true });
                }
                [] => self.say("Select something to rename first."),
                _ => self.say("Select just one item to rename."),
            },
            Action::Trash => {
                let files = self.tab().selection();
                if !files.is_empty() {
                    self.worker.submit(Job::Trash(files));
                }
            }
            Action::Undo => match self.undo.pop() {
                Some(r) => self.worker.submit(Job::Undo(r)),
                None => self.say("There's nothing to undo."),
            },
            Action::CopyOther | Action::MoveOther => {
                let (other, items) = (self.next_pane(), self.tab().selection());
                if other == self.focus {
                    self.say("Open a second pane first.");
                } else if !items.is_empty() {
                    let dest = self.panes.get_mut(&other).unwrap().tab().dir.clone();
                    self.worker.submit(if a == Action::CopyOther {
                        Job::Copy { items, dest, clash: None }
                    } else {
                        Job::Move { items, dest, clash: None }
                    });
                }
            }
            Action::CopyPath => {
                let mut files = self.tab().selection();
                if files.is_empty() {
                    files.push(dir);
                }
                ctx.copy_text(lines(&files));
                self.say("Copied the path as text.");
            }
            Action::SelectAll => self.tab().select_all(),
            Action::Invert => self.tab().invert(),
            Action::Hidden => {
                self.config.hidden = !hidden;
                for t in self.panes.values_mut().flat_map(|p| &mut p.tabs) {
                    if t.searching() { t.reload(!hidden) } else { t.resort(!hidden, sort) }
                }
            }
            Action::Pin => {
                if self.config.pins.contains(&dir) {
                    self.config.pins.retain(|p| *p != dir);
                } else {
                    self.config.pins.push(dir);
                }
            }
            Action::Terminal => {
                if !terminal(&dir) {
                    self.message = ("No terminal was found. Set the TERMINAL environment variable to the one you use.".into(), true);
                }
            }
            Action::Settings => self.ask(Dialog::Settings { recording: None, note: String::new() }),
        }
    }

    fn copy(&mut self, cut: bool, ctx: &egui::Context) {
        let files = self.tab().selection();
        if files.is_empty() {
            return;
        }
        let text = lines(&files);
        ctx.copy_text(text.clone());
        self.say(format!("{} ready to {}.", count(files.len(), "item"), if cut { "move" } else { "copy" }));
        self.clip = Clipboard { files, cut, text };
    }

    fn paste(&mut self, text: &str) {
        let dest = self.tab().dir.clone();
        if text == self.clip.text && !self.clip.files.is_empty() {
            let items = self.clip.files.clone();
            if self.clip.cut {
                self.clip = Clipboard::default();
                self.worker.submit(Job::Move { items, dest, clash: None });
            } else {
                self.worker.submit(Job::Copy { items, dest, clash: None });
            }
        } else if let Some(items) = paths_in(text) {
            self.worker.submit(Job::Copy { items, dest, clash: None });
        } else {
            self.say("There are no files on the clipboard.");
        }
    }

    // ---- Keyboard -----------------------------------------------------------------------

    fn keyboard(&mut self, ctx: &egui::Context) {
        // An open menu has the keyboard, or Escape would clear the selection instead of closing it.
        if self.dialog.is_some() || egui::Popup::is_any_open(ctx) {
            return;
        }
        let query_box = query_id(self.tab().id);
        let focused = ctx.memory(|m| m.focused());
        let in_box = focused == Some(query_box);
        if focused.is_some() && !in_box {
            // Only the filter box keeps the keyboard. Buttons give it straight back to the list.
            ctx.memory_mut(|m| m.surrender_focus(focused.unwrap()));
        }
        let mut events = ctx.input_mut(|i| std::mem::take(&mut i.events));
        let actions = self.config.keys.take(&mut events, in_box);
        let hidden = self.config.hidden;
        let page = 20;
        // With no text selected in the box, copy and cut mean the files.
        let text_chosen =
            in_box && egui::text_edit::TextEditState::load(ctx, query_box).and_then(|s| s.cursor.char_range()).is_some_and(|r| !r.is_empty());
        let mut type_into_box = false;
        let mut later = vec![];
        events.retain(|e| match e {
            Event::Copy | Event::Cut if !text_chosen => {
                later.push(Todo::Copy(matches!(e, Event::Cut)));
                false
            }
            Event::Paste(t) if !in_box || (*t == self.clip.text && !self.clip.files.is_empty()) => {
                self.paste(t);
                false
            }
            Event::Text(t) if !in_box && !t.trim().is_empty() => {
                type_into_box = true;
                true
            }
            // Holding Enter would open the same file over and over.
            Event::Key { key: Key::Enter, repeat: true, .. } => false,
            Event::Key { key, pressed: true, modifiers: m, .. } if !m.alt => {
                let t = self.tab();
                match key {
                    Key::ArrowDown => t.move_cursor(1, m.shift),
                    Key::ArrowUp => t.move_cursor(-1, m.shift),
                    Key::PageDown => t.move_cursor(page, m.shift),
                    Key::PageUp => t.move_cursor(-page, m.shift),
                    Key::Home if !in_box => t.move_cursor(isize::MIN, m.shift),
                    Key::End if !in_box => t.move_cursor(isize::MAX, m.shift),
                    Key::Enter => {
                        ctx.memory_mut(|m| m.surrender_focus(query_box));
                        self.open_cursor();
                    }
                    Key::Backspace if !in_box => t.up(),
                    Key::Space if !in_box => {
                        if let Some(c) = t.cursor {
                            t.click(c, true, false);
                        }
                    }
                    Key::Escape => {
                        ctx.memory_mut(|m| m.surrender_focus(query_box));
                        if t.query.is_empty() && !t.deep {
                            t.deselect();
                        } else {
                            t.query.clear();
                            t.deep = false;
                            t.query_changed(hidden);
                        }
                    }
                    _ => return true,
                }
                false
            }
            _ => true,
        });
        ctx.input_mut(|i| i.events = events);
        if type_into_box {
            // The box is drawn later this frame and picks up the typed letter itself.
            ctx.memory_mut(|m| m.request_focus(query_box));
        }
        self.todo.extend(later);
        for a in actions {
            self.run(a, ctx);
        }
    }

    fn do_todo(&mut self, ctx: &egui::Context) {
        for t in std::mem::take(&mut self.todo) {
            match t {
                Todo::Run(a) => self.run(a, ctx),
                Todo::Open(p, d) => self.open(p, d),
                Todo::OpenTab(p) => self.new_tab(p, ctx),
                Todo::CloseTab(p, i) => self.close_tab(p, i),
                Todo::Copy(cut) => self.copy(cut, ctx),
                // Comes back as a paste event with whatever is on the clipboard now.
                Todo::Paste => ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste),
            }
        }
    }

    // ---- Sidebar and status bar ---------------------------------------------------------

    fn sidebar(&mut self, ui: &mut egui::Ui) {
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
        let (places, drives) = {
            let w = self.watch.lock().unwrap();
            (w.places.clone(), w.drives.clone())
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
                    self.place_row(ui, &p, p.path == here, pinned);
                }
            }
        });
    }

    fn place_row(&mut self, ui: &mut egui::Ui, p: &Place, here: bool, pinned: bool) {
        let pal = palette(ui);
        let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, here, &p.name));
        if here || r.hovered() {
            ui.painter().rect_filled(rect, 6.0, if here { pal.accent.gamma_multiply(0.22) } else { pal.track });
        }
        folder_icon(ui.painter(), pos2(rect.left() + 16.0, rect.center().y), if here { pal.accent } else { pal.weak }, false);
        text(ui.painter(), pos2(rect.left() + 32.0, rect.center().y), rect.width() - 38.0, &p.name, 14.0, pal.text);
        self.drop_rows.push((rect, p.path.clone()));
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
        });
    }

    fn status(&mut self, ui: &mut egui::Ui) {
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
                let (msg, error) = if busy {
                    let mut s = p.label.lock().unwrap().clone();
                    if total > 0 {
                        s.push_str(&format!("   {} of {}", fmt_size(done.min(total)), fmt_size(total)));
                    }
                    (s, false)
                } else {
                    self.message.clone()
                };
                let red = if ui.visuals().dark_mode { Color32::from_rgb(0xec, 0x64, 0x5e) } else { Color32::from_rgb(0xc0, 0x26, 0x24) };
                ui.add(egui::Label::new(RichText::new(&msg).color(if error { red } else { pal.weak })).truncate());
            });
        });
    }

    // ---- Panes --------------------------------------------------------------------------

    fn pane(&mut self, ui: &mut egui::Ui, id: u64, rect: Rect) {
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

    fn tab_strip(&mut self, ui: &mut egui::Ui, id: u64, pane: &mut Pane) {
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

    fn path_bar(&mut self, ui: &mut egui::Ui, t: &mut Tab) {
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
    fn crumbs(&mut self, ui: &mut egui::Ui, t: &Tab, width: f32) {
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
            self.drop_rows.push((r.rect, path.clone()));
            if r.clicked() {
                // Clicking the folder you're in lets you type a path instead.
                self.todo.push(if here { Todo::Run(Action::GoTo) } else { Todo::Open(path, true) });
            }
        }
    }

    fn files(&mut self, ui: &mut egui::Ui, t: &mut Tab) {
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

    fn rows(&mut self, ui: &mut egui::Ui, t: &mut Tab, list: Rect, size_w: f32, time_w: f32) {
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

    fn file_row(&mut self, ui: &mut egui::Ui, t: &mut Tab, i: usize, size_w: f32, time_w: f32, pal: &Palette) {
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
        if e.is_dir {
            self.drop_rows.push((rect, path.clone()));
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

    fn menu(&mut self, ui: &mut egui::Ui, actions: &[Action]) {
        for &a in actions {
            if ui.add(egui::Button::new(a.label()).shortcut_text(self.config.keys.text(a))).clicked() {
                self.todo.push(Todo::Run(a));
            }
        }
    }

    fn folder_menu(&mut self, ui: &mut egui::Ui) {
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

    // ---- Drag and drop ------------------------------------------------------------------

    fn drops(&mut self, ui: &egui::Ui, rects: &[(u64, Rect)]) {
        let ctx = ui.ctx();
        let pal = palette(ui);
        let at = ctx.input(|i| i.pointer.latest_pos());
        // Files dragged in from another program.
        let outside: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !outside.is_empty() {
            let pane = at.and_then(|p| rects.iter().find(|(_, r)| r.contains(p))).map_or(self.focus, |(id, _)| *id);
            let dest = self.panes.get_mut(&pane).unwrap().tab().dir.clone();
            self.ask(Dialog::Drop { files: outside, dest, at: at.unwrap_or(ui.max_rect().center()) });
        }
        let (Some(drag), Some(at)) = (DragAndDrop::payload::<Drag>(ctx), at) else { return };
        let released = ctx.input(|i| i.pointer.any_released());
        let pane = rects.iter().find(|(_, r)| r.contains(at)).copied();
        let paint = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("drag")));
        let mark = |r: Rect| {
            paint.rect(r, 6.0, pal.accent.gamma_multiply(0.15), Stroke::new(2.0, pal.accent), egui::StrokeKind::Inside);
        };
        let label = |s: &str| {
            let g = paint.layout_no_wrap(s.into(), FontId::proportional(13.0), pal.text);
            let r = Rect::from_min_size(at + vec2(14.0, 10.0), g.size() + vec2(14.0, 8.0));
            paint.rect(r, 6.0, pal.card, Stroke::new(1.0, pal.card_stroke), egui::StrokeKind::Inside);
            paint.galley(r.min + vec2(7.0, 4.0), g, pal.text);
        };
        match &*drag {
            Drag::Files(files) => {
                label(&count(files.len(), "item"));
                let row = self.drop_rows.iter().find(|(r, p)| r.contains(at) && !files.contains(p)).cloned();
                let (rect, dest) = match (row, pane) {
                    (Some(hit), _) => hit,
                    (None, Some((id, r))) => (r, self.panes.get_mut(&id).unwrap().tab().dir.clone()),
                    _ => return,
                };
                // Letting go where the files already are does nothing.
                if files.iter().all(|f| f.parent() == Some(&dest)) {
                    return;
                }
                mark(rect);
                if released {
                    DragAndDrop::clear_payload(ctx);
                    self.ask(Dialog::Drop { files: files.clone(), dest, at });
                }
            }
            Drag::Tab { pane: from, tab } => {
                let Some((to, r)) = pane else { return };
                let zone = Zone::at(r, at);
                let alone = self.panes.get(from).is_none_or(|p| p.tabs.len() == 1);
                if to == *from && (zone == Zone::Middle || alone) {
                    return;
                }
                mark(zone.part(r));
                if released {
                    DragAndDrop::clear_payload(ctx);
                    self.move_tab(*from, *tab, to, zone);
                }
            }
        }
    }

    fn move_tab(&mut self, from: u64, tab: u64, to: u64, zone: Zone) {
        let Some(p) = self.panes.get_mut(&from) else { return };
        let Some(i) = p.tabs.iter().position(|t| t.id == tab) else { return };
        let t = p.tabs.remove(i);
        if p.active > i || p.active == p.tabs.len() {
            p.active = p.active.saturating_sub(1);
        }
        let empty = p.tabs.is_empty();
        if zone == Zone::Middle {
            let p = self.panes.get_mut(&to).unwrap();
            p.tabs.push(t);
            p.active = p.tabs.len() - 1;
            self.focus = to;
        } else {
            let new = self.id();
            self.tree.split(to, new, zone);
            self.panes.insert(new, Pane { tabs: vec![t], active: 0 });
            self.focus = new;
        }
        if empty {
            self.drop_pane(from);
        }
    }

    // ---- Dialogs ------------------------------------------------------------------------

    fn dialogs(&mut self, ctx: &egui::Context) {
        let Some(mut d) = self.dialog.take() else { return };
        let keep = match &mut d {
            Dialog::Name { what, text, fresh } => self.name_dialog(ctx, what, text, fresh),
            Dialog::Clash(job, names) => self.clash_dialog(ctx, job, names),
            Dialog::Drop { files, dest, at } => self.drop_dialog(ctx, files, dest, *at),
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

    fn name_dialog(&mut self, ctx: &egui::Context, what: &Naming, text: &mut String, fresh: &mut bool) -> bool {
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

    fn clash_dialog(&mut self, ctx: &egui::Context, job: &Job, names: &[String]) -> bool {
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

    fn drop_dialog(&mut self, ctx: &egui::Context, files: &[PathBuf], dest: &Path, at: Pos2) -> bool {
        let mut pick = 0;
        let area = egui::Area::new(egui::Id::unique("drop")).order(egui::Order::Foreground).fixed_pos(at).constrain(true).show(ctx, |ui| {
            egui::Frame::menu(ui.style()).show(ui, |ui| {
                ui.set_width(230.0);
                ui.weak(format!("{} to {}", count(files.len(), "item"), listing::display(Path::new(dest.file_name().unwrap_or(dest.as_os_str())))));
                ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                    for (i, l) in ["Copy here", "Move here", "Cancel"].into_iter().enumerate() {
                        if ui.add(egui::Button::new(l).frame(false)).clicked() {
                            pick = i + 1;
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
            _ => {}
        }
        pick == 0 && !outside && !ctx.input(|i| i.key_pressed(Key::Escape))
    }

    fn palette_dialog(&mut self, ctx: &egui::Context, d: &mut Dialog) -> bool {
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
                *loading = Some(listing::load(parent, move || c.request_repaint()));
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

    fn settings_dialog(&mut self, ctx: &egui::Context, recording: &mut Option<Action>, note: &mut String) -> bool {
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

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        theme::refresh(&ctx, &mut self.last_accent);
        self.poll(&ctx);
        if ctx.input(|i| i.viewport().close_requested()) && self.worker.busy() && !self.quitting {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            if !matches!(self.dialog, Some(Dialog::Busy)) {
                // Ahead of any open dialog, or closing would seem to do nothing.
                self.waiting.extend(self.dialog.replace(Dialog::Busy));
            }
        }
        if self.quitting && !self.worker.busy() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        self.keyboard(&ctx);
        self.drop_rows.clear();
        let sort = self.config.sort;
        let pal = palette(ui);
        let bare = egui::Frame::new().fill(pal.bg);
        egui::Panel::bottom("status").frame(bare.inner_margin(egui::Margin::symmetric(12, 6))).exact_size(38.0).show(ui, |ui| self.status(ui));
        egui::Panel::left("places")
            .frame(bare.inner_margin(egui::Margin { left: 12, right: 8, top: 12, bottom: 0 }))
            .default_size(190.0)
            .size_range(130.0..=340.0)
            .show(ui, |ui| self.sidebar(ui));
        egui::CentralPanel::default().frame(bare.inner_margin(egui::Margin { left: 6, right: 10, top: 10, bottom: 0 })).show(ui, |ui| {
            let mut rects = vec![];
            self.tree.place(ui, ui.max_rect(), egui::Id::unique("splits"), &mut rects);
            for &(id, rect) in &rects {
                self.pane(ui, id, rect);
            }
            self.drops(ui, &rects);
        });
        if self.config.sort != sort {
            for t in self.panes.values_mut().flat_map(|p| &mut p.tabs) {
                t.resort(self.config.hidden, self.config.sort);
            }
        }
        self.dialogs(&ctx);
        self.do_todo(&ctx);
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.save();
    }
}

// ---- Helpers ----------------------------------------------------------------------------

fn home() -> PathBuf {
    dirs::home_dir().unwrap_or_else(|| "/".into())
}

fn query_id(tab: u64) -> egui::Id {
    egui::Id::unique(("query", tab))
}

fn set_theme(ctx: &egui::Context, name: &str) {
    ctx.set_theme(match name {
        "light" => egui::ThemePreference::Light,
        "dark" => egui::ThemePreference::Dark,
        _ => egui::ThemePreference::System,
    });
}

/// A centred dialog. `None` means it was dismissed with Escape or a click outside.
fn modal<R>(ctx: &egui::Context, id: &str, width: f32, add: impl FnOnce(&mut egui::Ui) -> R) -> Option<R> {
    let m = egui::Modal::new(egui::Id::unique(("modal", id))).show(ctx, |ui| {
        ui.set_width(width.min(ctx.content_rect().width() - 60.0));
        ui.spacing_mut().item_spacing.y = 8.0;
        add(ui)
    });
    (!m.should_close()).then_some(m.inner)
}

fn clipped(s: &str, size: f32, color: Color32, width: f32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple_singleline(s.into(), FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(1.0));
    job
}

/// Draws one line, cut off with "…" at `width`. Returns the width used.
fn text(p: &egui::Painter, left_middle: Pos2, width: f32, s: &str, size: f32, color: Color32) -> f32 {
    let g = p.layout_job(clipped(s, size, color, width));
    let used = g.size().x;
    p.galley(left_middle - vec2(0.0, g.size().y / 2.0), g, color);
    used
}

/// An arrow pointing along `way`. The built-in fonts don't have matching ones.
fn arrow(p: &egui::Painter, c: Pos2, way: egui::Vec2, color: Color32) {
    let (s, side) = (Stroke::new(1.5, color), way.rot90());
    let tip = c + way * 5.0;
    p.line_segment([c - way * 5.0, tip], s);
    p.line_segment([tip, tip - way * 4.0 + side * 4.0], s);
    p.line_segment([tip, tip - way * 4.0 - side * 4.0], s);
}

fn folder_icon(p: &egui::Painter, c: Pos2, color: Color32, link: bool) {
    let r = Rect::from_center_size(c + vec2(0.0, 1.0), vec2(15.0, 10.5));
    p.rect_filled(Rect::from_min_size(r.min - vec2(0.0, 2.5), vec2(7.0, 5.0)), 1.5, color);
    p.rect_filled(r, 2.0, color);
    if link {
        link_mark(p, r, color);
    }
}

fn file_icon(p: &egui::Painter, c: Pos2, color: Color32, link: bool) {
    let r = Rect::from_center_size(c, vec2(11.0, 14.0));
    let s = Stroke::new(1.2, color);
    let fold = 4.0;
    let points = vec![r.left_top(), r.right_top() - vec2(fold, 0.0), r.right_top() + vec2(0.0, fold), r.right_bottom(), r.left_bottom()];
    p.add(egui::Shape::closed_line(points, s));
    if link {
        link_mark(p, r, color);
    }
}

fn link_mark(p: &egui::Painter, r: Rect, color: Color32) {
    p.circle(r.left_bottom() + vec2(1.0, -1.0), 3.2, color, Stroke::new(1.5, p.ctx().global_style().visuals.panel_fill));
}

fn thousands(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn count(n: usize, what: &str) -> String {
    let end = match n {
        1 => "",
        _ if what.ends_with("ch") => "es",
        _ => "s",
    };
    format!("{} {what}{end}", thousands(n))
}

fn lines(files: &[PathBuf]) -> String {
    files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>().join("\n")
}

/// Files copied in another program arrive as `file://` addresses or plain paths, one per line.
fn paths_in(text: &str) -> Option<Vec<PathBuf>> {
    let v: Option<Vec<PathBuf>> = text
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.is_empty())
        .map(|l| match l.strip_prefix("file://") {
            Some(rest) => rest.find('/').map(|i| decode(&rest[i..])),
            None => l.starts_with('/').then(|| l.into()),
        })
        .collect();
    v.filter(|v| !v.is_empty())
}

fn decode(s: &str) -> PathBuf {
    use std::os::unix::ffi::OsStringExt;
    let b = s.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(std::str::from_utf8(h).ok()?, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    OsString::from_vec(out).into()
}

fn terminal(dir: &Path) -> bool {
    let own = std::env::var("TERMINAL").ok();
    let known = ["konsole", "gnome-terminal", "ptyxis", "kgx", "ghostty", "kitty", "alacritty", "foot", "wezterm", "xfce4-terminal", "xterm"];
    own.as_deref().into_iter().chain(known).any(|t| match std::process::Command::new(t).current_dir(dir).spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || child.wait());
            true
        }
        Err(_) => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_files_copied_elsewhere() {
        assert_eq!(paths_in("file:///a%20b/%C3%BC\r\nfile://host/c\n"), Some(vec!["/a b/ü".into(), "/c".into()]));
        assert_eq!(paths_in("/x/y"), Some(vec!["/x/y".into()]));
        assert_eq!(paths_in("just text"), None);
        assert_eq!(paths_in("/x\nnot a path"), None);
        assert_eq!(paths_in(""), None);
    }

    #[test]
    fn counts_read_well() {
        assert_eq!([count(1, "item"), count(1234, "item"), count(2, "match")], ["1 item", "1,234 items", "2 matches"]);
    }
}
