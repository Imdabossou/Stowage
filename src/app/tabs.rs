//! Tabs, panes and saved layouts.

use super::*;

/// Whether a saved arrangement of panes has tabs for each of them.
pub(super) fn agree(tree: &Node, panes: &SavedPanes) -> bool {
    let mut ids = tree.panes();
    ids.sort_unstable();
    ids.iter().eq(panes.keys()) && panes.values().all(|(tabs, _)| !tabs.is_empty())
}

impl App {
    /// Opens these panes and tabs instead of the ones that are open.
    pub(super) fn restore(&mut self, tree: Node, panes: SavedPanes) {
        let ctx = self.ctx.clone();
        self.panes.clear();
        for (id, (dirs, active)) in panes {
            let mut tabs: Vec<_> = dirs.into_iter().map(|d| Tab::new(self.id(), d, &ctx)).collect();
            for t in &mut tabs {
                t.locked = self.config.locked.contains(&t.dir);
            }
            self.panes.insert(id, Pane { active: active.min(tabs.len() - 1), tabs });
            self.next = self.next.max(id + 1);
        }
        self.focus = tree.panes()[0];
        self.tree = tree;
    }

    /// The panes and their folders as they are now.
    pub(super) fn arrangement(&self) -> (Node, SavedPanes) {
        let panes = self.panes.iter().map(|(id, p)| (*id, (p.tabs.iter().map(|t| t.dir.clone()).collect(), p.active)));
        (self.tree.clone(), panes.collect())
    }

    pub(super) fn open_layout(&mut self, name: &str) {
        let Some((tree, panes)) = self.config.layouts.get(name).cloned().filter(|(t, p)| agree(t, p)) else { return };
        for dir in self.panes.values().flat_map(|p| &p.tabs).map(|t| t.dir.clone()).collect::<Vec<_>>() {
            self.closed(dir);
        }
        self.restore(tree, panes);
        self.say(format!("Opened the layout \u{201c}{name}\u{201d}."));
    }

    fn closed(&mut self, dir: PathBuf) {
        if !self.config.forget {
            self.config.closed.push(dir);
            let extra = self.config.closed.len().saturating_sub(30);
            self.config.closed.drain(..extra);
        }
    }

    pub(super) fn show_tab(&mut self, pane: u64, tab: u64) {
        if let Some(p) = self.panes.get_mut(&pane)
            && let Some(i) = p.tabs.iter().position(|t| t.id == tab)
        {
            p.active = i;
            self.focus = pane;
        }
    }

    pub(super) fn new_tab(&mut self, dir: PathBuf, ctx: &egui::Context) {
        let t = Tab::new(self.id(), dir, ctx);
        let p = self.panes.get_mut(&self.focus).unwrap();
        p.active += 1;
        p.tabs.insert(p.active, t);
    }

    pub(super) fn close_tab(&mut self, pane: u64, i: usize) {
        let only = self.panes.len() == 1;
        let Some(p) = self.panes.get_mut(&pane) else { return };
        if i >= p.tabs.len() || (p.tabs.len() == 1 && only) {
            return;
        }
        if p.tabs[i].locked {
            return self.say("This tab is locked. Unlock it to close it.");
        }
        let t = p.tabs.remove(i);
        if p.active > i || p.active == p.tabs.len() {
            p.active = p.active.saturating_sub(1);
        }
        if p.tabs.is_empty() {
            self.drop_pane(pane);
        }
        self.closed(t.dir);
    }

    pub(super) fn drop_pane(&mut self, pane: u64) {
        self.panes.remove(&pane);
        self.tree.remove(pane);
        if self.focus == pane {
            self.focus = self.tree.panes()[0];
        }
    }

    pub(super) fn split(&mut self, zone: Zone, ctx: &egui::Context) {
        let dir = self.tab().dir.clone();
        let (pane, tab) = (self.id(), self.id());
        self.tree.split(self.focus, pane, zone);
        self.panes.insert(pane, Pane { tabs: vec![Tab::new(tab, dir, ctx)], active: 0 });
        self.focus = pane;
    }

    pub(super) fn next_pane(&self) -> u64 {
        let all = self.tree.panes();
        all[(all.iter().position(|p| *p == self.focus).unwrap_or(0) + 1) % all.len()]
    }
}
