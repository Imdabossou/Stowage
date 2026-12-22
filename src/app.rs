//! The window: places on the left, panes with tabs, the command box and the dialogs.

mod bulk;
mod dialogs;
mod drops;
mod files;
mod frame;
mod glyphs;
mod helpers;
mod inside;
mod inspector;
mod overview;
mod settings;
mod sidebar;
mod tabs;

use self::bulk::Bulk;
use self::frame::STRIP;
use self::glyphs::*;
use self::helpers::*;
use self::inside::Inside;
use self::settings::Page;
use self::sidebar::side_id;
use crate::archive;
use crate::clipboard;
use crate::config::{self, Config, Group, Mode, Rule, SavedPanes};
use crate::desktop::{self, Programs};
use crate::dnd::{self, Dnd};
use crate::drives;
use crate::grid::Way;
use crate::icons::Icons;
use crate::keys::{self, Action, Shortcut};
use crate::layout::{Node, Zone};
use crate::listing::{self, Column, Entry, Place, Watch, fmt_size, fmt_time};
use crate::ops::{Clash, Job, Outcome, Record, Worker, in_trash};
use crate::plasma;
use crate::preview::Preview;
use crate::search::score;
use crate::tab::Tab;
use crate::theme::{self, Palette, palette};
use crate::thumbs::{self, Thumb, Thumbs};
use eframe::egui::{
    self, Align, Align2, Color32, DragAndDrop, Event, FontId, Key, Layout, Pos2, Rect, RichText, Sense, Stroke, UiBuilder, pos2, vec2,
};
use std::collections::{BTreeMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

/// Room right of the last column, so the scroll bar doesn't cover it.
const EDGE: f32 = 12.0;
/// The columns there can be beside the name.
const BESIDE: [(Column, &str); 5] =
    [(Column::Type, "Type"), (Column::Modified, "Changed"), (Column::Folders, "Folders"), (Column::Files, "Files"), (Column::Size, "Size")];

pub fn run(folders: Vec<PathBuf>, select: bool, theme: Option<String>, size: [f32; 2]) -> eframe::Result {
    let mut viewport =
        egui::ViewportBuilder::default().with_title("Stowage").with_app_id("stowage").with_inner_size(size).with_min_inner_size([640.0, 400.0]);
    // Known before the window opens, so the desktop's title bar doesn't flash up. Only read once:
    // a damaged file is moved out of the way, so a second look would find nothing wrong.
    let read = config::load();
    viewport = viewport.with_decorations(read.config.style.title_bar);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/stowage.png")) {
        viewport = viewport.with_icon(Arc::new(icon));
    }
    let options = eframe::NativeOptions { viewport, renderer: eframe::Renderer::Glow, ..Default::default() };
    eframe::run_native("Stowage", options, Box::new(move |cc| Ok(Box::new(App::new(cc, read, folders, select, theme)))))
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
    Tab {
        pane: u64,
        tab: u64,
    },
    /// Items in an archive.
    Packed {
        archive: PathBuf,
        picks: Vec<PathBuf>,
    },
}

enum Naming {
    Rename(PathBuf),
    Folder(PathBuf),
    File(PathBuf),
    /// The panes and tabs as they are now.
    Layout,
}

/// What the command box looks through.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Find {
    All,
    Path,
    Tabs,
    Layouts,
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
        /// `dest` is a program to start with the files.
        run: bool,
    },
    OpenWith {
        files: Vec<PathBuf>,
        kind: String,
        query: String,
        pick: usize,
        always: bool,
        fresh: bool,
    },
    Palette {
        query: String,
        pick: usize,
        find: Find,
        fresh: bool,
        /// What programs can do with the selected files.
        files: Vec<PathBuf>,
        programs: Vec<(String, desktop::Program)>,
        folder: PathBuf,
        inside: Vec<PathBuf>,
        loading: Option<mpsc::Receiver<listing::Loaded>>,
    },
    Bulk(Box<Bulk>),
    EmptyTrash,
    Settings {
        page: Page,
        /// The command a shortcut is being set for, what's been pressed, and when the last press was.
        recording: Option<(Action, keys::Presses, Instant)>,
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
    /// Open the folder this is in, and select it there.
    Show(PathBuf),
    StepBack(usize),
    OpenDrive(usize),
    Sort(Column),
    Column(Column, bool),
    Widen(Column, f32),
    CloseTab(u64, usize),
    Layout(String),
    Copy(bool),
    Paste,
    Launch(desktop::Program, Vec<PathBuf>),
    Mount(String),
    Unmount(String, PathBuf),
}

/// What background threads send back.
enum Msg {
    Problem(String),
    Note(String),
    Pasted(PathBuf, Option<(Vec<PathBuf>, bool)>),
    Programs(Box<Programs>),
    /// Folders open with Stowage now, instead of with this.
    Default(Option<String>),
    Go(PathBuf),
    /// Leave this folder, because its drive is going away.
    Leave(PathBuf),
}

/// Somewhere files can be dropped.
#[derive(Clone)]
struct Target {
    rect: Rect,
    path: PathBuf,
    /// A program, to start with the files, not a folder.
    run: bool,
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
    /// News that hasn't been shown yet, and whether it's a problem.
    message: (String, bool),
    notice: Option<(String, bool, Instant)>,
    inbox: (mpsc::Sender<Msg>, mpsc::Receiver<Msg>),
    programs: Programs,
    programs_read: Option<Instant>,
    dnd: Option<Dnd>,
    thumbs: Thumbs,
    icons: Icons,
    places: Vec<Place>,
    side_query: String,
    /// Where the window's own buttons are, and whether it has the desktop's title bar instead.
    controls: Rect,
    bar: bool,
    /// The colours chosen on the command line, and the version of Plasma's that's in use.
    theme_flag: Option<String>,
    plasma: u32,
    preview: Option<Preview>,
    /// What to preview next, and since when it's been selected.
    preview_next: Option<(PathBuf, i64, Instant)>,
    /// A rectangle being drawn to select with: its tab, its first corner, and what was selected before.
    band: Option<(u64, Pos2, HashSet<PathBuf>)>,
    /// Files from another program are being held here.
    over: Option<Pos2>,
    /// Files from another program that were let go here.
    arrived: Vec<(Vec<PathBuf>, Pos2)>,
    /// A drag was handed to the system, so the mouse release will never arrive here.
    handed_over: bool,
    ctx: egui::Context,
    todo: Vec<Todo>,
    drop_rows: Vec<Target>,
    styled: theme::Styled,
    /// The first presses of a longer shortcut.
    begun: keys::Presses,
    /// The last Ctrl+V was already dealt with.
    pasted: bool,
    /// The archive being looked into.
    inside: Option<Inside>,
    may_save: bool,
    /// The saved layout, kept as it is because this window was opened for particular folders.
    session: Option<(Option<Node>, SavedPanes)>,
    fonts: Option<mpsc::Receiver<egui::FontDefinitions>>,
    fonts_asked: bool,
    quitting: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>, read: config::Read, folders: Vec<PathBuf>, select: bool, theme_flag: Option<String>) -> App {
        let ctx = &cc.egui_ctx;
        crate::system_accent::start(ctx);
        plasma::start(ctx);
        // Ctrl and plus change the size of the icons instead.
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let config::Read { mut config, problem, may_save } = read;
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
            inbox: mpsc::channel(),
            programs: Programs::default(),
            programs_read: None,
            dnd: Dnd::new(cc, wake(ctx)),
            over: None,
            thumbs: Thumbs::start(ctx),
            icons: Icons::start(ctx),
            places: vec![],
            side_query: String::new(),
            controls: Rect::NOTHING,
            bar: config.style.title_bar,
            theme_flag: None,
            plasma: u32::MAX,
            notice: None,
            preview: None,
            preview_next: None,
            band: None,
            arrived: vec![],
            handed_over: false,
            ctx: ctx.clone(),
            todo: vec![],
            drop_rows: vec![],
            styled: None,
            begun: vec![],
            pasted: false,
            inside: None,
            fonts: None,
            fonts_asked: false,
            quitting: false,
            config: Config::default(),
        };
        if !folders.is_empty() && config.layout.is_some() {
            app.session = Some((config.layout.clone(), config.panes.clone()));
        }
        // Reopen the last session, but only if the layout and the tabs agree with each other.
        let session = config.layout.take().filter(|n| folders.is_empty() && tabs::agree(n, &config.panes));
        if let Some(tree) = session {
            app.restore(tree, std::mem::take(&mut config.panes));
        } else {
            let mut tabs: Vec<Tab> = vec![];
            // On its own, and not for long: a share that doesn't answer mustn't keep the window from opening.
            let (tx, rx) = mpsc::channel();
            let ask = folders.clone();
            std::thread::spawn(move || ask.into_iter().filter(|d| d.is_file()).try_for_each(|d| tx.send(d)));
            let until = Instant::now() + Duration::from_millis(400);
            let files: Vec<PathBuf> = std::iter::from_fn(|| rx.recv_timeout(until.saturating_duration_since(Instant::now())).ok()).collect();
            for d in if folders.is_empty() { vec![home] } else { folders } {
                let Some((dir, name)) = d.parent().zip(d.file_name()).filter(|_| select || files.contains(&d)) else {
                    tabs.push(Tab::new(app.id(), d, ctx));
                    continue;
                };
                // Several files in one folder share a tab.
                let i = tabs.iter().position(|t| t.dir == dir).unwrap_or_else(|| {
                    tabs.push(Tab::new(app.id(), dir.into(), ctx));
                    tabs.len() - 1
                });
                tabs[i].want.push(name.into());
            }
            app.panes.insert(0, Pane { tabs, active: 0 });
        }
        app.theme_flag = theme_flag;
        for t in app.panes.values_mut().flat_map(|p| &mut p.tabs) {
            t.locked = app.session.is_none() && config.locked.contains(&t.dir);
        }
        app.config = config;
        app.read_programs();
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
        let hidden = self.config.hidden;
        while let Ok(out) = self.worker.done.try_recv() {
            self.finished(out);
        }
        while let Ok(m) = self.inbox.1.try_recv() {
            self.receive(m);
        }
        while let Some(e) = self.dnd.as_ref().and_then(|d| d.events.try_recv().ok()) {
            self.dragged(e, ctx);
        }
        let mut dirs = vec![];
        {
            let w = self.watch.lock().unwrap();
            self.places.clone_from(&w.places);
            for p in self.panes.values_mut() {
                for t in &mut p.tabs {
                    t.set_look(self.config.look_of(&t.dir), hidden);
                    t.poll(hidden);
                }
                let t = p.tab();
                t.measure = self.config.folder_sizes;
                t.measure(hidden);
                t.count(hidden);
                let shown: Vec<PathBuf> = std::iter::once(t.dir.clone()).chain(t.open.iter().map(|o| t.dir.join(o))).collect();
                let news = |d: &PathBuf| w.stamps.get(d).is_some_and(|s| t.stamps.get(d) != Some(s) && t.answered.get(d) != Some(s));
                let changed = !t.busy() && !t.searching() && shown.iter().any(news);
                dirs.extend(shown.iter().cloned());
                if changed {
                    t.answered = shown.into_iter().filter_map(|d| w.stamps.get(&d).map(|s| (d, *s))).collect();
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
        self.icons.poll();
        if self.plasma != plasma::version() {
            self.plasma = plasma::version();
            set_theme(ctx, self.theme_flag.as_deref().unwrap_or(&self.config.theme));
            self.fonts_asked |= self.foreign();
            self.load_fonts(ctx);
        }
        self.find_fonts(ctx);
    }

    /// Runs something that may take a while, and passes on what it says.
    fn background(&self, work: impl FnOnce() -> Option<Msg> + Send + 'static) {
        let (tx, ctx) = (self.inbox.0.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            if let Some(m) = work() {
                let _ = tx.send(m);
                ctx.request_repaint();
            }
        });
    }

    fn receive(&mut self, m: Msg) {
        match m {
            Msg::Problem(text) => self.message = (text, true),
            Msg::Note(text) => self.say(text),
            Msg::Programs(p) => self.programs = *p,
            Msg::Default(before) => {
                self.config.before = before.or(self.config.before.take());
                self.say("Folders now open with Stowage.");
            }
            Msg::Go(dir) => self.go(dir),
            Msg::Leave(dir) => {
                self.preview = None;
                for t in self.panes.values_mut().flat_map(|p| &mut p.tabs).filter(|t| t.dir.starts_with(&dir)) {
                    t.go(home());
                }
            }
            Msg::Pasted(_, None) => self.say("There are no files on the clipboard."),
            Msg::Pasted(dest, Some((items, cut))) => {
                if cut {
                    // Moving the same files twice makes no sense, so cut files can be pasted once.
                    self.clip = Clipboard::default();
                    std::thread::spawn(clipboard::clear);
                    self.worker.submit(Job::Move { items, dest, clash: None });
                } else {
                    self.worker.submit(Job::Copy { items, dest, clash: None });
                }
            }
        }
    }

    /// Programs get installed and removed, so read the list again now and then.
    fn read_programs(&mut self) {
        if self.programs_read.is_none_or(|t| t.elapsed() > Duration::from_secs(30)) {
            self.programs_read = Some(Instant::now());
            self.background(|| Some(Msg::Programs(Box::new(Programs::load()))));
        }
    }

    /// The settings and open tabs as they'd be saved now.
    fn snapshot(&mut self) -> Option<String> {
        if self.session.is_none() {
            self.config.locked = self.panes.values().flat_map(|p| &p.tabs).filter(|t| t.locked).map(|t| t.dir.clone()).collect();
            self.config.locked.retain(|p| p.to_str().is_some());
        }
        (self.config.layout, self.config.panes) = self.session.clone().unwrap_or_else(|| {
            let (tree, panes) = self.arrangement();
            (Some(tree), panes)
        });
        // A folder name that isn't valid Unicode can't be written, so save everything else.
        serde_json::to_string_pretty(&self.config).ok().or_else(|| {
            self.config.panes.clear();
            self.config.layout = None;
            self.config.recent.retain(|p| p.to_str().is_some());
            self.config.pins.retain(|p| p.to_str().is_some());
            self.config.closed.retain(|p| p.to_str().is_some());
            self.config.lately.retain(|p| p.0.to_str().is_some());
            self.config.layouts.retain(|_, (_, panes)| panes.values().all(|(d, _)| d.iter().all(|p| p.to_str().is_some())));
            self.config.rules.retain(|p, _| p.to_str().is_some());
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
            t.want = out.created.iter().filter_map(|c| c.strip_prefix(&real).ok().map(PathBuf::from)).collect();
            t.sizes.clear();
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
        if !self.fonts_asked && self.foreign() {
            self.fonts_asked = true;
            self.load_fonts(ctx);
        }
    }

    fn foreign(&self) -> bool {
        self.panes.values().any(|p| p.tabs[p.active].foreign)
    }

    /// Puts together the desktop's font, our own, and the ones for other scripts if they're needed.
    fn load_fonts(&mut self, ctx: &egui::Context) {
        let (name, more) = (plasma::get().map(|s| s.font.clone()), self.fonts_asked);
        if name.is_none() && !more {
            return;
        }
        let (tx, rx) = mpsc::channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let mut fonts = egui::FontDefinitions::default();
            let own = name.and_then(|n| plasma::font_file(&n)).and_then(|(f, i)| Some((std::fs::read(f).ok()?, i)));
            if let Some((data, index)) = own {
                let mut data = egui::FontData::from_owned(data);
                data.index = index;
                fonts.font_data.insert("desktop".into(), Arc::new(data));
                fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "desktop".into());
            }
            for lang in ["ja", "ko", "zh-cn", "ar", "he", "hi", "th"].into_iter().filter(|_| more) {
                let ask = std::process::Command::new("fc-match").args(["-f", "%{file}|%{index}|%{lang}", &format!(":lang={lang}")]).output();
                let Ok(o) = ask else { break };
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

    // ---- Commands -----------------------------------------------------------------------

    /// Remembers what was opened. What's in the list already stays where it is, so it doesn't jump around.
    fn lately(&mut self, path: &Path, dir: bool) {
        // Nor does anything move when you click a place, because those are never added.
        let place = self.config.pins.iter().chain(self.places.iter().map(|p| &p.path)).any(|p| p == path) || path == Path::new("/");
        if !place && !self.config.forget && !self.config.lately.iter().any(|l| l.0 == path) {
            self.config.lately.insert(0, (path.into(), dir));
            self.config.lately.truncate(8);
        }
    }

    fn go(&mut self, dir: PathBuf) {
        self.lately(&dir, true);
        if !self.config.forget {
            self.config.recent.retain(|r| *r != dir);
            self.config.recent.insert(0, dir.clone());
            self.config.recent.truncate(60);
        }
        if self.tab().locked && self.tab().dir != dir {
            let ctx = self.ctx.clone();
            return self.new_tab(dir, &ctx);
        }
        self.tab().go(dir);
    }

    fn open(&mut self, path: PathBuf, is_dir: bool) {
        if is_dir {
            return self.go(path);
        }
        self.lately(&path, false);
        self.say(format!("Opening {}", listing::display(Path::new(path.file_name().unwrap_or_default()))));
        self.background(move || opener::open(&path).err().map(|e| Msg::Problem(format!("{} couldn't be opened: {e}", path.display()))));
    }

    fn open_cursor(&mut self) {
        let t = self.tab();
        if let Some(e) = t.cursor.and_then(|c| t.row(c)) {
            let (p, d) = (t.dir.join(&e.rel), e.is_dir);
            self.open(p, d);
        }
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
        let hidden = self.config.hidden;
        let dir = self.tab().dir.clone();
        match a {
            Action::Palette | Action::GoTo => {
                let path = a == Action::GoTo;
                let dir = if dir.is_relative() { home() } else { dir };
                let mut query = if path { dir.to_string_lossy().into_owned() } else { String::new() };
                if path && !query.ends_with('/') {
                    query.push('/');
                }
                self.palette(query, if path { Find::Path } else { Find::All });
            }
            Action::FindTab => self.palette(String::new(), Find::Tabs),
            Action::Layouts if self.config.layouts.is_empty() => self.say("There are no saved layouts yet. Save this one first."),
            Action::Layouts => self.palette(String::new(), Find::Layouts),
            Action::SaveLayout => self.ask(Dialog::Name { what: Naming::Layout, text: "Layout".into(), fresh: true }),
            Action::ReopenTab => match self.config.closed.pop() {
                Some(d) => self.new_tab(d, ctx),
                None => self.say("No tab has been closed."),
            },
            Action::LookInside => match &self.tab().selection()[..] {
                [one] if archive::stem(&one.to_string_lossy()).is_some() => self.inside = Some(Inside::open(one.clone(), ctx)),
                _ => self.say("Select one archive to look inside it."),
            },
            Action::Extract => {
                let files = self.tab().selection();
                let archives: Vec<_> = files.into_iter().filter(|f| archive::stem(&f.to_string_lossy()).is_some()).collect();
                if archives.is_empty() {
                    self.say("Select an archive to unpack.");
                }
                for archive in archives {
                    let dest = archive.parent().unwrap_or(&dir).to_path_buf();
                    self.worker.submit(Job::Extract { archive, picks: vec![], dest });
                }
            }
            Action::Compress => {
                let items = self.tab().selection();
                let mut name = match &items[..] {
                    [] => return self.say("Select something to compress first."),
                    [one] => one.file_name().unwrap_or_default().to_owned(),
                    _ => dir.file_name().unwrap_or("Files".as_ref()).to_owned(),
                };
                name.push(".zip");
                self.worker.submit(Job::Compress { items, dest: dir, name });
            }
            Action::Filter | Action::Search if dir.is_relative() => self.say("Open a drive or folder first."),
            Action::Filter => self.focus_box(ctx, false),
            Action::Search => self.focus_box(ctx, true),
            Action::Back | Action::Forward if self.tab().locked => self.say("This tab is locked. Unlock it to leave this folder."),
            Action::Back => self.tab().step(true),
            Action::Forward => self.tab().step(false),
            Action::Up if self.tab().locked => {
                if !self.tab().drives() {
                    self.go(dir.parent().unwrap_or(Path::new(listing::DRIVES)).into());
                }
            }
            Action::Up => self.tab().up(),
            Action::Computer => self.go(listing::DRIVES.into()),
            Action::Places => self.config.no_places = !self.config.no_places,
            Action::LockTab => {
                let t = self.tab();
                t.locked = !t.locked;
            }
            Action::NewFolder | Action::NewFile | Action::Terminal | Action::Pin | Action::CopyPath | Action::CopyQuoted if dir.is_relative() => {
                self.say("Open a drive or folder first.");
            }
            Action::PutBack => {
                let files = self.tab().selection();
                let top = crate::ops::trash_dir();
                if files.is_empty() || files.iter().any(|f| f.parent() != top.as_deref()) {
                    return self.say("Open the Trash and select what to put back.");
                }
                self.worker.submit(Job::PutBack(files));
            }
            Action::EmptyTrash => self.ask(Dialog::EmptyTrash),
            Action::Rename if in_trash(&dir) => self.say("Put it back from the Trash before renaming it."),
            Action::Trash if in_trash(&dir) => self.say("This is already in the Trash. Emptying the Trash deletes it for good."),
            Action::Home => self.go(home()),
            Action::Refresh => {
                self.tab().sizes.clear();
                self.tab().reload(hidden);
            }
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
                _ => {
                    let b = Bulk::new(self.tab());
                    self.ask(Dialog::Bulk(Box::new(b)));
                }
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
            Action::CopyQuoted => {
                let mut files = self.tab().selection();
                if files.is_empty() {
                    files.push(dir);
                }
                ctx.copy_text(files.iter().map(|f| quoted(f)).collect::<Vec<_>>().join(" "));
                self.say("Copied the path, ready for a terminal.");
            }
            Action::OpenWith => {
                let (files, kinds) = self.chosen();
                if let Some(kind) = kinds.into_iter().next() {
                    self.read_programs();
                    self.ask(Dialog::OpenWith { files, kind, query: String::new(), pick: 0, always: false, fresh: true });
                }
            }
            Action::SelectAll => self.tab().select_all(),
            Action::Invert => self.tab().invert(),
            Action::Hidden => {
                self.config.hidden = !hidden;
                for t in self.panes.values_mut().flat_map(|p| &mut p.tabs) {
                    if t.searching() {
                        t.reload(!hidden)
                    } else {
                        t.resort(!hidden)
                    }
                    t.recount();
                }
            }
            Action::ViewList => self.config.change_look(&dir, |l| l.mode = Mode::List),
            Action::ViewTree => self.config.change_look(&dir, |l| l.mode = Mode::Tree),
            Action::ViewColumns => self.config.change_look(&dir, |l| l.mode = Mode::Columns),
            Action::ViewGrid => self.config.change_look(&dir, |l| l.mode = Mode::Grid),
            Action::ZoomIn | Action::ZoomOut => self.zoom(&dir, if a == Action::ZoomIn { 1.25 } else { 0.8 }),
            Action::Preview => self.config.preview = !self.config.preview,
            Action::Pin => {
                if self.config.pins.contains(&dir) {
                    self.config.pins.retain(|p| *p != dir);
                } else {
                    self.config.pins.push(dir);
                }
            }
            Action::Terminal => {
                let started = desktop::terminal().is_some_and(|t| desktop::start(&[t.into()], Some(&dir), &[]).is_ok());
                if !started {
                    self.message = ("No terminal was found. Set the TERMINAL environment variable to the one you use.".into(), true);
                }
            }
            Action::Settings => self.ask(Dialog::Settings { page: Page::General, recording: None, note: String::new() }),
        }
    }

    fn palette(&mut self, query: String, find: Find) {
        let (files, kinds) = self.chosen();
        let mut programs = vec![];
        if let Some(first) = kinds.first().filter(|_| find == Find::All) {
            self.read_programs();
            let usual = self.programs.for_type(first).into_iter().filter(|p| p.id != "stowage.desktop").take(10);
            programs.extend(usual.map(|p| (format!("Open with {}", p.name), p.clone())));
            programs.extend(self.programs.actions(&kinds).into_iter().map(|p| (p.name.clone(), p.clone())));
        }
        self.ask(Dialog::Palette { query, pick: 0, find, fresh: true, files, programs, folder: PathBuf::new(), inside: vec![], loading: None });
    }

    /// Changes the size of the icons, switching to icons first if needed.
    fn zoom(&mut self, dir: &Path, by: f32) {
        self.config.change_look(dir, |l| {
            if l.mode == Mode::Grid {
                l.zoom = (l.zoom * by).clamp(40.0, 400.0);
            } else if by > 1.0 {
                l.mode = Mode::Grid;
            }
        });
    }

    fn copy(&mut self, cut: bool, ctx: &egui::Context) {
        let files = self.tab().selection();
        if files.is_empty() {
            return;
        }
        let text = lines(&files);
        let (list, plain, c) = (files.clone(), text.clone(), ctx.clone());
        self.background(move || {
            clipboard::copy(&list, cut).err().map(|e| {
                // Text still gets the files to another Stowage window, and the paths to anything else.
                c.copy_text(plain);
                Msg::Problem(format!("Other programs may not be able to paste these files: {e}"))
            })
        });
        self.say(format!("{} ready to {}.", count(files.len(), "item"), if cut { "move" } else { "copy" }));
        self.clip = Clipboard { files, cut, text };
    }

    /// `text` is what's on the clipboard as text, for programs that offer nothing better.
    fn paste(&mut self, text: String) {
        let dest = self.tab().dir.clone();
        self.background(move || Some(Msg::Pasted(dest, clipboard::paste().or_else(|| Some((clipboard::paths_in(&text)?, false))))));
    }

    /// The selected items and the type of each.
    fn chosen(&mut self) -> (Vec<PathBuf>, Vec<String>) {
        let p = self.panes.get_mut(&self.focus).unwrap();
        kinds(&self.programs, &p.tabs[p.active])
    }

    // ---- Keyboard -----------------------------------------------------------------------

    fn keyboard(&mut self, ctx: &egui::Context) {
        // An open menu has the keyboard, or Escape would clear the selection instead of closing it.
        if self.dialog.is_some() || egui::Popup::is_any_open(ctx) {
            self.begun.clear();
            return;
        }
        if let Some(i) = &mut self.inside {
            let (took, close) = i.keyboard(ctx);
            if close {
                self.inside = None;
            }
            if took {
                return self.begun.clear();
            }
        }
        let query_box = query_id(self.tab().id);
        let focused = ctx.memory(|m| m.focused());
        let in_box = focused == Some(query_box);
        if focused == Some(side_id()) {
            if ctx.input(|i| i.key_pressed(Key::Escape)) {
                self.side_query.clear();
            }
            return self.begun.clear();
        }
        if focused.is_some() && !in_box {
            // Only the filter box keeps the keyboard. Buttons give it straight back to the list.
            ctx.memory_mut(|m| m.surrender_focus(focused.unwrap()));
        }
        let mut events = ctx.input_mut(|i| std::mem::take(&mut i.events));
        let actions = self.config.keys.take(&mut events, in_box, &mut self.begun);
        let hidden = self.config.hidden;
        // With no text selected in the box, copy and cut mean the files.
        let text_chosen =
            in_box && egui::text_edit::TextEditState::load(ctx, query_box).and_then(|s| s.cursor.char_range()).is_some_and(|r| !r.is_empty());
        let mut type_into_box = false;
        let mut later = vec![];
        events.retain_mut(|e| match e {
            Event::Copy | Event::Cut if !text_chosen => {
                later.push(Todo::Copy(matches!(e, Event::Cut)));
                false
            }
            Event::Paste(t) if !in_box || (*t == self.clip.text && !self.clip.files.is_empty()) => {
                self.pasted = true;
                self.paste(std::mem::take(t));
                false
            }
            // The window library only reports a paste if there's text. Files can come without any.
            Event::PasteImage(_) if !in_box => {
                self.pasted = true;
                self.paste(String::new());
                false
            }
            Event::Key { key: Key::V, pressed: false, modifiers: m, .. } => {
                if !std::mem::take(&mut self.pasted) && m.ctrl && !m.shift && !m.alt && !in_box {
                    self.paste(String::new());
                }
                false
            }
            Event::Text(_) if self.tab().drives() => false,
            Event::Text(t) if !in_box && !t.trim().is_empty() => {
                type_into_box = true;
                true
            }
            // Holding Enter would open the same file over and over.
            Event::Key { key: Key::Enter, repeat: true, .. } => false,
            Event::Key { key, pressed: true, modifiers: m, .. } if !m.alt => {
                if self.tab().drives() {
                    let t = self.tab();
                    match key {
                        Key::ArrowDown => t.drive += 1,
                        Key::ArrowUp => t.drive = t.drive.saturating_sub(1),
                        Key::Enter => {
                            let i = t.drive;
                            self.open_drive(i);
                        }
                        _ => return true,
                    }
                    return false;
                }
                let t = self.tab();
                match key {
                    Key::ArrowDown => t.press(Way::Down, m.shift),
                    Key::ArrowUp => t.press(Way::Up, m.shift),
                    Key::PageDown => t.press(Way::PageDown, m.shift),
                    Key::PageUp => t.press(Way::PageUp, m.shift),
                    Key::ArrowLeft | Key::ArrowRight if !in_box => {
                        let right = *key == Key::ArrowRight;
                        match t.look.mode {
                            Mode::List => return true,
                            Mode::Tree => t.branch(right, hidden),
                            _ => t.press(if right { Way::Right } else { Way::Left }, m.shift),
                        }
                    }
                    Key::Home if !in_box => t.move_cursor(isize::MIN, m.shift),
                    Key::End if !in_box => t.move_cursor(isize::MAX, m.shift),
                    Key::Enter => {
                        ctx.memory_mut(|m| m.surrender_focus(query_box));
                        self.open_cursor();
                    }
                    Key::Backspace if !in_box => later.push(Todo::Run(Action::Up)),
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
                Todo::Show(p) => {
                    if let Some(d) = p.parent() {
                        self.go(d.into());
                        let hidden = self.config.hidden;
                        let t = self.tab();
                        if t.searching() || !t.query.is_empty() {
                            t.query.clear();
                            t.deep = false;
                            t.query_changed(hidden);
                        }
                        t.want = p.file_name().map(PathBuf::from).into_iter().collect();
                        if !t.busy() {
                            t.reload(hidden);
                        }
                    }
                }
                Todo::StepBack(n) => (0..n).for_each(|_| self.tab().step(true)),
                Todo::OpenDrive(i) => self.open_drive(i),
                Todo::Sort(_) | Todo::Column(..) | Todo::Widen(..) => {}
                Todo::CloseTab(p, i) => self.close_tab(p, i),
                Todo::Layout(name) => self.open_layout(&name),
                Todo::Copy(cut) => self.copy(cut, ctx),
                Todo::Paste => self.paste(String::new()),
                Todo::Launch(p, files) => {
                    self.say(format!("Starting {}", p.name));
                    self.background(move || desktop::launch(&p, &files).err().map(Msg::Problem));
                }
                Todo::Mount(device) => self.background(move || {
                    Some(drives::mount(&device).map_or_else(|e| Msg::Problem(format!("The drive couldn't be opened: {e}")), Msg::Go))
                }),
                Todo::Unmount(device, path) => {
                    self.receive(Msg::Leave(path));
                    self.background(move || {
                        Some(leave_drive(&device).map_or_else(
                            |e| Msg::Problem(format!("The drive is still in use: {e}")),
                            |()| Msg::Note("The drive can be unplugged now.".into()),
                        ))
                    });
                }
            }
        }
    }
}

/// Whatever was still reading the drive has just been told to stop, which can take a moment.
fn leave_drive(device: &str) -> Result<(), String> {
    drives::unmount(device).or_else(|_| {
        std::thread::sleep(Duration::from_millis(700));
        drives::unmount(device)
    })
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        theme::refresh(&ctx, &self.config.style, &mut self.styled);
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
        self.thumbs.begin(&ctx);
        let pal = palette(ui);
        self.plan_frame(&ctx);
        let bare = egui::Frame::new().fill(pal.bg);
        if !self.config.no_places {
            egui::Panel::left("places").frame(bare).default_size(236.0).size_range(150.0..=420.0).show(ui, |ui| self.sidebar(ui));
        }
        if self.config.preview {
            let top = if self.config.style.title_bar { 12 } else { STRIP as i8 + 6 };
            egui::Panel::right("preview")
                .frame(bare.inner_margin(egui::Margin { left: 12, right: 12, top, bottom: 6 }))
                .default_size(280.0)
                .size_range(180.0..=900.0)
                .show(ui, |ui| self.inspector(ui));
        } else {
            // Or it would go on reading a folder that nobody is looking at.
            (self.preview, self.preview_next) = (None, None);
        }
        egui::CentralPanel::default().frame(bare).show(ui, |ui| {
            let mut rects = vec![];
            self.tree.place(ui, ui.max_rect(), egui::Id::unique("splits"), &mut rects);
            for &(id, rect) in &rects {
                self.pane(ui, id, rect);
            }
            self.drops(ui, &rects);
        });
        self.frame(ui);
        self.notices(&ctx);
        self.archive_window(&ctx);
        self.dialogs(&ctx);
        self.do_todo(&ctx);
        // Last, so a change made anywhere in this frame is noticed: an idle window has no next one.
        self.autosave(&ctx);
    }

    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw: &mut egui::RawInput) {
        if std::mem::take(&mut self.handed_over) {
            let (button, modifiers) = (egui::PointerButton::Primary, egui::Modifiers::NONE);
            raw.events.push(Event::PointerButton { pos: pos2(-1.0, -1.0), button, pressed: false, modifiers });
            raw.events.push(Event::PointerGone);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Before the window goes: it shares the window's connection.
        self.dnd = None;
        self.save();
    }
}
