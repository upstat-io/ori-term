//! Windows holding tabs holding trees, and the one operation that rearranges
//! them.
//!
//! Focus is not stored apart: it is the head of each most-recently-used list, so
//! it always names something that exists, and closing returns to what was used
//! before.

use crate::exact::Sizes;
use crate::floating::{Float, FloatId, Room};
use crate::groups::{Group, GroupId};
use crate::layout::{DividerId, Frame, Layout, divider_by, move_divider};
use crate::saved::Invalid;
use crate::title::Formats;
use crate::tree::{Axis, ContentId, MAX_DEPTH, MAX_PANES, Node, Pane, PaneId, Side, SplitId};
use serde::{Deserialize, Serialize};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

/// Never given to another in the same session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WindowId(pub u64);

/// Never given to another in the same session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TabId(pub u64);

/// What a tab is called.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Name {
    Given(String),
    /// Found by a program, so it gives way to one that the person gives.
    Auto { auto: String },
}

impl Name {
    pub fn text(&self) -> &str {
        match self {
            Self::Given(text) | Self::Auto { auto: text } => text,
        }
    }

    pub fn is_auto(&self) -> bool {
        matches!(self, Self::Auto { .. })
    }
}

/// The colours that the person gave a tab, in their words. What has none goes by the settings.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TabColors {
    pub stripe: Option<String>,
    pub back: Option<String>,
    pub text: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tab {
    pub(crate) id: TabId,
    pub(crate) root: Node,
    /// The one on top last.
    pub(crate) floats: Vec<Float>,
    /// Every pane once, the last used first. Those that are hidden come after all others,
    /// so the first is one that can be seen.
    pub(crate) recent: Vec<PaneId>,
    /// Whether the last used pane of the tree has all of its room. A float has a zoom of
    /// its own.
    pub(crate) zoomed: bool,
    /// What it is called, whatever its programs say.
    pub(crate) name: Option<Name>,
    pub(crate) colors: TabColors,
    /// How its title is put together, if the person said so for this tab alone.
    pub(crate) formats: Formats,
    /// One of its window.
    pub(crate) group: Option<GroupId>,
    /// The cells of each pane, if somebody else lays them out.
    pub(crate) sizes: Option<Sizes>,
    /// What tabs were called that were joined to it, by their panes, and then also what it
    /// was called itself. None goes by its program.
    pub(crate) names: Vec<(PaneId, Option<Name>)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Window {
    pub(crate) id: WindowId,
    pub(crate) tabs: Vec<Tab>,
    /// Every tab once, the last used first.
    pub(crate) recent: Vec<TabId>,
    /// In the order of the tab bar. Each has at least one tab.
    pub(crate) groups: Vec<Group>,
    /// Empty while there is no choice, else two or more, the active one among them.
    pub(crate) chosen: Vec<TabId>,
}

#[derive(Debug, Clone, Default)]
pub struct Session {
    /// The last used first.
    pub(crate) windows: Vec<Window>,
    /// Ids of every kind count up from here, so none is ever used again.
    last_id: u64,
    state: u64,
}

impl PartialEq for Session {
    fn eq(&self, other: &Self) -> bool {
        self.last_id == other.last_id && self.windows == other.windows
    }
}

impl Eq for Session {}

/// What can be taken out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Part {
    Pane(PaneId),
    Split(SplitId),
    Tab(TabId),
}

/// Where a part can be put.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Place {
    /// Half of a pane's room, on one side of it.
    Beside(PaneId, Side),
    /// Along one side of everything a tab holds.
    Edge(TabId, Side),
    /// Over what a tab holds.
    Over(TabId, Room),
    /// The two change places.
    Swap(PaneId),
    /// In a tab bar, before the tab at this index, counted before anything moves. Between two
    /// tabs of a group it is in that group, and at the edge of one it is not.
    Bar(WindowId, usize),
    /// In a group, before the member at this index, counted before anything moves. As many as it
    /// has means after the last.
    Group(GroupId, usize),
    NewWindow,
}

/// Why nothing happened. The session is exactly as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    NoSuchPart,
    NoSuchGroup,
    NoSuchPlace,
    IntoItself,
    AlreadyThere,
    /// A tab of a folded group has no place in the bar where it could be marked.
    FoldedAway,
    /// Splits would nest deeper than [`MAX_DEPTH`].
    TooDeep,
    /// There would be more panes than [`MAX_PANES`].
    TooMany,
    Invalid(Invalid),
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSuchPart => f.write_str("Cannot find the window, tab, or pane. Check that it is still open."),
            Self::NoSuchGroup => f.write_str("That tab group does not exist. A tab group is removed when it has no tabs left. Use an existing tab group or create a new one."),
            Self::NoSuchPlace => f.write_str("Cannot move there because the destination does not exist. Choose another destination."),
            Self::IntoItself => f.write_str("Cannot move a tab or group of panes into itself. Choose a destination outside it."),
            Self::AlreadyThere => f.write_str("Nothing was moved because it is already in that position"),
            Self::FoldedAway => f.write_str("Cannot select a tab in a collapsed tab group. Only tabs visible in the tab bar can be selected. Expand the tab group first."),
            Self::TooDeep => write!(f, "Cannot split this pane further. Panes can be split up to {MAX_DEPTH} levels deep. Open a new tab instead."),
            Self::TooMany => write!(f, "Cannot open another pane. At most {MAX_PANES} panes can be open across all windows. Close a pane first."),
            Self::Invalid(why) => why.fmt(f),
        }
    }
}

impl std::error::Error for Refusal {}

impl std::convert::From<Invalid> for Refusal {
    fn from(why: Invalid) -> Self {
        Self::Invalid(why)
    }
}

/// What was closed, with the place it had.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Closed {
    tabs: Vec<Tab>,
    from: From,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum From {
    /// A window, with when each of its tabs was used, and its groups.
    Window(Vec<usize>, Vec<Group>),
    /// A tab at this index of a bar. If it was in a group, how that was, and its place there.
    Bar(WindowId, usize, Option<(Group, usize)>),
    /// A part of a tab, as that was with it.
    Tab(Box<Tab>),
}

impl Closed {
    pub fn panes(&self) -> impl Iterator<Item = Pane> {
        self.tabs.iter().flat_map(Tab::panes)
    }

    /// Whether it was a whole window.
    pub fn is_window(&self) -> bool {
        matches!(self.from, From::Window(..))
    }

    /// Lets other contents stand for some of the panes.
    pub fn replace(&mut self, mut with: impl FnMut(ContentId) -> ContentId) {
        let known: Vec<_> = self.panes().map(|p| (p.id, with(p.content))).collect();
        let before = if let From::Tab(tab) = &mut self.from { Some(&mut **tab) } else { None };
        for tab in self.tabs.iter_mut().chain(before) {
            tab.trees_mut().for_each(|tree| tree.panes_mut(&mut |pane| {
                if let Some((_, content)) = known.iter().find(|k| k.0 == pane.id) {
                    pane.content = *content;
                }
            }));
        }
    }
}

/// Where a pane is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    pub window: WindowId,
    pub tab: TabId,
}

/// What appeared, went, and changed its home from one to another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Delta<T, Home> {
    pub opened: Vec<T>,
    pub closed: Vec<T>,
    pub moved: Vec<(T, Home, Home)>,
}

/// What an operation did, for the app to follow. Found by comparing the session
/// before and after, so it cannot disagree with what happened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub windows: Delta<WindowId, ()>,
    pub tabs: Delta<TabId, WindowId>,
    pub groups: Delta<GroupId, WindowId>,
    pub panes: Delta<Pane, Spot>,
}

impl Change {
    fn between(old: &Session, new: &Session) -> Self {
        let windows = |s: &Session| s.windows.iter().map(|w| (w.id, ())).collect();
        let tabs = |s: &Session| s.windows.iter().flat_map(|w| w.tabs.iter().map(|t| (t.id, w.id))).collect();
        let groups = |s: &Session| s.windows.iter().flat_map(|w| w.groups.iter().map(|g| (g.id, w.id))).collect();
        let panes = |s: &Session| s.panes().collect();
        Self { windows: delta(windows(old), windows(new)), tabs: delta(tabs(old), tabs(new)), groups: delta(groups(old), groups(new)), panes: delta(panes(old), panes(new)) }
    }
}

fn delta<T: Ord + Copy, Home: PartialEq>(mut old: Vec<(T, Home)>, mut new: Vec<(T, Home)>) -> Delta<T, Home> {
    old.sort_unstable_by_key(|e| e.0);
    new.sort_unstable_by_key(|e| e.0);
    let mut delta = Delta { opened: Vec::new(), closed: Vec::new(), moved: Vec::new() };
    let mut old = old.into_iter().peekable();
    for (item, to) in new {
        while let Some((gone, _)) = old.next_if(|o| o.0 < item) {
            delta.closed.push(gone);
        }
        match old.next_if(|o| o.0 == item) {
            Some((_, from)) if from == to => {}
            Some((_, from)) => delta.moved.push((item, from, to)),
            None => delta.opened.push(item),
        }
    }
    delta.closed.extend(old.map(|o| o.0));
    delta
}

fn to_front<T: PartialEq>(list: &mut [T], wanted: impl Fn(&T) -> bool) {
    if let Some(index) = list.iter().position(wanted) {
        list[..=index].rotate_right(1);
    }
}

fn is(node: &Node, part: Part) -> bool {
    match part {
        Part::Pane(id) => node.is_pane(id),
        Part::Split(id) => node.is_split(id),
        Part::Tab(_) => false,
    }
}

impl Tab {
    pub fn id(&self) -> TabId {
        self.id
    }

    pub fn root(&self) -> &Node {
        &self.root
    }

    pub fn focused(&self) -> PaneId {
        self.recent[0]
    }

    /// Every pane, the last used first.
    pub fn recent(&self) -> &[PaneId] {
        &self.recent
    }

    /// Every pane: those of the tree, then those of the floats.
    pub fn panes(&self) -> Vec<Pane> {
        self.trees().flat_map(Node::each_pane).collect()
    }

    /// The pane that gets the keyboard, with what it shows.
    pub fn current(&self) -> Option<Pane> {
        self.trees().find_map(|tree| tree.pane_where(&|p| p.id == self.focused()))
    }

    /// Whether another pane can be seen in it, or could without the zoom.
    pub fn is_split(&self) -> bool {
        matches!(self.root, Node::Split(_)) || self.floats.iter().any(|f| !f.hidden)
    }

    /// The one on top last.
    pub fn floats(&self) -> &[Float] {
        &self.floats
    }

    /// The float a pane is in.
    pub fn float_of(&self, pane: PaneId) -> Option<&Float> {
        self.floats.iter().find(|f| f.has(pane))
    }

    fn trees(&self) -> impl Iterator<Item = &Node> {
        std::iter::once(&self.root).chain(self.floats.iter().map(|f| &f.root))
    }

    pub(crate) fn trees_mut(&mut self) -> impl Iterator<Item = &mut Node> {
        std::iter::once(&mut self.root).chain(self.floats.iter_mut().map(|f| &mut f.root))
    }

    /// The tree that holds something, with the frame it is laid out in.
    fn tree_mut(&mut self, wanted: impl Fn(&Node) -> bool, frame: &Frame) -> Option<(&mut Node, Frame)> {
        let focused = self.focused();
        let floats = self.floats.iter_mut().map(|f| (if f.full && f.has(focused) { *frame } else { f.frame(frame) }, &mut f.root));
        let mut all = std::iter::once((*frame, &mut self.root)).chain(floats);
        all.find(|(_, tree)| tree.find(&wanted).is_some()).map(|(frame, tree)| (tree, frame))
    }

    fn find(&self, part: Part) -> Option<&Node> {
        self.trees().find_map(|tree| tree.find(&|n| is(n, part)))
    }

    /// Whether the focused pane has the zoom. Moving the focus among the panes of the
    /// tree moves theirs, and adding or taking one out there ends it. Swapping does not,
    /// nor does what floats over them.
    pub fn is_zoomed(&self) -> bool {
        self.float_of(self.focused()).map_or(self.zoomed, |f| f.full)
    }

    /// The rectangles to draw, zoom included.
    pub fn layout(&self, frame: &Frame) -> Layout {
        if let Some(float) = self.float_of(self.focused()).filter(|f| f.full) {
            return Layout::new(&float.root, frame);
        }
        let mut layout = match self.used_last() {
            Some(pane) if self.zoomed => Layout { panes: vec![(pane, frame.area)], ..Layout::default() },
            _ => match &self.sizes {
                Some(sizes) => return sizes.layout(&self.root, &self.floats, frame),
                None => Layout::new(&self.root, frame),
            },
        };
        layout.floats = self.floats.iter().filter(|f| !f.hidden).map(|f| f.floating(frame)).collect();
        layout
    }

    /// The pane under the floats that was used last.
    fn used_last(&self) -> Option<PaneId> {
        self.recent.iter().copied().find(|p| self.root.has_pane(*p))
    }

    /// The pane on one side of the focused one, by where they are without zoom. Out of a
    /// float, any way leads back to the pane under the floats that was used last.
    pub fn neighbour(&self, side: Side, frame: &Frame) -> Option<PaneId> {
        let within = |root, frame: &Frame| {
            let layout = self.sizes.as_ref().map_or_else(|| Layout::new(root, frame), |s| s.layout(root, &[], frame));
            layout.neighbour(self.focused(), side, &self.recent)
        };
        match self.float_of(self.focused()) {
            Some(float) => within(&float.root, &float.frame(frame)).or_else(|| self.used_last()),
            None => within(&self.root, frame),
        }
    }

    /// Brings back what must hold after any change to the panes.
    pub(crate) fn settle(&mut self) {
        if !self.names.is_empty() {
            let panes = self.panes();
            self.names.retain(|(p, _)| panes.iter().any(|own| own.id == *p));
            // What is left was one tab before.
            if self.names.len() == panes.len() && self.names.iter().all(|(_, name)| *name == self.names[0].1) {
                self.name = self.names.swap_remove(0).1;
                self.names.clear();
            }
        }
        self.zoomed &= matches!(self.root, Node::Split(_));
        let floats = &self.floats;
        if floats.iter().any(|f| f.hidden) {
            let (hidden, shown): (Vec<_>, Vec<_>) = self.recent.iter().partition(|p| floats.iter().any(|f| f.hidden && f.has(**p)));
            self.recent = shown;
            self.recent.extend(hidden);
        }
    }

    /// Takes a node out. A float comes down if nothing is left under it. Gives nothing
    /// if the node is all there is.
    fn take(&mut self, wanted: &dyn Fn(&Node) -> bool) -> Option<Node> {
        if let Some(at) = self.floats.iter().position(|f| wanted(&f.root)) {
            return Some(self.floats.remove(at).root);
        }
        if wanted(&self.root) {
            let next = self.recent.iter().find_map(|p| self.floats.iter().position(|f| f.has(*p)))?;
            self.zoomed = false;
            return Some(std::mem::replace(&mut self.root, self.floats.remove(next).root));
        }
        if let Some(taken) = self.root.take(wanted) {
            self.zoomed = false;
            return Some(taken);
        }
        self.floats.iter_mut().find_map(|f| f.root.take(wanted))
    }

    /// Whether both hold the same panes in the same arrangement, whatever the sizes.
    fn same_shape(&self, other: &Self) -> bool {
        let same = |a: &Float| other.floats.iter().any(|b| a.id == b.id && a.root.same_shape(&b.root));
        self.root.same_shape(&other.root) && self.floats.len() == other.floats.len() && self.floats.iter().all(same)
    }

    /// What the part that has the keyboard is called.
    pub fn name(&self) -> Option<&str> {
        self.named().map(Name::text)
    }

    /// The same, with where the name is from.
    pub fn named(&self) -> Option<&Name> {
        self.names.iter().find(|(p, _)| *p == self.focused()).map_or(self.name.as_ref(), |(_, name)| name.as_ref())
    }

    /// The colour of its stripe, as the person said it.
    pub fn color(&self) -> Option<&str> {
        self.colors.stripe.as_deref()
    }

    /// They are of the whole tab: one that is joined to another leaves its own behind.
    pub fn colors(&self) -> &TabColors {
        &self.colors
    }

    /// How its title is put together. It is of the whole tab, as the colours are.
    pub fn formats(&self) -> &Formats {
        &self.formats
    }

    /// Has each part keep its name when another tab is joined to it. One without a name
    /// belongs to this one from then on, as a new pane does.
    fn join_names(&mut self, part: &Self) {
        if part.name.is_none() && part.names.is_empty() {
            return;
        }
        let mut names = std::mem::take(&mut self.names);
        for tab in [&*self, part] {
            names.extend(tab.names.iter().cloned());
            for pane in tab.panes() {
                if !names.iter().any(|(p, _)| *p == pane.id) {
                    names.push((pane.id, tab.name.clone()));
                }
            }
        }
        self.names = names;
    }

    /// A part of it as a tab of its own, with the name that it came with.
    fn parted(&self, id: TabId, root: Node, recent: Vec<PaneId>) -> Self {
        let names = self.names.iter().filter(|(p, _)| root.has_pane(*p)).cloned().collect();
        let mut part = Self { id, root, floats: Vec::new(), recent, zoomed: false, name: None, colors: TabColors::default(), formats: Formats::default(), group: None, names, sizes: None };
        part.settle();
        part
    }

    fn absorb(&mut self, mut recent: Vec<PaneId>) {
        self.recent.retain(|p| !recent.contains(p));
        recent.append(&mut self.recent);
        self.recent = recent;
        self.settle();
    }

    /// Lets the panes that came stand in for those that went, in the order of
    /// use too.
    fn exchange(&mut self, gone: &[PaneId], came: &[PaneId]) {
        let first = self.recent.iter().position(|p| gone.contains(p)).unwrap_or(0);
        self.recent.retain(|p| !gone.contains(p));
        self.recent.splice(first..first, came.iter().copied());
        self.settle();
    }
}

impl Window {
    pub fn id(&self) -> WindowId {
        self.id
    }

    /// In the order of the tab bar.
    pub fn tabs(&self) -> &[Tab] {
        &self.tabs
    }

    pub fn active(&self) -> &Tab {
        self.tabs.iter().find(|t| t.id == self.recent[0]).expect("the list of recent tabs names tabs of this window")
    }

    /// Every tab, the last used first.
    pub fn recent(&self) -> &[TabId] {
        &self.recent
    }
}

/// Where a part is: indices of its window and tab, and its own node there.
struct Found {
    window: usize,
    tab: usize,
    node: Part,
    /// Whether it is everything its tab holds. Then it moves as that tab.
    whole: bool,
}

impl Session {
    /// The number of what is in it now. Two sessions with the same number hold the same,
    /// so whoever keeps it sees at once that nothing has changed.
    pub fn state(&self) -> u64 {
        self.state
    }

    /// Whatever changes a session comes by here. All sessions share one count, as two copies
    /// of one that go different ways must not meet at the same number.
    pub(crate) fn changes(&mut self) {
        static LAST: AtomicU64 = AtomicU64::new(0);
        self.state = LAST.fetch_add(1, Ordering::Relaxed) + 1;
    }

    /// The last used first.
    pub fn windows(&self) -> &[Window] {
        &self.windows
    }

    pub fn window(&self, id: WindowId) -> Option<&Window> {
        self.windows.iter().find(|w| w.id == id)
    }

    pub fn tab(&self, id: TabId) -> Option<&Tab> {
        self.windows.iter().flat_map(|w| &w.tabs).find(|t| t.id == id)
    }

    pub fn panes(&self) -> impl Iterator<Item = (Pane, Spot)> {
        self.windows.iter().flat_map(|w| {
            w.tabs.iter().flat_map(|t| {
                let spot = Spot { window: w.id, tab: t.id };
                t.trees().flat_map(Node::each_pane).map(move |p| (p, spot))
            })
        })
    }

    /// What a pane shows.
    pub fn content(&self, pane: PaneId) -> Option<ContentId> {
        self.pane_where(|p| p.id == pane).map(|(p, _)| p.content)
    }

    /// The pane that shows this, and where it is.
    pub fn showing(&self, content: ContentId) -> Option<(Pane, Spot)> {
        self.pane_where(|p| p.content == content)
    }

    fn pane_where(&self, wanted: impl Fn(&Pane) -> bool) -> Option<(Pane, Spot)> {
        self.windows.iter().find_map(|w| {
            w.tabs.iter().find_map(|t| {
                let pane = t.trees().find_map(|tree| tree.pane_where(&wanted))?;
                Some((pane, Spot { window: w.id, tab: t.id }))
            })
        })
    }

    /// The pane that gets the keyboard, unless there is no window.
    pub fn focused(&self) -> Option<PaneId> {
        self.windows.first().map(|w| w.active().focused())
    }

    pub fn spot(&self, pane: PaneId) -> Option<Spot> {
        let found = self.find(Part::Pane(pane))?;
        let window = &self.windows[found.window];
        Some(Spot { window: window.id, tab: window.tabs[found.tab].id })
    }

    pub(crate) fn panes_of(&self, part: Part) -> Option<Vec<PaneId>> {
        let found = self.find(part)?;
        let node = self.windows[found.window].tabs[found.tab].find(found.node)?;
        Some(node.panes().iter().map(|p| p.id).collect())
    }

    fn find(&self, part: Part) -> Option<Found> {
        self.windows.iter().enumerate().find_map(|(window, w)| {
            w.tabs.iter().enumerate().find_map(|(tab, t)| {
                let root = match &t.root {
                    Node::Pane(p) => Part::Pane(p.id),
                    Node::Split(s) => Part::Split(s.id()),
                };
                if part == Part::Tab(t.id) || part == root && t.floats.is_empty() {
                    return Some(Found { window, tab, node: root, whole: true });
                }
                t.find(part).map(|_| Found { window, tab, node: part, whole: false })
            })
        })
    }

    pub(crate) fn holding(&mut self, part: Part) -> Option<&mut Tab> {
        let found = self.find(part)?;
        self.changes();
        Some(&mut self.windows[found.window].tabs[found.tab])
    }

    pub(crate) fn fresh_id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    /// Opens a pane and focuses it.
    pub fn open(&mut self, content: ContentId, place: Place) -> Result<(PaneId, Change), Refusal> {
        let mut next = self.clone();
        let pane = Pane { id: PaneId(next.fresh_id()), content };
        let tab = Tab { id: TabId(next.fresh_id()), root: Node::Pane(pane), floats: Vec::new(), recent: vec![pane.id], zoomed: false, name: None, colors: TabColors::default(), formats: Formats::default(), group: None, names: Vec::new(), sizes: None };
        next.put(tab, place)?;
        Ok((pane.id, self.commit(next)?))
    }

    /// Lets a pane show something else in its place.
    pub fn renew(&mut self, id: PaneId, content: ContentId) -> Result<(), Refusal> {
        let tab = self.holding(Part::Pane(id)).ok_or(Refusal::NoSuchPart)?;
        tab.trees_mut().for_each(|tree| tree.panes_mut(&mut |pane| {
            if pane.id == id {
                pane.content = content;
            }
        }));
        Ok(())
    }

    /// Takes a part out and puts it somewhere else. Focus follows it.
    pub fn rearrange(&mut self, part: Part, place: Place) -> Result<Change, Refusal> {
        let next = self.rearranged(part, place)?;
        self.commit(next)
    }

    fn rearranged(&self, part: Part, mut place: Place) -> Result<Self, Refusal> {
        let found = self.find(part).ok_or(Refusal::NoSuchPart)?;
        let home = &self.windows[found.window];
        let own = &home.tabs[found.tab];
        let inside = |pane| if found.whole { own.recent.contains(&pane) } else { own.find(found.node).is_some_and(|n| n.has_pane(pane)) };
        match place {
            Place::Beside(pane, _) | Place::Swap(pane) if inside(pane) => return Err(Refusal::IntoItself),
            Place::Edge(tab, _) | Place::Over(tab, _) if found.whole && tab == own.id => return Err(Refusal::IntoItself),
            Place::NewWindow if found.whole && home.tabs.len() == 1 => return Err(Refusal::AlreadyThere),
            Place::Bar(window, index) if window == home.id && index > home.tabs.len() => return Err(Refusal::NoSuchPlace),
            _ => {}
        }
        if found.whole {
            place = home.without(found.tab, place)?;
        }
        let mut next = self.clone();
        let floats = |tab: &Tab| tab.floats.iter().position(|f| is(&f.root, found.node));
        if let Place::Swap(pane) = place {
            next.swap(&found, pane)?;
        } else if let Place::Over(tab, room) = place
            && tab == own.id
            && let Some(at) = floats(own)
        {
            let tab = &mut next.windows[found.window].tabs[found.tab];
            tab.floats[at].room = room;
            let focus = tab.recent.iter().copied().find(|p| tab.floats[at].has(*p)).ok_or(Refusal::NoSuchPart)?;
            next.focus_pane(focus)?;
        } else {
            let taken = next.take(&found);
            next.put(taken, place)?;
        }
        if self.same_arrangement(&next) { Err(Refusal::AlreadyThere) } else { Ok(next) }
    }

    /// Closes a part. Focus returns to what was used before it.
    pub fn close(&mut self, part: Part) -> Result<Change, Refusal> {
        self.take_out(part).map(|t| t.1)
    }

    /// Closes a part, and gives what [`Session::bring_back`] needs.
    pub fn take_out(&mut self, part: Part) -> Result<(Closed, Change), Refusal> {
        let found = self.find(part).ok_or(Refusal::NoSuchPart)?;
        let window = &self.windows[found.window];
        let tab = &window.tabs[found.tab];
        let group = tab.group.and_then(|g| Some((window.group(g)?.clone(), found.tab - window.span(g)?.start)));
        let from = if found.whole { From::Bar(window.id, found.tab, group) } else { From::Tab(Box::new(tab.clone())) };
        let mut next = self.clone();
        let taken = next.take(&found);
        Ok((Closed { tabs: vec![taken], from }, self.commit(next)?))
    }

    pub fn close_window(&mut self, id: WindowId) -> Result<Change, Refusal> {
        self.take_out_window(id).map(|t| t.1)
    }

    /// Closes a window, and gives what [`Session::bring_back`] needs.
    pub fn take_out_window(&mut self, id: WindowId) -> Result<(Closed, Change), Refusal> {
        let window = self.window(id).ok_or(Refusal::NoSuchPart)?;
        let used = |t: &Tab| window.recent.iter().position(|r| *r == t.id);
        let closed = Closed { from: From::Window(window.tabs.iter().filter_map(used).collect(), window.groups.clone()), tabs: window.tabs.clone() };
        let mut next = self.clone();
        next.windows.retain(|w| w.id != id);
        Ok((closed, self.commit(next)?))
    }

    /// Opens again what was closed, where it was if that is as it was left. Else it is a
    /// tab in the window used last, or a window if there is none. A tab returns to its group
    /// wherever that is now, and brings it back if it is gone.
    pub fn bring_back(&mut self, mut closed: Closed) -> Result<Change, Refusal> {
        let mut next = self.clone();
        let end = next.windows.first().map_or(Place::NewWindow, |w| Place::Bar(w.id, w.tabs.len()));
        match closed.from {
            From::Window(used, mut groups) => {
                // A tab closed before the window may have brought one back elsewhere meanwhile.
                for group in &mut groups {
                    if next.home_of(group.id).is_none() {
                        continue;
                    }
                    let id = GroupId(next.fresh_id());
                    closed.tabs.iter_mut().filter(|t| t.group == Some(group.id)).for_each(|t| t.group = Some(id));
                    group.id = id;
                }
                let id = WindowId(next.fresh_id());
                let mut recent: Vec<_> = used.into_iter().zip(closed.tabs.iter().map(|t| t.id)).collect();
                recent.sort_unstable();
                next.windows.insert(0, Window { id, recent: recent.into_iter().map(|r| r.1).collect(), tabs: closed.tabs, groups, chosen: Vec::new() });
            }
            From::Bar(window, index, group) => {
                let home = group.as_ref().and_then(|(g, at)| Some(Place::Group(g.id, (*at).min(next.home_of(g.id)?.members(g.id).len()))));
                // It was not in a group that has closed around its place since.
                let place = home.unwrap_or_else(|| next.window(window).map_or(end, |w| Place::Bar(window, w.outside(index.min(w.tabs.len())))));
                for tab in closed.tabs {
                    let id = tab.id;
                    next.put(tab, place)?;
                    if let Some((group, _)) = group.clone().filter(|_| home.is_none()) {
                        next.regain(id, group);
                    }
                }
            }
            From::Tab(before) => {
                let taken: Vec<_> = closed.tabs.iter().flat_map(|t| t.recent.iter().copied()).collect();
                let mut left = before.clone();
                // A part of a split has no id of its own once it is out, so its panes go.
                let gone = taken.iter().all(|id| left.take(&|n| n.is_pane(*id)).is_some());
                match next.holding(Part::Tab(before.id)).filter(|tab| gone && tab.same_shape(&left)) {
                    Some(tab) => {
                        let now = std::mem::take(&mut tab.floats);
                        tab.zoomed &= tab.root == before.root;
                        tab.root = before.root;
                        tab.floats = before.floats;
                        // What was moved or hidden since stays so.
                        for float in &mut tab.floats {
                            if let Some(now) = now.iter().find(|f| f.id == float.id) {
                                (float.room, float.hidden, float.full) = (now.room, now.hidden, now.full);
                            }
                        }
                        tab.absorb(taken.clone());
                        next.focus_pane(taken[0])?;
                    }
                    None => closed.tabs.into_iter().try_for_each(|tab| next.put(tab, end))?,
                }
            }
        }
        self.commit(next)
    }

    /// What was closed, given in the order in which it went, as it would come back where nothing
    /// else is open. That is how it is written down.
    pub fn alone(&self, closed: &[Closed]) -> Result<Self, Refusal> {
        let mut alone = Self { windows: Vec::new(), last_id: self.last_id, state: self.state };
        closed.iter().rev().try_for_each(|c| alone.bring_back(c.clone()).map(drop))?;
        Ok(alone)
    }

    /// Puts a float out of sight, and what was used before it gets the keyboard. Its
    /// programs go on, and focusing one of its panes shows it again.
    pub fn hide(&mut self, id: FloatId) -> Result<(), Refusal> {
        let tab = self.floating(id)?;
        tab.floats.iter_mut().filter(|f| f.id == id).for_each(|f| f.hidden = true);
        tab.settle();
        Ok(())
    }

    /// Gives a float a name to ask for it by, or none.
    pub fn name_float(&mut self, id: FloatId, name: Option<String>) -> Result<(), Refusal> {
        self.floating(id)?.floats.iter_mut().filter(|f| f.id == id).for_each(|f| f.name.clone_from(&name));
        Ok(())
    }

    /// Moves a float so that its corner is at a point, or as near as the tab allows.
    pub fn move_float(&mut self, id: FloatId, (x, y): (i32, i32), frame: &Frame) -> Result<(), Refusal> {
        self.place_float(id, |room| room.moved(x, y, frame))
    }

    /// Brings one edge of a float to a place, or as near as whole cells allow. The
    /// other edges stay.
    pub fn stretch_float(&mut self, id: FloatId, side: Side, to: i32, frame: &Frame) -> Result<(), Refusal> {
        self.place_float(id, |room| room.stretched(side, to, frame))
    }

    fn place_float(&mut self, id: FloatId, place: impl Fn(Room) -> Room) -> Result<(), Refusal> {
        let float = self.floating(id)?.floats.iter_mut().find(|f| f.id == id).ok_or(Refusal::NoSuchPart)?;
        let room = place(float.room);
        if room == float.room {
            return Err(Refusal::AlreadyThere);
        }
        float.room = room;
        Ok(())
    }

    fn floating(&mut self, id: FloatId) -> Result<&mut Tab, Refusal> {
        self.changes();
        self.windows.iter_mut().flat_map(|w| &mut w.tabs).find(|t| t.floats.iter().any(|f| f.id == id)).ok_or(Refusal::NoSuchPart)
    }

    /// Gives a tab a name of the person's, or with none, lets its programs name it again. Of
    /// several that were joined it is the one whose name shows.
    pub fn name_tab(&mut self, id: TabId, name: Option<String>) -> Result<(), Refusal> {
        self.call_tab(id, name.map(Name::Given))
    }

    /// Gives the stripe of a tab a colour of the person's, or with none, takes it away.
    pub fn color_tab(&mut self, id: TabId, color: Option<String>) -> Result<(), Refusal> {
        self.holding(Part::Tab(id)).ok_or(Refusal::NoSuchPart)?.colors.stripe = color;
        Ok(())
    }

    /// Gives a tab all of its colours at once, in place of those it has.
    pub fn dress_tab(&mut self, id: TabId, colors: TabColors) -> Result<(), Refusal> {
        self.holding(Part::Tab(id)).ok_or(Refusal::NoSuchPart)?.colors = colors;
        Ok(())
    }

    /// Has the title of a tab put together in this way. An empty format goes by the settings.
    pub fn format_tab(&mut self, id: TabId, formats: Formats) -> Result<(), Refusal> {
        self.holding(Part::Tab(id)).ok_or(Refusal::NoSuchPart)?.formats = formats;
        Ok(())
    }

    /// Gives a tab a name that a program found, or takes that away. One that the person gave
    /// stays.
    pub fn name_tab_for_now(&mut self, id: TabId, name: Option<String>) -> Result<(), Refusal> {
        let tab = self.tab(id).ok_or(Refusal::NoSuchPart)?;
        if tab.named().is_some_and(|n| !n.is_auto()) {
            return Ok(());
        }
        self.call_tab(id, name.map(|auto| Name::Auto { auto }))
    }

    fn call_tab(&mut self, id: TabId, name: Option<Name>) -> Result<(), Refusal> {
        let tab = self.holding(Part::Tab(id)).ok_or(Refusal::NoSuchPart)?;
        match tab.names.iter().find(|(p, _)| *p == tab.focused()).map(|(_, old)| old.clone()) {
            Some(old) => tab.names.iter_mut().filter(|(_, n)| *n == old).for_each(|(_, n)| n.clone_from(&name)),
            None => tab.name = name,
        }
        tab.settle();
        Ok(())
    }

    /// Makes a changed copy the session, unless it breaks a limit.
    pub(crate) fn commit(&mut self, mut next: Self) -> Result<Change, Refusal> {
        next.windows.retain(|w| !w.tabs.is_empty());
        next.windows.iter_mut().for_each(Window::settle_groups);
        // Which tabs show depends on the groups.
        next.windows.iter_mut().for_each(Window::settle_choice);
        let mut tabs = next.windows.iter().flat_map(|w| &w.tabs);
        if tabs.any(|t| t.trees().any(|tree| tree.depth() > MAX_DEPTH)) {
            return Err(Refusal::TooDeep);
        }
        if next.windows.iter().flat_map(|w| &w.tabs).map(|t| t.recent.len()).sum::<usize>() > MAX_PANES {
            return Err(Refusal::TooMany);
        }
        let change = Change::between(self, &next);
        next.changes();
        *self = next;
        Ok(change)
    }

    /// Takes a part out, as a tab that is in no window. A window left without
    /// tabs stays until the change is committed, as the part may return to it.
    fn take(&mut self, found: &Found) -> Tab {
        let id = TabId(self.fresh_id());
        let window = &mut self.windows[found.window];
        let tab = &mut window.tabs[found.tab];
        if !found.whole
            && let Some(root) = tab.take(&|n| is(n, found.node))
        {
            let (recent, left) = tab.recent.iter().partition(|p| root.has_pane(**p));
            tab.recent = left;
            let part = tab.parted(id, root, recent);
            tab.settle();
            return part;
        }
        let tab = window.tabs.remove(found.tab);
        window.recent.retain(|t| *t != tab.id);
        tab
    }

    pub(crate) fn put(&mut self, mut part: Tab, place: Place) -> Result<(), Refusal> {
        part.group = None;
        let focus = part.recent[0];
        let id = self.fresh_id();
        let split = SplitId(id);
        match place {
            Place::Beside(pane, side) => {
                let tab = self.holding(Part::Pane(pane)).ok_or(Refusal::NoSuchPlace)?;
                tab.join_names(&part);
                tab.zoomed &= !tab.root.has_pane(pane);
                tab.trees_mut().any(|tree| tree.replace(&|n| n.is_pane(pane), &|n| n.beside(side, part.root.clone(), (1, 1), split)));
                tab.floats.extend(part.floats);
                tab.absorb(part.recent);
            }
            Place::Edge(id, side) => {
                let tab = self.holding(Part::Tab(id)).ok_or(Refusal::NoSuchPlace)?;
                tab.join_names(&part);
                // Every row or column counts the same, the new ones too.
                let weights = (tab.root.places(side.axis()), part.root.places(side.axis()));
                tab.root = std::mem::replace(&mut tab.root, Node::BLANK).beside(side, part.root, weights, split);
                tab.zoomed = false;
                tab.floats.extend(part.floats);
                tab.absorb(part.recent);
            }
            Place::Over(over, room) => {
                let tab = self.holding(Part::Tab(over)).ok_or(Refusal::NoSuchPlace)?;
                tab.join_names(&part);
                tab.floats.push(Float { id: FloatId(id), root: part.root, room, hidden: false, full: false, name: None });
                tab.floats.extend(part.floats);
                tab.absorb(part.recent);
            }
            Place::Bar(id, index) => {
                let window = self.windows.iter_mut().find(|w| w.id == id && index <= w.tabs.len()).ok_or(Refusal::NoSuchPlace)?;
                part.group = window.around(index);
                window.recent.push(part.id);
                window.tabs.insert(index, part);
            }
            Place::Group(id, at) => {
                let (window, span) = self.windows.iter_mut().find_map(|w| w.span(id).map(|s| (w, s))).ok_or(Refusal::NoSuchGroup)?;
                if at > span.len() {
                    return Err(Refusal::NoSuchPlace);
                }
                part.group = Some(id);
                window.recent.push(part.id);
                window.tabs.insert(span.start + at, part);
            }
            Place::NewWindow => {
                let id = WindowId(self.fresh_id());
                self.windows.push(Window { id, recent: vec![part.id], tabs: vec![part], groups: Vec::new(), chosen: Vec::new() });
            }
            // There is nothing to give in exchange.
            Place::Swap(_) => return Err(Refusal::NoSuchPlace),
        }
        self.focus_pane(focus)
    }

    fn swap(&mut self, found: &Found, pane: PaneId) -> Result<(), Refusal> {
        let other = self.find(Part::Pane(pane)).ok_or(Refusal::NoSuchPlace)?;
        let there = &self.windows[other.window].tabs[other.tab];
        let given = there.find(Part::Pane(pane)).ok_or(Refusal::NoSuchPlace)?.clone();
        let home = &mut self.windows[found.window].tabs[found.tab];
        let part = home.find(found.node).ok_or(Refusal::NoSuchPart)?.clone();
        let moved: Vec<_> = home.recent.iter().copied().filter(|p| part.has_pane(*p)).collect();
        let focus = moved[0];
        // Both may be in one tree, so the part's place is held until the pane
        // has left its own.
        home.trees_mut().any(|tree| tree.replace(&|n| is(n, found.node), &|_| Node::BLANK));
        self.windows[other.window].tabs[other.tab].trees_mut().any(|tree| tree.replace(&|n| n.is_pane(pane), &|_| part.clone()));
        self.windows[found.window].tabs[found.tab].trees_mut().any(|tree| tree.replace(&|n| *n == Node::BLANK, &|_| given.clone()));
        if (found.window, found.tab) != (other.window, other.tab) {
            self.windows[found.window].tabs[found.tab].exchange(&moved, &[pane]);
            self.windows[other.window].tabs[other.tab].exchange(&[pane], &moved);
        }
        self.focus_pane(focus)
    }

    /// Whether the same panes are in the same places. Sizes in a split do not count: a
    /// pane dropped where it already was should not be resized by that. Nor does which
    /// float is on top.
    pub(crate) fn same_arrangement(&self, other: &Self) -> bool {
        let same = |a: &Tab, b: &Tab| {
            let stays = |f: &Float| b.floats.iter().any(|g| f.id == g.id && f.room == g.room);
            a.id == b.id && a.group == b.group && a.same_shape(b) && a.floats.iter().all(stays)
        };
        self.windows.len() == other.windows.len()
            && self.windows.iter().all(|a| {
                other.window(a.id).is_some_and(|b| a.tabs.len() == b.tabs.len() && a.tabs.iter().zip(&b.tabs).all(|(a, b)| same(a, b)))
            })
    }

    /// Focuses a pane, its tab and its window. A float comes to the top with it.
    pub fn focus_pane(&mut self, id: PaneId) -> Result<(), Refusal> {
        let tab = self.holding(Part::Pane(id)).ok_or(Refusal::NoSuchPart)?;
        if let Some(at) = tab.floats.iter().position(|f| f.has(id)) {
            tab.floats[at].hidden = false;
            tab.floats[at..].rotate_left(1);
        }
        tab.settle();
        to_front(&mut tab.recent, |p| *p == id);
        let tab = tab.id;
        self.focus_tab(tab)
    }

    /// Makes a tab active and focuses its window.
    pub fn focus_tab(&mut self, id: TabId) -> Result<(), Refusal> {
        let window = self.windows.iter_mut().find(|w| w.recent.contains(&id)).ok_or(Refusal::NoSuchPart)?;
        to_front(&mut window.recent, |t| *t == id);
        window.settle_choice();
        let window = window.id;
        self.focus_window(window)
    }

    pub fn focus_window(&mut self, id: WindowId) -> Result<(), Refusal> {
        self.window(id).ok_or(Refusal::NoSuchPart)?;
        self.changes();
        to_front(&mut self.windows, |w| w.id == id);
        Ok(())
    }

    /// Lets the focused pane fill its tab, or the float it is in, or ends that. A tab
    /// with one pane is already full. Says whether the tab is now zoomed.
    pub fn toggle_zoom(&mut self, id: TabId) -> Result<bool, Refusal> {
        let tab = self.holding(Part::Tab(id)).ok_or(Refusal::NoSuchPart)?;
        let focused = tab.focused();
        match tab.floats.iter_mut().find(|f| f.has(focused)) {
            Some(float) => float.full = !float.full,
            None => tab.zoomed = !tab.zoomed && matches!(tab.root, Node::Split(_)),
        }
        Ok(tab.is_zoomed())
    }

    /// Moves a divider to start at `to`, or as near as the minimums of its two
    /// neighbours allow. Only those two change size.
    pub fn move_divider(&mut self, id: DividerId, to: i32, frame: &Frame) -> Result<(), Refusal> {
        let tab = self.holding(Part::Split(id.split)).ok_or(Refusal::NoSuchPart)?;
        let (tree, frame) = tab.tree_mut(|n| n.is_split(id.split), frame).ok_or(Refusal::NoSuchPart)?;
        match move_divider(tree, id, to, &frame) {
            Some(true) => Ok(()),
            Some(false) => Err(Refusal::AlreadyThere),
            None => Err(Refusal::NoSuchPart),
        }
    }

    /// Moves the divider nearest to a pane towards one side, for resizing from
    /// the keyboard. A zoomed tab shows no dividers, so there is none to move. In a float
    /// without one it is the float's far edge that moves.
    pub fn nudge(&mut self, pane: PaneId, side: Side, by: u32, frame: &Frame) -> Result<(), Refusal> {
        let tab = self.holding(Part::Pane(pane)).ok_or(Refusal::NoSuchPart)?;
        let away = |at: i32| if side.leads() { at.saturating_sub_unsigned(by) } else { at.saturating_add_unsigned(by) };
        let Some(id) = tab.trees().find_map(|tree| divider_by(tree, pane, side.axis())) else {
            let float = tab.float_of(pane).filter(|f| !f.full && !f.hidden).ok_or(Refusal::NoSuchPlace)?;
            let far = if side.axis() == Axis::Row { Side::Right } else { Side::Bottom };
            let (id, edge) = (float.id, float.room.rect(frame).end(side.axis()));
            return self.stretch_float(id, far, away(edge), frame);
        };
        let rect = tab.layout(frame).divider(id).ok_or(Refusal::NoSuchPlace)?;
        let at = match side.axis() {
            Axis::Row => rect.x,
            Axis::Column => rect.y,
        };
        self.move_divider(id, away(at), frame)
    }

    /// Gives the two neighbours of a divider the same share.
    pub fn even_out(&mut self, id: DividerId) -> Result<(), Refusal> {
        let tab = self.holding(Part::Split(id.split)).ok_or(Refusal::NoSuchPart)?;
        let split = tab.trees_mut().find_map(|tree| tree.split_mut(id.split)).filter(|s| id.after < s.parts().len() - 1).ok_or(Refusal::NoSuchPart)?;
        split.even_out(id.after);
        Ok(())
    }

    /// Gives everything in a row or column the same share: that of a pane, the
    /// one a split is, or each one in a tab. For a pane this leaves alone what
    /// was sized by hand further in, so it suits doing it on every split.
    pub fn equalise(&mut self, part: Part) -> Result<(), Refusal> {
        let tab = self.holding(part).ok_or(Refusal::NoSuchPart)?;
        tab.trees_mut().for_each(|tree| tree.splits_mut(&mut |split| {
            let meant = match part {
                Part::Pane(id) => split.parts().iter().any(|(_, n)| n.is_pane(id)),
                Part::Split(id) => split.id() == id,
                Part::Tab(_) => true,
            };
            if meant {
                split.equalise();
            }
        }));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a session can hold: splits in splits, tabs, and floats.
    fn session() -> Session {
        let mut session = Session::default();
        let (first, _) = session.open(ContentId(100), Place::NewWindow).unwrap();
        let spot = session.spot(first).unwrap();
        let (second, _) = session.open(ContentId(101), Place::Beside(first, Side::Right)).unwrap();
        session.open(ContentId(102), Place::Beside(second, Side::Bottom)).unwrap();
        session.open(ContentId(103), Place::Beside(first, Side::Top)).unwrap();
        session.open(ContentId(104), Place::Bar(spot.window, 1)).unwrap();
        session.open(ContentId(105), Place::Over(spot.tab, Room::default())).unwrap();
        session.open(ContentId(106), Place::NewWindow).unwrap();
        session
    }

    #[test]
    fn a_pane_is_found_wherever_it_is() {
        let session = session();
        assert_eq!(session.panes().count(), 7);
        for (pane, spot) in session.panes() {
            assert_eq!(session.content(pane.id), Some(pane.content));
            assert_eq!(session.showing(pane.content), Some((pane, spot)));
            assert_eq!(session.spot(pane.id), Some(spot));
        }
        for tab in session.windows().iter().flat_map(|w| w.tabs()) {
            assert_eq!(tab.current().map(|p| p.id), Some(tab.focused()));
        }
        assert_eq!((session.content(PaneId(0)), session.showing(ContentId(0))), (None, None));
    }

    #[test]
    fn a_pane_that_shows_something_else_stays_where_it_is() {
        let before = session();
        for (pane, spot) in before.panes() {
            let mut session = before.clone();
            session.renew(pane.id, ContentId(200)).unwrap();
            assert_eq!(session.showing(ContentId(200)), Some((Pane { content: ContentId(200), ..pane }, spot)));
            assert_eq!((session.showing(pane.content), session.focused()), (None, before.focused()));
            session.renew(pane.id, pane.content).unwrap();
            assert!(session.same_arrangement(&before) && session.panes().eq(before.panes()), "nothing else was to change");
        }
        assert_eq!(session().renew(PaneId(0), ContentId(200)), Err(Refusal::NoSuchPart));
    }

    #[test]
    fn panes_come_in_the_order_of_their_tabs() {
        let session = session();
        let by_tab: Vec<_> = session.windows().iter().flat_map(|w| w.tabs()).flat_map(|t| t.panes()).collect();
        assert_eq!(session.panes().map(|(p, _)| p).collect::<Vec<_>>(), by_tab);
        let (_, first) = session.showing(ContentId(100)).unwrap();
        let there: Vec<_> = session.tab(first.tab).unwrap().panes().iter().map(|p| p.content.0).collect();
        assert_eq!(there, [103, 100, 101, 102, 105], "those that float come last");
    }
}
