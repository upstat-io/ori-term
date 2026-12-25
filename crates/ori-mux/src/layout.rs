//! From a tree and a rectangle to rectangles on whole pixels.
//!
//! A pure function of its arguments, so resizing a window back and forth ends
//! where it began, and what is shown while dragging is what a drop produces.

use crate::floating::Floating;
use crate::tree::{Axis, Node, PaneId, Side, Split, SplitId, apportion};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl Size {
    pub(crate) fn along(self, axis: Axis) -> u32 {
        match axis {
            Axis::Row => self.width,
            Axis::Column => self.height,
        }
    }
}

impl Rect {
    pub fn right(self) -> i32 {
        self.x + self.width as i32
    }

    pub fn bottom(self) -> i32 {
        self.y + self.height as i32
    }

    pub fn contains(self, x: i32, y: i32) -> bool {
        (self.x..self.right()).contains(&x) && (self.y..self.bottom()).contains(&y)
    }

    pub(crate) fn start(self, axis: Axis) -> i32 {
        match axis {
            Axis::Row => self.x,
            Axis::Column => self.y,
        }
    }

    pub(crate) fn extent(self, axis: Axis) -> u32 {
        Size { width: self.width, height: self.height }.along(axis)
    }

    pub(crate) fn end(self, axis: Axis) -> i32 {
        self.start(axis) + self.extent(axis) as i32
    }

    /// This rectangle with another start and extent along one axis.
    pub(crate) fn span(self, axis: Axis, start: i32, extent: u32) -> Self {
        match axis {
            Axis::Row => Self { x: start, width: extent, ..self },
            Axis::Column => Self { y: start, height: extent, ..self },
        }
    }

    fn around(self, other: Self) -> Self {
        let (x, y) = (self.x.min(other.x), self.y.min(other.y));
        let (right, bottom) = (self.right().max(other.right()), self.bottom().max(other.bottom()));
        Self { x, y, width: (right - x) as u32, height: (bottom - y) as u32 }
    }
}

/// Where a tab's panes go and how they are measured, all in pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Frame {
    pub area: Rect,
    /// The thickness of a divider.
    pub divider: u32,
    /// Panes are not made smaller than this while there is room for all of them.
    pub smallest: Size,
    /// Panes get whole cells of this size, and the last pane of a split gets the
    /// pixels left over. One pixel by one turns this off.
    pub cell: Size,
    /// The part of a pane's width and height taken by its padding, both sides
    /// together, which holds no cells.
    pub inset: Size,
}

/// The gap after one child of a split.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct DividerId {
    pub split: SplitId,
    pub after: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Divider {
    pub id: DividerId,
    /// The axis it moves along: a divider in a row moves left and right.
    pub axis: Axis,
    pub rect: Rect,
}

/// Where the panes and dividers of a tab are, in pixels, and what floats over them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Layout {
    pub panes: Vec<(PaneId, Rect)>,
    pub dividers: Vec<Divider>,
    /// The one on top last.
    pub floats: Vec<Floating>,
}

/// How one split divides its extent. A child has `counts` units and its padding.
struct Cut {
    divider: u32,
    unit: u32,
    inset: u32,
    /// Pixels that make no whole unit. The last child has them.
    spare: u32,
    counts: Vec<u32>,
    least: Vec<u32>,
}

impl Cut {
    fn new(split: &Split, extent: u32, frame: &Frame) -> Self {
        let axis = split.axis();
        let count = split.parts().len() as u32;
        // In a space too small even for the dividers, they get thinner.
        let divider = frame.divider.min(extent / (count - 1));
        let room = extent - divider * (count - 1);
        let least: Vec<u32> = split.parts().iter().map(|(_, n)| frame.least(n, axis)).collect();
        let needed: u64 = least.iter().map(|&l| u64::from(l)).sum();
        let (unit, inset) = if needed <= u64::from(room) { (frame.cell.along(axis).max(1), frame.inset.along(axis)) } else { (1, 0) };
        let least: Vec<u32> = least.into_iter().map(|l| (l - inset) / unit).collect();
        let room = room - inset * count;
        let parts: Vec<_> = split.parts().iter().map(|p| p.0).zip(least.iter().copied()).collect();
        Self { divider, unit, inset, spare: room % unit, counts: apportion(room / unit, &parts), least }
    }

    /// The start and extent of every child.
    fn spans(&self, mut start: i32) -> impl Iterator<Item = (i32, u32)> {
        let last = self.counts.len() - 1;
        self.counts.iter().enumerate().map(move |(i, count)| {
            let extent = count * self.unit + self.inset + if i == last { self.spare } else { 0 };
            let span = (start, extent);
            start += (extent + self.divider) as i32;
            span
        })
    }
}

impl Frame {
    /// The least extent that gives every pane in a node its minimum, in whole
    /// cells and padding.
    fn least(&self, node: &Node, axis: Axis) -> u32 {
        match node {
            Node::Pane(_) => self.whole_cells(self.smallest.along(axis), axis),
            Node::Split(split) => {
                let each = split.parts().iter().map(|(_, n)| self.least(n, axis));
                if split.axis() == axis {
                    let gaps = self.divider * (split.parts().len() as u32 - 1);
                    self.whole_cells(each.sum::<u32>() + gaps, axis)
                } else {
                    each.max().unwrap_or(0)
                }
            }
        }
    }

    /// The least extent, no smaller than the one given, that has no cell cut off.
    fn whole_cells(&self, extent: u32, axis: Axis) -> u32 {
        let (cell, inset) = (self.cell.along(axis).max(1), self.inset.along(axis));
        extent.saturating_sub(inset).div_ceil(cell) * cell + inset
    }
}

impl Layout {
    pub fn new(root: &Node, frame: &Frame) -> Self {
        let mut layout = Self::default();
        layout.add(root, frame.area, frame);
        layout
    }

    fn add(&mut self, node: &Node, rect: Rect, frame: &Frame) {
        let split = match node {
            Node::Pane(pane) => return self.panes.push((pane.id, rect)),
            Node::Split(split) => split,
        };
        let axis = split.axis();
        let cut = Cut::new(split, rect.extent(axis), frame);
        for (after, (start, extent)) in cut.spans(rect.start(axis)).enumerate() {
            self.add(&split.parts()[after].1, rect.span(axis, start, extent), frame);
            if after + 1 < split.parts().len() {
                let rect = rect.span(axis, start + extent as i32, cut.divider);
                self.dividers.push(Divider { id: DividerId { split: split.id(), after }, axis, rect });
            }
        }
    }

    /// Every pane on show, the one on top last.
    pub fn shown(&self) -> impl Iterator<Item = (PaneId, Rect)> {
        self.panes.iter().chain(self.floats.iter().flat_map(|f| &f.layout.panes)).copied()
    }

    pub fn pane(&self, id: PaneId) -> Option<Rect> {
        self.shown().find(|p| p.0 == id).map(|p| p.1)
    }

    pub fn divider(&self, id: DividerId) -> Option<Rect> {
        self.dividers.iter().chain(self.floats.iter().flat_map(|f| &f.layout.dividers)).find(|d| d.id == id).map(|d| d.rect)
    }

    /// The float on top at a point.
    pub fn float_at(&self, x: i32, y: i32) -> Option<&Floating> {
        self.floats.iter().rfind(|f| f.rect.contains(x, y))
    }

    /// The rectangle around the given panes.
    pub fn around(&self, wanted: impl Fn(PaneId) -> bool) -> Option<Rect> {
        self.shown().filter(|p| wanted(p.0)).map(|p| p.1).reduce(Rect::around)
    }

    /// The pane across the given side of another. Where several touch that side,
    /// the one that comes first in `recent`, so that going there and back returns
    /// to the same pane.
    pub fn neighbour(&self, from: PaneId, side: Side, recent: &[PaneId]) -> Option<PaneId> {
        let (axis, across) = match side.axis() {
            Axis::Row => (Axis::Row, Axis::Column),
            Axis::Column => (Axis::Column, Axis::Row),
        };
        let here = self.pane(from)?;
        let gap = |r: Rect| if side.leads() { here.start(axis) - r.end(axis) } else { r.start(axis) - here.end(axis) };
        let faces = |r: Rect| r.start(across) < here.end(across) && here.start(across) < r.end(across);
        let rank = |id: PaneId| recent.iter().position(|r| *r == id).unwrap_or(usize::MAX);
        let beyond = self.panes.iter().filter(|(id, r)| *id != from && faces(*r) && gap(*r) >= 0);
        beyond.min_by_key(|(id, r)| (gap(*r), rank(*id))).map(|p| p.0)
    }
}

/// Moves a divider so that it starts at `to`, or as near as the minimums on both
/// sides of it allow. No other divider of the split moves. Gives `None` if there
/// is no such divider, and otherwise whether it moved.
pub(crate) fn move_divider(root: &mut Node, id: DividerId, to: i32, frame: &Frame) -> Option<bool> {
    let area = area_of(root, id.split, frame.area, frame)?;
    let split = root.split_mut(id.split)?;
    let axis = split.axis();
    let mut cut = Cut::new(split, area.extent(axis), frame);
    let (first, second) = (id.after, id.after.checked_add(1)?);
    let both = cut.counts.get(first)? + cut.counts.get(second)?;
    let start = cut.spans(area.start(axis)).nth(first)?.0;
    let wanted = i64::from(to) - i64::from(start) - i64::from(cut.inset);
    let wanted = ((wanted + i64::from(cut.unit / 2)).div_euclid(i64::from(cut.unit))).clamp(0, i64::from(both)) as u32;
    let most = both.saturating_sub(cut.least[second]);
    if most < cut.least[first] {
        return Some(false);
    }
    let count = wanted.clamp(cut.least[first], most);
    if count == cut.counts[first] {
        return Some(false);
    }
    cut.counts[first] = count;
    cut.counts[second] = both - count;
    // The sizes on the screen become the shares, those of the other children
    // too. One held at its minimum has a share that says less than its size, and
    // would otherwise move as its siblings change.
    split.set_shares(&cut.counts);
    Some(true)
}

fn area_of(node: &Node, id: SplitId, area: Rect, frame: &Frame) -> Option<Rect> {
    let Node::Split(split) = node else { return None };
    if split.id() == id {
        return Some(area);
    }
    let axis = split.axis();
    let spans = Cut::new(split, area.extent(axis), frame);
    split.parts().iter().zip(spans.spans(area.start(axis))).find_map(|((_, n), (start, extent))| area_of(n, id, area.span(axis, start, extent), frame))
}

/// The divider that a pane's size along an axis depends on most closely: the one
/// after it in the nearest split along that axis, or the one before if it is last.
pub(crate) fn divider_by(root: &Node, pane: PaneId, axis: Axis) -> Option<DividerId> {
    let Node::Split(split) = root else { return None };
    let index = split.parts().iter().position(|(_, n)| n.has_pane(pane))?;
    divider_by(&split.parts()[index].1, pane, axis)
        .or_else(|| (split.axis() == axis).then(|| DividerId { split: split.id(), after: index.min(split.parts().len() - 2) }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tree::{ContentId, Pane};

    fn pane(id: u64) -> Node {
        Node::Pane(Pane { id: PaneId(id), content: ContentId(id) })
    }

    fn join(id: u64, axis: Axis, children: Vec<Node>) -> Node {
        Node::join(SplitId(id), axis, children.into_iter().map(|n| (1, n)).collect())
    }

    fn frame(width: u32, height: u32) -> Frame {
        let one = Size { width: 1, height: 1 };
        Frame { area: Rect { x: 0, y: 36, width, height }, divider: 2, smallest: Size { width: 40, height: 20 }, cell: one, inset: Size::default() }
    }

    fn widths(root: &Node, frame: &Frame) -> Vec<u32> {
        Layout::new(root, frame).panes.iter().map(|p| p.1.width).collect()
    }

    /// Every pixel of a small area belongs to exactly one pane or divider.
    #[test]
    fn every_pixel_is_covered_once_at_any_size() {
        let column = join(11, Axis::Column, vec![pane(2), pane(3), join(12, Axis::Row, vec![pane(4), pane(5)])]);
        let root = join(10, Axis::Row, vec![pane(1), column, pane(6)]);
        for cell in [1, 7] {
            for width in 0..90 {
                for height in [0, 1, 2, 5, 31, 70] {
                    let frame = Frame { smallest: Size { width: 9, height: 9 }, cell: Size { width: cell, height: cell }, inset: Size { width: 3, height: 3 }, ..frame(width, height) };
                    let layout = Layout::new(&root, &frame);
                    let mut covered = vec![0u8; (width * height) as usize];
                    for rect in layout.panes.iter().map(|p| p.1).chain(layout.dividers.iter().map(|d| d.rect)) {
                        for y in rect.y..rect.bottom() {
                            for x in rect.x..rect.right() {
                                covered[((y - 36) as u32 * width + x as u32) as usize] += 1;
                            }
                        }
                    }
                    assert!(covered.iter().all(|c| *c == 1), "{width}x{height} in cells of {cell}");
                }
            }
        }
    }

    #[test]
    fn whole_cells_with_the_leftover_in_the_last_pane() {
        let row = join(10, Axis::Row, vec![pane(1), pane(2), pane(3)]);
        let frame = Frame { cell: Size { width: 9, height: 18 }, inset: Size { width: 20, height: 16 }, ..frame(1000, 600) };
        // 996 without the dividers: 104 cells, three paddings of 20.
        assert_eq!(widths(&row, &frame), [20 + 35 * 9, 20 + 34 * 9, 20 + 35 * 9]);
        let wider = Frame { area: Rect { width: 1008, ..frame.area }, ..frame };
        assert_eq!(widths(&row, &wider), [20 + 35 * 9, 20 + 34 * 9, 20 + 35 * 9 + 8]);
    }

    #[test]
    fn a_divider_moves_only_its_neighbours_and_stops_at_minimums() {
        let mut row = join(10, Axis::Row, vec![pane(1), pane(2), pane(3), pane(4)]);
        let frame = frame(406, 100);
        assert_eq!(widths(&row, &frame), [100; 4]);
        let id = |after| DividerId { split: SplitId(10), after };
        assert_eq!(move_divider(&mut row, id(1), 230, &frame), Some(true));
        assert_eq!(widths(&row, &frame), [100, 128, 72, 100]);
        assert_eq!(move_divider(&mut row, id(1), 9999, &frame), Some(true));
        assert_eq!(widths(&row, &frame), [100, 160, 40, 100]);
        assert_eq!(move_divider(&mut row, id(1), i32::MAX, &frame), Some(false));
        assert_eq!(move_divider(&mut row, id(2), i32::MIN, &frame), Some(false));
        assert_eq!(move_divider(&mut row, id(0), i32::MIN, &frame), Some(true));
        assert_eq!(widths(&row, &frame), [40, 220, 40, 100]);
        for after in [3, 4, usize::MAX] {
            assert_eq!(move_divider(&mut row, id(after), 10, &frame), None);
        }
    }

    #[test]
    fn dividers_are_found_from_the_nearest_split() {
        let column = join(11, Axis::Column, vec![pane(2), pane(3)]);
        let root = join(10, Axis::Row, vec![pane(1), column]);
        let find = |p, axis| divider_by(&root, PaneId(p), axis).map(|d| (d.split.0, d.after));
        assert_eq!(find(3, Axis::Column), Some((11, 0)));
        assert_eq!(find(3, Axis::Row), Some((10, 0)));
        assert_eq!(find(1, Axis::Column), None);
    }

    #[test]
    fn the_neighbour_used_last_wins() {
        let column = join(11, Axis::Column, vec![pane(2), pane(3)]);
        let layout = Layout::new(&join(10, Axis::Row, vec![pane(1), column]), &frame(400, 300));
        let go = |from, side, recent: &[u64]| layout.neighbour(PaneId(from), side, &recent.iter().map(|r| PaneId(*r)).collect::<Vec<_>>()).map(|p| p.0);
        assert_eq!(go(1, Side::Right, &[1, 3, 2]), Some(3));
        assert_eq!(go(1, Side::Right, &[1, 2, 3]), Some(2));
        assert_eq!(go(3, Side::Left, &[]), Some(1));
        assert_eq!(go(3, Side::Top, &[]), Some(2));
        assert_eq!(go(3, Side::Right, &[]), None);
    }
}
