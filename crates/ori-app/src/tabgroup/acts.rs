//! The commands for groups of tabs, and the lists and dialogs they open.

use super::{beside, last_used, numbered, open_to, shifted};
use crate::app::App;
use crate::choosing::{naming, naming_tabs};
use crate::chrome::Area;
use crate::chrome::groups::called;
use crate::commands::{Declared, Ends, Outcome, act};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use crate::tabcolor::TITLES;
use crate::theme::{TAB_COLORS, given_color};
use crate::workspace::{clean, program};
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::{Group, GroupId, Place, Refusal, Session, Tab, TabId, Window, WindowId};
use serde_json::{Value, json};

fn id() -> Kind {
    Kind::Integer { min: 0, max: i64::MAX }
}

pub fn commands() -> Vec<Declared> {
    let tab = || Schema::default().with_default("tab", id().optional(), Value::Null, "ID of the tab to act on. Defaults to the current tab.");
    let group = || Schema::default().with_default("group", id().optional(), Value::Null, "ID of the tab group to act on. Defaults to the tab group the current tab is in.");
    let text = |schema: Schema, name, help| schema.with_default(name, Kind::Text.optional(), Value::Null, help);
    let steps = || Kind::Integer { min: -1000, max: 1000 };
    let making = tab().with_default("tabs", id().list(), json!([]), "IDs of tabs to group, all from the same window. They move to the first tab's position. If the list is empty, only the tab given by `tab` is grouped.");
    let making = text(making, "name", "Name for the tab group. An empty string leaves it unnamed. If left out, a dialog asks for a name.");
    let making = text(making, "color", "Tab group color: red, yellow, green, cyan, blue, or magenta from the color scheme, or a hex code such as `#33aa55`. If left out, the tab group has no color.");
    let folding = group()
        .with_default("folded", Kind::Bool.optional(), Value::Null, "Use `true` to collapse the tab group or `false` to expand it. If left out, the tab group switches between collapsed and expanded.")
        .with_default("all", Kind::Bool, false, "Apply to all tab groups in the window instead of only one.")
        .named_for([("Collapse or expand current tab group", json!(false)), ("Collapse or expand all tab groups", json!(true))]);
    let going = Schema::default()
        .with_default("by", steps(), 1, "Number of tab groups to step right when switching. Negative numbers step left.")
        .named_for([("Switch to next tab group", json!(1)), ("Switch to previous tab group", json!(-1))])
        .with_default("number", steps().optional(), Value::Null, "Position of the tab group in the window, starting at 1. Use -1 for the last tab group. If given, `by` is ignored.");
    let moving = group()
        .with_default("by", steps(), 1, "Number of positions to move the tab group along the tab bar. Another tab group counts as one position. Negative numbers move it left.")
        .named_for([("Move tab group right", json!(1)), ("Move tab group left", json!(-1))]);
    vec![
        act("group.new", "Add tab to new tab group", "Tabs", Effect::Arranges, making, |app, event_loop, at, given| {
            let named = given["tabs"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(TabId);
            let mut tabs: Vec<_> = named.collect();
            if tabs.is_empty() {
                tabs.push(app.tab_meant(at, given)?);
            }
            let (name, color) = (given["name"].as_str().map(clean), given_color(given["color"].as_str().unwrap_or_default())?);
            let asks = name.is_none();
            let (group, _) = app.session.make_group(&tabs, name.unwrap_or_default(), color)?;
            app.settle(event_loop);
            if asks {
                app.ask_for_group_name(at, group)?;
            }
            Ok(json!(group.0).into())
        }),
        act(
            "group.add",
            "Add tab to existing tab group",
            "Tabs",
            Effect::Arranges,
            naming_tabs(tab()).with_default("group", id().optional(), Value::Null, "ID of the tab group to add the tab to. If left out, a list opens so you can choose one."),
            |app, event_loop, at, given| {
                let tabs = app.tabs_meant(at, given)?;
                match given["group"].as_u64().map(GroupId) {
                    Some(group) => {
                        app.session.add_to_group(&tabs, group)?;
                        app.settle(event_loop);
                    }
                    None => app.ask_for_group(at, &tabs)?,
                }
                Ok(Outcome::DONE)
            },
        ),
        act("group.remove", "Remove tab from tab group", "Tabs", Effect::Arranges, naming_tabs(tab()), |app, event_loop, at, given| {
            let tabs = app.tabs_meant(at, given)?;
            let grouped = |t: &&TabId| app.session.tab(**t).is_some_and(|t| t.group().is_some());
            // Of several one is enough. If none is in a group, any of them can say so.
            own_group(app.session.tab(*tabs.iter().find(grouped).unwrap_or(&tabs[0])).context(Refusal::NoSuchPart)?)?;
            app.session.leave_group(&tabs)?;
            app.settle(event_loop);
            Ok(Outcome::DONE)
        }),
        act("group.rename", "Rename tab group", "Tabs", Effect::Arranges, text(group(), "name", "New name for the tab group. An empty string removes the name. If left out, a dialog asks for a name."), |app, event_loop, at, given| {
            let group = app.group_meant(at, given)?.id();
            match given["name"].as_str().map(clean) {
                Some(name) => {
                    app.session.name_group(group, name)?;
                    app.settle(event_loop);
                }
                None => app.ask_for_group_name(at, group)?,
            }
            Ok(Outcome::DONE)
        }),
        act(
            "group.color",
            "Change tab group color",
            "Tabs",
            Effect::Arranges,
            text(group(), "color", "Color from the color scheme (red, yellow, green, cyan, blue, magenta) or a hex code like `#33aa55`. An empty string removes the color. Omit to pick from a list."),
            |app, event_loop, at, given| {
                let group = app.group_meant(at, given)?.id();
                match given["color"].as_str() {
                    Some(said) => {
                        app.session.color_group(group, given_color(said)?)?;
                        app.settle(event_loop);
                    }
                    None => app.ask_for_group_color(at, group)?,
                }
                Ok(Outcome::DONE)
            },
        ),
        act("group.fold", "Collapse or expand tab group", "Tabs", Effect::Arranges, folding, |app, event_loop, at, given| {
            let groups: Vec<_> = if given["all"] == true {
                app.session.window(app.windows[at].id).context(Refusal::NoSuchPart)?.groups().iter().map(|g| (g.id(), g.is_folded())).collect()
            } else {
                let group = app.group_meant(at, given)?;
                vec![(group.id(), group.is_folded())]
            };
            // Of several, one that is open is enough to fold them all.
            let folded = given["folded"].as_bool().unwrap_or_else(|| groups.iter().any(|(_, folded)| !folded));
            for (group, _) in groups {
                app.session.fold_group(group, folded)?;
            }
            app.settle(event_loop);
            Ok(Outcome::DONE)
        }),
        act("group.new_tab", "Open new tab in tab group", "Tabs", Effect::Risks, program(group()), |app, event_loop, at, given| {
            let group = app.group_meant(at, given)?.id();
            let beside = if app.settings.now.follows.tab { Some(app.beside_meant(at, &Values::new())?) } else { None };
            let (spec, profile) = app.spec(given, beside, None)?;
            let end = app.session.home_of(group).context(Refusal::NoSuchGroup)?.members(group).len();
            let pane = app.open(event_loop, Place::Group(group, end), &spec, profile)?;
            Ok(json!(app.session.spot(pane).map(|s| s.tab.0)).into())
        }),
        act("group.move", "Move tab group", "Tabs", Effect::Arranges, moving, |app, event_loop, at, given| {
            let group = app.group_meant(at, given)?.id();
            let window = app.session.home_of(group).context(Refusal::NoSuchGroup)?;
            // At the end of the bar there is nowhere to go.
            if let Some(gap) = shifted(window, group, given["by"].as_i64().unwrap_or(1)) {
                let place = Place::Bar(window.id(), gap);
                app.session.move_group(group, place)?;
                app.settle(event_loop);
            }
            Ok(Outcome::DONE)
        }),
        act(
            "group.to_window",
            "Move tab group to new window",
            "Tabs",
            Effect::Arranges,
            group().with_default("window", id().optional(), Value::Null, "ID of the window to move it to. If omitted, a new window opens."),
            |app, event_loop, at, given| {
                let group = app.group_meant(at, given)?.id();
                let place = match given["window"].as_u64().map(WindowId) {
                    Some(id) => Place::Bar(id, app.session.window(id).context(Refusal::NoSuchPart)?.tabs().len()),
                    None => Place::NewWindow,
                };
                let mut session: Session = app.session.clone();
                session.move_group(group, place)?;
                app.turn_to(event_loop, session)?;
                Ok(Outcome::DONE)
            },
        ),
        act("group.go", "Switch to tab group", "Tabs", Effect::Arranges, going, |app, event_loop, at, given| {
            let window = app.session.window(app.windows[at].id).context(Refusal::NoSuchPart)?;
            let group = match given["number"].as_i64() {
                Some(number) => numbered(window, number),
                None => beside(window, given["by"].as_i64().unwrap_or(1)),
            };
            // A key for a group that is not there does nothing.
            let Some((group, tab)) = group.and_then(|g| Some((g, last_used(window, g)?))) else { return Ok(Outcome::DONE) };
            let folded = window.group(group).is_some_and(Group::is_folded);
            app.session.focus_tab(tab)?;
            if folded {
                app.session.fold_group(group, false)?;
                app.settle(event_loop);
            } else {
                app.settle_chosen(event_loop);
            }
            Ok(Outcome::DONE)
        }),
        act("group.menu", "Open tab group menu", "Tabs", Effect::Arranges, group(), |app, _, at, given| {
            app.open_group_menu(at, app.group_meant(at, given)?.id())?;
            Ok(Outcome::DONE)
        }),
        act("group.dissolve", "Ungroup tabs", "Tabs", Effect::Arranges, group(), |app, event_loop, at, given| {
            let group = app.group_meant(at, given)?.id();
            app.session.dissolve_group(group)?;
            app.settle(event_loop);
            Ok(Outcome::DONE)
        }),
        act("group.close", "Close all tabs in tab group", "Tabs", Effect::Risks, group(), |app, event_loop, at, given| {
            let group = app.group_meant(at, given)?.id();
            app.shut_group(event_loop, group)?;
            Ok(Outcome::DONE)
        }).ends(Ends::Group),
    ]
}

fn own_group(tab: &Tab) -> Result<GroupId> {
    tab.group().context("The current tab is not in a tab group. Add it to a tab group or switch to a tab that is in one.")
}

fn row(title: &str, detail: String, command: &str, given: [(&str, Value); 2]) -> Item {
    let given = given.into_iter().filter(|(_, value)| !value.is_null()).map(|(name, value)| (name.to_string(), value));
    Item { title: title.into(), detail, keys: String::new(), also: String::new(), choice: Choice::Sure(command.into(), given.collect()) }
}

impl App {
    /// The group that a command names, or that of the current tab.
    fn group_meant(&self, at: usize, given: &Values) -> Result<&Group> {
        let group = match given.get("group").and_then(Value::as_u64) {
            Some(id) => GroupId(id),
            None => own_group(self.session.window(self.windows[at].id).context(Refusal::NoSuchPart)?.active())?,
        };
        self.session.group(group).context(Refusal::NoSuchGroup)
    }

    fn open_group_menu(&mut self, at: usize, group: GroupId) -> Result<()> {
        let window = self.session.home_of(group).context(Refusal::NoSuchGroup)?;
        let others = window.tabs().len() > window.members(group).len();
        let rows = [("group.rename", true), ("group.color", true), ("group.new_tab", true), ("group.to_window", others), ("group.dissolve", true), ("group.close", true)];
        self.open_menu_of(at, Area::Group(group), ("group", group.0), &rows)
    }

    fn ask_for_group_name(&mut self, at: usize, group: GroupId) -> Result<()> {
        let now = self.session.group(group).context(Refusal::NoSuchGroup)?.name().to_string();
        let item = row("Rename tab group", "Leave blank for no name".into(), "group.rename", [("group", json!(group.0)), ("name", Value::Null)]);
        self.open_overlay(at, Open::list(Picker::ask("Type a tab group name", &now, vec![item], "name")), None);
        Ok(())
    }

    fn ask_for_group_color(&mut self, at: usize, group: GroupId) -> Result<()> {
        let now = self.session.group(group).context(Refusal::NoSuchGroup)?.color().unwrap_or_default().to_string();
        let item = |(name, title): (&str, &str)| row(title, String::new(), "group.color", [("group", json!(group.0)), ("color", json!(name))]);
        let mut picker = Picker::new("Choose a tab group color", TAB_COLORS.iter().map(|c| c.0).zip(TITLES).chain([("", "Remove color")]).map(item).collect());
        // The row that counts now is the one that Enter leaves as it is.
        picker.point_at(|choice| matches!(choice, Choice::Sure(_, given) if !now.is_empty() && given["color"] == json!(now)));
        self.open_overlay(at, Open::list(picker), None);
        Ok(())
    }

    fn ask_for_group(&mut self, at: usize, tabs: &[TabId]) -> Result<()> {
        tabs.iter().try_for_each(|t| self.session.tab(*t).map(drop).context(Refusal::NoSuchPart))?;
        let (name, named) = naming(tabs);
        // What stands in a group tells it from others without a name.
        let first = |window: &Window, group: &Group| window.members(group.id()).first().map(|t| self.title_of(window, t)).unwrap_or_default();
        let item = |(window, group): (&Window, &Group)| {
            row(called(group.name()), first(window, group), "group.add", [(name.as_str(), named.clone()), ("group", json!(group.id().0))])
        };
        let items: Vec<_> = open_to(&self.session, tabs).into_iter().map(item).collect();
        if items.is_empty() && tabs.len() > 1 {
            bail!("Cannot add the selected tabs because no tab group is available. Create a tab group first.");
        }
        if items.is_empty() {
            bail!("There is no tab group to move this tab into. Create a new tab group first.");
        }
        let hint = if tabs.len() > 1 { "Add selected tabs to a tab group" } else { "Choose a tab group for this tab" };
        self.open_overlay(at, Open::list(Picker::new(hint, items)), None);
        Ok(())
    }

    /// What a tab is called in the bar.
    fn title_of(&self, window: &Window, tab: &Tab) -> String {
        self.names().of(window, tab, crate::titles::Where::List)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn of_the_commands_for_groups_only_closing_asks() {
        let registry = crate::commands::registry();
        let ours: Vec<_> = registry.commands().map(|(_, c)| c).filter(|c| c.id.starts_with("group.")).collect();
        assert_eq!(ours.len(), 13);
        for command in ours {
            assert_eq!(command.handler.traits().ends, (command.id == "group.close").then_some(Ends::Group), "{}", command.id);
        }
    }
}
