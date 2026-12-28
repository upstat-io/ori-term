//! Choosing tabs, and what the person's commands and the menu then do to all of them.

use super::{fill, named, naming};
use crate::app::App;
use crate::chrome::Area;
use crate::commands::{Declared, Outcome, act};
use crate::tabgroup::open_to;
use anyhow::{Context, Result};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::{Refusal, Tab, TabId};

fn id() -> Kind {
    Kind::Integer { min: 0, max: i64::MAX }
}

pub fn command() -> Declared {
    let choosing = Schema::default()
        .required("tab", id(), "ID of the tab to select or deselect. Required.")
        .with_default("through", Kind::Bool, false, "Set to `true` to select every tab from the current tab through `tab` and deselect all others. Tabs in collapsed tab groups are skipped.");
    act("tab.choose", "Select or deselect tab", "Tabs", Effect::Arranges, choosing, |app, _, at, given| {
        let tab = app.tab_meant(at, given)?;
        if given["through"] == true { app.session.choose_through(tab)? } else { app.session.choose(tab)? }
        let home = app.session.windows().iter().find(|w| w.tabs().iter().any(|t| t.id() == tab)).map(|w| w.id());
        app.windows.iter_mut().filter(|w| Some(w.id) == home).for_each(|w| w.refresh());
        Ok(Outcome::DONE)
    })
    .unlisted()
}

impl App {
    /// The tabs that a command means: those it names that are still there, or the current one.
    pub fn tabs_meant(&self, at: usize, given: &Values) -> Result<Vec<TabId>> {
        match named(&self.session, given) {
            Some(tabs) if tabs.is_empty() => Err(Refusal::NoSuchPart.into()),
            Some(tabs) => Ok(tabs),
            None => Ok(vec![self.tab_meant(at, given)?]),
        }
    }

    pub fn is_chosen(&self, at: usize, tab: TabId) -> bool {
        self.session.window(self.windows[at].id).is_some_and(|w| w.is_chosen(tab))
    }

    /// Ends the choice of a window. Says whether there was one.
    pub fn end_choice(&mut self, at: usize) -> bool {
        let ended = self.session.end_choice(self.windows[at].id);
        if ended {
            self.windows[at].refresh();
        }
        ended
    }

    /// Has a command that the person runs be about the tabs that are chosen.
    pub fn with_choice(&self, at: usize, command: &str, given: &mut Values) {
        let window = self.windows.get(at).and_then(|w| self.session.window(w.id)).filter(|w| w.has_choice());
        if let (Some(window), Ok(command)) = (window, self.registry.command(command)) {
            fill(&command.arguments, window, given);
        }
    }

    /// Opens the menu of a chosen tab. All in it is about all of them, and only what would do
    /// something is in it.
    pub fn open_menu_of_several(&mut self, at: usize, tab: TabId, tabs: &[TabId]) -> Result<()> {
        let window = self.session.window(self.windows[at].id).context(Refusal::NoSuchPart)?;
        let grouped = tabs.iter().any(|t| self.session.tab(*t).and_then(Tab::group).is_some());
        let count = tabs.len();
        // The number says how much a row does.
        let rows = [
            ("tab.color", true, format!("Set color for {count} tabs")),
            ("group.new", true, format!("Group {count} tabs")),
            ("group.add", !open_to(&self.session, tabs).is_empty(), format!("Add {count} tabs to tab group")),
            // Only those that are in one leave it.
            ("group.remove", grouped, "Remove from tab group".into()),
            ("tab.to_window", window.tabs().len() > count, format!("Put {count} tabs in new window")),
            ("tab.close", true, format!("Close {count} tabs")),
        ];
        let given = Values::from_iter([naming(tabs)]);
        let items = rows.into_iter().filter(|(_, does, _)| *does).map(|(id, _, title)| self.menu_item(id, title, &given)).collect();
        self.open_menu_at(at, Area::Tab(tab), items);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn choosing_is_told_a_tab_and_asks_nothing() {
        let registry = crate::commands::registry();
        let command = registry.command("tab.choose").unwrap();
        assert!(command.handler.traits().unlisted && command.handler.traits().ends.is_none());
        assert!(registry.prepare("tab.choose", &mut Values::new()).is_err());
        let mut given = Values::from_iter([("tab".to_string(), json!(1))]);
        registry.prepare("tab.choose", &mut given).unwrap();
        assert_eq!(given["through"], json!(false));
    }
}
