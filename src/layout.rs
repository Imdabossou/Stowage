//! How the panes divide up the window: a tree of splits with a pane at the end of each branch.

use eframe::egui::{self, CursorIcon, Pos2, Rect, Sense, vec2};

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Node {
    Pane(u64),
    Split { beside: bool, share: f32, a: Box<Node>, b: Box<Node> },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Middle,
    Left,
    Right,
    Top,
    Bottom,
}

impl Zone {
    /// Which part of a pane the pointer is over. The outer quarters split it.
    pub fn at(r: Rect, p: Pos2) -> Zone {
        let (x, y) = ((p.x - r.left()) / r.width(), (p.y - r.top()) / r.height());
        let (d, zone) = [(x, Zone::Left), (1.0 - x, Zone::Right), (y, Zone::Top), (1.0 - y, Zone::Bottom)]
            .into_iter()
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .unwrap();
        if d < 0.25 { zone } else { Zone::Middle }
    }

    pub fn part(self, r: Rect) -> Rect {
        let c = r.center();
        match self {
            Zone::Middle => r,
            Zone::Left => r.with_max_x(c.x),
            Zone::Right => r.with_min_x(c.x),
            Zone::Top => r.with_max_y(c.y),
            Zone::Bottom => r.with_min_y(c.y),
        }
    }
}

const GAP: f32 = 6.0;

impl Node {
    pub fn panes(&self) -> Vec<u64> {
        match self {
            Node::Pane(id) => vec![*id],
            Node::Split { a, b, .. } => [a.panes(), b.panes()].concat(),
        }
    }

    pub fn split(&mut self, at: u64, new: u64, zone: Zone) {
        match self {
            Node::Pane(id) if *id == at => {
                let (old, new) = (Box::new(Node::Pane(at)), Box::new(Node::Pane(new)));
                let beside = matches!(zone, Zone::Left | Zone::Right);
                let (a, b) = if matches!(zone, Zone::Left | Zone::Top) { (new, old) } else { (old, new) };
                *self = Node::Split { beside, share: 0.5, a, b };
            }
            Node::Pane(_) => {}
            Node::Split { a, b, .. } => {
                a.split(at, new, zone);
                b.split(at, new, zone);
            }
        }
    }

    /// Takes a pane out and gives its space to its neighbour. The last pane stays.
    pub fn remove(&mut self, id: u64) {
        if let Node::Split { a, b, .. } = self {
            if **a == Node::Pane(id) {
                *self = (**b).clone();
            } else if **b == Node::Pane(id) {
                *self = (**a).clone();
            } else {
                a.remove(id);
                b.remove(id);
            }
        }
    }

    /// Works out where each pane goes, and lets the gaps between them be dragged.
    pub fn place(&mut self, ui: &egui::Ui, rect: Rect, id: egui::Id, out: &mut Vec<(u64, Rect)>) {
        match self {
            Node::Pane(p) => out.push((*p, rect)),
            Node::Split { beside, share, a, b } => {
                let (start, length) = if *beside { (rect.left(), rect.width()) } else { (rect.top(), rect.height()) };
                let at = start + length * *share;
                let handle = if *beside {
                    Rect::from_center_size(egui::pos2(at, rect.center().y), vec2(GAP, rect.height()))
                } else {
                    Rect::from_center_size(egui::pos2(rect.center().x, at), vec2(rect.width(), GAP))
                };
                let r = ui.interact(handle, id, Sense::drag());
                if r.hovered() || r.dragged() {
                    ui.ctx().set_cursor_icon(if *beside { CursorIcon::ResizeHorizontal } else { CursorIcon::ResizeVertical });
                }
                if let (true, Some(p)) = (r.dragged(), r.interact_pointer_pos()) {
                    *share = ((if *beside { p.x } else { p.y } - start) / length).clamp(0.15, 0.85);
                }
                let (ra, rb) = if *beside {
                    (rect.with_max_x(handle.left()), rect.with_min_x(handle.right()))
                } else {
                    (rect.with_max_y(handle.top()), rect.with_min_y(handle.bottom()))
                };
                a.place(ui, ra, id.with("a"), out);
                b.place(ui, rb, id.with("b"), out);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_and_remove() {
        let mut n = Node::Pane(1);
        n.split(1, 2, Zone::Left);
        n.split(1, 3, Zone::Bottom);
        assert_eq!(n.panes(), [2, 1, 3]);
        n.remove(1);
        assert_eq!(n.panes(), [2, 3]);
        n.remove(2);
        n.remove(3);
        assert_eq!(n, Node::Pane(3));
    }

    #[test]
    fn zones() {
        let r = Rect::from_min_size(Pos2::ZERO, vec2(100.0, 100.0));
        assert_eq!(Zone::at(r, egui::pos2(50.0, 50.0)), Zone::Middle);
        assert_eq!(Zone::at(r, egui::pos2(5.0, 50.0)), Zone::Left);
        assert_eq!(Zone::at(r, egui::pos2(50.0, 95.0)), Zone::Bottom);
    }
}
