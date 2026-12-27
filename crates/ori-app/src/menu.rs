//! The menu at a place in a pane, and what else the buttons and the wheel of a mouse are
//! bound to there.

use crate::app::App;
use crate::bindings::{self, Binding, Found};
use crate::commands::{Declared, Handler, Outcome, act};
use crate::console::fine;
use crate::keys::Chord;
use crate::overlay::{Open, ways};
use crate::picker::{Choice, Item, Picker};
use crate::typing::with_now;
use crate::window::Under;
use anyhow::Result;
use ori_core::{Command, Effect, Schema, Values};
use ori_mux::PaneId;
use ori_vt::input::{Button, Mods};
use winit::event::MouseScrollDelta;
use winit::event_loop::ActiveEventLoop;

/// So many commands at once at the most, for one turn of a wheel that spins freely.
const TURNS: f64 = 10.0;

/// What a button, or a notch, is looked up as. With Shift the pointer is taken from the
/// program that has it, and is then the same as without in a pane where none has.
fn chords(button: Button, mods: Mods, taken: bool) -> impl Iterator<Item = Chord> {
    let plain = (taken && mods.has(Mods::SHIFT)).then(|| Chord::button(mods.without(Mods::SHIFT), button));
    std::iter::once(Chord::button(mods, button)).chain(plain)
}

/// The rows that a setting names: a command, or one and which way of it, as `pane.split right`.
/// What is wrong with one is said, and the others are there all the same.
fn rows(named: &[String], find: impl Fn(&str) -> Option<Vec<(String, Values)>>, keys: impl Fn(&str, &Values) -> String) -> (Vec<Item>, Option<String>) {
    let (mut items, mut wrong) = (Vec::new(), None);
    for name in named {
        let (id, way) = name.split_once(' ').unwrap_or((name, ""));
        let fits = |given: &Values| way.is_empty() || given.values().any(|v| v == way);
        let before = items.len();
        let all = find(id).into_iter().flatten().filter(|w| fits(&w.1));
        items.extend(all.map(|(title, given)| Item { title, detail: String::new(), keys: keys(id, &given), also: id.into(), choice: Choice::Command(id.into(), given) }));
        if items.len() == before {
            wrong = Some(format!("The right-click menu setting lists \"{name}\", which is not an action or needs more details. Check the settings file."));
        }
    }
    (items, wrong)
}

/// The ways of a command, those too that are left out of the palette. Of one with names for
/// some values it is what it does untold: whoever wrote its id alone wants one row, not all.
fn all_ways(command: &Command<Handler>) -> Vec<(String, Values)> {
    let mut ways = ways(command);
    if ways.is_empty() && command.arguments.0.is_empty() {
        return vec![(command.title.clone(), Values::new())];
    }
    if let Some(field) = command.arguments.0.iter().find(|f| !f.values.is_empty()) {
        ways.retain(|(_, given)| given.get(&field.name).is_none_or(|v| field.default.as_ref() == Some(v)));
    }
    ways
}

impl App {
    /// What a button over a pane is bound to, unless the program there has the pointer.
    fn bound_there(&self, pane: PaneId, button: Button, mods: Mods) -> Option<&Binding> {
        let console = self.consoles.get(&self.content(pane)?)?;
        if console.gives_pointer(mods) {
            return None;
        }
        let split = self.session.spot(pane).and_then(|s| self.session.tab(s.tab)).is_some_and(|t| t.is_split());
        let chords = chords(button, mods, console.gives_pointer(Mods::default()));
        match with_now(Some(console), split, |now| bindings::find(&self.settings.bindings, &[], chords, now).0) {
            Found::Bound(bound) if bound.command.is_some() => Some(bound),
            _ => None,
        }
    }

    /// Runs what a button is bound to. False if that is nothing.
    pub fn press_bound(&mut self, event_loop: &ActiveEventLoop, at: usize, pane: PaneId, button: Button, mods: Mods) -> bool {
        let Some(Binding { command: Some(command), arguments, .. }) = self.bound_there(pane, button, mods).cloned() else { return false };
        // A command is for the pane with the keyboard.
        if self.current(at) != Some(pane) && self.session.focus_pane(pane).is_ok() {
            self.settle(event_loop);
        }
        self.command(event_loop, at, &command, arguments);
        true
    }

    /// The same for the wheel, once for each notch.
    pub fn turn_bound(&mut self, event_loop: &ActiveEventLoop, at: usize, pane: PaneId, delta: MouseScrollDelta, mods: Mods) -> bool {
        let up = match delta {
            MouseScrollDelta::LineDelta(_, lines) => lines as f64,
            MouseScrollDelta::PixelDelta(by) => by.y / (NOTCH * self.windows[at].scale()),
        };
        let button = if up > 0.0 { Button::WheelUp } else { Button::WheelDown };
        if up == 0.0 || self.bound_there(pane, button, mods).is_none() {
            return false;
        }
        let turned = &mut self.pointing.turned;
        // What was begun the other way is given up.
        *turned = if fine(delta) && *turned * up >= 0.0 { *turned + up } else { up };
        let whole = turned.trunc();
        *turned -= whole;
        for _ in 0..whole.abs().min(TURNS) as usize {
            self.press_bound(event_loop, at, pane, button, mods);
        }
        true
    }

    /// Opens the menu where the pointer is, or as a list where it is on no pane.
    fn open_menu(&mut self, at: usize) -> Result<Outcome> {
        let window = &self.windows[at];
        let place = if let Under::Pane(_) = window.under { window.pointer } else { (0.0, 0.0) };
        let selected = self.console(at, &Values::new())?.pane.selection.is_some();
        // Without a selection there is nothing to copy.
        let named: Vec<_> = self.settings.now.menu.iter().filter(|n| selected || *n != "edit.copy").cloned().collect();
        let find = |id: &str| self.registry.command(id).ok().map(all_ways);
        // One way to press each is enough here, and leaves the name its room.
        let keys = |id: &str, given: &Values| self.keys_of(id, given).split("  ").next().unwrap_or_default().to_string();
        let (items, wrong) = rows(&named, find, keys);
        self.open_overlay(at, Open::list(Picker::menu(place, items)), None);
        if let Some(wrong) = wrong {
            self.fail(wrong);
        }
        Ok(Outcome::DONE)
    }
}

/// How far fingers go for what is one notch of a wheel, in logical pixels.
const NOTCH: f64 = 40.0;

pub fn commands() -> Vec<Declared> {
    vec![act("menu.open", "Open right-click menu at pointer", "View", Effect::Arranges, Schema::default(), |app, _, at, _| app.open_menu(at)).unlisted()]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_menu_has_the_ways_that_are_named() {
        let find = |id: &str| {
            let way = |side: &str| (format!("Split: {side}"), Values::from_iter([("side".to_string(), json!(side))]));
            match id {
                "pane.split" => Some(vec![way("left"), way("right")]),
                "edit.paste" => Some(vec![("Paste".into(), Values::new())]),
                "pane.show" => Some(Vec::new()),
                _ => None,
            }
        };
        let rows = |named: &[&str]| rows(&named.iter().map(|n| n.to_string()).collect::<Vec<_>>(), find, |id, _| id.to_uppercase());
        let titles = |named: &[&str]| rows(named).0.into_iter().map(|i| i.title).collect::<Vec<_>>();
        assert_eq!(titles(&["edit.paste", "pane.split right"]), ["Paste", "Split: right"]);
        assert_eq!(titles(&["pane.split"]), ["Split: left", "Split: right"]);
        assert_eq!(rows(&["edit.paste"]).0[0].keys, "EDIT.PASTE");
        for wrong in ["edit.gone", "pane.split over", "pane.show"] {
            let (items, said) = rows(&["edit.paste", wrong]);
            assert!(items.len() == 1 && said.unwrap().contains(wrong), "{wrong}");
        }
    }

    #[test]
    fn a_command_with_a_number_is_one_row_that_does_what_it_does_untold() {
        let registry = crate::commands::registry();
        let rows = |name: &str| all_ways(registry.command(name).unwrap());
        for (_, command) in registry.commands().filter(|(_, c)| c.arguments.0.iter().any(|f| !f.values.is_empty())) {
            let [(_, given)] = &rows(&command.id)[..] else { panic!("{} is not one row", command.id) };
            let meant = |given: &Values| crate::overlay::meant(&registry, &command.id, given);
            assert_eq!(meant(given), meant(&Values::new()), "{}", command.id);
        }
        assert_eq!(rows("tab.go")[0].0, "Switch to next tab");
        assert_eq!(rows("pane.split").len(), 4);
    }

    #[test]
    fn shift_that_takes_the_pointer_from_a_program_is_no_part_of_a_binding() {
        let all = |mods, taken| chords(Button::Right, mods, taken).map(Chord::written).collect::<Vec<_>>();
        assert_eq!(all(Mods::SHIFT, true), ["shift+mouse_right", "mouse_right"]);
        assert_eq!(all(Mods::SHIFT, false), ["shift+mouse_right"]);
        assert_eq!(all(Mods::CTRL, true), ["ctrl+mouse_right"]);
    }
}
