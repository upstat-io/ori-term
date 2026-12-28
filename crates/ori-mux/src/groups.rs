//! Tabs that stand together under a name.
//!
//! A tab says which group it is in, and its window what that group is called. The members of a
//! group always follow each other in the bar, and a group goes with its last member.
//!
//! One rule says who joins: what is put between two members does, and what is put anywhere else
//! in a bar does not. At the edge of a group both can be meant, so there [`Place::Bar`] means
//! outside, and [`Place::Group`] inside.

use crate::drop::Target;
use crate::layout::Rect;
use crate::saved::SavedGroup;
use crate::session::{Change, Part, Place, Refusal, Session, Tab, TabId, Window, WindowId};
use crate::tree::{Axis, ContentId};
use std::ops::Range;

/// Never given to another in the same session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct GroupId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub(crate) id: GroupId,
    pub(crate) name: String,
    pub(crate) color: Option<String>,
    pub(crate) folded: bool,
}

impl Group {
    pub fn id(&self) -> GroupId {
        self.id
    }

    /// Empty if the person gave it none.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// In the words of whoever chose it, as with the colour of a tab.
    pub fn color(&self) -> Option<&str> {
        self.color.as_deref()
    }

    pub fn is_folded(&self) -> bool {
        self.folded
    }
}

/// What a bar shows, one after the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Row {
    /// Before the first member of a group, whether that shows or not.
    Header(GroupId),
    Tab(TabId),
}

/// A bar with the headers of its groups, in the pixels of its window.
#[derive(Debug, Clone, Copy)]
pub struct Bar<'a> {
    pub window: WindowId,
    pub area: Rect,
    /// The way the rows follow each other.
    pub along: Axis,
    /// Those of [`Window::rows`] that have a place on the screen.
    pub rows: &'a [(Row, Rect)],
}

/// What can be dragged along a bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Carried {
    Part(Part),
    Group(GroupId),
    /// All chosen tabs, held by this one of them.
    Chosen(TabId),
}

impl Bar<'_> {
    fn start(&self, rect: &Rect) -> i32 {
        rect.start(self.along)
    }

    fn end(&self, rect: &Rect) -> i32 {
        rect.end(self.along)
    }

    /// The row at a point, or the last one before it.
    fn row(&self, at: i32) -> Option<&(Row, Rect)> {
        self.rows.iter().find(|(_, r)| at < self.end(r))
    }

    /// The place after all rows, with where the line for it is.
    fn last(&self, window: &Window) -> Option<(Place, i32)> {
        let Some((row, rect)) = self.rows.last() else {
            return Some((Place::Bar(window.id, window.tabs.len()), self.start(&self.area)));
        };
        let after = match *row {
            Row::Header(group) => window.span(group)?.end,
            Row::Tab(tab) => {
                let index = window.index(tab)?;
                // Members that are folded away may follow it.
                let folded = window.tabs[index].group.filter(|g| window.group(*g).is_some_and(|g| g.folded));
                folded.and_then(|g| window.span(g)).map_or(index + 1, |span| span.end)
            }
        };
        Some((Place::Bar(window.id, after), self.end(rect)))
    }

    /// Where a tab or a pane goes. All of a member's row is inside its group, so that the edge
    /// of the group is where the eye sees it.
    fn place(&self, window: &Window, at: i32) -> Option<(Place, i32)> {
        let Some((row, rect)) = self.row(at) else { return self.last(window) };
        let late = self.is_late(at, self.start(rect), self.end(rect));
        let line = if late { self.end(rect) } else { self.start(rect) };
        Some(match *row {
            Row::Tab(tab) => {
                let index = window.index(tab)?;
                let after = usize::from(late);
                match window.tabs[index].group {
                    Some(group) => (Place::Group(group, index - window.span(group)?.start + after), line),
                    None => (Place::Bar(window.id, index + after), line),
                }
            }
            // Without this half there would be no way between two groups that touch.
            Row::Header(group) if !late => (Place::Bar(window.id, window.span(group)?.start), line),
            // A tab moves at once and not when it is let go, so it has to stay under the pointer.
            // At the end of an open group it would fly off, and the first member could not be
            // pulled out past its header.
            Row::Header(group) if !window.group(group)?.folded => (Place::Group(group, 0), line),
            Row::Header(group) => (Place::Group(group, window.span(group)?.len()), self.extent(window, group)?.end),
        })
    }

    /// Where a whole group goes, which is never into another.
    fn gap(&self, window: &Window, at: i32) -> Option<(Place, i32)> {
        let Some((row, _)) = self.row(at) else { return self.last(window) };
        let Some(group) = window.group_of(*row) else { return self.place(window, at) };
        let (span, extent) = (window.span(group)?, self.extent(window, group)?);
        let late = self.is_late(at, extent.start, extent.end);
        Some(if late { (Place::Bar(window.id, span.end), extent.end) } else { (Place::Bar(window.id, span.start), extent.start) })
    }

    fn is_late(&self, at: i32, start: i32, end: i32) -> bool {
        at >= start + (end - start) / 2
    }

    /// From the first to the last pixel that shows something of a group.
    fn extent(&self, window: &Window, group: GroupId) -> Option<Range<i32>> {
        let mut own = self.rows.iter().filter(|(row, _)| window.group_of(*row) == Some(group)).map(|(_, r)| r);
        let first = own.next()?;
        Some(self.start(first)..self.end(own.next_back().unwrap_or(first)))
    }
}

impl Tab {
    pub fn group(&self) -> Option<GroupId> {
        self.group
    }
}

impl Window {
    /// In the order of the tab bar.
    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    pub fn group(&self, id: GroupId) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// The tabs of a group, in the order of the tab bar. None if it is not in this window.
    pub fn members(&self, id: GroupId) -> &[Tab] {
        self.span(id).map_or(&[], |span| &self.tabs[span])
    }

    /// Whether a tab has a place in the bar. The active one always has, so that one sees where
    /// one is.
    pub fn shows(&self, tab: &Tab) -> bool {
        tab.group.and_then(|g| self.group(g)).is_none_or(|g| !g.folded) || tab.id == self.recent[0]
    }

    /// The tabs to number and to go through, in their order: those that are folded away are
    /// left out.
    pub fn shown(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.iter().filter(|t| self.shows(t))
    }

    /// The same with the headers of the groups.
    pub fn rows(&self) -> impl Iterator<Item = Row> {
        self.tabs.iter().enumerate().flat_map(|(at, tab)| {
            let begins = tab.group.filter(|_| at == 0 || self.tabs[at - 1].group != tab.group);
            [begins.map(Row::Header), self.shows(tab).then_some(Row::Tab(tab.id))].into_iter().flatten()
        })
    }

    fn index(&self, tab: TabId) -> Option<usize> {
        self.tabs.iter().position(|t| t.id == tab)
    }

    fn group_of(&self, row: Row) -> Option<GroupId> {
        match row {
            Row::Header(group) => Some(group),
            Row::Tab(tab) => self.tabs[self.index(tab)?].group,
        }
    }

    /// Where the members of a group are among the tabs.
    pub(crate) fn span(&self, id: GroupId) -> Option<Range<usize>> {
        let first = self.tabs.iter().position(|t| t.group == Some(id))?;
        let count = self.tabs[first..].iter().take_while(|t| t.group == Some(id)).count();
        Some(first..first + count)
    }

    /// The group that has members on both sides of a gap between tabs.
    pub(crate) fn around(&self, gap: usize) -> Option<GroupId> {
        let before = self.tabs.get(gap.checked_sub(1)?)?.group?;
        (self.tabs.get(gap)?.group == Some(before)).then_some(before)
    }

    /// The first gap from there on that is in no group.
    pub(crate) fn outside(&self, gap: usize) -> usize {
        self.around(gap).and_then(|g| self.span(g)).map_or(gap, |span| span.end)
    }

    /// The same place once the tab at `own` is taken out of this window. What it goes between
    /// is settled while it still stands there, as it may be next to itself.
    pub(crate) fn without(&self, own: usize, place: Place) -> Result<Place, Refusal> {
        let place = match place {
            Place::Bar(window, gap) if window == self.id => match self.around(gap).and_then(|g| Some((g, self.span(g)?))) {
                Some((group, span)) => Place::Group(group, gap - span.start),
                None => return Ok(Place::Bar(window, gap - usize::from(own < gap))),
            },
            place => place,
        };
        match place {
            Place::Group(group, at) if self.tabs[own].group == Some(group) => {
                let span = self.span(group).ok_or(Refusal::NoSuchPlace)?;
                if at > span.len() {
                    return Err(Refusal::NoSuchPlace);
                }
                // Without its only member there is no group to put it in.
                if span.len() == 1 {
                    return Err(Refusal::AlreadyThere);
                }
                Ok(Place::Group(group, at - usize::from(own - span.start < at)))
            }
            place => Ok(place),
        }
    }

    /// Lets go of groups without members, and has the others in the order of the bar.
    pub(crate) fn settle_groups(&mut self) {
        if self.groups.is_empty() {
            return;
        }
        let tabs = &self.tabs;
        let first = |g: &Group| tabs.iter().position(|t| t.group == Some(g.id));
        self.groups.retain(|g| first(g).is_some());
        self.groups.sort_by_key(first);
    }
}

impl Session {
    pub fn group(&self, id: GroupId) -> Option<&Group> {
        self.windows.iter().find_map(|w| w.group(id))
    }

    /// The window that a group is in.
    pub fn home_of(&self, id: GroupId) -> Option<&Window> {
        self.windows.iter().find(|w| w.group(id).is_some())
    }

    /// Makes a group of tabs of one window. They gather where the first of them in the bar is,
    /// or after the group that this one was in. Which tab is active stays as it is.
    pub fn make_group(&mut self, tabs: &[TabId], name: String, color: Option<String>) -> Result<(GroupId, Change), Refusal> {
        let mut next = self.clone();
        let id = next.gather_new(tabs, Group { id: GroupId(0), name, color, folded: false })?;
        Ok((id, self.commit(next)?))
    }

    /// Puts tabs last in a group. Those that are in it stay where they are. To put them elsewhere
    /// there, or to open a new one there, is for [`Place::Group`].
    pub fn add_to_group(&mut self, tabs: &[TabId], group: GroupId) -> Result<Change, Refusal> {
        let window = self.home_of(group).ok_or(Refusal::NoSuchGroup)?;
        let (home, end) = (window.id, window.span(group).ok_or(Refusal::NoSuchGroup)?.end);
        let mut tabs = self.in_order(tabs)?;
        tabs.retain(|t| self.tab(*t).is_some_and(|t| t.group != Some(group)));
        if tabs.is_empty() {
            return Err(Refusal::AlreadyThere);
        }
        let mut next = self.clone();
        next.gather(&tabs, home, end, Some(group));
        self.commit(next)
    }

    /// Takes tabs out of their groups. They stand right after those, in the order they had.
    pub fn leave_group(&mut self, tabs: &[TabId]) -> Result<Change, Refusal> {
        let tabs = self.in_order(tabs)?;
        let mut next = self.clone();
        for (window, group) in self.windows.iter().flat_map(|w| w.groups.iter().map(move |g| (w, g))) {
            let own: Vec<_> = window.members(group.id).iter().map(|t| t.id).filter(|t| tabs.contains(t)).collect();
            if let Some(span) = next.window(window.id).and_then(|w| w.span(group.id)).filter(|_| !own.is_empty()) {
                next.gather(&own, window.id, span.end, None);
            }
        }
        if self.same_arrangement(&next) { Err(Refusal::AlreadyThere) } else { self.commit(next) }
    }

    pub fn name_group(&mut self, id: GroupId, name: String) -> Result<(), Refusal> {
        self.group_mut(id)?.name = name;
        Ok(())
    }

    /// Gives a group a colour, or with none, takes it away. Its tabs keep their own.
    pub fn color_group(&mut self, id: GroupId, color: Option<String>) -> Result<(), Refusal> {
        self.group_mut(id)?.color = color;
        Ok(())
    }

    /// Folds a group, or unfolds it.
    pub fn fold_group(&mut self, id: GroupId, folded: bool) -> Result<(), Refusal> {
        self.group_mut(id)?.folded = folded;
        // What is out of sight now is chosen no longer.
        self.windows.iter_mut().for_each(Window::settle_choice);
        Ok(())
    }

    /// Moves a group with all its tabs to a gap in a bar or into a window of its own. It never
    /// goes into another group, but to the nearer side of that. Focus follows it only out of
    /// its window.
    pub fn move_group(&mut self, id: GroupId, place: Place) -> Result<Change, Refusal> {
        let home = self.home_of(id).ok_or(Refusal::NoSuchGroup)?;
        let span = home.span(id).ok_or(Refusal::NoSuchGroup)?;
        let tabs: Vec<_> = home.tabs[span.clone()].iter().map(|t| t.id).collect();
        let from = home.id;
        let mut next = self.clone();
        let (to, gap) = match place {
            Place::NewWindow if span.len() == home.tabs.len() => return Err(Refusal::AlreadyThere),
            Place::NewWindow => {
                (next.empty_window(), 0)
            }
            Place::Bar(to, gap) => {
                let window = self.window(to).filter(|w| gap <= w.tabs.len()).ok_or(Refusal::NoSuchPlace)?;
                let other = window.around(gap).and_then(|g| window.span(g));
                let gap = other.map_or(gap, |s| if gap - s.start < s.end - gap { s.start } else { s.end });
                if to == from && (span.start..=span.end).contains(&gap) {
                    return Err(Refusal::AlreadyThere);
                }
                (to, gap)
            }
            _ => return Err(Refusal::NoSuchPlace),
        };
        if to != from {
            let own = next.windows.iter_mut().find(|w| w.id == from).and_then(|w| Some(w.groups.remove(w.groups.iter().position(|g| g.id == id)?)));
            next.windows.iter_mut().filter(|w| w.id == to).for_each(|w| w.groups.extend(own.clone()));
        }
        next.gather(&tabs, to, gap, Some(id));
        self.commit(next)
    }

    /// Ends a group. Its tabs stay where they are.
    pub fn dissolve_group(&mut self, id: GroupId) -> Result<Change, Refusal> {
        self.home_of(id).ok_or(Refusal::NoSuchGroup)?;
        let mut next = self.clone();
        next.windows.iter_mut().flat_map(|w| &mut w.tabs).filter(|t| t.group == Some(id)).for_each(|t| t.group = None);
        self.commit(next)
    }

    /// The place under a pointer in a bar, for what is being dragged. The place says itself
    /// whether it is in a group. None outside of the bar, or if a drop there does nothing.
    pub fn target_in_bar(&self, carried: Carried, bar: &Bar, x: i32, y: i32) -> Option<Target> {
        let window = self.window(bar.window).filter(|_| bar.area.contains(x, y))?;
        let at = if bar.along == Axis::Row { x } else { y };
        let mut after = self.clone();
        let (place, line, result) = match carried {
            Carried::Part(part) => {
                let (place, line) = bar.place(window, at)?;
                (place, line, after.rearrange(part, place))
            }
            Carried::Group(group) => {
                let (place, line) = bar.gap(window, at)?;
                (place, line, after.move_group(group, place))
            }
            Carried::Chosen(tab) => {
                let (place, line) = bar.place(window, at)?;
                (place, line, after.move_tabs(&self.held_with(tab), place))
            }
        };
        let fits = matches!(result, Ok(_) | Err(Refusal::AlreadyThere));
        fits.then(|| Target { place, outline: bar.area.span(bar.along, line, 0) })
    }

    /// What to write down of the groups: for each member the content of its first pane, and what
    /// belongs beside that.
    pub fn saved_groups(&self) -> Vec<(ContentId, SavedGroup)> {
        let of = |window: &Window, tab: &Tab| {
            let group = window.group(tab.group?)?;
            Some((tab.panes().first()?.content, SavedGroup { id: group.id.0, name: group.name.clone(), color: group.color.clone(), folded: group.folded }))
        };
        self.windows.iter().flat_map(|w| w.tabs.iter().filter_map(move |t| of(w, t))).collect()
    }

    /// Has tabs that were just opened from a file stand in their groups again. Only what is of
    /// one file may come at once: the groups get new ids here, so that another with the same
    /// ones stays apart. The first member says how the group is, and those that stand
    /// elsewhere come to it.
    pub fn regroup(&mut self, saved: &[(ContentId, SavedGroup)]) -> Result<Change, Refusal> {
        let mut found: Vec<(WindowId, &SavedGroup, Vec<TabId>)> = Vec::new();
        for window in &self.windows {
            for tab in &window.tabs {
                let first = tab.panes().first().map(|p| p.content);
                let Some((_, group)) = saved.iter().find(|(content, _)| Some(*content) == first) else { continue };
                match found.iter_mut().find(|(home, known, _)| *home == window.id && known.id == group.id) {
                    Some((.., tabs)) => tabs.push(tab.id),
                    None => found.push((window.id, group, vec![tab.id])),
                }
            }
        }
        let mut next = self.clone();
        for (_, SavedGroup { name, color, folded, .. }, tabs) in found {
            next.gather_new(&tabs, Group { id: GroupId(0), name: name.clone(), color: color.clone(), folded: *folded })?;
        }
        self.commit(next)
    }

    /// Has a tab that is back be the first of a group that went with it.
    pub(crate) fn regain(&mut self, tab: TabId, group: Group) {
        for window in &mut self.windows {
            if let Some(at) = window.index(tab) {
                window.tabs[at].group = Some(group.id);
                window.groups.push(group);
                return;
            }
        }
    }

    fn group_mut(&mut self, id: GroupId) -> Result<&mut Group, Refusal> {
        self.home_of(id).ok_or(Refusal::NoSuchGroup)?;
        self.changes();
        self.windows.iter_mut().flat_map(|w| &mut w.groups).find(|g| g.id == id).ok_or(Refusal::NoSuchGroup)
    }

    /// Gathers tabs of one window in a new group, and gives it an id.
    fn gather_new(&mut self, tabs: &[TabId], group: Group) -> Result<GroupId, Refusal> {
        let window = self.windows.iter().find(|w| tabs.first().is_some_and(|t| w.index(*t).is_some())).ok_or(Refusal::NoSuchPart)?;
        if tabs.iter().any(|t| window.index(*t).is_none()) {
            return Err(Refusal::NoSuchPart);
        }
        let members: Vec<_> = window.tabs.iter().map(|t| t.id).filter(|t| tabs.contains(t)).collect();
        let first = window.index(members[0]).ok_or(Refusal::NoSuchPart)?;
        let gap = window.tabs[first].group.and_then(|g| window.span(g)).map_or(first, |span| span.end);
        let home = window.id;
        let id = GroupId(self.fresh_id());
        self.gather(&members, home, gap, Some(id));
        self.windows.iter_mut().filter(|w| w.id == home).for_each(|w| w.groups.push(Group { id, ..group.clone() }));
        Ok(id)
    }

    /// Adds a window that tabs are about to come to.
    pub(crate) fn empty_window(&mut self) -> WindowId {
        let id = WindowId(self.fresh_id());
        self.windows.push(Window { id, tabs: Vec::new(), recent: Vec::new(), groups: Vec::new(), chosen: Vec::new() });
        id
    }

    /// Puts tabs into a gap of a bar in the order given, and into a group or none. The gap is
    /// counted while they are still where they were. If they come from another window, focus
    /// goes with the one of them that was used last, and those that were chosen stay so.
    pub(crate) fn gather(&mut self, tabs: &[TabId], to: WindowId, gap: usize, group: Option<GroupId>) {
        let meant = |id: &TabId| tabs.contains(id);
        let before = self.window(to).map_or(0, |w| w.tabs[..gap].iter().filter(|t| !meant(&t.id)).count());
        let (mut taken, mut came, mut chosen) = (Vec::new(), Vec::new(), Vec::new());
        for window in &mut self.windows {
            taken.extend(window.tabs.extract_if(.., |t| meant(&t.id)));
            if window.id != to {
                came.extend(window.recent.extract_if(.., |t| meant(t)));
                chosen.extend(window.chosen.extract_if(.., |t| meant(t)));
            }
        }
        taken.sort_by_key(|t| tabs.iter().position(|id| *id == t.id));
        taken.iter_mut().for_each(|t| t.group = group);
        let last_used = came.first().copied();
        if let Some(window) = self.windows.iter_mut().find(|w| w.id == to) {
            window.tabs.splice(before..before, taken);
            window.recent.extend(came);
            if !chosen.is_empty() {
                window.chosen = chosen;
            }
        }
        if let Some(tab) = last_used {
            // It is there, as it was just put there.
            let _ = self.focus_tab(tab);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_has_no_groups_pays_for_an_empty_list_and_a_number() {
        assert_eq!(size_of::<Vec<Group>>(), 3 * size_of::<usize>());
        assert_eq!(size_of::<Option<GroupId>>(), 16);
        println!("a window {}, a tab {}, a group {} bytes", size_of::<Window>(), size_of::<Tab>(), size_of::<Group>());
    }
}
