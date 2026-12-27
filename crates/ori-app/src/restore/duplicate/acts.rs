//! Opens the copy. It is put there as a tab of a kept session is, and wakes like one.

use super::passed_on;
use crate::app::App;
use crate::commands::{Declared, act};
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Right, Schema};
use ori_mux::{ContentId, Place, Refusal, SavedSession, SavedTab, SavedWindow, TabId};
use serde_json::{Value, json};
use winit::event_loop::ActiveEventLoop;

impl App {
    fn duplicate_tab(&mut self, event_loop: &ActiveEventLoop, id: TabId) -> Result<TabId> {
        let tab = self.session.tab(id).context(Refusal::NoSuchPart)?;
        let (color, panes) = (tab.color().map(String::from), tab.panes());
        let window = panes.first().and_then(|p| self.session.spot(p.id)).and_then(|s| self.session.window(s.window)).context(Refusal::NoSuchPlace)?;
        let next = window.tabs().iter().position(|t| t.id() == id).context(Refusal::NoSuchPart)? + 1;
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
        let opened = same.windows.into_iter().flat_map(|w| w.tabs).try_for_each(|tab| self.session.open_saved(tab, Place::Bar(window, next)).map(drop));
        let new = opened.map_err(anyhow::Error::from).and_then(|()| {
            let new = self.session.window(window).and_then(|w| w.tabs().get(next)).context(Refusal::NoSuchPart)?.id();
            self.session.color_tab(new, color)?;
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
