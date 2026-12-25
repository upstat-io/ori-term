//! The panes of a tab put in order at one word: side by side, one above the other, one
//! large and the others beside it, or as a grid.

use crate::session::{Change, Part, Refusal, Session, Tab, TabId};
use crate::tree::{Axis, Node, Pane, PaneId, Side, SplitId, WHOLE};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Arrangement {
    /// Side by side.
    Columns,
    /// One above the other.
    Rows,
    /// One pane along a side, the others share the rest.
    Main(Side),
    /// Rows of the same number. The last has fewer if they do not come out even.
    Grid,
}

/// The pane that is large while the others share the rest.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Large {
    pub pane: PaneId,
    side: Side,
    share: u32,
}

/// The large pane of a tree, if one side of the tree is one pane and all others are on the
/// other. Of two panes it is the one at the side that is asked for, and one alone will be.
fn large(root: &Node, side: Side) -> Option<Large> {
    let split = match root {
        Node::Pane(pane) => return Some(Large { pane: pane.id, side, share: WHOLE / 2 }),
        Node::Split(split) => split,
    };
    let [(first, a), (second, b)] = split.parts() else { return None };
    let (before, after) = match split.axis() {
        Axis::Row => (Side::Left, Side::Right),
        Axis::Column => (Side::Top, Side::Bottom),
    };
    match (a, b) {
        (Node::Pane(a), b) if side != after || matches!(b, Node::Split(_)) => Some(Large { pane: a.id, side: before, share: *first }),
        (_, Node::Pane(b)) => Some(Large { pane: b.id, side: after, share: *second }),
        _ => None,
    }
}

fn even(id: SplitId, axis: Axis, nodes: Vec<Node>) -> Node {
    Node::join(id, axis, nodes.into_iter().map(|n| (1, n)).collect())
}

fn across(axis: Axis) -> Axis {
    match axis {
        Axis::Row => Axis::Column,
        Axis::Column => Axis::Row,
    }
}

impl Arrangement {
    /// Those one goes through, one after the other.
    const ROUND: [Self; 5] = [Self::Columns, Self::Rows, Self::Main(Side::Left), Self::Main(Side::Top), Self::Grid];

    /// The same panes in their order, arranged anew. A large pane stays the one it was,
    /// and as large as it was along the same axis. Which that was can be said by whoever knew
    /// it before a pane came or went.
    fn of(self, root: &Node, was: Option<Large>, id: &mut dyn FnMut() -> SplitId) -> Node {
        let mut panes = root.panes();
        let nodes = |panes: &[Pane]| panes.iter().copied().map(Node::Pane).collect::<Vec<_>>();
        if panes.len() < 2 {
            return root.clone();
        }
        match self {
            Self::Columns => even(id(), Axis::Row, nodes(&panes)),
            Self::Rows => even(id(), Axis::Column, nodes(&panes)),
            Self::Main(side) => {
                let was = was.or_else(|| large(root, side));
                let at = was.and_then(|w| panes.iter().position(|p| p.id == w.pane)).unwrap_or(0);
                let share = was.filter(|w| w.side.axis() == side.axis()).map_or(WHOLE / 2, |w| w.share);
                let main = Node::Pane(panes.remove(at));
                let others = even(id(), across(side.axis()), nodes(&panes));
                others.beside(side, main, (WHOLE - share, share), id())
            }
            Self::Grid => {
                let columns = (1..).find(|n| n * n >= panes.len()).unwrap_or(1);
                let rows = panes.chunks(columns).map(|row| even(id(), Axis::Row, nodes(row))).collect();
                even(id(), Axis::Column, rows)
            }
        }
    }
}

impl Tab {
    /// The pane that is large for an arrangement, if there is one.
    pub fn large(&self, arrangement: Arrangement) -> Option<Large> {
        let side = if let Arrangement::Main(side) = arrangement { side } else { Side::Left };
        large(&self.root, side)
    }

    /// The pane in the first place, which is the large one if there is one.
    pub fn first(&self) -> Option<PaneId> {
        large(&self.root, Side::Left).map(|l| l.pane).or_else(|| self.root.panes().first().map(|p| p.id))
    }

    /// The arrangement that comes after the one it has, of those that would change it.
    pub fn next_arrangement(&self) -> Arrangement {
        let mut last = 0;
        let looks = |a: Arrangement| a.of(&self.root, None, &mut || { last += 1; SplitId(last) });
        let shapes = Arrangement::ROUND.map(looks);
        let now = shapes.iter().position(|s| s.same_shape(&self.root));
        let after = now.map_or(0, |n| n + 1);
        let round = (after..after + shapes.len()).map(|n| n % shapes.len());
        round.into_iter().find(|n| !shapes[*n].same_shape(&self.root)).map_or(Arrangement::Columns, |n| Arrangement::ROUND[n])
    }
}

impl Session {
    /// Arranges what a tab holds. Its panes keep their order and the keyboard stays where
    /// it is, and so do floats. `was` is the large pane as it was before the last change, if
    /// that is not to be read from the tab.
    pub fn arrange(&mut self, tab: TabId, arrangement: Arrangement, was: Option<Large>) -> Result<Change, Refusal> {
        let mut next = self.clone();
        let root = next.holding(Part::Tab(tab)).ok_or(Refusal::NoSuchPart)?.root.clone();
        let root = arrangement.of(&root, was, &mut || SplitId(next.fresh_id()));
        let tab = next.holding(Part::Tab(tab)).ok_or(Refusal::NoSuchPart)?;
        tab.root = root;
        tab.zoomed = false;
        self.commit(next)
    }

    /// Turns the row that a pane is in to a column, or the other way round.
    pub fn turn(&mut self, pane: PaneId) -> Result<Change, Refusal> {
        let mut next = self.clone();
        let tab = next.holding(Part::Pane(pane)).ok_or(Refusal::NoSuchPart)?;
        let holds = |n: &Node| matches!(n, Node::Split(s) if s.parts().iter().any(|(_, n)| n.is_pane(pane)));
        let turned = |node: Node| match &node {
            Node::Split(s) => Node::join(s.id(), across(s.axis()), s.parts().to_vec()),
            Node::Pane(_) => node,
        };
        if !tab.trees_mut().any(|tree| tree.replace(&holds, &turned)) {
            return Err(Refusal::NoSuchPlace);
        }
        tab.zoomed = false;
        self.commit(next)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::Place;
    use crate::tree::ContentId;

    /// A tab with so many panes, and those in their order.
    fn tab(count: u64) -> (Session, TabId, Vec<PaneId>) {
        let mut session = Session::default();
        let mut panes = vec![session.open(ContentId(1), Place::NewWindow).unwrap().0];
        for n in 2..=count {
            panes.push(session.open(ContentId(n), Place::Beside(panes[panes.len() - 1], Side::Right)).unwrap().0);
        }
        let tab = session.windows()[0].active().id();
        (session, tab, panes)
    }

    /// `|` between what is side by side, `/` between what is one above the other, with the
    /// place of each pane in the list.
    fn drawn(session: &Session, tab: TabId, panes: &[PaneId]) -> String {
        fn draw(node: &Node, panes: &[PaneId]) -> String {
            match node {
                Node::Pane(p) => (panes.iter().position(|id| *id == p.id).unwrap() + 1).to_string(),
                Node::Split(s) => {
                    let parts: Vec<_> = s.children().map(|(_, n)| draw(n, panes)).collect();
                    format!("({})", parts.join(if s.axis() == Axis::Row { "|" } else { "/" }))
                }
            }
        }
        draw(session.tab(tab).unwrap().root(), panes)
    }

    fn shares(session: &Session, tab: TabId) -> Vec<f64> {
        let Node::Split(split) = session.tab(tab).unwrap().root() else { panic!("not a split") };
        split.children().map(|c| (c.0 * 100.0).round() / 100.0).collect()
    }

    #[test]
    fn panes_are_arranged_at_one_word_and_keep_their_order() {
        let (mut session, tab, panes) = tab(5);
        for (arrangement, expected) in [
            (Arrangement::Rows, "(1/2/3/4/5)"),
            (Arrangement::Columns, "(1|2|3|4|5)"),
            (Arrangement::Main(Side::Left), "(1|(2/3/4/5))"),
            (Arrangement::Main(Side::Top), "(1/(2|3|4|5))"),
            (Arrangement::Main(Side::Right), "((2/3/4/5)|1)"),
            (Arrangement::Main(Side::Bottom), "((2|3|4|5)/1)"),
            (Arrangement::Main(Side::Left), "(1|(2/3/4/5))"),
            (Arrangement::Grid, "((1|2|3)/(4|5))"),
        ] {
            let change = session.arrange(tab, arrangement, None).unwrap();
            assert_eq!(drawn(&session, tab, &panes), expected, "{arrangement:?}");
            assert!(change.panes.opened.is_empty() && change.panes.closed.is_empty() && change.panes.moved.is_empty());
            assert_eq!(session.focused(), panes.last().copied());
        }
    }

    #[test]
    fn grids_come_out_as_even_as_they_can() {
        for (count, expected) in [(1, "1"), (2, "(1|2)"), (3, "((1|2)/3)"), (4, "((1|2)/(3|4))"), (7, "((1|2|3)/(4|5|6)/7)")] {
            let (mut session, tab, panes) = tab(count);
            session.arrange(tab, Arrangement::Grid, None).unwrap();
            assert_eq!(drawn(&session, tab, &panes), expected);
        }
    }

    #[test]
    fn the_large_pane_stays_as_large_as_it_was_made() {
        let (mut session, tab, panes) = tab(3);
        session.arrange(tab, Arrangement::Main(Side::Left), None).unwrap();
        assert_eq!(shares(&session, tab), [0.5, 0.5]);
        session.holding(Part::Tab(tab)).unwrap().root.splits_mut(&mut |s| if s.axis() == Axis::Row { s.set_shares(&[7, 3]) });
        session.open(ContentId(9), Place::Beside(panes[2], Side::Bottom)).unwrap();
        session.arrange(tab, Arrangement::Main(Side::Left), None).unwrap();
        assert_eq!(shares(&session, tab), [0.7, 0.3]);
        session.arrange(tab, Arrangement::Main(Side::Right), None).unwrap();
        assert_eq!(shares(&session, tab), [0.3, 0.7]);
        session.arrange(tab, Arrangement::Main(Side::Top), None).unwrap();
        assert_eq!(shares(&session, tab), [0.5, 0.5]);
    }

    #[test]
    fn a_new_pane_does_not_take_the_large_place() {
        for (side, expected) in [(Side::Left, "(1|(2/3))"), (Side::Right, "((3/2)|1)")] {
            let (mut session, tab, mut panes) = tab(1);
            let arrangement = Arrangement::Main(side);
            for n in 2..4 {
                let was = session.tab(tab).unwrap().large(arrangement);
                panes.insert(1, session.open(ContentId(n), Place::Beside(panes[0], Side::Right)).unwrap().0);
                session.arrange(tab, arrangement, was).unwrap();
            }
            assert_eq!(drawn(&session, tab, &panes), expected);
            let was = session.tab(tab).unwrap().large(arrangement);
            session.close(Part::Pane(panes[0])).unwrap();
            session.arrange(tab, arrangement, was).unwrap();
            assert_eq!(drawn(&session, tab, &panes[1..]), "(1|2)", "the upper one of the others is large now");
        }
    }

    #[test]
    fn one_after_the_other_each_looks_different() {
        let (mut session, tab, panes) = tab(4);
        let mut seen = vec![drawn(&session, tab, &panes)];
        for _ in 0..5 {
            let next = session.tab(tab).unwrap().next_arrangement();
            session.arrange(tab, next, None).unwrap();
            seen.push(drawn(&session, tab, &panes));
        }
        assert_eq!(seen, ["(1|2|3|4)", "(1/2/3/4)", "(1|(2/3/4))", "(1/(2|3|4))", "((1|2)/(3|4))", "(1|2|3|4)"]);
        let (mut two, tab, panes) = super::tests::tab(2);
        for expected in ["(1/2)", "(1|2)", "(1/2)"] {
            let next = two.tab(tab).unwrap().next_arrangement();
            two.arrange(tab, next, None).unwrap();
            assert_eq!(drawn(&two, tab, &panes), expected);
        }
        assert_eq!(super::tests::tab(1).0.windows()[0].active().next_arrangement(), Arrangement::Columns);
    }

    #[test]
    fn a_row_turns_to_a_column_and_back() {
        let (mut session, tab, panes) = tab(3);
        session.turn(panes[0]).unwrap();
        assert_eq!(drawn(&session, tab, &panes), "(1/2/3)");
        session.arrange(tab, Arrangement::Main(Side::Left), None).unwrap();
        session.turn(panes[2]).unwrap();
        assert_eq!(drawn(&session, tab, &panes), "(1|2|3)");
        session.arrange(tab, Arrangement::Main(Side::Left), None).unwrap();
        session.turn(panes[0]).unwrap();
        assert_eq!(drawn(&session, tab, &panes), "(1/2/3)");
        let (mut alone, _, panes) = super::tests::tab(1);
        assert_eq!(alone.turn(panes[0]), Err(Refusal::NoSuchPlace));
    }

    #[test]
    fn the_first_place_is_the_large_one_wherever_that_is() {
        let (mut session, tab, panes) = tab(3);
        assert_eq!(session.tab(tab).unwrap().first(), Some(panes[0]));
        session.arrange(tab, Arrangement::Main(Side::Right), None).unwrap();
        assert_eq!(session.tab(tab).unwrap().first(), Some(panes[0]));
        session.rearrange(Part::Pane(panes[2]), Place::Swap(panes[0])).unwrap();
        assert_eq!((drawn(&session, tab, &panes).as_str(), session.tab(tab).unwrap().first()), ("((2/1)|3)", Some(panes[2])));
    }

    #[test]
    fn floats_stay_and_a_zoom_ends() {
        let (mut session, tab, panes) = tab(3);
        let (float, _) = session.open(ContentId(9), Place::Over(tab, crate::Room::new((0.1, 0.1), (0.5, 0.5)))).unwrap();
        session.focus_pane(panes[0]).unwrap();
        session.toggle_zoom(tab).unwrap();
        session.arrange(tab, Arrangement::Rows, None).unwrap();
        let now = session.tab(tab).unwrap();
        assert!(!now.is_zoomed() && now.float_of(float).is_some() && now.focused() == panes[0]);
    }
}
