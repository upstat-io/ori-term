//! Several tabs of a window chosen at once, to do one thing to all of them.
//!
//! A choice is there or it is not: one that is there holds at least two tabs, and the active one
//! is always among them. Only a tab that shows in the bar can be in it. Closing what is chosen
//! would otherwise end programs that nobody saw marked.
//!
//! No tab gets into a choice by itself. If one that was not chosen becomes active, the choice ends.

use crate::groups::{Group, GroupId};
use crate::session::{Change, Closed, Part, Place, Refusal, Session, Tab, TabId, Window, WindowId};

/// Groups that move as a whole, each with its tabs.
pub type Whole = Vec<(Group, Vec<TabId>)>;

impl Window {
    /// The chosen tabs in the order of the bar. None if there is no choice.
    pub fn chosen(&self) -> impl Iterator<Item = &Tab> {
        self.tabs.iter().filter(|t| self.is_chosen(t.id))
    }

    pub fn is_chosen(&self, tab: TabId) -> bool {
        self.chosen.contains(&tab)
    }

    pub fn has_choice(&self) -> bool {
        !self.chosen.is_empty()
    }

    /// Brings back what must hold after any change to the tabs.
    pub(crate) fn settle_choice(&mut self) {
        if self.chosen.is_empty() {
            return;
        }
        let mut chosen = std::mem::take(&mut self.chosen);
        chosen.retain(|id| self.tabs.iter().any(|t| t.id == *id && self.shows(t)));
        if chosen.len() > 1 && chosen.contains(&self.recent[0]) {
            self.chosen = chosen;
        }
    }

    /// Whether every tab of a group is among these.
    fn is_whole(&self, group: GroupId, tabs: &[TabId]) -> bool {
        self.members(group).iter().all(|t| tabs.contains(&t.id))
    }
}

impl Session {
    /// Adds a tab to the choice of its window, or takes it out. The active one stays in it.
    pub fn choose(&mut self, tab: TabId) -> Result<(), Refusal> {
        let window = self.choosing(tab)?;
        let active = window.recent[0];
        if tab == active {
            return Ok(());
        }
        if window.chosen.is_empty() {
            window.chosen = vec![active, tab];
        } else if window.is_chosen(tab) {
            window.chosen.retain(|t| *t != tab);
        } else {
            window.chosen.push(tab);
        }
        window.settle_choice();
        self.changes();
        Ok(())
    }

    /// Chooses every tab that shows from the active one to this one, and no others.
    pub fn choose_through(&mut self, tab: TabId) -> Result<(), Refusal> {
        let window = self.choosing(tab)?;
        let active = window.recent[0];
        let shown: Vec<_> = window.shown().map(Tab::id).collect();
        let at = |id| shown.iter().position(|t| *t == id).ok_or(Refusal::NoSuchPart);
        let (from, to) = (at(active)?, at(tab)?);
        window.chosen = shown[from.min(to)..=from.max(to)].to_vec();
        window.settle_choice();
        self.changes();
        Ok(())
    }

    /// Chooses these again, as far as they show, for tabs that were folded away on their way.
    pub fn choose_again(&mut self, tabs: &[TabId]) {
        let Some(window) = self.windows.iter_mut().find(|w| tabs.contains(&w.recent[0])) else { return };
        let before = std::mem::replace(&mut window.chosen, tabs.to_vec());
        window.settle_choice();
        if window.chosen != before {
            self.changes();
        }
    }

    /// Ends the choice of a window. Says whether there was one.
    pub fn end_choice(&mut self, window: WindowId) -> bool {
        let Some(window) = self.windows.iter_mut().find(|w| w.id == window && w.has_choice()) else { return false };
        window.chosen = Vec::new();
        self.changes();
        true
    }

    /// Ends the choice that a tab is in if the tab was in another window before. Tabs that were
    /// moved there are done with. Still chosen, they would all close with the next key that is
    /// meant for one. Says whether it ended.
    pub fn end_choice_moved(&mut self, tab: TabId, before: &Session) -> bool {
        let home = |session: &Session| session.windows.iter().find(|w| w.recent.contains(&tab)).map(|w| w.id);
        let now = home(self);
        now != home(before) && now.is_some_and(|w| self.end_choice(w))
    }

    /// The tabs that go with one that is taken hold of: all that are chosen if it is one of
    /// them, else it alone.
    pub fn held_with(&self, tab: TabId) -> Vec<TabId> {
        let window = self.windows.iter().find(|w| w.is_chosen(tab));
        window.map_or_else(|| vec![tab], |w| w.chosen().map(Tab::id).collect())
    }

    /// The groups of which every tab is among these, as they are now.
    pub fn whole_groups(&self, tabs: &[TabId]) -> Whole {
        let groups = self.windows.iter().flat_map(|w| w.groups.iter().filter(|g| w.is_whole(g.id, tabs)).map(move |g| (w, g)));
        groups.map(|(w, g)| (g.clone(), w.members(g.id).iter().map(Tab::id).collect())).collect()
    }

    /// Moves tabs, side by side and in the order they have, to a place in a bar, into a group or
    /// into a window of their own. A group that moves as a whole stays one, unless it goes into
    /// another. Which tab is active changes only in a window that they come to.
    pub fn move_tabs(&mut self, tabs: &[TabId], place: Place) -> Result<Change, Refusal> {
        self.move_tabs_as(tabs, &self.whole_groups(tabs), place)
    }

    /// The same for tabs on their way, with the groups that moved as a whole when they set out. On
    /// the way they may have been in another group.
    pub fn move_tabs_as(&mut self, tabs: &[TabId], whole: &[(Group, Vec<TabId>)], place: Place) -> Result<Change, Refusal> {
        let tabs = self.in_order(tabs)?;
        let mut next = self.clone();
        let (to, gap, group) = match place {
            Place::NewWindow if self.windows.iter().any(|w| w.tabs.iter().map(|t| t.id).eq(tabs.iter().copied())) => return Err(Refusal::AlreadyThere),
            Place::NewWindow => (next.empty_window(), 0, None),
            Place::Bar(to, gap) => {
                let window = self.window(to).filter(|w| gap <= w.tabs.len()).ok_or(Refusal::NoSuchPlace)?;
                (to, gap, window.around(gap))
            }
            Place::Group(group, at) => {
                let window = self.home_of(group).ok_or(Refusal::NoSuchGroup)?;
                let span = window.span(group).filter(|s| at <= s.len()).ok_or(Refusal::NoSuchPlace)?;
                (window.id, span.start + at, Some(group))
            }
            _ => return Err(Refusal::NoSuchPlace),
        };
        // A group cannot go into itself, and has no others to stay behind for.
        let group = group.filter(|g| self.home_of(*g).is_some_and(|w| !w.is_whole(*g, &tabs)));
        next.gather(&tabs, to, gap, group);
        if group.is_none() {
            whole.iter().for_each(|(group, members)| next.stay_together(to, group, members));
        }
        if self.same_arrangement(&next) { Err(Refusal::AlreadyThere) } else { self.commit(next) }
    }

    /// Closes tabs, and gives what [`Session::bring_back`] needs, in the order in which they went.
    /// A window that would be left without tabs goes as one, to come back as it was.
    pub fn take_out_tabs(&mut self, tabs: &[TabId]) -> Result<Vec<Closed>, Refusal> {
        let tabs = self.in_order(tabs)?;
        let mut next = self.clone();
        let mut closed = Vec::new();
        for window in &self.windows {
            let own: Vec<_> = window.tabs.iter().map(|t| t.id).filter(|t| tabs.contains(t)).collect();
            if own.len() == window.tabs.len() {
                closed.push(next.take_out_window(window.id)?.0);
            } else {
                for tab in own {
                    closed.push(next.take_out(Part::Tab(tab))?.0);
                }
            }
        }
        *self = next;
        Ok(closed)
    }

    /// Has tabs that stand side by side in a window be a group again.
    fn stay_together(&mut self, home: WindowId, group: &Group, members: &[TabId]) {
        // Another may have come to it since, and holds it where it is.
        if self.windows.iter().flat_map(|w| &w.tabs).any(|t| t.group == Some(group.id)) {
            return;
        }
        // One that was folded meanwhile, or named, stays so.
        let now = self.windows.iter_mut().find_map(|w| Some(w.groups.remove(w.groups.iter().position(|g| g.id == group.id)?)));
        if let Some(window) = self.windows.iter_mut().find(|w| w.id == home)
            && window.tabs.iter().any(|t| members.contains(&t.id))
        {
            window.tabs.iter_mut().filter(|t| members.contains(&t.id)).for_each(|t| t.group = Some(group.id));
            window.groups.push(now.unwrap_or_else(|| group.clone()));
        }
    }

    /// The window of a tab that can be chosen.
    fn choosing(&mut self, tab: TabId) -> Result<&mut Window, Refusal> {
        let window = self.windows.iter_mut().find(|w| w.recent.contains(&tab)).ok_or(Refusal::NoSuchPart)?;
        if window.shown().any(|t| t.id == tab) { Ok(window) } else { Err(Refusal::FoldedAway) }
    }

    /// The same tabs in the order of the bar, each once.
    pub(crate) fn in_order(&self, tabs: &[TabId]) -> Result<Vec<TabId>, Refusal> {
        if tabs.is_empty() || tabs.iter().any(|t| self.tab(*t).is_none()) {
            return Err(Refusal::NoSuchPart);
        }
        Ok(self.windows.iter().flat_map(|w| &w.tabs).map(|t| t.id).filter(|t| tabs.contains(t)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_without_a_choice_pays_for_an_empty_list() {
        assert_eq!(Vec::<TabId>::new().capacity(), 0);
        println!("a window {} bytes", size_of::<Window>());
    }
}
