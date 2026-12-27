//! Flags: a word in a colour that a plugin or a script puts on a pane, such as `waits`. The
//! tab of the pane shows it, so that it is seen from any other tab. It stays until whoever
//! put it there takes it away.

use crate::app::App;
use crate::commands::{Declared, Outcome, act};
use crate::console::Console;
use crate::outside::Maker;
use crate::views::{self, Preview};
use crate::workspace::naming_pane;
use anyhow::{Context, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::{ContentId, PaneId};
use ori_vt::unseen::is_unseen;
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// By their names, with whoever put each up last. Anybody can choose a name that begins with that
/// of a plugin, so it says nothing of whose a flag is.
pub type Flags = BTreeMap<String, (Maker, Preview)>;

/// A tab has room for so many signs beside its title, whether of one flag or two.
const LONGEST: usize = 14;
const MOST: usize = 8;

/// The word may come from what a program printed. Signs that do not show or turn the text
/// around would make it say something else.
fn plain(text: &str) -> String {
    let clean: String = text.chars().filter(|c| !is_unseen(*c)).collect();
    let clean = clean.trim();
    match clean.char_indices().nth(LONGEST) {
        Some(_) => clean.chars().take(LONGEST - 1).chain(['…']).collect(),
        None => clean.into(),
    }
}

/// Puts a flag there, or takes it away if there is no word. False if nothing changed.
fn change(flags: &mut Flags, maker: Maker, name: &str, text: &str, color: &str) -> anyhow::Result<bool> {
    let text = plain(text);
    if text.is_empty() {
        return Ok(flags.remove(name).is_some());
    }
    if name.is_empty() || name.len() > 100 {
        bail!("The status label name is missing or too long. Give it a short name.");
    }
    if flags.len() >= MOST && !flags.contains_key(name) {
        bail!("The pane already has the limit of {MOST} status labels. Remove one before adding another.");
    }
    let new = Preview::read(&json!({ "text": text, "color": color, "size": 11 })).map_err(anyhow::Error::msg)?;
    Ok(flags.insert(name.into(), (maker, new.clone())).is_none_or(|old| old.1 != new))
}

/// One of our own, which has room however many plugins put there. Says whether it is another.
pub fn put(flags: &mut Flags, name: &str, word: Option<(&str, &str)>) -> bool {
    let new = word.and_then(|(text, color)| Preview::read(&json!({ "text": text, "color": color, "size": 11 })).ok());
    match new {
        Some(new) => flags.insert(name.into(), (Maker::Person, new.clone())).is_none_or(|old| old.1 != new),
        None => flags.remove(name).is_some(),
    }
}

/// What a tab with these panes shows. The same word is shown once.
pub fn shown<'a>(panes: impl Iterator<Item = &'a Console>) -> Vec<&'a Preview> {
    fitting(panes.flat_map(|c| c.flags.values().map(|f| &f.1)))
}

fn fitting<'a>(flags: impl Iterator<Item = &'a Preview>) -> Vec<&'a Preview> {
    let (mut all, mut room) = (Vec::new(), LONGEST);
    for flag in flags {
        let long = flag.words().chars().count();
        if long <= room && !all.contains(&flag) {
            all.push(flag);
            room -= long;
        }
    }
    all
}

pub fn state(flags: &Flags) -> Value {
    flags.iter().map(|(name, (_, flag))| (name.clone(), Value::from(flag.words()))).collect::<serde_json::Map<_, _>>().into()
}

impl App {
    fn flag(&mut self, content: Option<ContentId>, given: &Values) -> anyhow::Result<()> {
        let words = |name: &str| given.get(name).and_then(Value::as_str).unwrap_or_default();
        let maker = self.outside.maker();
        let console = content.and_then(|c| self.consoles.get_mut(&c)).context("The pane was not found. It may have been closed.")?;
        if change(&mut console.flags, maker, words("name"), words("text"), words("color"))? {
            self.windows.iter_mut().for_each(|w| w.refresh());
        }
        Ok(())
    }

    /// Has these stand in the place of all that a plugin put up.
    fn change_flags(&mut self, plugin: &str, flags: &[Values]) {
        let maker = Maker::Plugin(plugin.into());
        let mut changed = false;
        for console in self.consoles.values_mut() {
            let before = console.flags.len();
            console.flags.retain(|_, flag| flag.0 != maker);
            changed |= console.flags.len() != before;
        }
        for given in flags {
            let named = given.get("pane").and_then(Value::as_u64);
            let content = named.map_or(self.keyboard, |pane| self.content(PaneId(pane)));
            // The pane may have closed meanwhile.
            let mut given = given.clone();
            let ready = self.registry.prepare("pane.flag", &mut given).map(drop);
            let result = ready.map_err(Into::into).and_then(|()| self.on_behalf(maker.clone(), |app| app.flag(content, &given)));
            self.note(result);
        }
        if changed {
            self.windows.iter_mut().for_each(|w| w.refresh());
        }
    }
}

pub fn commands() -> [Declared; 1] {
    let given = Schema::default()
        .required("name", Kind::Text, "Name of the status label. Replaces any existing status label with the same name on the pane.")
        .with_default("text", Kind::Text, "", "Short word for the status label. An empty string removes it.")
        .with_default("color", Kind::Text, "accent", "Color name from the color scheme, such as `danger`, or a hex code like `#33aa55`.");
    [act("pane.flag", "Sets or removes a status label on a pane's tab", "Scripting", Effect::Arranges, naming_pane(given), |app, _, at, given| {
        app.flag(app.content(app.meant(at, given)?), given)?;
        Ok(Outcome::DONE)
    }).guarded(|plugin, given| views::check(plugin, given, "name")).comes_with_code(App::change_flags).unlisted()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flag_is_a_short_word_whatever_a_program_printed() {
        assert_eq!(plain("  waits\x1b]0;x\x07 \n"), "waits]0;x");
        assert_eq!(plain("\u{202e}evil\u{200b}"), "evil");
        assert_eq!(plain(&"é".repeat(40)), "é".repeat(LONGEST - 1) + "…");
        assert_eq!(plain(&"é".repeat(LONGEST)), "é".repeat(LONGEST));
    }

    #[test]
    fn flags_are_named_counted_and_taken_away() {
        let mut flags = Flags::new();
        let change = |flags: &mut Flags, name: &str, text: &str, color: &str| super::change(flags, Maker::Outside, name, text, color);
        assert!(change(&mut flags, "a.x", "waits", "danger").unwrap());
        assert!(!change(&mut flags, "a.x", "waits", "danger").unwrap(), "the same again is no change");
        assert!(change(&mut flags, "a.x", "waits", "accent").unwrap());
        assert_eq!(state(&flags), json!({ "a.x": "waits" }));
        assert!(change(&mut flags, "a.y", "works", "purple").is_err() && change(&mut flags, "", "works", "text").is_err());
        change(&mut flags, "a.y", "waits", "accent").unwrap();
        change(&mut flags, "a.z", "3 failed", "danger").unwrap();
        change(&mut flags, "b.x", "more", "danger").unwrap();
        assert_eq!(fitting(flags.values().map(|f| &f.1)).iter().map(|f| f.words()).collect::<Vec<_>>(), ["waits", "3 failed"], "each once, as far as there is room");
        flags.retain(|name, _| name == "a.x");
        // Nothing but signs that do not show is no word.
        assert!(change(&mut flags, "a.x", "\u{200b}\n", "accent").unwrap() && flags.is_empty());
        (0..MOST).for_each(|n| assert!(change(&mut flags, &format!("a.{n}"), "x", "text").unwrap()));
        assert!(change(&mut flags, "a.more", "x", "text").is_err() && change(&mut flags, "a.0", "y", "text").unwrap());
    }
}
