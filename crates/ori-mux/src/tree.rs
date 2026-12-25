//! The tree of splits inside a tab.
//!
//! Always in normal form: a split has two or more children, none of them a split
//! along the same axis, and their shares are positive and add up to [`WHOLE`].
//! Shares are whole numbers, so there is no NaN and no drift: handing a share
//! from one child to another leaves the rest exactly as they were.

/// Far deeper than any screen can show. It bounds recursion, and it keeps every
/// session within what a JSON reader accepts when the session is restored.
pub const MAX_DEPTH: usize = 48;
pub const MAX_PANES: usize = 4096;

pub(crate) const WHOLE: u32 = 1 << 30;

/// Never given to another in the same session. It stays with the pane wherever that is moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PaneId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SplitId(pub u64);

/// What a pane shows. The app hands these out and knows what they stand for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ContentId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Pane {
    pub id: PaneId,
    pub content: ContentId,
}

/// How a split arranges its children. Named for the result, since "horizontal
/// split" means opposite things in different terminals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Axis {
    /// Side by side.
    Row,
    /// One above the other.
    Column,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Side {
    Left,
    Right,
    Top,
    Bottom,
}

impl Side {
    pub const ALL: [Self; 4] = [Self::Left, Self::Right, Self::Top, Self::Bottom];

    pub fn axis(self) -> Axis {
        match self {
            Self::Left | Self::Right => Axis::Row,
            Self::Top | Self::Bottom => Axis::Column,
        }
    }

    /// Whether this is the side that comes first along its axis.
    pub fn leads(self) -> bool {
        matches!(self, Self::Left | Self::Top)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Node {
    Pane(Pane),
    Split(Split),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Split {
    id: SplitId,
    axis: Axis,
    children: Vec<(u32, Node)>,
}

impl Split {
    pub fn id(&self) -> SplitId {
        self.id
    }

    pub fn axis(&self) -> Axis {
        self.axis
    }

    /// Each child with its part of the whole, between 0 and 1.
    pub fn children(&self) -> impl ExactSizeIterator<Item = (f64, &Node)> {
        self.children.iter().map(|(share, node)| (f64::from(*share) / f64::from(WHOLE), node))
    }

    pub(crate) fn parts(&self) -> &[(u32, Node)] {
        &self.children
    }

    pub(crate) fn set_shares(&mut self, weights: &[u32]) {
        let weights: Vec<_> = weights.iter().map(|&w| (w, 1)).collect();
        for (child, share) in self.children.iter_mut().zip(apportion(WHOLE, &weights)) {
            child.0 = share;
        }
    }

    pub(crate) fn equalise(&mut self) {
        self.set_shares(&vec![1; self.children.len()]);
    }

    /// Shares two neighbours' room equally between them.
    pub(crate) fn even_out(&mut self, first: usize) {
        let both = self.children[first].0 + self.children[first + 1].0;
        self.children[first].0 = both - both / 2;
        self.children[first + 1].0 = both / 2;
    }
}

impl Node {
    /// Stands in for a node that is on its way elsewhere. No pane has this id.
    pub(crate) const BLANK: Self = Self::Pane(Pane { id: PaneId(0), content: ContentId(0) });

    /// Joins nodes into one in normal form. The weights say how much room each
    /// gets relative to the others.
    pub(crate) fn join(id: SplitId, axis: Axis, children: Vec<(u32, Node)>) -> Self {
        let mut node = Self::Split(Split { id, axis, children });
        node.normalise();
        node
    }

    /// Restores the normal form of one split whose children are each in it.
    fn normalise(&mut self) {
        let Self::Split(split) = self else { return };
        if split.children.len() == 1 {
            *self = split.children.remove(0).1;
            return;
        }
        let weights: Vec<u32> = split.children.iter().map(|c| c.0).collect();
        split.set_shares(&weights);
        let axis = split.axis;
        if split.children.iter().any(|(_, n)| n.places(axis) > 1) {
            let mut flat = Vec::with_capacity(split.children.len() + 2);
            for (share, node) in split.children.drain(..) {
                match node {
                    Self::Split(inner) if inner.axis == axis => {
                        let weights: Vec<_> = inner.children.iter().map(|c| (c.0, 1)).collect();
                        let shares = apportion(share, &weights);
                        flat.extend(shares.into_iter().zip(inner.children.into_iter().map(|c| c.1)));
                    }
                    node => flat.push((share, node)),
                }
            }
            split.children = flat;
            // Splitting up a tiny share can leave a child with none.
            let weights: Vec<u32> = split.children.iter().map(|c| c.0).collect();
            split.set_shares(&weights);
        }
    }

    pub fn panes(&self) -> Vec<Pane> {
        self.each_pane().collect()
    }

    /// The same one after the other. Only a split takes memory for that.
    pub(crate) fn each_pane(&self) -> impl Iterator<Item = Pane> {
        let (mut only, mut splits) = (Some(self), Vec::new());
        std::iter::from_fn(move || {
            loop {
                let node = match only.take() {
                    Some(node) => node,
                    None => match splits.last_mut().map(|s: &mut std::slice::Iter<(_, Self)>| s.next())? {
                        Some((_, node)) => node,
                        None => {
                            splits.pop();
                            continue;
                        }
                    },
                };
                match node {
                    Self::Pane(pane) => return Some(*pane),
                    Self::Split(split) => splits.push(split.children.iter()),
                }
            }
        })
    }

    pub(crate) fn pane_where(&self, wanted: &dyn Fn(&Pane) -> bool) -> Option<Pane> {
        match self {
            Self::Pane(pane) => wanted(pane).then_some(*pane),
            Self::Split(split) => split.children.iter().find_map(|(_, n)| n.pane_where(wanted)),
        }
    }

    pub fn has_pane(&self, id: PaneId) -> bool {
        self.find(&|n| n.is_pane(id)).is_some()
    }

    pub fn split(&self, id: SplitId) -> Option<&Split> {
        match self.find(&|n| n.is_split(id))? {
            Self::Split(split) => Some(split),
            Self::Pane(_) => None,
        }
    }

    pub(crate) fn split_mut(&mut self, id: SplitId) -> Option<&mut Split> {
        let Self::Split(split) = self else { return None };
        if split.id == id {
            return Some(split);
        }
        split.children.iter_mut().find_map(|(_, n)| n.split_mut(id))
    }

    pub(crate) fn splits_mut(&mut self, change: &mut dyn FnMut(&mut Split)) {
        if let Self::Split(split) = self {
            change(split);
            split.children.iter_mut().for_each(|(_, n)| n.splits_mut(change));
        }
    }

    pub(crate) fn panes_mut(&mut self, change: &mut dyn FnMut(&mut Pane)) {
        match self {
            Self::Pane(pane) => change(pane),
            Self::Split(split) => split.children.iter_mut().for_each(|(_, n)| n.panes_mut(change)),
        }
    }

    pub(crate) fn is_pane(&self, id: PaneId) -> bool {
        matches!(self, Self::Pane(p) if p.id == id)
    }

    pub(crate) fn is_split(&self, id: SplitId) -> bool {
        matches!(self, Self::Split(s) if s.id == id)
    }

    pub(crate) fn find(&self, wanted: &dyn Fn(&Self) -> bool) -> Option<&Self> {
        match self {
            _ if wanted(self) => Some(self),
            Self::Pane(_) => None,
            Self::Split(split) => split.children.iter().find_map(|(_, n)| n.find(wanted)),
        }
    }

    pub(crate) fn depth(&self) -> usize {
        match self {
            Self::Pane(_) => 0,
            Self::Split(split) => 1 + split.children.iter().map(|(_, n)| n.depth()).max().unwrap_or(0),
        }
    }

    /// Whether both hold the same panes in the same arrangement, whatever the
    /// sizes.
    pub(crate) fn same_shape(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Pane(a), Self::Pane(b)) => a == b,
            (Self::Split(a), Self::Split(b)) => {
                a.axis == b.axis && a.children.len() == b.children.len() && a.children.iter().zip(&b.children).all(|(a, b)| a.1.same_shape(&b.1))
            }
            _ => false,
        }
    }

    /// Takes a node out from below this one. Its siblings grow into the room it
    /// leaves, in proportion.
    pub(crate) fn take(&mut self, wanted: &dyn Fn(&Self) -> bool) -> Option<Self> {
        let Self::Split(split) = self else { return None };
        let taken = match split.children.iter().position(|(_, n)| wanted(n)) {
            Some(index) => split.children.remove(index).1,
            None => split.children.iter_mut().find_map(|(_, n)| n.take(wanted))?,
        };
        self.normalise();
        Some(taken)
    }

    /// Changes one node in place and says whether it was found.
    pub(crate) fn replace(&mut self, wanted: &dyn Fn(&Self) -> bool, change: &dyn Fn(Self) -> Self) -> bool {
        if wanted(self) {
            *self = change(std::mem::replace(self, Self::BLANK));
            return true;
        }
        let Self::Split(split) = self else { return false };
        let found = split.children.iter_mut().any(|(_, n)| n.replace(wanted, change));
        if found {
            self.normalise();
        }
        found
    }

    /// Adds a node along one side of this one. The weights are for this node and
    /// for the new one.
    pub(crate) fn beside(self, side: Side, new: Self, weights: (u32, u32), id: SplitId) -> Self {
        let axis = side.axis();
        // A split along this axis takes the other node in and stays itself.
        let id = [&self, &new].into_iter().find_map(|n| if let Self::Split(s) = n && s.axis == axis { Some(s.id) } else { None }).unwrap_or(id);
        let (old, new) = ((weights.0, self), (weights.1, new));
        Self::join(id, axis, if side.leads() { vec![new, old] } else { vec![old, new] })
    }

    /// How many places this takes up among siblings along an axis.
    pub(crate) fn places(&self, axis: Axis) -> u32 {
        match self {
            Self::Split(s) if s.axis == axis => s.children.len() as u32,
            _ => 1,
        }
    }
}

/// Divides a total by weight so that the results add up to it exactly. Each part
/// is given with its weight and the least it may get.
///
/// Rounding applies to the edges between parts and not to their sizes, so errors
/// do not add up. If the total cannot cover what every part needs at least, it is
/// divided in proportion to those needs.
pub(crate) fn apportion(total: u32, parts: &[(u32, u32)]) -> Vec<u32> {
    let needed: u64 = parts.iter().map(|p| u64::from(p.1)).sum();
    if needed > u64::from(total) {
        let needs: Vec<_> = parts.iter().map(|p| (p.1, 0)).collect();
        return apportion(total, &needs);
    }
    let mut at_least = vec![false; parts.len()];
    let mut room = u64::from(total);
    let mut weight: u64 = parts.iter().map(|p| u64::from(p.0)).sum();
    // Holding one part at its minimum leaves less for the others, which may
    // bring another below its own.
    loop {
        let mut settled = true;
        for (held, &(w, least)) in at_least.iter_mut().zip(parts) {
            if !*held && u128::from(w) * u128::from(room) < u128::from(least) * u128::from(weight) {
                *held = true;
                room -= u64::from(least);
                weight -= u64::from(w);
                settled = false;
            }
        }
        if settled {
            break;
        }
    }
    let weightless = weight == 0;
    if weightless {
        weight = at_least.iter().filter(|h| !**h).count() as u64;
    }
    let (mut before, mut edge) = (0u64, 0u64);
    let share = |(held, &(w, least)): (&bool, &(u32, u32))| {
        if *held {
            return least;
        }
        before += if weightless { 1 } else { u64::from(w) };
        let next = ((u128::from(before) * u128::from(room) * 2 + u128::from(weight)) / (u128::from(weight) * 2)) as u64;
        let size = next - edge;
        edge = next;
        size as u32
    };
    at_least.iter().zip(parts).map(share).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(id: u64) -> Node {
        Node::Pane(Pane { id: PaneId(id), content: ContentId(id) })
    }

    fn join(axis: Axis, children: Vec<Node>) -> Node {
        Node::join(SplitId(100), axis, children.into_iter().map(|n| (1, n)).collect())
    }

    fn shares(node: &Node) -> Vec<f64> {
        let Node::Split(split) = node else { panic!("not a split") };
        split.children().map(|c| (c.0 * 1000.0).round() / 1000.0).collect()
    }

    #[test]
    fn apportioning_loses_nothing_and_respects_minimums() {
        let equal = |n: usize| vec![(1, 0); n];
        assert_eq!(apportion(100, &equal(3)), [33, 34, 33]);
        assert_eq!(apportion(2, &equal(4)), [1, 0, 1, 0]);
        assert_eq!(apportion(0, &equal(2)), [0, 0]);
        assert_eq!(apportion(100, &[(1, 30), (99, 0)]), [30, 70]);
        // The second falls below its minimum only once the first is held.
        assert_eq!(apportion(100, &[(1, 40), (10, 30), (20, 0)]), [40, 30, 30]);
        // Too little for all: divided by need.
        assert_eq!(apportion(30, &[(9, 20), (1, 40)]), [10, 20]);
        assert_eq!(apportion(10, &[(0, 0), (0, 0)]), [5, 5]);
    }

    #[test]
    fn a_split_inside_a_split_along_the_same_axis_joins_it() {
        let inner = join(Axis::Row, vec![pane(2), pane(3)]);
        let row = join(Axis::Row, vec![pane(1), inner]);
        assert_eq!(row.depth(), 1);
        assert_eq!(shares(&row), [0.5, 0.25, 0.25]);
        assert_eq!(join(Axis::Row, vec![pane(1)]), pane(1));
    }

    #[test]
    fn taking_the_last_but_one_pane_joins_what_is_left_to_the_level_above() {
        let column = join(Axis::Column, vec![pane(2), join(Axis::Row, vec![pane(3), pane(4)])]);
        let mut row = join(Axis::Row, vec![pane(1), column]);
        assert_eq!(row.depth(), 3);
        assert_eq!(row.take(&|n| n.is_pane(PaneId(2))), Some(pane(2)));
        assert_eq!(row.panes().iter().map(|p| p.id.0).collect::<Vec<_>>(), [1, 3, 4]);
        assert_eq!((row.depth(), shares(&row)), (1, vec![0.5, 0.25, 0.25]));
    }

    #[test]
    fn a_split_takes_in_what_is_put_beside_it_and_keeps_its_id() {
        let row = join(Axis::Row, vec![pane(1), pane(2)]);
        let wider = row.clone().beside(Side::Right, pane(3), (2, 1), SplitId(7));
        assert!(wider.is_split(SplitId(100)));
        assert_eq!(shares(&wider), [0.333; 3]);
        assert!(row.beside(Side::Top, pane(3), (1, 1), SplitId(7)).is_split(SplitId(7)));
    }
}
