//! One open folder: what's in it, what's shown, and what's selected.

use crate::config::{Group, Look, Mode};
use crate::grid::{Grid, Section, Way};
use crate::listing::{self, Column, Entry, Loaded};
use crate::search::{self, Results, Search};
use eframe::egui;
use std::cell::Cell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// What's selected, for the footer.
#[derive(Clone, Copy)]
pub struct Stats {
    pub count: usize,
    pub files: usize,
    pub bytes: u64,
}

/// Where the cursor and the start of a range are, by name: row numbers change with the list.
struct Marks {
    cursor: Option<PathBuf>,
    anchor: Option<PathBuf>,
}

/// Folder sizes being worked out.
struct Measuring {
    sizes: mpsc::Receiver<(PathBuf, u64)>,
    stop: Arc<AtomicBool>,
}

impl Drop for Measuring {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// Folders being counted.
struct Counting {
    counts: mpsc::Receiver<(PathBuf, (u32, u32))>,
    stop: Arc<AtomicBool>,
}

impl Drop for Counting {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

pub struct Tab {
    pub id: u64,
    pub dir: PathBuf,
    pub back: Vec<PathBuf>,
    pub forward: Vec<PathBuf>,
    pub entries: Vec<Entry>,
    /// Indices into `entries` of the rows shown, in order.
    pub view: Vec<usize>,
    pub query: String,
    /// Look in subfolders too.
    pub deep: bool,
    /// Kinds that are filtered out, by ending. Folders are "/".
    pub skip: HashSet<String>,
    /// Stays at this folder: whatever is opened from it gets its own tab.
    pub locked: bool,
    pub selected: HashSet<PathBuf>,
    pub cursor: Option<usize>,
    pub anchor: usize,
    pub error: Option<String>,
    pub scroll: egui::Vec2,
    /// How far down the list that is, from 0 to 1.
    pub progress: f32,
    /// The line the cursor is on, on the page with all drives.
    pub drive: usize,
    /// Start at the top, whatever the last folder was scrolled to.
    pub to_top: bool,
    pub reveal: bool,
    /// Select these once they show up, after a paste or rename.
    pub want: Vec<PathBuf>,
    /// When each folder that's shown last changed.
    pub stamps: HashMap<PathBuf, Option<SystemTime>>,
    /// The watcher's date that the last reload answered. It lags behind, so seeing it again is no news.
    pub answered: HashMap<PathBuf, Option<SystemTime>>,
    pub look: Look,
    /// Headings, when the view is grouped.
    pub sections: Vec<Section>,
    pub grid: Grid,
    room: (egui::Vec2, f32),
    /// Folders opened inside the tree.
    pub open: BTreeSet<PathBuf>,
    /// Whether to work out folder sizes, and the ones known so far.
    pub measure: bool,
    pub sizes: HashMap<PathBuf, u64>,
    unmeasured: bool,
    /// The biggest size shown, to compare the others with.
    pub largest: u64,
    measuring: Option<Measuring>,
    /// Whether to count what's in each folder.
    pub count: bool,
    counts: HashMap<PathBuf, (u32, u32)>,
    uncounted: bool,
    counting: Option<Counting>,
    /// Needs fonts for more than Latin, Greek and Cyrillic.
    pub foreign: bool,
    pub hidden_count: usize,
    /// Put the cursor on the best match once the results for a new query are in.
    pick: bool,
    stats: Cell<Option<Stats>>,
    pub found: Option<(usize, usize, bool, bool)>,
    search: Option<Search>,
    loading: Option<mpsc::Receiver<Loaded>>,
    ctx: egui::Context,
}

impl Tab {
    pub fn new(id: u64, dir: PathBuf, ctx: &egui::Context) -> Tab {
        let mut t = Tab {
            id,
            dir,
            back: vec![],
            forward: vec![],
            entries: vec![],
            view: vec![],
            query: String::new(),
            deep: false,
            skip: HashSet::new(),
            locked: false,
            selected: HashSet::new(),
            cursor: None,
            anchor: 0,
            error: None,
            scroll: egui::Vec2::ZERO,
            progress: 0.0,
            drive: 0,
            to_top: true,
            reveal: false,
            want: vec![],
            stamps: HashMap::new(),
            answered: HashMap::new(),
            look: Look::default(),
            sections: vec![],
            grid: Grid::default(),
            room: (egui::Vec2::ZERO, 25.0),
            open: BTreeSet::new(),
            measure: false,
            sizes: HashMap::new(),
            unmeasured: false,
            largest: 0,
            measuring: None,
            count: false,
            counts: HashMap::new(),
            uncounted: false,
            counting: None,
            foreign: false,
            hidden_count: 0,
            pick: false,
            stats: Cell::new(None),
            found: None,
            search: None,
            loading: None,
            ctx: ctx.clone(),
        };
        t.reload(true);
        t
    }

    /// On the page with all drives.
    pub fn drives(&self) -> bool {
        self.dir == Path::new(listing::DRIVES)
    }

    pub fn title(&self) -> String {
        if self.drives() {
            return "This computer".into();
        }
        listing::display(Path::new(self.dir.file_name().unwrap_or(self.dir.as_os_str())))
    }

    pub fn busy(&self) -> bool {
        self.loading.is_some()
    }

    pub fn searching(&self) -> bool {
        self.search.is_some()
    }

    fn start_load(&mut self) {
        let ctx = self.ctx.clone();
        self.loading = Some(listing::load(self.dir.clone(), self.open.iter().cloned().collect(), move || ctx.request_repaint()));
    }

    pub fn reload(&mut self, hidden: bool) {
        // Only a new query may choose a row. After a delete, that would line up the next victim.
        self.pick = false;
        if self.search.is_some() {
            self.start_search(hidden);
        } else {
            self.start_load();
        }
    }

    pub fn go(&mut self, dir: PathBuf) {
        if dir != self.dir {
            let old = std::mem::replace(&mut self.dir, dir);
            self.back.push(old);
            self.forward.clear();
            self.arrived();
        }
    }

    pub fn step(&mut self, back: bool) {
        let (from, to) = if back { (&mut self.back, &mut self.forward) } else { (&mut self.forward, &mut self.back) };
        if let Some(d) = from.pop() {
            to.push(std::mem::replace(&mut self.dir, d));
            self.arrived();
        }
    }

    pub fn up(&mut self) {
        if self.drives() {
            return;
        }
        if let Some(p) = self.dir.parent().map(Path::to_path_buf) {
            let came_from = self.dir.file_name().map(PathBuf::from);
            self.go(p);
            self.want.extend(came_from);
        } else {
            self.go(listing::DRIVES.into());
        }
    }

    fn arrived(&mut self) {
        self.query.clear();
        self.deep = false;
        self.skip.clear();
        self.counts.clear();
        self.counting = None;
        self.search = None;
        self.found = None;
        self.entries.clear();
        self.view.clear();
        self.selected.clear();
        self.want.clear();
        self.cursor = None;
        self.anchor = 0;
        self.to_top = true;
        self.error = None;
        self.stamps.clear();
        self.answered.clear();
        self.open.clear();
        self.sizes.clear();
        self.measuring = None;
        self.pick = false;
        self.stats.set(None);
        self.start_load();
    }

    /// Called whenever the filter text or the subfolder switch changed.
    pub fn query_changed(&mut self, hidden: bool) {
        // Clearing the query keeps the cursor on the file you found.
        self.pick = !self.query.trim().is_empty();
        if self.deep && self.pick {
            match &self.search {
                Some(s) => s.set_query(&self.query),
                None => self.start_search(hidden),
            }
        } else if self.search.take().is_some() {
            self.found = None;
            self.set_entries(vec![], hidden);
            self.start_load();
        } else {
            let marks = self.marks();
            self.refilter(hidden, marks);
        }
    }

    fn start_search(&mut self, hidden: bool) {
        let ctx = self.ctx.clone();
        self.loading = None;
        self.search = Some(Search::start(self.dir.clone(), self.query.clone(), hidden, move || ctx.request_repaint()));
    }

    pub fn poll(&mut self, hidden: bool) {
        if let Some(r) = self.search.as_ref().and_then(Search::poll)
            && r.query == self.query
        {
            let Results { entries, matched, seen, done, full, .. } = r;
            self.found = Some((matched, seen, done, full));
            self.set_entries(entries, hidden);
            self.pick &= !done;
        }
        if let Some(l) = self.loading.as_ref().and_then(|r| r.try_recv().ok()) {
            self.loading = None;
            if l.dir != self.dir {
                return;
            }
            self.stamps = l.stamps;
            let (mut entries, error) = l.result.map_or_else(|e| (vec![], Some(e)), |v| (v, None));
            self.error = error;
            self.add_sizes(&mut entries);
            self.set_entries(listing::arrange(entries, self.look.sort), hidden);
            self.unmeasured = true;
            self.uncounted = true;
            if !self.want.is_empty() {
                let want: HashSet<_> = std::mem::take(&mut self.want).into_iter().collect();
                if let Some(i) = self.view.iter().position(|&i| want.contains(&self.entries[i].rel)) {
                    self.selected = want;
                    self.stats.set(None);
                    self.cursor = Some(i);
                    self.anchor = i;
                    self.reveal = true;
                }
            }
        }
    }

    /// For when `hidden` changed: the counts leave out hidden files as well.
    pub fn recount(&mut self) {
        self.uncounted = true;
    }

    /// Sorts and filters again, after `hidden` or the look changed.
    pub fn resort(&mut self, hidden: bool) {
        if self.search.is_none() {
            let marks = self.marks();
            self.entries = listing::arrange(std::mem::take(&mut self.entries), self.look.sort);
            self.refilter(hidden, marks);
        }
    }

    pub fn set_look(&mut self, look: Look, hidden: bool) {
        let old = std::mem::replace(&mut self.look, look);
        if old == look {
            return;
        }
        self.reveal = true;
        if old.mode == Mode::Tree && look.mode != Mode::Tree && !self.open.is_empty() {
            self.open.clear();
            if self.search.is_none() {
                let marks = self.marks();
                self.entries.retain(|e| e.rel.components().nth(1).is_none());
                self.refilter(hidden, marks);
            }
        }
        if (old.mode, old.sort, old.group) != (look.mode, look.sort, look.group) {
            self.resort(hidden);
        }
        self.arrange_again();
    }

    /// Opens or closes a folder inside the tree.
    pub fn toggle(&mut self, rel: &Path, hidden: bool) {
        if self.open.contains(rel) {
            self.open.retain(|o| !o.starts_with(rel));
            let marks = self.marks();
            self.entries.retain(|e| e.rel == rel || !e.rel.starts_with(rel));
            self.refilter(hidden, marks);
            // What's still being read was asked for with this folder open.
            if self.loading.is_some() {
                self.start_load();
            }
        } else {
            self.open.insert(rel.into());
            self.start_load();
        }
    }

    /// Fits the items into the space there is.
    pub fn fit(&mut self, room: egui::Vec2, row: f32) {
        self.room = (room, row);
        self.arrange_again();
    }

    fn arrange_again(&mut self) {
        self.grid = Grid::new(self.look.mode, self.room.0, self.room.1, self.look.zoom, &self.sections, self.view.len());
    }

    fn add_sizes(&self, entries: &mut [Entry]) {
        if !self.sizes.is_empty() || !self.counts.is_empty() {
            for e in entries.iter_mut().filter(|e| e.is_dir) {
                e.size = self.sizes.get(&e.rel).copied().unwrap_or(0);
                e.inside = self.counts.get(&e.rel).copied();
            }
        }
    }

    /// Works out the size of every folder that doesn't have one yet, and takes in the results.
    pub fn measure(&mut self, hidden: bool) {
        if !self.measure {
            self.measuring = None;
            self.unmeasured = true;
            return;
        }
        if let Some(m) = &self.measuring {
            let before = self.sizes.len();
            let done = loop {
                match m.sizes.try_recv() {
                    Ok((rel, n)) => drop(self.sizes.insert(rel, n)),
                    Err(e) => break e == mpsc::TryRecvError::Disconnected,
                }
            };
            if self.sizes.len() > before {
                let mut entries = std::mem::take(&mut self.entries);
                self.add_sizes(&mut entries);
                self.entries = entries;
                self.largest = self.view.iter().map(|&i| self.entries[i].size).max().unwrap_or(0);
                self.stats.set(None);
            }
            if done {
                self.measuring = None;
                if self.look.sort.by == Column::Size {
                    self.resort(hidden);
                }
            }
        } else if std::mem::take(&mut self.unmeasured) && self.search.is_none() {
            let todo: Vec<_> =
                self.entries.iter().filter(|e| e.is_dir && !e.is_link && !self.sizes.contains_key(&e.rel)).map(|e| e.rel.clone()).collect();
            if todo.is_empty() {
                return;
            }
            let (tx, sizes) = mpsc::channel();
            let stop = Arc::new(AtomicBool::new(false));
            let (dir, ctx, s) = (self.dir.clone(), self.ctx.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut last = Instant::now();
                for rel in todo {
                    let mut sum = 0;
                    crate::preview::add_up(&dir.join(&rel), &s, &mut |n| sum += n);
                    if s.load(Ordering::Relaxed) || tx.send((rel, sum)).is_err() {
                        return;
                    }
                    if last.elapsed() > Duration::from_millis(200) {
                        last = Instant::now();
                        ctx.request_repaint();
                    }
                }
                drop(tx);
                ctx.request_repaint();
            });
            self.measuring = Some(Measuring { sizes, stop });
        }
    }

    /// Counts what's right inside every folder shown, and takes in the results.
    pub fn count(&mut self, hidden: bool) {
        if !self.count {
            (self.counting, self.uncounted) = (None, true);
            return;
        }
        if std::mem::take(&mut self.uncounted) && self.search.is_none() {
            let todo: Vec<_> = self.entries.iter().filter(|e| e.is_dir).map(|e| e.rel.clone()).collect();
            let (tx, counts) = mpsc::channel();
            let stop = Arc::new(AtomicBool::new(false));
            let (dir, ctx, s) = (self.dir.clone(), self.ctx.clone(), stop.clone());
            std::thread::spawn(move || {
                let mut last = Instant::now();
                for rel in todo {
                    if s.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Some(n) = listing::count_inside(&dir.join(&rel), hidden)
                        && tx.send((rel, n)).is_err()
                    {
                        return;
                    }
                    if last.elapsed() > Duration::from_millis(100) {
                        last = Instant::now();
                        ctx.request_repaint();
                    }
                }
                drop(tx);
                ctx.request_repaint();
            });
            self.counting = Some(Counting { counts, stop });
        }
        let Some(c) = &self.counting else { return };
        let mut new = false;
        let done = loop {
            match c.counts.try_recv() {
                Ok((rel, n)) => new |= self.counts.insert(rel, n) != Some(n),
                Err(e) => break e == mpsc::TryRecvError::Disconnected,
            }
        };
        if new {
            let mut entries = std::mem::take(&mut self.entries);
            self.add_sizes(&mut entries);
            self.entries = entries;
        }
        if done {
            self.counting = None;
            if matches!(self.look.sort.by, Column::Folders | Column::Files) {
                self.resort(hidden);
            }
        }
    }

    /// Every kind in this folder, as its ending and one file's name, with how many there are.
    pub fn kinds(&self, hidden: bool) -> Vec<(String, String, usize)> {
        let mut by: std::collections::BTreeMap<String, (String, usize)> = std::collections::BTreeMap::new();
        for e in self.entries.iter().filter(|e| hidden || !e.hidden()) {
            by.entry(kind_key(e)).or_insert_with(|| (e.text.clone(), 0)).1 += 1;
        }
        by.into_iter().map(|(k, (name, n))| (k, name, n)).collect()
    }

    /// Shows or hides every file of a kind.
    pub fn skip(&mut self, kind: &str, skip: bool, hidden: bool) {
        if skip {
            self.skip.insert(kind.into());
        } else {
            self.skip.remove(kind);
        }
        let marks = self.marks();
        self.refilter(hidden, marks);
    }

    /// Folders and files shown, and how many there are altogether.
    pub fn tally(&self) -> [(usize, usize); 2] {
        let dirs = self.view.iter().filter(|&&i| self.entries[i].is_dir).count();
        let all = self.entries.iter().filter(|e| e.is_dir).count();
        [(dirs, all), (self.view.len() - dirs, self.entries.len() - all)]
    }

    fn marks(&self) -> Marks {
        let name = |i| self.row(i).map(|e| e.rel.clone());
        Marks { cursor: self.cursor.and_then(name), anchor: name(self.anchor) }
    }

    fn set_entries(&mut self, entries: Vec<Entry>, hidden: bool) {
        let marks = self.marks();
        self.entries = entries;
        self.foreign = self.entries.iter().any(|e| listing::needs_fonts(&e.text));
        self.hidden_count = self.entries.iter().filter(|e| e.hidden()).count();
        self.refilter(hidden, marks);
    }

    /// Works out the rows to show. `marks` must be taken before `entries` changes.
    fn refilter(&mut self, hidden: bool, marks: Marks) {
        let deep = self.search.is_some();
        if deep {
            self.view = (0..self.entries.len()).collect();
        } else {
            let shown = (0..self.entries.len())
                .filter(|&i| hidden || !self.entries[i].hidden())
                .filter(|&i| self.skip.is_empty() || !self.skip.contains(&kind_key(&self.entries[i])));
            if self.query.trim().is_empty() {
                self.view = shown.collect();
            } else {
                let mut hits: Vec<_> = shown.filter_map(|i| Some((search::score(&self.query, &self.entries[i].text)?, i))).collect();
                hits.sort_by_key(|&(s, i)| (-s, i));
                self.view = hits.into_iter().map(|(_, i)| i).collect();
            }
        }
        self.sections.clear();
        let grouped = self.look.group != Group::None && matches!(self.look.mode, Mode::List | Mode::Grid);
        if grouped && !deep && self.query.trim().is_empty() {
            let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
            let mut keyed: Vec<_> = self.view.iter().map(|&i| (listing::group(&self.entries[i], self.look.group, now), i)).collect();
            keyed.sort_by_key(|((order, _), _)| *order);
            for (n, ((_, title), _)) in keyed.iter().enumerate() {
                match self.sections.last_mut() {
                    Some(s) if s.title == *title => s.len += 1,
                    _ => self.sections.push(Section { title: (*title).into(), start: n, len: 1 }),
                }
            }
            self.view = keyed.into_iter().map(|(_, i)| i).collect();
        }
        self.arrange_again();
        self.largest = self.view.iter().map(|&i| self.entries[i].size).max().unwrap_or(0);
        let find = |rel: PathBuf| self.view.iter().position(|&i| self.entries[i].rel == rel);
        self.cursor = marks.cursor.and_then(find);
        // If the file is gone, stay near where it was.
        let near = self.anchor.min(self.view.len().saturating_sub(1));
        self.anchor = marks.anchor.and_then(find).unwrap_or(near);
        // Never keep something selected that can't be seen: Delete must only act on visible rows.
        let visible: HashSet<_> = self.view.iter().map(|&i| &self.entries[i].rel).collect();
        self.selected.retain(|s| visible.contains(s));
        if self.pick && !self.view.is_empty() {
            self.cursor = Some(0);
            self.anchor = 0;
            self.selected = [self.entries[self.view[0]].rel.clone()].into();
            // A search keeps going until its results are complete.
            self.pick = deep;
        }
        self.stats.set(None);
    }

    pub fn row(&self, i: usize) -> Option<&Entry> {
        self.entries.get(*self.view.get(i)?)
    }

    pub fn click(&mut self, i: usize, toggle: bool, range: bool) {
        let Some(rel) = self.row(i).map(|e| e.rel.clone()) else { return };
        if range {
            let (a, b) = (self.anchor.min(i), self.anchor.max(i));
            if !toggle {
                self.selected.clear();
            }
            self.selected.extend(self.view.iter().skip(a).take(b - a + 1).map(|&i| self.entries[i].rel.clone()));
        } else {
            if !toggle {
                self.selected = [rel].into();
            } else if !self.selected.remove(&rel) {
                self.selected.insert(rel);
            }
            self.anchor = i;
        }
        self.cursor = Some(i);
        self.pick = false;
        self.stats.set(None);
    }

    pub fn deselect(&mut self) {
        self.selected.clear();
        self.stats.set(None);
    }

    /// Remembered between frames: counting a huge folder 60 times a second would be felt.
    pub fn stats(&self) -> Stats {
        self.stats.get().unwrap_or_else(|| {
            let chosen = self.view.iter().map(|&i| &self.entries[i]).filter(|e| !self.selected.is_empty() && self.selected.contains(&e.rel));
            let s = chosen.fold(Stats { count: 0, files: 0, bytes: 0 }, |s, e| Stats {
                count: s.count + 1,
                files: s.files + usize::from(!e.is_dir),
                bytes: s.bytes + e.size,
            });
            self.stats.set(Some(s));
            s
        })
    }

    pub fn move_cursor(&mut self, by: isize, extend: bool) {
        if self.view.is_empty() {
            return;
        }
        let last = self.view.len() - 1;
        let i = match self.cursor {
            // Home and End mean the first and last, wherever the last click was.
            None if by == isize::MIN => 0,
            None if by == isize::MAX => last,
            None => self.anchor.min(last),
            Some(c) => c.saturating_add_signed(by).min(last),
        };
        self.click(i, false, extend);
        self.reveal = true;
    }

    /// Moves the way an arrow key points.
    pub fn press(&mut self, way: Way, extend: bool) {
        if let Some(last) = self.view.len().checked_sub(1) {
            let i = self.cursor.map_or(self.anchor, |c| self.grid.step(c, way));
            self.click(i.min(last), false, extend);
            self.reveal = true;
        }
    }

    /// In the tree, right opens a folder or goes into it, and left closes it or goes to its parent.
    pub fn branch(&mut self, right: bool, hidden: bool) {
        let Some((c, e)) = self.cursor.and_then(|c| Some((c, self.row(c)?.clone()))) else { return self.press(Way::Down, false) };
        let open = self.open.contains(&e.rel);
        if e.is_dir && open != right {
            self.toggle(&e.rel, hidden);
        } else if right && open {
            self.press(Way::Down, false);
        } else if !right
            && let Some(up) = e.rel.parent()
            && let Some(i) = self.view[..c].iter().rposition(|&i| self.entries[i].rel == up)
        {
            self.click(i, false, false);
            self.reveal = true;
        }
    }

    /// Selects what a rectangle drawn with the mouse touches, on top of what was selected before.
    pub fn touch(&mut self, rows: &[usize], before: &HashSet<PathBuf>) {
        self.selected = before.iter().cloned().chain(rows.iter().filter_map(|&i| self.row(i).map(|e| e.rel.clone()))).collect();
        self.stats.set(None);
    }

    pub fn select_all(&mut self) {
        self.selected = self.view.iter().map(|&i| self.entries[i].rel.clone()).collect();
        self.stats.set(None);
    }

    pub fn invert(&mut self) {
        self.selected = self.view.iter().map(|&i| &self.entries[i].rel).filter(|r| !self.selected.contains(*r)).cloned().collect();
        self.stats.set(None);
    }

    /// Full paths of the selected rows, in the order shown. Something inside a selected folder is
    /// left out, because the folder already includes it.
    pub fn selection(&self) -> Vec<PathBuf> {
        self.view
            .iter()
            .map(|&i| &self.entries[i].rel)
            .filter(|r| self.selected.contains(*r) && !r.ancestors().skip(1).any(|a| self.selected.contains(a)))
            .map(|r| self.dir.join(r))
            .collect()
    }
}

fn kind_key(e: &Entry) -> String {
    if e.is_dir { "/".into() } else { listing::ending(&e.text) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(names: &[&str]) -> Tab {
        let mut t = Tab::new(1, "/nowhere".into(), &egui::Context::default());
        t.loading = None;
        t.set_entries(entries(names), false);
        t
    }

    fn entries(names: &[&str]) -> Vec<Entry> {
        names.iter().map(|n| Entry { rel: n.into(), text: (*n).into(), ..Default::default() }).collect()
    }

    #[test]
    fn a_vanished_file_does_not_select_the_next_match() {
        let mut t = tab(&["report 1", "report 2", "report 3"]);
        t.query = "report".into();
        t.query_changed(false);
        assert_eq!(t.selection(), [PathBuf::from("/nowhere/report 1")], "a new query picks its best match");
        t.set_entries(entries(&["report 2", "report 3"]), false);
        assert!(t.selection().is_empty() && t.cursor.is_none());
    }

    #[test]
    fn the_cursor_and_range_start_follow_their_file() {
        let mut t = tab(&["b", "c", "d"]);
        t.click(1, false, false);
        t.set_entries(entries(&["a", "b", "c", "d"]), false);
        assert_eq!((t.cursor, t.anchor, t.stats().count), (Some(2), 2, 1));
        t.set_look(Look { sort: listing::Sort { by: Column::Name, down: true }, ..t.look }, false);
        assert_eq!((&*t.row(t.cursor.unwrap()).unwrap().text, t.anchor), ("c", 1));
    }

    #[test]
    fn hidden_types_are_out_of_reach_and_come_back() {
        let mut t = tab(&["a.txt", "b.png", "c.TXT"]);
        assert_eq!(t.kinds(false).iter().map(|k| (&*k.0, k.2)).collect::<Vec<_>>(), [("png", 1), ("txt", 2)]);
        t.select_all();
        t.skip("txt", true, false);
        assert_eq!(t.selection(), [PathBuf::from("/nowhere/b.png")]);
        assert_eq!(t.tally(), [(0, 0), (1, 3)]);
        t.skip("txt", false, false);
        assert_eq!(t.tally()[1], (3, 3));
    }

    #[test]
    fn an_error_goes_away_with_its_cause() {
        let mut t = tab(&[]);
        let mut read = |result| {
            let (tx, rx) = mpsc::channel();
            tx.send(Loaded { dir: "/nowhere".into(), stamps: HashMap::new(), result }).unwrap();
            t.loading = Some(rx);
            t.poll(false);
            t.error.clone()
        };
        assert_eq!(read(Err("gone".into())).as_deref(), Some("gone"));
        assert_eq!(read(Ok(vec![])), None, "even if the folder is empty");
    }

    #[test]
    fn home_and_end_work_with_nothing_selected() {
        let mut t = tab(&["a", "b", "c"]);
        t.click(1, false, false);
        t.deselect();
        t.cursor = None;
        t.move_cursor(isize::MIN, false);
        assert_eq!(t.cursor, Some(0));
        t.cursor = None;
        t.move_cursor(isize::MAX, false);
        assert_eq!(t.cursor, Some(2));
    }

    #[test]
    fn going_up_ends_at_the_drives() {
        let mut t = tab(&[]);
        t.up();
        assert_eq!(t.dir, Path::new("/"));
        t.up();
        assert!(t.drives());
        t.up();
        t.step(true);
        assert_eq!(t.dir, Path::new("/"));
    }

    #[test]
    fn filtered_out_rows_are_never_acted_on() {
        let mut t = tab(&["apple", "banana", ".hidden"]);
        t.select_all();
        assert_eq!(t.selection().len(), 2);
        t.query = "ban".into();
        t.query_changed(false);
        assert_eq!(t.selection(), [PathBuf::from("/nowhere/banana")]);
        t.query = "zzz".into();
        t.query_changed(false);
        assert!(t.selection().is_empty());
    }

    #[test]
    fn a_selected_folder_covers_what_is_inside_it() {
        let mut t = tab(&["a", "a/b", "ab"]);
        t.select_all();
        assert_eq!(t.selection(), [PathBuf::from("/nowhere/a"), "/nowhere/ab".into()]);
    }

    #[test]
    fn grouping_keeps_the_cursor_and_order() {
        let mut t = tab(&["a.txt", "b.png", "c.txt", "d.zip"]);
        t.click(2, false, false);
        t.set_look(Look { group: Group::Kind, ..t.look }, false);
        let shown: Vec<_> = (0..4).map(|i| t.row(i).unwrap().text.clone()).collect();
        assert_eq!((shown, t.cursor), (["b.png", "a.txt", "c.txt", "d.zip"].map(String::from).into(), Some(2)));
        assert_eq!(
            t.sections.iter().map(|s| (&*s.title, s.start, s.len)).collect::<Vec<_>>(),
            [("Pictures", 0, 1), ("Documents", 1, 2), ("Archives", 3, 1)]
        );
        t.query = "c".into();
        t.query_changed(false);
        assert!(t.sections.is_empty());
    }

    #[test]
    fn leaving_the_tree_closes_its_folders() {
        let mut t = tab(&["a", "a/b", "c"]);
        t.look.mode = Mode::Tree;
        t.open.insert("a".into());
        t.click(2, false, false);
        t.set_look(Look::default(), false);
        assert_eq!((t.view.len(), t.cursor, t.open.len()), (2, Some(1), 0));
    }

    #[test]
    fn ranges_and_toggles() {
        let mut t = tab(&["a", "b", "c", "d"]);
        t.click(1, false, false);
        t.move_cursor(2, true);
        assert_eq!(t.selected.len(), 3);
        t.click(2, true, false);
        assert_eq!(t.selected.len(), 2);
        t.move_cursor(-99, false);
        assert_eq!((t.cursor, t.selected.len()), (Some(0), 1));
    }
}
