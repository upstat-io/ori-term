//! Splits that stand over a tab, and where.

use crate::layout::{Frame, Layout, Rect};
use crate::tree::{Axis, Node, PaneId, Side};

/// Never given to another in the same session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FloatId(pub u64);

/// All of an extent. A power of two, so that a share is the same once written down.
const FULL: u32 = 1 << 30;

/// Along one axis: how much of the tab it takes, and how much of what that leaves is
/// before it. So what is in the middle, or at an edge, is there at any size of the tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Stretch {
    share: u32,
    before: u32,
}

impl Stretch {
    fn new(share: f64, before: f64) -> Self {
        let part = |of: f64| (of.clamp(0.0, 1.0) * f64::from(FULL)).round() as u32;
        Self { share: part(share), before: part(before) }
    }

    /// The start and extent in a frame.
    fn span(self, axis: Axis, frame: &Frame) -> (i32, u32) {
        let (all, start) = (frame.area.extent(axis), frame.area.start(axis));
        let extent = whole(axis, frame, of(all, self.share)).min(all);
        (start + of(all - extent, self.before) as i32, extent)
    }

    /// The stretch that has this span, as near as whole cells and the tab allow. What
    /// stays as it is keeps its exact share.
    fn moved(self, axis: Axis, frame: &Frame, start: i32, extent: u32) -> Self {
        let (all, first) = (frame.area.extent(axis), frame.area.start(axis));
        let now = self.span(axis, frame);
        let share = if extent == now.1 { self.share } else { part(extent, all) };
        let next = Self { share, ..self };
        let left = all - next.span(axis, frame).1;
        let start = i64::from(start).clamp(i64::from(first), i64::from(first) + i64::from(left)) as i32;
        if next.span(axis, frame).0 == start { next } else { Self { before: part((start - first) as u32, left), ..next } }
    }
}

fn of(all: u32, share: u32) -> u32 {
    ((u64::from(all) * u64::from(share) + u64::from(FULL / 2)) / u64::from(FULL)) as u32
}

fn part(some: u32, all: u32) -> u32 {
    let all = u64::from(all.max(1));
    ((u64::from(some) * u64::from(FULL) + all / 2) / all).min(u64::from(FULL)) as u32
}

/// The largest extent within the one given that cuts no cell, but room for a pane.
fn whole(axis: Axis, frame: &Frame, extent: u32) -> u32 {
    let around = frame.inset.along(axis) + 2 * frame.divider;
    let cell = frame.cell.along(axis).max(1);
    let least = frame.smallest.along(axis).saturating_sub(frame.inset.along(axis)).div_ceil(cell).max(1);
    (extent.saturating_sub(around) / cell).max(least) * cell + around
}

/// Where a float stands in its tab, as shares of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Room {
    across: Stretch,
    down: Stretch,
}

impl Default for Room {
    fn default() -> Self {
        Self::centred(0.8, 0.8)
    }
}

impl Room {
    /// The size as shares of the tab, and how much of the rest is before it, all from
    /// nothing to one.
    pub fn new(size: (f64, f64), at: (f64, f64)) -> Self {
        Self { across: Stretch::new(size.0, at.0), down: Stretch::new(size.1, at.1) }
    }

    pub fn centred(width: f64, height: f64) -> Self {
        Self::new((width, height), (0.5, 0.5))
    }

    pub fn size(self) -> (f64, f64) {
        (share(self.across.share), share(self.down.share))
    }

    pub fn at(self) -> (f64, f64) {
        (share(self.across.before), share(self.down.before))
    }

    /// With its edge, which is as wide as a divider.
    pub fn rect(self, frame: &Frame) -> Rect {
        let ((x, width), (y, height)) = (self.across.span(Axis::Row, frame), self.down.span(Axis::Column, frame));
        Rect { x, y, width, height }
    }

    pub(crate) fn moved(self, x: i32, y: i32, frame: &Frame) -> Self {
        let now = self.rect(frame);
        Self { across: self.across.moved(Axis::Row, frame, x, now.width), down: self.down.moved(Axis::Column, frame, y, now.height) }
    }

    /// Brings one edge to a place, or as near as may be. The other three stay.
    pub(crate) fn stretched(self, side: Side, to: i32, frame: &Frame) -> Self {
        let (axis, now) = (side.axis(), self.rect(frame));
        let (first, last) = (now.start(axis), now.end(axis));
        let (from, until) = (frame.area.start(axis), frame.area.end(axis));
        let least = i64::from(whole(axis, frame, 0));
        let extent = if side.leads() { i64::from(last) - i64::from(to.max(from)) } else { i64::from(to.min(until)) - i64::from(first) };
        if extent < least && now.extent(axis) <= least as u32 {
            return self;
        }
        // Cells are whole, so the edge that is moved gives way and not the one across.
        let extent = whole(axis, frame, extent.max(0) as u32).min(frame.area.extent(axis));
        let start = if side.leads() { last - extent as i32 } else { first };
        let mut next = self;
        let stretch = if axis == Axis::Row { &mut next.across } else { &mut next.down };
        *stretch = stretch.moved(axis, frame, start, extent);
        next
    }
}

fn share(part: u32) -> f64 {
    f64::from(part) / f64::from(FULL)
}

/// Panes over those that fill a tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Float {
    pub(crate) id: FloatId,
    pub(crate) root: Node,
    pub(crate) room: Room,
    pub(crate) hidden: bool,
    /// Whether it fills the tab while it has the keyboard.
    pub(crate) full: bool,
    /// What it is asked for by, if it is one of several with a purpose.
    pub(crate) name: Option<String>,
}

/// A float on show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Floating {
    pub id: FloatId,
    /// With its edge.
    pub rect: Rect,
    pub layout: Layout,
}

impl Float {
    pub fn id(&self) -> FloatId {
        self.id
    }

    pub fn root(&self) -> &Node {
        &self.root
    }

    pub fn room(&self) -> Room {
        self.room
    }

    /// Its programs go on.
    pub fn is_hidden(&self) -> bool {
        self.hidden
    }

    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    pub(crate) fn has(&self, pane: PaneId) -> bool {
        self.root.has_pane(pane)
    }

    /// The frame its own panes are laid out in.
    pub(crate) fn frame(&self, frame: &Frame) -> Frame {
        let (rect, edge) = (self.room.rect(frame), frame.divider);
        let within = |extent: u32| extent.saturating_sub(2 * edge);
        Frame { area: Rect { x: rect.x + edge as i32, y: rect.y + edge as i32, width: within(rect.width), height: within(rect.height) }, ..*frame }
    }

    pub(crate) fn floating(&self, frame: &Frame) -> Floating {
        Floating { id: self.id, rect: self.room.rect(frame), layout: Layout::new(&self.root, &self.frame(frame)) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::Size;

    fn frame(width: u32, height: u32) -> Frame {
        Frame { area: Rect { x: 5, y: 36, width, height }, divider: 2, smallest: Size { width: 40, height: 40 }, cell: Size { width: 9, height: 18 }, inset: Size { width: 20, height: 16 } }
    }

    #[test]
    fn the_middle_stays_the_middle_and_cells_stay_whole() {
        for width in (0..3000).step_by(7) {
            let frame = frame(width, width / 2);
            for share in [0.0, 0.1, 0.5, 0.8, 1.0] {
                let rect = Room::centred(share, share).rect(&frame);
                let (before, after) = (rect.x - frame.area.x, frame.area.right() - rect.right());
                assert!(before >= 0 && after >= 0 && (before - after).abs() <= 1, "{rect:?} in {frame:?}");
                assert!(rect.width == width || (rect.width - 24).is_multiple_of(9), "a cell is cut");
            }
        }
    }

    #[test]
    fn nothing_changes_unless_an_edge_moves() {
        let frame = frame(1217, 803);
        let room = Room::new((0.6137, 0.4291), (0.3333, 0.7777));
        let rect = room.rect(&frame);
        assert_eq!(room.moved(rect.x, rect.y, &frame), room);
        for (side, at) in [(Side::Left, rect.x), (Side::Right, rect.right()), (Side::Top, rect.y), (Side::Bottom, rect.bottom())] {
            assert_eq!(room.stretched(side, at, &frame), room, "{side:?}");
        }
    }

    #[test]
    fn one_edge_moves_and_the_others_stay() {
        let frame = frame(1217, 803);
        let room = Room::centred(0.5, 0.5);
        let before = room.rect(&frame);
        for side in Side::ALL {
            for to in [i32::MIN, -50, 5, 36, 400, 611, 900, 1222, 5000, i32::MAX] {
                let after = room.stretched(side, to, &frame).rect(&frame);
                assert!(after.x >= 5 && after.y >= 36 && after.right() <= 1222 && after.bottom() <= 839, "{side:?} to {to} is outside");
                let edges = |r: Rect| [(Side::Left, r.x), (Side::Right, r.right()), (Side::Top, r.y), (Side::Bottom, r.bottom())];
                for (was, is) in edges(before).into_iter().zip(edges(after)) {
                    assert!(was == is || was.0 == side, "{side:?} to {to} moved {:?}", was.0);
                }
            }
        }
        let moved = room.moved(-9, 9999, &frame).rect(&frame);
        assert_eq!((moved.x, moved.bottom(), moved.width, moved.height), (5, 839, before.width, before.height));
    }
}
