//! Tabs whose panes somebody else lays out, in cells.
//!
//! Shares of a tab would come out a cell more or less than what they were made of. So a tab
//! keeps the sizes it was given, and its panes get exactly those, wherever there is room.

use crate::floating::{Float, FloatId, Floating, Room};
use crate::layout::{Divider, DividerId, Frame, Layout, Rect};
use crate::session::{Change, Part, Refusal, Session, Tab, TabId};
use crate::tree::{Axis, ContentId, Node, Pane, PaneId, SplitId};

/// Panes and how large each is. Between neighbours there is one more cell, as whoever lays them
/// out draws a line there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cells {
    Pane { content: ContentId, columns: u16, rows: u16 },
    Split { axis: Axis, parts: Vec<Self> },
}

/// All of what somebody else says of a tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Given {
    pub root: Cells,
    /// What stands over it: the column and row where it begins, and its columns and rows.
    pub floats: Vec<(ContentId, [u16; 4])>,
    /// What has all of the tab for now.
    pub zoomed: Option<ContentId>,
}

/// The sizes of the panes of a tab, and where those begin that stand over it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct Sizes(Vec<(PaneId, [u16; 4])>);

impl Sizes {
    fn of(&self, pane: PaneId) -> [u16; 4] {
        self.0.iter().find(|s| s.0 == pane).map_or([0, 0, 1, 1], |s| s.1)
    }

    fn cells(&self, pane: PaneId, axis: Axis) -> u32 {
        let [.., columns, rows] = self.of(pane);
        u32::from(if axis == Axis::Row { columns } else { rows })
    }

    /// The pixels that a node takes.
    fn needs(&self, node: &Node, axis: Axis, frame: &Frame) -> u32 {
        match node {
            Node::Pane(pane) => self.cells(pane.id, axis) * frame.cell.along(axis) + frame.inset.along(axis),
            Node::Split(split) => {
                let each = split.parts().iter().map(|(_, n)| self.needs(n, axis, frame));
                if split.axis() == axis { each.sum::<u32>() + frame.divider * (split.parts().len() as u32 - 1) } else { each.max().unwrap_or(0) }
            }
        }
    }

    pub(crate) fn layout(&self, root: &Node, floats: &[Float], frame: &Frame) -> Layout {
        let mut layout = Layout::default();
        self.add(root, frame.area, frame, &mut layout);
        layout.floats = floats.iter().filter(|f| !f.hidden).map(|f| self.floating(f, frame)).collect();
        layout
    }

    /// The last of a row gets what is left, and the first ones all they need while there is room.
    fn add(&self, node: &Node, rect: Rect, frame: &Frame, layout: &mut Layout) {
        let split = match node {
            Node::Pane(pane) => return layout.panes.push((pane.id, rect)),
            Node::Split(split) => split,
        };
        let axis = split.axis();
        let (mut at, mut left) = (rect.start(axis), rect.extent(axis));
        for (after, (_, part)) in split.parts().iter().enumerate() {
            let last = after + 1 == split.parts().len();
            let extent = if last { left } else { self.needs(part, axis, frame).min(left) };
            self.add(part, rect.span(axis, at, extent), frame, layout);
            (at, left) = (at + extent as i32, left - extent);
            if !last {
                let thick = frame.divider.min(left);
                layout.dividers.push(Divider { id: DividerId { split: split.id(), after }, axis, rect: rect.span(axis, at, thick) });
                (at, left) = (at + thick as i32, left - thick);
            }
        }
    }

    fn floating(&self, float: &Float, frame: &Frame) -> Floating {
        let pane = float.root.panes()[0].id;
        let [column, row, ..] = self.of(pane);
        let along = |axis: Axis, before: u16| {
            let (first, all) = (frame.area.start(axis), frame.area.extent(axis));
            let extent = (self.needs(&float.root, axis, frame) + 2 * frame.divider).min(all);
            // It stays within the tab, though it may be wider here than where it was laid out.
            (first + (u32::from(before) * frame.cell.along(axis)).min(all - extent) as i32, extent)
        };
        let ((x, width), (y, height)) = (along(Axis::Row, column), along(Axis::Column, row));
        let rect = Rect { x, y, width, height };
        let edge = frame.divider;
        let area = Rect { x: x + edge as i32, y: y + edge as i32, width: width.saturating_sub(2 * edge), height: height.saturating_sub(2 * edge) };
        Floating { id: float.id, rect, layout: Layout { panes: vec![(pane, area)], ..Layout::default() } }
    }
}

/// How many pixels a node takes at most beyond one cell for each that the other side counts,
/// however those are shared out. That is less than nothing where a line is thinner than a cell.
fn beyond(node: &Node, axis: Axis, frame: &Frame) -> i64 {
    let inset = i64::from(frame.inset.along(axis));
    match node {
        Node::Pane(_) => inset,
        Node::Split(split) => {
            let each = split.parts().iter().map(|(_, n)| beyond(n, axis, frame));
            if split.axis() == axis {
                each.sum::<i64>() + (split.parts().len() as i64 - 1) * (i64::from(frame.divider) - i64::from(frame.cell.along(axis)))
            } else {
                each.max().unwrap_or(inset)
            }
        }
    }
}

impl Tab {
    /// The columns and rows that there is room for, as somebody counts them who keeps a cell
    /// between neighbours. It depends on how the panes are arranged and not on their sizes, so
    /// that to ask for it and to be given it ends there.
    pub fn room(&self, frame: &Frame) -> (u16, u16) {
        let along = |axis: Axis| {
            // One that is zoomed has to fit as well.
            let beyond = beyond(&self.root, axis, frame).max(i64::from(frame.inset.along(axis)));
            let cells = (i64::from(frame.area.extent(axis)) - beyond) / i64::from(frame.cell.along(axis).max(1));
            cells.clamp(1, 10_000) as u16
        };
        (along(Axis::Row), along(Axis::Column))
    }

    /// The columns and rows that a pane was given, if somebody else lays this tab out. They hold
    /// whatever room it has here.
    pub fn given(&self, pane: PaneId) -> Option<(u16, u16)> {
        let sizes = self.sizes.as_ref()?;
        let whole = |s: &(PaneId, [u16; 4])| (s.1[2], s.1[3]);
        if self.is_zoomed() && pane == self.focused() && self.root.has_pane(pane) {
            return Some((self.across(sizes, Axis::Row), self.across(sizes, Axis::Column)));
        }
        sizes.0.iter().find(|s| s.0 == pane).map(whole)
    }

    pub fn is_given(&self) -> bool {
        self.sizes.is_some()
    }

    /// The cells of the whole tab, with those between neighbours.
    fn across(&self, sizes: &Sizes, axis: Axis) -> u16 {
        fn of(node: &Node, sizes: &Sizes, axis: Axis) -> u32 {
            match node {
                Node::Pane(pane) => sizes.cells(pane.id, axis),
                Node::Split(split) => {
                    let each = split.parts().iter().map(|(_, n)| of(n, sizes, axis));
                    if split.axis() == axis { each.sum::<u32>() + split.parts().len() as u32 - 1 } else { each.max().unwrap_or(1) }
                }
            }
        }
        of(&self.root, sizes, axis).min(10_000) as u16
    }

    /// What to ask for so that a divider starts at `to`: a pane and its cells along the way that
    /// the divider moves. None where no pane has its size from that divider alone.
    pub fn moved_divider(&self, id: DividerId, to: i32, frame: &Frame) -> Option<(PaneId, Axis, u16)> {
        let sizes = self.sizes.as_ref()?;
        let split = self.root.split(id.split)?;
        let axis = split.axis();
        let before = &split.parts().get(id.after)?.1;
        split.parts().get(id.after + 1)?;
        let pane = lone(before, axis)?;
        let now = self.layout(frame).divider(id)?.start(axis);
        let cell = i64::from(frame.cell.along(axis).max(1));
        let by = (i64::from(to) - i64::from(now) + cell / 2).div_euclid(cell);
        let is = i64::from(sizes.cells(pane, axis));
        let cells = (is + by).clamp(1, 10_000);
        (cells != is).then_some((pane, axis, cells as u16))
    }
}

/// A pane as long as the node it is in, with no split along the axis around it there.
fn lone(node: &Node, axis: Axis) -> Option<PaneId> {
    match node {
        Node::Pane(pane) => Some(pane.id),
        Node::Split(split) if split.axis() != axis => split.parts().iter().find_map(|(_, n)| lone(n, axis)),
        Node::Split(_) => None,
    }
}

impl Session {
    /// Arranges a tab as somebody else says. Panes whose content is there already stay the same
    /// ones, others come, and those that are not named go.
    pub fn give(&mut self, id: TabId, given: &Given) -> Result<Change, Refusal> {
        let mut next = self.clone();
        let old = next.tab(id).ok_or(Refusal::NoSuchPart)?.clone();
        let known = old.panes();
        let mut sizes = Vec::new();
        let mut pane = |next: &mut Self, content: ContentId, size: [u16; 4]| {
            let id = known.iter().find(|p| p.content == content).map_or_else(|| PaneId(next.fresh_id()), |p| p.id);
            sizes.push((id, size));
            Node::Pane(Pane { id, content })
        };
        let mut root = built(&mut next, &given.root, &mut pane);
        if old.root.same_shape(&root) {
            // The dividers stay the same ones, as one of them may be held right now.
            root = with_weights(old.root.clone(), &root);
        }
        let mut floats = Vec::new();
        for (content, place) in &given.floats {
            let root = pane(&mut next, *content, *place);
            let was = old.floats.iter().find(|f| f.root == root);
            let id = was.map_or_else(|| FloatId(next.fresh_id()), |f| f.id);
            floats.push(Float { id, root, room: Room::default(), hidden: false, full: false, name: None });
        }
        // The one on top stays there.
        floats.sort_by_key(|f| old.floats.iter().position(|o| o.id == f.id).unwrap_or(usize::MAX));
        let all: Vec<_> = sizes.iter().map(|s| s.0).collect();
        let mut recent: Vec<_> = old.recent.iter().copied().filter(|p| all.contains(p)).collect();
        let new: Vec<_> = all.iter().copied().filter(|p| !recent.contains(p)).collect();
        recent.extend(new);
        let zoomed = given.zoomed.and_then(|z| root.panes().iter().find(|p| p.content == z).map(|p| p.id));
        if let Some(at) = recent.iter().position(|p| Some(*p) == zoomed) {
            recent[..=at].rotate_right(1);
        }
        let tab = next.holding(Part::Tab(id)).ok_or(Refusal::NoSuchPart)?;
        (tab.root, tab.floats, tab.recent, tab.zoomed) = (root, floats, recent, zoomed.is_some());
        tab.sizes = Some(Sizes(sizes));
        tab.settle();
        self.commit(next)
    }

    /// Lets the tab a part is in be arranged here again.
    pub fn take_back(&mut self, part: Part) -> Result<(), Refusal> {
        self.holding(part).ok_or(Refusal::NoSuchPart)?.sizes = None;
        Ok(())
    }
}

type Made<'a> = dyn FnMut(&mut Session, ContentId, [u16; 4]) -> Node + 'a;

fn built(session: &mut Session, cells: &Cells, pane: &mut Made) -> Node {
    match cells {
        Cells::Pane { content, columns, rows } => pane(session, *content, [0, 0, *columns, *rows]),
        Cells::Split { axis, parts } => {
            let children = parts.iter().map(|p| (long(p, *axis), built(session, p, pane))).collect();
            let id = SplitId(session.fresh_id());
            Node::join(id, *axis, children)
        }
    }
}

fn long(cells: &Cells, along: Axis) -> u32 {
    match cells {
        Cells::Pane { columns, rows, .. } => u32::from(if along == Axis::Row { *columns } else { *rows }),
        Cells::Split { axis, parts } if *axis == along => parts.iter().map(|p| long(p, along)).sum::<u32>() + parts.len() as u32 - 1,
        Cells::Split { parts, .. } => parts.iter().map(|p| long(p, along)).max().unwrap_or(1),
    }
}

/// A tree with the shares of another that has the same shape.
fn with_weights(mut node: Node, like: &Node) -> Node {
    fn shares(node: &Node, into: &mut Vec<Vec<u32>>) {
        if let Node::Split(split) = node {
            into.push(split.parts().iter().map(|p| p.0).collect());
            split.parts().iter().for_each(|p| shares(&p.1, into));
        }
    }
    let mut all = Vec::new();
    shares(like, &mut all);
    let mut all = all.into_iter();
    node.splits_mut(&mut |split| split.set_shares(&all.next().unwrap_or_default()));
    node
}
