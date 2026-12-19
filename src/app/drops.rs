//! Dragging files and tabs.

use super::*;

impl App {
    pub(super) fn drops(&mut self, ui: &egui::Ui, rects: &[(u64, Rect)]) {
        let ctx = ui.ctx();
        let pal = palette(ui);
        let at = self.over.or_else(|| ctx.input(|i| i.pointer.latest_pos()));
        // Files dragged in from another program.
        let outside: Vec<PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).collect());
        if !outside.is_empty() {
            self.dropped(outside, at.unwrap_or(ui.max_rect().center()), rects);
        }
        for (files, at) in std::mem::take(&mut self.arrived) {
            self.dropped(files, at, rects);
        }
        if let Some(at) = self.over
            && let Some(t) = self.target(at, rects)
        {
            let paint = ctx.layer_painter(egui::LayerId::new(egui::Order::Tooltip, egui::Id::unique("drag")));
            paint.rect(t.rect, 6.0, pal.accent.gamma_multiply(0.15), Stroke::new(2.0, pal.accent), egui::StrokeKind::Inside);
            return;
        }
        // Past the edge of the window, the drag belongs to the rest of the desktop.
        if let (Some(d), Some(Drag::Files(files)), Some(at)) = (&self.dnd, DragAndDrop::payload::<Drag>(ctx).as_deref(), at)
            && !ctx.content_rect().contains(at)
            && ctx.input(|i| i.pointer.primary_down())
        {
            d.start(files);
            DragAndDrop::clear_payload(ctx);
            self.handed_over = true;
            ctx.request_repaint();
            return;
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
        // The archive window is in front of the panes.
        if self.inside.as_ref().is_some_and(|i| i.rect.contains(at)) {
            if released {
                DragAndDrop::clear_payload(ctx);
            }
            return;
        }
        match &*drag {
            Drag::Packed { archive, picks } => {
                label(&format!("Unpack {}", count(picks.len(), "item")));
                let Some(t) = self.target(at, rects).filter(|t| !t.run) else { return };
                mark(t.rect);
                if released {
                    DragAndDrop::clear_payload(ctx);
                    self.worker.submit(Job::Extract { archive: archive.clone(), picks: picks.clone(), dest: t.path });
                }
            }
            Drag::Files(files) => {
                label(&count(files.len(), "item"));
                let Some(t) = self.target(at, rects).filter(|t| worth_it(files, t)) else { return };
                mark(t.rect);
                if released {
                    DragAndDrop::clear_payload(ctx);
                    self.land(files.clone(), t, at);
                }
            }
            Drag::Tab { pane: from, tab } => {
                let Some((to, r)) = pane else { return };
                let zone = Zone::at(r, at);
                let copy = ctx.input(|i| i.modifiers.ctrl);
                let alone = self.panes.get(from).is_none_or(|p| p.tabs.len() == 1);
                if to == *from && (zone == Zone::Middle || alone) && !copy {
                    return;
                }
                label(if copy { "Copy the tab here" } else { "Move the tab here" });
                mark(zone.part(r));
                if released {
                    DragAndDrop::clear_payload(ctx);
                    self.move_tab(*from, *tab, to, zone, copy);
                }
            }
        }
    }

    /// What's under the pointer: a folder or program, or else the pane's own folder.
    fn target(&mut self, at: Pos2, rects: &[(u64, Rect)]) -> Option<Target> {
        if let Some(t) = self.drop_rows.iter().find(|t| t.rect.contains(at)) {
            return Some(t.clone());
        }
        let &(id, rect) = rects.iter().find(|(_, r)| r.contains(at))?;
        Some(Target { rect, path: self.panes.get_mut(&id)?.tab().dir.clone(), run: false })
    }

    fn dropped(&mut self, files: Vec<PathBuf>, at: Pos2, rects: &[(u64, Rect)]) {
        if let Some(t) = self.target(at, rects).filter(|t| worth_it(&files, t)) {
            self.land(files, t, at);
        }
    }

    /// Asks what to do with them, unless it's the Trash, where only one thing makes sense.
    fn land(&mut self, files: Vec<PathBuf>, t: Target, at: Pos2) {
        if in_trash(&t.path) {
            self.worker.submit(Job::Trash(files));
        } else {
            self.ask(Dialog::Drop { files, dest: t.path, at, run: t.run });
        }
    }

    /// News of a drag to or from another program.
    pub(super) fn dragged(&mut self, e: dnd::Event, ctx: &egui::Context) {
        let scaled = |p: Pos2| pos2(p.x / ctx.zoom_factor(), p.y / ctx.zoom_factor());
        match e {
            dnd::Event::Over(p) => self.over = Some(scaled(p)),
            dnd::Event::Left | dnd::Event::Ended => self.over = None,
            dnd::Event::Dropped(files, p) => {
                self.over = None;
                self.arrived.push((files, scaled(p)));
            }
        }
    }

    pub(super) fn move_tab(&mut self, from: u64, tab: u64, to: u64, zone: Zone, copy: bool) {
        let Some(p) = self.panes.get_mut(&from) else { return };
        let Some(i) = p.tabs.iter().position(|t| t.id == tab) else { return };
        let t = if copy {
            let dir = p.tabs[i].dir.clone();
            Tab::new(self.id(), dir, &self.ctx)
        } else {
            let t = p.tabs.remove(i);
            if p.active > i || p.active == p.tabs.len() {
                p.active = p.active.saturating_sub(1);
            }
            t
        };
        let empty = self.panes[&from].tabs.is_empty();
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
}

/// Letting go where the files already are, or on one of them, does nothing.
fn worth_it(files: &[PathBuf], t: &Target) -> bool {
    !files.contains(&t.path) && (t.run || !files.iter().all(|f| f.parent() == Some(&t.path)))
}
