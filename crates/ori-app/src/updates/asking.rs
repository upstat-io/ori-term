//! What the person sees and does of the updates.

use super::{keys, Came, OWN, Own, SEEN, SETTING, Told, Updates, Wish, folder, heard, lines};
use crate::app::{App, Signal};
use crate::chrome::Sign;
use crate::commands::{act, Declared, Outcome};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use anyhow::{Context, Result};
use ori_core::{Effect, Schema, Values};
use ori_mux::WindowId;
use serde_json::{Value, json};
use std::time::SystemTime;

impl Updates {
    fn sign(&self) -> Option<Sign> {
        let (says, warns) = match self.told.as_ref()? {
            Told::Offer => ("Turn on automatic updates?".into(), false),
            Told::New(news) => (format!("Updated to {}", news.to), false),
            Told::Waits(news) => (format!("Security update {} on next start", news.to), true),
        };
        Some(Sign { says, warns, leads: "app.show_update" })
    }
}

/// The first answer is the one that is selected, so it has to be what does no harm.
fn told<'a>(caption: String, news: impl IntoIterator<Item = &'a str>, answers: Vec<Item>) -> Picker {
    Picker::telling(caption, news.into_iter().flat_map(|n| lines(&format!("\u{2022} {n}"))).collect(), answers)
}

fn item(title: impl Into<String>, choice: Choice) -> Item {
    Item { title: title.into(), detail: String::new(), keys: String::new(), also: String::new(), choice }
}

impl App {
    /// Once the first picture is there.
    pub fn begin_updates(&mut self) {
        let Some(own) = std::env::current_exe().ok().and_then(|app| Own::of(&app, folder::on_a_mac(), keys::CAN)) else { return };
        if let Some(wish) = self.updates.begin(own, self.settings.now.updates, SystemTime::now()) {
            self.wish_updates(wish);
        }
        self.look_for_updates();
        if self.updates.told.is_some() {
            self.windows.iter_mut().for_each(crate::window::Window::refresh);
        }
    }

    /// Whenever something opens. It costs a look at the clock.
    pub fn look_for_updates(&mut self) {
        if self.updates.due.is_some()
            && let Some(own) = self.updates.turn(self.settings.now.updates, SystemTime::now())
        {
            self.run_setup(own, &["--update", "--quiet"], false);
        }
    }

    fn run_setup(&self, own: Own, words: &'static [&'static str], asked: bool) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || drop(proxy.send_event(Signal::Update(Came::Ran(own.run(words), asked)))));
    }

    fn wish_updates(&mut self, wish: Wish) {
        let given = Values::from_iter([("id".to_string(), json!(SETTING))]);
        let word = Wish::WORDS[wish as usize];
        let result = self.set(&given, Some(json!(word))).map(drop);
        self.fail_if(result);
    }

    pub fn update_came(&mut self, came: Came) {
        match came {
            Came::Answered(wish) => {
                self.updates.told = None;
                self.wish_updates(wish);
                self.look_for_updates();
            }
            Came::Ran(result, asked) => {
                self.updates.runs = false;
                let waits = self.updates.own.as_ref().and_then(Own::news).filter(|n| n.to != OWN && n.security);
                if let Some(news) = waits {
                    self.updates.told = Some(Told::Waits(news));
                    self.windows.iter_mut().for_each(crate::window::Window::refresh);
                }
                match result {
                    Ok(said) if asked => self.say_update(said),
                    Ok(_) => {}
                    Err(why) if asked => self.fail(why),
                    // Nobody asked, and the next look may do better.
                    Err(why) => eprintln!("ori-term: {why}"),
                }
            }
        }
    }

    fn say_update(&mut self, said: String) {
        if let Some(at) = self.windows.iter().position(|w| w.focused).or(self.windows.len().checked_sub(1)) {
            self.open_overlay(at, Open::list(Picker::telling(format!("Version {OWN}"), lines(&said), vec![item("Dismiss", Choice::Value(Value::Null))])), None);
        }
    }

    fn own_copy(&self) -> Result<Own> {
        anyhow::ensure!(keys::CAN, "This copy was built without the public key to verify updates, so it cannot check for them. Update it the way you installed it.");
        self.updates.own.clone().context("This copy cannot update itself because a package manager or other tool installed it. Update it the way it was installed.")
    }

    /// What the sign in the status bar is about, or else what can be done.
    fn show_update(&mut self, at: usize) -> Result<()> {
        let own = self.own_copy()?;
        // The offer stands until it is answered or the app ends.
        let offer = self.updates.told.take_if(|t| *t != Told::Offer).or_else(|| self.updates.told.clone());
        let Some(news) = offer else {
            let mut check = item("Check for and install updates", Choice::Command("app.update".into(), Values::new()));
            check.detail = heard(own.time(SEEN), SystemTime::now());
            let back = item("Restore previous version", Choice::Command("app.go_back".into(), Values::new()));
            self.open_overlay(at, Open::list(Picker::question(format!("Version {OWN}"), vec![check, back])), None);
            return Ok(());
        };
        let close = item("Dismiss", Choice::Value(Value::Null));
        let (list, done): (_, Option<crate::plugins::Done>) = match news {
            Told::Offer => {
                let proxy = self.proxy.clone();
                let done = move |result: Result<Value, String>| {
                    let wish = match result {
                        Ok(Value::Bool(true)) => Wish::On,
                        Ok(Value::Bool(false)) => Wish::Off,
                        _ => return,
                    };
                    let _ = proxy.send_event(Signal::Update(Came::Answered(wish)));
                };
                const SENT: &str = "The app requests a file from the GitHub release page, so GitHub sees your IP address, as with any web page. Nothing about you or your version is sent.";
                let answers = vec![item("Turn on", Choice::Value(json!(true))), item("Keep off", Choice::Value(json!(false)))];
                (Picker::telling("Check for updates and install them automatically?", lines(SENT), answers), Some(Box::new(done)))
            }
            Told::New(news) => {
                let back = item(format!("Restore {} on next start", news.from), Choice::Command("app.go_back".into(), Values::new()));
                (told(format!("Updated to {}", news.to), news.says.iter().map(String::as_str), vec![close, back]), None)
            }
            Told::Waits(news) => (told(format!("Security update {} on next start", news.to), news.says.iter().map(String::as_str), vec![close]), None),
        };
        self.open_overlay(at, Open::list(list), done);
        Ok(())
    }

    pub fn update_sign(&self, _: WindowId) -> Option<Sign> {
        self.updates.sign()
    }
}

pub fn commands() -> [Declared; 3] {
    let none = Schema::default;
    [
        act("app.update", "Check for and install updates", "App", Effect::Risks, none(), |app, _, _, _| {
            let own = app.own_copy()?;
            app.run_setup(own, &["--update"], true);
            Ok(Outcome::DONE)
        }),
        act("app.go_back", "Undo or redo the last app update", "App", Effect::Risks, none(), |app, _, _, _| {
            let own = app.own_copy()?;
            app.run_setup(own, &["--back"], true);
            Ok(Outcome::DONE)
        }),
        act("app.show_update", "Show version and updates", "App", Effect::Arranges, none(), |app, _, at, _| {
            app.show_update(at)?;
            Ok(Outcome::DONE)
        }),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_never_takes_an_update_back() {
        let (close, back) = (item("Dismiss", Choice::Value(Value::Null)), item("Restore", Choice::Command("app.go_back".into(), Values::new())));
        for text in [vec![], vec!["one"], vec!["one"; 40]] {
            let list = told("Updated".into(), text, vec![close.clone(), back.clone()]);
            assert_eq!(list.chosen(), Some(&close));
        }
    }
}
