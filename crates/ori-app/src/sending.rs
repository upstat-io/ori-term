//! What the person types and pastes, on its way to the pane with the keyboard or to all
//! those that are typed into together.

use crate::app::{App, Signal};
use crate::commands::{act, Declared, Outcome};
use crate::overlay::Open;
use crate::picker::{Choice, Item, Picker};
use crate::settings::Keypad;
use crate::watching;
use anyhow::{Context, Result, bail};
use ori_core::{Effect, Kind, Schema, Values};
use ori_mux::{ContentId, PaneId, Spot};
use ori_pty::Full;
use ori_vt::grid::Size;
use ori_vt::input::{self, KeyEvent};
use ori_vt::mode::Mode;
use ori_vt::terminal::Terminal;
use serde_json::Value;

/// How many lines a shell would run of this by itself: those that end.
fn lines(text: &str) -> usize {
    text.replace("\r\n", "\n").matches(['\n', '\r']).count()
}

/// The same with its lines in one, so that nothing runs before Enter.
fn in_one(text: &str) -> String {
    text.split(['\n', '\r']).map(str::trim_end).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ")
}

/// Asked before a paste. It never shows the text, which may be a password.
fn question(lines: usize) -> String {
    if lines == 1 { "This text has a line break, so the shell will run it right away. Paste it?".into() } else { format!("This text has {lines} lines, so the shell will run each one right away. Paste it?") }
}

impl App {
    /// The panes that get what is typed into this one.
    pub fn receivers(&self, content: ContentId) -> Vec<ContentId> {
        if self.together.contains(&content) { self.together.iter().copied().collect() } else { vec![content] }
    }

    pub fn current_content(&self, at: usize) -> Option<ContentId> {
        self.current_pane(at).map(|p| p.content)
    }

    /// Input for the pane with the keyboard. Each program that gets it may want it
    /// written in another way.
    ///
    /// What is `quiet` is no reason to go down to the prompt or to give up a selection,
    /// which the next key may be there to copy.
    fn send(&mut self, at: usize, to: &[ContentId], quiet: bool, write: impl Fn(&Terminal) -> Vec<u8>) {
        let program = self.outside.acting;
        let (mut went, mut seen) = (false, false);
        for content in to {
            if self.asleep.contains_key(content) {
                went |= self.keep_typed(*content, write(&Terminal::new(Size { rows: 1, columns: 1 }, 0)));
                continue;
            }
            let Some(console) = self.consoles.get_mut(content).filter(|c| c.pane.ended.is_none()) else { continue };
            let bytes = console.pane.with(|t| write(t));
            if bytes.is_empty() {
                continue;
            }
            if console.titled && watching::enters(&bytes) {
                self.watched.begins(*content);
            }
            let told = if console.offer.is_some() { bytes.clone() } else { Vec::new() };
            if let Err(full) = console.pane.give(bytes, program) {
                self.outside.refused = Some(full);
                continue;
            }
            went = true;
            if !quiet {
                seen |= crate::offering::typed(&mut console.offer, &told);
                console.pane.selection = None;
                console.pane.typed_into();
                seen |= console.acknowledge();
            }
        }
        // Most keys that come up again say nothing, and must not light the cursor.
        if went && !quiet {
            self.windows[at].light();
        }
        if seen {
            self.windows[at].refresh();
        }
    }

    /// Keeps input for a program that has not started. It is written as one wants it that has
    /// said nothing yet. Says whether there was any.
    fn keep_typed(&mut self, content: ContentId, bytes: Vec<u8>) -> bool {
        let Some(was) = self.asleep.get_mut(&content).filter(|_| !bytes.is_empty()) else { return false };
        let (first, waiting) = (was.typed.is_empty(), was.typed.len());
        if !was.keep(&bytes) {
            if self.outside.acting {
                self.outside.refused = Some(Full { waiting });
            } else if let Some((_, spot)) = self.session.showing(content) {
                self.ring(spot.window, None);
            }
        } else if first {
            // One out of sight starts now. The loop is gone only when the app is ending.
            let _ = self.proxy.send_event(Signal::Folders(Vec::new()));
        }
        true
    }

    /// The pane that a command names, and its window. Whoever names one means its program,
    /// so it is an error if that would not get what is typed.
    pub fn named(&self, given: &Values) -> Result<Option<(usize, ContentId)>> {
        let Some(pane) = given.get("pane").and_then(Value::as_u64).map(PaneId) else { return Ok(None) };
        let content = self.content(pane).context("The pane was not found. It may have been closed.")?;
        let console = self.consoles.get(&content);
        if console.is_none() && !self.asleep.contains_key(&content) {
            bail!("The pane was not found. It may have been closed.");
        }
        let window = self.session.spot(pane).context("The pane was not found. It may have been closed.")?.window;
        let at = self.windows.iter().position(|w| w.id == window).context("The pane was not found. It may have been closed.")?;
        if console.is_some_and(|c| c.pane.ended.is_some()) {
            bail!("The program in this pane has ended");
        }
        if self.hosts.is_cut(content) {
            bail!("The connection to this pane's remote host is down. Reconnect and try again.");
        }
        // It would run what is typed.
        if console.is_some_and(|c| c.pane.tmux().talks()) {
            bail!("This pane is used by a tmux session, which would misread the text");
        }
        Ok(Some((at, content)))
    }

    /// A key for the pane with the keyboard, and those that are typed into with it.
    pub fn send_key(&mut self, at: usize, event: &KeyEvent) {
        let to = self.current_content(at).map(|c| self.receivers(c)).unwrap_or_default();
        self.send_key_to(at, &to, event);
    }

    pub fn send_key_to(&mut self, at: usize, to: &[ContentId], event: &KeyEvent) {
        let event = &KeyEvent { codes: self.settings.now.keypad == Keypad::Application, ..*event };
        self.send(at, to, event.is_quiet(), |t| input::key(t, event));
    }

    /// Text that an input method made.
    pub fn send_text(&mut self, at: usize, text: &str) {
        let to = self.current_content(at).map(|c| self.receivers(c)).unwrap_or_default();
        self.send(at, &to, false, |t| input::text(t, text));
    }

    /// Pastes into a pane, or into the one with the keyboard. Asks first if a program
    /// that gets it would take its lines for typed ones.
    pub fn paste(&mut self, at: usize, into: Option<ContentId>, text: &str) {
        let Some(content) = into.or_else(|| self.current_content(at)) else { return };
        self.paste_to(at, self.receivers(content), text);
    }

    /// The same into just these.
    pub fn paste_to(&mut self, at: usize, to: Vec<ContentId>, text: &str) {
        // A program that has not started takes lines for typed ones.
        let typed = |c: &ContentId| self.consoles.get(c).map_or(self.asleep.contains_key(c), |c| c.pane.with(|t| !t.mode(Mode::BracketedPaste)));
        let lines = lines(text);
        if lines == 0 || !self.settings.now.ask_paste || !to.iter().any(typed) {
            return self.paste_now(at, &to, text);
        }
        let item = |title: &str, choice| Item { title: title.into(), detail: String::new(), keys: String::new(), also: String::new(), choice };
        let items = vec![
            item("Paste and run", Choice::Paste(to.clone(), text.into())),
            item("Paste as one line without running", Choice::Paste(to, in_one(text))),
            item("Cancel", Choice::Value(Value::Null)),
        ];
        self.open_overlay(at, Open::list(Picker::question(question(lines), items)), None);
    }

    pub fn paste_now(&mut self, at: usize, to: &[ContentId], text: &str) {
        self.send(at, to, false, |t| input::paste(t, text));
    }

    /// Types a secret, if what is typed does not show at this very moment. It asks nothing,
    /// goes to one pane alone, and leaves Enter to the person.
    pub fn type_hidden(&self, to: Option<ContentId>, text: &str) -> Result<()> {
        let console = to.and_then(|c| self.consoles.get(&c)).filter(|c| c.pane.hides() == Some(true));
        let Some(console) = console else { bail!("Nothing was typed. The program in the pane is not hiding typing right now, so the text would be visible.") };
        // Marks around a paste would become a part of it.
        console.pane.write(text.chars().filter(|c| !c.is_control()).collect::<String>());
        Ok(())
    }

    /// Changes which panes are typed into together, and says how many they are.
    fn gather(&mut self, at: usize, which: &str) -> usize {
        let current = self.current(at).and_then(|p| self.session.spot(p));
        let all = |part: &dyn Fn(&Spot) -> bool| self.session.panes().filter(|(_, s)| part(s)).map(|(p, _)| p.content).collect();
        match (which, current) {
            ("pane", _) => {
                if let Some(content) = self.current_content(at)
                    && !self.together.remove(&content)
                {
                    self.together.insert(content);
                }
            }
            // The same key ends it, wherever it began.
            _ if which == "off" || !self.together.is_empty() => self.together.clear(),
            ("window", Some(spot)) => self.together = all(&|s| s.window == spot.window),
            (_, Some(spot)) => self.together = all(&|s| s.tab == spot.tab),
            (_, None) => {}
        }
        self.windows.iter_mut().for_each(crate::window::Window::refresh);
        self.together.len()
    }
}

pub fn commands() -> Vec<Declared> {
    let to = Kind::choice(&["tab", "window", "pane", "off"]);
    let schema = Schema::default().with_default("to", to, "tab", "`tab` or `window` turns input broadcast on or off for all its panes; `pane` adds or removes this pane; `off` stops it.")
        .called(&["Toggle input broadcast for tab", "Toggle input broadcast for entire window", "Add or remove pane from input broadcast", "Stop input broadcast"]);
    vec![act("pane.broadcast", "Toggle input broadcast", "Panes", Effect::Risks, schema, |app, _, at, given: &Values| {
        let count = app.gather(at, given["to"].as_str().unwrap_or("tab"));
        Ok(Outcome::from(serde_json::json!(count)))
    })]
}

#[cfg(test)]
mod tests {
    use super::{in_one, lines, question};

    #[test]
    fn every_way_to_end_a_line_counts() {
        for (text, count) in [("ls", 0), ("ls\n", 1), ("id\r", 1), ("a\r\nb", 1), ("a\nb\n", 2), ("a\r\nb\rc\n", 3), ("", 0)] {
            assert_eq!(lines(text), count, "{text:?}");
        }
    }

    #[test]
    fn as_one_line_nothing_runs() {
        assert_eq!(in_one("cd x\r\n\r\nmake  \n"), "cd x make");
        assert_eq!(lines(&in_one("a\rb\nc\r\n")), 0);
    }

    #[test]
    fn the_question_says_what_would_happen() {
        assert_eq!(question(1), "This text has a line break, so the shell will run it right away. Paste it?");
        assert_eq!(question(3), "This text has 3 lines, so the shell will run each one right away. Paste it?");
    }
}
