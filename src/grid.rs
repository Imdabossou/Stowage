//! Where each item goes in a list, a grid of icons or a set of columns. Only sums, no drawing.

use crate::config::Mode;
use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

pub const HEAD: f32 = 34.0;
const COLUMN: f32 = 240.0;

/// A run of items under one heading. Without a title it has no heading.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Section {
    pub title: String,
    pub start: usize,
    pub len: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
}

#[derive(Clone, Debug, Default)]
pub struct Grid {
    pub cell: Vec2,
    /// Items side by side, or on top of each other when filling columns.
    pub per_line: usize,
    /// Columns that fill downwards and scroll sideways.
    pub across: bool,
    /// Sections and where each one starts.
    blocks: Vec<(f32, Section)>,
    pub size: Vec2,
    count: usize,
    page: usize,
}

impl Grid {
    pub fn new(mode: Mode, room: Vec2, row: f32, zoom: f32, sections: &[Section], count: usize) -> Grid {
        let across = mode == Mode::Columns;
        let (cell, per_line) = match mode {
            Mode::List | Mode::Tree => (vec2(room.x, row), 1),
            Mode::Columns => (vec2(COLUMN.min(room.x), row), ((room.y / row) as usize).max(1)),
            Mode::Grid => {
                let n = ((room.x / (zoom + 28.0)) as usize).max(1);
                (vec2(room.x / n as f32, zoom + 46.0), n)
            }
        };
        let lines = |n: usize| n.div_ceil(per_line) as f32;
        let whole = [Section { title: String::new(), start: 0, len: count }];
        let mut blocks = vec![];
        let mut y = 0.0;
        for s in if across || sections.is_empty() { &whole } else { sections } {
            y += if s.title.is_empty() { 0.0 } else { HEAD };
            blocks.push((y, s.clone()));
            y += if across { 0.0 } else { lines(s.len) * cell.y };
        }
        let size = if across { vec2(lines(count) * cell.x, room.y) } else { vec2(room.x, y) };
        let page = if across { per_line } else { ((room.y / cell.y) as usize).max(2) - 1 };
        Grid { cell, per_line, across, blocks, size, count, page }
    }

    fn block(&self, i: usize) -> &(f32, Section) {
        &self.blocks[self.blocks.partition_point(|(_, s)| s.start <= i).saturating_sub(1)]
    }

    pub fn rect(&self, i: usize) -> Rect {
        let (top, s) = self.block(i);
        let (line, place) = ((i - s.start) / self.per_line, (i - s.start) % self.per_line);
        let at: Pos2 = if self.across {
            pos2(line as f32 * self.cell.x, place as f32 * self.cell.y)
        } else {
            pos2(place as f32 * self.cell.x, top + line as f32 * self.cell.y)
        };
        Rect::from_min_size(at, self.cell)
    }

    /// The items in view: whole lines, so a few may stick out.
    pub fn seen(&self, view: Rect) -> Vec<usize> {
        let mut out = vec![];
        for (top, s) in &self.blocks {
            let (from, to, step) =
                if self.across { (view.left(), view.right(), self.cell.x) } else { (view.top() - top, view.bottom() - top, self.cell.y) };
            let (a, b) = ((from / step).floor().max(0.0) as usize * self.per_line, (to / step).ceil().max(0.0) as usize * self.per_line);
            if a < b.min(s.len) {
                out.extend(s.start + a..s.start + b.min(s.len));
            }
        }
        out
    }

    pub fn heads(&self) -> impl Iterator<Item = (f32, &Section)> {
        self.blocks.iter().filter(|(_, s)| !s.title.is_empty()).map(|(y, s)| (y - HEAD, s))
    }

    /// Everything a rectangle drawn with the mouse touches.
    pub fn touched(&self, r: Rect) -> Vec<usize> {
        self.seen(r).into_iter().filter(|&i| self.rect(i).shrink(4.0).intersects(r)).collect()
    }

    /// Which item an arrow key leads to.
    pub fn step(&self, i: usize, way: Way) -> usize {
        let Some(last) = self.count.checked_sub(1) else { return 0 };
        let (line, one) = (self.per_line, 1);
        let way = match (self.across, way) {
            (true, Way::Up) => Way::Left,
            (true, Way::Down) => Way::Right,
            (true, Way::Left) => Way::Up,
            (true, Way::Right) => Way::Down,
            (_, w) => w,
        };
        match way {
            Way::Left => i.saturating_sub(one),
            Way::Right => (i + one).min(last),
            Way::PageUp if self.across => i.saturating_sub(self.page),
            Way::PageDown if self.across => (i + self.page).min(last),
            Way::PageUp => (0..self.page).fold(i, |i, _| self.step(i, Way::Up)),
            Way::PageDown => (0..self.page).fold(i, |i, _| self.step(i, Way::Down)),
            Way::Down if self.across => (i + line).min(last),
            Way::Up if self.across => i.checked_sub(line).unwrap_or(i),
            Way::Down => {
                let (_, s) = self.block(i);
                let (at, end) = (i - s.start, s.start + s.len);
                if i + line < end {
                    i + line
                } else if at / line < (s.len - 1) / line {
                    end - 1
                } else if end <= last {
                    // Into the next section, keeping the column.
                    let (_, next) = self.block(end);
                    end + (at % line).min(next.len - 1)
                } else if line == 1 {
                    last
                } else {
                    i
                }
            }
            Way::Up => {
                let (_, s) = self.block(i);
                let at = i - s.start;
                if at >= line {
                    i - line
                } else if s.start > 0 {
                    let (_, before) = self.block(s.start - 1);
                    let bottom = (before.len - 1) / line * line;
                    before.start + (bottom + at).min(before.len - 1)
                } else {
                    i
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sections(lens: &[usize]) -> Vec<Section> {
        let mut start = 0;
        lens.iter()
            .map(|&len| {
                start += len;
                Section { title: "x".into(), start: start - len, len }
            })
            .collect()
    }

    #[test]
    fn a_grid_places_finds_and_steps() {
        // Four across, with a section of 6 and one of 3.
        let g = Grid::new(Mode::Grid, vec2(400.0, 300.0), 25.0, 64.0, &sections(&[6, 3]), 9);
        assert_eq!((g.per_line, g.cell), (4, vec2(100.0, 110.0)));
        assert_eq!(g.rect(5).min, pos2(100.0, HEAD + 110.0));
        assert_eq!(g.rect(6).min, pos2(0.0, HEAD * 2.0 + 220.0));
        assert_eq!(g.size.y, HEAD * 2.0 + 330.0);
        let down: Vec<_> = [0, 3, 5, 6].map(|i| g.step(i, Way::Down)).into();
        assert_eq!(down, [4, 5, 7, 6]);
        let up: Vec<_> = [8, 6, 4, 2].map(|i| g.step(i, Way::Up)).into();
        assert_eq!(up, [5, 4, 0, 2]);
        assert_eq!(g.seen(Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 100.0))), [0, 1, 2, 3]);
        assert_eq!(g.touched(Rect::from_min_max(pos2(97.0, 120.0), pos2(150.0, 160.0))), [1, 5]);
    }

    #[test]
    fn lists_and_columns() {
        let l = Grid::new(Mode::List, vec2(300.0, 100.0), 25.0, 64.0, &[], 100_000);
        assert_eq!((l.rect(99_999).bottom(), l.step(0, Way::PageDown), l.step(99_999, Way::Down)), (2_500_000.0, 3, 99_999));
        assert_eq!(l.seen(Rect::from_min_size(pos2(0.0, 2_499_990.0), vec2(300.0, 100.0))), [99_999]);
        let c = Grid::new(Mode::Columns, vec2(500.0, 100.0), 25.0, 64.0, &sections(&[10]), 10);
        assert_eq!((c.per_line, c.size.x, c.rect(5).min), (4, 720.0, pos2(240.0, 25.0)));
        assert_eq!([c.step(1, Way::Down), c.step(1, Way::Right), c.step(7, Way::Right), c.step(1, Way::Left)], [2, 5, 9, 1]);
        for mode in [Mode::List, Mode::Grid, Mode::Columns] {
            let g = Grid::new(mode, vec2(10.0, 10.0), 25.0, 64.0, &[], 0);
            assert!(g.seen(Rect::EVERYTHING).is_empty() && g.step(0, Way::Down) == 0);
        }
    }
}
