//! Opens the copy. It is put there as a tab of a kept session is, and wakes like one.

use super::passed_on;
use crate::app::App;
use crate::commands::{Declared, act};
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Right, Schema};
use ori_mux::{ContentId, Place, Refusal, SavedSession, SavedTab, SavedWindow, Tab, TabId, Window};
use serde_json::{Value, json};
use winit::event_loop::ActiveEventLoop;

/// Where the copy of a tab goes, and which number in the bar that is. It is in the group of the
/// first, also behind the last member, where the bar alone does not say so.
fn right_after(window: &Window, tab: &Tab) -> Option<(Place, usize)> {
    let next = |tabs: &[Tab]| tabs.iter().position(|t| t.id() == tab.id()).map(|at| at + 1);
    let place = match tab.group() {
        Some(group) => Place::Group(group, next(window.members(group))?),
        None => Place::Bar(window.id(), next(window.tabs())?),
    };
    Some((place, next(window.tabs())?))
}

impl App {
    fn duplicate_tab(&mut self, event_loop: &ActiveEventLoop, id: TabId) -> Result<TabId> {
        let tab = self.session.tab(id).context(Refusal::NoSuchPart)?;
        let (colors, formats, panes) = (tab.colors().clone(), tab.formats().clone(), tab.panes());
        let window = panes.first().and_then(|p| self.session.spot(p.id)).and_then(|s| self.session.window(s.window)).context(Refusal::NoSuchPlace)?;
        let (place, next) = right_after(window, tab).context(Refusal::NoSuchPart)?;
        let window = window.id();
        let of_tmux = |c: ContentId| self.asleep.get(&c).is_some_and(|w| w.tmux) || self.consoles.get(&c).is_some_and(|c| c.tmux.is_some());
        if panes.iter().any(|p| of_tmux(p.content)) {
            bail!("Cannot duplicate a tab in a tmux session. Open a new window in tmux instead.");
        }
        let same = SavedTab::from(tab).map(|content| {
            // Of one that sleeps nobody knows more than what was written down of it.
            let opened = self.consoles.get(&content).map_or_else(|| self.asleep.get(&content).is_some_and(|w| w.run), |c| self.opened_with(c).is_some());
            passed_on(self.was(content), opened)
        });
        let before = self.session.clone();
        let same = self.put_to_sleep(SavedSession { windows: vec![SavedWindow { tabs: vec![same], recent: vec![] }] });
        let opened = same.windows.into_iter().flat_map(|w| w.tabs).try_for_each(|tab| self.session.open_saved(tab, place).map(drop));
        let new = opened.map_err(anyhow::Error::from).and_then(|()| {
            let new = self.session.window(window).and_then(|w| w.tabs().get(next)).context(Refusal::NoSuchPart)?.id();
            self.session.dress_tab(new, colors)?;
            self.session.format_tab(new, formats)?;
            self.session.focus_tab(new)?;
            Ok(new)
        });
        if new.is_err() {
            self.session = before;
        }
        // What was put to sleep and has no place goes here too.
        self.settle(event_loop);
        new
    }
}

pub fn command() -> Declared {
    let tab = Schema::default().with_default("tab", Kind::Integer { min: 0, max: i64::MAX }.optional(), Value::Null, "ID of the tab to act on. Defaults to the current tab.");
    let duplicate = act("tab.duplicate", "Duplicate tab", "Tabs", Effect::Risks, tab, |app, event_loop, at, given| {
        let new = app.duplicate_tab(event_loop, app.tab_meant(at, given)?)?;
        Ok(json!(new.0).into())
    });
    duplicate.needs(&[Right::Processes])
}

#[cfg(test)]
mod tests {
    use super::*;
    use ori_mux::Session;

    #[test]
    fn a_copy_stands_right_behind_its_first_and_in_the_same_group() {
        let mut before = Session::default();
        before.open(ContentId(0), Place::NewWindow).unwrap();
        let home = before.windows()[0].id();
        (1..5).for_each(|at| drop(before.open(ContentId(at), Place::Bar(home, at as usize)).unwrap()));
        let ids: Vec<_> = before.windows()[0].tabs().iter().map(Tab::id).collect();
        // Two that are beside each other, one alone, and one in none on either side of that.
        let (two, _) = before.make_group(&ids[..2], String::new(), None).unwrap();
        let (one, _) = before.make_group(&ids[3..4], String::new(), None).unwrap();
        for (at, group) in [(0, Some(two)), (1, Some(two)), (2, None), (3, Some(one)), (4, None)] {
            let mut session = before.clone();
            let (place, next) = right_after(&session.windows()[0], session.tab(ids[at]).unwrap()).unwrap();
            session.open(ContentId(9), place).unwrap();
            let copy = &session.windows()[0].tabs()[next];
            assert_eq!((next, copy.panes()[0].content, copy.group()), (at + 1, ContentId(9), group), "the copy of number {at}");
        }
    }
}
