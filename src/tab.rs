//! One open folder: what's in it, what's shown, and what's selected.

use crate::listing::{self, Entry, Loaded, Sort};
use crate::search::{self, Results, Search};
use eframe::egui;
use std::cell::Cell;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::SystemTime;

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
    pub selected: HashSet<PathBuf>,
    pub cursor: Option<usize>,
    pub anchor: usize,
    pub error: Option<String>,
    pub scroll: f32,
    pub reveal: bool,
    /// Select these once they show up, after a paste or rename.
    pub want: Vec<PathBuf>,
    pub stamp: Option<SystemTime>,
    /// The watcher's date that the last reload answered. It lags behind, so seeing it again is no news.
    pub answered: Option<Option<SystemTime>>,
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
            selected: HashSet::new(),
            cursor: None,
            anchor: 0,
            error: None,
            scroll: 0.0,
            reveal: false,
            want: vec![],
            stamp: None,
            answered: None,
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

    pub fn title(&self) -> String {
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
        self.loading = Some(listing::load(self.dir.clone(), move || ctx.request_repaint()));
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
        if let Some(p) = self.dir.parent().map(Path::to_path_buf) {
            let came_from = self.dir.file_name().map(PathBuf::from);
            self.go(p);
            self.want.extend(came_from);
        }
    }

    fn arrived(&mut self) {
        self.query.clear();
        self.deep = false;
        self.search = None;
        self.found = None;
        self.entries.clear();
        self.view.clear();
        self.selected.clear();
        self.want.clear();
        self.cursor = None;
        self.anchor = 0;
        self.scroll = 0.0;
        self.error = None;
        self.stamp = None;
        self.answered = None;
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

    pub fn poll(&mut self, hidden: bool, sort: Sort) {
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
            self.stamp = l.stamp;
            let mut entries = l.result.unwrap_or_else(|e| {
                self.error = Some(e);
                vec![]
            });
            if !entries.is_empty() {
                self.error = None;
            }
            listing::sort(&mut entries, sort);
            self.set_entries(entries, hidden);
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

    pub fn resort(&mut self, hidden: bool, sort: Sort) {
        if self.search.is_none() {
            let marks = self.marks();
            listing::sort(&mut self.entries, sort);
            self.refilter(hidden, marks);
        }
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
            let shown = (0..self.entries.len()).filter(|&i| hidden || !self.entries[i].hidden());
            if self.query.trim().is_empty() {
                self.view = shown.collect();
            } else {
                let mut hits: Vec<_> = shown.filter_map(|i| Some((search::score(&self.query, &self.entries[i].text)?, i))).collect();
                hits.sort_by_key(|&(s, i)| (-s, i));
                self.view = hits.into_iter().map(|(_, i)| i).collect();
            }
        }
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
            None => self.anchor.min(last),
            Some(c) => c.saturating_add_signed(by).min(last),
        };
        self.click(i, false, extend);
        self.reveal = true;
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
        t.resort(false, Sort { by: listing::Column::Name, down: true });
        assert_eq!((&*t.row(t.cursor.unwrap()).unwrap().text, t.anchor), ("c", 1));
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
