//! Choosing among the installed fonts, each on what is open while it is selected.

pub mod found;
pub mod own;

use crate::app::Signal;
use crate::commands::{act, Declared, Outcome};
use crate::settings::Store;
use crate::system;
use crate::picker::{Choice, Item, Picker};
use anyhow::Result;
use ori_core::{Effect, Schema};
use ori_mux::WindowId;
use ori_render::ori_font::Font;
use serde_json::{Value, json};

/// What it is called to have the font of the system.
const SYSTEM: &str = "System";

/// Asks for the fonts on a thread of its own, since every one has to be opened. What
/// that takes is given back when it ends.
fn aside(then: Option<WindowId>) -> Result<Outcome> {
    Ok(Outcome::Later(Box::new(move |app, done| {
        let proxy = app.proxy.clone();
        std::thread::Builder::new().name("fonts".into()).spawn(move || {
            let names = ori_render::ori_font::installed();
            match then {
                Some(window) => {
                    let _ = proxy.send_event(Signal::Fonts(Some(window), names));
                    done(Ok(Value::Null));
                }
                None => done(Ok(json!(names[Font::Mono as usize]))),
            }
        })?;
        Ok(())
    })))
}

/// The list with another font at its head. The others stay, for what the first lacks.
fn headed(name: &str, families: &[String]) -> Vec<String> {
    let rest: Vec<_> = families.iter().skip(1).filter(|f| !f.eq_ignore_ascii_case(name)).cloned().collect();
    std::iter::once(name.into()).chain(rest).collect()
}

impl crate::app::App {
    /// Has the settings screen offer the fonts there are now, as soon as they are known.
    pub fn look_for_fonts(&self) {
        let proxy = self.proxy.clone();
        // Without them, a name can still be typed.
        let _ = std::thread::Builder::new().name("fonts".into()).spawn(move || proxy.send_event(Signal::Fonts(None, ori_render::ori_font::installed())));
    }

    pub fn choose_font(&mut self, at: usize, [names, _]: [Vec<String>; 2]) {
        let now = self.settings.families(&self.registry);
        let item = |name: String| {
            let detail = if name == ori_render::ori_font::BUILT_IN { "Built-in" } else { "" };
            Item { also: String::new(), keys: String::new(), detail: detail.into(), choice: Choice::Value(json!(headed(&name, &now))), title: name }
        };
        let system = Item { title: SYSTEM.into(), detail: self.settings.fonts.family(Font::Mono).into(), also: String::new(), keys: String::new(), choice: Choice::Value(json!([])) };
        let items = std::iter::once(system).chain(names.into_iter().map(item)).collect();
        self.open_trial(at, Picker::new("Search fonts", items), "text.family", None, json!(now));
    }
}

impl Store {
    /// What is in use for a font of which nothing is chosen.
    pub fn unchosen_font(&self, font: Font) -> String {
        format!("{SYSTEM}: {}", self.fonts.family(font))
    }

    /// Has the fonts of the system as soon as one is not chosen, which mostly is before any window.
    pub fn begin_fonts(&mut self) {
        if self.chosen_fonts != [true; 2] && !self.fonts.has_begun() {
            let said = own::Said { guessed: system::GUESSES_FONTS, rules: system::font_rules(), wishes: system::fonts };
            let own = own::Own::begin(self.state().join("system-fonts"), said);
            let before = std::mem::replace(&mut self.fonts, own);
            self.fonts.hear(before);
            self.fonts.dress(&mut self.now.text, self.chosen_fonts);
        }
    }
}

impl crate::app::App {
    /// Looks for the system's fonts that are in doubt, if there are any. What that takes is
    /// given back when the thread ends.
    pub fn look_for_own_fonts(&mut self) {
        let due = self.settings.fonts.due(self.settings.chosen_fonts);
        if due.is_empty() {
            return;
        }
        let proxy = self.proxy.clone();
        let look = move || due.into_iter().for_each(|look| drop(proxy.send_event(Signal::Own(Box::new(look.run())))));
        // Without it, what was guessed stays.
        let _ = std::thread::Builder::new().name("own fonts".into()).spawn(look);
    }

    /// The desktop says which font it is set to.
    pub fn font_wished(&mut self, font: Font, wish: Option<found::Wish>) {
        // Before the first picture there is no hurry, and the other one may come too.
        if self.settings.fonts.wished(font, wish) && self.graphics.is_some() {
            self.look_for_own_fonts();
        }
    }

    pub fn own_font_found(&mut self, answer: own::Answer) {
        if self.settings.fonts.answered(answer) {
            self.follow_settings(Store::load);
        }
        self.look_for_own_fonts();
    }
}

pub fn commands() -> Vec<Declared> {
    vec![
        act("font.choose", "Choose font", "View", Effect::Arranges, Schema::default(), |app, _, at, _| aside(Some(app.windows[at].id))),
        act("font.list", "Returns the names of installed monospaced fonts", "Scripting", Effect::Reads, Schema::default(), |_, _, _, _| aside(None)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn another_font_takes_the_first_place_and_the_rest_stay() {
        let families = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert_eq!(headed("C", &families(&["A", "B"])), ["C", "B"]);
        assert_eq!(headed("b", &families(&["A", "B"])), ["b"]);
        assert_eq!(headed("A", &families(&["A", "B"])), ["A", "B"]);
        assert_eq!(headed("A", &[]), ["A"]);
        assert_eq!(headed(ori_render::ori_font::BUILT_IN, &families(&["A"])), [ori_render::ori_font::BUILT_IN]);
        assert_eq!(headed(ori_render::ori_font::BUILT_IN, &families(&["A", "B"])), [ori_render::ori_font::BUILT_IN, "B"]);
    }
}
