//! Asks at the start whether the old app is to go to the Trash, and does it. The Dock is the
//! person's own, so what is to be done there is only said.

use super::{BEFORE, Came, answered, beside, put_away};
use crate::app::{App, Signal};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use crate::system;
use serde_json::{Value, json};
use std::path::PathBuf;

const QUESTION: &str = "Move {old} to Trash?";
const ABOUT: [&str; 3] = [
    "{old} is now called {new}. The old app is still in the same folder.",
    "Any {old} icon in the Dock still opens the old app.",
    "Settings and running shells are shared. You can restore the old app from Trash.",
];
const YES: &str = "Move old app to Trash";
const NO: &str = "Keep old app, don't ask again";
const OPEN: [&str; 2] = ["{old} could not be moved to Trash because it is open.", "Quit {old}, and {new} will ask again next time it starts."];
const MOVED: &str = "Moved {old} to Trash";
const DOCK: [&str; 2] = ["Any {old} icon in the Dock no longer works and can be removed.", "You can add {new} to the Dock yourself instead."];
/// Between them goes what the system says of it, which is a sentence.
const FAILED: [&str; 2] = ["{old} could not be moved to Trash:", "You can drag {old} to Trash in Finder."];

fn named(text: &str) -> String {
    text.replace("{old}", BEFORE).replace("{new}", env!("ORI_NAME"))
}

fn item(title: &str, value: Value) -> Item {
    Item { title: title.into(), detail: String::new(), keys: String::new(), also: String::new(), choice: Choice::Value(value) }
}

impl App {
    fn old_app(&self) -> Option<PathBuf> {
        beside(&system::own_app(), &self.settings.state(), system::identifier)
    }

    /// Asks in this window if there is something to ask, and says whether it does.
    pub fn asks_for_old_app(&mut self, at: usize) -> bool {
        if self.old_app().is_none() {
            return false;
        }
        let proxy = self.proxy.clone();
        // Whoever closes the question has said no. It fails only if the app is ending.
        let done = move |answer: Result<Value, String>| drop(proxy.send_event(Signal::OldApp(answer == Ok(json!(true)))));
        let answers = vec![item(YES, json!(true)), item(NO, json!(false))];
        self.open_overlay(at, Open::list(Picker::telling(named(QUESTION), ABOUT.map(named).into(), answers)), Some(Box::new(done)));
        true
    }

    pub fn old_app_answered(&mut self, goes: bool) {
        let state = self.settings.state();
        if !goes {
            return self.note(answered(&state).map_err(Into::into));
        }
        // The person may have moved it meanwhile.
        let Some(old) = self.old_app() else { return };
        match put_away(&old, &state, system::is_open, system::trash) {
            Came::Moved => self.say_of_old_app(MOVED, DOCK.map(String::from).into()),
            Came::Open => self.say_of_old_app(OPEN[0], vec![OPEN[1].into()]),
            Came::Failed(why) => self.say_of_old_app(FAILED[0], vec![why, FAILED[1].into()]),
        }
    }

    /// The bar below would cut it off before what the person can do.
    fn say_of_old_app(&mut self, what: &str, lines: Vec<String>) {
        let Some(at) = self.windows.iter().position(|w| w.focused).or(self.windows.len().checked_sub(1)) else { return };
        let lines = lines.iter().map(|line| named(line)).collect();
        self.open_overlay(at, Open::list(Picker::telling(named(what), lines, vec![item("Dismiss", Value::Null)])), None);
    }
}
