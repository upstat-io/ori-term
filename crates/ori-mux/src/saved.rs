//! A session written down: for restoring it, and for layouts written by hand.
//!
//! Ids are left out, since a restored session gets new ones. `C` is what stands
//! for a pane's content: the app describes contents in its own words when it
//! saves, and hands out ids for them when it restores.
//!
//! A tab in JSON, where weights are relative and default to one:
//!
//! ```json
//! {"row": [{"weight": 2, "pane": "editor"}, {"column": [{"pane": "logs"}, {"pane": "shell"}]}]}
//! ```

use crate::floating::{Float, FloatId, Room};
use crate::session::{Change, Name, Place, Refusal, Session, Tab, TabColors, TabId, Window, WindowId};
use crate::title::Formats;
use crate::tree::{Axis, ContentId, MAX_DEPTH, MAX_PANES, Node, Pane, PaneId, SplitId, WHOLE};
use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedSession<C> {
    /// The last used first.
    pub windows: Vec<SavedWindow<C>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedWindow<C> {
    pub tabs: Vec<SavedTab<C>>,
    /// Tabs by index, the last used first. Those left out follow in order.
    #[serde(default)]
    pub recent: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedTab<C> {
    #[serde(flatten)]
    pub root: SavedNode<C>,
    /// The one on top last.
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub floats: Vec<SavedFloat<C>>,
    /// Panes by their order in the tree and then in the floats, the last used first.
    /// Those left out follow in order.
    #[serde(default)]
    pub recent: Vec<usize>,
    #[serde(default)]
    pub zoomed: bool,
    /// What the person calls it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// What panes brought along from tabs that were joined to it, by the same order as in
    /// `recent`. None goes by its program. A name that a program found is here for every pane.
    #[serde(default = "Vec::new", skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<(usize, Option<Name>)>,
}

/// Its size as shares of the tab, and in `x` and `y` how much of the rest is before it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedFloat<C> {
    #[serde(flatten)]
    pub root: SavedNode<C>,
    #[serde(default = "most")]
    pub width: f64,
    #[serde(default = "most")]
    pub height: f64,
    #[serde(default = "half")]
    pub x: f64,
    #[serde(default = "half")]
    pub y: f64,
    #[serde(default)]
    pub hidden: bool,
    /// Whether it fills the tab while it has the keyboard.
    #[serde(default)]
    pub zoomed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SavedNode<C> {
    Pane(C),
    Row(Vec<SavedChild<C>>),
    Column(Vec<SavedChild<C>>),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SavedChild<C> {
    #[serde(default = "one")]
    pub weight: f64,
    #[serde(flatten)]
    pub node: SavedNode<C>,
}

/// The group that a tab is in. It is for the first pane of each member, in the app's own words
/// for a pane: versions that do not know it pass over it there, while in a tab or a window it
/// would cost them the whole file. The id only says which members belong together.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedGroup {
    pub id: u64,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub folded: bool,
}

/// Wide enough for the smallest share a split can have.
const WEIGHTS: std::ops::RangeInclusive<f64> = 1e-12..=1e12;

fn one() -> f64 {
    1.0
}

fn most() -> f64 {
    0.8
}

fn half() -> f64 {
    0.5
}

/// What is wrong with a saved layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Invalid {
    /// A window without tabs, or a split without children.
    Empty,
    /// A weight that is not a number in the range allowed.
    Weight,
    /// A place or size of a float that is no share.
    Room,
    /// An index that names nothing, or names the same thing twice.
    Recent(usize),
    TooDeep,
    TooMany,
}

impl fmt::Display for Invalid {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("a window has no tabs, or a split is empty"),
            Self::Weight => f.write_str("pane `weight` must be a number above 0, neither too small nor too large"),
            Self::Room => f.write_str("floating pane position and size must each be between 0 and 1"),
            Self::Recent(index) => write!(f, "`recent` lists tab {index}, which does not exist or is listed twice"),
            Self::TooDeep => write!(f, "splits are more than {MAX_DEPTH} levels deep"),
            Self::TooMany => write!(f, "workspace has more than {MAX_PANES} panes"),
        }
    }
}

impl std::error::Error for Invalid {}

impl<C> SavedSession<C> {
    /// The same layout with other contents.
    pub fn map<D>(self, mut with: impl FnMut(C) -> D) -> SavedSession<D> {
        let window = |w: SavedWindow<C>| SavedWindow { tabs: w.tabs.into_iter().map(|t| t.map(&mut with)).collect(), recent: w.recent };
        SavedSession { windows: self.windows.into_iter().map(window).collect() }
    }

    /// What all panes hold, in the order of `map`.
    pub fn contents(&self) -> Vec<&C> {
        let mut all = Vec::new();
        for tab in self.windows.iter().flat_map(|w| &w.tabs) {
            tab.root.contents(&mut all);
            tab.floats.iter().for_each(|f| f.root.contents(&mut all));
        }
        all
    }
}

impl<C> SavedTab<C> {
    /// The same layout with other contents.
    pub fn map<D>(self, mut with: impl FnMut(C) -> D) -> SavedTab<D> {
        let root = self.root.map(&mut with);
        let floats = self.floats.into_iter().map(|f| SavedFloat { root: f.root.map(&mut with), width: f.width, height: f.height, x: f.x, y: f.y, hidden: f.hidden, zoomed: f.zoomed, name: f.name });
        SavedTab { root, floats: floats.collect(), recent: self.recent, zoomed: self.zoomed, name: self.name, names: self.names }
    }
}

impl<C> SavedNode<C> {
    fn contents<'a>(&'a self, all: &mut Vec<&'a C>) {
        match self {
            Self::Row(children) | Self::Column(children) => children.iter().for_each(|c| c.node.contents(all)),
            Self::Pane(content) => all.push(content),
        }
    }

    fn map<D>(self, with: &mut dyn FnMut(C) -> D) -> SavedNode<D> {
        let mut all = |children: Vec<SavedChild<C>>| children.into_iter().map(|c| SavedChild { weight: c.weight, node: c.node.map(with) }).collect();
        match self {
            Self::Row(children) => SavedNode::Row(all(children)),
            Self::Column(children) => SavedNode::Column(all(children)),
            Self::Pane(content) => SavedNode::Pane(with(content)),
        }
    }
}

impl From<&Node> for SavedNode<ContentId> {
    fn from(node: &Node) -> Self {
        match node {
            Node::Pane(pane) => Self::Pane(pane.content),
            Node::Split(split) => {
                let children = split.children().map(|(weight, node)| SavedChild { weight, node: node.into() }).collect();
                match split.axis() {
                    Axis::Row => Self::Row(children),
                    Axis::Column => Self::Column(children),
                }
            }
        }
    }
}

impl From<&Tab> for SavedTab<ContentId> {
    fn from(tab: &Tab) -> Self {
        let panes = tab.panes();
        let recent = tab.recent.iter().filter_map(|r| panes.iter().position(|p| p.id == *r)).collect();
        let float = |f: &Float| {
            let ((width, height), (x, y)) = (f.room.size(), f.room.at());
            SavedFloat { root: (&f.root).into(), width, height, x, y, hidden: f.hidden, zoomed: f.full, name: f.name.clone() }
        };
        let mut names: Vec<_> = tab.names.iter().filter_map(|(p, name)| Some((panes.iter().position(|own| own.id == *p)?, name.clone()))).collect();
        let (given, auto) = match tab.name.clone() {
            Some(Name::Given(name)) => (Some(name), None),
            auto => (None, auto),
        };
        if auto.is_some() {
            for at in 0..panes.len() {
                if !names.iter().any(|(own, _)| *own == at) {
                    names.push((at, auto.clone()));
                }
            }
        }
        Self { root: (&tab.root).into(), floats: tab.floats.iter().map(float).collect(), recent, zoomed: tab.zoomed, name: given, names }
    }
}

impl From<&Session> for SavedSession<ContentId> {
    fn from(session: &Session) -> Self {
        let window = |w: &Window| SavedWindow {
            tabs: w.tabs.iter().map(Into::into).collect(),
            recent: w.recent.iter().filter_map(|r| w.tabs.iter().position(|t| t.id == *r)).collect(),
        };
        Self { windows: session.windows.iter().map(window).collect() }
    }
}

impl TryFrom<SavedSession<ContentId>> for Session {
    type Error = Refusal;

    fn try_from(saved: SavedSession<ContentId>) -> Result<Self, Refusal> {
        let mut session = Self::default();
        session.open_windows(saved)?;
        Ok(session)
    }
}

impl Session {
    /// Opens whole windows before those that are there, and names them in their order.
    pub fn open_windows(&mut self, saved: SavedSession<ContentId>) -> Result<Vec<WindowId>, Refusal> {
        let mut next = self.clone();
        let mut room = MAX_PANES;
        let mut windows = Vec::new();
        for window in saved.windows {
            if window.tabs.is_empty() {
                return Err(Invalid::Empty.into());
            }
            let tabs = window.tabs.into_iter().map(|t| next.build_tab(t, &mut room)).collect::<Result<Vec<_>, _>>()?;
            let ids: Vec<_> = tabs.iter().map(|t| t.id).collect();
            let recent = in_order(&ids, &window.recent)?;
            let id = WindowId(next.fresh_id());
            windows.push(Window { id, tabs, recent, groups: Vec::new(), chosen: Vec::new() });
        }
        let ids = windows.iter().map(|w| w.id).collect();
        next.windows.splice(0..0, windows);
        self.commit(next)?;
        Ok(ids)
    }

    /// Opens a whole layout at once, as one part.
    pub fn open_saved(&mut self, tab: SavedTab<ContentId>, place: Place) -> Result<Change, Refusal> {
        let mut next = self.clone();
        let tab = next.build_tab(tab, &mut { MAX_PANES })?;
        next.put(tab, place)?;
        self.commit(next)
    }

    fn build_tab(&mut self, saved: SavedTab<ContentId>, room: &mut usize) -> Result<Tab, Invalid> {
        let root = self.build(saved.root, 0, room)?;
        let mut floats = Vec::with_capacity(saved.floats.len());
        for float in saved.floats {
            if [float.width, float.height, float.x, float.y].iter().any(|share| !(0.0..=1.0).contains(share)) {
                return Err(Invalid::Room);
            }
            let root = self.build(float.root, 0, room)?;
            let place = Room::new((float.width, float.height), (float.x, float.y));
            floats.push(Float { id: FloatId(self.fresh_id()), root, room: place, hidden: float.hidden, full: float.zoomed, name: float.name });
        }
        let mut tab = Tab { id: TabId(self.fresh_id()), root, floats, zoomed: saved.zoomed, recent: Vec::new(), name: saved.name.map(Name::Given), colors: TabColors::default(), formats: Formats::default(), group: None, names: Vec::new(), sizes: None };
        let panes: Vec<_> = tab.panes().iter().map(|p| p.id).collect();
        // A name too many is no reason to refuse the rest.
        for (at, name) in saved.names {
            if let Some(pane) = panes.get(at).filter(|p| tab.names.iter().all(|(own, _)| own != *p)) {
                tab.names.push((*pane, name));
            }
        }
        tab.recent = in_order(&panes, &saved.recent)?;
        tab.settle();
        Ok(tab)
    }

    fn build(&mut self, saved: SavedNode<ContentId>, depth: usize, room: &mut usize) -> Result<Node, Invalid> {
        let (axis, children) = match saved {
            SavedNode::Pane(content) => {
                *room = room.checked_sub(1).ok_or(Invalid::TooMany)?;
                return Ok(Node::Pane(Pane { id: PaneId(self.fresh_id()), content }));
            }
            SavedNode::Row(children) => (Axis::Row, children),
            SavedNode::Column(children) => (Axis::Column, children),
        };
        if depth == MAX_DEPTH {
            return Err(Invalid::TooDeep);
        }
        if children.is_empty() {
            return Err(Invalid::Empty);
        }
        // Not a number is in no range.
        if children.iter().any(|c| !WEIGHTS.contains(&c.weight)) {
            return Err(Invalid::Weight);
        }
        let sum: f64 = children.iter().map(|c| c.weight).sum();
        let share = |weight: f64| (weight / sum * f64::from(WHOLE)).round() as u32;
        let children = children.into_iter().map(|c| Ok((share(c.weight), self.build(c.node, depth + 1, room)?))).collect::<Result<_, _>>()?;
        Ok(Node::join(SplitId(self.fresh_id()), axis, children))
    }
}

/// Every item once, those named by index first.
fn in_order<T: Copy + PartialEq>(items: &[T], first: &[usize]) -> Result<Vec<T>, Invalid> {
    let mut out = Vec::with_capacity(items.len());
    for &index in first {
        match items.get(index) {
            Some(item) if !out.contains(item) => out.push(*item),
            _ => return Err(Invalid::Recent(index)),
        }
    }
    let rest: Vec<_> = items.iter().filter(|i| !out.contains(i)).copied().collect();
    out.extend(rest);
    Ok(out)
}
